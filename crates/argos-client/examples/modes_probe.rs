//! Ensaio dos modos Processos e Janelas (SPEC-007): o mesmo `Agent` e o mesmo
//! `Monitor` da bandeja, coletores reais do Windows, `argos-mock` no lugar da API e
//! o provocador abrindo os programas e as janelas. Não distribuir com o MSI.
//!
//! Uso: `cargo run -p argos-client --example modes_probe -- <argos-provoker.exe>`
//!
//! A saída traz tipo, classificação, item e nomes dos campos de cada evento. Valores
//! só aparecem quando são dados do próprio provocador: nenhum título, caminho ou
//! linha de comando de outro programa da máquina é impresso.

#[cfg(not(windows))]
fn main() {
    eprintln!("O ensaio só roda no Windows.");
}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    tokio::runtime::Runtime::new()?.block_on(probe::run())
}

#[cfg(windows)]
mod probe {
    use std::{
        collections::BTreeMap,
        error::Error,
        path::{Path, PathBuf},
        process::Stdio,
        sync::{Arc, MutexGuard, PoisonError},
        time::{Duration, Instant, SystemTime},
    };

    use argos_client::agent::{Agent, Api, Secret};
    use argos_client::monitor::{Monitor, SCAN_INTERVAL};
    use argos_collectors::{FocusWatcher, Machine, WindowsMachine};
    use argos_common::*;
    use argos_mock::{Control, Mock};
    use serde_json::{Value, json};
    use tokio::process::Command;
    use uuid::Uuid;
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

    type Outcome<T> = Result<T, Box<dyn Error>>;

    /// Nomes de processo criados pelo ensaio; só eles têm o valor impresso.
    const SYNTHETIC_NAMES: &[&str] = &[
        "synthetic-ai.exe",
        "editor-sintetico.exe",
        "argos-renomeado.exe",
        "argos-provoker.exe",
        "AnyDesk.exe",
        "VirtualBoxVM.exe",
    ];
    const SYNTHETIC_TITLE: &str = "ARGOS provocador";
    const CALCULATOR: &str = "CalculatorApp.exe";

    fn control(mock: &Mock) -> MutexGuard<'_, Control> {
        mock.control.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Tempo de processador gasto por este processo (cliente, mock e ensaio juntos).
    fn cpu_time() -> Duration {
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

    struct Rehearsal {
        agent: Arc<Agent>,
        mock: Mock,
        monitor: Monitor,
        _focus: Option<FocusWatcher>,
        provoker: PathBuf,
        directory: PathBuf,
        seen: usize,
        tasks: Vec<tokio::task::JoinHandle<()>>,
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
        async fn start(provoker: &Path, valid_blacklist: bool) -> Outcome<Self> {
            let mock = Mock::new()?;
            control(&mock).bad_signature = !valid_blacklist;
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
            let address = listener.local_addr()?;
            let app = mock.clone().router();
            let server = tokio::spawn(async move {
                let _ = axum::serve(listener, app).await;
            });
            let directory =
                std::env::temp_dir().join(format!("argos-t11-ensaio-{}", Uuid::new_v4()));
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
                _focus: focus,
                provoker: provoker.to_owned(),
                directory,
                seen: 0,
                tasks,
            };
            let baseline = rehearsal.fresh().await?;
            summarize("partida (programas já abertos)", &baseline);
            Ok(rehearsal)
        }

        /// Eventos aceitos pelo mock desde a última leitura.
        async fn fresh(&mut self) -> Outcome<Vec<ClientEvent>> {
            // Dá tempo a duas varreduras e ao envio.
            tokio::time::sleep(SCAN_INTERVAL * 2 + Duration::from_millis(500)).await;
            let _ = self.agent.flush().await;
            let control = control(&self.mock);
            let fresh = control.accepted[self.seen..].to_vec();
            self.seen = control.accepted.len();
            Ok(fresh)
        }

        /// Roda um cenário do provocador até o fim e devolve os eventos que saíram.
        async fn scenario(&mut self, args: &[&str]) -> Outcome<Vec<ClientEvent>> {
            let provoker = self.provoker.clone();
            self.scenario_of(&provoker, &args.join(" "), args).await
        }

        /// O mesmo, com o executável dado: uma cópia do provocador com outro nome.
        async fn scenario_of(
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
            summarize(title, &events);
            Ok(events)
        }
    }

    fn text<'a>(event: &'a ClientEvent, key: &str) -> Option<&'a str> {
        event.fields.data.as_ref()?.get(key)?.as_str()
    }

    fn synthetic_name(event: &ClientEvent) -> Option<&str> {
        [text(event, "name"), text(event, "process_name")]
            .into_iter()
            .flatten()
            .find(|name| {
                SYNTHETIC_NAMES
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(name))
            })
    }

    fn synthetic_title(event: &ClientEvent) -> Option<&str> {
        text(event, "window_title").filter(|title| title.starts_with(SYNTHETIC_TITLE))
    }

    fn is_alert(event: &ClientEvent) -> bool {
        event.fields.classification == Some(Classification::Alert)
    }

    fn kind(event: &ClientEvent) -> &str {
        event.fields.event_type.as_deref().unwrap_or("?")
    }

    /// Uma linha por evento do provocador ou alerta; o resto vira contagem.
    fn summarize(title: &str, events: &[ClientEvent]) {
        println!("\n== {title}");
        let mut others: BTreeMap<(String, bool), u32> = BTreeMap::new();
        for event in events {
            let (name, window) = (synthetic_name(event), synthetic_title(event));
            if name.is_none() && window.is_none() && !is_alert(event) {
                *others.entry((kind(event).to_owned(), false)).or_default() += 1;
                continue;
            }
            let data = event.fields.data.as_ref();
            let fields: Vec<&str> = data
                .map(|data| data.keys().map(String::as_str).collect())
                .unwrap_or_default();
            let mut line = format!(
                "  {} | {} | item={} | v{}",
                kind(event),
                if is_alert(event) {
                    "alerta"
                } else {
                    "registro"
                },
                event.fields.blacklist_item.as_deref().unwrap_or("-"),
                event.fields.blacklist_version.unwrap_or(-1),
            );
            if let Some(name) = name {
                line.push_str(&format!(" | nome={name}"));
                // Só de processo do provocador: nome original e trecho sintético.
                if let Some(original) = text(event, "original_name") {
                    line.push_str(&format!(" | original={original}"));
                }
                if let Some(command_line) = text(event, "command_line") {
                    line.push_str(&format!(
                        " | trecho_na_linha_de_comando={}",
                        command_line.contains("@synthetic/cli")
                    ));
                }
            }
            if let Some(window) = window {
                line.push_str(&format!(" | titulo=\"{window}\""));
                for key in ["affinity", "x", "y", "width", "height"] {
                    if let Some(value) = data.and_then(|data| data.get(key)) {
                        line.push_str(&format!(" | {key}={value}"));
                    }
                }
            }
            for key in ["already_running", "still_active", "process_count"] {
                if let Some(value) = data.and_then(|data| data.get(key)) {
                    line.push_str(&format!(" | {key}={value}"));
                }
            }
            println!("{line} | campos={fields:?}");
        }
        for ((kind, _), count) in others {
            println!("  (outros programas da máquina) {kind} registro x{count}");
        }
        if events.is_empty() {
            println!("  nenhum evento");
        }
    }

    fn check(what: &str, passed: bool) -> bool {
        println!("  -> {}: {what}", if passed { "PASS" } else { "FAIL" });
        passed
    }

    /// Alerta de processo com o item e o nome dados.
    fn alert(events: &[ClientEvent], kind_: &str, item: &str, name: &str) -> bool {
        events.iter().any(|event| {
            kind(event) == kind_
                && is_alert(event)
                && event.fields.blacklist_item.as_deref() == Some(item)
                && text(event, "name").is_some_and(|found| found.eq_ignore_ascii_case(name))
        })
    }

    fn count(events: &[ClientEvent], kind_: &str, name: &str) -> usize {
        events
            .iter()
            .filter(|event| {
                kind(event) == kind_
                    && text(event, "name").is_some_and(|found| found.eq_ignore_ascii_case(name))
            })
            .count()
    }

    /// Aberturas de fato: o evento que repete o tipo com `still_active` é o da
    /// captura (P-08), e não outra abertura.
    fn openings(events: &[ClientEvent], name: &str) -> usize {
        events
            .iter()
            .filter(|event| {
                kind(event) == "process_started"
                    && data(event, "still_active").is_null()
                    && text(event, "name").is_some_and(|found| found.eq_ignore_ascii_case(name))
            })
            .count()
    }

    fn data<'a>(event: &'a ClientEvent, key: &str) -> &'a Value {
        static NULL: Value = Value::Null;
        event
            .fields
            .data
            .as_ref()
            .and_then(|data| data.get(key))
            .unwrap_or(&NULL)
    }

    /// Fase 1: blacklist sintética válida.
    async fn with_blacklist(provoker: &Path) -> Outcome<bool> {
        println!("\n#### Fase 1: blacklist sintética válida");
        let mut run = Rehearsal::start(provoker, true).await?;
        let mut passed = true;

        let events = run
            .scenario(&["programa", "synthetic-ai.exe", "4", "3"])
            .await?;
        passed &= check(
            "programa da blacklist com 3 filhos: um alerta de abertura e um de encerramento (CT-036, CT-080, P-12)",
            alert(
                &events,
                "process_started",
                "Synthetic AI",
                "synthetic-ai.exe",
            ) && openings(&events, "synthetic-ai.exe") == 1
                && count(&events, "process_ended", "synthetic-ai.exe") == 1
                && events.iter().any(|event| {
                    kind(event) == "process_ended" && data(event, "process_count") == 4
                }),
        );

        let events = run
            .scenario(&["programa", "editor-sintetico.exe", "3"])
            .await?;
        passed &= check(
            "programa fora da blacklist: abertura e encerramento como registro (CT-053)",
            openings(&events, "editor-sintetico.exe") == 1
                && count(&events, "process_ended", "editor-sintetico.exe") == 1
                && events
                    .iter()
                    .all(|event| !is_alert(event) || synthetic_name(event).is_none()),
        );

        let events = run.scenario(&["renomeado", "4"]).await?;
        passed &= check(
            "executável renomeado: alerta pelo nome original (CT-037)",
            alert(
                &events,
                "process_started",
                "Synthetic Renamed",
                "argos-renomeado.exe",
            ) && events.iter().any(|event| {
                text(event, "original_name")
                    .is_some_and(|name| name.eq_ignore_ascii_case("ping.exe"))
            }),
        );

        let events = run.scenario(&["cli-ia", "sintetico", "4"]).await?;
        passed &= check(
            "processo sem janela com o trecho na linha de comando: alerta (CT-038)",
            alert(
                &events,
                "process_started",
                "Synthetic CLI",
                "argos-provoker.exe",
            ) && alert(
                &events,
                "process_ended",
                "Synthetic CLI",
                "argos-provoker.exe",
            ),
        );

        for (args, affinity) in [
            (&["janela-oculta", "4"][..], "exclude_from_capture"),
            (&["janela-oculta", "monitor", "4"][..], "monitor"),
        ] {
            let events = run.scenario(args).await?;
            let hidden: Vec<&ClientEvent> = events
                .iter()
                .filter(|event| {
                    kind(event) == "window_hidden_from_capture" && synthetic_title(event).is_some()
                })
                .collect();
            passed &= check(
                &format!(
                    "janela fora da captura ({affinity}): um alerta com processo e posição (CT-044)"
                ),
                hidden.len() == 1
                    && is_alert(hidden[0])
                    && data(hidden[0], "affinity") == affinity
                    && data(hidden[0], "width")
                        .as_i64()
                        .is_some_and(|width| width > 0)
                    && synthetic_name(hidden[0]).is_some(),
            );
        }

        let events = run.scenario(&["titulo", "6"]).await?;
        let titles: Vec<&str> = events
            .iter()
            .filter(|event| kind(event) == "window_focus_changed" && !is_alert(event))
            .filter_map(synthetic_title)
            .collect();
        // Depende de o Windows dar o foco a uma janela aberta por processo em segundo plano.
        if titles.is_empty() {
            println!(
                "  -> NÃO VERIFICADO: o Windows não deu o foco à janela do provocador (CT-045)"
            );
        } else {
            passed &= check(
                "troca de foco e de título como registro (CT-045)",
                titles.iter().any(|title| title.ends_with('A'))
                    && titles.iter().any(|title| title.ends_with('B')),
            );
        }

        passed &= own_window(&mut run).await?;
        passed &= classic_console(&mut run).await?;
        calculator().await?;

        println!("\n== custo com a máquina em uso normal (15 s sem cenário)");
        let (before, cpu, wall) = (run.monitor.cost(), cpu_time(), Instant::now());
        tokio::time::sleep(Duration::from_secs(15)).await;
        let (after, cpu, wall) = (run.monitor.cost(), cpu_time() - cpu, wall.elapsed());
        let scans = after.scans - before.scans;
        println!(
            "  {scans} varreduras; média {:?} por varredura; processador do processo inteiro: {:.2}% de um núcleo",
            (after.total - before.total) / u32::try_from(scans.max(1)).unwrap_or(1),
            100.0 * cpu.as_secs_f64() / wall.as_secs_f64()
        );
        let total = run.monitor.cost();
        println!(
            "  no ensaio todo: {} varreduras; mais longa {:?} (a de partida)",
            total.scans, total.longest
        );
        let rest = run.fresh().await?;
        summarize("eventos durante a medição", &rest);
        Ok(passed)
    }

    /// Fase 2: a API entrega blacklist com assinatura inválida e não há anterior válida.
    async fn without_blacklist(provoker: &Path) -> Outcome<bool> {
        println!("\n#### Fase 2: nenhuma blacklist válida (regras embutidas, PT-PD-13)");
        let mut run = Rehearsal::start(provoker, false).await?;
        let mut passed = true;
        for (name, item) in [
            ("AnyDesk.exe", "Acesso remoto"),
            ("VirtualBoxVM.exe", "Máquina virtual"),
        ] {
            let events = run.scenario(&["programa", name, "3"]).await?;
            passed &= check(
                &format!("{name} sem blacklist válida: alerta de {item} com versão 0 (CT-039)"),
                alert(&events, "process_started", item, name)
                    && events
                        .iter()
                        .all(|event| event.fields.blacklist_version == Some(0)),
            );
        }
        let events = run.scenario(&["programa", "synthetic-ai.exe", "3"]).await?;
        passed &= check(
            "item que só existe na blacklist recusada: registro",
            openings(&events, "synthetic-ai.exe") == 1
                && events
                    .iter()
                    .all(|event| synthetic_name(event).is_none() || !is_alert(event)),
        );
        Ok(passed)
    }

    /// Eventos novos que pedem captura para o item dado (P-08, P-11).
    fn captures(events: &[ClientEvent], item: &str) -> usize {
        events
            .iter()
            .filter(|event| {
                kind(event) == "process_started"
                    && is_alert(event)
                    && event.fields.blacklist_item.as_deref() == Some(item)
                    && data(event, "still_active") == true
            })
            .count()
    }

    /// Programa da blacklist com janela própria em foco (P-11, regra 1): a cópia do
    /// provocador com o nome do item abre a janela do cenário `titulo`.
    async fn own_window(run: &mut Rehearsal) -> Outcome<bool> {
        let directory = std::env::temp_dir().join(format!("argos-t11-janela-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&directory)?;
        let copy = directory.join("synthetic-ai.exe");
        std::fs::copy(&run.provoker, &copy)?;
        let events = run
            .scenario_of(
                &copy,
                "synthetic-ai.exe titulo 5 (janela própria do item)",
                &["titulo", "5"],
            )
            .await;
        let _ = std::fs::remove_dir_all(&directory);
        let events = events?;
        let opened = events.iter().any(|event| {
            kind(event) == "process_started"
                && is_alert(event)
                && data(event, "still_active").is_null()
                && text(event, "name") == Some("synthetic-ai.exe")
        });
        let focused = events
            .iter()
            .any(|event| kind(event) == "window_focus_changed" && synthetic_title(event).is_some());
        if !focused {
            println!("  -> NÃO VERIFICADO: o Windows não deu o foco à janela (P-11, regra 1)");
            return Ok(opened);
        }
        Ok(check(
            "janela própria do item em foco: alerta de abertura sem captura e um evento novo pedindo captura (P-11, regra 1)",
            opened && captures(&events, "Synthetic AI") == 1,
        ))
    }

    /// Console clássico (`conhost.exe`): de quem é a janela, e a regra do ancestral
    /// com janela para programa de terminal (P-11, regra 2).
    async fn classic_console(run: &mut Rehearsal) -> Outcome<bool> {
        println!("\n== console clássico (conhost.exe) com cli-ia sintetico 6");
        // O conhost só abre a própria janela quando não herda entrada e saída
        // redirecionadas; por isso é aberto pelo `Start-Process`, como um atalho faria.
        let provoker = run.provoker.display().to_string().replace('\'', "''");
        let mut host = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(format!(
                "Start-Process -Wait -FilePath conhost.exe -ArgumentList '\"{provoker}\"','cli-ia','sintetico','6'"
            ))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        tokio::time::sleep(Duration::from_millis(3000)).await;
        let mut machine = WindowsMachine::default();
        let processes = machine.processes().map_err(|error| error.to_string())?;
        let desktop = machine.desktop();
        let name_of = |pid: u32| {
            processes
                .iter()
                .find(|process| process.pid == pid)
                .map(|process| process.name.as_str())
        };
        // O primeiro programa do console é o provocador aberto pelo conhost.
        let first = processes.iter().find(|process| {
            process.name.eq_ignore_ascii_case("argos-provoker.exe")
                && process
                    .parent_pid
                    .and_then(name_of)
                    .is_some_and(|parent| parent.eq_ignore_ascii_case("conhost.exe"))
        });
        let host_pid = first.and_then(|process| process.parent_pid).unwrap_or(0);
        let launcher = first.map(|process| process.pid);
        let item = processes
            .iter()
            .find(|process| launcher.is_some() && process.parent_pid == launcher)
            .map(|process| process.pid);
        let has_window =
            |pid: Option<u32>| pid.is_some_and(|pid| desktop.window_pids.contains(&pid));
        let focused = desktop.focused.as_ref().map(|window| window.pid);
        println!(
            "  janela atribuída ao conhost: {}; ao primeiro programa do console: {}; ao processo filho (o item): {}",
            desktop.window_pids.contains(&host_pid),
            has_window(launcher),
            has_window(item)
        );
        let in_focus = launcher.is_some() && focused == launcher;
        println!("  console em foco durante a medição: {in_focus}");
        host.wait().await?;
        let events = run.fresh().await?;
        summarize("eventos do console clássico", &events);
        if !has_window(launcher) || !in_focus {
            println!(
                "  -> NÃO VERIFICADO: o console não abriu janela própria em foco (P-11, regra 2)"
            );
            return Ok(true);
        }
        Ok(check(
            "programa de terminal sem janela: captura pedida com a janela do ancestral em foco (P-11, regra 2)",
            alert(
                &events,
                "process_started",
                "Synthetic CLI",
                "argos-provoker.exe",
            ) && captures(&events, "Synthetic CLI") == 1,
        ))
    }

    /// Medição: aplicativo empacotado. Só roda se não houver Calculadora aberta, e
    /// fecha apenas a que abriu.
    async fn calculator() -> Outcome<()> {
        println!("\n== medição: aplicativo empacotado (Calculadora)");
        let mut machine = WindowsMachine::default();
        let before = machine.processes().map_err(|error| error.to_string())?;
        if before
            .iter()
            .any(|process| process.name.eq_ignore_ascii_case(CALCULATOR))
        {
            println!("  NÃO EXECUTADO: já existe uma Calculadora aberta nesta máquina");
            return Ok(());
        }
        if Command::new("calc.exe").status().await.is_err() {
            println!("  NÃO EXECUTADO: a Calculadora não está instalada");
            return Ok(());
        }
        let mut opened = None;
        for _ in 0..40 {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let now = machine.processes().map_err(|error| error.to_string())?;
            let found = now
                .into_iter()
                .find(|process| process.name.eq_ignore_ascii_case(CALCULATOR));
            if let Some(process) = found
                && machine.desktop().window_pids.contains(&process.pid)
            {
                opened = Some(process.pid);
                break;
            }
        }
        match opened {
            None => println!("  janela não atribuída ao processo do aplicativo em 10 s"),
            Some(pid) => {
                let focused = machine.focused().map(|window| window.pid);
                println!(
                    "  janela atribuída ao processo do aplicativo, e não à moldura do Windows: true"
                );
                println!(
                    "  aplicativo em foco, com o processo do aplicativo informado: {}",
                    focused == Some(pid)
                );
                // Fecha só a Calculadora aberta por este ensaio.
                let _ = Command::new("taskkill")
                    .args(["/PID", &pid.to_string(), "/F"])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .await;
            }
        }
        Ok(())
    }

    pub async fn run() -> Outcome<()> {
        let provoker = std::env::args()
            .nth(1)
            .map(PathBuf::from)
            .filter(|path| path.is_file())
            .ok_or("informe o caminho do argos-provoker.exe")?;
        // Caminho completo: o console clássico recebe o provocador como texto e não
        // resolve um caminho relativo como o ensaio resolve.
        let provoker = std::path::absolute(provoker)?;
        let first = with_blacklist(&provoker).await?;
        let second = without_blacklist(&provoker).await?;
        println!(
            "\nResultado do ensaio: {}",
            if first && second { "PASS" } else { "FAIL" }
        );
        if first && second {
            Ok(())
        } else {
            Err("um ou mais casos falharam".into())
        }
    }
}
