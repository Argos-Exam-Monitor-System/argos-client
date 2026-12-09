//! Modo Processos no Windows (SPEC-007, seção 7.2).
//!
//! A varredura leve é uma chamada só ao sistema e não abre processo nenhum. Caminho
//! e linha de comando exigem abrir o processo, e por isso são lidos só do processo
//! novo. Nome original e tipo do executável são lidos uma vez por arquivo.
//!
//! A assinatura digital não é lida: conferi-la obriga o Windows a ler o arquivo
//! inteiro e levava segundos na partida do monitoramento (SPEC-007, D-06).

use std::{
    collections::HashMap,
    fs,
    io::{Read, Seek, SeekFrom},
    time::SystemTime,
};

use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows::Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation};
use windows::Win32::Foundation::{
    CloseHandle, FILETIME, HANDLE, STATUS_INFO_LENGTH_MISMATCH, UNICODE_STRING,
};
use windows::Win32::Storage::FileSystem::{
    FILE_VER_GET_NEUTRAL, GetFileVersionInfoExW, GetFileVersionInfoSizeExW, VerQueryValueW,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::System::WindowsProgramming::SYSTEM_PROCESS_INFORMATION;
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

use crate::{CollectError, ProcessFacts, ProcessSeen};

/// Tamanho inicial da lista de processos; cresce se o sistema pedir mais.
const SCAN_BYTES: usize = 1 << 20;
/// Teto do Windows para caminho e linha de comando, em unidades UTF-16.
const TEXT_UNITS: usize = 32_768;
/// Teto do recurso de versão lido de um executável.
const VERSION_LIMIT: u32 = 4 << 20;
/// Subsistema de console no cabeçalho do executável.
const IMAGE_SUBSYSTEM_WINDOWS_CUI: u16 = 3;
/// Posição do instante de criação dentro do trecho reservado da entrada de processo.
const CREATE_TIME: std::ops::Range<usize> = 24..32;

fn failure() -> CollectError {
    CollectError("não foi possível ler a lista de processos".into())
}

/// Unidades UTF-16 que o sistema deixou dentro do próprio buffer; `None` se o
/// trecho informado sair dele.
fn units_inside(buffer: &[u64], start: *const u16, bytes: usize) -> Option<&[u16]> {
    let base = buffer.as_ptr() as usize;
    let offset = (start as usize).checked_sub(base)?;
    let end = offset.checked_add(bytes)?;
    if end > std::mem::size_of_val(buffer) || !offset.is_multiple_of(2) {
        return None;
    }
    // SAFETY: o trecho fica inteiro dentro de `buffer`, alinhado a 2 bytes; qualquer
    // sequência de bytes é um `u16` válido e a fatia não vive mais que o buffer.
    Some(unsafe {
        std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>().add(offset).cast(), bytes / 2)
    })
}

/// Lista leve de todos os processos, inclusive os de outras sessões.
pub(crate) fn scan() -> Result<Vec<ProcessSeen>, CollectError> {
    let mut bytes = SCAN_BYTES;
    // A lista pode crescer entre a pergunta e a resposta: repete com folga.
    for _ in 0..6 {
        let mut buffer = vec![0u64; bytes.div_ceil(8)];
        let size =
            u32::try_from(std::mem::size_of_val(buffer.as_slice())).map_err(|_| failure())?;
        let mut needed = 0u32;
        // SAFETY: `buffer` tem `size` bytes e vive durante a chamada.
        let status = unsafe {
            NtQuerySystemInformation(
                SystemProcessInformation,
                buffer.as_mut_ptr().cast(),
                size,
                &mut needed,
            )
        };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            bytes = (needed as usize).max(size as usize) + (256 << 10);
            continue;
        }
        if status.is_err() {
            return Err(failure());
        }
        return Ok(entries(&buffer));
    }
    Err(failure())
}

fn entries(buffer: &[u64]) -> Vec<ProcessSeen> {
    let size = std::mem::size_of_val(buffer);
    let header = size_of::<SYSTEM_PROCESS_INFORMATION>();
    let mut found = Vec::with_capacity(512);
    let mut offset = 0usize;
    while offset.is_multiple_of(align_of::<SYSTEM_PROCESS_INFORMATION>())
        && offset.checked_add(header).is_some_and(|end| end <= size)
    {
        // SAFETY: a entrada inteira cabe em `buffer`, na posição alinhada que a
        // estrutura pede; o sistema preencheu o trecho.
        let entry = unsafe {
            &*buffer
                .as_ptr()
                .cast::<u8>()
                .add(offset)
                .cast::<SYSTEM_PROCESS_INFORMATION>()
        };
        let pid = entry.UniqueProcessId.0 as usize as u32;
        // O pid 0 é o tempo ocioso do processador, não um programa.
        if pid != 0 {
            let name = units_inside(
                buffer,
                entry.ImageName.Buffer.0,
                usize::from(entry.ImageName.Length),
            )
            .map(String::from_utf16_lossy)
            .unwrap_or_default();
            let parent = entry.Reserved2 as usize as u32;
            let mut started = [0u8; 8];
            started.copy_from_slice(&entry.Reserved1[CREATE_TIME]);
            found.push(ProcessSeen {
                pid,
                parent_pid: (parent != 0).then_some(parent),
                name,
                started_at: u64::from_le_bytes(started),
            });
        }
        if entry.NextEntryOffset == 0 {
            break;
        }
        offset += entry.NextEntryOffset as usize;
    }
    found
}

/// Processo aberto só para consulta; fecha ao sair de escopo.
pub(crate) struct Process(HANDLE);

impl Process {
    /// `None` para processo que já saiu, de outro usuário ou protegido.
    pub(crate) fn open(pid: u32) -> Option<Self> {
        // SAFETY: pede só consulta limitada; o identificador é fechado no `Drop`.
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
            .ok()
            .map(Self)
    }

    fn started_at(&self) -> Option<u64> {
        let mut times = [FILETIME::default(); 4];
        let [created, exited, kernel, user] = &mut times;
        // SAFETY: os quatro destinos vivem durante a chamada.
        unsafe { GetProcessTimes(self.0, created, exited, kernel, user) }.ok()?;
        Some(u64::from(times[0].dwHighDateTime) << 32 | u64::from(times[0].dwLowDateTime))
    }

    pub(crate) fn path(&self) -> Option<String> {
        let mut buffer = vec![0u16; TEXT_UNITS];
        let mut size = u32::try_from(buffer.len()).ok()?;
        // SAFETY: `buffer` tem `size` unidades e vive durante a chamada.
        unsafe {
            QueryFullProcessImageNameW(
                self.0,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut size,
            )
        }
        .ok()?;
        let path = String::from_utf16_lossy(buffer.get(..size as usize)?);
        (!path.is_empty()).then_some(path)
    }

    fn command_line(&self) -> Option<String> {
        // O sistema devolve o cabeçalho do texto seguido do próprio texto.
        let mut buffer = vec![0u64; (TEXT_UNITS * 2 + 64).div_ceil(8)];
        let size = u32::try_from(std::mem::size_of_val(buffer.as_slice())).ok()?;
        let mut needed = 0u32;
        // SAFETY: `buffer` tem `size` bytes e vive durante a chamada.
        let status = unsafe {
            NtQueryInformationProcess(
                self.0,
                ProcessCommandLineInformation,
                buffer.as_mut_ptr().cast(),
                size,
                &mut needed,
            )
        };
        if status.is_err() {
            return None;
        }
        // SAFETY: `buffer` é maior que o cabeçalho e alinhado a 8 bytes.
        let header = unsafe { &*buffer.as_ptr().cast::<UNICODE_STRING>() };
        let line = units_inside(&buffer, header.Buffer.0, usize::from(header.Length))?;
        (!line.is_empty()).then(|| String::from_utf16_lossy(line))
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: o identificador veio do `OpenProcess` e só é fechado aqui.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// O que se lê do arquivo do executável, e não do processo.
#[derive(Clone, Default)]
pub(crate) struct ExecutableFacts {
    pub original_name: Option<String>,
    pub console: bool,
}

/// Tamanho e data de modificação: se mudarem, o executável é lido de novo.
type Stamp = (u64, Option<SystemTime>);

/// Guarda a leitura de cada executável pela chave caminho, tamanho e data de
/// modificação: o mesmo programa abre muitas vezes.
#[derive(Default)]
pub(crate) struct Executables {
    known: HashMap<String, (Stamp, ExecutableFacts)>,
}

impl Executables {
    pub(crate) fn facts(&mut self, path: &str) -> ExecutableFacts {
        let Ok(file) = fs::metadata(path) else {
            return ExecutableFacts::default();
        };
        let stamp = (file.len(), file.modified().ok());
        let key = path.to_lowercase();
        if let Some((known, facts)) = self.known.get(&key)
            && *known == stamp
        {
            return facts.clone();
        }
        let facts = ExecutableFacts {
            original_name: original_name(path),
            console: subsystem(path) == Some(IMAGE_SUBSYSTEM_WINDOWS_CUI),
        };
        self.known.insert(key, (stamp, facts.clone()));
        facts
    }
}

/// Dados dos processos novos, na ordem recebida. Fica vazio o do processo que já
/// saiu, que não pode ser aberto ou cujo pid passou para outro processo entre a
/// varredura e esta leitura.
pub(crate) fn facts(executables: &mut Executables, processes: &[ProcessSeen]) -> Vec<ProcessFacts> {
    processes
        .iter()
        .map(|process| {
            let Some(handle) = Process::open(process.pid) else {
                return ProcessFacts::default();
            };
            if handle.started_at() != Some(process.started_at) {
                return ProcessFacts::default();
            }
            let path = handle.path();
            let executable = path
                .as_deref()
                .map(|path| executables.facts(path))
                .unwrap_or_default();
            ProcessFacts {
                command_line: handle.command_line(),
                path,
                original_name: executable.original_name,
                console: executable.console,
            }
        })
        .collect()
}

/// Valor do recurso de versão, dentro do próprio bloco.
fn version_value(block: &[u64], key: PCWSTR) -> Option<(*const u16, usize)> {
    let mut value = std::ptr::null_mut();
    let mut length = 0u32;
    // SAFETY: `block` é o recurso de versão lido logo antes; `key` termina em nulo.
    let found = unsafe { VerQueryValueW(block.as_ptr().cast(), key, &mut value, &mut length) };
    (found.as_bool() && !value.is_null() && length > 0)
        .then_some((value.cast_const().cast(), length as usize))
}

/// Nome original gravado pelo fabricante: não muda quando o arquivo é renomeado.
/// Lê o recurso do próprio executável. A leitura padrão do Windows troca esse
/// recurso pelo do arquivo de idioma, quando existe, e devolveria `cmd.exe.mui`.
fn original_name(path: &str) -> Option<String> {
    let file = HSTRING::from(path);
    let mut unused = 0u32;
    // SAFETY: `file` termina em nulo e vive durante as duas chamadas.
    let size = unsafe { GetFileVersionInfoSizeExW(FILE_VER_GET_NEUTRAL, &file, &mut unused) };
    if size == 0 || size > VERSION_LIMIT {
        return None;
    }
    let mut block = vec![0u64; (size as usize).div_ceil(8)];
    // SAFETY: `block` tem ao menos `size` bytes.
    unsafe {
        GetFileVersionInfoExW(
            FILE_VER_GET_NEUTRAL,
            &file,
            None,
            size,
            block.as_mut_ptr().cast(),
        )
    }
    .ok()?;

    // O recurso lista os idiomas em que foi gravado; os três fixos cobrem o
    // executável que não traz essa lista.
    let mut languages: Vec<(u16, u16)> = version_value(&block, w!(r"\VarFileInfo\Translation"))
        .and_then(|(start, bytes)| units_inside(&block, start, bytes))
        .map(|units| {
            units
                .as_chunks::<2>()
                .0
                .iter()
                .map(|[language, page]| (*language, *page))
                .collect()
        })
        .unwrap_or_default();
    languages.extend([(0x0409, 0x04B0), (0x0409, 0x04E4), (0x0000, 0x04B0)]);
    languages.into_iter().find_map(|(language, page)| {
        let key = HSTRING::from(format!(
            r"\StringFileInfo\{language:04x}{page:04x}\OriginalFilename"
        ));
        let (start, units) = version_value(&block, PCWSTR(key.as_ptr()))?;
        let text = units_inside(&block, start, units.checked_mul(2)?)?;
        let end = text
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(text.len());
        let name = String::from_utf16_lossy(&text[..end]).trim().to_owned();
        (!name.is_empty()).then_some(name)
    })
}

/// Subsistema declarado no cabeçalho do executável (console ou janela).
fn subsystem(path: &str) -> Option<u16> {
    let mut file = fs::File::open(path).ok()?;
    let mut dos = [0u8; 64];
    file.read_exact(&mut dos).ok()?;
    if &dos[..2] != b"MZ" {
        return None;
    }
    let header = u32::from_le_bytes([dos[60], dos[61], dos[62], dos[63]]);
    file.seek(SeekFrom::Start(u64::from(header))).ok()?;
    // Marca (4 bytes), cabeçalho do arquivo (20) e o opcional até o subsistema (68 + 2).
    let mut head = [0u8; 94];
    file.read_exact(&mut head).ok()?;
    if &head[..4] != b"PE\0\0" {
        return None;
    }
    Some(u16::from_le_bytes([head[92], head[93]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn own() -> ProcessSeen {
        let pid = std::process::id();
        scan()
            .unwrap()
            .into_iter()
            .find(|process| process.pid == pid)
            .unwrap()
    }

    fn system32(file: &str) -> String {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        format!(r"{root}\System32\{file}")
    }

    #[test]
    fn scan_lists_this_process_with_parent_and_start() {
        let own = own();
        let executable = std::env::current_exe().unwrap();
        let file = executable.file_name().unwrap().to_string_lossy();
        assert!(own.name.eq_ignore_ascii_case(&file));
        assert!(own.parent_pid.is_some());
        assert!(own.started_at > 0);
    }

    #[test]
    fn scan_twice_keeps_the_identity_of_a_running_process() {
        assert!(own() == own());
        // Só a forma: nenhum nome ou caminho de outro processo é impresso.
        let list = scan().unwrap();
        assert!(list.len() > 10);
        assert!(list.iter().all(|process| process.pid != 0));
    }

    #[test]
    fn facts_of_this_process_bring_path_and_command_line() {
        let facts = facts(&mut Executables::default(), &[own()]).remove(0);
        let executable = std::env::current_exe().unwrap();
        let path = facts.path.unwrap();
        assert!(path.eq_ignore_ascii_case(&executable.to_string_lossy()));
        assert!(facts.command_line.is_some_and(|line| !line.is_empty()));
        // O executável de teste do Rust é um programa de console.
        assert!(facts.console);
    }

    #[test]
    fn facts_are_empty_when_the_pid_now_belongs_to_another_process() {
        let stale = ProcessSeen {
            started_at: 1,
            ..own()
        };
        let gone = ProcessSeen {
            pid: u32::MAX - 3,
            ..own()
        };
        // A ordem da resposta é a do pedido, com o que não pôde ser lido vazio.
        let read = facts(&mut Executables::default(), &[stale, own(), gone]);
        assert_eq!(read.len(), 3);
        assert!(read[0] == ProcessFacts::default());
        assert!(read[1].path.is_some());
        assert!(read[2] == ProcessFacts::default());
    }

    #[test]
    fn original_name_comes_from_the_version_resource() {
        // O nome é o do executável, e não o do arquivo de idioma (`cmd.exe.mui`).
        let name = original_name(&system32("cmd.exe")).unwrap();
        assert!(name.eq_ignore_ascii_case("cmd.exe"));
        let name = original_name(&system32("PING.EXE")).unwrap();
        assert!(name.eq_ignore_ascii_case("ping.exe"));
        assert_eq!(original_name(&system32("drivers\\etc\\hosts")), None);
    }

    #[test]
    fn subsystem_tells_console_from_window_programs() {
        assert_eq!(
            subsystem(&system32("cmd.exe")),
            Some(IMAGE_SUBSYSTEM_WINDOWS_CUI)
        );
        assert_ne!(
            subsystem(&system32("notepad.exe")),
            Some(IMAGE_SUBSYSTEM_WINDOWS_CUI)
        );
        assert_eq!(subsystem(&system32("drivers\\etc\\hosts")), None);
    }

    #[test]
    fn executable_facts_are_read_once_per_file() {
        let mut executables = Executables::default();
        let path = system32("cmd.exe");
        let first = executables.facts(&path);
        assert!(first.console && first.original_name.is_some());
        assert_eq!(executables.known.len(), 1);
        executables.facts(&path.to_uppercase());
        assert_eq!(executables.known.len(), 1);
        let missing = executables.facts(r"C:\argos-inexistente\nada.exe");
        assert!(missing.original_name.is_none() && !missing.console);
        assert_eq!(executables.known.len(), 1);
    }
}
