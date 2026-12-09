//! Prints: fila própria, envio ao Serviço de Evidências e prazos (SPEC-013), com o
//! `argos-mock` no lugar da API e do serviço. Só dados sintéticos: o print é gerado
//! pelo próprio codificador a partir de uma imagem desenhada, sem ler a tela.

#[cfg(test)]
mod prints {
    use argos_client::agent::{Agent, Api, Secret};
    use argos_common::*;
    use argos_mock::{Mock, Mode};
    use rusqlite::{Connection, OpenFlags, OptionalExtension};
    use serde_json::{Map, json};
    use sha2::{Digest, Sha256};
    use std::{
        path::{Path, PathBuf},
        sync::Arc,
        time::{Duration, SystemTime},
    };
    use uuid::Uuid;

    struct Fixture {
        agent: Option<Arc<Agent>>,
        mock: Mock,
        task: tokio::task::JoinHandle<()>,
        directory: PathBuf,
        url: String,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            self.task.abort();
            self.agent.take();
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    fn open(url: &str, directory: &Path) -> Arc<Agent> {
        let agent = Agent::open(Api::new(url).unwrap(), directory).unwrap();
        agent
            .set_token(
                "synthetic-owner",
                Secret::new("synthetic-access-token".into()),
                SystemTime::now() + Duration::from_secs(3600),
            )
            .unwrap();
        agent
    }

    fn request() -> EnrollmentRequest {
        serde_json::from_value(json!({
            "code": "K7M2QX", "notice_accepted_at": "2026-12-06T12:00:00Z",
            "computer_id_hash": "0".repeat(64), "hostname": "SYNTHETIC",
            "windows_user": "90000004", "os": "Windows synthetic",
            "initial_state": {"programs": [], "browser_extensions": [], "vscode_extensions": [],
                "monitors": [], "network": {"interfaces": []}, "proxy": {"enabled": false}}
        }))
        .unwrap()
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
            let directory = std::env::temp_dir().join(format!("argos-t25-test-{}", Uuid::new_v4()));
            let url = format!("http://{address}/api/v1");
            let agent = open(&url, &directory);
            agent.enroll(&request()).await.unwrap();
            Self {
                agent: Some(agent),
                mock,
                task,
                directory,
                url,
            }
        }
        fn agent(&self) -> &Arc<Agent> {
            self.agent.as_ref().unwrap()
        }
        async fn authorize(&self) {
            {
                let mut c = self.mock.control.lock().unwrap();
                c.session_status = SessionStatus::InProgress;
                c.participation_status = ParticipationStatus::Approved;
            }
            self.agent().heartbeat().await.unwrap();
        }
        /// Fecha o agente e abre outro na mesma pasta, como um reinício do cliente.
        fn restart(&mut self) {
            self.agent.take();
            self.agent = Some(open(&self.url, &self.directory));
        }
        /// Alerta com print, já aceito pela API.
        async fn alert_with_print(&self) -> ClientEvent {
            let event = self
                .agent()
                .record_with_print(debugger(), Some(&jpeg()))
                .await
                .unwrap();
            self.agent().flush().await.unwrap();
            event
        }
        /// Situação e se a imagem ainda está guardada, lidas direto da fila.
        fn row(&self, id: Uuid) -> Option<(i64, bool)> {
            let db = Connection::open_with_flags(
                self.directory.join("events.sqlite3"),
                OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .unwrap();
            db.query_row(
                "SELECT state, image IS NOT NULL FROM evidences WHERE id=?",
                [id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .unwrap()
        }
        fn requests(&self) -> usize {
            self.mock.control.lock().unwrap().print_requests
        }
    }

    const WAITING: i64 = 0;
    const RECEIVED: i64 = 1;
    const REFUSED: i64 = 2;
    const EXPIRED: i64 = 4;

    /// JPEG sintético e pequeno, do mesmo codificador do print real.
    fn jpeg() -> Vec<u8> {
        let pixels: Vec<u8> = (0..32 * 16).flat_map(|i| [i as u8, 90, 200, 0]).collect();
        argos_collectors::encode_print(&pixels, 32, 16)
            .unwrap()
            .jpeg
    }

    /// Sinal geral: sempre alerta.
    fn debugger() -> Observation {
        Observation::new("debugger_attached", Map::new())
    }

    fn evidence(event: &ClientEvent) -> Uuid {
        event.fields.evidence_id.unwrap()
    }

    #[tokio::test]
    async fn the_print_goes_to_the_service_after_its_event_with_the_declared_hash() {
        let f = Fixture::new().await;
        f.authorize().await;
        let shot = jpeg();
        let event = f
            .agent()
            .record_with_print(debugger(), Some(&shot))
            .await
            .unwrap();
        let id = evidence(&event);
        let sha256 = hex::encode(Sha256::digest(&shot));
        assert_eq!(
            event.fields.evidence_sha256.as_deref(),
            Some(sha256.as_str())
        );
        assert_eq!(f.row(id), Some((WAITING, true)));

        // A API ainda não aceitou o evento: o print espera (SPEC-013, P-07).
        assert!(!f.agent().flush_prints().await.unwrap());
        assert_eq!(f.requests(), 0);

        f.agent().flush().await.unwrap();
        assert!(f.agent().flush_prints().await.unwrap());
        {
            let c = f.mock.control.lock().unwrap();
            assert_eq!(c.prints.len(), 1);
            assert_eq!(c.prints[0].id, id);
            assert_eq!(c.prints[0].sha256, sha256);
            assert_eq!(c.prints[0].size, shot.len());
            let sent = c.accepted.iter().find(|e| e.fields.id == event.fields.id);
            assert_eq!(sent.unwrap().fields.evidence_id, Some(id));
        }
        // Recebido: a imagem sai do computador e a linha fica (P-03).
        assert_eq!(f.row(id), Some((RECEIVED, false)));
        assert_eq!(f.agent().view().await.unwrap().pending_prints, 0);
    }

    #[tokio::test]
    async fn a_record_never_keeps_a_print() {
        let f = Fixture::new().await;
        f.authorize().await;
        let record = Observation::new(
            "window_focus_changed",
            json!({"window_title": "Synthetic document"})
                .as_object()
                .unwrap()
                .clone(),
        );
        let event = f
            .agent()
            .record_with_print(record, Some(&jpeg()))
            .await
            .unwrap();
        assert_eq!(event.fields.classification, Some(Classification::Record));
        assert_eq!(event.fields.evidence_id, None);
        assert_eq!(event.fields.evidence_sha256, None);
        assert_eq!(f.agent().view().await.unwrap().pending_prints, 0);
    }

    #[tokio::test]
    async fn the_print_waits_while_the_service_is_down_and_goes_when_it_returns() {
        let f = Fixture::new().await;
        f.authorize().await;
        let id = evidence(&f.alert_with_print().await);
        f.mock.control.lock().unwrap().print_status = Some(503);
        assert!(!f.agent().flush_prints().await.unwrap());
        assert_eq!(f.row(id), Some((WAITING, true)));
        // Antes do `Retry-After`, nenhuma tentativa nova.
        assert!(!f.agent().flush_prints().await.unwrap());
        assert_eq!(f.requests(), 1);

        f.mock.control.lock().unwrap().print_status = None;
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert!(f.agent().flush_prints().await.unwrap());
        assert_eq!(f.row(id), Some((RECEIVED, false)));
        assert_eq!(f.mock.control.lock().unwrap().prints.len(), 1);
    }

    #[tokio::test]
    async fn a_lost_answer_is_sent_again_and_accepted_as_already_received() {
        let f = Fixture::new().await;
        f.authorize().await;
        let id = evidence(&f.alert_with_print().await);
        f.mock.control.lock().unwrap().print_lost_response = true;
        assert!(!f.agent().flush_prints().await.unwrap());
        assert_eq!(f.row(id), Some((WAITING, true)));

        f.mock.control.lock().unwrap().print_lost_response = false;
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert!(f.agent().flush_prints().await.unwrap());
        assert_eq!(f.requests(), 2);
        // Um objeto só no serviço (EVD-021).
        assert_eq!(f.mock.control.lock().unwrap().prints.len(), 1);
        assert_eq!(f.row(id), Some((RECEIVED, false)));
    }

    #[tokio::test]
    async fn a_refused_token_waits_for_the_next_heartbeat() {
        let f = Fixture::new().await;
        f.authorize().await;
        let id = evidence(&f.alert_with_print().await);
        f.mock.control.lock().unwrap().proof_token = "public-synthetic-proof-renewed".into();
        assert!(!f.agent().flush_prints().await.unwrap());
        // O token recusado não é usado de novo.
        assert!(!f.agent().flush_prints().await.unwrap());
        assert_eq!(f.requests(), 1);

        f.agent().heartbeat().await.unwrap();
        assert!(f.agent().flush_prints().await.unwrap());
        assert_eq!(f.row(id), Some((RECEIVED, false)));
    }

    #[tokio::test]
    async fn a_definitive_refusal_deletes_the_image_and_raises_an_integrity_alert() {
        let f = Fixture::new().await;
        f.authorize().await;
        let id = evidence(&f.alert_with_print().await);
        f.mock.control.lock().unwrap().print_status = Some(422);
        assert!(!f.agent().flush_prints().await.unwrap());
        assert_eq!(f.row(id), Some((REFUSED, false)));

        // Não insiste: o print recusado não volta a ser enviado.
        f.mock.control.lock().unwrap().print_status = None;
        assert!(!f.agent().flush_prints().await.unwrap());
        assert_eq!(f.requests(), 1);

        f.agent().flush().await.unwrap();
        let c = f.mock.control.lock().unwrap();
        let alert = c
            .accepted
            .iter()
            .find(|e| e.fields.event_type.as_deref() == Some("client_tampering_detected"))
            .expect("alerta de integridade");
        assert_eq!(alert.fields.classification, Some(Classification::Alert));
        let data = alert.fields.data.as_ref().unwrap();
        assert_eq!(data["reason"], "evidence_refused");
        assert_eq!(data["evidence_id"], id.to_string());
        assert_eq!(data["status"], 422);
    }

    #[tokio::test]
    async fn a_print_from_before_the_end_still_goes_within_ten_minutes() {
        let f = Fixture::new().await;
        f.authorize().await;
        let id = evidence(&f.alert_with_print().await);
        {
            let mut c = f.mock.control.lock().unwrap();
            c.session_status = SessionStatus::Finished;
            c.deadline = (SystemTime::now() - Duration::from_secs(60)).into();
        }
        f.agent().heartbeat().await.unwrap();
        assert!(f.agent().flush_prints().await.unwrap());
        assert_eq!(f.row(id), Some((RECEIVED, false)));
    }

    #[tokio::test]
    async fn prints_expire_ten_minutes_after_the_deadline() {
        let f = Fixture::new().await;
        f.authorize().await;
        let id = evidence(&f.alert_with_print().await);
        f.mock.control.lock().unwrap().print_status = Some(503);
        assert!(!f.agent().flush_prints().await.unwrap());
        {
            let mut c = f.mock.control.lock().unwrap();
            c.session_status = SessionStatus::Finished;
            c.deadline = (SystemTime::now() - Duration::from_secs(11 * 60)).into();
            c.print_status = None;
        }
        f.agent().heartbeat().await.unwrap();
        assert!(!f.agent().flush_prints().await.unwrap());
        assert_eq!(f.row(id), Some((EXPIRED, false)));
        assert_eq!(f.requests(), 1);
    }

    #[tokio::test]
    async fn the_print_queue_survives_a_restart_during_the_exam() {
        let mut f = Fixture::new().await;
        f.authorize().await;
        let id = evidence(&f.alert_with_print().await);
        f.restart();
        // Sem token nesta execução, nada sai até o heartbeat trazer um.
        assert!(!f.agent().flush_prints().await.unwrap());
        assert_eq!(f.row(id), Some((WAITING, true)));
        f.agent().heartbeat().await.unwrap();
        assert!(f.agent().flush_prints().await.unwrap());
        assert_eq!(f.row(id), Some((RECEIVED, false)));
    }

    #[tokio::test]
    async fn after_the_end_a_restart_leaves_no_token_and_the_image_goes() {
        let mut f = Fixture::new().await;
        f.authorize().await;
        let id = evidence(&f.alert_with_print().await);
        f.mock.control.lock().unwrap().print_status = Some(503);
        assert!(!f.agent().flush_prints().await.unwrap());
        f.mock.control.lock().unwrap().session_status = SessionStatus::Finished;
        f.agent().heartbeat().await.unwrap();
        f.restart();
        f.mock.control.lock().unwrap().print_status = None;
        // A API não entrega token depois do fim (L-01): o print vence e sai do disco.
        f.agent().heartbeat().await.unwrap();
        assert!(!f.agent().flush_prints().await.unwrap());
        assert_eq!(f.row(id), Some((EXPIRED, false)));
        assert_eq!(f.requests(), 1);
    }

    #[tokio::test]
    async fn prints_of_a_previous_connection_expire() {
        let f = Fixture::new().await;
        f.authorize().await;
        let id = evidence(&f.alert_with_print().await);
        f.mock.control.lock().unwrap().print_status = Some(503);
        assert!(!f.agent().flush_prints().await.unwrap());
        {
            let mut c = f.mock.control.lock().unwrap();
            c.connection = Uuid::from_u128(201);
            c.print_status = None;
        }
        f.agent().enroll(&request()).await.unwrap();
        f.authorize().await;
        assert!(!f.agent().flush_prints().await.unwrap());
        // O token da conexão nova não serve para o print da anterior (L-02).
        assert_eq!(f.row(id), Some((EXPIRED, false)));
    }

    #[tokio::test]
    async fn events_go_first_and_the_print_follows() {
        let f = Fixture::new().await;
        f.authorize().await;
        f.mock.control.lock().unwrap().mode = Mode::Unavailable;
        let event = f
            .agent()
            .record_with_print(debugger(), Some(&jpeg()))
            .await
            .unwrap();
        let _ = f.agent().flush().await;
        // Com a API fora, o evento não foi aceito e o print não sai.
        assert!(!f.agent().flush_prints().await.unwrap());
        assert_eq!(f.requests(), 0);
        f.mock.control.lock().unwrap().mode = Mode::Accept;
        tokio::time::sleep(Duration::from_millis(1100)).await;
        f.agent().flush().await.unwrap();
        assert!(f.agent().flush_prints().await.unwrap());
        assert_eq!(f.row(evidence(&event)), Some((RECEIVED, false)));
    }
}
