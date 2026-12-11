use argos_common::{ClientEvent, EnrollmentResponse, EventHmacInput, Jwks, SignedBlacklist};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, OpenOptions},
    path::Path,
    time::Duration,
};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum QueueError {
    #[error("fila indisponível ou usada por outra instância")]
    Unavailable,
    #[error("fila inconsistente; os arquivos foram preservados")]
    Inconsistent,
}
impl From<rusqlite::Error> for QueueError {
    fn from(_: rusqlite::Error) -> Self {
        Self::Unavailable
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Context {
    pub owner: String,
    pub api_origin: String,
    pub participation_id: Uuid,
    pub connection_id: Uuid,
    pub deadline: Option<DateTime<Utc>>,
    pub blacklist: Option<SignedBlacklist>,
    pub ended: bool,
    /// Horário da API no último heartbeat aceito (SPEC-015, P-04).
    #[serde(default)]
    pub server_time: Option<DateTime<Utc>>,
    /// A coleta estava autorizada nesse heartbeat.
    #[serde(default)]
    pub authorized: bool,
    /// Usuário do Windows do pedido de ingresso: só ele retoma a coleta sem rede.
    #[serde(default)]
    pub windows_user: Option<String>,
    /// Chaves públicas que conferiram a blacklist gravada, para conferi-la de novo
    /// numa retomada sem rede. São públicas, como a própria blacklist.
    #[serde(default)]
    pub keys: Option<Jwks>,
}

/// Tolerância do relógio do computador na retomada sem rede (SPEC-015, 7.1).
const OFFLINE_CLOCK_TOLERANCE: chrono::Duration = chrono::Duration::seconds(5);

impl Context {
    /// A coleta pode voltar sem rede, com o relógio do computador em `now` (SPEC-015,
    /// 7.1): conexão não encerrada, coleta autorizada no último heartbeat, relógio
    /// não atrás do último horário da API (com 5 s de tolerância) e antes do
    /// horário-limite gravado.
    pub fn resumable_at(&self, now: DateTime<Utc>) -> bool {
        let (Some(server), Some(deadline)) = (self.server_time, self.deadline) else {
            return false;
        };
        !self.ended
            && self.authorized
            && server
                .checked_sub_signed(OFFLINE_CLOCK_TOLERANCE)
                .is_some_and(|earliest| now >= earliest)
            && now < deadline
    }
}

/// Valores de `events.confirmed`: 0 aguarda envio.
const CONFIRMED: i64 = 1;
const REJECTED: i64 = 2;

/// Espaço máximo das imagens guardadas na fila de prints (SPEC-013, P-05).
pub const PRINTS_LIMIT: i64 = 500 * 1000 * 1000;

/// Situação de um print na fila (`evidences.state`, SPEC-013, 7.3). Só o que aguarda
/// envio guarda a imagem; nos demais ela já foi apagada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintState {
    Waiting = 0,
    Received = 1,
    Refused = 2,
    Discarded = 3,
    Expired = 4,
}

/// Print que entra na fila junto com o evento que o declara.
pub struct NewPrint<'a> {
    pub id: Uuid,
    pub sha256: &'a str,
    pub jpeg: &'a [u8],
}

/// Próximo print a enviar. Sem `Debug`: a imagem é a tela do aluno.
pub struct PendingPrint {
    pub id: Uuid,
    pub sha256: String,
    pub jpeg: Vec<u8>,
}

/// O lock protege também duas sessões Windows. Não se remove arquivo para obter lock.
pub struct Queue {
    db: Connection,
    _lock: File,
    /// Espaço das imagens guardadas; menor só nos testes.
    print_limit: i64,
}
impl Queue {
    pub fn open(directory: &Path) -> Result<Self, QueueError> {
        std::fs::create_dir_all(directory).map_err(|_| QueueError::Unavailable)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(directory.join("agent.lock"))
            .map_err(|_| QueueError::Unavailable)?;
        lock.try_lock().map_err(|_| QueueError::Unavailable)?;
        let db = Connection::open(directory.join("events.sqlite3"))?;
        db.busy_timeout(Duration::from_secs(2))?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;
            PRAGMA secure_delete=ON;
            CREATE TABLE IF NOT EXISTS stream_state (
                connection TEXT PRIMARY KEY, owner TEXT NOT NULL, api_origin TEXT NOT NULL,
                last_generated INTEGER NOT NULL CHECK(last_generated>=0), context TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS events (
                id TEXT PRIMARY KEY, connection TEXT NOT NULL REFERENCES stream_state(connection),
                sequence INTEGER NOT NULL, payload TEXT NOT NULL, confirmed INTEGER NOT NULL DEFAULT 0,
                UNIQUE(connection,sequence));
            CREATE INDEX IF NOT EXISTS pending_events ON events(connection,confirmed,sequence);
            CREATE TABLE IF NOT EXISTS evidences (
                id TEXT PRIMARY KEY, connection TEXT NOT NULL REFERENCES stream_state(connection),
                event_id TEXT NOT NULL UNIQUE REFERENCES events(id),
                sha256 TEXT NOT NULL, size INTEGER NOT NULL CHECK(size>0),
                image BLOB, state INTEGER NOT NULL DEFAULT 0 CHECK(state BETWEEN 0 AND 4),
                CHECK((state=0)=(image IS NOT NULL)));
            CREATE INDEX IF NOT EXISTS waiting_evidences ON evidences(connection,state);")?;
        let check: String = db.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        if check != "ok" {
            return Err(QueueError::Inconsistent);
        }
        // Fila criada antes desta coluna: acrescentar sem tocar nos dados existentes.
        let migrated = db
            .prepare("SELECT 1 FROM pragma_table_info('stream_state') WHERE name='undeliverable'")?
            .exists([])?;
        if !migrated {
            db.execute(
                "ALTER TABLE stream_state ADD COLUMN undeliverable INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        // Eventos apagados pela limpeza (RNF-27): contam na conferência de linhas faltando.
        let purged = db
            .prepare("SELECT 1 FROM pragma_table_info('stream_state') WHERE name='purged'")?
            .exists([])?;
        if !purged {
            db.execute(
                "ALTER TABLE stream_state ADD COLUMN purged INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        Ok(Self {
            db,
            _lock: lock,
            print_limit: PRINTS_LIMIT,
        })
    }
    /// Verificação somente leitura: trocar de conta não pode abandonar uma conexão
    /// aberta nem pendências de uma conexão anterior do mesmo dono.
    pub fn has_login_dependencies(&self, owner: &str, api: &str) -> Result<bool, QueueError> {
        let mut statement = self
            .db
            .prepare("SELECT context FROM stream_state WHERE owner=? AND api_origin=?")?;
        let rows = statement.query_map(params![owner, api], |row| row.get::<_, String>(0))?;
        for row in rows {
            let context: Context =
                serde_json::from_str(&row?).map_err(|_| QueueError::Inconsistent)?;
            if !context.ended
                || self.counts(context.connection_id)?.1 > 0
                || self.print_counts(context.connection_id)?[0] > 0
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn restore(&self, owner: &str, api: &str) -> Result<Option<Context>, QueueError> {
        let raw:Option<String>=self.db.query_row("SELECT context FROM stream_state WHERE owner=? AND api_origin=? ORDER BY rowid DESC LIMIT 1",params![owner,api],|r|r.get(0)).optional()?;
        raw.map(|s| serde_json::from_str(&s).map_err(|_| QueueError::Inconsistent))
            .transpose()
    }
    /// A conexão mais recente desta API para o usuário do Windows, se for dele: é a
    /// candidata à retomada sem rede, quando ainda não há login (SPEC-015, 7.1).
    pub fn latest_for_windows_user(
        &self,
        api: &str,
        windows_user: &str,
    ) -> Result<Option<Context>, QueueError> {
        let raw: Option<String> = self
            .db
            .query_row(
                "SELECT context FROM stream_state WHERE api_origin=? ORDER BY rowid DESC LIMIT 1",
                [api],
                |r| r.get(0),
            )
            .optional()?;
        let Some(raw) = raw else {
            return Ok(None);
        };
        let context: Context = serde_json::from_str(&raw).map_err(|_| QueueError::Inconsistent)?;
        Ok((context.windows_user.as_deref() == Some(windows_user)).then_some(context))
    }
    pub fn enroll(
        &mut self,
        owner: &str,
        api: &str,
        windows_user: &str,
        response: &EnrollmentResponse,
    ) -> Result<Context, QueueError> {
        // Ids repetidos preservam o contador e os dados anteriores da mesma conexão.
        let existing: Option<String> = self
            .db
            .query_row(
                "SELECT context FROM stream_state WHERE connection=? AND owner=? AND api_origin=?",
                params![response.connection_id.to_string(), owner, api],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(raw) = existing {
            let mut context: Context =
                serde_json::from_str(&raw).map_err(|_| QueueError::Inconsistent)?;
            // A API aceitou um novo pedido nesta conexão: ela volta a valer.
            context.ended = false;
            context.windows_user = Some(windows_user.into());
            self.save_context(&context)?;
            self.db.execute(
                "UPDATE stream_state SET undeliverable=0 WHERE connection=?",
                [context.connection_id.to_string()],
            )?;
            return Ok(context);
        }
        let context = Context {
            owner: owner.into(),
            api_origin: api.into(),
            participation_id: response.participation_id,
            connection_id: response.connection_id,
            deadline: None,
            blacklist: None,
            ended: false,
            server_time: None,
            authorized: false,
            windows_user: Some(windows_user.into()),
            keys: None,
        };
        self.db.execute("INSERT INTO stream_state(connection,owner,api_origin,last_generated,context) VALUES(?,?,?,0,?)",params![context.connection_id.to_string(),owner,api,serde_json::to_string(&context).map_err(|_|QueueError::Inconsistent)?])?;
        Ok(context)
    }
    pub fn save_context(&self, context: &Context) -> Result<(), QueueError> {
        let changed = self.db.execute(
            "UPDATE stream_state SET context=? WHERE connection=? AND owner=? AND api_origin=?",
            params![
                serde_json::to_string(context).map_err(|_| QueueError::Inconsistent)?,
                context.connection_id.to_string(),
                context.owner,
                context.api_origin
            ],
        )?;
        if changed != 1 {
            return Err(QueueError::Inconsistent);
        }
        Ok(())
    }
    pub fn last_sequence(&self, connection: Uuid) -> Result<i64, QueueError> {
        Ok(self.db.query_row(
            "SELECT last_generated FROM stream_state WHERE connection=?",
            [connection.to_string()],
            |r| r.get(0),
        )?)
    }
    /// Confere inclusive os confirmados: remoção do fim não redefine a próxima sequência.
    pub fn missing_rows(&self, connection: Uuid) -> Result<bool, QueueError> {
        let last = self.last_sequence(connection)?;
        let count: i64 = self.db.query_row(
            "SELECT (SELECT count(*) FROM events WHERE connection=?1)
                  + (SELECT purged FROM stream_state WHERE connection=?1)",
            [connection.to_string()],
            |r| r.get(0),
        )?;
        Ok(count != last)
    }
    /// Grava o evento e, quando houver, o print que ele declara, na mesma transação:
    /// entram os dois ou nenhum. Devolve o evento e quantos prints antigos foram
    /// descartados para caber o novo.
    pub fn append(
        &mut self,
        connection: Uuid,
        print: Option<NewPrint<'_>>,
        build: impl FnOnce(i64) -> Result<ClientEvent, QueueError>,
    ) -> Result<(ClientEvent, usize), QueueError> {
        let limit = self.print_limit;
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let last: i64 = tx.query_row(
            "SELECT last_generated FROM stream_state WHERE connection=?",
            [connection.to_string()],
            |r| r.get(0),
        )?;
        let next = last.checked_add(1).ok_or(QueueError::Inconsistent)?;
        let event = build(next)?;
        if event.fields.connection_id != Some(connection) || event.fields.sequence != Some(next) {
            return Err(QueueError::Inconsistent);
        }
        let id = event.fields.id.ok_or(QueueError::Inconsistent)?;
        let payload = serde_json::to_string(&event).map_err(|_| QueueError::Inconsistent)?;
        tx.execute(
            "INSERT INTO events(id,connection,sequence,payload) VALUES(?,?,?,?)",
            params![id.to_string(), connection.to_string(), next, payload],
        )?;
        tx.execute(
            "UPDATE stream_state SET last_generated=? WHERE connection=?",
            params![next, connection.to_string()],
        )?;
        let mut discarded = 0;
        if let Some(print) = print {
            let declared = (
                event.fields.evidence_id,
                event.fields.evidence_sha256.as_deref(),
            );
            if declared != (Some(print.id), Some(print.sha256)) {
                return Err(QueueError::Inconsistent);
            }
            let size = i64::try_from(print.jpeg.len()).map_err(|_| QueueError::Inconsistent)?;
            // Os mais antigos ainda não enviados saem para caber o novo (SPEC-013, P-05).
            loop {
                let stored: i64 = tx.query_row(
                    "SELECT coalesce(sum(size),0) FROM evidences WHERE image IS NOT NULL",
                    [],
                    |r| r.get(0),
                )?;
                if stored + size <= limit {
                    break;
                }
                let changed = tx.execute(
                    "UPDATE evidences SET image=NULL, state=? WHERE rowid=(
                        SELECT rowid FROM evidences WHERE image IS NOT NULL ORDER BY rowid LIMIT 1)",
                    [PrintState::Discarded as i64],
                )?;
                if changed == 0 {
                    return Err(QueueError::Unavailable);
                }
                discarded += 1;
            }
            tx.execute(
                "INSERT INTO evidences(id,connection,event_id,sha256,size,image) VALUES(?,?,?,?,?,?)",
                params![
                    print.id.to_string(),
                    connection.to_string(),
                    id.to_string(),
                    print.sha256,
                    size,
                    print.jpeg
                ],
            )?;
        }
        tx.commit()?;
        Ok((event, discarded))
    }
    /// O print mais antigo da conexão que aguarda envio e cujo evento a API já aceitou
    /// (SPEC-013, P-07).
    pub fn next_print(&self, connection: Uuid) -> Result<Option<PendingPrint>, QueueError> {
        let row: Option<(String, String, Vec<u8>)> = self
            .db
            .query_row(
                "SELECT v.id, v.sha256, v.image FROM evidences v JOIN events e ON e.id=v.event_id
                 WHERE v.connection=? AND v.state=0 AND e.confirmed=?
                 ORDER BY v.rowid LIMIT 1",
                params![connection.to_string(), CONFIRMED],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        row.map(|(id, sha256, jpeg)| {
            Ok(PendingPrint {
                id: Uuid::parse_str(&id).map_err(|_| QueueError::Inconsistent)?,
                sha256,
                jpeg,
            })
        })
        .transpose()
    }
    /// Fecha o print: a imagem é apagada e a linha fica com o hash e a situação.
    pub fn settle_print(&self, id: Uuid, state: PrintState) -> Result<(), QueueError> {
        if state == PrintState::Waiting {
            return Err(QueueError::Inconsistent);
        }
        self.db.execute(
            "UPDATE evidences SET image=NULL, state=? WHERE id=? AND state=0",
            params![state as i64, id.to_string()],
        )?;
        Ok(())
    }
    /// Prints que não podem mais sair: os de outra conexão, cujo token não existe
    /// mais (L-02), e os de evento que a API recusou. Devolve quantos venceram.
    pub fn close_unsendable_prints(&self, current: Uuid) -> Result<usize, QueueError> {
        let refused = self.db.execute(
            "UPDATE evidences SET image=NULL, state=? WHERE state=0 AND connection=?
               AND event_id IN (SELECT id FROM events WHERE confirmed=?)",
            params![PrintState::Refused as i64, current.to_string(), REJECTED],
        )?;
        let expired = self.db.execute(
            "UPDATE evidences SET image=NULL, state=? WHERE state=0 AND connection<>?",
            params![PrintState::Expired as i64, current.to_string()],
        )?;
        Ok(refused + expired)
    }
    /// O prazo de envio da conexão acabou: os prints que faltavam vencem.
    pub fn expire_prints(&self, connection: Uuid) -> Result<usize, QueueError> {
        Ok(self.db.execute(
            "UPDATE evidences SET image=NULL, state=? WHERE state=0 AND connection=?",
            params![PrintState::Expired as i64, connection.to_string()],
        )?)
    }
    /// Quantos prints da conexão estão em cada situação, na ordem de `PrintState`.
    pub fn print_counts(&self, connection: Uuid) -> Result<[i64; 5], QueueError> {
        let mut counts = [0; 5];
        let mut query = self
            .db
            .prepare("SELECT state, count(*) FROM evidences WHERE connection=? GROUP BY state")?;
        let rows = query.query_map([connection.to_string()], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
        })?;
        for row in rows {
            let (state, count) = row?;
            let slot = usize::try_from(state)
                .ok()
                .and_then(|state| counts.get_mut(state))
                .ok_or(QueueError::Inconsistent)?;
            *slot = count;
        }
        Ok(counts)
    }
    /// Espaço ocupado pelas imagens que aguardam envio.
    pub fn stored_print_bytes(&self) -> Result<i64, QueueError> {
        Ok(self.db.query_row(
            "SELECT coalesce(sum(size),0) FROM evidences WHERE image IS NOT NULL",
            [],
            |r| r.get(0),
        )?)
    }
    pub fn pending(&self, connection: Uuid) -> Result<Vec<ClientEvent>, QueueError> {
        let mut query = self.db.prepare(
            "SELECT payload FROM events WHERE connection=? AND confirmed=0
               AND NOT EXISTS(SELECT 1 FROM stream_state s
                              WHERE s.connection=events.connection AND s.undeliverable=1)
             ORDER BY sequence LIMIT 50",
        )?;
        let rows = query.query_map([connection.to_string()], |row| row.get::<_, String>(0))?;
        rows.map(|row| serde_json::from_str(&row?).map_err(|_| QueueError::Inconsistent))
            .collect()
    }
    /// `202`: os eventos saem da transmissão, mas o payload fica até a limpeza autorizada.
    pub fn confirm(&mut self, connection: Uuid, events: &[ClientEvent]) -> Result<(), QueueError> {
        self.settle(connection, events, CONFIRMED)
    }
    /// Recusa definitiva da API para estes eventos: saem da transmissão e ficam
    /// preservados, marcados, sem bloquear os demais.
    pub fn reject(&mut self, connection: Uuid, events: &[ClientEvent]) -> Result<(), QueueError> {
        self.settle(connection, events, REJECTED)
    }
    fn settle(
        &mut self,
        connection: Uuid,
        events: &[ClientEvent],
        outcome: i64,
    ) -> Result<(), QueueError> {
        let tx = self.db.transaction()?;
        for event in events {
            let EventHmacInput { id: Some(id), .. } = &event.fields else {
                return Err(QueueError::Inconsistent);
            };
            // O id identifica o evento; o payload gravado nunca é reescrito.
            let changed = tx.execute(
                "UPDATE events SET confirmed=? WHERE connection=? AND id=?",
                params![outcome, connection.to_string(), id.to_string()],
            )?;
            if changed != 1 {
                return Err(QueueError::Inconsistent);
            }
        }
        tx.commit()?;
        Ok(())
    }
    /// Outra conexão do mesmo dono que ainda tem eventos a enviar (por exemplo, de uma
    /// sessão anterior encerrada sem rede). A mais antiga primeiro.
    pub fn backlog(
        &self,
        owner: &str,
        api: &str,
        current: Option<Uuid>,
    ) -> Result<Option<Uuid>, QueueError> {
        let found: Option<String> = self
            .db
            .query_row(
                "SELECT s.connection FROM stream_state s
                 WHERE s.owner=? AND s.api_origin=? AND s.connection<>? AND s.undeliverable=0
                   AND EXISTS(SELECT 1 FROM events e WHERE e.connection=s.connection AND e.confirmed=0)
                 ORDER BY s.rowid LIMIT 1",
                params![
                    owner,
                    api,
                    current.map(|id| id.to_string()).unwrap_or_default()
                ],
                |row| row.get(0),
            )
            .optional()?;
        found
            .map(|id| Uuid::parse_str(&id).map_err(|_| QueueError::Inconsistent))
            .transpose()
    }
    /// A API recusou em definitivo os envios desta conexão: parar de tentar, sem apagar nada.
    pub fn set_undeliverable(&self, connection: Uuid) -> Result<(), QueueError> {
        self.db.execute(
            "UPDATE stream_state SET undeliverable=1 WHERE connection=?",
            [connection.to_string()],
        )?;
        Ok(())
    }
    /// Limpeza local (RNF-27, SPEC-015, P-03). Em cada conexão encerrada que não tem
    /// mais evento esperando envio nem print esperando, apaga os eventos confirmados e
    /// as linhas dos prints resolvidos. Ficam o registro da conexão, sem a blacklist, e
    /// os eventos recusados. Com `secure_delete`, o conteúdo apagado é sobrescrito, e
    /// o WAL é esvaziado em seguida. Devolve quantas linhas saíram.
    pub fn purge_ended(&mut self) -> Result<usize, QueueError> {
        let candidates: Vec<(String, String)> = {
            let mut query = self.db.prepare(
                "SELECT s.connection, s.context FROM stream_state s
                 WHERE (EXISTS(SELECT 1 FROM events e WHERE e.connection=s.connection AND e.confirmed=?1)
                        OR EXISTS(SELECT 1 FROM evidences v WHERE v.connection=s.connection AND v.state<>0))
                   AND NOT EXISTS(SELECT 1 FROM events e WHERE e.connection=s.connection AND e.confirmed=0)
                   AND NOT EXISTS(SELECT 1 FROM evidences v WHERE v.connection=s.connection AND v.state=0)",
            )?;
            let rows = query.query_map([CONFIRMED], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        let mut removed = 0;
        for (connection, raw) in candidates {
            let mut context: Context =
                serde_json::from_str(&raw).map_err(|_| QueueError::Inconsistent)?;
            if !context.ended {
                continue;
            }
            context.blacklist = None;
            context.keys = None;
            let tx = self.db.transaction()?;
            let prints = tx.execute(
                "DELETE FROM evidences WHERE connection=? AND state<>0",
                [&connection],
            )?;
            let events = tx.execute(
                "DELETE FROM events WHERE connection=? AND confirmed=?",
                params![connection, CONFIRMED],
            )?;
            tx.execute(
                "UPDATE stream_state SET purged=purged+?, context=? WHERE connection=?",
                params![
                    i64::try_from(events).map_err(|_| QueueError::Inconsistent)?,
                    serde_json::to_string(&context).map_err(|_| QueueError::Inconsistent)?,
                    connection
                ],
            )?;
            tx.commit()?;
            removed += prints + events;
        }
        if removed > 0 {
            self.db
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        }
        Ok(removed)
    }
    /// Total de eventos gravados e quantos ainda aguardam envio.
    pub fn counts(&self, connection: Uuid) -> Result<(i64, i64), QueueError> {
        Ok(self.db.query_row("SELECT count(*),coalesce(sum(CASE WHEN confirmed=0 THEN 1 ELSE 0 END),0) FROM events WHERE connection=?",[connection.to_string()],|r|Ok((r.get(0)?,r.get(1)?)))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use argos_common::{Classification, ParticipationStatus};

    fn queue() -> (Queue, Uuid, std::path::PathBuf) {
        let directory = std::env::temp_dir().join(format!("argos-t25-store-{}", Uuid::new_v4()));
        let mut queue = Queue::open(&directory).unwrap();
        let connection = Uuid::new_v4();
        let response = EnrollmentResponse {
            participation_id: Uuid::new_v4(),
            connection_id: connection,
            status: ParticipationStatus::Approved,
        };
        queue
            .enroll(
                "synthetic-owner",
                "http://127.0.0.1/api/v1/",
                "synthetic-user",
                &response,
            )
            .unwrap();
        (queue, connection, directory)
    }

    /// Grava um alerta com um print de `size` bytes e devolve o id do print e quantos
    /// saíram para ele caber.
    fn alert(queue: &mut Queue, connection: Uuid, size: usize) -> (Uuid, usize) {
        let id = Uuid::new_v4();
        let sha256 = format!("{:064x}", size);
        let jpeg = vec![0xAB; size];
        let print = NewPrint {
            id,
            sha256: &sha256,
            jpeg: &jpeg,
        };
        let (_, discarded) = queue
            .append(connection, Some(print), |sequence| {
                Ok(ClientEvent {
                    fields: EventHmacInput {
                        id: Some(Uuid::new_v4()),
                        connection_id: Some(connection),
                        sequence: Some(sequence),
                        event_type: Some("debugger_attached".into()),
                        classification: Some(Classification::Alert),
                        evidence_id: Some(id),
                        evidence_sha256: Some(sha256.clone()),
                        ..EventHmacInput::default()
                    },
                    hmac: None,
                })
            })
            .unwrap();
        (id, discarded)
    }

    fn state(queue: &Queue, id: Uuid) -> (i64, bool) {
        queue
            .db
            .query_row(
                "SELECT state, image IS NOT NULL FROM evidences WHERE id=?",
                [id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
    }

    #[test]
    fn logout_waits_for_pending_events_and_prints_even_on_an_ended_connection() {
        let (mut queue, connection, _) = queue();
        let (print, _) = alert(&mut queue, connection, 100);
        end(&queue);
        let dependencies = |queue: &Queue| {
            queue
                .has_login_dependencies("synthetic-owner", "http://127.0.0.1/api/v1/")
                .unwrap()
        };
        assert!(dependencies(&queue));
        let pending = queue.pending(connection).unwrap();
        queue.confirm(connection, &pending).unwrap();
        assert!(dependencies(&queue));
        queue.settle_print(print, PrintState::Received).unwrap();
        assert!(!dependencies(&queue));
        assert_eq!(queue.last_sequence(connection).unwrap(), 1);
        assert_eq!(queue.counts(connection).unwrap().0, 1);
    }

    #[test]
    fn the_oldest_waiting_prints_leave_to_make_room() {
        let (mut queue, connection, directory) = queue();
        queue.print_limit = 2_500;
        let (first, none) = alert(&mut queue, connection, 1_000);
        let (second, _) = alert(&mut queue, connection, 1_000);
        assert_eq!(none, 0);
        let (third, discarded) = alert(&mut queue, connection, 1_000);
        assert_eq!(discarded, 1);
        assert_eq!(state(&queue, first), (PrintState::Discarded as i64, false));
        assert_eq!(state(&queue, second), (0, true));
        assert_eq!(state(&queue, third), (0, true));
        assert_eq!(queue.stored_print_bytes().unwrap(), 2_000);
        assert_eq!(queue.print_counts(connection).unwrap(), [2, 0, 0, 1, 0]);
        drop(queue);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn the_event_and_its_print_enter_together_or_not_at_all() {
        let (mut queue, connection, directory) = queue();
        let id = Uuid::new_v4();
        let jpeg = [0xAB; 10];
        let print = NewPrint {
            id,
            sha256: "declarado",
            jpeg: &jpeg,
        };
        // O evento declara outro print: nada é gravado, nem o evento.
        let result = queue.append(connection, Some(print), |sequence| {
            Ok(ClientEvent {
                fields: EventHmacInput {
                    id: Some(Uuid::new_v4()),
                    connection_id: Some(connection),
                    sequence: Some(sequence),
                    evidence_id: Some(Uuid::new_v4()),
                    evidence_sha256: Some("declarado".into()),
                    ..EventHmacInput::default()
                },
                hmac: None,
            })
        });
        assert!(matches!(result, Err(QueueError::Inconsistent)));
        assert_eq!(queue.counts(connection).unwrap(), (0, 0));
        assert_eq!(queue.last_sequence(connection).unwrap(), 0);
        assert_eq!(queue.print_counts(connection).unwrap(), [0; 5]);
        drop(queue);
        let _ = std::fs::remove_dir_all(directory);
    }

    /// Grava um evento comum sem print e devolve o evento.
    fn plain(queue: &mut Queue, connection: Uuid) -> ClientEvent {
        queue
            .append(connection, None, |sequence| {
                Ok(ClientEvent {
                    fields: EventHmacInput {
                        id: Some(Uuid::new_v4()),
                        connection_id: Some(connection),
                        sequence: Some(sequence),
                        event_type: Some("window_focus_changed".into()),
                        classification: Some(Classification::Record),
                        ..EventHmacInput::default()
                    },
                    hmac: None,
                })
            })
            .unwrap()
            .0
    }

    fn end(queue: &Queue) {
        let mut context = queue
            .restore("synthetic-owner", "http://127.0.0.1/api/v1/")
            .unwrap()
            .unwrap();
        context.ended = true;
        queue.save_context(&context).unwrap();
    }

    fn rows(queue: &Queue, table: &str) -> i64 {
        queue
            .db
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn cleanup_waits_for_the_end_and_for_everything_pending() {
        let (mut queue, connection, directory) = queue();
        let sent = plain(&mut queue, connection);
        let waiting = plain(&mut queue, connection);
        queue.confirm(connection, &[sent]).unwrap();
        // Conexão ainda valendo: nada sai.
        assert_eq!(queue.purge_ended().unwrap(), 0);
        end(&queue);
        // Encerrada, mas com evento esperando envio: nada sai.
        assert_eq!(queue.purge_ended().unwrap(), 0);
        queue.confirm(connection, &[waiting]).unwrap();
        let (print, _) = alert(&mut queue, connection, 100);
        // Print esperando envio também segura a limpeza.
        assert_eq!(queue.purge_ended().unwrap(), 0);
        let pending = queue.pending(connection).unwrap();
        queue.confirm(connection, &pending).unwrap();
        queue.settle_print(print, PrintState::Received).unwrap();
        assert_eq!(queue.purge_ended().unwrap(), 4);
        assert_eq!(rows(&queue, "events"), 0);
        assert_eq!(rows(&queue, "evidences"), 0);
        // O registro da conexão fica, encerrado e sem a blacklist.
        let context = queue
            .restore("synthetic-owner", "http://127.0.0.1/api/v1/")
            .unwrap()
            .unwrap();
        assert!(context.ended && context.blacklist.is_none());
        assert_eq!(queue.last_sequence(connection).unwrap(), 3);
        // Nada mais a limpar: não repete.
        assert_eq!(queue.purge_ended().unwrap(), 0);
        drop(queue);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn cleanup_keeps_refused_events_and_counts_what_it_removed() {
        let (mut queue, connection, directory) = queue();
        let sent = plain(&mut queue, connection);
        let refused = plain(&mut queue, connection);
        queue.confirm(connection, &[sent]).unwrap();
        queue
            .reject(connection, std::slice::from_ref(&refused))
            .unwrap();
        end(&queue);
        assert_eq!(queue.purge_ended().unwrap(), 1);
        let kept = queue
            .db
            .query_row("SELECT id FROM events", [], |r| r.get::<_, String>(0))
            .unwrap();
        assert_eq!(Some(kept), refused.fields.id.map(|id| id.to_string()));
        // O que a limpeza apagou não é confundido com linha faltando, nem depois de a
        // mesma conexão voltar a valer.
        assert!(!queue.missing_rows(connection).unwrap());
        let response = EnrollmentResponse {
            participation_id: Uuid::new_v4(),
            connection_id: connection,
            status: ParticipationStatus::Approved,
        };
        queue
            .enroll(
                "synthetic-owner",
                "http://127.0.0.1/api/v1/",
                "synthetic-user",
                &response,
            )
            .unwrap();
        assert!(!queue.missing_rows(connection).unwrap());
        plain(&mut queue, connection);
        assert!(!queue.missing_rows(connection).unwrap());
        drop(queue);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn cleanup_overwrites_the_content_and_empties_the_wal() {
        let (mut queue, connection, directory) = queue();
        let secure: i64 = queue
            .db
            .query_row("PRAGMA secure_delete", [], |r| r.get(0))
            .unwrap();
        assert_eq!(secure, 1);
        for _ in 0..20 {
            let event = plain(&mut queue, connection);
            queue.confirm(connection, &[event]).unwrap();
        }
        end(&queue);
        let wal = directory.join("events.sqlite3-wal");
        assert!(std::fs::metadata(&wal).unwrap().len() > 0);
        assert_eq!(queue.purge_ended().unwrap(), 20);
        assert_eq!(std::fs::metadata(&wal).unwrap().len(), 0);
        drop(queue);
        let _ = std::fs::remove_dir_all(directory);
    }

    fn context(at: &str, deadline: &str) -> Context {
        Context {
            owner: "synthetic-owner".into(),
            api_origin: "http://127.0.0.1/api/v1/".into(),
            participation_id: Uuid::new_v4(),
            connection_id: Uuid::new_v4(),
            deadline: Some(deadline.parse().unwrap()),
            blacklist: None,
            ended: false,
            server_time: Some(at.parse().unwrap()),
            authorized: true,
            windows_user: Some("synthetic-user".into()),
            keys: None,
        }
    }

    #[test]
    fn offline_resume_needs_authorization_a_clock_not_behind_and_time_left() {
        let saved = context("2026-12-09T12:00:00Z", "2026-12-09T13:00:00Z");
        let at = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
        assert!(saved.resumable_at(at("2026-12-09T12:10:00Z")));
        // Até 5 s atrás do último horário da API ainda vale.
        assert!(saved.resumable_at(at("2026-12-09T11:59:55Z")));
        assert!(!saved.resumable_at(at("2026-12-09T11:59:54Z")));
        // No horário-limite gravado, não.
        assert!(!saved.resumable_at(at("2026-12-09T13:00:00Z")));
        let mut ended = saved.clone();
        ended.ended = true;
        assert!(!ended.resumable_at(at("2026-12-09T12:10:00Z")));
        let mut waiting = saved.clone();
        waiting.authorized = false;
        assert!(!waiting.resumable_at(at("2026-12-09T12:10:00Z")));
        let mut never = saved;
        never.server_time = None;
        assert!(!never.resumable_at(at("2026-12-09T12:10:00Z")));
    }

    #[test]
    fn contexts_saved_before_this_version_still_open_and_do_not_resume() {
        let old = r#"{"owner":"synthetic-owner","api_origin":"http://127.0.0.1/api/v1/",
            "participation_id":"00000000-0000-4000-8000-000000000001",
            "connection_id":"00000000-0000-4000-8000-000000000002",
            "deadline":"2026-12-09T13:00:00Z","blacklist":null,"ended":false}"#;
        let context: Context = serde_json::from_str(old).unwrap();
        assert!(!context.authorized && context.windows_user.is_none());
        assert!(!context.resumable_at("2026-12-09T12:10:00Z".parse().unwrap()));
    }

    #[test]
    fn only_the_windows_user_of_the_latest_enrollment_is_offered_the_resume() {
        let (queue, _, directory) = queue();
        let api = "http://127.0.0.1/api/v1/";
        assert!(
            queue
                .latest_for_windows_user(api, "synthetic-user")
                .unwrap()
                .is_some()
        );
        assert!(
            queue
                .latest_for_windows_user(api, "other-user")
                .unwrap()
                .is_none()
        );
        assert!(
            queue
                .latest_for_windows_user("http://127.0.0.1/outra/api/v1/", "synthetic-user")
                .unwrap()
                .is_none()
        );
        drop(queue);
        let _ = std::fs::remove_dir_all(directory);
    }
}
