//! Parte da bandeja que fala com o Windows.
//!
//! Roda na thread principal, com o laço de mensagens do Windows que o `tray-icon`
//! exige. A cada volta do laço lê o estado do [`App`] e atualiza ícone, dica e menu.
//! O que mostrar em cada estado fica em [`super`] e [`super::icon`], testados sem Windows.
//!
//! Cada clique cria um link de abertura novo, de uso único ([`App::launch_url`]):
//! é ele que dá ao navegador o cookie das páginas.

use std::sync::Arc;

use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
    SW_SHOWNORMAL, TranslateMessage, WM_QUIT,
};
use windows::core::{HSTRING, PCWSTR, w};

use super::TrayView;
use super::icon::{ICON_SIZE, TaskbarTheme, icon_rgba};
use crate::web::{App, Target};

/// Espera máxima por uma mensagem do Windows antes de olhar o estado de novo.
/// Baixa o bastante para o ícone mudar logo, alta o bastante para não gastar CPU (RNF-05).
const WAIT_MS: u32 = 250;
/// A cada quantas voltas do laço (≈ 5 s) relê o tema da barra de tarefas.
const THEME_CHECK_EVERY: u32 = 20;

/// Falha ao montar o ícone ou o menu.
#[derive(Debug, thiserror::Error)]
pub enum TrayError {
    #[error("ícone inválido: {0}")]
    Icon(#[from] tray_icon::BadIcon),
    #[error("não foi possível criar o ícone na área de notificação: {0}")]
    Tray(#[from] tray_icon::Error),
    #[error("não foi possível montar o menu da bandeja: {0}")]
    Menu(#[from] tray_icon::menu::Error),
}

fn icon(colored: bool, theme: TaskbarTheme) -> Result<Icon, TrayError> {
    Ok(Icon::from_rgba(
        icon_rgba(colored, theme),
        ICON_SIZE,
        ICON_SIZE,
    )?)
}

/// Tema da barra de tarefas (`SystemUsesLightTheme` do usuário). Sem o valor, escuro.
fn taskbar_theme() -> TaskbarTheme {
    let mut value: u32 = 0;
    let mut size = u32::try_from(std::mem::size_of::<u32>()).unwrap_or(4);
    // SAFETY: `value` e `size` vivem durante a chamada e têm o tamanho de um DWORD.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&raw mut size),
        )
    };
    if result == ERROR_SUCCESS && value == 1 {
        TaskbarTheme::Light
    } else {
        TaskbarTheme::Dark
    }
}

/// Abre uma URL no navegador padrão do aluno.
pub fn open_in_browser(url: &str) {
    // SAFETY: ponteiros válidos durante a chamada (HSTRING e literais `w!`); sem janela dona.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(url),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecute devolve um valor maior que 32 quando deu certo.
    if result.0 as usize <= 32 {
        eprintln!("ARGOS: não foi possível abrir o navegador ({:?})", result.0);
    }
}

struct Items {
    enter: MenuItem,
    status: MenuItem,
    leave: MenuItem,
}

fn apply(
    tray: &TrayIcon,
    items: &Items,
    view: TrayView,
    theme: TaskbarTheme,
) -> Result<(), TrayError> {
    tray.set_icon(Some(icon(view.colored, theme)?))?;
    tray.set_tooltip(Some(view.tooltip()))?;
    items.leave.set_enabled(view.can_leave);
    Ok(())
}

/// Processa as mensagens do Windows pendentes. `false` quando chegou `WM_QUIT`.
fn pump_messages() -> bool {
    let mut msg = MSG::default();
    // SAFETY: `msg` vive durante as chamadas; é o laço de mensagens padrão da thread.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                return false;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    true
}

/// Mostra o ícone e atende o menu enquanto o cliente roda. Não há "Sair": o aluno
/// não fecha o ARGOS (PT-PD-06). O "Sair da sessão" (PT-PD-05) abre a confirmação.
pub fn run(app: &Arc<App>) -> Result<(), TrayError> {
    let items = Items {
        enter: MenuItem::new("Entrar em uma sessão", true, None),
        status: MenuItem::new("Ver status", true, None),
        leave: MenuItem::new("Sair da sessão", false, None),
    };
    let menu = Menu::new();
    menu.append_items(&[&items.enter, &items.status, &items.leave])?;

    let mut shown = TrayView::of(&app.snapshot());
    let mut theme = taskbar_theme();
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_icon(icon(shown.colored, theme)?)
        .with_tooltip(shown.tooltip())
        .build()?;
    apply(&tray, &items, shown, theme)?;

    let mut turns: u32 = 0;
    loop {
        // SAFETY: sem handles; só espera mensagens da fila desta thread ou o tempo acabar.
        unsafe {
            MsgWaitForMultipleObjects(None, false, WAIT_MS, QS_ALLINPUT);
        }
        if !pump_messages() {
            return Ok(());
        }

        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if event.id == *items.enter.id() {
                open_in_browser(&app.launch_url(Target::Entry));
            } else if event.id == *items.status.id() {
                open_in_browser(&app.launch_url(Target::Status));
            } else if event.id == *items.leave.id() && TrayView::of(&app.snapshot()).can_leave {
                open_in_browser(&app.launch_url(Target::Leave));
            }
        }

        // Clique esquerdo no ícone faz o mesmo que "Entrar em uma sessão".
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                open_in_browser(&app.launch_url(Target::Entry));
            }
        }

        turns = turns.wrapping_add(1);
        let current_theme = if turns.is_multiple_of(THEME_CHECK_EVERY) {
            taskbar_theme()
        } else {
            theme
        };
        let view = TrayView::of(&app.snapshot());
        if view != shown || current_theme != theme {
            apply(&tray, &items, view, current_theme)?;
            shown = view;
            theme = current_theme;
        }
    }
}
