use argos_common::{ClientEvent, EnrollmentResponse, EventHmacInput, SignedBlacklist};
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
}

/// Valores de `events.confirmed`: 0 aguarda envio.
const CONFIRMED: i64 = 1;
const REJECTED: i64 = 2;

/// O lock protege também duas sessões Windows. Não se remove arquivo para obter lock.
pub struct Queue {
    db: Connection,
    _lock: File,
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
            CREATE TABLE IF NOT EXISTS stream_state (
                connection TEXT PRIMARY KEY, owner TEXT NOT NULL, api_origin TEXT NOT NULL,
                last_generated INTEGER NOT NULL CHECK(last_generated>=0), context TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS events (
                id TEXT PRIMARY KEY, connection TEXT NOT NULL REFERENCES stream_state(connection),
                sequence INTEGER NOT NULL, payload TEXT NOT NULL, confirmed INTEGER NOT NULL DEFAULT 0,
                UNIQUE(connection,sequence));
            CREATE INDEX IF NOT EXISTS pending_events ON events(connection,confirmed,sequence);")?;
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
        Ok(Self { db, _lock: lock })
    }
    pub fn restore(&self, owner: &str, api: &str) -> Result<Option<Context>, QueueError> {
        let raw:Option<String>=self.db.query_row("SELECT context FROM stream_state WHERE owner=? AND api_origin=? ORDER BY rowid DESC LIMIT 1",params![owner,api],|r|r.get(0)).optional()?;
        raw.map(|s| serde_json::from_str(&s).map_err(|_| QueueError::Inconsistent))
            .transpose()
    }
    pub fn enroll(
        &mut self,
        owner: &str,
        api: &str,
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
            "SELECT count(*) FROM events WHERE connection=?",
            [connection.to_string()],
            |r| r.get(0),
        )?;
        Ok(count != last)
    }
    pub fn append(
        &mut self,
        connection: Uuid,
        build: impl FnOnce(i64) -> Result<ClientEvent, QueueError>,
    ) -> Result<ClientEvent, QueueError> {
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
        tx.commit()?;
        Ok(event)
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
    /// Total de eventos gravados e quantos ainda aguardam envio.
    pub fn counts(&self, connection: Uuid) -> Result<(i64, i64), QueueError> {
        Ok(self.db.query_row("SELECT count(*),coalesce(sum(CASE WHEN confirmed=0 THEN 1 ELSE 0 END),0) FROM events WHERE connection=?",[connection.to_string()],|r|Ok((r.get(0)?,r.get(1)?)))?)
    }
}
