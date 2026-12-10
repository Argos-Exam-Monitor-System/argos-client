//! SPEC-015, entrega 1: "Sair da sessão", limpeza local e retomada sem rede (CT-079,
//! CT-100, NFR-27, P-01 a P-04). Só dados sintéticos; a rede cai numa porta na frente
//! do mock, sem mexer na máquina.
#[cfg(test)]
mod delivery_one {
    use argos_client::agent::{Agent, AgentError, Api, RuntimeStatus, Secret};
    use argos_common::*;
    use argos_mock::Mock;
    use serde_json::json;
    use std::{
        net::SocketAddr,
        path::PathBuf,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
        },
        time::{Duration, SystemTime},
    };
    use tokio::{
        net::{TcpListener, TcpStream},
        task::{AbortHandle, JoinHandle},
    };
    use uuid::Uuid;

    /// Usuário do Windows do pedido de ingresso sintético.
    const USER: &str = "90000004";
    /// JPEG mínimo: o mock só confere o começo e o hash.
    const JPEG: [u8; 7] = [0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3];

    /// Porta na frente do mock. Com a rede cortada, derruba as conexões abertas e
    /// fecha cada conexão nova logo ao aceitar: o cliente vê falha de rede.
    struct Gate {
        online: Arc<AtomicBool>,
        links: Arc<Mutex<Vec<AbortHandle>>>,
        task: JoinHandle<()>,
    }
    impl Gate {
        async fn start(target: SocketAddr) -> (Self, SocketAddr) {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let online = Arc::new(AtomicBool::new(true));
            let links = Arc::new(Mutex::new(Vec::new()));
            let (open, open_links) = (Arc::clone(&online), Arc::clone(&links));
            let task = tokio::spawn(async move {
                loop {
                    let Ok((mut inbound, _)) = listener.accept().await else {
                        continue;
                    };
                    if !open.load(Ordering::SeqCst) {
                        drop(inbound);
                        continue;
                    }
                    let link = tokio::spawn(async move {
                        if let Ok(mut outbound) = TcpStream::connect(target).await {
                            let _ =
                                tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await;
                        }
                    });
                    open_links.lock().unwrap().push(link.abort_handle());
                }
            });
            (
                Self {
                    online,
                    links,
                    task,
                },
                address,
            )
        }
        fn set_online(&self, online: bool) {
            self.online.store(online, Ordering::SeqCst);
            if !online {
                for link in self.links.lock().unwrap().drain(..) {
                    link.abort();
                }
            }
        }
    }

    struct Fixture {
        agent: Option<Arc<Agent>>,
        mock: Mock,
        server: JoinHandle<()>,
        gate: Gate,
        directory: PathBuf,
        url: String,
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            self.server.abort();
            self.gate.task.abort();
            self.agent.take();
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    fn login(agent: &Agent) {
        agent
            .set_token(
                "synthetic-owner",
                Secret::new("synthetic-access-token".into()),
                SystemTime::now() + Duration::from_secs(3600),
            )
            .unwrap();
    }

    fn request() -> EnrollmentRequest {
        serde_json::from_value(json!({
            "code": "K7M2QX", "notice_accepted_at": "2026-12-09T12:00:00Z",
            "computer_id_hash": "0".repeat(64), "hostname": "SYNTHETIC",
            "windows_user": USER, "os": "Windows synthetic",
            "initial_state": {"programs": [], "browser_extensions": [], "vscode_extensions": [],
                "monitors": [], "network": {"interfaces": []}, "proxy": {"enabled": false}}
        }))
        .unwrap()
    }

    fn observation() -> Observation {
        Observation::new(
            "window_focus_changed",
            json!({"window_title": "Synthetic document"})
                .as_object()
                .unwrap()
                .clone(),
        )
    }

    impl Fixture {
        async fn new() -> Self {
            let mock = Mock::new().unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let target = listener.local_addr().unwrap();
            let app = mock.clone().router();
            let server = tokio::spawn(async move {
                axum::serve(listener, app).await.unwrap();
            });
            let (gate, address) = Gate::start(target).await;
            let directory = std::env::temp_dir().join(format!("argos-t32-test-{}", Uuid::new_v4()));
            let url = format!("http://{address}/api/v1");
            let agent = Agent::open(Api::new(&url).unwrap(), &directory).unwrap();
            login(&agent);
            agent.enroll(&request()).await.unwrap();
            Self {
                agent: Some(agent),
                mock,
                server,
                gate,
                directory,
                url,
            }
        }
        fn agent(&self) -> &Agent {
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
        /// Fecha o cliente e abre outro no mesmo diretório, ainda sem login, como
        /// depois de um reinício do computador.
        fn restart(&mut self) {
            self.agent.take();
            self.agent = Some(Agent::open(Api::new(&self.url).unwrap(), &self.directory).unwrap());
        }
        async fn status(&self) -> RuntimeStatus {
            self.agent().view().await.unwrap().status
        }
        /// Envia até não sobrar nada, passando pelas recusas parciais e esperando a
        /// pausa depois de uma falha de rede.
        async fn drain(&self) {
            for _ in 0..50 {
                if self.agent().view().await.unwrap().pending == 0 {
                    return;
                }
                let _ = self.agent().flush().await;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            panic!("os eventos pendentes não saíram");
        }
    }

    fn coordination(fixture: &Fixture) -> PathBuf {
        let path = fixture.directory.join("synthetic-update.lock");
        std::fs::File::create(&path).unwrap();
        path
    }

    #[tokio::test]
    async fn update_reservation_covers_enrollment_waiting_monitoring_and_confirmed_leave() {
        use argos_common::update::coordination::UpdateLease;
        let mut f = Fixture::new().await;
        let path = coordination(&f);
        f.restart();
        f.agent().configure_update_lock(&path, USER).await.unwrap();
        login(f.agent());
        let installer = UpdateLease::installer(&path).unwrap().unwrap();
        assert!(matches!(
            f.agent().enroll(&request()).await,
            Err(AgentError::Updating)
        ));
        drop(installer);
        f.agent().enroll(&request()).await.unwrap();
        // O pedido ainda aguarda aprovação: o atualizador já não pode fechá-lo.
        assert!(UpdateLease::installer(&path).unwrap().is_none());
        f.authorize().await;
        assert!(UpdateLease::installer(&path).unwrap().is_none());
        f.agent().leave().await.unwrap();
        assert!(UpdateLease::installer(&path).unwrap().is_some());
        // A liberação por falha da procura de release não contorna a reserva do núcleo.
        let installer = UpdateLease::installer(&path).unwrap().unwrap();
        assert!(matches!(
            f.agent().enroll(&request()).await,
            Err(AgentError::Updating)
        ));
        drop(installer);
    }

    #[tokio::test]
    async fn an_online_restore_reserves_before_the_heartbeat_can_authorize() {
        use argos_common::update::coordination::UpdateLease;
        let mut f = Fixture::new().await;
        let path = coordination(&f);
        f.restart();
        f.agent().configure_update_lock(&path, USER).await.unwrap();
        login(f.agent());
        let installer = UpdateLease::installer(&path).unwrap().unwrap();
        let calls = f.mock.control.lock().unwrap().heartbeats.len();
        assert!(matches!(
            f.agent().heartbeat().await,
            Err(AgentError::Updating)
        ));
        assert_eq!(f.mock.control.lock().unwrap().heartbeats.len(), calls);
        assert!(f.agent().monitoring().await.is_none());
        drop(installer);
        f.authorize().await;
        assert!(UpdateLease::installer(&path).unwrap().is_none());
    }

    #[tokio::test]
    async fn a_resumable_exam_is_reserved_before_login_and_survives_an_offline_restart() {
        use argos_common::update::coordination::UpdateLease;
        let mut f = Fixture::new().await;
        let path = coordination(&f);
        f.authorize().await;
        f.restart();
        let installer = UpdateLease::installer(&path).unwrap().unwrap();
        assert!(matches!(
            f.agent().configure_update_lock(&path, USER).await,
            Err(AgentError::Updating)
        ));
        assert!(f.agent().monitoring().await.is_none());
        drop(installer);
        f.agent().configure_update_lock(&path, USER).await.unwrap();
        assert!(UpdateLease::installer(&path).unwrap().is_none());
        f.gate.set_online(false);
        assert!(f.agent().resume_offline(USER).await.unwrap());
        f.agent().record(observation()).await.unwrap();
        assert!(UpdateLease::installer(&path).unwrap().is_none());
        f.restart();
        // O fechamento do processo libera o handle; o próximo início reserva de novo.
        assert!(UpdateLease::installer(&path).unwrap().is_some());
        f.agent().configure_update_lock(&path, USER).await.unwrap();
        assert!(UpdateLease::installer(&path).unwrap().is_none());
    }

    #[tokio::test]
    async fn only_a_definitive_end_releases_the_reservation_not_an_extendable_deadline() {
        use argos_common::update::coordination::UpdateLease;
        let f = Fixture::new().await;
        let path = coordination(&f);
        f.agent().configure_update_lock(&path, USER).await.unwrap();
        f.authorize().await;
        f.mock.control.lock().unwrap().deadline = chrono::Utc::now() - chrono::Duration::seconds(1);
        f.agent().heartbeat().await.unwrap();
        assert!(f.agent().monitoring().await.is_none());
        assert!(UpdateLease::installer(&path).unwrap().is_none());
        f.mock.control.lock().unwrap().deadline =
            chrono::Utc::now() + chrono::Duration::minutes(10);
        f.agent().heartbeat().await.unwrap();
        assert!(f.agent().monitoring().await.is_some());
        f.mock.control.lock().unwrap().session_status = SessionStatus::Finished;
        f.agent().heartbeat().await.unwrap();
        assert!(UpdateLease::installer(&path).unwrap().is_some());
    }

    #[tokio::test]
    async fn leaving_sends_everything_pending_first_and_then_stops_collecting() {
        let f = Fixture::new().await;
        f.authorize().await;
        for _ in 0..3 {
            f.agent().record(observation()).await.unwrap();
        }
        f.agent().leave().await.unwrap();
        {
            let c = f.mock.control.lock().unwrap();
            // monitoring_started e os três eventos chegaram antes do pedido de saída.
            assert_eq!(c.leaves, vec![4]);
        }
        let view = f.agent().view().await.unwrap();
        assert_eq!(view.status, RuntimeStatus::Finished);
        assert!(view.issue.is_some_and(|text| text.contains("saiu")));
        assert!(matches!(
            f.agent().record(observation()).await,
            Err(AgentError::Unauthorized)
        ));
        assert!(f.agent().monitoring().await.is_none());
        // Conexão encerrada: o heartbeat não consulta mais a API.
        let before = f.mock.control.lock().unwrap().heartbeats.len();
        f.agent().heartbeat().await.unwrap();
        assert_eq!(f.mock.control.lock().unwrap().heartbeats.len(), before);
    }

    #[tokio::test]
    async fn leaving_without_network_changes_nothing_and_monitoring_goes_on() {
        let f = Fixture::new().await;
        f.authorize().await;
        f.agent().record(observation()).await.unwrap();
        f.gate.set_online(false);
        assert!(matches!(
            f.agent().leave().await,
            Err(AgentError::Api(error)) if error.status == 0
        ));
        assert_eq!(f.status().await, RuntimeStatus::Monitoring);
        f.agent().record(observation()).await.unwrap();
        f.gate.set_online(true);
        f.drain().await;
        let c = f.mock.control.lock().unwrap();
        assert!(c.leaves.is_empty());
        assert_eq!(c.accepted.len(), 3);
    }

    #[tokio::test]
    async fn a_refused_leave_keeps_monitoring_and_409_counts_as_the_end() {
        let f = Fixture::new().await;
        f.authorize().await;
        f.mock.control.lock().unwrap().leave_status = Some(503);
        assert!(f.agent().leave().await.is_err());
        assert_eq!(f.status().await, RuntimeStatus::Monitoring);
        {
            let mut c = f.mock.control.lock().unwrap();
            c.leave_status = None;
            // A participação já terminou do lado da API: a saída responde 409.
            c.participation_status = ParticipationStatus::Ended;
        }
        f.agent().leave().await.unwrap();
        assert_eq!(f.status().await, RuntimeStatus::Finished);
    }

    #[tokio::test]
    async fn only_an_approved_participation_in_progress_can_leave() {
        let f = Fixture::new().await;
        f.agent().heartbeat().await.unwrap();
        assert!(matches!(
            f.agent().leave().await,
            Err(AgentError::Unauthorized)
        ));
        assert!(f.mock.control.lock().unwrap().leaves.is_empty());
    }

    #[tokio::test]
    async fn prints_still_go_out_after_leaving_and_cleanup_follows() {
        let f = Fixture::new().await;
        f.authorize().await;
        let alert = Observation::new(
            "process_started",
            json!({"name": "synthetic-ai.exe"})
                .as_object()
                .unwrap()
                .clone(),
        );
        let event = f
            .agent()
            .record_with_print(alert, Some(&JPEG))
            .await
            .unwrap();
        assert!(event.fields.evidence_id.is_some());
        // Nada a limpar enquanto a participação vale.
        assert_eq!(f.agent().purge().await.unwrap(), 0);
        f.agent().leave().await.unwrap();
        // O print sai depois da saída, com o token da prova que já estava em mãos.
        assert!(f.agent().flush_prints().await.unwrap());
        assert_eq!(f.mock.control.lock().unwrap().prints.len(), 1);
        // Tudo enviado e a participação encerrada: a limpeza apaga os eventos e o print.
        assert_eq!(f.agent().purge().await.unwrap(), 3);
        assert_eq!(f.agent().purge().await.unwrap(), 0);
        assert_eq!(f.agent().view().await.unwrap().pending, 0);
    }

    #[tokio::test]
    async fn after_a_restart_without_network_collection_resumes_unsigned_and_in_sequence() {
        let mut f = Fixture::new().await;
        f.authorize().await;
        f.agent().record(observation()).await.unwrap();
        f.drain().await;
        f.restart();
        f.gate.set_online(false);
        assert!(f.agent().resume_offline(USER).await.unwrap());
        let view = f.agent().view().await.unwrap();
        assert_eq!(view.status, RuntimeStatus::Monitoring);
        assert!(view.login_required);
        assert!(f.agent().monitoring().await.is_some());
        let offline = f.agent().record(observation()).await.unwrap();
        assert_eq!(offline.fields.sequence, Some(4));
        assert!(offline.hmac.is_none());
        // Sem login, nada sai; os eventos esperam na fila.
        assert!(matches!(f.agent().flush().await, Err(AgentError::Login)));
        // A rede volta e o aluno entra de novo: chave nova a partir da próxima sequência.
        f.gate.set_online(true);
        login(f.agent());
        f.agent().heartbeat().await.unwrap();
        let signed = f.agent().record(observation()).await.unwrap();
        assert_eq!(signed.fields.sequence, Some(5));
        assert!(signed.hmac.is_some());
        f.drain().await;
        let c = f.mock.control.lock().unwrap();
        assert_eq!(c.deliveries.last().map(|(from, _)| *from), Some(5));
        let unsigned: Vec<i64> = c
            .accepted
            .iter()
            .filter(|event| event.hmac.is_none())
            .filter_map(|event| event.fields.sequence)
            .collect();
        // O monitoring_started da retomada e o evento sem rede, sem lacuna.
        assert_eq!(unsigned, vec![3, 4]);
        let sequences: Vec<i64> = c
            .accepted
            .iter()
            .filter_map(|event| event.fields.sequence)
            .collect();
        assert_eq!(sequences, vec![1, 2, 3, 4, 5]);
    }

    #[tokio::test]
    async fn the_resume_needs_no_network_and_the_same_windows_user() {
        let mut f = Fixture::new().await;
        f.authorize().await;
        f.restart();
        // Com ou sem rede, a prova pode voltar: o sinal para o atualizador vale desde já.
        assert!(f.agent().has_resumable(USER).await);
        assert!(!f.agent().has_resumable("other-user").await);
        assert!(!f.agent().has_resumable("").await);
        // Com a API ao alcance, o aluno entra de novo e o heartbeat decide.
        assert!(!f.agent().resume_offline(USER).await.unwrap());
        f.restart();
        f.gate.set_online(false);
        assert!(!f.agent().resume_offline("other-user").await.unwrap());
        assert!(matches!(f.agent().view().await, Err(AgentError::Login)));
        assert!(f.agent().resume_offline(USER).await.unwrap());
    }

    #[tokio::test]
    async fn a_clock_behind_the_last_api_time_does_not_resume() {
        let mut f = Fixture::new().await;
        {
            let mut c = f.mock.control.lock().unwrap();
            c.deadline = (SystemTime::now() + Duration::from_secs(3 * 3600)).into();
            c.server_time_offset = chrono::Duration::hours(1);
        }
        f.authorize().await;
        f.restart();
        f.gate.set_online(false);
        assert!(!f.agent().resume_offline(USER).await.unwrap());
    }

    #[tokio::test]
    async fn without_authorization_or_after_the_end_there_is_no_resume() {
        let mut f = Fixture::new().await;
        // Aprovado, mas a sessão ainda não começou.
        f.mock.control.lock().unwrap().participation_status = ParticipationStatus::Approved;
        f.agent().heartbeat().await.unwrap();
        f.restart();
        f.gate.set_online(false);
        assert!(!f.agent().has_resumable(USER).await);
        assert!(!f.agent().resume_offline(USER).await.unwrap());

        let mut f = Fixture::new().await;
        f.authorize().await;
        f.agent().leave().await.unwrap();
        f.restart();
        f.gate.set_online(false);
        assert!(!f.agent().has_resumable(USER).await);
        assert!(!f.agent().resume_offline(USER).await.unwrap());
    }

    #[tokio::test]
    async fn offline_collection_stops_at_the_saved_deadline_and_an_extension_brings_it_back() {
        let mut f = Fixture::new().await;
        f.mock.control.lock().unwrap().deadline =
            (SystemTime::now() + Duration::from_secs(3)).into();
        f.authorize().await;
        f.restart();
        f.gate.set_online(false);
        assert!(f.agent().resume_offline(USER).await.unwrap());
        f.agent().record(observation()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(3200)).await;
        // O prazo gravado venceu sem rede: a coleta para (CT-100, prazo estendido).
        assert!(matches!(
            f.agent().record(observation()).await,
            Err(AgentError::Unauthorized)
        ));
        assert_eq!(f.status().await, RuntimeStatus::Finished);
        // A rede volta com o prazo estendido pelo professor: a coleta retoma.
        f.mock.control.lock().unwrap().deadline =
            (SystemTime::now() + Duration::from_secs(3600)).into();
        f.gate.set_online(true);
        login(f.agent());
        f.agent().heartbeat().await.unwrap();
        assert_eq!(f.status().await, RuntimeStatus::Monitoring);
        f.agent().record(observation()).await.unwrap();
    }

    #[tokio::test]
    async fn an_end_brought_forward_offline_refuses_only_what_came_after_it() {
        let mut f = Fixture::new().await;
        f.authorize().await;
        f.restart();
        f.gate.set_online(false);
        assert!(f.agent().resume_offline(USER).await.unwrap());
        let before = f.agent().record(observation()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        let ended: chrono::DateTime<chrono::Utc> = SystemTime::now().into();
        tokio::time::sleep(Duration::from_millis(50)).await;
        // O cliente coleta até o prazo antigo; a API já tinha encerrado antes (CT-100).
        let after = f.agent().record(observation()).await.unwrap();
        {
            let mut c = f.mock.control.lock().unwrap();
            c.connection_ended_at = Some(ended);
            c.session_status = SessionStatus::Finished;
        }
        f.gate.set_online(true);
        login(f.agent());
        f.agent().heartbeat().await.unwrap();
        assert_eq!(f.status().await, RuntimeStatus::Finished);
        f.drain().await;
        {
            let c = f.mock.control.lock().unwrap();
            assert!(c.accepted.iter().any(|e| e.fields.id == before.fields.id));
            assert!(c.accepted.iter().all(|e| e.fields.id != after.fields.id));
        }
        // O evento recusado fica preservado, fora da transmissão.
        assert_eq!(f.agent().view().await.unwrap().pending, 0);
    }
}
