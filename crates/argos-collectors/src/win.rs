//! Implementações que conversam com o Windows.

use sysinfo::{ProcessesToUpdate, System};

use crate::{CollectError, ProcessCollector, ProcessInfo};

/// Lista os processos pelo `sysinfo`. Versão mínima: o modo completo
/// (nome original, assinatura, linha de comando) vem na T11.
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
