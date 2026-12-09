//! Parte comum dos ensaios na máquina real: o mesmo `Agent` e o mesmo `Monitor` da
//! bandeja, coletores reais do Windows, `argos-mock` no lugar da API e o provocador.
//! Cada ensaio usa uma parte do que está aqui.
#![allow(dead_code)]

use std::{
    error::Error,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime},
};

use argos_client::agent::{Agent, Api, Secret};
use argos_client::monitor::{Monitor, SCAN_INTERVAL};
use argos_collectors::{FocusWatcher, WindowsMachine};
use argos_common::*;
use argos_mock::{Control, Mock};
use serde_json::{Value, json};
use tokio::process::{Child, Command};
use uuid::Uuid;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

pub type Outcome<T> = Result<T, Box<dyn Error>>;
/// Como o ensaio mostra os eventos de um cenário, sem expor dados da máquina.
pub type Summary = fn(&str, &[ClientEvent]);

pub fn control(mock: &Mock) -> MutexGuard<'_, Control> {
    mock.control.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Tempo de processador gasto por este processo (cliente, mock e ensaio juntos).
pub fn cpu_time() -> Duration {
    let mut times = [FILETIME::default(); 4];
    let [created, exited, kernel, user] = &mut times;
    // SAFETY: os quatro destinos vivem durante a chamada.
    let read = unsafe { GetProcessTimes(GetCurrentProcess(), created, exited, kernel, user) };
    if read.is_err() {
        return Duration::ZERO;
    }
    let ticks =
        |time: FILETIME| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
    Duration::from_nanos((ticks(times[2]) + ticks(times[3])) * 100)
}

/// Caminho completo do provocador, dado como primeiro argumento do ensaio.
pub fn provoker_path() -> Outcome<PathBuf> {
    let provoker = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .ok_or("informe o caminho do argos-provoker.exe")?;
    // Caminho completo: o console clássico recebe o provocador como texto e não
    // resolve um caminho relativo como o ensaio resolve.
    Ok(std::path::absolute(provoker)?)
}

/// Abre um cenário do provocador sem esperar o fim. Quem chama espera: o cenário
/// só apaga o que criou quando termina por conta própria.
pub fn background(provoker: &Path, args: &[&str]) -> Outcome<Child> {
    Ok(Command::new(provoker)
        .args(args)
        .stdout(Stdio::null())
        .spawn()?)
}

pub struct Rehearsal {
    pub agent: Arc<Agent>,
    pub mock: Mock,
    pub monitor: Monitor,
    pub provoker: PathBuf,
    /// Eventos da varredura de partida: o que já estava aberto.
    pub baseline: Vec<ClientEvent>,
    _focus: Option<FocusWatcher>,
    directory: PathBuf,
    seen: usize,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    summary: Summary,
}

impl Drop for Rehearsal {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

impl Rehearsal {
    /// Sobe o mock e o agente, autoriza o monitoramento e espera a varredura de partida.
    pub async fn start(provoker: &Path, valid_blacklist: bool, summary: Summary) -> Outcome<Self> {
        let mock = Mock::new()?;
        control(&mock).bad_signature = !valid_blacklist;
        // Teste manual da T25: os prints aceitos ficam nesta pasta como `{evidence_id}.jpg`.
        if let Some(directory) = std::env::var_os("ARGOS_PRINTS_DIR") {
            let directory = std::path::PathBuf::from(directory);
            std::fs::create_dir_all(&directory)?;
            control(&mock).evidence_dir = Some(directory);
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let app = mock.clone().router();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let directory = std::env::temp_dir().join(format!("argos-ensaio-{}", Uuid::new_v4()));
        let agent = Agent::open(Api::new(&format!("http://{address}/api/v1"))?, &directory)?;
        agent.set_token(
            "synthetic-owner",
            Secret::new("synthetic-access-token".into()),
            SystemTime::now() + Duration::from_secs(3600),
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
        let tasks = vec![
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
        println!("  aviso de troca de foco ativo: {}", focus.is_some());
        let started = Instant::now();
        while monitor.cost().scans == 0 {
            if started.elapsed() > Duration::from_secs(120) {
                return Err("a varredura de partida não terminou em 120 s".into());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        println!(
            "  versão da blacklist: {}; varredura de partida: {:?}",
            agent.view().await?.blacklist_version,
            monitor.cost().longest
        );
        let mut rehearsal = Self {
            agent,
            mock,
            monitor,
            provoker: provoker.to_owned(),
            baseline: Vec::new(),
            _focus: focus,
            directory,
            seen: 0,
            tasks,
            summary,
        };
        rehearsal.baseline = rehearsal.fresh().await?;
        summary("partida (o que já estava aberto)", &rehearsal.baseline);
        Ok(rehearsal)
    }

    /// Eventos aceitos pelo mock desde a última leitura.
    pub async fn fresh(&mut self) -> Outcome<Vec<ClientEvent>> {
        // Dá tempo a duas varreduras e ao envio.
        tokio::time::sleep(SCAN_INTERVAL * 2 + Duration::from_millis(500)).await;
        let _ = self.agent.flush().await;
        let control = control(&self.mock);
        let fresh = control.accepted[self.seen..].to_vec();
        self.seen = control.accepted.len();
        Ok(fresh)
    }

    /// Roda um cenário do provocador até o fim e devolve os eventos que saíram.
    pub async fn scenario(&mut self, args: &[&str]) -> Outcome<Vec<ClientEvent>> {
        let provoker = self.provoker.clone();
        self.scenario_of(&provoker, &args.join(" "), args).await
    }

    /// Roda um cenário que pode não se cumprir nesta máquina (depende do foco das
    /// janelas): devolve `None` quando o provocador avisa que não cumpriu.
    pub async fn attempt(&mut self, args: &[&str]) -> Outcome<Option<Vec<ClientEvent>>> {
        let status = Command::new(&self.provoker)
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await?;
        let events = self.fresh().await?;
        (self.summary)(&args.join(" "), &events);
        Ok(status.success().then_some(events))
    }

    /// O mesmo, com o executável dado: uma cópia do provocador com outro nome.
    pub async fn scenario_of(
        &mut self,
        program: &Path,
        title: &str,
        args: &[&str],
    ) -> Outcome<Vec<ClientEvent>> {
        let status = Command::new(program)
            .args(args)
            .stdout(Stdio::null())
            .status()
            .await?;
        if !status.success() {
            return Err(format!("o provocador falhou no cenário {args:?}").into());
        }
        let events = self.fresh().await?;
        (self.summary)(title, &events);
        Ok(events)
    }
}

pub fn text<'a>(event: &'a ClientEvent, key: &str) -> Option<&'a str> {
    event.fields.data.as_ref()?.get(key)?.as_str()
}

pub fn data<'a>(event: &'a ClientEvent, key: &str) -> &'a Value {
    static NULL: Value = Value::Null;
    event
        .fields
        .data
        .as_ref()
        .and_then(|data| data.get(key))
        .unwrap_or(&NULL)
}

/// Nomes dos campos de `data`, sem os valores.
pub fn fields(event: &ClientEvent) -> Vec<&str> {
    event
        .fields
        .data
        .as_ref()
        .map(|data| data.keys().map(String::as_str).collect())
        .unwrap_or_default()
}

pub fn is_alert(event: &ClientEvent) -> bool {
    event.fields.classification == Some(Classification::Alert)
}

pub fn kind(event: &ClientEvent) -> &str {
    event.fields.event_type.as_deref().unwrap_or("?")
}

pub fn check(what: &str, passed: bool) -> bool {
    println!("  -> {}: {what}", if passed { "PASS" } else { "FAIL" });
    passed
}
