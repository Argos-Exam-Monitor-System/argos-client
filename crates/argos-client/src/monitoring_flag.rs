//! Sinal de prova em andamento para o atualizador (SPEC-015, P-22).
//!
//! Enquanto monitora, o cliente mantém aberto um mutex com nome no namespace da própria
//! sessão do Windows. O `argos-update.exe`, como SYSTEM, procura esse objeto em cada
//! sessão pelo nome `Session\{id}\ArgosMonitoring` e não instala nada enquanto ele
//! existir. Se o cliente cair, o Windows fecha o handle e o sinal some sozinho.
//!
//! Um aluno pode criar o mesmo nome para adiar a atualização. Nesse caso, o atualizador
//! grava o aviso de adiamento e libera o ingresso na versão antiga (SPEC-015, L-11).

/// Nome no namespace da sessão; o atualizador o abre com o prefixo `Session\{id}\`.
pub const NAME: &str = argos_common::update::MONITORING_FLAG;

/// Mantém o sinal enquanto `set(true)` vale. Fora do Windows não faz nada.
#[derive(Default)]
pub struct MonitoringFlag {
    #[cfg(windows)]
    handle: Option<windows::Win32::Foundation::HANDLE>,
}

impl MonitoringFlag {
    pub fn new() -> Self {
        Self::default()
    }

    /// Liga ou desliga o sinal. Falhar em criar o objeto não para o monitoramento.
    pub fn set(&mut self, monitoring: bool) {
        #[cfg(windows)]
        {
            use windows::Win32::Foundation::CloseHandle;
            use windows::Win32::System::Threading::CreateMutexW;
            use windows::core::HSTRING;

            match (monitoring, self.handle) {
                (true, None) => {
                    let name = HSTRING::from(format!(r"Local\{NAME}"));
                    // SAFETY: nome UTF-16 válido; sem atributos de segurança, só abre ou cria.
                    self.handle = unsafe { CreateMutexW(None, false, &name) }.ok();
                }
                (false, Some(handle)) => {
                    // SAFETY: o handle veio do CreateMutexW acima e é fechado uma vez só.
                    unsafe {
                        let _ = CloseHandle(handle);
                    }
                    self.handle = None;
                }
                _ => {}
            }
        }
        #[cfg(not(windows))]
        let _ = monitoring;
    }

    pub fn is_set(&self) -> bool {
        #[cfg(windows)]
        {
            self.handle.is_some()
        }
        #[cfg(not(windows))]
        false
    }
}

impl Drop for MonitoringFlag {
    fn drop(&mut self) {
        self.set(false);
    }
}

#[cfg(all(test, windows))]
mod tests {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows::Win32::System::Threading::{
        GetCurrentProcessId, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE,
    };
    use windows::core::HSTRING;

    use super::*;

    /// O atualizador acha o sinal pelo prefixo da sessão, como o SYSTEM faria.
    fn visible_from_session_prefix() -> bool {
        let mut session = 0;
        // SAFETY: consulta a sessão do próprio processo.
        if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) }.is_err() {
            return false;
        }
        let name = HSTRING::from(format!(r"Session\{session}\{NAME}"));
        // SAFETY: nome UTF-16 válido; o handle aberto é fechado logo em seguida.
        match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &name) } {
            Ok(handle) => {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                true
            }
            Err(_) => false,
        }
    }

    #[test]
    fn the_flag_exists_only_while_monitoring() {
        let mut flag = MonitoringFlag::new();
        flag.set(true);
        flag.set(true);
        assert!(flag.is_set());
        assert!(visible_from_session_prefix());
        flag.set(false);
        assert!(!flag.is_set());
        // Pode haver um cliente de verdade monitorando nesta máquina: aí o objeto existe
        // por causa dele, e o teste não afirma que sumiu.
        drop(flag);
    }
}
