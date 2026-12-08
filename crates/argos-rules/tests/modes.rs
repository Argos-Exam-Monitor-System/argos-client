//! Modos Processos e Janelas com dados sintéticos, sem o Windows (SPEC-007).

// Num `mod` de teste o `unwrap` é aceito também nas funções de apoio.
#[cfg(test)]
mod modes {
    use std::collections::{HashMap, HashSet};

    use argos_common::{
        Classification, Jwk, Jwks, SignedBlacklist, VerifiedBlacklist, canonical_json,
    };
    use argos_rules::{
        CAPTURE_INTERVAL_MS, COMMAND_LINE_LIMIT, Desktop, Finding, FocusedWindow, HiddenWindow,
        Modes, ProcessDetails, ProcessEntry, ProcessKey, TITLE_LIMIT, classify_event,
    };
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use p256::ecdsa::{Signature, SigningKey, signature::Signer};
    use serde_json::{Map, Value, json};

    /// Blacklist sintética assinada com uma chave pública de teste.
    fn blacklist(version: i32, items: Value) -> VerifiedBlacklist {
        let key = SigningKey::from_slice(&[1; 32]).unwrap();
        let canonical = canonical_json(&json!({"version": version, "items": items})).unwrap();
        let signature: Signature = key.sign(canonical.as_bytes());
        let point = key.verifying_key().to_sec1_point(false);
        let keys = Jwks {
            keys: vec![Jwk {
                kid: "synthetic-key".into(),
                kty: "EC".into(),
                crv: "P-256".into(),
                alg: "ES256".into(),
                key_use: "sig".into(),
                x: URL_SAFE_NO_PAD.encode(point.x().unwrap()),
                y: URL_SAFE_NO_PAD.encode(point.y().unwrap()),
            }],
        };
        let signed = SignedBlacklist {
            version,
            items,
            kid: "synthetic-key".into(),
            signature: URL_SAFE_NO_PAD.encode(signature.to_bytes()),
        };
        VerifiedBlacklist::verify(&signed, version, &keys, None).unwrap()
    }

    fn item(name: &str, rules: Value) -> Value {
        json!({"id": "10000000-0000-4000-8000-000000000001", "name": name,
               "category": "program", "source": "catalog", "rules": rules})
    }

    /// Uma IA de janela, uma IA de terminal e um comunicador reconhecido pelo assinante.
    fn synthetic() -> VerifiedBlacklist {
        blacklist(
            1,
            json!([
                item(
                    "Synthetic AI",
                    json!({"process_names": ["synthetic-ai.exe"],
                                            "original_names": ["SyntheticAI.exe"]})
                ),
                item(
                    "Synthetic CLI",
                    json!({"command_line_contains": ["@synthetic/cli"]})
                ),
                item(
                    "Synthetic Chat",
                    json!({"signers": ["Synthetic Chat Inc."]})
                ),
            ]),
        )
    }

    fn process(pid: u32, parent: Option<u32>, name: &str, started_at: u64) -> ProcessEntry {
        ProcessEntry {
            pid,
            parent_pid: parent,
            name: name.into(),
            started_at,
        }
    }

    fn path(value: &str) -> ProcessDetails {
        ProcessDetails {
            path: Some(value.into()),
            ..ProcessDetails::default()
        }
    }

    fn console(command_line: &str) -> ProcessDetails {
        ProcessDetails {
            command_line: Some(command_line.into()),
            console: true,
            ..ProcessDetails::default()
        }
    }

    fn window(handle: u64, pid: u32, name: &str, title: &str) -> FocusedWindow {
        FocusedWindow {
            handle,
            pid,
            process_name: Some(name.into()),
            title: title.into(),
        }
    }

    /// Máquina de mentira: guarda os processos e as janelas e entrega a varredura.
    #[derive(Default)]
    struct Machine {
        modes: Modes,
        processes: Vec<ProcessEntry>,
        details: HashMap<ProcessKey, ProcessDetails>,
        desktop: Desktop,
        now_ms: u64,
    }

    impl Machine {
        fn open(&mut self, entry: ProcessEntry, details: ProcessDetails) {
            self.details.insert(entry.key(), details);
            self.processes.push(entry);
        }
        fn close(&mut self, pid: u32) {
            self.processes.retain(|entry| entry.pid != pid);
        }
        fn focus(&mut self, window: Option<FocusedWindow>) {
            self.desktop.focused = window;
        }
        fn windows_of(&mut self, pids: &[u32]) {
            self.desktop.window_pids = pids.iter().copied().collect();
        }
        /// Varredura 1 segundo depois da anterior.
        fn scan(&mut self, list: Option<&VerifiedBlacklist>) -> Vec<Finding> {
            self.now_ms += 1_000;
            let details = self
                .modes
                .unknown(&self.processes)
                .iter()
                .filter_map(|entry| Some((entry.key(), self.details.get(&entry.key())?.clone())))
                .collect();
            self.modes.scan(
                &self.processes,
                details,
                self.desktop.clone(),
                list,
                self.now_ms,
            )
        }
        /// Aviso de troca de foco entre duas varreduras.
        fn switch_to(&mut self, window: FocusedWindow) -> Vec<Finding> {
            self.desktop.focused = Some(window.clone());
            self.modes.focus_changed(Some(window), self.now_ms)
        }
        fn wait(&mut self, ms: u64) {
            self.now_ms += ms;
        }
    }

    /// Máquina já em monitoramento, com o Explorer aberto e a varredura de partida feita.
    fn monitoring(list: Option<&VerifiedBlacklist>) -> Machine {
        let mut machine = Machine::default();
        machine.open(
            process(100, None, "explorer.exe", 10),
            path(r"C:\Windows\explorer.exe"),
        );
        machine.desktop.shell_pid = Some(100);
        machine.windows_of(&[100]);
        assert!(machine.scan(list).is_empty());
        machine
    }

    fn kinds(findings: &[Finding]) -> Vec<&str> {
        findings.iter().map(|finding| finding.event_type).collect()
    }

    fn classified(
        finding: &Finding,
        list: Option<&VerifiedBlacklist>,
    ) -> (Classification, Option<String>) {
        classify_event(finding.event_type, &finding.data, list)
    }

    fn flag(finding: &Finding, name: &str) -> bool {
        finding.data.get(name) == Some(&Value::Bool(true))
    }

    fn data(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    // --- Sinais gerais embutidos (CT-039, CA-04) ---

    #[test]
    fn without_a_valid_blacklist_embedded_general_signals_still_alert() {
        for (name, expected) in [
            ("AnyDesk.exe", "Acesso remoto"),
            ("VirtualBoxVM.exe", "Máquina virtual"),
            ("firefox.exe", "Navegador não suportado"),
        ] {
            let found = classify_event("process_started", &data(json!({"name": name})), None);
            assert_eq!(found, (Classification::Alert, Some(expected.to_owned())));
        }
        let signed = data(json!({"name": "renamed.exe", "signer": "TeamViewer Germany GmbH"}));
        assert_eq!(
            classify_event("process_ended", &signed, None).1.as_deref(),
            Some("Acesso remoto")
        );
        let portable = data(json!({"name": "navegador.exe", "original_name": "firefox.exe"}));
        assert_eq!(
            classify_event("process_started", &portable, None)
                .1
                .as_deref(),
            Some("Navegador não suportado")
        );
    }

    #[test]
    fn embedded_rules_are_not_used_for_other_programs_or_with_a_valid_blacklist() {
        let other = data(json!({"name": "notepad.exe"}));
        assert_eq!(
            classify_event("process_started", &other, None),
            (Classification::Record, None)
        );
        // Com blacklist válida vale só ela: os sinais gerais chegam dentro dela pela API.
        let list = synthetic();
        let remote = data(json!({"name": "AnyDesk.exe"}));
        assert_eq!(
            classify_event("process_started", &remote, Some(&list)),
            (Classification::Record, None)
        );
    }

    // --- Abertura, encerramento e classificação (CT-036, CT-037, CT-038, CT-053, CT-080) ---

    #[test]
    fn opening_and_closing_a_program_gives_one_event_each_with_its_data() {
        let list = synthetic();
        let mut machine = monitoring(Some(&list));
        machine.open(
            process(200, Some(100), "editor.exe", 20),
            ProcessDetails {
                path: Some(r"C:\Apps\editor.exe".into()),
                command_line: Some(r#""C:\Apps\editor.exe" notas.txt"#.into()),
                original_name: Some("Editor.exe".into()),
                signer: Some("Synthetic Editor Ltd.".into()),
                console: false,
            },
        );
        let opened = machine.scan(Some(&list));
        assert_eq!(kinds(&opened), ["process_started"]);
        assert_eq!(
            Value::Object(opened[0].data.clone()),
            json!({"pid": 200, "parent_pid": 100, "name": "editor.exe",
                   "path": r"C:\Apps\editor.exe", "original_name": "Editor.exe",
                   "signer": "Synthetic Editor Ltd.",
                   "command_line": r#""C:\Apps\editor.exe" notas.txt"#})
        );
        assert_eq!(
            classified(&opened[0], Some(&list)).0,
            Classification::Record
        );
        assert!(!opened[0].capture);

        assert!(machine.scan(Some(&list)).is_empty());
        machine.close(200);
        let closed = machine.scan(Some(&list));
        assert_eq!(kinds(&closed), ["process_ended"]);
        assert_eq!(closed[0].data, opened[0].data);
    }

    #[test]
    fn data_the_system_did_not_deliver_is_absent_and_the_command_line_is_cut() {
        let mut machine = monitoring(None);
        machine.open(
            process(200, Some(100), "service.exe", 20),
            ProcessDetails::default(),
        );
        machine.open(
            process(201, Some(100), "long.exe", 21),
            console(&"x".repeat(COMMAND_LINE_LIMIT + 50)),
        );
        let opened = machine.scan(None);
        assert_eq!(
            Value::Object(opened[0].data.clone()),
            json!({"pid": 200, "parent_pid": 100, "name": "service.exe"})
        );
        let line = opened[1].data["command_line"].as_str().unwrap();
        assert_eq!(line.chars().count(), COMMAND_LINE_LIMIT);
    }

    #[test]
    fn blacklist_program_alerts_by_name_original_name_signer_and_command_line() {
        let list = synthetic();
        let mut machine = monitoring(Some(&list));
        machine.open(
            process(201, Some(100), "synthetic-ai.exe", 21),
            path(r"C:\Apps\synthetic-ai.exe"),
        );
        machine.open(
            process(202, Some(100), "inocente.exe", 22),
            ProcessDetails {
                original_name: Some("SyntheticAI.exe".into()),
                ..path(r"C:\Temp\inocente.exe")
            },
        );
        machine.open(
            process(203, Some(100), "outro.exe", 23),
            ProcessDetails {
                signer: Some("Synthetic Chat Inc.".into()),
                ..path(r"C:\Temp\outro.exe")
            },
        );
        machine.open(
            process(204, Some(100), "node.exe", 24),
            console(r"node.exe C:\npm\node_modules\@synthetic\cli\bin.js"),
        );
        machine.open(
            process(205, Some(100), "node.exe", 25),
            console("node.exe -e @SYNTHETIC/CLI"),
        );
        let opened = machine.scan(Some(&list));
        let items: Vec<Option<String>> = opened
            .iter()
            .map(|finding| classified(finding, Some(&list)).1)
            .collect();
        assert_eq!(
            items,
            [
                Some("Synthetic AI".to_owned()),
                Some("Synthetic AI".to_owned()),
                Some("Synthetic Chat".to_owned()),
                None,
                Some("Synthetic CLI".to_owned()),
            ]
        );
        // O encerramento de um programa da blacklist também é alerta.
        machine.close(201);
        let closed = machine.scan(Some(&list));
        assert_eq!(
            classified(&closed[0], Some(&list)),
            (Classification::Alert, Some("Synthetic AI".to_owned()))
        );
    }

    #[test]
    fn reused_pid_is_a_different_process() {
        let mut machine = monitoring(None);
        machine.open(
            process(200, Some(100), "first.exe", 20),
            path(r"C:\a\first.exe"),
        );
        machine.scan(None);
        machine.close(200);
        machine.open(
            process(200, Some(100), "second.exe", 30),
            path(r"C:\a\second.exe"),
        );
        let findings = machine.scan(None);
        assert_eq!(kinds(&findings), ["process_started", "process_ended"]);
        assert_eq!(findings[0].data["name"], "second.exe");
        assert_eq!(findings[1].data["name"], "first.exe");
    }

    // --- Programa com vários processos (P-12, CA-13) ---

    #[test]
    fn helpers_of_the_same_program_do_not_get_their_own_events() {
        let list = synthetic();
        let mut machine = monitoring(Some(&list));
        let exe = r"C:\Apps\browser.exe";
        machine.open(process(200, Some(100), "browser.exe", 20), path(exe));
        assert_eq!(kinds(&machine.scan(Some(&list))), ["process_started"]);
        machine.open(process(201, Some(200), "browser.exe", 21), path(exe));
        machine.open(process(202, Some(200), "browser.exe", 22), path(exe));
        machine.open(process(203, Some(201), "browser.exe", 23), path(exe));
        assert!(machine.scan(Some(&list)).is_empty());
        // A raiz sai antes dos auxiliares: a instância continua até o último.
        machine.close(200);
        machine.close(202);
        assert!(machine.scan(Some(&list)).is_empty());
        machine.close(201);
        machine.close(203);
        let closed = machine.scan(Some(&list));
        assert_eq!(kinds(&closed), ["process_ended"]);
        assert_eq!(closed[0].data["pid"], 200);
        assert_eq!(closed[0].data["process_count"], 4);
    }

    #[test]
    fn child_with_another_executable_or_another_item_gets_its_own_event() {
        let list = synthetic();
        let mut machine = monitoring(Some(&list));
        machine.open(
            process(200, Some(100), "terminal.exe", 20),
            path(r"C:\t\terminal.exe"),
        );
        machine.scan(Some(&list));
        // Outro executável, fora da blacklist: registro próprio.
        machine.open(
            process(201, Some(200), "shell.exe", 21),
            path(r"C:\t\shell.exe"),
        );
        // Mesmo executável do pai, mas a linha de comando bate com um item: alerta próprio.
        machine.open(
            process(202, Some(201), "node.exe", 22),
            console("node.exe server.js"),
        );
        machine.open(
            process(203, Some(202), "node.exe", 23),
            console("node.exe @synthetic/cli"),
        );
        // Filho do item que também bate com ele: entra na instância.
        machine.open(
            process(204, Some(203), "node.exe", 24),
            console("node.exe @synthetic/cli --worker"),
        );
        let opened = machine.scan(Some(&list));
        let pids: Vec<u64> = opened
            .iter()
            .map(|finding| finding.data["pid"].as_u64().unwrap())
            .collect();
        assert_eq!(pids, [201, 202, 203]);
        assert_eq!(
            classified(&opened[2], Some(&list)).1.as_deref(),
            Some("Synthetic CLI")
        );
    }

    #[test]
    fn parent_that_ended_or_whose_pid_was_reused_does_not_adopt_the_process() {
        let mut machine = monitoring(None);
        let exe = r"C:\Apps\tool.exe";
        // O pai informado (pid 300) começou depois do filho: é outro processo com o pid antigo.
        machine.open(process(300, Some(100), "tool.exe", 50), path(exe));
        machine.open(process(301, Some(300), "tool.exe", 40), path(exe));
        // Pai que já não existe.
        machine.open(process(302, Some(999), "tool.exe", 41), path(exe));
        let opened = machine.scan(None);
        assert_eq!(kinds(&opened), ["process_started"; 3]);
    }

    #[test]
    fn launcher_that_exits_in_the_same_scan_keeps_one_instance() {
        let list = synthetic();
        let mut machine = monitoring(Some(&list));
        let signed = |file: &str| ProcessDetails {
            signer: Some("Synthetic Chat Inc.".into()),
            ..path(file)
        };
        machine.open(
            process(200, Some(100), "update.exe", 20),
            signed(r"C:\c\update.exe"),
        );
        assert_eq!(kinds(&machine.scan(Some(&list))), ["process_started"]);
        // O atualizador abre o aplicativo e sai antes da varredura seguinte.
        machine.open(
            process(201, Some(200), "chat.exe", 21),
            signed(r"C:\c\chat.exe"),
        );
        machine.close(200);
        assert!(machine.scan(Some(&list)).is_empty());
        machine.close(201);
        assert_eq!(kinds(&machine.scan(Some(&list))), ["process_ended"]);
    }

    // --- Processos já abertos e troca de versão da blacklist (P-02) ---

    #[test]
    fn at_the_start_only_blacklist_programs_are_reported_as_already_running() {
        let list = synthetic();
        let mut machine = Machine::default();
        machine.open(
            process(100, None, "explorer.exe", 10),
            path(r"C:\Windows\explorer.exe"),
        );
        machine.open(
            process(200, Some(100), "editor.exe", 20),
            path(r"C:\Apps\editor.exe"),
        );
        let ai = r"C:\Apps\synthetic-ai.exe";
        machine.open(process(300, Some(100), "synthetic-ai.exe", 30), path(ai));
        machine.open(process(301, Some(300), "synthetic-ai.exe", 31), path(ai));
        machine.open(process(302, Some(300), "synthetic-ai.exe", 32), path(ai));
        let started = machine.scan(Some(&list));
        assert_eq!(kinds(&started), ["process_started"]);
        assert_eq!(started[0].data["pid"], 300);
        assert_eq!(started[0].data["process_count"], 3);
        assert!(flag(&started[0], "already_running"));
        // O programa que já estava aberto e fecha durante a prova tem o encerramento gravado.
        machine.close(200);
        let closed = machine.scan(Some(&list));
        assert_eq!(kinds(&closed), ["process_ended"]);
        assert_eq!(closed[0].data["name"], "editor.exe");
    }

    #[test]
    fn new_blacklist_version_reports_open_programs_that_now_match_only_once() {
        let before = synthetic();
        let mut machine = monitoring(Some(&before));
        machine.open(
            process(200, Some(100), "synthetic-ai.exe", 20),
            path(r"C:\Apps\synthetic-ai.exe"),
        );
        machine.open(
            process(201, Some(100), "editor.exe", 21),
            path(r"C:\Apps\editor.exe"),
        );
        machine.scan(Some(&before));
        let after = blacklist(
            2,
            json!([
                item(
                    "Synthetic AI",
                    json!({"process_names": ["synthetic-ai.exe"]})
                ),
                item("Synthetic Editor", json!({"process_names": ["editor.exe"]})),
            ]),
        );
        let changed = machine.scan(Some(&after));
        assert_eq!(kinds(&changed), ["process_started"]);
        assert_eq!(changed[0].data["name"], "editor.exe");
        assert!(flag(&changed[0], "already_running"));
        assert!(machine.scan(Some(&after)).is_empty());
    }

    // --- Foco (CT-045, CA-08) ---

    #[test]
    fn focus_change_is_recorded_with_title_and_process() {
        let list = synthetic();
        let mut machine = monitoring(Some(&list));
        let first = machine.switch_to(window(1, 200, "editor.exe", "notas.txt - Editor"));
        assert_eq!(kinds(&first), ["window_focus_changed"]);
        assert_eq!(
            Value::Object(first[0].data.clone()),
            json!({"window_title": "notas.txt - Editor", "pid": 200, "process_name": "editor.exe"})
        );
        // O título pode citar um item da blacklist e continua registro (PT-PD-03).
        let named = machine.switch_to(window(2, 201, "browser.exe", "Synthetic AI - Navegador"));
        assert_eq!(
            classified(&named[0], Some(&list)),
            (Classification::Record, None)
        );
        assert!(!named[0].capture);
    }

    #[test]
    fn title_change_in_the_same_window_is_seen_only_by_the_scan() {
        let mut machine = monitoring(None);
        machine.switch_to(window(1, 200, "editor.exe", "a.txt"));
        assert!(machine.scan(None).is_empty());
        // Aviso repetido para a mesma janela, já com outro título: espera a varredura.
        assert!(
            machine
                .switch_to(window(1, 200, "editor.exe", "b.txt"))
                .is_empty()
        );
        let scanned = machine.scan(None);
        assert_eq!(kinds(&scanned), ["window_focus_changed"]);
        assert_eq!(scanned[0].data["window_title"], "b.txt");
        assert!(machine.scan(None).is_empty());
    }

    #[test]
    fn scan_catches_a_focus_change_whose_notice_did_not_arrive() {
        let mut machine = monitoring(None);
        machine.focus(Some(window(7, 300, "viewer.exe", "Imagem")));
        assert_eq!(kinds(&machine.scan(None)), ["window_focus_changed"]);
        machine.focus(None);
        assert!(machine.scan(None).is_empty());
    }

    #[test]
    fn title_is_cut_and_an_empty_title_is_absent() {
        let mut machine = monitoring(None);
        let long = machine.switch_to(window(1, 200, "editor.exe", &"t".repeat(TITLE_LIMIT + 10)));
        let title = long[0].data["window_title"].as_str().unwrap();
        assert_eq!(title.chars().count(), TITLE_LIMIT);
        let untitled = machine.switch_to(FocusedWindow {
            handle: 2,
            pid: 201,
            process_name: None,
            title: String::new(),
        });
        assert_eq!(Value::Object(untitled[0].data.clone()), json!({"pid": 201}));
    }

    // --- Janela oculta da captura (CT-044, CA-07, EVD-019) ---

    fn hidden(handle: u64, affinity: u32) -> HiddenWindow {
        HiddenWindow {
            handle,
            pid: 400,
            process_name: Some("overlay.exe".into()),
            path: Some(r"C:\Temp\overlay.exe".into()),
            signer: None,
            title: "Overlay".into(),
            x: 100,
            y: 120,
            width: 400,
            height: 200,
            affinity,
        }
    }

    #[test]
    fn hidden_window_alerts_once_with_process_and_position_and_again_after_the_interval() {
        let mut machine = monitoring(None);
        machine.desktop.hidden = vec![hidden(9, 0x11)];
        let found = machine.scan(None);
        assert_eq!(kinds(&found), ["window_hidden_from_capture"]);
        assert_eq!(
            Value::Object(found[0].data.clone()),
            json!({"pid": 400, "process_name": "overlay.exe", "path": r"C:\Temp\overlay.exe",
                   "window_title": "Overlay", "x": 100, "y": 120, "width": 400, "height": 200,
                   "affinity": "exclude_from_capture"})
        );
        assert!(found[0].capture);
        assert_eq!(classified(&found[0], None), (Classification::Alert, None));

        assert!(machine.scan(None).is_empty());
        machine.wait(CAPTURE_INTERVAL_MS);
        let again = machine.scan(None);
        assert_eq!(kinds(&again), ["window_hidden_from_capture"]);
        assert!(flag(&again[0], "still_active") && again[0].capture);
    }

    #[test]
    fn both_affinity_modes_alert_and_a_window_that_comes_back_is_a_new_occurrence() {
        let mut machine = monitoring(None);
        machine.desktop.hidden = vec![hidden(9, 0x1)];
        let found = machine.scan(None);
        assert_eq!(found[0].data["affinity"], "monitor");
        machine.desktop.hidden.clear();
        assert!(machine.scan(None).is_empty());
        machine.desktop.hidden = vec![hidden(9, 0x1)];
        let back = machine.scan(None);
        assert_eq!(kinds(&back), ["window_hidden_from_capture"]);
        assert!(!flag(&back[0], "still_active"));
    }

    // --- Captura por foco (P-11, CA-09, TRN-13) ---

    fn open_ai(machine: &mut Machine, list: &VerifiedBlacklist) {
        machine.open(
            process(200, Some(100), "synthetic-ai.exe", 20),
            path(r"C:\Apps\synthetic-ai.exe"),
        );
        let opened = machine.scan(Some(list));
        assert_eq!(kinds(&opened), ["process_started"]);
        assert!(!opened[0].capture, "o alerta de abertura sai sem captura");
    }

    #[test]
    fn capture_comes_with_the_window_of_the_item_in_focus_at_most_every_two_minutes() {
        let list = synthetic();
        let mut machine = monitoring(Some(&list));
        open_ai(&mut machine, &list);
        // Aberto sem foco: nenhuma captura, por mais que o tempo passe.
        machine.wait(10 * CAPTURE_INTERVAL_MS);
        assert!(machine.scan(Some(&list)).is_empty());

        machine.windows_of(&[100, 200]);
        let focused = machine.switch_to(window(5, 200, "synthetic-ai.exe", "Synthetic AI"));
        assert_eq!(kinds(&focused), ["window_focus_changed", "process_started"]);
        assert!(flag(&focused[1], "still_active") && focused[1].capture);
        assert_eq!(focused[1].data["pid"], 200);

        // Segue em foco: nada antes de 2 minutos, uma captura ao completar.
        machine.wait(CAPTURE_INTERVAL_MS - 2_000);
        assert!(machine.scan(Some(&list)).is_empty());
        machine.wait(1_000);
        let repeated = machine.scan(Some(&list));
        assert_eq!(kinds(&repeated), ["process_started"]);
        assert!(flag(&repeated[0], "still_active") && repeated[0].capture);

        // Outra janela em foco: o intervalo passa e nada sai.
        machine.switch_to(window(6, 100, "explorer.exe", "Documentos"));
        machine.wait(CAPTURE_INTERVAL_MS);
        assert!(machine.scan(Some(&list)).is_empty());
    }

    #[test]
    fn reopening_the_program_restarts_the_interval() {
        let list = synthetic();
        let mut machine = monitoring(Some(&list));
        open_ai(&mut machine, &list);
        machine.windows_of(&[100, 200]);
        machine.switch_to(window(5, 200, "synthetic-ai.exe", "Synthetic AI"));
        machine.close(200);
        machine.focus(Some(window(6, 100, "explorer.exe", "Área de trabalho")));
        machine.scan(Some(&list));
        machine.open(
            process(210, Some(100), "synthetic-ai.exe", 60),
            path(r"C:\Apps\synthetic-ai.exe"),
        );
        machine.scan(Some(&list));
        let focused = machine.switch_to(window(7, 210, "synthetic-ai.exe", "Synthetic AI"));
        assert!(focused.iter().any(|finding| finding.capture));
    }

    #[test]
    fn two_instances_of_the_same_item_share_one_capture_interval() {
        let list = synthetic();
        let mut machine = monitoring(Some(&list));
        open_ai(&mut machine, &list);
        machine.open(
            process(220, Some(100), "synthetic-ai.exe", 25),
            path(r"C:\Apps\synthetic-ai.exe"),
        );
        machine.scan(Some(&list));
        machine.windows_of(&[100, 200, 220]);
        let first = machine.switch_to(window(5, 200, "synthetic-ai.exe", "Synthetic AI"));
        assert!(first.iter().any(|finding| finding.capture));
        let second = machine.switch_to(window(6, 220, "synthetic-ai.exe", "Synthetic AI"));
        assert!(second.iter().all(|finding| !finding.capture));
    }

    /// IA de terminal: `terminal.exe` (janela) > `shell.exe` > `node.exe` com a CLI.
    fn open_cli(machine: &mut Machine, list: &VerifiedBlacklist, terminal_parent: Option<u32>) {
        machine.open(
            process(300, terminal_parent, "terminal.exe", 30),
            path(r"C:\t\terminal.exe"),
        );
        machine.open(
            process(301, Some(300), "shell.exe", 31),
            console("shell.exe"),
        );
        machine.scan(Some(list));
        machine.open(
            process(302, Some(301), "node.exe", 32),
            console("node.exe @synthetic/cli"),
        );
    }

    #[test]
    fn console_program_counts_the_window_of_the_terminal_that_opened_it() {
        let list = synthetic();
        let mut machine = monitoring(Some(&list));
        machine.windows_of(&[100, 300]);
        machine.focus(Some(window(8, 300, "terminal.exe", "Terminal")));
        open_cli(&mut machine, &list, Some(100));
        // O terminal já estava em foco: a captura sai na mesma varredura, em evento próprio.
        let opened = machine.scan(Some(&list));
        assert_eq!(kinds(&opened), ["process_started", "process_started"]);
        assert!(!opened[0].capture);
        assert!(flag(&opened[1], "still_active") && opened[1].capture);
        assert_eq!(opened[1].data["pid"], 302);
    }

    #[test]
    fn explorer_never_counts_as_the_window_of_a_console_program() {
        let list = synthetic();
        let mut machine = monitoring(Some(&list));
        // Programa de console aberto direto pelo Explorer, sem terminal com janela.
        machine.open(
            process(302, Some(100), "node.exe", 32),
            console("node.exe @synthetic/cli"),
        );
        machine.focus(Some(window(6, 100, "explorer.exe", "Documentos")));
        let opened = machine.scan(Some(&list));
        assert!(opened.iter().all(|finding| !finding.capture));
        // No terminal padrão do Windows 11 o programa não é filho do terminal.
        let terminal = machine.switch_to(window(9, 500, "WindowsTerminal.exe", "Prompt"));
        assert!(terminal.iter().any(|finding| finding.capture));
    }

    #[test]
    fn terminal_in_the_tree_takes_precedence_over_the_default_terminal_rule() {
        let list = synthetic();
        let mut machine = monitoring(Some(&list));
        machine.windows_of(&[100, 300]);
        open_cli(&mut machine, &list, Some(100));
        machine.scan(Some(&list));
        // Há um terminal com janela na árvore: outra janela de terminal não conta.
        let other = machine.switch_to(window(9, 500, "WindowsTerminal.exe", "Outro"));
        assert!(other.iter().all(|finding| !finding.capture));
        let own = machine.switch_to(window(8, 300, "terminal.exe", "Terminal"));
        assert!(own.iter().any(|finding| finding.capture));
    }

    #[test]
    fn window_program_opened_from_a_terminal_waits_for_its_own_window() {
        let list = synthetic();
        let mut machine = monitoring(Some(&list));
        machine.open(
            process(300, Some(100), "terminal.exe", 30),
            path(r"C:\t\terminal.exe"),
        );
        machine.windows_of(&[100, 300]);
        machine.focus(Some(window(8, 300, "terminal.exe", "Terminal")));
        machine.scan(Some(&list));
        // Programa com interface própria: a janela dele ainda não existe.
        machine.open(
            process(310, Some(300), "synthetic-ai.exe", 40),
            path(r"C:\Apps\synthetic-ai.exe"),
        );
        let opened = machine.scan(Some(&list));
        assert_eq!(kinds(&opened), ["process_started"]);
        assert!(!opened[0].capture);
        // A janela aparece e recebe o foco: a captura sai, sem ter gasto o intervalo.
        machine.windows_of(&[100, 300, 310]);
        let focused = machine.switch_to(window(10, 310, "synthetic-ai.exe", "Synthetic AI"));
        assert!(focused.iter().any(|finding| finding.capture));
    }

    #[test]
    fn console_program_with_its_own_window_uses_only_that_window() {
        let list = synthetic();
        let mut machine = monitoring(Some(&list));
        machine.windows_of(&[100, 300, 302]);
        open_cli(&mut machine, &list, Some(100));
        machine.focus(Some(window(8, 300, "terminal.exe", "Terminal")));
        let opened = machine.scan(Some(&list));
        assert!(opened.iter().all(|finding| !finding.capture));
        let own = machine.switch_to(window(11, 302, "node.exe", "Janela da CLI"));
        assert!(own.iter().any(|finding| finding.capture));
    }

    #[test]
    fn focus_notice_before_the_first_scan_does_not_fail() {
        let mut modes = Modes::new();
        let findings = modes.focus_changed(Some(window(1, 200, "editor.exe", "a.txt")), 0);
        assert_eq!(kinds(&findings), ["window_focus_changed"]);
        assert!(modes.unknown(&[process(1, None, "a.exe", 1)]).len() == 1);
        let _: HashSet<u32> = HashSet::new();
    }
}
