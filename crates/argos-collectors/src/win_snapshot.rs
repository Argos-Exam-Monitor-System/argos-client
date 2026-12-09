//! Dados do inventário inicial lidos direto do Windows, sem processo auxiliar.
//!
//! São só leituras locais. Dado obrigatório que o sistema não entregar vira erro:
//! o inventário não segue pela metade. Valor de proxy ausente no registro é o
//! caso normal e vira `None`.

use crate::CollectError;
use argos_common::{MonitorInfo, NetworkInfo, NetworkInterface, ProxyInfo};
use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
use windows::Wdk::System::SystemServices::RtlGetVersion;
use windows::Win32::Foundation::{
    ERROR_BUFFER_OVERFLOW, ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_NO_DATA, ERROR_SUCCESS,
    LPARAM, RECT,
};
use windows::Win32::Graphics::Gdi::{
    DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW,
    HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
    GAA_FLAG_SKIP_UNICAST, GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_ROUTINE_FLAGS, RRF_RT_REG_BINARY,
    RRF_RT_REG_DWORD, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY, RegGetValueW,
};
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
use windows::Win32::System::WindowsProgramming::{GetComputerNameW, GetUserNameW};
use windows::Win32::UI::Shell::{
    FOLDERID_LocalAppData, FOLDERID_Profile, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
};
use windows::core::{BOOL, GUID, PCWSTR, PWSTR, w};

/// O que o Windows informa antes da leitura das extensões e dos processos.
pub(crate) struct Raw {
    pub machine_guid: String,
    pub hostname: String,
    pub windows_user: String,
    pub os: String,
    pub profile: PathBuf,
    pub local_appdata: PathBuf,
    pub monitors: Vec<MonitorInfo>,
    pub network: NetworkInfo,
    pub proxy: ProxyInfo,
}

const INTERNET_SETTINGS: PCWSTR =
    w!(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings");
const CONNECTIONS: PCWSTR =
    w!(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings\Connections");
/// Teto de um valor do registro lido aqui; nenhum dos valores usados chega perto.
const REGISTRY_LIMIT: u32 = 64 * 1024;
const MONITORINFOF_PRIMARY: u32 = 1;
const AF_UNSPEC: u32 = 0;

fn failure() -> CollectError {
    CollectError("não foi possível obter o inventário inicial completo; tente novamente".into())
}

/// Texto até o primeiro terminador nulo.
fn text(units: &[u16]) -> String {
    let end = units.iter().position(|u| *u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

/// Bytes de um valor do registro; `None` quando a chave ou o valor não existe.
fn registry(
    root: HKEY,
    key: PCWSTR,
    name: PCWSTR,
    kind: REG_ROUTINE_FLAGS,
) -> Result<Option<Vec<u8>>, CollectError> {
    // Pergunta o tamanho e depois lê; repete se o valor crescer entre as duas chamadas.
    for _ in 0..3 {
        let mut size = 0u32;
        // SAFETY: sem buffer de saída; `size` vive durante a chamada.
        let status = unsafe { RegGetValueW(root, key, name, kind, None, None, Some(&mut size)) };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if status != ERROR_SUCCESS || size > REGISTRY_LIMIT {
            return Err(failure());
        }
        let mut buffer = vec![0u8; size as usize];
        // SAFETY: `buffer` tem exatamente `size` bytes e vive durante a chamada.
        let status = unsafe {
            RegGetValueW(
                root,
                key,
                name,
                kind,
                None,
                Some(buffer.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if status == ERROR_MORE_DATA {
            continue;
        }
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if status != ERROR_SUCCESS {
            return Err(failure());
        }
        buffer.truncate(size as usize);
        return Ok(Some(buffer));
    }
    Err(failure())
}

fn registry_text(
    root: HKEY,
    key: PCWSTR,
    name: PCWSTR,
    view: REG_ROUTINE_FLAGS,
) -> Result<Option<String>, CollectError> {
    let kind = REG_ROUTINE_FLAGS(RRF_RT_REG_SZ.0 | RRF_RT_REG_EXPAND_SZ.0 | view.0);
    Ok(registry(root, key, name, kind)?.map(|bytes| {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        text(&units)
    }))
}

fn registry_dword(root: HKEY, key: PCWSTR, name: PCWSTR) -> Result<Option<u32>, CollectError> {
    Ok(registry(root, key, name, RRF_RT_REG_DWORD)?
        .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
        .map(u32::from_le_bytes))
}

fn hostname() -> Result<String, CollectError> {
    let mut buffer = [0u16; 64];
    let mut size = buffer.len() as u32;
    // SAFETY: `size` informa a capacidade de `buffer`; ambos vivem durante a chamada.
    unsafe { GetComputerNameW(Some(PWSTR(buffer.as_mut_ptr())), &mut size) }
        .map_err(|_| failure())?;
    Ok(text(&buffer))
}

/// Usuário do Windows desta sessão, o mesmo enviado no pedido de ingresso. Serve
/// para a retomada sem rede só valer para quem fez o ingresso (SPEC-015, 7.1).
pub fn current_windows_user() -> Option<String> {
    user().ok().filter(|name| !name.is_empty())
}

fn user() -> Result<String, CollectError> {
    // UNLEN (256) mais o terminador.
    let mut buffer = [0u16; 257];
    let mut size = buffer.len() as u32;
    // SAFETY: `size` informa a capacidade de `buffer`; ambos vivem durante a chamada.
    unsafe { GetUserNameW(Some(PWSTR(buffer.as_mut_ptr())), &mut size) }.map_err(|_| failure())?;
    Ok(text(&buffer))
}

/// Versão real do sistema, no formato que o inventário já enviava
/// (`Microsoft Windows NT 10.0.26100.0`). `RtlGetVersion` não depende do manifesto do executável.
fn os() -> Result<String, CollectError> {
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: estrutura com o tamanho preenchido, viva durante a chamada.
    if unsafe { RtlGetVersion(&mut version) }.is_err() {
        return Err(failure());
    }
    Ok(format!(
        "Microsoft Windows NT {}.{}.{}.0",
        version.dwMajorVersion, version.dwMinorVersion, version.dwBuildNumber
    ))
}

/// Pastas `%LOCALAPPDATA%` e do usuário, perguntadas ao Windows: nenhuma variável
/// de ambiente muda o que o cliente lê.
pub(crate) fn user_folders() -> Result<(PathBuf, PathBuf), CollectError> {
    Ok((folder(&FOLDERID_LocalAppData)?, folder(&FOLDERID_Profile)?))
}

fn folder(id: &GUID) -> Result<PathBuf, CollectError> {
    // SAFETY: `id` é uma constante válida; o texto devolvido é liberado logo abaixo.
    let path = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.map_err(|_| failure())?;
    // SAFETY: `path` veio do sistema, termina em nulo e só é liberado depois da cópia.
    let copy = unsafe {
        let copy = OsString::from_wide(path.as_wide());
        CoTaskMemFree(Some(path.0.cast_const().cast()));
        copy
    };
    if copy.is_empty() {
        return Err(failure());
    }
    Ok(PathBuf::from(copy))
}

fn monitor(handle: HMONITOR) -> Option<MonitorInfo> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `info` tem o tamanho declarado em `cbSize` e vive durante a chamada.
    if !unsafe { GetMonitorInfoW(handle, (&raw mut info).cast()) }.as_bool() {
        return None;
    }
    let area = info.monitorInfo.rcMonitor;
    let mut width = u32::try_from(area.right - area.left).ok()?;
    let mut height = u32::try_from(area.bottom - area.top).ok()?;
    // A área acima é reduzida pela escala da tela quando o processo não declara DPI.
    // O modo de vídeo atual traz os pixels reais em qualquer caso.
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // SAFETY: `szDevice` termina em nulo; `mode` tem o tamanho declarado em `dmSize`.
    let current = unsafe {
        EnumDisplaySettingsW(
            PCWSTR(info.szDevice.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut mode,
        )
    };
    if current.as_bool() && mode.dmPelsWidth > 0 && mode.dmPelsHeight > 0 {
        width = mode.dmPelsWidth;
        height = mode.dmPelsHeight;
    }
    Some(MonitorInfo {
        id: text(&info.szDevice),
        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        width,
        height,
    })
}

unsafe extern "system" fn each_monitor(
    handle: HMONITOR,
    _: HDC,
    _: *mut RECT,
    found: LPARAM,
) -> BOOL {
    // SAFETY: `found` é o endereço da lista criada em `monitors`, que fica viva e
    // sem outro acesso enquanto a enumeração, síncrona, não retorna.
    let found = unsafe { &mut *(found.0 as *mut Vec<Option<MonitorInfo>>) };
    found.push(monitor(handle));
    true.into()
}

fn monitors() -> Result<Vec<MonitorInfo>, CollectError> {
    let mut found: Vec<Option<MonitorInfo>> = Vec::new();
    // SAFETY: a função de retorno só usa `found` durante esta chamada.
    let done = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(each_monitor),
            LPARAM(&raw mut found as isize),
        )
    };
    if !done.as_bool() {
        return Err(failure());
    }
    // Monitor que não pôde ser descrito invalida o inventário, em vez de sumir dele.
    found
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or_else(failure)
}

/// Nome do tipo de interface, igual ao já enviado nos inventários anteriores
/// (`NetworkInterfaceType` do .NET em minúsculas). Tipo fora da lista segue como número.
fn interface_type(kind: u32) -> String {
    let name = match kind {
        1 => "unknown",
        6 => "ethernet",
        9 => "tokenring",
        15 => "fddi",
        20 => "basicisdn",
        21 => "primaryisdn",
        23 => "ppp",
        24 => "loopback",
        26 => "ethernet3megabit",
        28 => "slip",
        37 => "atm",
        48 => "genericmodem",
        62 => "fastethernett",
        63 => "isdn",
        69 => "fastethernetfx",
        71 => "wireless80211",
        94 => "asymmetricdsl",
        95 => "rateadaptdsl",
        96 => "symmetricdsl",
        97 => "veryhighspeeddsl",
        114 => "ipoveratm",
        117 => "gigabitethernet",
        131 => "tunnel",
        143 => "multiratesymmetricdsl",
        144 => "highperformanceserialbus",
        237 => "wman",
        243 => "wwanpp",
        244 => "wwanpp2",
        other => return other.to_string(),
    };
    name.into()
}

fn interfaces() -> Result<Vec<NetworkInterface>, CollectError> {
    // Só nome, tipo e estado interessam; endereços não são pedidos nem lidos.
    let flags = GAA_FLAG_SKIP_UNICAST
        | GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 16 * 1024u32;
    for _ in 0..4 {
        // `u64` dá ao buffer o alinhamento que a estrutura exige.
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        // SAFETY: `buffer` tem pelo menos `size` bytes e vive durante a chamada.
        let status = unsafe {
            GetAdaptersAddresses(
                AF_UNSPEC,
                flags,
                None,
                Some(buffer.as_mut_ptr().cast()),
                &mut size,
            )
        };
        if status == ERROR_BUFFER_OVERFLOW.0 {
            continue;
        }
        if status == ERROR_NO_DATA.0 {
            return Ok(Vec::new());
        }
        if status != ERROR_SUCCESS.0 {
            return Err(failure());
        }
        let mut found = Vec::new();
        let mut next = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        while !next.is_null() {
            // SAFETY: a lista encadeada aponta para dentro de `buffer`, preenchido
            // pelo sistema e vivo até o fim deste bloco.
            let adapter = unsafe { &*next };
            let name = if adapter.FriendlyName.is_null() {
                String::new()
            } else {
                // SAFETY: texto terminado em nulo dentro de `buffer`.
                String::from_utf16_lossy(unsafe { adapter.FriendlyName.as_wide() })
            };
            found.push(NetworkInterface {
                name,
                r#type: interface_type(adapter.IfType),
                connected: adapter.OperStatus == IfOperStatusUp,
            });
            next = adapter.Next;
        }
        return Ok(found);
    }
    Err(failure())
}

fn proxy() -> Result<ProxyInfo, CollectError> {
    let none = REG_ROUTINE_FLAGS(0);
    let enabled =
        registry_dword(HKEY_CURRENT_USER, INTERNET_SETTINGS, w!("ProxyEnable"))?.unwrap_or(0) != 0;
    let server = registry_text(
        HKEY_CURRENT_USER,
        INTERNET_SETTINGS,
        w!("ProxyServer"),
        none,
    )?;
    let auto_config_url = registry_text(
        HKEY_CURRENT_USER,
        INTERNET_SETTINGS,
        w!("AutoConfigURL"),
        none,
    )?;
    // Byte 8, bit 8: "Detectar automaticamente as configurações".
    let auto_detect = registry(
        HKEY_CURRENT_USER,
        CONNECTIONS,
        w!("DefaultConnectionSettings"),
        RRF_RT_REG_BINARY,
    )?
    .and_then(|bytes| bytes.get(8).copied())
    .is_some_and(|flags| flags & 8 != 0);
    Ok(ProxyInfo {
        enabled: enabled
            || auto_detect
            || auto_config_url.as_deref().is_some_and(|v| !v.is_empty()),
        server,
        auto_config_url,
    })
}

pub(crate) fn read() -> Result<Raw, CollectError> {
    // O identificador da máquina fica na visão de 64 bits do registro.
    let machine_guid = registry_text(
        HKEY_LOCAL_MACHINE,
        w!(r"SOFTWARE\Microsoft\Cryptography"),
        w!("MachineGuid"),
        RRF_SUBKEY_WOW6464KEY,
    )?
    .ok_or_else(failure)?;
    Ok(Raw {
        machine_guid,
        hostname: hostname()?,
        windows_user: user()?,
        os: os()?,
        profile: folder(&FOLDERID_Profile)?,
        local_appdata: folder(&FOLDERID_LocalAppData)?,
        monitors: monitors()?,
        network: NetworkInfo {
            interfaces: interfaces()?,
        },
        proxy: proxy()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_types_keep_the_names_already_in_use() {
        assert_eq!(interface_type(6), "ethernet");
        assert_eq!(interface_type(71), "wireless80211");
        assert_eq!(interface_type(24), "loopback");
        assert_eq!(interface_type(131), "tunnel");
        assert_eq!(interface_type(53), "53");
    }

    #[test]
    fn text_stops_at_the_terminator() {
        let units: Vec<u16> = "ação\0lixo".encode_utf16().collect();
        assert_eq!(text(&units), "ação");
        assert_eq!(text(&[]), "");
    }

    #[test]
    fn missing_registry_value_is_absent_and_not_an_error() {
        let value = registry_text(
            HKEY_CURRENT_USER,
            INTERNET_SETTINGS,
            w!("ArgosValorQueNaoExiste"),
            REG_ROUTINE_FLAGS(0),
        );
        assert!(matches!(value, Ok(None)));
        let key = registry_dword(
            HKEY_CURRENT_USER,
            w!(r"Software\Argos\ChaveQueNaoExiste"),
            w!("Valor"),
        );
        assert!(matches!(key, Ok(None)));
    }

    /// Lê a máquina de verdade; confere só a forma, sem imprimir nenhum valor.
    #[test]
    fn this_machine_yields_a_complete_snapshot() {
        let raw = read().unwrap();
        assert_eq!(raw.machine_guid.trim().len(), 36);
        assert!(!raw.hostname.is_empty());
        assert!(!raw.windows_user.is_empty() && !raw.windows_user.contains('\\'));
        assert!(raw.os.starts_with("Microsoft Windows NT ") && raw.os.chars().count() <= 50);
        assert!(raw.profile.is_absolute() && raw.local_appdata.is_absolute());
        assert!(
            raw.monitors
                .iter()
                .all(|m| !m.id.is_empty() && m.width > 0 && m.height > 0)
        );
        assert!(raw.monitors.iter().filter(|m| m.primary).count() <= 1);
        assert!(raw.network.interfaces.iter().all(|i| !i.r#type.is_empty()));
    }
}
