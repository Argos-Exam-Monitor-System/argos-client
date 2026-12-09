use super::store::{NewPrint, PrintState};
use super::{Api, ApiError, Context, Queue, QueueError, Secret};
use argos_common::{Classification, *};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};
use tokio::sync::{Mutex as AsyncMutex, Notify};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    #[error(transparent)]
    Api(#[from] ApiError),
    #[error(transparent)]
    Queue(#[from] QueueError),
    #[error("é necessário entrar novamente")]
    Login,
    #[error("monitoramento não autorizado ou prazo atingido")]
    Unauthorized,
    #[error("evento ou resposta de credenciais inválido")]
    Invalid,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeStatus {
    Waiting,
    Monitoring,
    Finished,
    Rejected,
    Replaced,
    Unavailable,
}
#[derive(Debug, Clone)]
pub struct AgentView {
    pub status: RuntimeStatus,
    pub connection_id: Option<Uuid>,
    pub participation_id: Option<Uuid>,
    pub deadline: Option<DateTime<Utc>>,
    pub pending: i64,
    pub blacklist_version: i32,
    pub login_required: bool,
    pub issue: Option<&'static str>,
    /// Contexto de uma participação já encerrada, restaurado do disco nesta execução:
    /// serve para enviar pendências, não para conduzir a interface.
    pub stale: bool,
    /// Prints da conexão que ainda aguardam envio.
    pub pending_prints: i64,
}
/// O que os modos de coleta consultam antes de cada leitura da máquina.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Monitoring {
    pub connection_id: Uuid,
    pub blacklist_version: i32,
}
impl RuntimeStatus {
    /// Estados que só mudam com um novo pedido de ingresso.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Finished | Self::Rejected | Self::Replaced)
    }
}
#[derive(Clone)]
struct Auth {
    owner: String,
    token: Secret,
    expires: SystemTime,
    generation: Uuid,
}
/// O instante medido pela API fica entre envio e recebimento da RPC.
/// Limite inferior data o evento; limite superior encerra a autorização.
#[derive(Clone, Copy)]
struct ClockBounds {
    server: DateTime<Utc>,
    sent: Instant,
    received: Instant,
}
impl ClockBounds {
    fn advance(&self, anchor: Instant) -> Option<DateTime<Utc>> {
        chrono::Duration::from_std(anchor.elapsed())
            .ok()
            .and_then(|delta| self.server.checked_add_signed(delta))
    }
    fn earliest(&self) -> Option<DateTime<Utc>> {
        self.advance(self.received)
    }
    fn latest(&self) -> Option<DateTime<Utc>> {
        self.advance(self.sent)
    }
}
struct State {
    queue: Queue,
    owner: Option<String>,
    context: Option<Context>,
    signer: Option<EventSigner>,
    previous: String,
    proof: Option<Secret>,
    clock: Option<ClockBounds>,
    authorized: bool,
    status: RuntimeStatus,
    blacklist: Option<VerifiedBlacklist>,
    keys: Jwks,
    key_fetched: Option<Instant>,
    key_attempt: Option<Instant>,
    key_last_attempt_ok: bool,
    rejected: Option<String>,
    recovered_missing: bool,
    issue: Option<&'static str>,
    failures: u32,
    next_send: Option<Instant>,
    send_blocked: bool,
    stale: bool,
    /// Envio de prints (SPEC-013, 7.4): espera depois de falha temporária e o token
    /// que o serviço recusou com `401`, guardado só como hash.
    print_failures: u32,
    next_print: Option<Instant>,
    refused_proof: Option<String>,
}
/// Depois do horário-limite, o token da prova ainda vale por 10 min, só para
/// prints pendentes (`014-Q-08`, `PT-PD-02`).
const PRINT_GRACE: chrono::Duration = chrono::Duration::minutes(10);
/// Respostas do Serviço de Evidências que recusam o print em definitivo
/// (SPEC-013, P-04 e P-10).
const PRINT_REFUSALS: [u16; 6] = [400, 403, 409, 413, 415, 422];
impl State {
    fn sync_owner(&mut self, auth: &Auth, api: &Api) -> Result<(), AgentError> {
        if self.owner.as_deref() != Some(&auth.owner) {
            self.context = self.queue.restore(&auth.owner, api.origin())?;
            self.owner = Some(auth.owner.clone());
            self.signer = None;
            self.proof = None;
            self.clock = None;
            self.authorized = false;
            self.blacklist = None;
            // Fim já confirmado pela API numa execução anterior: não volta a aguardar.
            self.stale = self.context.as_ref().is_some_and(|ctx| ctx.ended);
            self.status = if self.stale {
                RuntimeStatus::Finished
            } else {
                RuntimeStatus::Waiting
            };
            self.recovered_missing = false;
            self.rejected = None;
            self.send_blocked = false;
            self.previous = GENESIS_HMAC.into();
            self.issue = None;
        }
        Ok(())
    }
    fn now(&self) -> Option<DateTime<Utc>> {
        self.clock.and_then(|clock| clock.earliest())
    }
    fn allowed(&self) -> bool {
        self.authorized
            && self.context.as_ref().is_some_and(|ctx| {
                !ctx.ended
                    && ctx
                        .deadline
                        .zip(self.clock.and_then(|clock| clock.latest()))
                        .is_some_and(|(deadline, now)| now < deadline)
            })
    }
    /// Grava o evento e, se ele for alerta, o print junto, na mesma transação. O
    /// print nunca derruba o evento: se a gravação com ele falhar, o evento é gravado
    /// sem ele (SPEC-013, 7.3).
    fn record(
        &mut self,
        mut observation: Observation,
        print: Option<&[u8]>,
    ) -> Result<ClientEvent, AgentError> {
        if !self.allowed() {
            return Err(AgentError::Unauthorized);
        }
        if !observation.is_valid() {
            return Err(AgentError::Invalid);
        }
        let print = print.filter(|_| {
            observation.evidence_id.is_none()
                && argos_rules::classify_event(
                    &observation.event_type,
                    &observation.data,
                    self.blacklist.as_ref(),
                )
                .0 == Classification::Alert
        });
        let Some(jpeg) = print else {
            return self.append(observation, None);
        };
        let id = Uuid::new_v4();
        let sha256 = hex::encode(Sha256::digest(jpeg));
        let plain = observation.clone();
        observation.evidence_id = Some(id);
        observation.evidence_sha256 = Some(sha256.clone());
        let stored = NewPrint {
            id,
            sha256: &sha256,
            jpeg,
        };
        match self.append(observation, Some(stored)) {
            Ok(event) => Ok(event),
            Err(AgentError::Queue(_)) => {
                eprintln!("ARGOS: não foi possível guardar o print; o evento segue sem ele.");
                self.append(plain, None)
            }
            Err(error) => Err(error),
        }
    }
    fn append(
        &mut self,
        observation: Observation,
        print: Option<NewPrint<'_>>,
    ) -> Result<ClientEvent, AgentError> {
        let with_print = print.is_some();
        let context = self.context.as_ref().ok_or(AgentError::Unauthorized)?;
        let connection = context.connection_id;
        let now = self.now().ok_or(AgentError::Unauthorized)?;
        // PostgreSQL preserva microssegundos. Evitar arredondamento para o segundo
        // seguinte depois de assinar um instante com precisão de nanossegundos.
        let now = DateTime::<Utc>::from_timestamp_micros(now.timestamp_micros())
            .ok_or(AgentError::Invalid)?;
        let (classification, item) = argos_rules::classify_event(
            &observation.event_type,
            &observation.data,
            self.blacklist.as_ref(),
        );
        if observation.evidence_id.is_some() && classification != Classification::Alert {
            return Err(AgentError::Invalid);
        }
        let version = self
            .blacklist
            .as_ref()
            .map_or(0, VerifiedBlacklist::version);
        let signer = &self.signer;
        let previous = &self.previous;
        let outcome = self.queue.append(connection, print, |sequence| {
            let fields = EventHmacInput {
                id: Some(Uuid::new_v4()),
                connection_id: Some(connection),
                sequence: Some(sequence),
                occurred_at: Some(now.fixed_offset()),
                event_type: Some(observation.event_type),
                classification: Some(classification),
                blacklist_item: item,
                blacklist_version: Some(version),
                data: Some(observation.data),
                evidence_id: observation.evidence_id,
                evidence_sha256: observation.evidence_sha256,
            };
            let hmac = signer
                .as_ref()
                .map(|signer| signer.sign(previous, &fields))
                .transpose()
                .map_err(|_| QueueError::Inconsistent)?;
            Ok(ClientEvent { fields, hmac })
        });
        let event = match outcome {
            Ok((event, discarded)) => {
                if discarded > 0 {
                    eprintln!(
                        "ARGOS: {discarded} print(s) antigo(s) descartado(s) por falta de espaço."
                    );
                }
                event
            }
            // A tentativa com o print falhou: quem chamou tenta de novo sem ele, antes de
            // dar a fila por indisponível.
            Err(error) if with_print => return Err(error.into()),
            Err(error) => {
                self.authorized = false;
                self.status = RuntimeStatus::Unavailable;
                self.issue = Some(
                    "Não foi possível preservar novos eventos. Verifique o armazenamento do cliente.",
                );
                return Err(error.into());
            }
        };
        if let Some(hash) = &event.hmac {
            self.previous = hash.clone();
        }
        Ok(event)
    }
}

pub struct Agent {
    api: Api,
    auth: Mutex<Option<Auth>>,
    state: AsyncMutex<State>,
    heartbeat_lock: AsyncMutex<()>,
    flush_lock: AsyncMutex<()>,
    print_lock: AsyncMutex<()>,
    wake: Notify,
}
impl Agent {
    /// O diretório é explícito. O instalador/ACL de produção pertencem à T32.
    pub fn open(api: Api, directory: &Path) -> Result<Arc<Self>, AgentError> {
        let queue = Queue::open(directory)?;
        Ok(Arc::new(Self {
            api,
            auth: Mutex::new(None),
            state: AsyncMutex::new(State {
                queue,
                owner: None,
                context: None,
                signer: None,
                previous: GENESIS_HMAC.into(),
                proof: None,
                clock: None,
                authorized: false,
                status: RuntimeStatus::Waiting,
                blacklist: None,
                keys: Jwks::default(),
                key_fetched: None,
                key_attempt: None,
                key_last_attempt_ok: false,
                rejected: None,
                recovered_missing: false,
                issue: None,
                failures: 0,
                next_send: Some(Instant::now()),
                send_blocked: false,
                stale: false,
                print_failures: 0,
                next_print: None,
                refused_proof: None,
            }),
            heartbeat_lock: AsyncMutex::new(()),
            flush_lock: AsyncMutex::new(()),
            print_lock: AsyncMutex::new(()),
            wake: Notify::new(),
        }))
    }
    pub fn set_token(
        &self,
        owner: &str,
        token: Secret,
        expires: SystemTime,
    ) -> Result<(), AgentError> {
        if owner.is_empty() || token.expose().is_empty() {
            return Err(AgentError::Login);
        }
        *self.auth.lock().map_err(|_| AgentError::Login)? = Some(Auth {
            owner: owner.into(),
            token,
            expires,
            generation: Uuid::new_v4(),
        });
        self.wake.notify_one();
        Ok(())
    }
    fn auth(&self) -> Result<Auth, AgentError> {
        self.auth
            .lock()
            .map_err(|_| AgentError::Login)?
            .clone()
            .ok_or(AgentError::Login)
    }
    fn online_auth(&self) -> Result<Auth, AgentError> {
        let auth = self.auth()?;
        if auth.expires <= SystemTime::now() {
            Err(AgentError::Login)
        } else {
            Ok(auth)
        }
    }
    pub async fn enroll(
        &self,
        input: &EnrollmentRequest,
    ) -> Result<EnrollmentResponse, AgentError> {
        let owner = self.online_auth()?.owner;
        self.enroll_for(input, &owner).await
    }
    pub fn owner_key(&self) -> Result<String, AgentError> {
        Ok(self.auth()?.owner)
    }
    fn invalidate_login(&self, attempt: &Auth) {
        if let Ok(mut current) = self.auth.lock()
            && let Some(current) = current.as_mut()
            && current.generation == attempt.generation
        {
            current.expires = SystemTime::UNIX_EPOCH;
        }
    }
    pub async fn enroll_for(
        &self,
        input: &EnrollmentRequest,
        expected_owner: &str,
    ) -> Result<EnrollmentResponse, AgentError> {
        let auth = self.online_auth()?;
        if auth.owner != expected_owner {
            return Err(AgentError::Login);
        }
        let _control = self.heartbeat_lock.lock().await;
        let response = self
            .api
            .enroll(&auth.token, input)
            .await
            .inspect_err(|error| {
                if error.status == 401 {
                    self.invalidate_login(&auth);
                }
            })?;
        if self.auth()?.owner != auth.owner {
            return Err(AgentError::Login);
        }
        let mut state = self.state.lock().await;
        state.sync_owner(&auth, &self.api)?;
        let context = state
            .queue
            .enroll(&auth.owner, self.api.origin(), &response)?;
        state.context = Some(context);
        state.authorized = false;
        state.status = RuntimeStatus::Waiting;
        state.signer = None;
        state.proof = None;
        state.blacklist = None;
        state.clock = None;
        state.recovered_missing = false;
        state.send_blocked = false;
        state.stale = false;
        state.rejected = None;
        state.issue = None;
        drop(state);
        self.wake.notify_one();
        Ok(response)
    }
    pub async fn view(&self) -> Result<AgentView, AgentError> {
        let auth = self.auth()?;
        let mut state = self.state.lock().await;
        state.sync_owner(&auth, &self.api)?;
        if state.authorized && !state.allowed() {
            state.authorized = false;
            state.status = RuntimeStatus::Finished;
        }
        let ctx = state.context.as_ref();
        let pending = ctx
            .map(|c| state.queue.counts(c.connection_id).map(|(_, n)| n))
            .transpose()?
            .unwrap_or(0);
        let pending_prints = ctx
            .map(|c| state.queue.print_counts(c.connection_id).map(|n| n[0]))
            .transpose()?
            .unwrap_or(0);
        Ok(AgentView {
            status: state.status,
            connection_id: ctx.map(|c| c.connection_id),
            participation_id: ctx.map(|c| c.participation_id),
            deadline: ctx.and_then(|c| c.deadline),
            pending,
            blacklist_version: state
                .blacklist
                .as_ref()
                .map_or(0, VerifiedBlacklist::version),
            login_required: auth.expires <= SystemTime::now(),
            issue: state.issue,
            stale: state.stale,
            pending_prints,
        })
    }
    /// Conexão e versão da blacklist enquanto o monitoramento está autorizado.
    /// `None` fora dele: nesse caso os modos de coleta não leem a máquina.
    pub async fn monitoring(&self) -> Option<Monitoring> {
        let auth = self.auth().ok()?;
        let mut state = self.state.lock().await;
        state.sync_owner(&auth, &self.api).ok()?;
        if !state.allowed() {
            return None;
        }
        Some(Monitoring {
            connection_id: state.context.as_ref()?.connection_id,
            blacklist_version: state
                .blacklist
                .as_ref()
                .map_or(0, VerifiedBlacklist::version),
        })
    }
    /// Cópia da blacklist conferida em vigor. Os modos de coleta usam para juntar
    /// os processos de um mesmo item; a classificação gravada é a do `record`.
    pub async fn blacklist(&self) -> Option<VerifiedBlacklist> {
        self.state.lock().await.blacklist.clone()
    }
    /// Retorna somente depois do commit local. O produtor mantém a observação se houver erro.
    pub async fn record(&self, observation: Observation) -> Result<ClientEvent, AgentError> {
        self.record_with_print(observation, None).await
    }
    /// Como `record`, com o JPEG do print que o alerta pediu. O print só entra se o
    /// evento for alerta na hora de gravar (SPEC-013, P-11).
    pub async fn record_with_print(
        &self,
        observation: Observation,
        print: Option<&[u8]>,
    ) -> Result<ClientEvent, AgentError> {
        let auth = self.auth()?;
        let mut state = self.state.lock().await;
        state.sync_owner(&auth, &self.api)?;
        let event = state.record(observation, print)?;
        let immediate = event.fields.blacklist_item.is_some();
        drop(state);
        if immediate {
            self.wake.notify_one();
        }
        Ok(event)
    }
    /// Atualiza as chaves públicas fora da trava de estado: a rede não segura a interface.
    async fn refresh_keys(&self, kid: &str) {
        {
            let mut state = self.state.lock().await;
            let has_key = state.keys.keys.iter().any(|key| key.kid == kid);
            let stale = state
                .key_fetched
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(300));
            let throttled = state
                .key_attempt
                .is_some_and(|at| at.elapsed() < Duration::from_secs(5));
            if (has_key && !stale) || throttled {
                return;
            }
            state.key_attempt = Some(Instant::now());
            state.key_last_attempt_ok = false;
        }
        if let Ok(keys) = self.api.jwks().await {
            let mut state = self.state.lock().await;
            state.keys = keys;
            state.key_fetched = Some(Instant::now());
            state.key_last_attempt_ok = true;
        }
    }
    pub async fn heartbeat(&self) -> Result<(), AgentError> {
        let _control = self.heartbeat_lock.lock().await;
        let auth = self.online_auth()?;
        let (context, request) = {
            let mut state = self.state.lock().await;
            state.sync_owner(&auth, &self.api)?;
            let Some(context) = state.context.clone() else {
                return Ok(());
            };
            // Fim declarado pela API ou conexão substituída: só um novo ingresso muda isso.
            if context.ended {
                return Ok(());
            }
            let request = HeartbeatRequest {
                last_sequence: state.queue.last_sequence(context.connection_id)?,
                blacklist_version: state
                    .blacklist
                    .as_ref()
                    .map_or(0, VerifiedBlacklist::version),
                has_credentials: state.signer.is_some() && state.proof.is_some(),
            };
            (context, request)
        };
        // A chamada e a busca de chaves correm sem a trava de estado, para não parar a
        // interface nem a gravação de eventos. Sem credenciais não há autorização, logo
        // nenhum evento é numerado até a chave chegar; a conferência de `last_sequence`
        // na entrega da chave garante a fronteira do período mesmo assim.
        let sent = Instant::now();
        let result = self
            .api
            .heartbeat(&auth.token, context.connection_id, &request)
            .await;
        let received = Instant::now();
        if let Ok(response) = &result
            && let Some(candidate) = &response.blacklist
        {
            self.refresh_keys(&candidate.kid).await;
        }
        let mut state = self.state.lock().await;
        let unchanged = self.auth()?.owner == auth.owner
            && state.owner.as_deref() == Some(auth.owner.as_str())
            && state
                .context
                .as_ref()
                .is_some_and(|ctx| ctx.connection_id == context.connection_id);
        if !unchanged {
            // Outro login ou outro ingresso durante a chamada: a resposta não vale mais.
            return Err(AgentError::Login);
        }
        let response = match result {
            Ok(response) => response,
            Err(error) => {
                if error.status == 401 {
                    self.invalidate_login(&auth);
                }
                if matches!(error.status, 403 | 404 | 409) {
                    state.authorized = false;
                    state.status = if error.status == 409 {
                        RuntimeStatus::Replaced
                    } else {
                        RuntimeStatus::Unavailable
                    };
                }
                if error.status == 409 {
                    // A substituição é definitiva: registrar para não consultar de novo.
                    if let Some(ctx) = state.context.as_mut() {
                        ctx.ended = true;
                    }
                    if let Some(ctx) = state.context.as_ref() {
                        state.queue.save_context(ctx)?;
                    }
                }
                state.issue =
                    Some("Não foi possível atualizar a presença. As pendências foram preservadas.");
                return Err(error.into());
            }
        };
        // Datar eventos sem projetá-los no futuro; parar pelo limite mais conservador.
        state.clock = Some(ClockBounds {
            server: response.server_time,
            sent,
            received,
        });
        if let Some(ctx) = state.context.as_mut() {
            ctx.deadline = Some(response.deadline);
        }
        let authorized = response.session_status == SessionStatus::InProgress
            && response.participation_status == ParticipationStatus::Approved
            && response.deadline > response.server_time;
        if !authorized {
            state.authorized = false;
            state.signer = None;
            let expired = response.deadline <= response.server_time;
            state.status = match response.participation_status {
                ParticipationStatus::Rejected => RuntimeStatus::Rejected,
                ParticipationStatus::Ended => RuntimeStatus::Finished,
                _ if response.session_status == SessionStatus::Finished || expired => {
                    RuntimeStatus::Finished
                }
                _ => RuntimeStatus::Waiting,
            };
            // Só o fim declarado pela API é definitivo. Prazo vencido com a sessão ainda em
            // andamento pode ser estendido pelo professor: continuar consultando.
            let over = response.session_status == SessionStatus::Finished
                || matches!(
                    response.participation_status,
                    ParticipationStatus::Rejected | ParticipationStatus::Ended
                );
            if over && let Some(ctx) = state.context.as_mut() {
                ctx.ended = true;
            }
            if let Some(ctx) = state.context.as_ref() {
                state.queue.save_context(ctx)?;
            }
            return Ok(());
        }
        let proof = response
            .proof_token
            .filter(|s| !s.is_empty() && s.len() < 64 * 1024)
            .ok_or(AgentError::Invalid)?;
        if !request.has_credentials {
            // A chave nova vale a partir de `last_sequence + 1` do pedido (014-Q-12).
            if state.queue.last_sequence(context.connection_id)? != request.last_sequence {
                return Err(AgentError::Invalid);
            }
            let key = response.hmac_key.ok_or(AgentError::Invalid)?;
            if STANDARD
                .decode(&key)
                .map_err(|_| AgentError::Invalid)?
                .len()
                != 32
            {
                return Err(AgentError::Invalid);
            }
            state.signer = Some(EventSigner::from_base64(&key).map_err(|_| AgentError::Invalid)?);
            state.previous = GENESIS_HMAC.into();
        } else if response.hmac_key.is_some() {
            state.authorized = false;
            state.signer = None;
            return Err(AgentError::Invalid);
        }
        state.proof = Some(Secret::new(proof));
        let was_authorized = state.authorized;
        state.authorized = true;
        state.status = RuntimeStatus::Monitoring;
        state.issue = None;
        if let Some(candidate) = response.blacklist {
            let keys_fresh = state
                .key_fetched
                .is_some_and(|at| at.elapsed() < Duration::from_secs(300));
            if !keys_fresh {
                state.issue = Some("Chave pública indisponível; mantida a última lista válida.");
            } else {
                if state.blacklist.is_none()
                    && let Some(saved) = state
                        .context
                        .as_ref()
                        .and_then(|ctx| ctx.blacklist.as_ref())
                    && let Ok(list) =
                        VerifiedBlacklist::verify(saved, saved.version, &state.keys, None)
                {
                    state.blacklist = Some(list);
                }
                match VerifiedBlacklist::verify(
                    &candidate,
                    response.blacklist_version,
                    &state.keys,
                    state.blacklist.as_ref(),
                ) {
                    Ok(list) => {
                        if let Some(ctx) = state.context.as_mut() {
                            ctx.blacklist = Some(candidate);
                        }
                        state.blacklist = Some(list);
                        state.rejected = None;
                    }
                    Err(BlacklistError::UnknownKey) if !state.key_last_attempt_ok => {
                        state.issue =
                            Some("Chave pública indisponível; mantida a última lista válida.");
                    }
                    Err(_) => {
                        state.issue = Some("Blacklist recusada; mantida a última lista válida.");
                        let fingerprint = hex::encode(Sha256::digest(
                            serde_json::to_vec(&candidate).map_err(|_| AgentError::Invalid)?,
                        ));
                        if state.rejected.as_ref() != Some(&fingerprint) {
                            state.record(
                                Observation::new(
                                    "client_tampering_detected",
                                    object(json!({"reason":"blacklist_signature_invalid"}))?,
                                ),
                                None,
                            )?;
                            state.rejected = Some(fingerprint);
                        }
                    }
                }
            }
        }
        if !was_authorized {
            state.record(
                Observation::new("monitoring_started", serde_json::Map::new()),
                None,
            )?;
        }
        if !state.recovered_missing {
            if state.queue.missing_rows(context.connection_id)? {
                state.record(
                    Observation::new(
                        "client_tampering_detected",
                        object(json!({"reason":"queue_records_missing"}))?,
                    ),
                    None,
                )?;
            }
            state.recovered_missing = true;
        }
        if let Some(ctx) = state.context.as_ref() {
            state.queue.save_context(ctx)?;
        }
        Ok(())
    }
    pub async fn flush(&self) -> Result<usize, AgentError> {
        let _flight = self.flush_lock.lock().await;
        let auth = self.online_auth()?;
        let (connection, batch) = {
            let mut state = self.state.lock().await;
            state.sync_owner(&auth, &self.api)?;
            if state.next_send.is_none_or(|at| Instant::now() < at) {
                return Ok(0);
            }
            let own = state.context.as_ref().map(|ctx| ctx.connection_id);
            let mut target = None;
            if let Some(id) = own
                && !state.send_blocked
            {
                let batch = state.queue.pending(id)?;
                if !batch.is_empty() {
                    target = Some((id, batch));
                }
            }
            // Sem nada da conexão atual: esvaziar o que ficou de uma conexão anterior.
            if target.is_none()
                && let Some(id) = state.queue.backlog(&auth.owner, self.api.origin(), own)?
            {
                target = Some((id, state.queue.pending(id)?));
            }
            match target {
                Some((id, batch)) if !batch.is_empty() => (id, batch),
                _ => return Ok(0),
            }
        };
        let result = self.api.send_events(&auth.token, connection, &batch).await;
        let mut state = self.state.lock().await;
        // O resultado só mexe no estado visível se ainda for da conexão atual deste dono.
        let context = state
            .context
            .as_ref()
            .filter(|ctx| ctx.connection_id == connection)
            .filter(|_| state.owner.as_deref() == Some(auth.owner.as_str()));
        let current = context.is_some();
        let ended = context.is_some_and(|ctx| ctx.ended);
        let error = match result {
            Ok(()) => {
                state.queue.confirm(connection, &batch)?;
                state.failures = 0;
                state.next_send = Some(Instant::now());
                if current {
                    state.issue = None;
                }
                return Ok(batch.len());
            }
            Err(error) => error,
        };
        if error.status == 401 {
            self.invalidate_login(&auth);
        }
        // 422 com índices: a API recusou em definitivo só esses eventos (ocorridos fora do
        // período, RNF-24). Separá-los e seguir com os demais, sem travar a fila.
        let refused: Vec<ClientEvent> = error
            .rejected
            .iter()
            .filter_map(|index| batch.get(*index).cloned())
            .collect();
        if error.status == 422 && !refused.is_empty() && refused.len() == error.rejected.len() {
            state.queue.reject(connection, &refused)?;
            state.failures = 0;
            state.next_send = Some(Instant::now());
            if current {
                state.issue = Some(
                    "A API recusou eventos ocorridos fora do período da sessão. Eles ficaram preservados neste computador.",
                );
            }
            self.wake.notify_one();
            return Err(error.into());
        }
        state.failures = state.failures.saturating_add(1);
        state.next_send =
            Instant::now().checked_add(error.retry_after.max(backoff(state.failures)));
        let malformed = matches!(error.status, 400 | 422);
        let refused_source = matches!(error.status, 403 | 404 | 409);
        if current {
            if malformed {
                state.send_blocked = true;
            }
            if refused_source {
                state.authorized = false;
                // Não rebaixar um estado final (por exemplo, "substituído") para "indisponível".
                if !state.status.is_terminal() {
                    state.status = RuntimeStatus::Unavailable;
                }
                // Conexão já encerrada que a API não aceita mais: parar de tentar.
                if ended {
                    state.queue.set_undeliverable(connection)?;
                }
            }
            state.issue = Some("Envio pendente. Os eventos foram preservados para sincronização.");
        } else if malformed || refused_source {
            // Conexão anterior recusada em definitivo: preservar e não insistir.
            state.queue.set_undeliverable(connection)?;
        }
        Err(error.into())
    }
    /// Envia um print ao Serviço de Evidências (SPEC-013, 7.4). Devolve `true` quando
    /// um print foi recebido pelo serviço.
    pub async fn flush_prints(&self) -> Result<bool, AgentError> {
        let _flight = self.print_lock.lock().await;
        // O token do Keycloak não entra aqui: o envio usa o token da prova, que segue
        // valendo mesmo com o login vencido (`PT-PD-14`).
        let auth = self.auth()?;
        let (print, proof) = {
            let mut state = self.state.lock().await;
            state.sync_owner(&auth, &self.api)?;
            let Some(context) = state.context.clone() else {
                return Ok(false);
            };
            state.queue.close_unsendable_prints(context.connection_id)?;
            let window_over = context
                .deadline
                .and_then(|deadline| deadline.checked_add_signed(PRINT_GRACE))
                .zip(state.clock.and_then(|clock| clock.earliest()))
                .is_some_and(|(limit, now)| now >= limit);
            // Fim já registrado e nenhum token nesta execução: a API não entrega outro
            // depois do fim, então nada mais sai (L-01).
            let orphaned = context.ended && state.proof.is_none();
            if window_over || orphaned {
                state.queue.expire_prints(context.connection_id)?;
                return Ok(false);
            }
            if state.next_print.is_some_and(|at| Instant::now() < at) {
                return Ok(false);
            }
            let Some(proof) = state.proof.clone() else {
                return Ok(false);
            };
            if state.refused_proof.as_deref() == Some(fingerprint(&proof).as_str()) {
                return Ok(false);
            }
            let Some(print) = state.queue.next_print(context.connection_id)? else {
                return Ok(false);
            };
            (print, proof)
        };
        let result = self
            .api
            .upload_print(&proof, print.id, &print.sha256, print.jpeg)
            .await;
        let mut state = self.state.lock().await;
        let error = match result {
            Ok(_) => {
                state.queue.settle_print(print.id, PrintState::Received)?;
                state.print_failures = 0;
                state.next_print = None;
                return Ok(true);
            }
            Err(error) => error,
        };
        if error.status == 401 {
            // Espera o heartbeat trazer outro token; este não é usado de novo.
            state.refused_proof = Some(fingerprint(&proof));
        } else if PRINT_REFUSALS.contains(&error.status) {
            state.queue.settle_print(print.id, PrintState::Refused)?;
            eprintln!(
                "ARGOS: o Serviço de Evidências recusou um print (HTTP {}).",
                error.status
            );
            if state.allowed() {
                let data = object(json!({
                    "reason": "evidence_refused",
                    "evidence_id": print.id,
                    "status": error.status,
                }))?;
                state.record(Observation::new("client_tampering_detected", data), None)?;
                drop(state);
                self.wake.notify_one();
            }
        } else {
            state.print_failures = state.print_failures.saturating_add(1);
            let delay = backoff(state.print_failures).max(error.retry_after);
            state.next_print = Instant::now().checked_add(delay);
        }
        Ok(false)
    }
    pub async fn run_heartbeats(self: Arc<Self>) {
        loop {
            let started = Instant::now();
            let _ = self.heartbeat().await;
            let jitter = 3_000 + (u128::from_le_bytes(*Uuid::new_v4().as_bytes()) % 2_001) as u64;
            tokio::time::sleep_until(tokio::time::Instant::from_std(
                started + Duration::from_millis(jitter),
            ))
            .await;
        }
    }
    pub async fn run_sender(self: Arc<Self>) {
        loop {
            // Os eventos vão primeiro; o print sai na volta em que não houve evento.
            if self.flush().await.unwrap_or(0) == 0 {
                let _ = self.flush_prints().await;
            }
            tokio::select! {_ = self.wake.notified()=>{},_ = tokio::time::sleep(Duration::from_secs(2))=>{}}
        }
    }
}
/// Espera crescente com sorteio, até 30 s, depois da falha número `failures`.
fn backoff(failures: u32) -> Duration {
    let cap = 1u64
        .checked_shl(failures.clamp(1, 6) - 1)
        .unwrap_or(30)
        .min(30);
    Duration::from_millis(
        250 + (u128::from_le_bytes(*Uuid::new_v4().as_bytes()) % (u128::from(cap) * 1000 - 249))
            as u64,
    )
}
/// Hash do token, para lembrar qual foi recusado sem guardar o token.
fn fingerprint(token: &Secret) -> String {
    hex::encode(Sha256::digest(token.expose().as_bytes()))
}
fn object(value: Value) -> Result<serde_json::Map<String, Value>, AgentError> {
    value.as_object().cloned().ok_or(AgentError::Invalid)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rpc_uncertainty_uses_different_bounds_for_occurrence_and_deadline() {
        let received = Instant::now();
        let clock = ClockBounds {
            server: DateTime::from_timestamp(1_800_000_000, 0).unwrap(),
            sent: received.checked_sub(Duration::from_secs(2)).unwrap(),
            received,
        };
        let occurrence = clock.earliest().unwrap();
        let deadline_now = clock.latest().unwrap();
        assert!(deadline_now - occurrence >= chrono::Duration::milliseconds(1900));
        let deadline = clock.server + chrono::Duration::seconds(1);
        assert!(occurrence < deadline);
        assert!(deadline_now > deadline);
    }
}
