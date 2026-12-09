//! Os "olhos" do cliente. Cada modo de coleta é uma trait; a implementação
//! que conversa com o Windows fica em `win` e só existe no Windows (NFR-12).

mod extensions;
mod inventory;
pub use extensions::ExtensionWatcher;
#[cfg(windows)]
pub use inventory::WindowsSnapshot;
pub use inventory::{ComputerSnapshot, InitialSnapshotProvider};

/// Um programa rodando na máquina, do jeito que o coletor viu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    pub parent_pid: Option<u32>,
}

/// Falha de um coletor (o sistema não respondeu, faltou permissão...).
#[derive(Debug, thiserror::Error)]
#[error("falha na coleta: {0}")]
pub struct CollectError(pub String);

/// Modo Processos: quem souber listar os programas abertos implementa isto.
pub trait ProcessCollector {
    fn list(&self) -> Result<Vec<ProcessInfo>, CollectError>;
}

mod machine;
pub use machine::{
    BrowserKind, BrowserSeen, ConcealedWindow, DesktopSeen, DevicesSeen, DriveBusSeen, DriveSeen,
    ExtensionHost, ExtensionOrigin, ExtensionSeen, IntegritySeen, Machine, PRINT_LIMIT,
    PRINT_QUALITIES, PRINT_WIDTH, ProcessFacts, ProcessSeen, Screenshot, TimeZoneSeen, WindowSeen,
};

#[cfg(windows)]
mod win;
#[cfg(windows)]
mod win_browser;
#[cfg(windows)]
mod win_capture;
#[cfg(windows)]
mod win_devices;
#[cfg(windows)]
mod win_focus;
#[cfg(windows)]
mod win_integrity;
#[cfg(windows)]
mod win_processes;
#[cfg(windows)]
mod win_snapshot;
#[cfg(windows)]
mod win_windows;

#[cfg(windows)]
pub use win::{WindowsMachine, WindowsProcesses};
#[cfg(windows)]
pub use win_capture::encode_print;
#[cfg(windows)]
pub use win_focus::FocusWatcher;
#[cfg(windows)]
pub use win_snapshot::current_windows_user;

#[cfg(test)]
mod tests {
    use super::*;

    /// Coletor de mentira, para testar sem depender do sistema.
    struct FakeProcesses(Vec<ProcessInfo>);

    impl ProcessCollector for FakeProcesses {
        fn list(&self) -> Result<Vec<ProcessInfo>, CollectError> {
            Ok(self.0.clone())
        }
    }

    #[test]
    fn fake_collector_returns_what_it_was_given() {
        let chrome = ProcessInfo {
            pid: 42,
            name: "chrome.exe".to_string(),
            parent_pid: None,
        };
        let collector = FakeProcesses(vec![chrome.clone()]);

        assert_eq!(collector.list().unwrap(), vec![chrome]);
    }
}
