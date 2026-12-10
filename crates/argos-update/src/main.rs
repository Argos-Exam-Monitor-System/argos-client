//! `argos-update.exe`, o atualizador do cliente ARGOS (SPEC-015, D-04, P-22).
//!
//! - Sem argumentos: uma volta de atualização. É o que a tarefa `\ARGOS\Atualizar` roda,
//!   como SYSTEM, no login de qualquer usuário.
//! - `--instalar-tarefa`: chamado pelo MSI na instalação; prepara a pasta protegida e
//!   registra a tarefa.
//! - `--remover`: chamado pelo MSI na desinstalação; apaga a tarefa e
//!   `C:\ProgramData\Argos`.

// Roda sem janela: na sessão 0, pela tarefa, ou dentro do msiexec.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    let done = match std::env::args().nth(1).as_deref() {
        None => run_update(),
        Some("--instalar-tarefa") => install_task(),
        Some("--remover") => remove(),
        Some(_) => false,
    };
    if done {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}

#[cfg(windows)]
fn run_update() -> bool {
    use argos_common::update::{MANIFEST_URL, UpdateKey};
    use argos_update::fetch::Fetcher;
    use argos_update::flow::{self, Host};
    use argos_update::log::Log;
    use argos_update::system::{self, Dirs, SingleInstance, WindowsHost};

    // Outra volta já em andamento (dois logins juntos): esta não faz nada.
    let Some(_instance) = SingleInstance::acquire() else {
        return true;
    };
    let (Some(mut host), Some(dirs)) = (WindowsHost::new(), Dirs::locate()) else {
        return false;
    };
    if dirs.secure().is_err() {
        // Sem a pasta protegida, nada é baixado, e o cliente não espera (P-20).
        host.set_not_installed(Some(flow::UNKNOWN_VERSION));
        return false;
    }
    let log = Log::new(&dirs.updates);
    let Some(key) = UpdateKey::release() else {
        // O cliente da mesma versão também não tem chave e não trava o ingresso.
        host.set_not_installed(None);
        log.write("sem chave pública da release: atualização desligada");
        return true;
    };
    let url = host
        .update_url()
        .unwrap_or_else(|| MANIFEST_URL.to_string());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let (Ok(fetcher), Ok(runtime)) = (Fetcher::new(&url, key, true), runtime) else {
        host.set_not_installed(Some(flow::UNKNOWN_VERSION));
        log.write("não foi possível preparar a procura");
        return false;
    };
    system::enable_privileges();
    let outcome = runtime.block_on(flow::update(
        &fetcher,
        &mut host,
        &dirs.updates,
        flow::RETRY,
    ));
    log.write(&outcome.to_string());
    true
}

#[cfg(windows)]
fn install_task() -> bool {
    use argos_update::system::{self, Dirs};

    let Some(dirs) = Dirs::locate() else {
        return false;
    };
    let Ok(updater) = std::env::current_exe() else {
        return false;
    };
    // Uma pasta preparada por outra pessoa antes da instalação faz a instalação falhar.
    dirs.secure().is_ok() && system::register_task(&dirs.updates, &updater)
}

#[cfg(windows)]
fn remove() -> bool {
    use argos_update::system::{self, Dirs};

    let task = system::unregister_task();
    let data = Dirs::locate().is_none_or(|dirs| system::remove_data(&dirs.argos));
    task && data
}

#[cfg(not(windows))]
fn main() {
    eprintln!("O atualizador ARGOS só roda no Windows.");
}
