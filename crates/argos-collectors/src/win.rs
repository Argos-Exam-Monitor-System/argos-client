//! Implementações que conversam com o Windows.

use std::collections::HashMap;

use sysinfo::{ProcessesToUpdate, System};

use crate::win_processes::Executables;
use crate::{
    CollectError, DesktopSeen, Machine, ProcessCollector, ProcessFacts, ProcessInfo, ProcessSeen,
    WindowSeen, win_processes, win_windows,
};

/// Modos Processos e Janelas lidos do Windows (SPEC-007). Guarda o nome dos
/// processos da última varredura e o que já leu de cada executável.
#[derive(Default)]
pub struct WindowsMachine {
    names: HashMap<u32, String>,
    executables: Executables,
}

impl Machine for WindowsMachine {
    fn processes(&mut self) -> Result<Vec<ProcessSeen>, CollectError> {
        let list = win_processes::scan()?;
        self.names = list
            .iter()
            .map(|process| (process.pid, process.name.clone()))
            .collect();
        Ok(list)
    }
    fn facts(&mut self, processes: &[ProcessSeen]) -> Vec<ProcessFacts> {
        win_processes::facts(&mut self.executables, processes)
    }
    fn desktop(&mut self) -> DesktopSeen {
        win_windows::desktop(&self.names)
    }
    fn focused(&mut self) -> Option<WindowSeen> {
        win_windows::focused(&self.names)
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
