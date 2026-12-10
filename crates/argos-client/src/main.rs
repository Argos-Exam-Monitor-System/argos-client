//! Cliente ARGOS: o programa que roda na máquina do aluno.
//!
//! Sem argumentos, abre o servidor local (login, aviso, código e status) e o ícone
//! na área de notificação (T10). Com a fila configurada, liga o envio (T24) e os modos
//! Processos e Janelas (T11). Instalado pelo MSI, a configuração vem de
//! `HKLM\SOFTWARE\Argos` e a fila fica no perfil do aluno; no desenvolvimento, das
//! variáveis `ARGOS_*` (SPEC-015, P-16). Com `--demo-processos`, roda a demonstração
//! antiga que junta coletor e classificador.

// Fora do Windows o `main` não usa os módulos, mas os testes usam.
#![cfg_attr(not(windows), allow(dead_code))]
// Instalado, o cliente abre no login sem janela de console (SPEC-015, entrega 3). O build
// de desenvolvimento continua com console, para ver as mensagens.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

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

    // Registro, se instalado; senão, as variáveis de desenvolvimento (P-16).
    let settings = argos_client::settings::resolve(&argos_client::settings::WindowsSource)?;
    let runtime = tokio::runtime::Runtime::new()?;
    let listener = runtime.block_on(web::bind())?;
    let port = listener.local_addr()?.port();
    // Sem o serviço ARGOS (SPEC-015, D-03), o token fica neste processo, em memória.
    let link = Arc::new(service_link::InProcessLink::default());
    let app = web::App::new(port, &settings.keycloak_issuer, link)?;
    // Procura de atualização no login: com versão nova pendente, o ingresso espera (D-04).
    if let (Some(source), Some(installed)) = (
        settings.update.clone(),
        argos_client::update::installed_version(),
    ) {
        use argos_client::update::{UpdateGate, UpdateState, check};
        let gate =
            Arc::new(UpdateGate::checking().with_updater(argos_client::settings::updater_gave_up));
        app.set_update_gate(Arc::clone(&gate));
        runtime.spawn(async move {
            let state = check(&source, installed).await;
            if let UpdateState::Pending(version) = state {
                eprintln!("ARGOS: versão {version} disponível; o ingresso espera a instalação.");
            }
            gate.set(state);
        });
    }
    // Modos Processos e Janelas (T11): vivem até o cliente fechar.
    let mut _watchers = None;
    let mut resume_flag = argos_client::monitoring_flag::MonitoringFlag::new();
    if let Some(directory) = settings.state_dir.as_deref() {
        let mut api = argos_client::agent::Api::new(&settings.api_base_url)?;
        // Só para desenvolvimento sem proxy; em produção o serviço fica em `/evidence`
        // na mesma origem da API (SPEC-013, P-06).
        if let Some(evidence) = settings.evidence_base_url.as_deref() {
            api = api.with_evidence_base(evidence)?;
        }
        let agent = argos_client::agent::Agent::open(api, directory)?;
        let user = argos_collectors::current_windows_user();
        if settings.mode == argos_client::settings::Mode::Installed {
            let lock = argos_client::settings::update_lock_path()
                .ok_or("Não foi possível localizar a proteção da atualização do ARGOS.")?;
            runtime.block_on(agent.configure_update_lock(&lock, user.as_deref().unwrap_or("")))?;
        }
        app.connect_agent(
            Arc::clone(&agent),
            Arc::new(argos_collectors::WindowsSnapshot),
        );
        // Prova que pode voltar depois de um reinício: o sinal para o atualizador vale
        // desde já, até este cliente fechar (SPEC-015, P-22). O monitoramento mantém o
        // próprio sinal enquanto coleta.
        if let Some(user) = user.as_deref()
            && runtime.block_on(agent.has_resumable(user))
        {
            resume_flag.set(true);
        }
        // Reinício sem rede (SPEC-015, P-04): sem login e sem falar com a API, retoma a
        // coleta da prova em andamento deste usuário do Windows, com o relógio daqui.
        if let Some(user) = user {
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
