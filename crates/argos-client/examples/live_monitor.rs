//! Monitor ao vivo, para depuração: o mesmo `Agent` e o mesmo `Monitor` da bandeja,
//! com os coletores reais do Windows e o `argos-mock` no lugar da API, sem roteiro.
//! Fica rodando e mostra no terminal cada evento que o cliente gera enquanto a máquina
//! é usada, até o Ctrl+C.
//!
//! Uso: `live_monitor [itens.json] [--registros]`
//! - `itens.json`: itens da blacklist no formato que a API entrega ao cliente (por
//!   exemplo, o catálogo). Sem ele, valem os itens sintéticos do `argos-mock`.
//! - `--registros`: mostra também os registros, que são muitos. Sem ele, só os alertas.
//!
//! Só para a máquina de quem roda: endereço, título de janela e linha de comando
//! aparecem na tela. O alerta que pede print captura a tela de verdade e envia ao
//! `argos-mock`, que guarda só o hash e o tamanho. Nada vai para arquivo além da
//! fila do agente, numa pasta temporária apagada ao sair pelo Ctrl+C.

mod common;

use std::{
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use argos_client::agent::{Agent, Api, Secret};
use argos_client::monitor::{Monitor, SCAN_INTERVAL};
use argos_collectors::{FocusWatcher, Machine, WindowsMachine};
use argos_common::*;
use argos_mock::Mock;
use chrono::FixedOffset;
use common::{Outcome, control, is_alert, kind};
use serde_json::{Value, json};
use uuid::Uuid;

/// Tamanho máximo de cada valor mostrado.
const SHOWN: usize = 110;
/// A sessão de mentira dura o bastante para um dia de uso.
const SESSION: Duration = Duration::from_secs(12 * 3600);

#[tokio::main]
async fn main() -> Outcome<()> {
    let mut items = None;
    let mut records_too = false;
    for arg in std::env::args().skip(1) {
        if arg == "--registros" {
            records_too = true;
        } else {
            items = Some(serde_json::from_str::<Value>(&std::fs::read_to_string(
                &arg,
            )?)?);
        }
    }
    // Horário local pelo fuso do Windows, lido uma vez.
    let local = WindowsMachine::default()
        .integrity()
        .time_zone
        .and_then(|zone| FixedOffset::east_opt(zone.offset_minutes * 60))
        .or_else(|| FixedOffset::east_opt(0))
        .ok_or("fuso inválido")?;

    let mock = Mock::new()?;
    {
        let mut control = control(&mock);
        if let Some(items) = items {
            control.items = items;
        }
        control.deadline = (SystemTime::now() + SESSION).into();
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let app = mock.clone().router();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let directory = std::env::temp_dir().join(format!("argos-ao-vivo-{}", Uuid::new_v4()));
    let agent = Agent::open(Api::new(&format!("http://{address}/api/v1"))?, &directory)?;
    agent.set_token(
        "synthetic-owner",
        Secret::new("synthetic-access-token".into()),
        SystemTime::now() + SESSION,
    )?;
    let request: EnrollmentRequest = serde_json::from_value(json!({
        "code": "K7M2QX", "notice_accepted_at": "2026-12-06T12:00:00Z",
        "computer_id_hash": "0".repeat(64), "hostname": "SYNTHETIC",
        "windows_user": "90000004", "os": "Windows synthetic",
        "initial_state": {"programs": [], "browser_extensions": [], "vscode_extensions": [],
            "monitors": [], "network": {"interfaces": []}, "proxy": {"enabled": false}}
    }))?;
    agent.enroll(&request).await?;
    {
        let mut control = control(&mock);
        control.session_status = SessionStatus::InProgress;
        control.participation_status = ParticipationStatus::Approved;
    }
    agent.heartbeat().await?;
    let tasks = [
        server,
        tokio::spawn(Arc::clone(&agent).run_heartbeats()),
        tokio::spawn(Arc::clone(&agent).run_sender()),
    ];
    let monitor = Monitor::start(
        Arc::clone(&agent),
        tokio::runtime::Handle::current(),
        WindowsMachine::default(),
        SCAN_INTERVAL,
    )?;
    let focus = FocusWatcher::start(monitor.focus_notifier()).ok();

    let started = Instant::now();
    while monitor.cost().scans == 0 && started.elapsed() < Duration::from_secs(120) {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let blacklist = control(&mock).items.as_array().map_or(0, Vec::len);
    println!("ARGOS - monitor ao vivo (depuração)");
    println!(
        "Blacklist: {blacklist} itens, versão {}. API: argos-mock em {address}.",
        agent.view().await?.blacklist_version
    );
    println!(
        "Varredura de partida: {:?}. Aviso de troca de foco: {}.",
        monitor.cost().longest,
        if focus.is_some() {
            "ativo"
        } else {
            "indisponível"
        }
    );
    println!(
        "{}. Ctrl+C para parar.",
        if records_too {
            "Mostrando alertas e registros"
        } else {
            "Mostrando só os alertas (use --registros para ver tudo)"
        }
    );
    println!("Os primeiros eventos são o que já estava aberto ou instalado.\n");

    let stop = tokio::signal::ctrl_c();
    tokio::pin!(stop);
    let mut ticker = tokio::time::interval(SCAN_INTERVAL);
    let mut seen = 0;
    let mut seen_prints = 0;
    let (mut alerts, mut records) = (0_u64, 0_u64);
    loop {
        tokio::select! {
            _ = &mut stop => break,
            _ = ticker.tick() => {}
        }
        if agent.flush().await.unwrap_or(0) == 0 {
            let _ = agent.flush_prints().await;
        }
        let (fresh, prints) = {
            let control = control(&mock);
            let fresh = control.accepted[seen..].to_vec();
            seen = control.accepted.len();
            let prints = control.prints[seen_prints..].to_vec();
            seen_prints = control.prints.len();
            (fresh, prints)
        };
        for event in &fresh {
            if is_alert(event) {
                alerts += 1;
            } else {
                records += 1;
            }
            if records_too || is_alert(event) {
                show(event, local);
            }
        }
        for print in &prints {
            println!(
                "              print recebido pelo serviço: {} KB",
                print.size.div_ceil(1000)
            );
        }
    }

    let cost = monitor.cost();
    println!(
        "\nParando. {alerts} alertas e {records} registros nesta execução; {} print(s), o mais demorado em {:?}.",
        cost.captures, cost.longest_capture
    );
    drop(focus);
    drop(monitor);
    for task in &tasks {
        task.abort();
    }
    drop(agent);
    let _ = std::fs::remove_dir_all(&directory);
    Ok(())
}

/// Uma linha com horário, classificação, tipo e item; outra com o `data`.
fn show(event: &ClientEvent, local: FixedOffset) {
    let when = event.fields.occurred_at.map_or_else(
        || "--:--:--".to_owned(),
        |at| at.with_timezone(&local).format("%H:%M:%S").to_string(),
    );
    let (mark, class) = if is_alert(event) {
        (">>", "ALERTA  ")
    } else {
        ("  ", "registro")
    };
    let item = event.fields.blacklist_item.as_deref().unwrap_or("");
    let print = if event.fields.evidence_id.is_some() {
        "  [com print]"
    } else {
        ""
    };
    println!("{mark} {when}  {class}  {:<28} {item}{print}", kind(event));
    let details: Vec<String> = event
        .fields
        .data
        .iter()
        .flatten()
        .filter(|(key, _)| key.as_str() != "pid")
        .map(|(key, value)| match value {
            Value::Bool(true) => key.clone(),
            Value::String(text) => format!("{key}={}", cut(text)),
            other => format!("{key}={other}"),
        })
        .collect();
    if !details.is_empty() {
        println!("              {}", details.join("  "));
    }
}

fn cut(text: &str) -> String {
    if text.chars().count() <= SHOWN {
        text.to_owned()
    } else {
        format!("{}…", text.chars().take(SHOWN).collect::<String>())
    }
}
