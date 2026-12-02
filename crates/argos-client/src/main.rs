//! Cliente ARGOS: o programa que roda na máquina do aluno.
//! Por enquanto só uma demonstração que junta coletor e classificador;
//! login, bandeja e envio entram nas próximas tarefas (T10, T24).

/// Blacklist de demonstração. A de verdade vem assinada no heartbeat (T24).
#[cfg(windows)]
const DEMO_BLACKLIST: &[&str] = &["notepad.exe"];

#[cfg(windows)]
fn main() {
    use argos_collectors::{ProcessCollector, WindowsProcesses};
    use argos_common::Classification;
    use argos_rules::classify;

    let processes = match WindowsProcesses.list() {
        Ok(processes) => processes,
        Err(error) => {
            eprintln!("ARGOS: {error}");
            std::process::exit(1);
        }
    };

    // println!("ARGOS: {} programas abertos", processes.len());

    for process in &processes {
        let on_blacklist = DEMO_BLACKLIST
            .iter()
            .any(|item| item.eq_ignore_ascii_case(&process.name));

        if classify(on_blacklist) == Classification::Alert {
            println!("ALERTA: {} (pid {})", process.name, process.pid);
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("O cliente ARGOS só roda no Windows.");
}
