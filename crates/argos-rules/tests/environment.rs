//! Modos Navegador, Integridade, Extensões e Dispositivos com dados sintéticos,
//! sem o Windows (SPEC-009).

// Num `mod` de teste o `unwrap` é aceito também nas funções de apoio.
#[cfg(test)]
mod common;

#[cfg(test)]
mod environment {
    use argos_common::{Classification, VerifiedBlacklist};
    use argos_rules::{
        Browser, BrowserWindow, CAPTURE_INTERVAL_MS, CLOCK_TOLERANCE_MS, Desktop, Devices, Drive,
        DriveBus, DriveKind, Extension, ExtensionPlace, ExtensionSource, Finding, FocusedWindow,
        Integrity, Modes, Readings, TimeZone, URL_LIMIT, classify_event, normalize,
    };
    use serde_json::{Value, json};

    use super::common::{blacklist, item};

    const CHROME: u64 = 0x1001;
    const EDGE: u64 = 0x2002;
    const EDITOR: u64 = 0x3003;

    /// Um site, um termo de endereço, uma extensão de navegador e uma do VS Code.
    fn synthetic() -> VerifiedBlacklist {
        blacklist(
            1,
            json!([
                item("Synthetic AI", json!({"domains": ["synthetic-ai.invalid"]})),
                item("Synthetic Term", json!({"urls": ["/proibido"]})),
                item(
                    "Synthetic Extension",
                    json!({"extension_ids": ["aaaabbbbccccddddeeeeffffgggghhhh",
                                             "Synthetic.assistant"]})
                ),
            ]),
        )
    }

    fn chrome(address: &str) -> BrowserWindow {
        page(CHROME, 500, Browser::Chrome, address)
    }

    fn edge(address: &str) -> BrowserWindow {
        page(EDGE, 600, Browser::Edge, address)
    }

    fn page(handle: u64, pid: u32, browser: Browser, address: &str) -> BrowserWindow {
        BrowserWindow {
            handle,
            pid,
            browser,
            address: address.into(),
            editing: false,
        }
    }

    fn typing(mut window: BrowserWindow, text: &str) -> BrowserWindow {
        window.address = text.into();
        window.editing = true;
        window
    }

    fn store(browser: Browser, id: &str) -> Extension {
        Extension {
            place: ExtensionPlace::Browser {
                browser,
                source: ExtensionSource::Store,
            },
            id: id.into(),
            name: Some("Synthetic".into()),
            version: Some("1.0.0".into()),
        }
    }

    fn editor(id: &str) -> Extension {
        Extension {
            place: ExtensionPlace::VsCode,
            id: id.into(),
            name: Some("Synthetic".into()),
            version: Some("2.0.0".into()),
        }
    }

    fn usb(letter: char) -> Drive {
        Drive {
            letter,
            kind: DriveKind::Removable,
            bus: DriveBus::Usb,
        }
    }

    /// Máquina de mentira: guarda a janela em foco e entrega uma leitura por varredura.
    #[derive(Default)]
    struct Machine {
        modes: Modes,
        focused: Option<u64>,
        now_ms: u64,
    }

    impl Machine {
        fn focus(&mut self, handle: u64) {
            self.focused = Some(handle);
        }

        fn window(&self) -> Option<FocusedWindow> {
            self.focused.map(|handle| FocusedWindow {
                handle,
                pid: 1,
                process_name: None,
                title: String::new(),
            })
        }

        /// Varredura 1 segundo depois da anterior. Só os achados da SPEC-009.
        fn scan(
            &mut self,
            mut readings: Readings,
            list: Option<&VerifiedBlacklist>,
        ) -> Vec<Finding> {
            self.now_ms += 1_000;
            readings.desktop = Desktop {
                focused: self.window(),
                ..Desktop::default()
            };
            let mut findings = self.modes.scan(readings, list, self.now_ms);
            findings.retain(|finding| finding.event_type != "window_focus_changed");
            findings
        }

        fn browsers(
            &mut self,
            windows: Vec<BrowserWindow>,
            list: Option<&VerifiedBlacklist>,
        ) -> Vec<Finding> {
            self.scan(
                Readings {
                    browsers: Some(windows),
                    ..Readings::default()
                },
                list,
            )
        }

        fn integrity(&mut self, integrity: Integrity) -> Vec<Finding> {
            self.scan(
                Readings {
                    integrity: Some(integrity),
                    ..Readings::default()
                },
                None,
            )
        }

        fn extensions(
            &mut self,
            extensions: Vec<Extension>,
            list: Option<&VerifiedBlacklist>,
        ) -> Vec<Finding> {
            self.scan(
                Readings {
                    extensions: Some(extensions),
                    ..Readings::default()
                },
                list,
            )
        }

        fn devices(&mut self, devices: Devices) -> Vec<Finding> {
            self.scan(
                Readings {
                    devices: Some(devices),
                    ..Readings::default()
                },
                None,
            )
        }

        /// Aviso de troca de foco entre duas varreduras.
        fn switch_to(&mut self, handle: u64) -> Vec<Finding> {
            self.focus(handle);
            let mut findings = self.modes.focus_changed(self.window(), self.now_ms);
            findings.retain(|finding| finding.event_type != "window_focus_changed");
            findings
        }

        fn wait(&mut self, ms: u64) {
            self.now_ms += ms;
        }
    }

    /// Máquina já em monitoramento, com a leitura de partida do navegador feita.
    fn browsing(list: Option<&VerifiedBlacklist>) -> Machine {
        let mut machine = Machine::default();
        assert!(machine.browsers(Vec::new(), list).is_empty());
        machine
    }

    fn kinds(findings: &[Finding]) -> Vec<&str> {
        findings.iter().map(|finding| finding.event_type).collect()
    }

    fn text<'a>(finding: &'a Finding, field: &str) -> Option<&'a str> {
        finding.data.get(field).and_then(Value::as_str)
    }

    fn flag(finding: &Finding, name: &str) -> bool {
        finding.data.get(name) == Some(&Value::Bool(true))
    }

    fn classified(
        finding: &Finding,
        list: Option<&VerifiedBlacklist>,
    ) -> (Classification, Option<String>) {
        classify_event(finding.event_type, &finding.data, list)
    }

    fn alert(name: &str) -> (Classification, Option<String>) {
        (Classification::Alert, Some(name.into()))
    }

    const RECORD: (Classification, Option<String>) = (Classification::Record, None);

    // --- Endereço: do texto da barra ao endereço enviado (7.2) ---

    #[test]
    fn address_bar_text_becomes_the_page_address() {
        for (shown, expected) in [
            (
                "synthetic-ai.invalid/c/abc?x=1#topo",
                "https://synthetic-ai.invalid/c/abc?x=1",
            ),
            (
                "www.exemplo.invalid/chat",
                "https://www.exemplo.invalid/chat",
            ),
            ("exemplo.invalid", "https://exemplo.invalid"),
            ("  exemplo.invalid/a  ", "https://exemplo.invalid/a"),
            ("localhost:8080/painel", "https://localhost:8080/painel"),
            ("https://exemplo.invalid/a", "https://exemplo.invalid/a"),
            ("http://exemplo.invalid/a", "http://exemplo.invalid/a"),
            ("chrome://settings", "chrome://settings"),
            ("edge://settings/privacy", "edge://settings/privacy"),
            (
                "file:///C:/prova/enunciado.pdf",
                "file:///C:/prova/enunciado.pdf",
            ),
            ("about:blank", "about:blank"),
            // Arquivo do computador: o navegador mostra só o caminho.
            (
                "C:/prova/cola sintetica.html",
                "file:///C:/prova/cola%20sintetica.html",
            ),
            ("d:/a.pdf#pagina=2", "file:///d:/a.pdf"),
            // O `https://` dentro dos parâmetros não é o protocolo da página.
            (
                "exemplo.invalid/ir?para=https://outro.invalid",
                "https://exemplo.invalid/ir?para=https://outro.invalid",
            ),
        ] {
            assert_eq!(normalize(shown).as_deref(), Some(expected), "{shown}");
        }
    }

    #[test]
    fn text_that_is_not_an_address_is_discarded() {
        for shown in [
            "",
            "   ",
            "#topo",
            "como fazer bolo",
            "receita de bolo.invalid",
            "exemplo.invalid:porta/a",
            "exemplo.invalid/a\u{0}b",
        ] {
            assert_eq!(normalize(shown), None, "{shown:?}");
        }
    }

    #[test]
    fn credentials_and_fragment_never_leave_the_computer() {
        for shown in [
            "https://alice:private@exemplo.invalid/a?b=1#token=private",
            "alice:private@exemplo.invalid/a?b=1#private",
            "https://alice@exemplo.invalid/a?b=1",
        ] {
            assert_eq!(
                normalize(shown).as_deref(),
                Some("https://exemplo.invalid/a?b=1"),
                "{shown}"
            );
        }
    }

    #[test]
    fn address_keeps_what_the_person_sees_and_encodes_what_the_api_refuses() {
        // Letra acentuada segue como aparece, para o termo da blacklist bater.
        assert_eq!(
            normalize("exemplo.invalid/tradução?q=lição").as_deref(),
            Some("https://exemplo.invalid/tradução?q=lição")
        );
        assert_eq!(
            normalize(r#"exemplo.invalid/a b?q="x"|{y}"#).as_deref(),
            Some("https://exemplo.invalid/a%20b?q=%22x%22%7C%7By%7D")
        );
        // O colchete do endereço IPv6 fica; o do caminho é codificado.
        assert_eq!(
            normalize("http://[::1]:8080/a[1]").as_deref(),
            Some("http://[::1]:8080/a%5B1%5D")
        );
    }

    #[test]
    fn long_address_is_cut_without_breaking_an_escape() {
        let prefix = "https://exemplo.invalid/";
        // O espaço vira `%20` bem em cima do corte.
        let shown = format!(
            "exemplo.invalid/{} resto",
            "a".repeat(URL_LIMIT - prefix.len() - 1)
        );
        let address = normalize(&shown).unwrap();
        assert_eq!(address.chars().count(), URL_LIMIT - 1);
        assert!(address.ends_with('a'));
        let plain = normalize(&format!("exemplo.invalid/{}", "b".repeat(3 * URL_LIMIT))).unwrap();
        assert_eq!(plain.chars().count(), URL_LIMIT);
    }

    // --- Endereço: mudança por janela (RN-B) ---

    #[test]
    fn each_window_reports_its_address_when_it_changes() {
        let list = synthetic();
        let mut machine = browsing(Some(&list));
        let opened = machine.browsers(vec![chrome("exemplo.invalid/a")], Some(&list));
        assert_eq!(kinds(&opened), ["browser_url_changed"]);
        assert_eq!(
            Value::Object(opened[0].data.clone()),
            json!({"browser": "chrome", "url": "https://exemplo.invalid/a", "pid": 500})
        );
        assert_eq!(classified(&opened[0], Some(&list)), RECORD);
        assert!(!opened[0].capture);
        // Mesma página: nada. Outra aba ou outra página na mesma janela: evento.
        assert!(
            machine
                .browsers(vec![chrome("exemplo.invalid/a")], Some(&list))
                .is_empty()
        );
        let changed = machine.browsers(
            vec![chrome("exemplo.invalid/b"), edge("outro.invalid")],
            Some(&list),
        );
        assert_eq!(
            changed
                .iter()
                .map(|finding| (text(finding, "browser"), text(finding, "url")))
                .collect::<Vec<_>>(),
            [
                (Some("chrome"), Some("https://exemplo.invalid/b")),
                (Some("edge"), Some("https://outro.invalid")),
            ]
        );
        // Fechar a janela não gera evento.
        assert!(
            machine
                .browsers(vec![chrome("exemplo.invalid/b")], Some(&list))
                .is_empty()
        );
    }

    #[test]
    fn closed_window_that_opens_again_is_reported_again() {
        let mut machine = browsing(None);
        assert_eq!(
            machine
                .browsers(vec![chrome("exemplo.invalid")], None)
                .len(),
            1
        );
        assert!(machine.browsers(Vec::new(), None).is_empty());
        assert_eq!(
            machine
                .browsers(vec![chrome("exemplo.invalid")], None)
                .len(),
            1
        );
    }

    // --- Endereço: blacklist por domínio e por termo contido (CA-01, CA-03, CA-04) ---

    #[test]
    fn page_on_the_blacklist_is_alert_by_domain_or_by_contained_term() {
        let list = synthetic();
        for (shown, expected) in [
            ("synthetic-ai.invalid", alert("Synthetic AI")),
            ("chat.synthetic-ai.invalid/c/1", alert("Synthetic AI")),
            // Domínio parecido não é o domínio.
            ("evilsynthetic-ai.invalid", RECORD),
            ("synthetic-ai.invalid.outro.invalid", RECORD),
            // O ponto final do domínio abre o mesmo site e não escapa da regra.
            ("synthetic-ai.invalid./c/1", alert("Synthetic AI")),
            ("chat.SYNTHETIC-AI.invalid.", alert("Synthetic AI")),
            // O termo vale em qualquer ponto do endereço, sem diferenciar maiúsculas.
            ("exemplo.invalid/proibido/1", alert("Synthetic Term")),
            ("exemplo.invalid/a/PROIBIDO", alert("Synthetic Term")),
            (
                "exemplo.invalid/busca?ir=/proibido",
                alert("Synthetic Term"),
            ),
            ("exemplo.invalid/permitido", RECORD),
        ] {
            let mut machine = browsing(Some(&list));
            let opened = machine.browsers(vec![edge(shown)], Some(&list));
            assert_eq!(kinds(&opened), ["browser_url_changed"], "{shown}");
            assert_eq!(classified(&opened[0], Some(&list)), expected, "{shown}");
        }
    }

    /// A regra escrita com ponto final também vale para o domínio sem ele.
    #[test]
    fn domain_rule_written_with_a_final_dot_still_matches() {
        let list = blacklist(
            1,
            json!([item("Com ponto", json!({"domains": ["exemplo.invalid."]}))]),
        );
        let mut machine = browsing(Some(&list));
        let opened = machine.browsers(vec![chrome("app.exemplo.invalid/x")], Some(&list));
        assert_eq!(classified(&opened[0], Some(&list)), alert("Com ponto"));
        let only_dot = blacklist(1, json!([item("Só ponto", json!({"domains": ["."]}))]));
        let mut machine = browsing(Some(&only_dot));
        let opened = machine.browsers(vec![chrome("exemplo.invalid")], Some(&only_dot));
        assert_eq!(classified(&opened[0], Some(&only_dot)), RECORD);
    }

    #[test]
    fn empty_term_never_matches() {
        let list = blacklist(1, json!([item("Vazio", json!({"urls": [""]}))]));
        let mut machine = browsing(Some(&list));
        let opened = machine.browsers(vec![chrome("exemplo.invalid")], Some(&list));
        assert_eq!(classified(&opened[0], Some(&list)), RECORD);
    }

    /// O catálogo escreve o termo com o protocolo, que o navegador não mostra: o
    /// cliente completa o protocolo antes de comparar. Já o `www.` vai como o
    /// navegador mostra, e o Chrome o esconde.
    #[test]
    fn term_written_with_the_protocol_matches_the_address_shown_without_it() {
        let list = blacklist(
            1,
            json!([
                item(
                    "Com protocolo",
                    json!({"urls": ["https://exemplo.invalid/chat"]})
                ),
                item(
                    "Com www",
                    json!({"urls": ["https://www.outro.invalid/chat"]})
                ),
            ]),
        );
        for (window, expected) in [
            (chrome("exemplo.invalid/chat/1"), alert("Com protocolo")),
            (edge("exemplo.invalid/chat/1"), alert("Com protocolo")),
            (edge("www.outro.invalid/chat"), alert("Com www")),
            (chrome("outro.invalid/chat"), RECORD),
        ] {
            let mut machine = browsing(Some(&list));
            let opened = machine.browsers(vec![window], Some(&list));
            assert_eq!(classified(&opened[0], Some(&list)), expected);
        }
    }

    #[test]
    fn without_a_blacklist_the_address_is_only_a_record() {
        let mut machine = browsing(None);
        let opened = machine.browsers(vec![chrome("synthetic-ai.invalid")], None);
        assert_eq!(classified(&opened[0], None), RECORD);
        assert!(!opened[0].capture);
    }

    // --- Endereço: barra em edição (CA-05, RN-D) ---

    #[test]
    fn text_being_typed_is_not_the_page() {
        let list = synthetic();
        let mut machine = browsing(Some(&list));
        machine.browsers(vec![chrome("exemplo.invalid/a")], Some(&list));
        let window = typing(chrome(""), "synthetic-ai.invalid");
        assert!(machine.browsers(vec![window], Some(&list)).is_empty());
        // A página continua a mesma até a pessoa navegar.
        assert!(
            machine
                .browsers(vec![chrome("exemplo.invalid/a")], Some(&list))
                .is_empty()
        );
        // Nova guia, com a barra vazia: nada.
        assert!(machine.browsers(vec![chrome("")], Some(&list)).is_empty());
        let navigated = machine.browsers(vec![chrome("synthetic-ai.invalid")], Some(&list));
        assert_eq!(
            classified(&navigated[0], Some(&list)),
            alert("Synthetic AI")
        );
    }

    // --- Endereço: o que já estava aberto e a troca de versão (CA-06, P-01) ---

    #[test]
    fn page_already_open_at_start_carries_the_flag() {
        let list = synthetic();
        let mut machine = Machine::default();
        let opened = machine.browsers(
            vec![chrome("synthetic-ai.invalid"), edge("exemplo.invalid")],
            Some(&list),
        );
        assert_eq!(opened.len(), 2);
        assert!(opened.iter().all(|finding| flag(finding, "already_open")));
        assert_eq!(classified(&opened[0], Some(&list)), alert("Synthetic AI"));
        assert_eq!(classified(&opened[1], Some(&list)), RECORD);
        // O que abre depois não leva a marca.
        let later = machine.browsers(
            vec![chrome("synthetic-ai.invalid/c/1"), edge("exemplo.invalid")],
            Some(&list),
        );
        assert_eq!(later.len(), 1);
        assert!(!flag(&later[0], "already_open"));
    }

    #[test]
    fn first_reading_that_arrives_late_is_still_the_starting_one() {
        let mut machine = Machine::default();
        // O navegador não respondeu a tempo na primeira varredura.
        assert!(machine.scan(Readings::default(), None).is_empty());
        let opened = machine.browsers(vec![chrome("exemplo.invalid")], None);
        assert!(flag(&opened[0], "already_open"));
    }

    #[test]
    fn unanswered_browser_keeps_what_was_known() {
        let mut machine = browsing(None);
        machine.browsers(vec![chrome("exemplo.invalid")], None);
        assert!(machine.scan(Readings::default(), None).is_empty());
        assert!(
            machine
                .browsers(vec![chrome("exemplo.invalid")], None)
                .is_empty()
        );
    }

    #[test]
    fn new_blacklist_version_reevaluates_the_open_pages() {
        let before = blacklist(1, json!([]));
        let after = synthetic_version(2);
        let mut machine = browsing(Some(&before));
        let opened = machine.browsers(
            vec![chrome("synthetic-ai.invalid"), edge("exemplo.invalid")],
            Some(&before),
        );
        assert!(
            opened
                .iter()
                .all(|finding| classified(finding, Some(&before)) == RECORD)
        );
        let changed = machine.browsers(
            vec![chrome("synthetic-ai.invalid"), edge("exemplo.invalid")],
            Some(&after),
        );
        assert_eq!(kinds(&changed), ["browser_url_changed"]);
        assert_eq!(text(&changed[0], "browser"), Some("chrome"));
        assert!(flag(&changed[0], "already_open"));
        assert_eq!(classified(&changed[0], Some(&after)), alert("Synthetic AI"));
        assert!(
            machine
                .browsers(
                    vec![chrome("synthetic-ai.invalid"), edge("exemplo.invalid")],
                    Some(&after),
                )
                .is_empty()
        );
    }

    fn synthetic_version(version: i32) -> VerifiedBlacklist {
        blacklist(
            version,
            json!([item(
                "Synthetic AI",
                json!({"domains": ["synthetic-ai.invalid"],
                       "extension_ids": ["aaaabbbbccccddddeeeeffffgggghhhh"]})
            )]),
        )
    }

    // --- Endereço: captura (7.6, P-02; CA-01, CT-082) ---

    #[test]
    fn page_behind_alerts_at_once_and_asks_capture_when_it_gets_focus() {
        let list = synthetic();
        let mut machine = browsing(Some(&list));
        machine.focus(EDITOR);
        let pages = vec![chrome("synthetic-ai.invalid")];
        let opened = machine.browsers(pages.clone(), Some(&list));
        assert_eq!(classified(&opened[0], Some(&list)), alert("Synthetic AI"));
        assert!(!opened[0].capture);
        assert!(!flag(&opened[0], "focused"));
        assert!(machine.browsers(pages.clone(), Some(&list)).is_empty());
        // A janela ganha foco entre duas varreduras: sai o evento de captura.
        let focused = machine.switch_to(CHROME);
        assert_eq!(kinds(&focused), ["browser_url_changed"]);
        assert!(focused[0].capture);
        assert!(flag(&focused[0], "still_active"));
        assert!(flag(&focused[0], "focused"));
        assert_eq!(
            text(&focused[0], "url"),
            Some("https://synthetic-ai.invalid")
        );
        // Em foco, nova captura só depois do intervalo.
        assert!(machine.browsers(pages.clone(), Some(&list)).is_empty());
        machine.wait(CAPTURE_INTERVAL_MS);
        let repeated = machine.browsers(pages.clone(), Some(&list));
        assert_eq!(repeated.len(), 1);
        assert!(repeated[0].capture && flag(&repeated[0], "still_active"));
        // Fora de foco não há captura, por mais que o tempo passe.
        machine.focus(EDITOR);
        machine.wait(CAPTURE_INTERVAL_MS);
        assert!(machine.browsers(pages, Some(&list)).is_empty());
    }

    #[test]
    fn focused_page_asks_capture_in_the_alert_itself() {
        let list = synthetic();
        let mut machine = browsing(Some(&list));
        machine.focus(CHROME);
        let opened = machine.browsers(vec![chrome("synthetic-ai.invalid")], Some(&list));
        assert_eq!(opened.len(), 1);
        assert!(opened[0].capture && flag(&opened[0], "focused"));
        assert!(!flag(&opened[0], "still_active"));
        // Outra página do mesmo item dentro do intervalo: alerta, sem nova captura.
        let next = machine.browsers(vec![chrome("synthetic-ai.invalid/c/1")], Some(&list));
        assert_eq!(next.len(), 1);
        assert_eq!(classified(&next[0], Some(&list)), alert("Synthetic AI"));
        assert!(!next[0].capture);
        // Página fora da blacklist nunca pede captura.
        let other = machine.browsers(vec![chrome("exemplo.invalid")], Some(&list));
        assert!(!other[0].capture && flag(&other[0], "focused"));
    }

    #[test]
    fn leaving_the_site_restarts_the_capture_count() {
        let list = synthetic();
        let mut machine = browsing(Some(&list));
        machine.focus(CHROME);
        assert!(machine.browsers(vec![chrome("synthetic-ai.invalid")], Some(&list))[0].capture);
        machine.browsers(vec![chrome("exemplo.invalid")], Some(&list));
        let back = machine.browsers(vec![chrome("synthetic-ai.invalid")], Some(&list));
        assert!(back[0].capture);
    }

    // --- Integridade (7.3; CA-07, CA-08, CA-09) ---

    fn clock(wall_ms: i64) -> Integrity {
        Integrity {
            wall_ms: Some(wall_ms),
            ..Integrity::default()
        }
    }

    fn zone(id: &str, offset_minutes: i32) -> Integrity {
        Integrity {
            time_zone: Some(TimeZone {
                id: id.into(),
                offset_minutes,
            }),
            ..Integrity::default()
        }
    }

    fn debugger(attached: bool) -> Integrity {
        Integrity {
            debugger: Some(attached),
            ..Integrity::default()
        }
    }

    fn session(locked: bool) -> Integrity {
        Integrity {
            locked: Some(locked),
            ..Integrity::default()
        }
    }

    #[test]
    fn debugger_alerts_once_each_time_it_attaches() {
        let mut machine = Machine::default();
        assert!(machine.integrity(debugger(false)).is_empty());
        let attached = machine.integrity(debugger(true));
        assert_eq!(kinds(&attached), ["debugger_attached"]);
        assert!(attached[0].data.is_empty());
        assert!(attached[0].capture);
        assert_eq!(classified(&attached[0], None).0, Classification::Alert);
        assert!(machine.integrity(debugger(true)).is_empty());
        assert!(machine.integrity(debugger(false)).is_empty());
        assert_eq!(machine.integrity(debugger(true)).len(), 1);
    }

    #[test]
    fn debugger_present_at_start_carries_the_flag() {
        let mut machine = Machine::default();
        let attached = machine.integrity(debugger(true));
        assert_eq!(kinds(&attached), ["debugger_attached"]);
        assert!(flag(&attached[0], "already_attached"));
        assert!(machine.integrity(debugger(true)).is_empty());
    }

    #[test]
    fn clock_moved_beyond_the_tolerance_alerts_with_the_shift() {
        let tolerance = i64::try_from(CLOCK_TOLERANCE_MS).unwrap();
        let mut machine = Machine::default();
        let mut wall = 1_700_000_000_000_i64;
        assert!(machine.integrity(clock(wall)).is_empty());
        // O relógio anda junto com o contador: nada.
        wall += 1_000;
        assert!(machine.integrity(clock(wall)).is_empty());
        // Ajuste do serviço de hora, dentro da tolerância: nada.
        wall += 1_000 + tolerance;
        assert!(machine.integrity(clock(wall)).is_empty());
        wall += 1_000 - tolerance;
        assert!(machine.integrity(clock(wall)).is_empty());
        // Uma hora para a frente.
        wall += 1_000 + 3_600_000;
        let forward = machine.integrity(clock(wall));
        assert_eq!(kinds(&forward), ["clock_changed"]);
        assert_eq!(
            Value::Object(forward[0].data.clone()),
            json!({"kind": "clock", "shift_seconds": 3600})
        );
        assert!(forward[0].capture);
        assert_eq!(classified(&forward[0], None).0, Classification::Alert);
        // Depois da alteração o relógio volta a andar junto: um alerta só.
        wall += 1_000;
        assert!(machine.integrity(clock(wall)).is_empty());
        // Dez minutos e meio para trás.
        wall += 1_000 - 630_400;
        let backward = machine.integrity(clock(wall));
        assert_eq!(backward[0].data.get("shift_seconds"), Some(&json!(-630)));
    }

    #[test]
    fn slow_scan_is_not_a_clock_change() {
        let mut machine = Machine::default();
        assert!(machine.integrity(clock(1_700_000_000_000)).is_empty());
        // A varredura atrasou 30 segundos: relógio e contador andaram o mesmo tanto.
        machine.wait(30_000);
        assert!(machine.integrity(clock(1_700_000_031_000)).is_empty());
    }

    #[test]
    fn time_zone_change_alerts_and_daylight_saving_does_not() {
        let mut machine = Machine::default();
        assert!(
            machine
                .integrity(zone("E. South America Standard Time", -180))
                .is_empty()
        );
        // Horário de verão: o identificador é o mesmo.
        assert!(
            machine
                .integrity(zone("E. South America Standard Time", -120))
                .is_empty()
        );
        let changed = machine.integrity(zone("Tokyo Standard Time", 540));
        assert_eq!(kinds(&changed), ["clock_changed"]);
        assert_eq!(
            Value::Object(changed[0].data.clone()),
            json!({"kind": "timezone",
                   "from": "E. South America Standard Time", "to": "Tokyo Standard Time",
                   "offset_minutes_from": -120, "offset_minutes_to": 540})
        );
        assert!(changed[0].capture);
        assert!(
            machine
                .integrity(zone("Tokyo Standard Time", 540))
                .is_empty()
        );
    }

    #[test]
    fn session_lock_alerts_without_capture_and_unlock_is_silent() {
        let mut machine = Machine::default();
        assert!(machine.integrity(session(false)).is_empty());
        let locked = machine.integrity(session(true));
        assert_eq!(kinds(&locked), ["windows_session_locked"]);
        assert!(locked[0].data.is_empty());
        assert!(!locked[0].capture);
        assert_eq!(classified(&locked[0], None).0, Classification::Alert);
        assert!(machine.integrity(session(true)).is_empty());
        assert!(machine.integrity(session(false)).is_empty());
        assert_eq!(machine.integrity(session(true)).len(), 1);
    }

    #[test]
    fn session_already_locked_at_start_is_not_a_new_lock() {
        let mut machine = Machine::default();
        assert!(machine.integrity(session(true)).is_empty());
        assert!(machine.integrity(session(false)).is_empty());
        assert_eq!(machine.integrity(session(true)).len(), 1);
    }

    #[test]
    fn reading_the_system_did_not_deliver_changes_nothing() {
        let mut machine = Machine::default();
        assert!(machine.integrity(session(false)).is_empty());
        assert!(machine.integrity(debugger(false)).is_empty());
        // Volta sem leitura de sessão nem de depurador: os dois ficam como estavam.
        assert!(machine.integrity(Integrity::default()).is_empty());
        assert_eq!(
            kinds(&machine.integrity(Integrity {
                debugger: Some(true),
                locked: Some(true),
                ..Integrity::default()
            })),
            ["debugger_attached", "windows_session_locked"]
        );
    }

    // --- Extensões (7.4; CA-10, CA-11) ---

    #[test]
    fn extension_enabled_during_the_session_generates_an_event() {
        let list = synthetic();
        let common = store(Browser::Chrome, "ppppoooonnnnmmmmllllkkkkjjjjiiii");
        let mut machine = Machine::default();
        // Na partida, a extensão fora da blacklist não gera evento.
        assert!(
            machine
                .extensions(vec![common.clone()], Some(&list))
                .is_empty()
        );
        let other = store(Browser::Chrome, "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
        let found = machine.extensions(vec![common.clone(), other.clone()], Some(&list));
        assert_eq!(kinds(&found), ["browser_extension_detected"]);
        assert_eq!(
            Value::Object(found[0].data.clone()),
            json!({"browser": "chrome", "extension_id": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                   "name": "Synthetic", "version": "1.0.0", "source": "store"})
        );
        assert_eq!(classified(&found[0], Some(&list)), RECORD);
        assert!(!found[0].capture);
        assert!(
            machine
                .extensions(vec![common.clone(), other.clone()], Some(&list))
                .is_empty()
        );
        // A da blacklist é alerta e pede captura no próprio evento.
        let listed = Extension {
            place: ExtensionPlace::Browser {
                browser: Browser::Edge,
                source: ExtensionSource::Developer,
            },
            name: None,
            ..store(Browser::Edge, "aaaabbbbccccddddeeeeffffgggghhhh")
        };
        let alerted = machine.extensions(vec![common, other, listed], Some(&list));
        assert_eq!(kinds(&alerted), ["browser_extension_detected"]);
        assert_eq!(
            Value::Object(alerted[0].data.clone()),
            json!({"browser": "edge", "extension_id": "aaaabbbbccccddddeeeeffffgggghhhh",
                   "version": "1.0.0", "source": "developer"})
        );
        assert_eq!(
            classified(&alerted[0], Some(&list)),
            alert("Synthetic Extension")
        );
        assert!(alerted[0].capture);
    }

    #[test]
    fn blacklisted_extension_present_at_start_carries_the_flag() {
        let list = synthetic();
        let mut machine = Machine::default();
        let found = machine.extensions(
            vec![
                store(Browser::Chrome, "ppppoooonnnnmmmmllllkkkkjjjjiiii"),
                store(Browser::Chrome, "aaaabbbbccccddddeeeeffffgggghhhh"),
                editor("synthetic.assistant"),
                editor("synthetic.theme"),
            ],
            Some(&list),
        );
        assert_eq!(
            kinds(&found),
            ["browser_extension_detected", "vscode_extension_detected"]
        );
        assert!(
            found
                .iter()
                .all(|finding| flag(finding, "already_installed") && finding.capture)
        );
    }

    #[test]
    fn vscode_extension_installed_during_the_session_generates_an_event() {
        let list = synthetic();
        let mut machine = Machine::default();
        assert!(machine.extensions(Vec::new(), Some(&list)).is_empty());
        let found = machine.extensions(
            vec![editor("synthetic.theme"), editor("synthetic.assistant")],
            Some(&list),
        );
        assert_eq!(
            kinds(&found),
            ["vscode_extension_detected", "vscode_extension_detected"]
        );
        assert_eq!(
            Value::Object(found[0].data.clone()),
            json!({"extension_id": "synthetic.theme", "name": "Synthetic", "version": "2.0.0"})
        );
        assert_eq!(classified(&found[0], Some(&list)), RECORD);
        // O id do VS Code não diferencia maiúsculas: bate com "Synthetic.assistant".
        assert_eq!(
            classified(&found[1], Some(&list)),
            alert("Synthetic Extension")
        );
        assert!(found[1].capture && !found[0].capture);
        // A mesma extensão com outra grafia ou outra versão não é nova.
        let updated = Extension {
            version: Some("2.1.0".into()),
            ..editor("Synthetic.Theme")
        };
        assert!(
            machine
                .extensions(vec![updated, editor("synthetic.assistant")], Some(&list))
                .is_empty()
        );
    }

    #[test]
    fn extension_counts_once_per_browser_and_returns_as_new() {
        let id = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let mut machine = Machine::default();
        assert!(machine.extensions(Vec::new(), None).is_empty());
        // Dois perfis do Chrome com a mesma extensão, e o Edge com ela também.
        let found = machine.extensions(
            vec![
                store(Browser::Chrome, id),
                store(Browser::Chrome, id),
                store(Browser::Edge, id),
            ],
            None,
        );
        assert_eq!(
            found
                .iter()
                .map(|finding| text(finding, "browser"))
                .collect::<Vec<_>>(),
            [Some("chrome"), Some("edge")]
        );
        // Desabilitar ou remover não gera evento; voltar gera.
        assert!(
            machine
                .extensions(vec![store(Browser::Edge, id)], None)
                .is_empty()
        );
        let back = machine.extensions(
            vec![store(Browser::Chrome, id), store(Browser::Edge, id)],
            None,
        );
        assert_eq!(back.len(), 1);
        assert_eq!(text(&back[0], "browser"), Some("chrome"));
        assert!(!flag(&back[0], "already_installed"));
    }

    #[test]
    fn extensions_not_read_in_this_scan_stay_as_they_were() {
        let mut machine = Machine::default();
        let present = vec![store(Browser::Chrome, "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")];
        assert!(machine.extensions(present.clone(), None).is_empty());
        // As extensões são relidas a cada 5 segundos: as outras voltas não trazem a lista.
        assert!(machine.scan(Readings::default(), None).is_empty());
        assert!(machine.extensions(present, None).is_empty());
    }

    #[test]
    fn new_blacklist_version_reevaluates_the_extensions() {
        let before = blacklist(1, json!([]));
        let after = synthetic_version(2);
        let present = vec![
            store(Browser::Chrome, "aaaabbbbccccddddeeeeffffgggghhhh"),
            store(Browser::Chrome, "ppppoooonnnnmmmmllllkkkkjjjjiiii"),
        ];
        let mut machine = Machine::default();
        assert!(
            machine
                .extensions(present.clone(), Some(&before))
                .is_empty()
        );
        // A troca de versão vale mesmo na volta em que as extensões não são relidas.
        let changed = machine.scan(Readings::default(), Some(&after));
        assert_eq!(kinds(&changed), ["browser_extension_detected"]);
        assert_eq!(
            text(&changed[0], "extension_id"),
            Some("aaaabbbbccccddddeeeeffffgggghhhh")
        );
        assert!(flag(&changed[0], "already_installed") && changed[0].capture);
        assert!(machine.extensions(present, Some(&after)).is_empty());
    }

    // --- Dispositivos (7.5; CA-13, CA-14) ---

    fn monitors(count: u32) -> Devices {
        Devices {
            monitors: Some(count),
            drives: None,
        }
    }

    fn drives(connected: Vec<Drive>) -> Devices {
        Devices {
            monitors: None,
            drives: Some(connected),
        }
    }

    #[test]
    fn additional_monitor_alerts_when_the_count_grows() {
        let mut machine = Machine::default();
        assert!(machine.devices(monitors(1)).is_empty());
        let connected = machine.devices(monitors(2));
        assert_eq!(kinds(&connected), ["monitor_connected"]);
        assert_eq!(
            Value::Object(connected[0].data.clone()),
            json!({"monitors": 2, "previous": 1})
        );
        assert!(connected[0].capture);
        assert_eq!(classified(&connected[0], None).0, Classification::Alert);
        assert!(machine.devices(monitors(2)).is_empty());
        // Tirar o monitor não gera evento; ligar de novo gera.
        assert!(machine.devices(monitors(1)).is_empty());
        assert_eq!(machine.devices(monitors(3)).len(), 1);
        // A tela que apaga e volta não é monitor adicional.
        let mut single = Machine::default();
        assert!(single.devices(monitors(1)).is_empty());
        assert!(single.devices(monitors(0)).is_empty());
        assert!(single.devices(monitors(1)).is_empty());
    }

    #[test]
    fn more_than_one_monitor_at_start_carries_the_flag() {
        let mut machine = Machine::default();
        let connected = machine.devices(monitors(2));
        assert_eq!(
            Value::Object(connected[0].data.clone()),
            json!({"monitors": 2, "already_connected": true})
        );
        assert!(machine.devices(monitors(2)).is_empty());
    }

    #[test]
    fn removable_drive_is_a_record_with_only_letter_kind_and_bus() {
        let mut machine = Machine::default();
        assert!(machine.devices(drives(Vec::new())).is_empty());
        let disk = Drive {
            letter: 'F',
            kind: DriveKind::External,
            bus: DriveBus::Other,
        };
        let connected = machine.devices(drives(vec![usb('E'), disk.clone()]));
        assert_eq!(
            kinds(&connected),
            ["removable_storage_connected", "removable_storage_connected"]
        );
        // Sem rótulo, número de série, tamanho nem conteúdo.
        assert_eq!(
            Value::Object(connected[0].data.clone()),
            json!({"drive": "E:", "kind": "removable", "bus": "usb"})
        );
        assert_eq!(
            Value::Object(connected[1].data.clone()),
            json!({"drive": "F:", "kind": "external", "bus": "other"})
        );
        assert_eq!(classified(&connected[0], None), RECORD);
        assert!(!connected[0].capture);
        assert!(machine.devices(drives(vec![usb('E'), disk])).is_empty());
        // Retirada não gera evento; a unidade que volta é outra conexão.
        assert!(machine.devices(drives(Vec::new())).is_empty());
        assert_eq!(machine.devices(drives(vec![usb('E')])).len(), 1);
    }

    #[test]
    fn drive_already_connected_at_start_carries_the_flag() {
        let mut machine = Machine::default();
        let connected = machine.devices(drives(vec![Drive {
            bus: DriveBus::Sd,
            ..usb('G')
        }]));
        assert_eq!(
            Value::Object(connected[0].data.clone()),
            json!({"drive": "G:", "kind": "removable", "bus": "sd", "already_connected": true})
        );
        // Leitura que o sistema não entregou não dá a unidade por retirada.
        assert!(machine.devices(Devices::default()).is_empty());
        assert!(machine.devices(drives(vec![usb('G')])).is_empty());
    }
}
