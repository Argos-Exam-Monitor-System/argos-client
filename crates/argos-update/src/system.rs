//! A máquina de verdade (SPEC-015, P-22): sessões do Windows, processos do cliente,
//! `msiexec`, registro, pasta de atualização e tarefa agendada.
//!
//! O atualizador roda como SYSTEM e grava dentro de `C:\ProgramData`, onde um usuário
//! comum pode criar pastas. Para um aluno não preparar a pasta antes da instalação (um
//! atalho para outro lugar, ou um arquivo dele no lugar do MSI), cada volta abre a pasta
//! sem seguir atalhos, confere que o dono é o SYSTEM ou os Administradores e grava de novo
//! a permissão protegida: só SYSTEM e Administradores. Se não conferir, nada é baixado.

use std::ffi::{OsStr, OsString, c_void};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use argos_common::update::coordination::UpdateLease;
use argos_common::update::{
    COORDINATION_FILE, MONITORING_FLAG, REGISTRY_KEY, REGISTRY_NOT_INSTALLED, REGISTRY_UPDATE_URL,
    REGISTRY_VERSION, Version,
};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HANDLE, HLOCAL, LUID,
    LocalFree, WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
    SE_FILE_OBJECT, SetSecurityInfo,
};
use windows::Win32::Security::{
    ACL, AdjustTokenPrivileges, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl,
    IsWellKnownSid, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, OWNER_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SE_PRIVILEGE_ENABLED,
    SECURITY_ATTRIBUTES, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, WinBuiltinAdministratorsSid,
    WinLocalSystemSid,
};
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateDirectoryW, CreateFileW, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_GENERIC_READ, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    GetFileInformationByHandle, OPEN_ALWAYS, OPEN_EXISTING, READ_CONTROL, WRITE_DAC,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, KEY_WOW64_64KEY, REG_SAM_FLAGS, REG_SZ,
    RRF_RT_REG_SZ, RegCloseKey, RegDeleteValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW,
};
use windows::Win32::System::RemoteDesktop::{
    WTS_CURRENT_SERVER_HANDLE, WTS_PROCESS_INFOW, WTS_SESSION_INFOW, WTSActive, WTSDisconnected,
    WTSEnumerateProcessesW, WTSEnumerateSessionsW, WTSFreeMemory, WTSQueryUserToken,
};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateMutexW, CreateProcessAsUserW, GetCurrentProcess,
    NORMAL_PRIORITY_CLASS, OpenMutexW, OpenProcess, OpenProcessToken, PROCESS_INFORMATION,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    QueryFullProcessImageNameW, ReleaseMutex, STARTUPINFOW, SYNCHRONIZATION_SYNCHRONIZE,
    TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{FOLDERID_ProgramData, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

use crate::flow::Host;
use crate::task::{TASK_NAME, task_xml, utf16_with_bom};

/// Executável do cliente, na mesma pasta do atualizador.
pub const CLIENT_EXE: &str = "argos-client.exe";
/// Só SYSTEM e Administradores, sem herdar a permissão da pasta de cima.
const PROTECTED_DACL: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";
/// Só leitura para usuários autenticados: podem reservar, nunca trocar ou apagar.
const LOCK_DACL: &str = "D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FR;;;AU)";
/// Sem janela de console para o `msiexec` e o `schtasks`.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Tempo para o cliente fechado sumir antes da instalação.
const CLOSE_WAIT_MS: u32 = 5000;

/// Fecha o handle quando sai de escopo.
struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: o handle foi aberto por quem criou o `Owned` e é fechado uma vez só.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// A máquina onde o atualizador roda, com o cliente ao lado dele.
pub struct WindowsHost {
    install_dir: PathBuf,
    client: PathBuf,
    msiexec: PathBuf,
}

impl WindowsHost {
    pub fn new() -> Option<Self> {
        let updater = std::env::current_exe().ok()?;
        let install_dir = updater.parent()?.to_path_buf();
        Some(Self {
            client: install_dir.join(CLIENT_EXE),
            msiexec: system_dir()?.join("msiexec.exe"),
            install_dir,
        })
    }

    /// `UpdateUrl` do registro, quando o MSI trocou a origem por um espelho.
    pub fn update_url(&self) -> Option<String> {
        Key::open(KEY_READ)?
            .string(REGISTRY_UPDATE_URL)
            .map(|url| url.trim().to_string())
            .filter(|url| !url.is_empty())
    }

    /// Processos do cliente instalado, por sessão. O nome vem da lista do Windows; o
    /// caminho é conferido no próprio processo.
    fn clients(&self) -> Vec<(u32, u32)> {
        let mut info: *mut WTS_PROCESS_INFOW = std::ptr::null_mut();
        let mut count = 0;
        // SAFETY: o Windows aloca a lista e devolve o tamanho; ela é liberada abaixo.
        if unsafe {
            WTSEnumerateProcessesW(Some(WTS_CURRENT_SERVER_HANDLE), 0, 1, &mut info, &mut count)
        }
        .is_err()
            || info.is_null()
        {
            return Vec::new();
        }
        // SAFETY: `info` aponta para `count` itens válidos até o WTSFreeMemory.
        let list = unsafe { std::slice::from_raw_parts(info, count as usize) };
        let found = list
            .iter()
            .filter(|process| process.SessionId != 0)
            .filter(|process| {
                // SAFETY: nome UTF-16 terminado em zero, dentro da lista do Windows.
                unsafe { process.pProcessName.to_string() }
                    .is_ok_and(|name| name.eq_ignore_ascii_case(CLIENT_EXE))
            })
            .map(|process| (process.SessionId, process.ProcessId))
            .collect::<Vec<_>>();
        // SAFETY: a lista veio do WTSEnumerateProcessesW e é liberada uma vez só.
        unsafe { WTSFreeMemory(info.cast()) };
        found
            .into_iter()
            .filter(|&(_, pid)| self.is_installed_client(pid))
            .collect()
    }

    fn is_installed_client(&self, pid: u32) -> bool {
        // SAFETY: só consulta; o handle é fechado pelo `Owned`.
        let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
        else {
            return false;
        };
        let handle = Owned(handle);
        image_path(handle.0).is_some_and(|path| same_path(&path, &self.client))
    }

    fn terminate(&self, pid: u32) {
        let access = PROCESS_TERMINATE | PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
        // SAFETY: o handle é fechado pelo `Owned`.
        let Ok(handle) = (unsafe { OpenProcess(access, false, pid) }) else {
            return;
        };
        let handle = Owned(handle);
        // O número do processo pode ter sido reaproveitado: confere de novo no handle aberto.
        if !image_path(handle.0).is_some_and(|path| same_path(&path, &self.client)) {
            return;
        }
        // SAFETY: handle válido com direito de encerrar e de esperar.
        unsafe {
            let _ = TerminateProcess(handle.0, 1);
            let _ = WaitForSingleObject(handle.0, CLOSE_WAIT_MS);
        }
    }

    /// Abre o cliente na sessão, como o usuário dela, na área de trabalho dele.
    fn launch(&self, session: u32) -> bool {
        let mut token = HANDLE::default();
        // SAFETY: o SYSTEM pode pedir o token do usuário da sessão; fechado pelo `Owned`.
        if unsafe { WTSQueryUserToken(session, &mut token) }.is_err() {
            return false;
        }
        let token = Owned(token);
        let mut environment: *mut c_void = std::ptr::null_mut();
        // SAFETY: token válido; o bloco é liberado com DestroyEnvironmentBlock abaixo.
        if unsafe { CreateEnvironmentBlock(&mut environment, Some(token.0), false) }.is_err() {
            return false;
        }
        let mut desktop = wide(OsStr::new(r"winsta0\default"));
        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            lpDesktop: PWSTR(desktop.as_mut_ptr()),
            ..Default::default()
        };
        let mut command = wide(&quoted(&self.client));
        let mut process = PROCESS_INFORMATION::default();
        // SAFETY: textos UTF-16 terminados em zero e vivos durante a chamada; o bloco de
        // ambiente é UTF-16, como diz o CREATE_UNICODE_ENVIRONMENT.
        let created = unsafe {
            CreateProcessAsUserW(
                Some(token.0),
                &HSTRING::from(self.client.as_path()),
                Some(PWSTR(command.as_mut_ptr())),
                None,
                None,
                false,
                CREATE_UNICODE_ENVIRONMENT | NORMAL_PRIORITY_CLASS,
                Some(environment.cast_const()),
                &HSTRING::from(self.install_dir.as_path()),
                &startup,
                &mut process,
            )
        };
        // SAFETY: o bloco veio do CreateEnvironmentBlock e é liberado uma vez só.
        unsafe {
            let _ = DestroyEnvironmentBlock(environment);
        }
        if created.is_ok() {
            drop(Owned(process.hProcess));
            drop(Owned(process.hThread));
        }
        created.is_ok()
    }
}

impl Host for WindowsHost {
    type InstallationGuard = UpdateLease;

    fn try_begin_installation(&self) -> Option<Self::InstallationGuard> {
        let path = Dirs::locate()?.argos.join(COORDINATION_FILE);
        UpdateLease::installer(&path).ok().flatten()
    }

    fn installed_version(&self) -> Option<Version> {
        Key::open(KEY_READ)?
            .string(REGISTRY_VERSION)?
            .trim()
            .parse()
            .ok()
    }

    fn exam_in_progress(&self) -> bool {
        sessions()
            .iter()
            .any(|&(session, _)| session != 0 && monitoring_flag(session))
    }

    fn close_clients(&mut self) {
        for (_, pid) in self.clients() {
            self.terminate(pid);
        }
    }

    fn install(&mut self, msi: &Path) -> Option<u32> {
        // Sem o Restart Manager: os clientes já foram fechados, e o atualizador em uso é
        // trocado no próximo reinício (código 3010).
        let status = Command::new(&self.msiexec)
            .arg("/i")
            .arg(msi)
            .args(["/qn", "/norestart", "MSIRESTARTMANAGERCONTROL=Disable"])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .ok()?;
        status.code().and_then(|code| u32::try_from(code).ok())
    }

    fn open_clients(&mut self) {
        let running: Vec<u32> = self.clients().iter().map(|&(session, _)| session).collect();
        for (session, has_user) in sessions() {
            if session != 0 && has_user && !running.contains(&session) {
                let _ = self.launch(session);
            }
        }
    }

    fn set_not_installed(&mut self, version: Option<&str>) {
        let Some(key) = Key::open(KEY_SET_VALUE) else {
            return;
        };
        match version {
            Some(version) => key.set(REGISTRY_NOT_INSTALLED, version),
            None => key.delete(REGISTRY_NOT_INSTALLED),
        }
    }
}

/// Sessões do Windows e se há usuário nelas (conectado ou trocado com outro usuário).
fn sessions() -> Vec<(u32, bool)> {
    let mut info: *mut WTS_SESSION_INFOW = std::ptr::null_mut();
    let mut count = 0;
    // SAFETY: o Windows aloca a lista e devolve o tamanho; ela é liberada abaixo.
    if unsafe {
        WTSEnumerateSessionsW(Some(WTS_CURRENT_SERVER_HANDLE), 0, 1, &mut info, &mut count)
    }
    .is_err()
        || info.is_null()
    {
        return Vec::new();
    }
    // SAFETY: `info` aponta para `count` itens válidos até o WTSFreeMemory.
    let list = unsafe { std::slice::from_raw_parts(info, count as usize) }
        .iter()
        .map(|session| {
            let has_user = session.State == WTSActive || session.State == WTSDisconnected;
            (session.SessionId, has_user)
        })
        .collect();
    // SAFETY: a lista veio do WTSEnumerateSessionsW e é liberada uma vez só.
    unsafe { WTSFreeMemory(info.cast()) };
    list
}

/// O cliente da sessão mantém o sinal de prova em andamento (`Local\ArgosMonitoring`).
fn monitoring_flag(session: u32) -> bool {
    let name = HSTRING::from(format!(r"Session\{session}\{MONITORING_FLAG}"));
    // SAFETY: nome UTF-16 válido; o handle aberto é fechado logo em seguida.
    match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &name) } {
        Ok(handle) => {
            drop(Owned(handle));
            true
        }
        // Existe, mas sem acesso: conta como prova, por segurança.
        Err(error) => error.code() == ERROR_ACCESS_DENIED.to_hresult(),
    }
}

fn image_path(process: HANDLE) -> Option<PathBuf> {
    let mut buffer = vec![0u16; 32 * 1024];
    let mut size = buffer.len() as u32;
    // SAFETY: o buffer tem `size` caracteres e o Windows devolve quantos escreveu.
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        )
    }
    .ok()?;
    let length = (size as usize).min(buffer.len());
    Some(PathBuf::from(OsString::from_wide(&buffer[..length])))
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

fn quoted(path: &Path) -> OsString {
    let mut text = OsString::from("\"");
    text.push(path.as_os_str());
    text.push("\"");
    text
}

/// UTF-16 terminado em zero.
fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

fn system_dir() -> Option<PathBuf> {
    let mut buffer = vec![0u16; 260];
    // SAFETY: o Windows escreve no máximo o tamanho do buffer.
    let length = unsafe { GetSystemDirectoryW(Some(&mut buffer)) } as usize;
    (length > 0 && length < buffer.len())
        .then(|| PathBuf::from(OsString::from_wide(&buffer[..length])))
}

/// Liga os privilégios que o SYSTEM tem, mas desligados, para abrir o cliente como o
/// usuário de cada sessão.
pub fn enable_privileges() {
    let mut token = HANDLE::default();
    // SAFETY: token do próprio processo, fechado pelo `Owned`.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token) }
        .is_err()
    {
        return;
    }
    let token = Owned(token);
    for name in [
        w!("SeAssignPrimaryTokenPrivilege"),
        w!("SeIncreaseQuotaPrivilege"),
    ] {
        let mut luid = LUID::default();
        // SAFETY: nome constante; `luid` recebe o identificador.
        if unsafe { LookupPrivilegeValueW(PCWSTR::null(), name, &mut luid) }.is_err() {
            continue;
        }
        let privileges = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        // SAFETY: estrutura completa; sem estado anterior.
        unsafe {
            let _ = AdjustTokenPrivileges(token.0, false, Some(&privileges), 0, None, None);
        }
    }
}

/// Um atualizador por vez na máquina, mesmo com vários logins juntos. O namespace
/// `Global\` compartilha o mutex entre as sessões; o acesso depende da DACL do objeto.
pub struct SingleInstance(HANDLE);

impl SingleInstance {
    pub fn acquire() -> Option<Self> {
        // SAFETY: nome constante; sem atributos de segurança.
        let handle = unsafe { CreateMutexW(None, false, w!(r"Global\ArgosUpdate")) }.ok()?;
        // SAFETY: handle válido; espera zero só tenta pegar a posse.
        let wait = unsafe { WaitForSingleObject(handle, 0) };
        if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
            return Some(Self(handle));
        }
        drop(Owned(handle));
        None
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        // SAFETY: este processo é o dono do mutex; o handle é fechado uma vez só.
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

/// `C:\ProgramData\Argos` e a pasta dos downloads dentro dela.
pub struct Dirs {
    pub argos: PathBuf,
    pub updates: PathBuf,
}

impl Dirs {
    pub fn locate() -> Option<Self> {
        // SAFETY: GUID constante; sem token, a pasta comum da máquina.
        let path =
            unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramData, KF_FLAG_DEFAULT, None) }.ok()?;
        // SAFETY: texto UTF-16 terminado em zero devolvido pelo Windows.
        let text = unsafe { path.to_string() }.ok();
        // SAFETY: alocado pelo Windows e liberado uma vez só.
        unsafe { CoTaskMemFree(Some(path.as_ptr().cast())) };
        let argos = PathBuf::from(text?).join("Argos");
        Some(Self {
            updates: argos.join("Atualizacoes"),
            argos,
        })
    }

    /// Cria as duas pastas, se faltarem, e confere a proteção delas.
    pub fn secure(&self) -> Result<(), DirError> {
        secure_dir(&self.argos, true)?;
        secure_dir(&self.updates, true)?;
        secure_coordination_file(&self.argos.join(COORDINATION_FILE))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DirError {
    #[error("não foi possível criar a pasta de atualização")]
    Create,
    #[error("não foi possível abrir a pasta de atualização")]
    Open,
    #[error("a pasta de atualização é um atalho ou tem outro dono")]
    Untrusted,
    #[error("não foi possível proteger a pasta de atualização")]
    Protect,
}

/// Descritor de segurança alocado pelo Windows.
struct Descriptor(PSECURITY_DESCRIPTOR);

impl Descriptor {
    fn protected() -> Result<Self, DirError> {
        Self::from_sddl(PROTECTED_DACL)
    }

    fn from_sddl(sddl: &str) -> Result<Self, DirError> {
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: SDDL constante; o descritor é liberado no Drop.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &HSTRING::from(sddl),
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )
        }
        .map_err(|_| DirError::Protect)?;
        Ok(Self(descriptor))
    }

    fn dacl(&self) -> Result<*const ACL, DirError> {
        let mut present = windows::core::BOOL(0);
        let mut defaulted = windows::core::BOOL(0);
        let mut dacl: *mut ACL = std::ptr::null_mut();
        // SAFETY: descritor válido; a ACL aponta para dentro dele.
        unsafe { GetSecurityDescriptorDacl(self.0, &mut present, &mut dacl, &mut defaulted) }
            .map_err(|_| DirError::Protect)?;
        if present.as_bool() && !dacl.is_null() {
            Ok(dacl.cast_const())
        } else {
            Err(DirError::Protect)
        }
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: alocado pelo ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe {
            let _ = LocalFree(Some(HLOCAL(self.0.0)));
        }
    }
}

/// Garante a pasta: nasce protegida; se já existe, precisa ser uma pasta de verdade (sem
/// atalho), com dono SYSTEM ou Administradores, e recebe de novo a permissão protegida.
/// Tudo pelo handle aberto, para o caminho não ser trocado no meio da conferência.
pub fn secure_dir(path: &Path, create: bool) -> Result<(), DirError> {
    let name = HSTRING::from(path);
    let descriptor = Descriptor::protected()?;
    if create {
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0.0,
            bInheritHandle: false.into(),
        };
        // SAFETY: caminho e descritor válidos durante a chamada.
        match unsafe { CreateDirectoryW(&name, Some(&attributes)) } {
            Ok(()) => {}
            Err(error) if error.code() == ERROR_ALREADY_EXISTS.to_hresult() => {}
            Err(_) => return Err(DirError::Create),
        }
    }
    // SAFETY: abre a própria entrada, sem seguir atalho; fechado pelo `Owned`.
    let handle = unsafe {
        CreateFileW(
            &name,
            (READ_CONTROL | WRITE_DAC).0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    }
    .map_err(|_| DirError::Open)?;
    let handle = Owned(handle);
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: handle válido; `info` recebe os atributos.
    unsafe { GetFileInformationByHandle(handle.0, &mut info) }.map_err(|_| DirError::Open)?;
    let directory = info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
    let reparse = info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0;
    if !directory || reparse {
        return Err(DirError::Untrusted);
    }
    if !trusted_owner(handle.0)? {
        return Err(DirError::Untrusted);
    }
    // SAFETY: handle aberto com WRITE_DAC; a ACL vive com o descritor.
    let status = unsafe {
        SetSecurityInfo(
            handle.0,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(descriptor.dacl()?),
            None,
        )
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(DirError::Protect)
    }
}

/// Cria uma vez e preserva o mesmo arquivo nas atualizações, inclusive com reservas
/// abertas. Não trunca nem substitui. A pasta-pai já foi conferida por `secure_dir`.
fn secure_coordination_file(path: &Path) -> Result<(), DirError> {
    let descriptor = Descriptor::from_sddl(LOCK_DACL)?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0.0,
        bInheritHandle: false.into(),
    };
    // SAFETY: abre a própria entrada; o descritor e o caminho vivem durante a chamada.
    let handle = unsafe {
        CreateFileW(
            &HSTRING::from(path),
            FILE_GENERIC_READ.0 | WRITE_DAC.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            Some(&attributes),
            OPEN_ALWAYS,
            FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    }
    .map_err(|_| DirError::Open)?;
    let handle = Owned(handle);
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: handle válido e estrutura completa para receber os atributos.
    unsafe { GetFileInformationByHandle(handle.0, &mut info) }.map_err(|_| DirError::Open)?;
    if info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY.0 | FILE_ATTRIBUTE_REPARSE_POINT.0) != 0
        || info.nNumberOfLinks != 1
        || info.nFileSizeHigh != 0
        || info.nFileSizeLow != 0
        || !trusted_owner(handle.0)?
    {
        return Err(DirError::Untrusted);
    }
    // SAFETY: handle aberto com WRITE_DAC; o descritor permanece vivo.
    let status = unsafe {
        SetSecurityInfo(
            handle.0,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(descriptor.dacl()?),
            None,
        )
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(DirError::Protect)
    }
}

fn trusted_owner(handle: HANDLE) -> Result<bool, DirError> {
    let mut owner = PSID::default();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: handle aberto com READ_CONTROL; o descritor é liberado abaixo.
    let status = unsafe {
        GetSecurityInfo(
            handle,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            None,
            None,
            Some(&mut descriptor),
        )
    };
    if status != ERROR_SUCCESS {
        return Err(DirError::Open);
    }
    // SAFETY: `owner` aponta para dentro do descritor, ainda vivo.
    let trusted = unsafe {
        IsWellKnownSid(owner, WinLocalSystemSid).as_bool()
            || IsWellKnownSid(owner, WinBuiltinAdministratorsSid).as_bool()
    };
    // SAFETY: alocado pelo GetSecurityInfo e liberado uma vez só.
    unsafe {
        let _ = LocalFree(Some(HLOCAL(descriptor.0)));
    }
    Ok(trusted)
}

/// Registra a tarefa `\ARGOS\Atualizar`. O XML passa pela pasta protegida.
pub fn register_task(updates: &Path, updater: &Path) -> bool {
    let file = updates.join("tarefa.xml");
    let xml = task_xml(&updater.to_string_lossy());
    if std::fs::write(&file, utf16_with_bom(&xml)).is_err() {
        return false;
    }
    let registered = schtasks(&[
        OsStr::new("/Create"),
        OsStr::new("/F"),
        OsStr::new("/TN"),
        OsStr::new(TASK_NAME),
        OsStr::new("/XML"),
        file.as_os_str(),
    ]);
    let _ = std::fs::remove_file(&file);
    registered
}

pub fn unregister_task() -> bool {
    schtasks(&[
        OsStr::new("/Delete"),
        OsStr::new("/F"),
        OsStr::new("/TN"),
        OsStr::new(TASK_NAME),
    ])
}

fn schtasks(args: &[&OsStr]) -> bool {
    let Some(dir) = system_dir() else {
        return false;
    };
    Command::new(dir.join("schtasks.exe"))
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|status| status.success())
}

/// Apaga `C:\ProgramData\Argos` na desinstalação, só se for a pasta protegida de sempre.
pub fn remove_data(argos: &Path) -> bool {
    if std::fs::symlink_metadata(argos).is_err() {
        return true;
    }
    secure_dir(argos, false).is_ok() && std::fs::remove_dir_all(argos).is_ok()
}

/// `HKLM\SOFTWARE\Argos`, na visão de 64 bits.
struct Key(HKEY);

impl Key {
    fn open(access: REG_SAM_FLAGS) -> Option<Self> {
        let mut key = HKEY::default();
        // SAFETY: caminho constante; `key` recebe o handle aberto.
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                &HSTRING::from(REGISTRY_KEY),
                None,
                access | KEY_WOW64_64KEY,
                &mut key,
            )
        };
        (status == ERROR_SUCCESS).then_some(Self(key))
    }

    fn string(&self, name: &str) -> Option<String> {
        let mut buffer = vec![0u16; 4096];
        let mut bytes = u32::try_from(buffer.len() * 2).ok()?;
        // SAFETY: o buffer tem `bytes` bytes e o Windows escreve no máximo isso.
        let status = unsafe {
            RegGetValueW(
                self.0,
                PCWSTR::null(),
                &HSTRING::from(name),
                RRF_RT_REG_SZ,
                None,
                Some(buffer.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let text = &buffer[..(bytes as usize / 2).min(buffer.len())];
        let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        String::from_utf16(&text[..end]).ok()
    }

    fn set(&self, name: &str, value: &str) {
        let data: Vec<u8> = value
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        // SAFETY: `data` é REG_SZ em UTF-16 terminado em zero.
        unsafe {
            let _ = RegSetValueExW(self.0, &HSTRING::from(name), None, REG_SZ, Some(&data));
        }
    }

    fn delete(&self, name: &str) {
        // SAFETY: nome válido; valor ausente não é erro que importe.
        unsafe {
            let _ = RegDeleteValueW(self.0, &HSTRING::from(name));
        }
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: o handle veio do RegOpenKeyExW e é fechado uma vez só.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(test: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("argos-update-sys-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_shortcut_or_a_file_is_never_used_as_the_update_folder() {
        let dir = scratch("atalho");
        let target = dir.join("alvo");
        std::fs::create_dir(&target).unwrap();
        let link = dir.join("Atualizacoes");
        // Junção de pasta: um aluno cria sem administrador.
        let made = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(made.success());
        assert_eq!(secure_dir(&link, true), Err(DirError::Untrusted));
        assert_eq!(secure_dir(&link, false), Err(DirError::Untrusted));
        // A junção não foi seguida: o alvo continua com a permissão herdada.
        assert!(!remove_data(&link));
        assert!(target.exists());

        let file = dir.join("arquivo");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(secure_dir(&file, false), Err(DirError::Untrusted));
        let _ = std::fs::remove_dir(&link);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_machine_answers_without_failing() {
        // Sem instalação nesta máquina, nada de versão; a pasta comum existe.
        let host = WindowsHost::new().unwrap();
        let _ = host.installed_version();
        let _ = host.exam_in_progress();
        assert!(Dirs::locate().is_some_and(|dirs| dirs.argos.is_absolute()));
        assert!(system_dir().is_some_and(|dir| dir.join("msiexec.exe").exists()));
        assert!(!sessions().is_empty());
    }

    #[test]
    fn paths_compare_without_case_and_commands_are_quoted() {
        assert!(same_path(
            Path::new(r"C:\Program Files\ARGOS\argos-client.exe"),
            Path::new(r"c:\program files\argos\ARGOS-CLIENT.EXE")
        ));
        assert_eq!(
            quoted(Path::new(r"C:\Program Files\ARGOS\argos-client.exe")),
            OsString::from(r#""C:\Program Files\ARGOS\argos-client.exe""#)
        );
    }
}
