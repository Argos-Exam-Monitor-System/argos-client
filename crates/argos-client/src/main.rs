//! Cliente ARGOS: o programa que roda na máquina do aluno.
//!
//! Sem argumentos, abre o servidor local (login, aviso, código e status) e o ícone
//! na área de notificação (T10). Com `--demo-processos`, roda a demonstração que
//! junta coletor e classificador. Fila e envio entram na T24.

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
