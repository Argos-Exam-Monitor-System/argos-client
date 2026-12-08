//! Aviso do Windows de que a janela em foco mudou (SPEC-007, P-06).
//!
//! O aviso chega fora do processo observado e sem privilégio de administrador. Ele
//! só diz que algo mudou: quem recebe lê a janela em foco pelo modo Janelas.

use std::{cell::RefCell, sync::mpsc, thread::JoinHandle};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, GetMessageW, MSG,
    PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WINEVENT_OUTOFCONTEXT, WM_QUIT, WM_USER,
};

use crate::CollectError;

thread_local! {
    /// O que fazer a cada aviso, guardado na thread que o recebe.
    static NOTIFY: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _window: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    NOTIFY.with_borrow(|notify| {
        if let Some(notify) = notify {
            notify();
        }
    });
}

/// Mantém uma thread recebendo os avisos de troca de foco. Para ao sair de escopo.
pub struct FocusWatcher {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl FocusWatcher {
    /// `notify` roda a cada troca da janela em foco e a cada janela restaurada.
    /// Deve ser curto e não pode falhar: só avisa quem faz a leitura.
    pub fn start(notify: impl Fn() + Send + 'static) -> Result<Self, CollectError> {
        let failure = || CollectError("não foi possível acompanhar a janela em foco".into());
        let (ready, started) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("argos-foco".into())
            .spawn(move || listen(Box::new(notify), &ready))
            .map_err(|_| failure())?;
        match started.recv() {
            Ok(Some(thread_id)) => Ok(Self {
                thread_id,
                thread: Some(thread),
            }),
            _ => {
                let _ = thread.join();
                Err(failure())
            }
        }
    }
}

fn listen(notify: Box<dyn Fn()>, ready: &mpsc::Sender<Option<u32>>) {
    NOTIFY.set(Some(notify));
    let mut message = MSG::default();
    // Cria a fila de mensagens desta thread antes de dizer que está pronta: o
    // pedido de parada chega por ela.
    // SAFETY: `message` vive durante a chamada.
    let _ = unsafe { PeekMessageW(&mut message, None, WM_USER, WM_USER, PM_NOREMOVE) };
    let hooks = [EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND].map(|event| {
        // SAFETY: `on_event` tem a assinatura pedida e existe enquanto o processo roda.
        unsafe {
            SetWinEventHook(
                event,
                event,
                None,
                Some(on_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        }
    });
    let hooked = hooks.iter().all(|hook| !hook.0.is_null());
    // SAFETY: sem argumentos.
    let _ = ready.send(hooked.then(|| unsafe { GetCurrentThreadId() }));
    if hooked {
        // Os avisos são entregues enquanto a thread espera por mensagens.
        // SAFETY: `message` vive durante as chamadas.
        while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
            unsafe { DispatchMessageW(&message) };
        }
    }
    for hook in hooks {
        if !hook.0.is_null() {
            // SAFETY: o gancho foi criado nesta thread e ainda não foi removido.
            let _ = unsafe { UnhookWinEvent(hook) };
        }
    }
    NOTIFY.set(None);
}

impl Drop for FocusWatcher {
    fn drop(&mut self) {
        // SAFETY: só publica o pedido de parada na fila da thread.
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watcher_starts_and_stops_without_hanging() {
        let (sender, _receiver) = mpsc::channel();
        let watcher = FocusWatcher::start(move || {
            let _ = sender.send(());
        })
        .unwrap();
        assert!(watcher.thread_id != 0);
        drop(watcher);
    }
}
