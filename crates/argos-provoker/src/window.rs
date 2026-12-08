//! Janelas dos cenários `janela-oculta` e `titulo` (SPEC-007, seção 7.6).

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{COLOR_WINDOW, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
    RegisterClassW, SetForegroundWindow, SetWindowDisplayAffinity, SetWindowTextW,
    TranslateMessage, WDA_EXCLUDEFROMCAPTURE, WDA_MONITOR, WINDOW_EX_STYLE, WNDCLASSW,
    WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};
use windows::core::{HSTRING, PCWSTR, w};

const CLASS: PCWSTR = w!("ArgosProvocador");
/// Posição e tamanho conhecidos, para conferir os campos do evento.
const AREA: (i32, i32, i32, i32) = (120, 120, 480, 240);
/// Tempo de cada título no cenário `titulo`.
const TITLE_TIME: Duration = Duration::from_secs(2);

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: repassa a mensagem recebida ao tratamento padrão do sistema.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// Janela comum, visível, fechada ao sair de escopo.
struct Window(HWND);

impl Window {
    fn open(title: &str) -> Result<Self, String> {
        let failure = |_| "não foi possível criar a janela".to_string();
        // SAFETY: sem nome, devolve o módulo deste executável.
        let instance = unsafe { GetModuleHandleW(None) }.map_err(failure)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as usize as *mut _),
            lpszClassName: CLASS,
            ..Default::default()
        };
        // SAFETY: `class` vive durante a chamada; classe já registrada não é erro aqui.
        unsafe { RegisterClassW(&class) };
        let (x, y, width, height) = AREA;
        // SAFETY: classe registrada acima; os textos terminam em nulo.
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                CLASS,
                &HSTRING::from(title),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                x,
                y,
                width,
                height,
                None,
                None,
                Some(instance.into()),
                None,
            )
        }
        .map_err(failure)?;
        Ok(Self(window))
    }

    /// Atende as mensagens da janela pelo tempo dado.
    fn serve(&self, duration: Duration) {
        let end = Instant::now() + duration;
        let mut message = MSG::default();
        while Instant::now() < end {
            // SAFETY: `message` vive durante as chamadas.
            while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: a janela foi criada por esta thread; se já fechou, só devolve erro.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

pub fn hidden(monitor_only: bool, seconds: u64) -> Result<(), String> {
    let window = Window::open("ARGOS provocador: janela fora da captura")?;
    let affinity = if monitor_only {
        WDA_MONITOR
    } else {
        WDA_EXCLUDEFROMCAPTURE
    };
    // SAFETY: a janela é deste processo.
    unsafe { SetWindowDisplayAffinity(window.0, affinity) }
        .map_err(|_| "o Windows recusou ocultar a janela da captura".to_string())?;
    let (x, y, width, height) = AREA;
    println!(
        "Janela fora da captura (afinidade {:#x}) em ({x}, {y}), {width}x{height}, por {seconds} s.",
        affinity.0
    );
    window.serve(Duration::from_secs(seconds));
    println!("Janela fechada.");
    Ok(())
}

pub fn titles(seconds: u64) -> Result<(), String> {
    let titles = ["ARGOS provocador: título A", "ARGOS provocador: título B"];
    let window = Window::open(titles[0])?;
    // SAFETY: a janela é deste processo. O Windows pode negar o foco a quem não
    // recebeu a última entrada do usuário; nesse caso o cenário avisa.
    if !unsafe { SetForegroundWindow(window.0) }.as_bool() {
        println!("O Windows não deu o foco à janela: clique nela para o cenário valer.");
    }
    println!("Janela aberta; o título alterna a cada 2 s, por {seconds} s.");
    let end = Instant::now() + Duration::from_secs(seconds);
    for title in titles.iter().cycle() {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        // SAFETY: a janela é deste processo e o texto termina em nulo.
        let _ = unsafe { SetWindowTextW(window.0, &HSTRING::from(*title)) };
        window.serve(left.min(TITLE_TIME));
    }
    println!("Janela fechada.");
    Ok(())
}
