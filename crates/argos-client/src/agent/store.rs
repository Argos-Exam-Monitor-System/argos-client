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

/// Espaço máximo da fila de prints: cerca de 100 prints no limite de 2 MB. Acima
/// disso os mais antigos saem e o descarte fica em `print_log` (T25).
pub const PRINTS_MAX_BYTES: i64 = 200 * 1024 * 1024;

/// Print guardado para envio ao Serviço de Evidências. Sem `Debug`: é a tela do
/// participante.
#[derive(Clone)]
pub struct Print {
    pub evidence_id: Uuid,
    /// SHA-256 do JPEG em hexadecimal minúsculo, o mesmo do evento e do envio.
    pub sha256: String,
    pub jpeg: Vec<u8>,
}
impl Print {
    /// `evidence_id` e SHA-256 gerados antes do envio (0312-Q1).
    pub fn new(jpeg: Vec<u8>) -> Self {
        use sha2::{Digest, Sha256};
        Self {
            evidence_id: Uuid::new_v4(),
            sha256: hex::encode(Sha256::digest(&jpeg)),
            jpeg,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PrintCounts {
    pub pending: i64,
    pub sent: i64,
    pub rejected: i64,
    pub discarded: i64,
    pub expired: i64,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

/// Valores de `events.confirmed`: 0 aguarda envio.
const CONFIRMED: i64 = 1;
const REJECTED: i64 = 2;

/// O lock protege também duas sessões Windows. Não se remove arquivo para obter lock.
pub struct Queue {
    db: Connection,
    _lock: File,
    prints_max: i64,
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
            CREATE INDEX IF NOT EXISTS pending_events ON events(connection,confirmed,sequence);
            CREATE TABLE IF NOT EXISTS prints (
                evidence_id TEXT PRIMARY KEY, connection TEXT NOT NULL REFERENCES stream_state(connection),
                sha256 TEXT NOT NULL, jpeg BLOB NOT NULL, created_at INTEGER NOT NULL);
            CREATE INDEX IF NOT EXISTS pending_prints ON prints(connection,created_at);
            CREATE TABLE IF NOT EXISTS print_log (
                evidence_id TEXT NOT NULL, connection TEXT NOT NULL, outcome TEXT NOT NULL,
                status INTEGER, at INTEGER NOT NULL);")?;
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
        Ok(Self {
            db,
            _lock: lock,
            prints_max: PRINTS_MAX_BYTES,
        })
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
    /// Grava o evento e o print dele na mesma transação: não fica print sem evento
    /// nem evento apontando para print que não foi guardado (T25).
    pub fn append_with_print(
        &mut self,
        connection: Uuid,
        print: &Print,
        build: impl FnOnce(i64) -> Result<ClientEvent, QueueError>,
    ) -> Result<ClientEvent, QueueError> {
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        // Espaço da fila de prints: os mais antigos saem e ficam registrados (T25).
        let used: i64 = tx.query_row(
            "SELECT coalesce(sum(length(jpeg)),0) FROM prints",
            [],
            |r| r.get(0),
        )?;
        let mut over = used
            + i64::try_from(print.jpeg.len()).map_err(|_| QueueError::Inconsistent)?
            - self.prints_max;
        if over > 0 {
            let oldest: Vec<(String, String, i64)> = {
                let mut query = tx.prepare(
                    "SELECT evidence_id,connection,length(jpeg) FROM prints ORDER BY created_at,rowid",
                )?;
                let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
                rows.collect::<Result<_, _>>()?
            };
            for (id, owner, size) in oldest {
                if over <= 0 {
                    break;
                }
                tx.execute("DELETE FROM prints WHERE evidence_id=?", [&id])?;
                tx.execute(
                    "INSERT INTO print_log(evidence_id,connection,outcome,status,at) VALUES(?,?,'discarded',NULL,?)",
                    params![id, owner, now_ms()],
                )?;
                over -= size;
            }
        }
        let last: i64 = tx.query_row(
            "SELECT last_generated FROM stream_state WHERE connection=?",
            [connection.to_string()],
            |r| r.get(0),
        )?;
        let next = last.checked_add(1).ok_or(QueueError::Inconsistent)?;
        let event = build(next)?;
        if event.fields.connection_id != Some(connection)
            || event.fields.sequence != Some(next)
            || event.fields.evidence_id != Some(print.evidence_id)
            || event.fields.evidence_sha256.as_deref() != Some(print.sha256.as_str())
        {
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
        tx.execute(
            "INSERT INTO prints(evidence_id,connection,sha256,jpeg,created_at) VALUES(?,?,?,?,?)",
            params![
                print.evidence_id.to_string(),
                connection.to_string(),
                print.sha256,
                print.jpeg,
                now_ms()
            ],
        )?;
        tx.commit()?;
        Ok(event)
    }
    /// O print mais antigo da conexão que ainda falta enviar: um por vez, do mais
    /// antigo ao mais novo (T25).
    pub fn next_print(&self, connection: Uuid) -> Result<Option<Print>, QueueError> {
        let row: Option<(String, String, Vec<u8>)> = self
            .db
            .query_row(
                "SELECT evidence_id,sha256,jpeg FROM prints WHERE connection=?
                 ORDER BY created_at,rowid LIMIT 1",
                [connection.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        row.map(|(id, sha256, jpeg)| {
            Ok(Print {
                evidence_id: Uuid::parse_str(&id).map_err(|_| QueueError::Inconsistent)?,
                sha256,
                jpeg,
            })
        })
        .transpose()
    }
    /// O print saiu da fila: enviado, recusado em definitivo ou sem prazo para envio.
    /// O resultado fica registrado; a imagem é apagada.
    pub fn settle_print(
        &mut self,
        evidence_id: Uuid,
        outcome: &str,
        status: Option<u16>,
    ) -> Result<(), QueueError> {
        let tx = self.db.transaction()?;
        let connection: Option<String> = tx
            .query_row(
                "SELECT connection FROM prints WHERE evidence_id=?",
                [evidence_id.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        let Some(connection) = connection else {
            return Ok(());
        };
        tx.execute(
            "DELETE FROM prints WHERE evidence_id=?",
            [evidence_id.to_string()],
        )?;
        tx.execute(
            "INSERT INTO print_log(evidence_id,connection,outcome,status,at) VALUES(?,?,?,?,?)",
            params![
                evidence_id.to_string(),
                connection,
                outcome,
                status.map(i64::from),
                now_ms()
            ],
        )?;
        tx.commit()?;
        Ok(())
    }
    /// Tira da fila, como `expired`, os prints das conexões escolhidas: ninguém mais
    /// tem prova de envio para elas.
    pub fn expire_prints(&mut self, expired: impl Fn(Uuid) -> bool) -> Result<usize, QueueError> {
        let all: Vec<(String, String)> = {
            let mut query = self
                .db
                .prepare("SELECT evidence_id,connection FROM prints")?;
            let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        let mut count = 0;
        for (id, connection) in all {
            let connection = Uuid::parse_str(&connection).map_err(|_| QueueError::Inconsistent)?;
            if expired(connection) {
                let id = Uuid::parse_str(&id).map_err(|_| QueueError::Inconsistent)?;
                self.settle_print(id, "expired", None)?;
                count += 1;
            }
        }
        Ok(count)
    }
    /// Prints da conexão que aguardam envio e quantos saíram por cada motivo.
    pub fn print_counts(&self, connection: Uuid) -> Result<PrintCounts, QueueError> {
        let pending: i64 = self.db.query_row(
            "SELECT count(*) FROM prints WHERE connection=?",
            [connection.to_string()],
            |r| r.get(0),
        )?;
        let count = |outcome: &str| -> Result<i64, QueueError> {
            Ok(self.db.query_row(
                "SELECT count(*) FROM print_log WHERE connection=? AND outcome=?",
                params![connection.to_string(), outcome],
                |r| r.get(0),
            )?)
        };
        Ok(PrintCounts {
            pending,
            sent: count("sent")?,
            rejected: count("rejected")?,
            discarded: count("discarded")?,
            expired: count("expired")?,
        })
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

#[cfg(test)]
mod tests {
    use super::*;

    fn event(connection: Uuid, sequence: i64, print: &Print) -> ClientEvent {
        ClientEvent {
            fields: argos_common::EventHmacInput {
                id: Some(Uuid::new_v4()),
                connection_id: Some(connection),
                sequence: Some(sequence),
                occurred_at: None,
                event_type: Some("process_started".into()),
                classification: None,
                blacklist_item: None,
                blacklist_version: Some(0),
                data: None,
                evidence_id: Some(print.evidence_id),
                evidence_sha256: Some(print.sha256.clone()),
            },
            hmac: None,
        }
    }

    #[test]
    fn full_print_queue_drops_the_oldest_and_keeps_the_event() {
        let directory = std::env::temp_dir().join(format!("argos-t25-store-{}", Uuid::new_v4()));
        let mut queue = Queue::open(&directory).unwrap();
        queue.prints_max = 10_000;
        let connection = Uuid::new_v4();
        queue
            .enroll(
                "owner",
                "http://localhost/api/v1/",
                &EnrollmentResponse {
                    participation_id: Uuid::new_v4(),
                    connection_id: connection,
                    status: argos_common::ParticipationStatus::Pending,
                },
            )
            .unwrap();
        let prints: Vec<Print> = (0..3u8).map(|n| Print::new(vec![n; 4_000])).collect();
        for print in &prints {
            queue
                .append_with_print(connection, print, |sequence| {
                    Ok(event(connection, sequence, print))
                })
                .unwrap();
        }
        let counts = queue.print_counts(connection).unwrap();
        assert_eq!((counts.pending, counts.discarded), (2, 1));
        assert_eq!(
            queue.next_print(connection).unwrap().unwrap().evidence_id,
            prints[1].evidence_id
        );
        assert_eq!(queue.pending(connection).unwrap().len(), 3);
        // Evento que não aponta para o print: nada é gravado.
        let other = Print::new(vec![9; 10]);
        assert!(
            queue
                .append_with_print(connection, &other, |sequence| Ok(event(
                    connection, sequence, &prints[0]
                )))
                .is_err()
        );
        assert_eq!(queue.pending(connection).unwrap().len(), 3);
        assert_eq!(queue.print_counts(connection).unwrap().pending, 2);
        drop(queue);
        let _ = std::fs::remove_dir_all(directory);
    }
}
