//! Implementações que conversam com o Windows.

use std::collections::HashMap;

use sysinfo::{ProcessesToUpdate, System};

use crate::win_browser::BrowserReader;
use crate::win_devices::Devices;
use crate::win_processes::Executables;
use crate::{
    BrowserKind, BrowserSeen, CollectError, DesktopSeen, DevicesSeen, ExtensionSeen,
    ExtensionWatcher, IntegritySeen, Machine, ProcessCollector, ProcessFacts, ProcessInfo,
    ProcessSeen, Screenshot, WindowSeen, extensions, win_capture, win_integrity, win_processes,
    win_snapshot, win_windows,
};

/// Modos de coleta lidos do Windows (SPEC-007 e SPEC-009). Guarda o que uma
/// leitura aproveita da anterior: nomes dos processos, o que já leu de cada
/// executável, a barra de endereço de cada janela e a classificação das unidades.
#[derive(Default)]
pub struct WindowsMachine {
    names: HashMap<u32, String>,
    executables: Executables,
    /// Processos do Chrome e do Edge da última varredura.
    browsers: HashMap<u32, BrowserKind>,
    /// Navegador reconhecido pelo nome original, com o instante de início do
    /// processo: o arquivo foi renomeado.
    renamed: HashMap<u32, (u64, BrowserKind)>,
    /// A thread de leitura só começa quando há janela de navegador para ler.
    reader: Option<BrowserReader>,
    extensions: Option<ExtensionWatcher>,
    devices: Devices,
}

impl Machine for WindowsMachine {
    fn processes(&mut self) -> Result<Vec<ProcessSeen>, CollectError> {
        let list = win_processes::scan()?;
        self.names = list
            .iter()
            .map(|process| (process.pid, process.name.clone()))
            .collect();
        // O pid sozinho é reaproveitado: vale o par com o instante de início.
        self.renamed.retain(|pid, (started_at, _)| {
            list.iter()
                .any(|process| process.pid == *pid && process.started_at == *started_at)
        });
        self.browsers = list
            .iter()
            .filter_map(|process| Some((process.pid, BrowserKind::of(&process.name)?)))
            .chain(self.renamed.iter().map(|(pid, (_, kind))| (*pid, *kind)))
            .collect();
        Ok(list)
    }
    fn facts(&mut self, processes: &[ProcessSeen]) -> Vec<ProcessFacts> {
        let facts = win_processes::facts(&mut self.executables, processes);
        for (process, facts) in processes.iter().zip(&facts) {
            if let Some(kind) = facts.original_name.as_deref().and_then(BrowserKind::of) {
                self.renamed.insert(process.pid, (process.started_at, kind));
                self.browsers.insert(process.pid, kind);
            }
        }
        facts
    }
    fn desktop(&mut self) -> DesktopSeen {
        win_windows::desktop(&self.names)
    }
    fn focused(&mut self) -> Option<WindowSeen> {
        win_windows::focused(&self.names)
    }
    fn browsers(&mut self) -> Option<Vec<BrowserSeen>> {
        let windows = win_windows::browser_windows(&self.browsers);
        // A thread de leitura que terminou é trocada por outra.
        if self.reader.as_ref().is_some_and(BrowserReader::dead) {
            self.reader = None;
        }
        if self.reader.is_none() {
            if windows.is_empty() {
                return Some(Vec::new());
            }
            self.reader = BrowserReader::start();
        }
        self.reader.as_mut()?.read(windows)
    }
    fn integrity(&mut self) -> IntegritySeen {
        win_integrity::read()
    }
    fn extensions(&mut self) -> Option<Vec<ExtensionSeen>> {
        if self.extensions.is_none() {
            let (local_appdata, profile) = win_snapshot::user_folders().ok()?;
            self.extensions = Some(ExtensionWatcher::new(
                extensions::browser_folders(&local_appdata),
                extensions::editor_folders(&profile),
            ));
        }
        self.extensions.as_mut()?.read()
    }
    fn devices(&mut self) -> DevicesSeen {
        self.devices.read()
    }

    fn capture(&mut self) -> Option<Screenshot> {
        win_capture::capture()
    }
}

/// Lista os processos pelo `sysinfo`, para o inventário inicial (T24) e para a
/// demonstração `--demo-processos`. O modo Processos do monitoramento é o
/// `WindowsMachine`.
pub struct WindowsProcesses;

impl ProcessCollector for WindowsProcesses {
    fn list(&self) -> Result<Vec<ProcessInfo>, CollectError> {
        let mut system = System::new().map_err(|e| CollectError(e.to_string()))?;
        system.refresh_processes(ProcessesToUpdate::All, true);

        let processes = system
            .processes()
            .iter()
            .map(|(pid, process)| ProcessInfo {
                pid: pid.as_u32(),
                name: process.name().to_string_lossy().into_owned(),
                parent_pid: process.parent().map(|parent| parent.as_u32()),
            })
            .collect();

        Ok(processes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_reads_every_mode_without_failing() {
        let mut machine = WindowsMachine::default();
        let processes = machine.processes().unwrap();
        assert!(!processes.is_empty());
        // Só a forma: endereço, extensão e unidade desta máquina não são impressos.
        let started = std::time::Instant::now();
        let mut browsers = machine.browsers();
        while browsers.is_none() && started.elapsed() < std::time::Duration::from_secs(10) {
            std::thread::sleep(std::time::Duration::from_millis(100));
            browsers = machine.browsers();
        }
        for window in browsers.unwrap() {
            assert!(window.handle != 0 && window.pid != 0);
        }
        assert!(machine.integrity().wall_ms.is_some());
        let mut extensions = machine.extensions();
        for _ in 0..3 {
            if extensions.is_some() {
                break;
            }
            extensions = machine.extensions();
        }
        for extension in extensions.unwrap() {
            assert!(!extension.id.is_empty());
        }
        assert!(machine.devices().drives.is_some());
    }

    #[test]
    fn browser_is_recognized_by_file_name_or_original_name() {
        assert_eq!(BrowserKind::of("chrome.exe"), Some(BrowserKind::Chrome));
        assert_eq!(BrowserKind::of("MSEDGE.EXE"), Some(BrowserKind::Edge));
        assert_eq!(BrowserKind::of("firefox.exe"), None);
        assert_eq!(BrowserKind::of("chrome"), None);
    }

    #[test]
    fn finds_the_test_process_itself() {
        let my_pid = std::process::id();

        let processes = WindowsProcesses
            .list()
            .expect("a coleta não deveria falhar");
        let found = processes.iter().any(|p| p.pid == my_pid);

        assert!(
            found,
            "o próprio processo do teste deveria aparecer na lista"
        );
    }
}
