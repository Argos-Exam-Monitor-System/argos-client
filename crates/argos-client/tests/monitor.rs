//! Modos de coleta ligados ao agente, com máquina de mentira e o `argos-mock` no
//! lugar da API (SPEC-007 e SPEC-009). Só dados sintéticos.

// Num `mod` de teste o `unwrap` é aceito também nas funções de apoio.
#[cfg(test)]
mod monitor {
    use std::{
        collections::HashMap,
        path::PathBuf,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
        },
        time::{Duration, SystemTime},
    };

    use argos_client::agent::{Agent, Api, Secret};
    use argos_client::monitor::{EXTENSIONS_EVERY, Monitor};
    use argos_collectors::{
        BrowserKind, BrowserSeen, CollectError, ConcealedWindow, DesktopSeen, DevicesSeen,
        DriveBusSeen, DriveSeen, ExtensionHost, ExtensionOrigin, ExtensionSeen, IntegritySeen,
        Machine, ProcessFacts, ProcessSeen, Screenshot, TimeZoneSeen, WindowSeen,
    };
    use argos_common::*;
    use argos_mock::Mock;
    use serde_json::{Value, json};
    use uuid::Uuid;

    /// O que a máquina de mentira mostra e quantas vezes foi lida.
    #[derive(Default)]
    struct Script {
        processes: Vec<ProcessSeen>,
        facts: HashMap<u32, ProcessFacts>,
        desktop: DesktopSeen,
        unreadable: bool,
        scans: u64,
        focus_reads: u64,
        /// `None` é o navegador que não respondeu a tempo.
        browsers: Option<Vec<BrowserSeen>>,
        integrity: IntegritySeen,
        /// `None` é a leitura de extensões que ainda não ficou pronta.
        extensions: Option<Vec<ExtensionSeen>>,
        devices: DevicesSeen,
        /// Leituras de navegador, integridade e dispositivos.
        environment_reads: u64,
        extension_reads: u64,
        /// Print que a máquina devolve; `None` é a captura que falhou.
        screen: Option<Screenshot>,
        captures: u64,
    }

    #[derive(Clone, Default)]
    struct FakeMachine(Arc<Mutex<Script>>);

    impl Machine for FakeMachine {
        fn processes(&mut self) -> Result<Vec<ProcessSeen>, CollectError> {
            let mut script = self.0.lock().unwrap();
            script.scans += 1;
            if script.unreadable {
                return Err(CollectError("synthetic failure".into()));
            }
            Ok(script.processes.clone())
        }
        fn facts(&mut self, processes: &[ProcessSeen]) -> Vec<ProcessFacts> {
            let script = self.0.lock().unwrap();
            processes
                .iter()
                .map(|process| script.facts.get(&process.pid).cloned().unwrap_or_default())
                .collect()
        }
        fn desktop(&mut self) -> DesktopSeen {
            self.0.lock().unwrap().desktop.clone()
        }
        fn focused(&mut self) -> Option<WindowSeen> {
            let mut script = self.0.lock().unwrap();
            script.focus_reads += 1;
            script.desktop.focused.clone()
        }
        fn browsers(&mut self) -> Option<Vec<BrowserSeen>> {
            let mut script = self.0.lock().unwrap();
            script.environment_reads += 1;
            script.browsers.clone()
        }
        fn integrity(&mut self) -> IntegritySeen {
            let mut script = self.0.lock().unwrap();
            script.environment_reads += 1;
            script.integrity.clone()
        }
        fn extensions(&mut self) -> Option<Vec<ExtensionSeen>> {
            let mut script = self.0.lock().unwrap();
            script.extension_reads += 1;
            script.extensions.clone()
        }
        fn devices(&mut self) -> DevicesSeen {
            let mut script = self.0.lock().unwrap();
            script.environment_reads += 1;
            script.devices.clone()
        }
        fn capture(&mut self) -> Option<Screenshot> {
            let mut script = self.0.lock().unwrap();
            script.captures += 1;
            script.screen.clone()
        }
    }

    impl FakeMachine {
        fn open(&self, pid: u32, parent: u32, name: &str, started_at: u64) {
            let mut script = self.0.lock().unwrap();
            script.processes.push(ProcessSeen {
                pid,
                parent_pid: Some(parent),
                name: name.into(),
                started_at,
            });
            script.facts.insert(
                pid,
                ProcessFacts {
                    path: Some(format!(r"C:\Synthetic\{name}")),
                    ..ProcessFacts::default()
                },
            );
        }
        fn close(&self, pid: u32) {
            let mut script = self.0.lock().unwrap();
            script.processes.retain(|process| process.pid != pid);
        }
        fn focus(&self, handle: u64, pid: u32, name: &str, title: &str) {
            let mut script = self.0.lock().unwrap();
            script.desktop.window_pids.insert(pid);
            script.desktop.focused = Some(WindowSeen {
                handle,
                pid,
                process_name: Some(name.into()),
                title: title.into(),
            });
        }
        fn scans(&self) -> u64 {
            self.0.lock().unwrap().scans
        }
        /// Espera varreduras inteiras depois do que o teste acabou de mudar.
        async fn settle(&self) {
            let target = self.scans() + 3;
            wait(|| self.scans() >= target).await;
        }
        /// Espera o bastante para as extensões serem conferidas de novo.
        async fn settle_extensions(&self) {
            let target = self.scans() + EXTENSIONS_EVERY + 3;
            wait(|| self.scans() >= target).await;
        }
        fn browse(&self, windows: Vec<BrowserSeen>) {
            self.0.lock().unwrap().browsers = Some(windows);
        }
        fn install(&self, extensions: Vec<ExtensionSeen>) {
            self.0.lock().unwrap().extensions = Some(extensions);
        }
    }

    fn page(handle: u64, browser: BrowserKind, address: &str) -> BrowserSeen {
        BrowserSeen {
            handle,
            pid: 500,
            browser,
            address: address.into(),
            editing: false,
        }
    }

    fn store(id: &str) -> ExtensionSeen {
        ExtensionSeen {
            host: ExtensionHost::Browser {
                browser: BrowserKind::Chrome,
                origin: ExtensionOrigin::Store,
            },
            id: id.into(),
            name: Some("Synthetic".into()),
            version: Some("1.0.0".into()),
        }
    }

    async fn wait(done: impl Fn() -> bool) {
        for _ in 0..500 {
            if done() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("a condição esperada não aconteceu em 5 segundos");
    }

    struct Fixture {
        agent: Arc<Agent>,
        mock: Mock,
        machine: FakeMachine,
        task: tokio::task::JoinHandle<()>,
        directory: PathBuf,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            self.task.abort();
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    impl Fixture {
        async fn new() -> Self {
            let mock = Mock::new().unwrap();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let app = mock.clone().router();
            let task = tokio::spawn(async move {
                axum::serve(listener, app).await.unwrap();
            });
            let directory = std::env::temp_dir().join(format!("argos-t11-test-{}", Uuid::new_v4()));
            let url = format!("http://{address}/api/v1");
            let agent = Agent::open(Api::new(&url).unwrap(), &directory).unwrap();
            agent
                .set_token(
                    "synthetic-owner",
                    Secret::new("synthetic-access-token".into()),
                    SystemTime::now() + Duration::from_secs(3600),
                )
                .unwrap();
            let request: EnrollmentRequest = serde_json::from_value(json!({
                "code": "K7M2QX", "notice_accepted_at": "2026-12-06T12:00:00Z",
                "computer_id_hash": "0".repeat(64), "hostname": "SYNTHETIC",
                "windows_user": "90000004", "os": "Windows synthetic",
                "initial_state": {"programs": [], "browser_extensions": [], "vscode_extensions": [],
                    "monitors": [], "network": {"interfaces": []}, "proxy": {"enabled": false}}
            }))
            .unwrap();
            agent.enroll(&request).await.unwrap();
            let machine = FakeMachine::default();
            machine.open(100, 4, "explorer.exe", 10);
            {
                let mut script = machine.0.lock().unwrap();
                script.desktop.shell_pid = Some(100);
                script.desktop.window_pids.insert(100);
            }
            Self {
                agent,
                mock,
                machine,
                task,
                directory,
            }
        }

        async fn authorize(&self) {
            {
                let mut control = self.mock.control.lock().unwrap();
                control.session_status = SessionStatus::InProgress;
                control.participation_status = ParticipationStatus::Approved;
            }
            self.agent.heartbeat().await.unwrap();
        }

        fn monitor(&self, interval: Duration) -> Monitor {
            Monitor::start(
                Arc::clone(&self.agent),
                tokio::runtime::Handle::current(),
                self.machine.clone(),
                interval,
            )
            .unwrap()
        }

        /// Eventos dos modos Processos e Janelas já aceitos pelo mock, na ordem da fila.
        async fn events(&self) -> Vec<ClientEvent> {
            self.accepted(&["process_", "window_"]).await
        }

        /// Eventos dos modos da SPEC-009 já aceitos pelo mock, na ordem da fila.
        async fn environment(&self) -> Vec<ClientEvent> {
            self.accepted(&[
                "browser_",
                "vscode_",
                "debugger_",
                "clock_",
                "windows_session_",
                "monitor_",
                "removable_",
            ])
            .await
        }

        async fn accepted(&self, prefixes: &[&str]) -> Vec<ClientEvent> {
            self.agent.flush().await.unwrap();
            let control = self.mock.control.lock().unwrap();
            control
                .accepted
                .iter()
                .filter(|event| {
                    let kind = event.fields.event_type.as_deref().unwrap_or_default();
                    prefixes.iter().any(|prefix| kind.starts_with(prefix))
                })
                .cloned()
                .collect()
        }
    }

    fn kind(event: &ClientEvent) -> &str {
        event.fields.event_type.as_deref().unwrap_or_default()
    }

    fn field<'a>(event: &'a ClientEvent, name: &str) -> &'a Value {
        static NULL: Value = Value::Null;
        event
            .fields
            .data
            .as_ref()
            .and_then(|data| data.get(name))
            .unwrap_or(&NULL)
    }

    const FAST: Duration = Duration::from_millis(10);

    #[tokio::test(flavor = "multi_thread")]
    async fn machine_is_read_only_while_monitoring_is_authorized() {
        let f = Fixture::new().await;
        let _monitor = f.monitor(FAST);
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(f.machine.scans(), 0, "nada é lido antes da autorização");

        f.authorize().await;
        f.machine.settle().await;

        // Sessão encerrada: a leitura para.
        f.mock.control.lock().unwrap().session_status = SessionStatus::Finished;
        let _ = f.agent.heartbeat().await;
        wait(|| {
            let before = f.machine.scans();
            std::thread::sleep(Duration::from_millis(80));
            f.machine.scans() == before
        })
        .await;
        f.machine.open(300, 100, "synthetic-ai.exe", 30);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(
            f.events()
                .await
                .iter()
                .all(|event| field(event, "pid") != 300)
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn blacklist_program_becomes_alert_and_other_program_becomes_record() {
        let f = Fixture::new().await;
        f.authorize().await;
        let _monitor = f.monitor(FAST);
        f.machine.settle().await;
        assert!(
            f.events().await.is_empty(),
            "nada estava aberto além do Explorer"
        );

        f.machine.open(200, 100, "editor.exe", 20);
        f.machine.open(300, 100, "synthetic-ai.exe", 30);
        f.machine.open(301, 300, "synthetic-ai.exe", 31);
        f.machine.settle().await;
        let opened = f.events().await;
        assert_eq!(
            opened.iter().map(kind).collect::<Vec<_>>(),
            ["process_started"; 2]
        );
        assert_eq!(field(&opened[0], "name"), "editor.exe");
        assert_eq!(
            opened[0].fields.classification,
            Some(Classification::Record)
        );
        assert_eq!(opened[0].fields.blacklist_item, None);
        assert_eq!(field(&opened[1], "pid"), 300);
        assert_eq!(field(&opened[1], "path"), r"C:\Synthetic\synthetic-ai.exe");
        assert_eq!(opened[1].fields.classification, Some(Classification::Alert));
        assert_eq!(
            opened[1].fields.blacklist_item.as_deref(),
            Some("Synthetic AI")
        );
        assert_eq!(opened[1].fields.blacklist_version, Some(1));
        // Sem captura até a T25: o alerta segue sem evidência.
        assert_eq!(opened[1].fields.evidence_id, None);

        f.machine.close(300);
        f.machine.close(301);
        f.machine.settle().await;
        let all = f.events().await;
        assert_eq!(all.len(), 3);
        assert_eq!(kind(&all[2]), "process_ended");
        assert_eq!(field(&all[2], "process_count"), 2);
        assert_eq!(all[2].fields.classification, Some(Classification::Alert));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn programs_already_open_are_reported_once_when_monitoring_starts() {
        let f = Fixture::new().await;
        f.machine.open(200, 100, "editor.exe", 20);
        f.machine.open(300, 100, "synthetic-ai.exe", 30);
        f.authorize().await;
        let _monitor = f.monitor(FAST);
        f.machine.settle().await;
        let events = f.events().await;
        assert_eq!(events.len(), 1);
        assert_eq!(field(&events[0], "name"), "synthetic-ai.exe");
        assert_eq!(field(&events[0], "already_running"), true);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn focus_notice_is_recorded_without_waiting_for_the_scan() {
        let f = Fixture::new().await;
        f.authorize().await;
        f.machine.open(300, 100, "synthetic-ai.exe", 30);
        // Varredura só na partida: o que vier depois chega pelo aviso de foco.
        let monitor = f.monitor(Duration::from_secs(3600));
        wait(|| f.machine.scans() == 1).await;
        let notify = monitor.focus_notifier();

        f.machine.focus(7, 200, "editor.exe", "Synthetic notes");
        notify();
        wait(|| f.machine.0.lock().unwrap().focus_reads == 1).await;
        f.machine.focus(8, 300, "synthetic-ai.exe", "Synthetic AI");
        notify();
        wait(|| f.machine.0.lock().unwrap().focus_reads == 2).await;
        let mut events = Vec::new();
        for _ in 0..200 {
            events = f.events().await;
            if events.len() >= 4 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(f.machine.scans(), 1);
        let kinds: Vec<&str> = events.iter().map(kind).collect();
        assert_eq!(
            kinds,
            [
                "process_started",
                "window_focus_changed",
                "window_focus_changed",
                "process_started"
            ]
        );
        assert_eq!(field(&events[1], "window_title"), "Synthetic notes");
        assert_eq!(
            events[1].fields.classification,
            Some(Classification::Record)
        );
        assert_eq!(field(&events[2], "process_name"), "synthetic-ai.exe");
        // Janela do item em foco: evento novo, que na T25 leva a captura.
        assert_eq!(field(&events[3], "still_active"), true);
        assert_eq!(events[3].fields.classification, Some(Classification::Alert));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn hidden_window_becomes_a_general_signal_alert() {
        let f = Fixture::new().await;
        f.authorize().await;
        let _monitor = f.monitor(FAST);
        f.machine.settle().await;
        f.machine.0.lock().unwrap().desktop.concealed = vec![ConcealedWindow {
            handle: 9,
            pid: 400,
            process_name: Some("overlay.exe".into()),
            path: Some(r"C:\Synthetic\overlay.exe".into()),
            title: "Synthetic overlay".into(),
            x: 10,
            y: 20,
            width: 300,
            height: 200,
            affinity: 0x11,
        }];
        f.machine.settle().await;
        let events = f.events().await;
        assert_eq!(
            events.len(),
            1,
            "a mesma janela não repete o alerta a cada varredura"
        );
        assert_eq!(kind(&events[0]), "window_hidden_from_capture");
        assert_eq!(events[0].fields.classification, Some(Classification::Alert));
        assert_eq!(events[0].fields.blacklist_item, None);
        assert_eq!(field(&events[0], "affinity"), "exclude_from_capture");
        assert_eq!(field(&events[0], "width"), 300);
    }

    fn hidden(handle: u64, pid: u32) -> ConcealedWindow {
        ConcealedWindow {
            handle,
            pid,
            process_name: Some("overlay.exe".into()),
            path: Some(r"C:\Synthetic\overlay.exe".into()),
            title: "Synthetic overlay".into(),
            x: 10,
            y: 20,
            width: 300,
            height: 200,
            affinity: 0x11,
        }
    }

    /// Print sintético, do mesmo codificador do print real, sem ler a tela.
    fn screen() -> Screenshot {
        let pixels: Vec<u8> = (0..32 * 16).flat_map(|i| [i as u8, 90, 200, 0]).collect();
        argos_collectors::encode_print(&pixels, 32, 16).unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn alerts_of_the_same_scan_share_one_capture_with_one_evidence_each() {
        let f = Fixture::new().await;
        f.machine.0.lock().unwrap().screen = Some(screen());
        let _monitor = f.monitor(FAST);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(
            f.machine.0.lock().unwrap().captures,
            0,
            "sem autorização, sem print"
        );
        f.authorize().await;
        f.machine.settle().await;
        f.machine.0.lock().unwrap().desktop.concealed = vec![hidden(9, 400), hidden(10, 401)];
        f.machine.settle().await;
        let events = f.events().await;
        assert_eq!(events.len(), 2);
        assert_eq!(
            f.machine.0.lock().unwrap().captures,
            1,
            "uma captura por volta"
        );
        let ids: Vec<_> = events
            .iter()
            .map(|e| e.fields.evidence_id.unwrap())
            .collect();
        assert_ne!(
            ids[0], ids[1],
            "cada evento com a própria evidência (EVD-022)"
        );
        assert_eq!(
            events[0].fields.evidence_sha256,
            events[1].fields.evidence_sha256
        );
        assert!(f.agent.flush_prints().await.unwrap());
        assert!(f.agent.flush_prints().await.unwrap());
        let control = f.mock.control.lock().unwrap();
        let sent: Vec<_> = control.prints.iter().map(|print| print.id).collect();
        assert_eq!(sent, ids);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_capture_leaves_the_alert_without_a_print() {
        let f = Fixture::new().await;
        f.authorize().await;
        let _monitor = f.monitor(FAST);
        f.machine.settle().await;
        f.machine.0.lock().unwrap().desktop.concealed = vec![hidden(9, 400)];
        f.machine.settle().await;
        let events = f.events().await;
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].fields.classification, Some(Classification::Alert));
        assert_eq!(events[0].fields.evidence_id, None);
        assert_eq!(f.machine.0.lock().unwrap().captures, 1);
        assert_eq!(f.agent.view().await.unwrap().pending_prints, 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn new_blacklist_version_reaches_the_programs_already_open() {
        let f = Fixture::new().await;
        f.authorize().await;
        let _monitor = f.monitor(FAST);
        // Deixa passar a varredura de partida: o que abre depois dela é evento.
        f.machine.settle().await;
        f.machine.open(200, 100, "editor.exe", 20);
        f.machine.settle().await;
        assert_eq!(
            f.events().await[0].fields.classification,
            Some(Classification::Record)
        );
        {
            let mut control = f.mock.control.lock().unwrap();
            control.version = 2;
            control.items = json!([{"id": "10000000-0000-4000-8000-000000000002",
                "name": "Synthetic Editor", "category": "program", "source": "teacher",
                "rules": {"process_names": ["editor.exe"]}}]);
        }
        f.agent.heartbeat().await.unwrap();
        f.machine.settle().await;
        let events = f.events().await;
        assert_eq!(events.len(), 2);
        assert_eq!(field(&events[1], "already_running"), true);
        assert_eq!(
            events[1].fields.blacklist_item.as_deref(),
            Some("Synthetic Editor")
        );
        assert_eq!(events[1].fields.blacklist_version, Some(2));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn unreadable_process_list_does_not_end_the_programs() {
        let f = Fixture::new().await;
        f.authorize().await;
        let _monitor = f.monitor(FAST);
        // Deixa passar a varredura de partida: o que abre depois dela é evento.
        f.machine.settle().await;
        f.machine.open(200, 100, "editor.exe", 20);
        f.machine.settle().await;
        f.machine.0.lock().unwrap().unreadable = true;
        f.machine.settle().await;
        f.machine.0.lock().unwrap().unreadable = false;
        f.machine.settle().await;
        let events = f.events().await;
        assert_eq!(
            events.iter().map(kind).collect::<Vec<_>>(),
            ["process_started"]
        );
    }

    // --- SPEC-009: navegador, integridade, extensões e dispositivos ---

    #[tokio::test(flavor = "multi_thread")]
    async fn environment_is_read_only_while_monitoring_is_authorized() {
        let f = Fixture::new().await;
        f.machine.browse(vec![page(
            7,
            BrowserKind::Chrome,
            "child.synthetic.invalid",
        )]);
        f.machine
            .install(vec![store("aaaabbbbccccddddeeeeffffgggghhhh")]);
        let _monitor = f.monitor(FAST);
        tokio::time::sleep(Duration::from_millis(150)).await;
        {
            let script = f.machine.0.lock().unwrap();
            assert_eq!(
                (script.environment_reads, script.extension_reads),
                (0, 0),
                "nada é lido antes da autorização"
            );
        }
        f.authorize().await;
        f.machine.settle().await;
        assert!(f.machine.0.lock().unwrap().environment_reads > 0);
        // O que já estava aberto e instalado aparece uma vez, marcado.
        let events = f.environment().await;
        assert_eq!(
            events.iter().map(kind).collect::<Vec<_>>(),
            ["browser_url_changed", "browser_extension_detected"]
        );
        assert_eq!(field(&events[0], "already_open"), true);
        assert_eq!(field(&events[1], "already_installed"), true);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn browser_address_becomes_alert_or_record() {
        let f = Fixture::new().await;
        f.machine.browse(Vec::new());
        f.authorize().await;
        let _monitor = f.monitor(FAST);
        f.machine.settle().await;
        f.machine.browse(vec![
            page(7, BrowserKind::Chrome, "exemplo.invalid/a?b=1#topo"),
            page(8, BrowserKind::Edge, "www.child.synthetic.invalid/chat"),
        ]);
        f.machine.settle().await;
        let opened = f.environment().await;
        assert_eq!(
            opened.iter().map(kind).collect::<Vec<_>>(),
            ["browser_url_changed"; 2]
        );
        assert_eq!(field(&opened[0], "browser"), "chrome");
        assert_eq!(field(&opened[0], "url"), "https://exemplo.invalid/a?b=1");
        assert_eq!(field(&opened[0], "pid"), 500);
        assert_eq!(
            opened[0].fields.classification,
            Some(Classification::Record)
        );
        assert_eq!(field(&opened[1], "browser"), "edge");
        assert_eq!(
            field(&opened[1], "url"),
            "https://www.child.synthetic.invalid/chat"
        );
        assert_eq!(opened[1].fields.classification, Some(Classification::Alert));
        assert_eq!(
            opened[1].fields.blacklist_item.as_deref(),
            Some("Synthetic AI")
        );
        // Termo da blacklist no meio do endereço, em site fora da lista.
        f.machine.browse(vec![
            page(
                7,
                BrowserKind::Chrome,
                "exemplo.invalid/busca?ir=/Synthetic-Term",
            ),
            page(8, BrowserKind::Edge, "www.child.synthetic.invalid/chat"),
        ]);
        f.machine.settle().await;
        let all = f.environment().await;
        assert_eq!(all.len(), 3, "a página que não mudou não repete o evento");
        assert_eq!(all[2].fields.classification, Some(Classification::Alert));
        assert_eq!(
            all[2].fields.blacklist_item.as_deref(),
            Some("Synthetic Term")
        );
        // Texto digitado na barra não é a página.
        f.machine.browse(vec![BrowserSeen {
            editing: true,
            ..page(7, BrowserKind::Chrome, "synthetic.invalid")
        }]);
        f.machine.settle().await;
        assert_eq!(f.environment().await.len(), 3);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn browser_that_does_not_answer_does_not_hold_the_other_modes() {
        let f = Fixture::new().await;
        f.machine.browse(Vec::new());
        f.authorize().await;
        let _monitor = f.monitor(FAST);
        f.machine.settle().await;
        f.machine
            .browse(vec![page(7, BrowserKind::Chrome, "exemplo.invalid")]);
        f.machine.settle().await;
        // O navegador para de responder: os processos seguem sendo lidos.
        f.machine.0.lock().unwrap().browsers = None;
        f.machine.open(300, 100, "synthetic-ai.exe", 30);
        f.machine.settle().await;
        assert_eq!(
            f.events().await.iter().map(kind).collect::<Vec<_>>(),
            ["process_started"]
        );
        // Quando volta, a página que continua aberta não é evento novo.
        f.machine
            .browse(vec![page(7, BrowserKind::Chrome, "exemplo.invalid")]);
        f.machine.settle().await;
        assert_eq!(f.environment().await.len(), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn integrity_and_device_signals_reach_the_queue() {
        let f = Fixture::new().await;
        {
            let mut script = f.machine.0.lock().unwrap();
            script.integrity = IntegritySeen {
                debugger: Some(false),
                locked: Some(false),
                wall_ms: Some(1_800_000_000_000),
                time_zone: Some(TimeZoneSeen {
                    id: "E. South America Standard Time".into(),
                    offset_minutes: -180,
                }),
            };
            script.devices = DevicesSeen {
                monitors: Some(1),
                drives: Some(Vec::new()),
            };
        }
        f.authorize().await;
        let _monitor = f.monitor(FAST);
        f.machine.settle().await;
        assert!(
            f.environment().await.is_empty(),
            "ambiente sem nada de anormal"
        );
        {
            let mut script = f.machine.0.lock().unwrap();
            script.integrity = IntegritySeen {
                debugger: Some(true),
                locked: Some(true),
                // Uma hora para a frente.
                wall_ms: Some(1_800_003_600_000),
                time_zone: Some(TimeZoneSeen {
                    id: "Tokyo Standard Time".into(),
                    offset_minutes: 540,
                }),
            };
            script.devices = DevicesSeen {
                monitors: Some(2),
                drives: Some(vec![DriveSeen {
                    letter: 'E',
                    removable: true,
                    bus: DriveBusSeen::Usb,
                }]),
            };
        }
        f.machine.settle().await;
        let events = f.environment().await;
        assert_eq!(
            events.iter().map(kind).collect::<Vec<_>>(),
            [
                "debugger_attached",
                "clock_changed",
                "clock_changed",
                "windows_session_locked",
                "monitor_connected",
                "removable_storage_connected",
            ],
            "cada sinal sai uma vez, e não a cada varredura"
        );
        assert_eq!(field(&events[1], "kind"), "clock");
        assert_eq!(field(&events[1], "shift_seconds"), 3600);
        assert_eq!(field(&events[2], "kind"), "timezone");
        assert_eq!(field(&events[2], "to"), "Tokyo Standard Time");
        assert_eq!(field(&events[4], "monitors"), 2);
        assert_eq!(field(&events[5], "drive"), "E:");
        // Sinais gerais são alerta; o armazenamento removível é registro.
        for event in &events[..5] {
            assert_eq!(event.fields.classification, Some(Classification::Alert));
            assert_eq!(event.fields.blacklist_item, None);
        }
        assert_eq!(
            events[5].fields.classification,
            Some(Classification::Record)
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn extensions_are_checked_every_few_scans_and_the_new_one_is_reported() {
        let f = Fixture::new().await;
        f.machine
            .install(vec![store("ppppoooonnnnmmmmllllkkkkjjjjiiii")]);
        f.authorize().await;
        let _monitor = f.monitor(FAST);
        f.machine.settle_extensions().await;
        assert!(
            f.environment().await.is_empty(),
            "extensão fora da blacklist que já estava instalada não é evento"
        );
        {
            let script = f.machine.0.lock().unwrap();
            // A primeira varredura confere; depois, uma a cada `EXTENSIONS_EVERY`.
            assert!(script.extension_reads >= 2);
            assert!(script.extension_reads <= script.scans / EXTENSIONS_EVERY + 1);
        }
        f.machine.install(vec![
            store("ppppoooonnnnmmmmllllkkkkjjjjiiii"),
            store("aaaabbbbccccddddeeeeffffgggghhhh"),
            ExtensionSeen {
                host: ExtensionHost::VsCode,
                ..store("synthetic.theme")
            },
        ]);
        f.machine.settle_extensions().await;
        let events = f.environment().await;
        assert_eq!(
            events.iter().map(kind).collect::<Vec<_>>(),
            ["browser_extension_detected", "vscode_extension_detected"]
        );
        assert_eq!(
            field(&events[0], "extension_id"),
            "aaaabbbbccccddddeeeeffffgggghhhh"
        );
        assert_eq!(field(&events[0], "source"), "store");
        assert_eq!(events[0].fields.classification, Some(Classification::Alert));
        assert_eq!(
            events[0].fields.blacklist_item.as_deref(),
            Some("Synthetic Extension")
        );
        assert_eq!(field(&events[1], "extension_id"), "synthetic.theme");
        assert_eq!(
            events[1].fields.classification,
            Some(Classification::Record)
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn new_blacklist_version_reaches_the_page_and_the_extension_already_seen() {
        let f = Fixture::new().await;
        f.machine.browse(Vec::new());
        f.machine.install(Vec::new());
        f.authorize().await;
        let _monitor = f.monitor(FAST);
        f.machine.settle_extensions().await;
        f.machine
            .browse(vec![page(7, BrowserKind::Chrome, "exemplo.invalid/prova")]);
        f.machine
            .install(vec![store("ppppoooonnnnmmmmllllkkkkjjjjiiii")]);
        f.machine.settle_extensions().await;
        let before = f.environment().await;
        assert_eq!(before.len(), 2);
        for event in &before {
            assert_eq!(event.fields.classification, Some(Classification::Record));
        }
        {
            let mut control = f.mock.control.lock().unwrap();
            control.version = 2;
            control.items = json!([
                {"id": "10000000-0000-4000-8000-000000000006",
                 "name": "Synthetic Site", "category": "site", "source": "teacher",
                 "rules": {"urls": ["/PROVA"]}},
                {"id": "10000000-0000-4000-8000-000000000007",
                 "name": "Synthetic Addon", "category": "extension", "source": "teacher",
                 "rules": {"extension_ids": ["ppppoooonnnnmmmmllllkkkkjjjjiiii"]}}]);
        }
        f.agent.heartbeat().await.unwrap();
        f.machine.settle().await;
        let events = f.environment().await;
        assert_eq!(
            events[2..].iter().map(kind).collect::<Vec<_>>(),
            ["browser_url_changed", "browser_extension_detected"],
            "a lista nova vale sem esperar a página mudar nem a próxima conferência de extensões"
        );
        assert_eq!(field(&events[2], "already_open"), true);
        assert_eq!(
            events[2].fields.blacklist_item.as_deref(),
            Some("Synthetic Site")
        );
        assert_eq!(field(&events[3], "already_installed"), true);
        assert_eq!(
            events[3].fields.blacklist_item.as_deref(),
            Some("Synthetic Addon")
        );
        for event in &events[2..] {
            assert_eq!(event.fields.classification, Some(Classification::Alert));
            assert_eq!(event.fields.blacklist_version, Some(2));
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stream_of_focus_notices_does_not_hold_back_the_scan() {
        let f = Fixture::new().await;
        f.authorize().await;
        let monitor = f.monitor(FAST);
        f.machine.settle().await;
        let notify = monitor.focus_notifier();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        // Avisos sem parar, como os de um programa que troca o foco em laço.
        let stream = std::thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                notify();
            }
        });
        let reads = f.machine.0.lock().unwrap().focus_reads;
        f.machine.settle().await;
        stop.store(true, Ordering::Relaxed);
        stream.join().unwrap();
        assert!(
            f.machine.0.lock().unwrap().focus_reads > reads,
            "os avisos continuam sendo lidos"
        );
    }
}
