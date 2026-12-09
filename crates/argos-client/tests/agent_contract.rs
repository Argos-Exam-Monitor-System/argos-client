#[cfg(test)]
mod contract {
    use argos_client::agent::{Agent, AgentError, Api, Queue, RuntimeStatus, Secret};
    use argos_common::*;
    use argos_mock::{Mock, Mode};
    use serde_json::json;
    use std::{
        path::PathBuf,
        sync::Arc,
        time::{Duration, SystemTime},
    };
    use uuid::Uuid;

    struct Fixture {
        agent: Arc<Agent>,
        mock: Mock,
        task: tokio::task::JoinHandle<()>,
        directory: PathBuf,
        url: String,
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            self.task.abort();
        }
    }
    fn synthetic_request() -> EnrollmentRequest {
        serde_json::from_value(json!({"code":"K7M2QX","notice_accepted_at":"2026-12-06T12:00:00Z","computer_id_hash":"0".repeat(64),"hostname":"SYNTHETIC","windows_user":"90000004","os":"Windows synthetic",
        "initial_state":{"programs":[],"browser_extensions":[],"vscode_extensions":[],"monitors":[],"network":{"interfaces":[]},"proxy":{"enabled":false}}})).unwrap()
    }
    fn observation() -> Observation {
        Observation::new(
            "window_focus_changed",
            json!({"window_title":"Synthetic document"})
                .as_object()
                .unwrap()
                .clone(),
        )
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
            let directory = std::env::temp_dir().join(format!("argos-t24-test-{}", Uuid::new_v4()));
            let url = format!("http://{address}/api/v1");
            let agent = Agent::open(Api::new(&url).unwrap(), &directory).unwrap();
            agent
                .set_token(
                    "synthetic-owner",
                    Secret::new("synthetic-access-token".into()),
                    SystemTime::now() + Duration::from_secs(3600),
                )
                .unwrap();
            agent.enroll(&synthetic_request()).await.unwrap();
            Self {
                agent,
                mock,
                task,
                directory,
                url,
            }
        }
        async fn authorize(&self) {
            {
                let mut c = self.mock.control.lock().unwrap();
                c.session_status = SessionStatus::InProgress;
                c.participation_status = ParticipationStatus::Approved;
            }
            self.agent.heartbeat().await.unwrap();
        }
    }

    #[tokio::test]
    async fn enrollment_and_approval_alone_never_authorize_monitoring() {
        let f = Fixture::new().await;
        f.agent.heartbeat().await.unwrap();
        assert!(matches!(
            f.agent.record(observation()).await,
            Err(AgentError::Unauthorized)
        ));
        f.mock.control.lock().unwrap().participation_status = ParticipationStatus::Approved;
        f.agent.heartbeat().await.unwrap();
        assert_eq!(f.agent.view().await.unwrap().status, RuntimeStatus::Waiting);
        assert!(f.mock.control.lock().unwrap().deliveries.is_empty());
        f.authorize().await;
        assert_eq!(
            f.agent.view().await.unwrap().status,
            RuntimeStatus::Monitoring
        );
        assert_eq!(f.agent.view().await.unwrap().blacklist_version, 1);
    }

    #[tokio::test]
    async fn real_crypto_rejects_changed_content_and_replayed_version() {
        let f = Fixture::new().await;
        let keys = f.mock.public_keys().unwrap();
        let items = f.mock.control.lock().unwrap().items.clone();
        let signed = f.mock.sign(2, items.clone()).unwrap();
        let verified = VerifiedBlacklist::verify(&signed, 2, &keys, None).unwrap();
        let mut changed = signed.clone();
        changed.items[0]["name"] = json!("changed");
        assert!(VerifiedBlacklist::verify(&changed, 2, &keys, None).is_err());
        let old = f.mock.sign(1, items).unwrap();
        assert!(VerifiedBlacklist::verify(&old, 1, &keys, Some(&verified)).is_err());
        let changed = f.mock.sign(2, changed.items).unwrap();
        assert!(VerifiedBlacklist::verify(&changed, 2, &keys, Some(&verified)).is_err());
        let mut wrong = keys.clone();
        wrong.keys[0].crv = "P-384".into();
        assert!(VerifiedBlacklist::verify(&signed, 2, &wrong, None).is_err());
        wrong = keys.clone();
        wrong.keys.push(keys.keys[0].clone());
        assert!(VerifiedBlacklist::verify(&signed, 2, &wrong, None).is_err());
    }

    #[tokio::test]
    async fn rejection_keeps_last_valid_version_and_emits_one_alert_per_occurrence() {
        let f = Fixture::new().await;
        f.authorize().await;
        {
            let mut c = f.mock.control.lock().unwrap();
            c.version = 2;
            c.bad_signature = true;
        }
        f.agent.heartbeat().await.unwrap();
        f.agent.heartbeat().await.unwrap();
        assert_eq!(f.agent.view().await.unwrap().blacklist_version, 1);
        f.agent.flush().await.unwrap();
        let c = f.mock.control.lock().unwrap();
        assert_eq!(c.heartbeats.last().unwrap().blacklist_version, 1);
        assert_eq!(
            c.accepted
                .iter()
                .filter(|e| e.fields.event_type.as_deref() == Some("client_tampering_detected"))
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn verified_rules_apply_without_domain_substring_false_positive() {
        let f = Fixture::new().await;
        f.authorize().await;
        let event = f
            .agent
            .record(Observation::new(
                "process_started",
                json!({"name":"SYNTHETIC-AI.EXE"})
                    .as_object()
                    .unwrap()
                    .clone(),
            ))
            .await
            .unwrap();
        assert_eq!(event.fields.classification, Some(Classification::Alert));
        for (url, expected) in [
            ("https://child.synthetic.invalid/", Classification::Alert),
            (
                "https://synthetic.invalid.evil.invalid/",
                Classification::Record,
            ),
            ("https://evilsynthetic.invalid/", Classification::Record),
        ] {
            let event = f
                .agent
                .record(Observation::new(
                    "browser_url_changed",
                    json!({"url":url}).as_object().unwrap().clone(),
                ))
                .await
                .unwrap();
            assert_eq!(event.fields.classification, Some(expected));
        }
    }

    #[tokio::test]
    async fn rate_limits_preserve_exact_payload_and_retry_after() {
        let f = Fixture::new().await;
        f.authorize().await;
        f.agent.record(observation()).await.unwrap();
        f.mock.control.lock().unwrap().mode = Mode::RateLimit;
        assert!(f.agent.flush().await.is_err());
        assert_eq!(f.agent.flush().await.unwrap(), 0);
        assert_eq!(f.agent.view().await.unwrap().pending, 2);
        tokio::time::sleep(Duration::from_millis(1350)).await;
        f.mock.control.lock().unwrap().mode = Mode::Accept;
        assert_eq!(f.agent.flush().await.unwrap(), 2);
        let c = f.mock.control.lock().unwrap();
        assert_eq!(c.event_requests.len(), 2);
        assert_eq!(
            serde_json::to_value(&c.event_requests[0]).unwrap(),
            serde_json::to_value(&c.event_requests[1]).unwrap()
        );
    }

    #[tokio::test]
    async fn ambiguous_acceptance_retries_idempotently_and_keeps_confirmed_payloads() {
        let f = Fixture::new().await;
        f.authorize().await;
        f.mock.control.lock().unwrap().mode = Mode::MalformedConfirmation;
        assert!(f.agent.flush().await.is_err());
        assert_eq!(f.agent.view().await.unwrap().pending, 1);
        tokio::time::sleep(Duration::from_millis(1350)).await;
        f.mock.control.lock().unwrap().mode = Mode::Accept;
        f.agent.flush().await.unwrap();
        assert_eq!(f.mock.control.lock().unwrap().accepted.len(), 1);
        let db = rusqlite::Connection::open(f.directory.join("events.sqlite3")).unwrap();
        let count: i64 = db
            .query_row("SELECT count(*) FROM events", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }

    #[tokio::test]
    async fn batches_are_bounded_and_single_flight_with_a_durable_counter() {
        let f = Fixture::new().await;
        f.authorize().await;
        for _ in 0..112 {
            f.agent.record(observation()).await.unwrap();
        }
        let (a, b) = tokio::join!(f.agent.flush(), f.agent.flush());
        assert_eq!(a.unwrap() + b.unwrap(), 100);
        assert_eq!(f.agent.flush().await.unwrap(), 13);
        assert_eq!(f.agent.view().await.unwrap().pending, 0);
        assert!(
            f.mock
                .control
                .lock()
                .unwrap()
                .event_requests
                .iter()
                .all(|b| b.len() <= 50)
        );
        let db = rusqlite::Connection::open(f.directory.join("events.sqlite3")).unwrap();
        let last: i64 = db
            .query_row("SELECT last_generated FROM stream_state", [], |r| r.get(0))
            .unwrap();
        assert_eq!(last, 113);
        assert_eq!(
            f.agent.record(observation()).await.unwrap().fields.sequence,
            Some(114)
        );
    }

    #[tokio::test]
    async fn restart_opens_new_key_period_without_rewriting_pending_events() {
        let mut f = Fixture::new().await;
        f.authorize().await;
        let old = f.agent.record(observation()).await.unwrap();
        let placeholder =
            Agent::open(Api::new(&f.url).unwrap(), &f.directory.join("unused")).unwrap();
        let old_agent = std::mem::replace(&mut f.agent, placeholder);
        drop(old_agent);
        f.agent = Agent::open(Api::new(&f.url).unwrap(), &f.directory).unwrap();
        f.agent
            .set_token(
                "synthetic-owner",
                Secret::new("new-synthetic-token".into()),
                SystemTime::now() + Duration::from_secs(3600),
            )
            .unwrap();
        assert!(matches!(
            f.agent.record(observation()).await,
            Err(AgentError::Unauthorized)
        ));
        f.agent.heartbeat().await.unwrap();
        let next = f.agent.record(observation()).await.unwrap();
        assert_eq!(next.fields.sequence, Some(4));
        assert_eq!(
            next.fields.occurred_at.unwrap().timestamp_subsec_nanos() % 1000,
            0
        );
        let key = f.mock.control.lock().unwrap().deliveries[1].1.clone();
        f.agent.flush().await.unwrap();
        let c = f.mock.control.lock().unwrap();
        let period_start = c
            .accepted
            .iter()
            .find(|e| e.fields.sequence == Some(3))
            .unwrap();
        assert_eq!(
            EventSigner::from_base64(&key)
                .unwrap()
                .sign(GENESIS_HMAC, &period_start.fields)
                .unwrap(),
            period_start.hmac.clone().unwrap()
        );
        assert_eq!(
            c.accepted
                .iter()
                .find(|e| e.fields.id == old.fields.id)
                .unwrap()
                .hmac,
            old.hmac
        );
        assert_eq!(c.deliveries[1].0, 3);
    }

    #[tokio::test]
    async fn deleting_the_tail_does_not_reuse_sequences() {
        let mut f = Fixture::new().await;
        f.authorize().await;
        f.agent.record(observation()).await.unwrap();
        let placeholder =
            Agent::open(Api::new(&f.url).unwrap(), &f.directory.join("unused")).unwrap();
        drop(std::mem::replace(&mut f.agent, placeholder));
        {
            let db = rusqlite::Connection::open(f.directory.join("events.sqlite3")).unwrap();
            db.execute("DELETE FROM events WHERE sequence=2", [])
                .unwrap();
        }
        f.agent = Agent::open(Api::new(&f.url).unwrap(), &f.directory).unwrap();
        f.agent
            .set_token(
                "synthetic-owner",
                Secret::new("synthetic-token".into()),
                SystemTime::now() + Duration::from_secs(3600),
            )
            .unwrap();
        f.agent.heartbeat().await.unwrap();
        let event = f.agent.record(observation()).await.unwrap();
        assert_eq!(event.fields.sequence, Some(5));
        f.agent.flush().await.unwrap();
        assert!(
            f.mock.control.lock().unwrap().accepted.iter().any(|e| e
                .fields
                .data
                .as_ref()
                .and_then(|d| d.get("reason"))
                == Some(&json!("queue_records_missing")))
        );
    }

    #[tokio::test]
    async fn deadline_is_enforced_without_network_and_expired_login_keeps_authorized_events() {
        let f = Fixture::new().await;
        f.mock.control.lock().unwrap().deadline =
            (SystemTime::now() + Duration::from_millis(500)).into();
        f.authorize().await;
        f.agent
            .set_token(
                "synthetic-owner",
                Secret::new("expired-synthetic".into()),
                SystemTime::UNIX_EPOCH,
            )
            .unwrap();
        f.agent.record(observation()).await.unwrap();
        assert!(f.agent.view().await.unwrap().login_required);
        assert!(matches!(f.agent.flush().await, Err(AgentError::Login)));
        tokio::time::sleep(Duration::from_millis(550)).await;
        assert!(matches!(
            f.agent.record(observation()).await,
            Err(AgentError::Unauthorized)
        ));
        assert_eq!(
            f.agent.view().await.unwrap().status,
            RuntimeStatus::Finished
        );
    }

    #[tokio::test]
    async fn secrets_never_reach_sqlite_and_other_writer_is_rejected() {
        let f = Fixture::new().await;
        f.authorize().await;
        f.agent.record(observation()).await.unwrap();
        assert!(Queue::open(&f.directory).is_err());
        let key = f.mock.control.lock().unwrap().deliveries[0].1.clone();
        let directory = f.directory.clone();
        drop(f); // SQLite e o lock são fechados antes da leitura binária no Windows.
        for entry in std::fs::read_dir(&directory).unwrap() {
            let bytes = std::fs::read(entry.unwrap().path()).unwrap();
            let text = String::from_utf8_lossy(&bytes);
            assert!(!text.contains(&key));
            assert!(!text.contains("synthetic-access-token"));
            assert!(!text.contains("public-synthetic-proof-fixture"));
        }
        assert!(!format!("{:?}", Secret::new("do-not-print".into())).contains("do-not-print"));
    }

    #[tokio::test]
    async fn replacement_revokes_the_gate_and_other_identity_cannot_inherit_it() {
        let f = Fixture::new().await;
        f.authorize().await;
        f.mock.control.lock().unwrap().heartbeat_status = Some(409);
        assert!(f.agent.heartbeat().await.is_err());
        assert!(matches!(
            f.agent.record(observation()).await,
            Err(AgentError::Unauthorized)
        ));
        assert_eq!(
            f.agent.view().await.unwrap().status,
            RuntimeStatus::Replaced
        );
        f.agent
            .set_token(
                "another-owner",
                Secret::new("another-synthetic-token".into()),
                SystemTime::now() + Duration::from_secs(3600),
            )
            .unwrap();
        assert!(f.agent.view().await.unwrap().connection_id.is_none());
        assert!(matches!(
            f.agent.record(observation()).await,
            Err(AgentError::Unauthorized)
        ));
    }

    #[test]
    fn api_configuration_rejects_remote_cleartext_credentials_and_query_tokens() {
        for invalid in [
            "http://example.invalid/api/v1",
            "ftp://localhost/api/v1",
            "http://user:secret@localhost/api/v1",
            "http://localhost/api/v1?token=secret",
        ] {
            assert!(Api::new(invalid).is_err());
        }
        assert!(Api::new("https://argos.example.invalid/api/v1").is_ok());
    }

    #[tokio::test]
    async fn http_401_requests_new_login_without_revoking_a_previous_grant() {
        let f = Fixture::new().await;
        f.authorize().await;
        f.mock.control.lock().unwrap().heartbeat_status = Some(401);
        assert!(f.agent.heartbeat().await.is_err());
        let view = f.agent.view().await.unwrap();
        assert!(view.login_required);
        assert_eq!(view.status, RuntimeStatus::Monitoring);
        f.agent.record(observation()).await.unwrap();
        assert!(matches!(f.agent.flush().await, Err(AgentError::Login)));
        f.mock.control.lock().unwrap().heartbeat_status = None;
        f.agent
            .set_token(
                "synthetic-owner",
                Secret::new("fresh-synthetic-token".into()),
                SystemTime::now() + Duration::from_secs(3600),
            )
            .unwrap();
        f.agent.heartbeat().await.unwrap();
        assert!(!f.agent.view().await.unwrap().login_required);
        assert_eq!(f.mock.control.lock().unwrap().deliveries.len(), 1);
    }

    #[tokio::test]
    async fn storage_failure_is_visible_and_rolls_back_the_sequence() {
        let f = Fixture::new().await;
        f.authorize().await;
        let db = rusqlite::Connection::open(f.directory.join("events.sqlite3")).unwrap();
        db.execute_batch("CREATE TRIGGER synthetic_disk_error BEFORE INSERT ON events BEGIN SELECT RAISE(FAIL,'synthetic'); END;").unwrap();
        assert!(matches!(
            f.agent.record(observation()).await,
            Err(AgentError::Queue(_))
        ));
        let last: i64 = db
            .query_row("SELECT last_generated FROM stream_state", [], |r| r.get(0))
            .unwrap();
        assert_eq!(last, 1);
        let view = f.agent.view().await.unwrap();
        assert_eq!(view.status, RuntimeStatus::Unavailable);
        assert!(view.issue.is_some());
    }

    #[tokio::test]
    async fn enrollment_cannot_use_consent_captured_for_a_different_identity() {
        let f = Fixture::new().await;
        assert!(matches!(
            f.agent
                .enroll_for(&synthetic_request(), "other-owner")
                .await,
            Err(AgentError::Login)
        ));
    }

    #[tokio::test]
    async fn valid_new_version_applies_without_reclassifying_queued_events() {
        let f = Fixture::new().await;
        f.authorize().await;
        let old = f
            .agent
            .record(Observation::new(
                "process_started",
                json!({"name":"synthetic-ai.exe"})
                    .as_object()
                    .unwrap()
                    .clone(),
            ))
            .await
            .unwrap();
        {
            let mut c = f.mock.control.lock().unwrap();
            c.version = 2;
            c.items[0]["rules"]["process_names"] = json!(["replacement.exe"]);
        }
        f.agent.heartbeat().await.unwrap();
        assert_eq!(f.agent.view().await.unwrap().blacklist_version, 2);
        let new = f
            .agent
            .record(Observation::new(
                "process_started",
                json!({"name":"replacement.exe"})
                    .as_object()
                    .unwrap()
                    .clone(),
            ))
            .await
            .unwrap();
        assert_eq!(new.fields.classification, Some(Classification::Alert));
        assert_eq!(new.fields.blacklist_version, Some(2));
        f.agent.flush().await.unwrap();
        let c = f.mock.control.lock().unwrap();
        let kept = c
            .accepted
            .iter()
            .find(|e| e.fields.id == old.fields.id)
            .unwrap();
        assert_eq!(kept.fields.blacklist_version, Some(1));
        assert_eq!(kept.hmac, old.hmac);
        assert_eq!(c.deliveries.len(), 1);
    }

    #[tokio::test]
    async fn invalid_first_blacklist_uses_only_embedded_general_signals() {
        let f = Fixture::new().await;
        f.mock.control.lock().unwrap().bad_signature = true;
        f.authorize().await;
        assert_eq!(f.agent.view().await.unwrap().blacklist_version, 0);
        let ordinary = f
            .agent
            .record(Observation::new(
                "process_started",
                json!({"name":"synthetic-ai.exe"})
                    .as_object()
                    .unwrap()
                    .clone(),
            ))
            .await
            .unwrap();
        assert_eq!(ordinary.fields.classification, Some(Classification::Record));
        let general = f
            .agent
            .record(Observation::new("clock_changed", serde_json::Map::new()))
            .await
            .unwrap();
        assert_eq!(general.fields.classification, Some(Classification::Alert));
    }

    #[tokio::test]
    async fn events_after_the_end_are_quarantined_without_blocking_the_queue() {
        let f = Fixture::new().await;
        f.authorize().await;
        let before = f.agent.record(observation()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        f.agent.record(observation()).await.unwrap();
        f.agent.record(observation()).await.unwrap();
        // A sessão terminou logo depois de `before`; o cliente ainda não sabia.
        f.mock.control.lock().unwrap().connection_ended_at =
            before.fields.occurred_at.map(|at| at.to_utc());
        assert!(matches!(
            f.agent.flush().await,
            Err(AgentError::Api(error)) if error.status == 422 && error.rejected == [2, 3]
        ));
        let view = f.agent.view().await.unwrap();
        assert_eq!(view.pending, 2);
        assert!(view.issue.is_some());
        // Os eventos anteriores ao fim seguem no envio seguinte (CT-095).
        assert_eq!(f.agent.flush().await.unwrap(), 2);
        assert_eq!(f.agent.view().await.unwrap().pending, 0);
        {
            let c = f.mock.control.lock().unwrap();
            let accepted: Vec<_> = c.accepted.iter().map(|e| e.fields.sequence).collect();
            assert_eq!(accepted, [Some(1), Some(2)]);
        }
        // Os recusados ficam preservados e marcados; nada é apagado.
        let db = rusqlite::Connection::open(f.directory.join("events.sqlite3")).unwrap();
        let states: Vec<i64> = db
            .prepare("SELECT confirmed FROM events ORDER BY sequence")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(states, [1, 1, 2, 2]);
        // E a fila continua funcionando para eventos aceitos.
        f.mock.control.lock().unwrap().connection_ended_at = None;
        f.agent.record(observation()).await.unwrap();
        assert_eq!(f.agent.flush().await.unwrap(), 1);
    }

    #[tokio::test]
    async fn unreadable_rejection_still_suspends_the_batch() {
        let f = Fixture::new().await;
        f.authorize().await;
        f.mock.control.lock().unwrap().event_status = Some(400);
        assert!(f.agent.flush().await.is_err());
        f.mock.control.lock().unwrap().event_status = None;
        tokio::time::sleep(Duration::from_millis(1100)).await;
        // Lote suspenso para análise: não reenviar em laço nem descartar.
        assert_eq!(f.agent.flush().await.unwrap(), 0);
        assert_eq!(f.agent.view().await.unwrap().pending, 1);
        assert_eq!(f.mock.control.lock().unwrap().event_requests.len(), 1);
    }

    #[tokio::test]
    async fn replaced_connection_keeps_its_final_status_and_stops_calling_the_api() {
        let f = Fixture::new().await;
        f.authorize().await;
        f.agent.record(observation()).await.unwrap();
        {
            let mut c = f.mock.control.lock().unwrap();
            c.heartbeat_status = Some(409);
            c.event_status = Some(409);
        }
        assert!(f.agent.heartbeat().await.is_err());
        assert!(f.agent.flush().await.is_err());
        let view = f.agent.view().await.unwrap();
        assert_eq!(view.status, RuntimeStatus::Replaced);
        assert_eq!(view.pending, 2);
        tokio::time::sleep(Duration::from_millis(1100)).await;
        f.mock.control.lock().unwrap().heartbeat_status = None;
        assert_eq!(f.agent.flush().await.unwrap(), 0);
        f.agent.heartbeat().await.unwrap();
        {
            let c = f.mock.control.lock().unwrap();
            assert_eq!(c.event_requests.len(), 1);
            assert_eq!(c.heartbeats.len(), 1);
        }
        assert_eq!(
            f.agent.view().await.unwrap().status,
            RuntimeStatus::Replaced
        );
    }

    #[tokio::test]
    async fn expired_deadline_with_open_session_keeps_polling_and_resumes_on_extension() {
        let f = Fixture::new().await;
        f.mock.control.lock().unwrap().deadline =
            (SystemTime::now() + Duration::from_millis(300)).into();
        f.authorize().await;
        tokio::time::sleep(Duration::from_millis(400)).await;
        f.agent.heartbeat().await.unwrap();
        assert_eq!(
            f.agent.view().await.unwrap().status,
            RuntimeStatus::Finished
        );
        assert!(matches!(
            f.agent.record(observation()).await,
            Err(AgentError::Unauthorized)
        ));
        // O professor estende o prazo: a extensão vale quando recebida.
        f.mock.control.lock().unwrap().deadline =
            (SystemTime::now() + Duration::from_secs(3600)).into();
        f.agent.heartbeat().await.unwrap();
        assert_eq!(
            f.agent.view().await.unwrap().status,
            RuntimeStatus::Monitoring
        );
        f.agent.record(observation()).await.unwrap();
        assert_eq!(f.mock.control.lock().unwrap().deliveries.len(), 2);
    }

    #[tokio::test]
    async fn finished_context_is_stale_after_restart_until_a_new_enrollment() {
        let mut f = Fixture::new().await;
        f.authorize().await;
        f.mock.control.lock().unwrap().session_status = SessionStatus::Finished;
        f.agent.heartbeat().await.unwrap();
        let view = f.agent.view().await.unwrap();
        assert_eq!(view.status, RuntimeStatus::Finished);
        assert!(!view.stale);
        let placeholder =
            Agent::open(Api::new(&f.url).unwrap(), &f.directory.join("unused")).unwrap();
        drop(std::mem::replace(&mut f.agent, placeholder));
        f.agent = Agent::open(Api::new(&f.url).unwrap(), &f.directory).unwrap();
        f.agent
            .set_token(
                "synthetic-owner",
                Secret::new("synthetic-token".into()),
                SystemTime::now() + Duration::from_secs(3600),
            )
            .unwrap();
        let view = f.agent.view().await.unwrap();
        assert!(view.stale);
        assert_eq!(view.status, RuntimeStatus::Finished);
        let before = f.mock.control.lock().unwrap().heartbeats.len();
        f.agent.heartbeat().await.unwrap();
        assert_eq!(f.mock.control.lock().unwrap().heartbeats.len(), before);
        // As pendências da participação encerrada ainda são enviadas.
        assert_eq!(f.agent.flush().await.unwrap(), 1);
        // Novo pedido aceito pela API na mesma conexão: volta a valer.
        f.mock.control.lock().unwrap().session_status = SessionStatus::Created;
        f.agent.enroll(&synthetic_request()).await.unwrap();
        let view = f.agent.view().await.unwrap();
        assert!(!view.stale);
        assert_eq!(view.status, RuntimeStatus::Waiting);
        f.agent.heartbeat().await.unwrap();
        assert_eq!(f.mock.control.lock().unwrap().heartbeats.len(), before + 1);
    }

    #[tokio::test]
    async fn pending_events_of_a_previous_connection_are_sent_after_a_new_enrollment() {
        let f = Fixture::new().await;
        f.authorize().await;
        f.agent.record(observation()).await.unwrap();
        f.mock.control.lock().unwrap().mode = Mode::Unavailable;
        assert!(f.agent.flush().await.is_err());
        {
            let mut c = f.mock.control.lock().unwrap();
            c.session_status = SessionStatus::Finished;
        }
        f.agent.heartbeat().await.unwrap();
        // Outra sessão, outra conexão, antes de a rede voltar para as pendências antigas.
        {
            let mut c = f.mock.control.lock().unwrap();
            c.session_status = SessionStatus::Created;
            c.connection = Uuid::from_u128(201);
            c.mode = Mode::Accept;
        }
        let new = f.agent.enroll(&synthetic_request()).await.unwrap();
        assert_eq!(new.connection_id, Uuid::from_u128(201));
        assert_eq!(f.agent.view().await.unwrap().pending, 0);
        tokio::time::sleep(Duration::from_millis(1350)).await;
        assert_eq!(f.agent.flush().await.unwrap(), 2);
        let c = f.mock.control.lock().unwrap();
        assert!(
            c.accepted
                .iter()
                .all(|event| event.fields.connection_id == Some(Uuid::from_u128(200)))
        );
        assert_eq!(c.accepted.len(), 2);
    }

    fn alert() -> Observation {
        Observation::new(
            "process_started",
            json!({"name":"synthetic-ai.exe"})
                .as_object()
                .unwrap()
                .clone(),
        )
    }
    /// Não precisa ser um JPEG válido: o cliente não relê o print depois de codificado.
    fn jpeg(seed: u8) -> Vec<u8> {
        let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xE0];
        bytes.extend(std::iter::repeat_n(seed, 4096));
        bytes
    }
    fn sha(bytes: &[u8]) -> String {
        use sha2::Digest;
        hex::encode(sha2::Sha256::digest(bytes))
    }

    #[tokio::test]
    async fn alert_print_goes_with_the_event_and_is_sent_once() {
        let f = Fixture::new().await;
        f.authorize().await;
        let image = jpeg(7);
        let event = f
            .agent
            .record_with_print(alert(), image.clone())
            .await
            .unwrap();
        assert_eq!(event.fields.classification, Some(Classification::Alert));
        let id = event.fields.evidence_id.unwrap();
        assert_eq!(
            event.fields.evidence_sha256.as_deref(),
            Some(sha(&image).as_str())
        );
        assert_eq!(f.agent.print_counts().await.unwrap().pending, 1);
        assert!(f.agent.upload_print().await.unwrap());
        assert!(!f.agent.upload_print().await.unwrap());
        let counts = f.agent.print_counts().await.unwrap();
        assert_eq!((counts.pending, counts.sent), (0, 1));
        f.agent.flush().await.unwrap();
        let c = f.mock.control.lock().unwrap();
        assert_eq!(c.evidences, vec![(id, sha(&image), image.len())]);
        assert!(
            c.accepted
                .iter()
                .any(|accepted| accepted.fields.evidence_id == Some(id))
        );
    }

    #[tokio::test]
    async fn print_of_an_event_that_is_not_an_alert_is_dropped() {
        let f = Fixture::new().await;
        f.authorize().await;
        let event = f
            .agent
            .record_with_print(observation(), jpeg(1))
            .await
            .unwrap();
        assert_ne!(event.fields.classification, Some(Classification::Alert));
        assert_eq!(event.fields.evidence_id, None);
        assert_eq!(event.fields.evidence_sha256, None);
        assert_eq!(f.agent.print_counts().await.unwrap().pending, 0);
        assert!(!f.agent.upload_print().await.unwrap());
        assert!(f.mock.control.lock().unwrap().evidences.is_empty());
    }

    #[tokio::test]
    async fn unavailable_service_keeps_the_print_and_waits_before_retrying() {
        let f = Fixture::new().await;
        f.authorize().await;
        f.agent.record_with_print(alert(), jpeg(2)).await.unwrap();
        f.mock.control.lock().unwrap().evidence_status = Some(503);
        assert!(f.agent.upload_print().await.is_err());
        // Antes do fim da espera, nem tenta.
        f.mock.control.lock().unwrap().evidence_status = None;
        assert!(!f.agent.upload_print().await.unwrap());
        assert_eq!(f.agent.print_counts().await.unwrap().pending, 1);
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert!(f.agent.upload_print().await.unwrap());
        assert_eq!(f.mock.control.lock().unwrap().evidences.len(), 1);
    }

    #[tokio::test]
    async fn retry_after_from_the_service_is_respected() {
        let f = Fixture::new().await;
        f.authorize().await;
        f.agent.record_with_print(alert(), jpeg(3)).await.unwrap();
        {
            let mut c = f.mock.control.lock().unwrap();
            c.evidence_status = Some(429);
            c.evidence_retry_after = Some(60);
        }
        assert!(f.agent.upload_print().await.is_err());
        f.mock.control.lock().unwrap().evidence_status = None;
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert!(!f.agent.upload_print().await.unwrap());
        assert_eq!(f.agent.print_counts().await.unwrap().pending, 1);
    }

    #[tokio::test]
    async fn definitive_refusal_drops_the_print_and_raises_an_alert() {
        let f = Fixture::new().await;
        f.authorize().await;
        let event = f.agent.record_with_print(alert(), jpeg(4)).await.unwrap();
        f.mock.control.lock().unwrap().evidence_status = Some(413);
        assert!(f.agent.upload_print().await.unwrap());
        let counts = f.agent.print_counts().await.unwrap();
        assert_eq!((counts.pending, counts.rejected), (0, 1));
        f.agent.flush().await.unwrap();
        let c = f.mock.control.lock().unwrap();
        let alert = c
            .accepted
            .iter()
            .find(|accepted| {
                accepted.fields.event_type.as_deref() == Some("client_tampering_detected")
            })
            .unwrap();
        let data = alert.fields.data.as_ref().unwrap();
        assert_eq!(data.get("reason"), Some(&json!("evidence_rejected")));
        assert_eq!(
            data.get("evidence_id"),
            Some(&json!(event.fields.evidence_id.unwrap()))
        );
        assert_eq!(data.get("status"), Some(&json!(413)));
    }

    #[tokio::test]
    async fn prints_expire_ten_minutes_after_the_deadline() {
        let f = Fixture::new().await;
        f.authorize().await;
        f.agent.record_with_print(alert(), jpeg(5)).await.unwrap();
        f.agent.record_with_print(alert(), jpeg(6)).await.unwrap();
        f.mock.control.lock().unwrap().evidence_status = Some(503);
        assert!(f.agent.upload_print().await.is_err());
        {
            let mut c = f.mock.control.lock().unwrap();
            c.evidence_status = None;
            c.session_status = SessionStatus::Finished;
            c.deadline = chrono::Utc::now() - chrono::Duration::minutes(11);
        }
        f.agent.heartbeat().await.unwrap();
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert!(f.agent.upload_print().await.unwrap());
        let counts = f.agent.print_counts().await.unwrap();
        assert_eq!((counts.pending, counts.expired), (0, 2));
        assert!(f.mock.control.lock().unwrap().evidences.is_empty());
    }

    #[tokio::test]
    async fn after_the_session_ends_pending_prints_still_go_within_the_grace_period() {
        let f = Fixture::new().await;
        f.authorize().await;
        f.agent.record_with_print(alert(), jpeg(8)).await.unwrap();
        f.mock.control.lock().unwrap().session_status = SessionStatus::Finished;
        f.agent.heartbeat().await.unwrap();
        assert_eq!(
            f.agent.view().await.unwrap().status,
            RuntimeStatus::Finished
        );
        assert!(f.agent.upload_print().await.unwrap());
        assert_eq!(f.agent.print_counts().await.unwrap().sent, 1);
    }

    #[tokio::test]
    async fn prints_survive_a_restart_of_the_client() {
        let mut f = Fixture::new().await;
        f.authorize().await;
        f.agent.record_with_print(alert(), jpeg(9)).await.unwrap();
        f.agent = Agent::open(Api::new(&f.url).unwrap(), &f.directory.join("unused")).unwrap();
        f.agent = Agent::open(Api::new(&f.url).unwrap(), &f.directory).unwrap();
        f.agent
            .set_token(
                "synthetic-owner",
                Secret::new("synthetic-access-token".into()),
                SystemTime::now() + Duration::from_secs(3600),
            )
            .unwrap();
        assert_eq!(f.agent.print_counts().await.unwrap().pending, 1);
        f.agent.heartbeat().await.unwrap();
        assert!(f.agent.upload_print().await.unwrap());
        assert_eq!(f.mock.control.lock().unwrap().evidences.len(), 1);
    }
}
