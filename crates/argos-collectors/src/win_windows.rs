//! Modo Janelas no Windows (SPEC-007, seção 7.4): janela em foco, janelas que
//! pediram para ficar fora da captura e processos com janela.

use std::collections::HashMap;

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, GW_OWNER, GetClassNameW, GetForegroundWindow, GetShellWindow,
    GetWindow, GetWindowDisplayAffinity, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible,
};
use windows::core::{BOOL, PCWSTR, w};

use crate::win_browser::BrowserWindow;
use crate::win_processes::Process;
use crate::{BrowserKind, ConcealedWindow, DesktopSeen, WindowSeen};

/// Moldura que o Windows põe em volta de aplicativo empacotado (Calculadora, Fotos...).
const APP_FRAME: &str = "ApplicationFrameWindow";
/// Classe das janelas do Chrome, do Edge e dos programas feitos com o Chromium.
const BROWSER_FRAME: &str = "Chrome_WidgetWin_1";

fn pid_of(window: HWND) -> Option<u32> {
    let mut pid = 0u32;
    // SAFETY: `pid` vive durante a chamada; janela inexistente devolve zero.
    let thread = unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    (thread != 0 && pid != 0).then_some(pid)
}

fn class_of(window: HWND) -> String {
    let mut name = [0u16; 256];
    // SAFETY: o buffer vive durante a chamada.
    let length = unsafe { GetClassNameW(window, &mut name) };
    String::from_utf16_lossy(&name[..usize::try_from(length).unwrap_or(0)])
}

/// Título guardado pelo sistema; a leitura não envia mensagem à janela.
fn title_of(window: HWND) -> String {
    let mut title = [0u16; 1024];
    // SAFETY: o buffer vive durante a chamada.
    let length = unsafe { GetWindowTextW(window, &mut title) };
    String::from_utf16_lossy(&title[..usize::try_from(length).unwrap_or(0)])
}

/// Processo do programa dono da janela. Em aplicativo empacotado a moldura é do
/// `ApplicationFrameHost.exe` e o programa é dono da janela de dentro.
fn program_pid(window: HWND, owner: u32) -> u32 {
    if class_of(window) != APP_FRAME {
        return owner;
    }
    // SAFETY: os textos terminam em nulo; janela inexistente só devolve erro.
    let inner = unsafe {
        FindWindowExW(
            Some(window),
            None,
            w!("Windows.UI.Core.CoreWindow"),
            PCWSTR::null(),
        )
    };
    inner.ok().and_then(pid_of).unwrap_or(owner)
}

/// Nome pelo que a última varredura viu; para processo mais novo que ela, pelo caminho.
fn name_of(names: &HashMap<u32, String>, pid: u32) -> Option<String> {
    names.get(&pid).cloned().or_else(|| {
        let path = Process::open(pid)?.path()?;
        Some(path.rsplit('\\').next()?.to_owned())
    })
}

pub(crate) fn focused(names: &HashMap<u32, String>) -> Option<WindowSeen> {
    // SAFETY: sem argumentos; devolve nulo quando nenhuma janela tem o foco.
    let window = unsafe { GetForegroundWindow() };
    if window.0.is_null() {
        return None;
    }
    let pid = program_pid(window, pid_of(window)?);
    Some(WindowSeen {
        handle: window.0 as usize as u64,
        pid,
        process_name: name_of(names, pid),
        title: title_of(window),
    })
}

unsafe extern "system" fn each_window(window: HWND, list: LPARAM) -> BOOL {
    // SAFETY: `list` é o endereço do vetor de `top_level`, vivo durante a enumeração.
    let list = unsafe { &mut *(list.0 as *mut Vec<HWND>) };
    list.push(window);
    true.into()
}

fn top_level() -> Vec<HWND> {
    let mut list: Vec<HWND> = Vec::with_capacity(512);
    // SAFETY: a função só é chamada durante o `EnumWindows`, com o vetor ainda vivo.
    let _ = unsafe { EnumWindows(Some(each_window), LPARAM(&raw mut list as isize)) };
    list
}

/// Janelas principais dos navegadores (SPEC-009, 7.2): de um processo do Chrome ou
/// do Edge, com a classe das janelas deles, visíveis e sem dona. Menus, dicas e a
/// lista de sugestões da barra têm dona. A janela minimizada ou atrás de outra conta.
pub(crate) fn browser_windows(browsers: &HashMap<u32, BrowserKind>) -> Vec<BrowserWindow> {
    if browsers.is_empty() {
        return Vec::new();
    }
    top_level()
        .into_iter()
        .filter_map(|window| {
            let pid = pid_of(window)?;
            let browser = *browsers.get(&pid)?;
            // SAFETY: consultas de estado; janela que já fechou devolve falso e erro.
            let main = unsafe {
                IsWindowVisible(window).as_bool() && GetWindow(window, GW_OWNER).is_err()
            };
            (main && class_of(window) == BROWSER_FRAME).then_some(BrowserWindow {
                handle: window.0 as usize as u64,
                pid,
                browser,
            })
        })
        .collect()
}

/// Janela que o Windows não está desenhando (outra área de trabalho, aplicativo suspenso).
fn cloaked(window: HWND) -> bool {
    let mut value = 0u32;
    // SAFETY: o destino tem os 4 bytes informados.
    unsafe { DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut value).cast(), 4) }.is_ok()
        && value != 0
}

pub(crate) fn desktop(names: &HashMap<u32, String>) -> DesktopSeen {
    let mut seen = DesktopSeen {
        focused: focused(names),
        // SAFETY: sem argumentos; devolve nulo se não houver área de trabalho.
        shell_pid: pid_of(unsafe { GetShellWindow() }),
        ..DesktopSeen::default()
    };
    for window in top_level() {
        // SAFETY: consulta de estado; janela que já fechou devolve falso.
        if !unsafe { IsWindowVisible(window) }.as_bool() || cloaked(window) {
            continue;
        }
        let Some(owner) = pid_of(window) else {
            continue;
        };
        let mut area = RECT::default();
        // SAFETY: `area` vive durante a chamada.
        if unsafe { GetWindowRect(window, &mut area) }.is_err() {
            continue;
        }
        let (width, height) = (area.right - area.left, area.bottom - area.top);
        if width <= 0 || height <= 0 {
            continue;
        }
        let pid = program_pid(window, owner);
        // Janela minimizada conta: o programa tem janela, só não está à vista.
        seen.window_pids.insert(pid);
        // SAFETY: consulta de estado.
        if unsafe { IsIconic(window) }.as_bool() {
            continue;
        }
        let mut affinity = 0u32;
        // SAFETY: `affinity` vive durante a chamada.
        if unsafe { GetWindowDisplayAffinity(window, &mut affinity) }.is_err() || affinity == 0 {
            continue;
        }
        let path = Process::open(pid).and_then(|process| process.path());
        seen.concealed.push(ConcealedWindow {
            handle: window.0 as usize as u64,
            pid,
            process_name: name_of(names, pid),
            path,
            title: title_of(window),
            x: area.left,
            y: area.top,
            width,
            height,
            affinity,
        });
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_sweep_does_not_fail_and_keeps_its_shape() {
        // Só a forma: nenhum título ou nome de processo é impresso.
        let seen = desktop(&HashMap::new());
        if let Some(window) = &seen.focused {
            assert!(window.pid != 0 && window.handle != 0);
        }
        for window in &seen.concealed {
            assert!(window.affinity != 0 && window.width > 0 && window.height > 0);
            assert!(seen.window_pids.contains(&window.pid));
        }
        assert!(!seen.window_pids.contains(&0));
    }

    #[test]
    fn only_windows_of_a_browser_process_are_browser_windows() {
        assert!(browser_windows(&HashMap::new()).is_empty());
        // O processo do teste não tem janela de navegador.
        let fake = HashMap::from([(std::process::id(), BrowserKind::Chrome)]);
        assert!(browser_windows(&fake).is_empty());
    }

    #[test]
    fn unknown_window_has_no_owner() {
        assert_eq!(pid_of(HWND::default()), None);
        assert_eq!(class_of(HWND::default()), "");
        assert_eq!(title_of(HWND::default()), "");
        assert!(!cloaked(HWND::default()));
    }

    #[test]
    fn name_comes_from_the_scan_or_from_the_path() {
        let pid = std::process::id();
        let known = HashMap::from([(pid, "da-varredura.exe".to_owned())]);
        assert_eq!(name_of(&known, pid).as_deref(), Some("da-varredura.exe"));
        let executable = std::env::current_exe().unwrap();
        let file = executable.file_name().unwrap().to_string_lossy();
        let found = name_of(&HashMap::new(), pid).unwrap();
        assert!(found.eq_ignore_ascii_case(&file));
        assert_eq!(name_of(&HashMap::new(), u32::MAX - 3), None);
    }
}
