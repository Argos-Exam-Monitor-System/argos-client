//! Cliente ARGOS: o programa que roda na máquina do aluno.
//!
//! Sem argumentos, abre o servidor local (login, aviso, código e status) e o ícone
//! na área de notificação (T10). Com o diretório de estado configurado, liga a fila
//! e o envio (T24) e os modos Processos e Janelas (T11). Com `--demo-processos`,
//! roda a demonstração antiga que junta coletor e classificador.

// Fora do Windows o `main` não usa os módulos, mas os testes usam.
#![cfg_attr(not(windows), allow(dead_code))]

mod demo;
mod login;
mod service_link;
mod session;
#[cfg(windows)]
mod single_instance;
mod tray;
mod web;

#[cfg(windows)]
fn main() {
    if std::env::args().nth(1).as_deref() == Some("--demo-processos") {
        demo::run();
        return;
    }
    if let Err(error) = run_tray() {
        eprintln!("ARGOS: {error}");
        std::process::exit(1);
    }
}

/// Sobe o servidor local num runtime do Tokio e fica na área de notificação
/// enquanto o Windows estiver aberto. As páginas só abrem pelo ícone.
#[cfg(windows)]
fn run_tray() -> Result<(), Box<dyn std::error::Error>> {
    use std::sync::Arc;

    // Um cliente por vez nesta sessão do Windows: o segundo encerra sem fazer nada.
    let Some(_instance) = single_instance::SingleInstance::acquire()? else {
        eprintln!("ARGOS: o cliente já está aberto; use o ícone na área de notificação.");
        return Ok(());
    };

    let runtime = tokio::runtime::Runtime::new()?;
    let listener = runtime.block_on(web::bind())?;
    let port = listener.local_addr()?.port();
    // Até o serviço ARGOS existir (T32), o token fica neste processo, em memória.
    let link = Arc::new(service_link::InProcessLink::default());
    let app = web::App::new(port, &login::LoginConfig::issuer_from_env(), link)?;
    // Modos Processos e Janelas (T11): vivem até o cliente fechar.
    let mut _watchers = None;
    // Diretório provisório explícito. A T32 instala serviço/ACL de produção.
    if let Some(directory) = std::env::var_os("ARGOS_STATE_DIR") {
        let mut api = argos_client::agent::Api::new(
            &std::env::var("ARGOS_API_BASE_URL")
                .unwrap_or_else(|_| "http://localhost:8080/api/v1".into()),
        )?;
        // Só para desenvolvimento sem proxy; em produção o serviço fica em `/evidence`
        // na mesma origem da API (SPEC-013, P-06).
        if let Ok(evidence) = std::env::var("ARGOS_EVIDENCE_BASE_URL") {
            api = api.with_evidence_base(&evidence)?;
        }
        let agent = argos_client::agent::Agent::open(api, std::path::Path::new(&directory))?;
        app.connect_agent(
            Arc::clone(&agent),
            Arc::new(argos_collectors::WindowsSnapshot),
        );
        // Reinício sem rede (SPEC-015, P-04): sem login e sem falar com a API, retoma a
        // coleta da prova em andamento deste usuário do Windows, com o relógio daqui.
        if let Some(user) = argos_collectors::current_windows_user() {
            let agent = Arc::clone(&agent);
            runtime.spawn(async move {
                if matches!(agent.resume_offline(&user).await, Ok(true)) {
                    eprintln!("ARGOS: sem rede; a coleta da prova em andamento foi retomada.");
                }
            });
        }
        // Só leem a máquina enquanto o monitoramento está autorizado.
        let monitor = argos_client::monitor::Monitor::start(
            Arc::clone(&agent),
            runtime.handle().clone(),
            argos_collectors::WindowsMachine::default(),
            argos_client::monitor::SCAN_INTERVAL,
        )?;
        // Sem o aviso do sistema a troca de foco ainda é vista a cada varredura.
        let focus = argos_collectors::FocusWatcher::start(monitor.focus_notifier());
        if focus.is_err() {
            eprintln!("ARGOS: aviso de troca de foco indisponível; segue só a varredura.");
        }
        _watchers = Some((focus.ok(), monitor));
        runtime.spawn(Arc::clone(&agent).run_heartbeats());
        runtime.spawn(agent.run_sender());
        runtime.spawn(Arc::clone(&app).keep_agent_state());
    }

    let router = app.router();
    runtime.spawn(async move {
        if let Err(error) = axum::serve(listener, router).await {
            eprintln!("ARGOS: o servidor local parou: {error}");
        }
    });
    runtime.spawn(Arc::clone(&app).keep_login_fresh());

    // A página não abre sozinha: o cliente inicia com o Windows (T32) e o aluno
    // abre o login e o código pelo ícone da bandeja, quando for entrar na prova.
    tray::run(&app)?;
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("O cliente ARGOS só roda no Windows.");
}
