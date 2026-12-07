uniffi::setup_scaffolding!();

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use chrono::{DateTime, SecondsFormat, Utc};
use reqwest::cookie::{CookieStore, Jar};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use shared::{PlanFrequency, SyncPullResponse, TxType, MAX_SYNC_BATCH_SIZE};
use uuid::Uuid;

const DEFAULT_API_URL: &str = "https://api-celengan.dappai.web.id";
// Neon Auth rejects requests without an Origin header (MISSING_ORIGIN); the Capacitor build used the same origin.
const APP_ORIGIN: &str = "http://localhost";

#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum CoreError {
    #[error("database error: {message}")]
    Database { message: String },
    #[error("network error: {message}")]
    Network { message: String },
    #[error("not signed in")]
    NotSignedIn,
    #[error("session expired, please sign in again")]
    Unauthorized,
    #[error("server said: {message}")]
    Server { message: String },
    #[error("invalid input: {message}")]
    InvalidInput { message: String },
}

type Result<T> = std::result::Result<T, CoreError>;

fn db_err(err: rusqlite::Error) -> CoreError {
    CoreError::Database {
        message: err.to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TxKind {
    Deposit,
    Withdrawal,
}

impl TxKind {
    fn as_str(self) -> &'static str {
        match self {
            TxKind::Deposit => "deposit",
            TxKind::Withdrawal => "withdrawal",
        }
    }

    fn from_str(value: &str) -> Self {
        match value {
            "withdrawal" => TxKind::Withdrawal,
            _ => TxKind::Deposit,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PlanKind {
    None,
    Daily,
    Weekly,
    Monthly,
}

impl PlanKind {
    fn as_str(self) -> &'static str {
        match self {
            PlanKind::None => "none",
            PlanKind::Daily => "daily",
            PlanKind::Weekly => "weekly",
            PlanKind::Monthly => "monthly",
        }
    }

    fn from_str(value: &str) -> Self {
        match value {
            "daily" => PlanKind::Daily,
            "weekly" => PlanKind::Weekly,
            "monthly" => PlanKind::Monthly,
            _ => PlanKind::None,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Bank {
    pub id: String,
    pub name: String,
    pub target_amount: i64,
    pub initial_balance: i64,
    pub currency: String,
    pub plan_amount: i64,
    pub plan_frequency: PlanKind,
    pub cover_image_key: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub deleted_at: Option<String>,
    pub server_seq: i64,
    pub pending_sync: bool,
    pub balance: i64,
    pub tx_count: i64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Tx {
    pub id: String,
    pub piggy_bank_id: String,
    pub kind: TxKind,
    pub amount: i64,
    pub note: Option<String>,
    pub attachment_key: Option<String>,
    pub occurred_at: String,
    pub created_at: String,
    pub updated_at: String,
    pub deleted_at: Option<String>,
    pub server_seq: i64,
    pub pending_sync: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Account {
    pub email: String,
    pub token_hint: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ImageRef {
    pub key: String,
    pub url: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct SyncReport {
    pub pushed: u32,
    pub pulled: u32,
    pub pending: u32,
    pub latest_seq: i64,
    pub rejected: Vec<String>,
    pub conflicts: Vec<String>,
}

struct Store {
    conn: Connection,
}

fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

const UPLOAD_ATTEMPTS: u32 = 3;
/// How many syncs a retryable server rejection may survive before the client gives up.
const MAX_REJECT_ATTEMPTS: u32 = 5;

fn upload_backoff(attempt: u32) -> std::time::Duration {
    std::time::Duration::from_millis(300 * u64::from(attempt) * u64::from(attempt))
}

fn parse_iso(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

impl Store {
    fn open(path: &str) -> Result<Self> {
        if let Some(parent) = Path::new(path).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path).map_err(db_err)?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            CREATE TABLE IF NOT EXISTS piggy_banks (
              id TEXT PRIMARY KEY NOT NULL,
              name TEXT NOT NULL,
              target_amount INTEGER NOT NULL,
              initial_balance INTEGER NOT NULL,
              currency TEXT NOT NULL DEFAULT 'IDR',
              plan_amount INTEGER NOT NULL DEFAULT 0,
              plan_frequency TEXT NOT NULL DEFAULT 'none',
              cover_image_key TEXT NULL,
              created_at TEXT NOT NULL,
              updated_at TEXT NOT NULL,
              deleted_at TEXT NULL,
              server_seq INTEGER NOT NULL DEFAULT 0,
              pending_sync INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS transactions (
              id TEXT PRIMARY KEY NOT NULL,
              piggy_bank_id TEXT NOT NULL,
              tx_type TEXT NOT NULL,
              amount INTEGER NOT NULL,
              note TEXT NULL,
              attachment_key TEXT NULL,
              occurred_at TEXT NOT NULL,
              created_at TEXT NOT NULL,
              updated_at TEXT NOT NULL,
              deleted_at TEXT NULL,
              server_seq INTEGER NOT NULL DEFAULT 0,
              pending_sync INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS outbox (
              id TEXT PRIMARY KEY NOT NULL,
              entity TEXT NOT NULL,
              payload_json TEXT NOT NULL,
              queued_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS meta (
              key TEXT PRIMARY KEY NOT NULL,
              value_json TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_tx_bank ON transactions (piggy_bank_id);
            ",
        )
        .map_err(db_err)?;
        // Older databases predate rejection accounting; add the column once.
        let has_attempts: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('outbox') WHERE name = 'attempts'",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);
        if has_attempts == 0 {
            conn.execute_batch("ALTER TABLE outbox ADD COLUMN attempts INTEGER NOT NULL DEFAULT 0")
                .map_err(db_err)?;
        }
        Ok(Self { conn })
    }

    fn get_meta(&self, key: &str) -> Option<String> {
        self.conn
            .query_row("SELECT value_json FROM meta WHERE key = ?1", [key], |row| {
                row.get::<_, String>(0)
            })
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|value| value.as_str().map(|s| s.to_string()))
    }

    fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        let encoded = serde_json::to_string(&Value::String(value.to_string()))
            .map_err(|err| CoreError::Database { message: err.to_string() })?;
        self.conn
            .execute(
                "INSERT OR REPLACE INTO meta (key, value_json) VALUES (?1, ?2)",
                params![key, encoded],
            )
            .map_err(db_err)?;
        Ok(())
    }

    fn last_seq(&self) -> i64 {
        self.get_meta("last_synced_seq")
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0)
    }

    fn set_last_seq(&self, seq: i64) -> Result<()> {
        self.set_meta("last_synced_seq", &seq.to_string())
    }

    fn upsert_bank_row(&self, row: &BankRow, pending: bool) -> Result<()> {
        // A pulled row must not clobber a local edit queued after the push snapshot: keep the
        // pending row when its own timestamp is strictly newer.
        self.conn
            .execute(
                "INSERT INTO piggy_banks
                 (id, name, target_amount, initial_balance, currency, plan_amount, plan_frequency,
                  cover_image_key, created_at, updated_at, deleted_at, server_seq, pending_sync)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT(id) DO UPDATE SET
                   name = excluded.name,
                   target_amount = excluded.target_amount,
                   initial_balance = excluded.initial_balance,
                   currency = excluded.currency,
                   plan_amount = excluded.plan_amount,
                   plan_frequency = excluded.plan_frequency,
                   cover_image_key = excluded.cover_image_key,
                   created_at = excluded.created_at,
                   updated_at = excluded.updated_at,
                   deleted_at = excluded.deleted_at,
                   server_seq = excluded.server_seq,
                   pending_sync = excluded.pending_sync
                 WHERE NOT (piggy_banks.pending_sync = 1
                            AND piggy_banks.updated_at > excluded.updated_at)",
                params![
                    row.id,
                    row.name,
                    row.target_amount,
                    row.initial_balance,
                    row.currency,
                    row.plan_amount,
                    row.plan_frequency,
                    row.cover_image_key,
                    row.created_at,
                    row.updated_at,
                    row.deleted_at,
                    row.server_seq,
                    if pending { 1 } else { 0 },
                ],
            )
            .map_err(db_err)?;
        Ok(())
    }

    fn upsert_tx_row(&self, row: &TxRow, pending: bool) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO transactions
                 (id, piggy_bank_id, tx_type, amount, note, attachment_key, occurred_at, created_at,
                  updated_at, deleted_at, server_seq, pending_sync)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(id) DO UPDATE SET
                   piggy_bank_id = excluded.piggy_bank_id,
                   tx_type = excluded.tx_type,
                   amount = excluded.amount,
                   note = excluded.note,
                   attachment_key = excluded.attachment_key,
                   occurred_at = excluded.occurred_at,
                   created_at = excluded.created_at,
                   updated_at = excluded.updated_at,
                   deleted_at = excluded.deleted_at,
                   server_seq = excluded.server_seq,
                   pending_sync = excluded.pending_sync
                 WHERE NOT (transactions.pending_sync = 1
                            AND transactions.updated_at > excluded.updated_at)",
                params![
                    row.id,
                    row.piggy_bank_id,
                    row.tx_type,
                    row.amount,
                    row.note,
                    row.attachment_key,
                    row.occurred_at,
                    row.created_at,
                    row.updated_at,
                    row.deleted_at,
                    row.server_seq,
                    if pending { 1 } else { 0 },
                ],
            )
            .map_err(db_err)?;
        Ok(())
    }

    fn enqueue(&self, outbox_id: &str, entity: &str, payload: Value) -> Result<()> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO outbox (id, entity, payload_json, queued_at) VALUES (?1, ?2, ?3, ?4)",
                params![outbox_id, entity, payload.to_string(), now_iso()],
            )
            .map_err(db_err)?;
        Ok(())
    }

    fn banks(&self) -> Result<Vec<Bank>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT b.id, b.name, b.target_amount, b.initial_balance, b.currency, b.plan_amount,
                        b.plan_frequency, b.cover_image_key, b.created_at, b.updated_at, b.deleted_at,
                        b.server_seq, b.pending_sync,
                        b.initial_balance + COALESCE((
                          SELECT SUM(CASE WHEN t.tx_type = 'deposit' THEN t.amount ELSE -t.amount END)
                          FROM transactions t
                          WHERE t.piggy_bank_id = b.id AND t.deleted_at IS NULL
                        ), 0) AS balance,
                        COALESCE((
                          SELECT COUNT(*) FROM transactions t
                          WHERE t.piggy_bank_id = b.id AND t.deleted_at IS NULL
                        ), 0) AS tx_count
                 FROM piggy_banks b
                 WHERE b.deleted_at IS NULL
                 ORDER BY b.created_at DESC",
            )
            .map_err(db_err)?;

        let rows = stmt
            .query_map([], |row| {
                Ok(Bank {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    target_amount: row.get(2)?,
                    initial_balance: row.get(3)?,
                    currency: row.get(4)?,
                    plan_amount: row.get(5)?,
                    plan_frequency: PlanKind::from_str(&row.get::<_, String>(6)?),
                    cover_image_key: row.get(7)?,
                    created_at: row.get(8)?,
                    updated_at: row.get(9)?,
                    deleted_at: row.get(10)?,
                    server_seq: row.get(11)?,
                    pending_sync: row.get::<_, i64>(12)? != 0,
                    balance: row.get(13)?,
                    tx_count: row.get(14)?,
                })
            })
            .map_err(db_err)?;

        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)
    }

    fn transactions(&self) -> Result<Vec<Tx>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, piggy_bank_id, tx_type, amount, note, attachment_key, occurred_at,
                        created_at, updated_at, deleted_at, server_seq, pending_sync
                 FROM transactions
                 WHERE deleted_at IS NULL
                 ORDER BY occurred_at DESC",
            )
            .map_err(db_err)?;

        let rows = stmt
            .query_map([], |row| {
                Ok(Tx {
                    id: row.get(0)?,
                    piggy_bank_id: row.get(1)?,
                    kind: TxKind::from_str(&row.get::<_, String>(2)?),
                    amount: row.get(3)?,
                    note: row.get(4)?,
                    attachment_key: row.get(5)?,
                    occurred_at: row.get(6)?,
                    created_at: row.get(7)?,
                    updated_at: row.get(8)?,
                    deleted_at: row.get(9)?,
                    server_seq: row.get(10)?,
                    pending_sync: row.get::<_, i64>(11)? != 0,
                })
            })
            .map_err(db_err)?;

        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)
    }

    fn pending(&self) -> u32 {
        self.conn
            .query_row("SELECT COUNT(*) FROM outbox", [], |row| row.get::<_, i64>(0))
            .unwrap_or(0) as u32
    }

    fn find_bank(&self, id: &str) -> Option<BankRow> {
        self.conn
            .query_row(
                "SELECT id, name, target_amount, initial_balance, currency, plan_amount, plan_frequency,
                        cover_image_key, created_at, updated_at, deleted_at, server_seq
                 FROM piggy_banks WHERE id = ?1",
                [id],
                |row| {
                    Ok(BankRow {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        target_amount: row.get(2)?,
                        initial_balance: row.get(3)?,
                        currency: row.get(4)?,
                        plan_amount: row.get(5)?,
                        plan_frequency: row.get(6)?,
                        cover_image_key: row.get(7)?,
                        created_at: row.get(8)?,
                        updated_at: row.get(9)?,
                        deleted_at: row.get(10)?,
                        server_seq: row.get(11)?,
                    })
                },
            )
            .optional()
            .ok()
            .flatten()
    }

    fn find_tx(&self, id: &str) -> Option<TxRow> {
        self.conn
            .query_row(
                "SELECT id, piggy_bank_id, tx_type, amount, note, attachment_key, occurred_at,
                        created_at, updated_at, deleted_at, server_seq
                 FROM transactions WHERE id = ?1",
                [id],
                |row| {
                    Ok(TxRow {
                        id: row.get(0)?,
                        piggy_bank_id: row.get(1)?,
                        tx_type: row.get(2)?,
                        amount: row.get(3)?,
                        note: row.get(4)?,
                        attachment_key: row.get(5)?,
                        occurred_at: row.get(6)?,
                        created_at: row.get(7)?,
                        updated_at: row.get(8)?,
                        deleted_at: row.get(9)?,
                        server_seq: row.get(10)?,
                    })
                },
            )
            .optional()
            .ok()
            .flatten()
    }

    fn outbox_rows(&self) -> Result<Vec<(String, String, String)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, entity, payload_json FROM outbox ORDER BY queued_at ASC")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .map_err(db_err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)
    }

    /// Applies the server's rejections. A permanent rejection will never be accepted, so the
    /// outbox row goes at once; a retryable one is retried only until `MAX_REJECT_ATTEMPTS`
    /// so a mutation the server keeps refusing cannot be pushed on every sync forever.
    /// Returns the outbox keys that were given up after exhausting their attempts.
    fn settle_rejections(&self, permanent: &[String], retryable: &[String]) -> Result<Vec<String>> {
        for key in permanent {
            self.drop_outbox_row(key)?;
        }
        let mut parked = Vec::new();
        for key in retryable {
            let affected = self
                .conn
                .execute("UPDATE outbox SET attempts = attempts + 1 WHERE id = ?1", [key])
                .map_err(db_err)?;
            if affected == 0 {
                continue;
            }
            let attempts: i64 = self
                .conn
                .query_row("SELECT attempts FROM outbox WHERE id = ?1", [key], |row| {
                    row.get(0)
                })
                .map_err(db_err)?;
            if attempts >= i64::from(MAX_REJECT_ATTEMPTS) {
                self.drop_outbox_row(key)?;
                parked.push(key.clone());
            }
        }
        Ok(parked)
    }

    fn drop_outbox_row(&self, key: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM outbox WHERE id = ?1", [key])
            .map_err(db_err)?;
        let (table, id) = if let Some(id) = key.strip_prefix("pb:") {
            ("piggy_banks", id)
        } else if let Some(id) = key.strip_prefix("tx:") {
            ("transactions", id)
        } else {
            return Ok(());
        };
        self.conn
            .execute(
                &format!("UPDATE {table} SET pending_sync = 0 WHERE id = ?1"),
                [id],
            )
            .map_err(db_err)?;
        Ok(())
    }

    fn clear_outbox(&self, accepted_banks: &[String], accepted_txs: &[String]) -> Result<()> {
        for id in accepted_banks {
            self.conn
                .execute("DELETE FROM outbox WHERE id = ?1", [format!("pb:{id}")])
                .map_err(db_err)?;
            self.conn
                .execute(
                    "UPDATE piggy_banks SET pending_sync = 0 WHERE id = ?1",
                    [id],
                )
                .map_err(db_err)?;
        }
        for id in accepted_txs {
            self.conn
                .execute("DELETE FROM outbox WHERE id = ?1", [format!("tx:{id}")])
                .map_err(db_err)?;
            self.conn
                .execute(
                    "UPDATE transactions SET pending_sync = 0 WHERE id = ?1",
                    [id],
                )
                .map_err(db_err)?;
        }
        Ok(())
    }

    fn clear_all(&self) -> Result<()> {
        self.conn
            .execute_batch(
                "DELETE FROM piggy_banks; DELETE FROM transactions; DELETE FROM outbox; DELETE FROM meta;",
            )
            .map_err(db_err)?;
        Ok(())
    }
}

#[derive(Debug, Clone)]
struct BankRow {
    id: String,
    name: String,
    target_amount: i64,
    initial_balance: i64,
    currency: String,
    plan_amount: i64,
    plan_frequency: String,
    cover_image_key: Option<String>,
    created_at: String,
    updated_at: String,
    deleted_at: Option<String>,
    server_seq: i64,
}

#[derive(Debug, Clone)]
struct TxRow {
    id: String,
    piggy_bank_id: String,
    tx_type: String,
    amount: i64,
    note: Option<String>,
    attachment_key: Option<String>,
    occurred_at: String,
    created_at: String,
    updated_at: String,
    deleted_at: Option<String>,
    server_seq: i64,
}

fn bank_payload(row: &BankRow) -> Value {
    json!({
        "id": row.id,
        "name": row.name,
        "target_amount": row.target_amount,
        "initial_balance": row.initial_balance,
        "currency": row.currency,
        "plan_amount": row.plan_amount,
        "plan_frequency": row.plan_frequency,
        "cover_image_key": row.cover_image_key,
        "client_created_at": row.created_at,
        "client_updated_at": row.updated_at,
        "deleted_at": row.deleted_at,
    })
}

fn tx_payload(row: &TxRow) -> Value {
    json!({
        "id": row.id,
        "piggy_bank_id": row.piggy_bank_id,
        "tx_type": row.tx_type,
        "amount": row.amount,
        "note": row.note,
        "attachment_key": row.attachment_key,
        "occurred_at": row.occurred_at,
        "client_updated_at": row.updated_at,
        "deleted_at": row.deleted_at,
    })
}

/// Splits the outbox into one push payload. The server refuses a batch above
/// `MAX_SYNC_BATCH_SIZE` wholesale, so send a prefix and let the next sync carry the rest.
fn build_push_batch(rows: &[(String, String, String)]) -> (Vec<Value>, Vec<Value>) {
    let mut banks = Vec::new();
    let mut txs = Vec::new();
    for (_, entity, payload) in rows.iter().take(MAX_SYNC_BATCH_SIZE) {
        let value: Value = serde_json::from_str(payload).unwrap_or(Value::Null);
        if entity == "piggy_bank" {
            banks.push(value);
        } else {
            txs.push(value);
        }
    }
    (banks, txs)
}

struct Session {
    email: String,
    token: String,
}

#[derive(uniffi::Object)]
pub struct CelenganCore {
    store: Mutex<Store>,
    http: reqwest::Client,
    cookies: Arc<Jar>,
    api_url: Mutex<String>,
    auth_url: String,
    functions_url: String,
    images_dir: String,
    session: Mutex<Option<Session>>,
}

#[uniffi::export(async_runtime = "tokio")]
impl CelenganCore {
    #[uniffi::constructor]
    pub fn new(
        db_path: String,
        api_url: String,
        auth_url: String,
        functions_url: String,
        images_dir: String,
    ) -> Result<Arc<Self>> {
        let store = Store::open(&db_path)?;
        let api_url = if api_url.trim().is_empty() {
            DEFAULT_API_URL.to_string()
        } else {
            api_url
        };
        let stored_api = store.get_meta("api_url").unwrap_or(api_url);
        let session = match (store.get_meta("auth_jwt"), store.get_meta("user_email")) {
            (Some(token), Some(email)) => Some(Session { email, token }),
            _ => None,
        };

        // The Neon session lives in a cookie, and a plain jar dies with the process; replay the
        // saved one so an expired JWT can still be refreshed after the app is closed and reopened.
        let cookies = Arc::new(Jar::default());
        if let (Some(saved), Ok(url)) = (
            store.get_meta("auth_cookie"),
            reqwest::Url::parse(auth_url.trim_end_matches('/')),
        ) {
            for pair in saved.split("||").filter(|p| p.contains('=')) {
                cookies.add_cookie_str(pair, &url);
            }
        }

        let http = reqwest::Client::builder()
            .cookie_provider(cookies.clone())
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|err| CoreError::Network {
                message: err.to_string(),
            })?;

        let _ = std::fs::create_dir_all(&images_dir);

        Ok(Arc::new(Self {
            store: Mutex::new(store),
            http,
            cookies,
            api_url: Mutex::new(stored_api),
            auth_url,
            functions_url: functions_url.trim_end_matches('/').to_string(),
            images_dir,
            session: Mutex::new(session),
        }))
    }

    pub fn api_url(&self) -> String {
        self.api_url.lock().unwrap().clone()
    }

    pub fn set_api_url(&self, url: String) -> Result<()> {
        let trimmed = url.trim().trim_end_matches('/').to_string();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidInput {
                message: "URL server tidak boleh kosong".to_string(),
            });
        }
        *self.api_url.lock().unwrap() = trimmed.clone();
        let store = self.store.lock().unwrap();
        store.set_meta("api_url", &trimmed)
    }

    pub fn current_user(&self) -> Option<Account> {
        self.session.lock().unwrap().as_ref().map(|s| Account {
            email: s.email.clone(),
            token_hint: s
                .token
                .chars()
                .take(6)
                .collect::<String>()
                .to_string(),
        })
    }

    pub fn banks(&self) -> Result<Vec<Bank>> {
        self.store.lock().unwrap().banks()
    }

    pub fn transactions(&self) -> Result<Vec<Tx>> {
        self.store.lock().unwrap().transactions()
    }

    pub fn pending_count(&self) -> u32 {
        self.store.lock().unwrap().pending()
    }

    pub fn last_synced_seq(&self) -> i64 {
        self.store.lock().unwrap().last_seq()
    }

    /// Cheap probe so the UI can tell whether another device pushed something, without pulling rows.
    pub async fn remote_latest_seq(&self) -> Result<i64> {
        let token = self.token()?;
        let response = self
            .http
            .get(format!("{}/api/v1/sync/pull", self.api_url()))
            .query(&[
                ("since_seq", self.last_synced_seq().to_string()),
                ("limit", "1".to_string()),
            ])
            .bearer_auth(token)
            .send()
            .await
            .map_err(|err| CoreError::Network {
                message: err.to_string(),
            })?;

        if !response.status().is_success() {
            return Err(CoreError::Server {
                message: format!("cek perubahan gagal ({})", response.status()),
            });
        }

        #[derive(serde::Deserialize)]
        struct SeqProbe {
            #[serde(default)]
            latest_seq: i64,
        }
        let parsed: SeqProbe = response.json().await.map_err(|err| CoreError::Network {
            message: err.to_string(),
        })?;
        Ok(parsed.latest_seq)
    }

    pub fn create_bank(
        &self,
        name: String,
        target_amount: i64,
        initial_balance: i64,
        currency: String,
        plan_amount: i64,
        plan_frequency: PlanKind,
    ) -> Result<Bank> {
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err(CoreError::InvalidInput {
                message: "Nama celengan wajib diisi".to_string(),
            });
        }
        if target_amount < 0 || initial_balance < 0 {
            return Err(CoreError::InvalidInput {
                message: "Nominal tidak boleh negatif".to_string(),
            });
        }

        let now = now_iso();
        let row = BankRow {
            id: Uuid::now_v7().to_string(),
            name,
            target_amount,
            initial_balance,
            currency: if currency.trim().is_empty() {
                "IDR".to_string()
            } else {
                currency
            },
            plan_amount,
            plan_frequency: plan_frequency.as_str().to_string(),
            cover_image_key: None,
            created_at: now.clone(),
            updated_at: now,
            deleted_at: None,
            server_seq: 0,
        };

        let store = self.store.lock().unwrap();
        store.upsert_bank_row(&row, true)?;
        store.enqueue(&format!("pb:{}", row.id), "piggy_bank", bank_payload(&row))?;
        drop(store);
        self.find_bank(&row.id)
    }

    pub fn update_bank(
        &self,
        id: String,
        name: String,
        target_amount: i64,
        initial_balance: i64,
        currency: String,
        plan_amount: i64,
        plan_frequency: PlanKind,
    ) -> Result<Bank> {
        let store = self.store.lock().unwrap();
        let mut row = store
            .find_bank(&id)
            .ok_or_else(|| CoreError::InvalidInput {
                message: "Celengan tidak ditemukan".to_string(),
            })?;
        row.name = name.trim().to_string();
        row.target_amount = target_amount.max(0);
        row.initial_balance = initial_balance.max(0);
        row.currency = currency;
        row.plan_amount = plan_amount.max(0);
        row.plan_frequency = plan_frequency.as_str().to_string();
        row.updated_at = now_iso();
        store.upsert_bank_row(&row, true)?;
        store.enqueue(&format!("pb:{}", row.id), "piggy_bank", bank_payload(&row))?;
        drop(store);
        self.find_bank(&id)
    }

    pub fn delete_bank(&self, id: String) -> Result<()> {
        let store = self.store.lock().unwrap();
        let mut row = store.find_bank(&id).ok_or_else(|| CoreError::InvalidInput {
            message: "Celengan tidak ditemukan".to_string(),
        })?;
        let now = now_iso();
        row.deleted_at = Some(now.clone());
        row.updated_at = now;
        store.upsert_bank_row(&row, true)?;
        store.enqueue(&format!("pb:{}", row.id), "piggy_bank", bank_payload(&row))?;
        store
            .conn
            .execute(
                "UPDATE transactions SET deleted_at = ?1, pending_sync = 1 WHERE piggy_bank_id = ?2 AND deleted_at IS NULL",
                params![row.updated_at, id],
            )
            .map_err(db_err)?;
        // The bank tombstone alone leaves its transactions alive on the server, so queue each
        // tombstone as well; otherwise those rows can never be deleted from another device.
        let tx_ids = {
            let mut stmt = store
                .conn
                .prepare("SELECT id FROM transactions WHERE piggy_bank_id = ?1 AND deleted_at IS NOT NULL")
                .map_err(db_err)?;
            let rows = stmt.query_map([&id], |r| r.get::<_, String>(0)).map_err(db_err)?;
            rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?
        };
        for tx_id in tx_ids {
            if let Some(tx) = store.find_tx(&tx_id) {
                store.enqueue(&format!("tx:{tx_id}"), "transaction", tx_payload(&tx))?;
            }
        }
        Ok(())
    }

    pub fn add_transaction(
        &self,
        bank_id: String,
        kind: TxKind,
        amount: i64,
        note: Option<String>,
        attachment_key: Option<String>,
    ) -> Result<Tx> {
        if amount <= 0 {
            return Err(CoreError::InvalidInput {
                message: "Nominal harus lebih dari 0".to_string(),
            });
        }
        let store = self.store.lock().unwrap();
        if store.find_bank(&bank_id).is_none() {
            return Err(CoreError::InvalidInput {
                message: "Celengan tidak ditemukan".to_string(),
            });
        }
        let now = now_iso();
        let row = TxRow {
            id: Uuid::now_v7().to_string(),
            piggy_bank_id: bank_id,
            tx_type: kind.as_str().to_string(),
            amount,
            note: note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()),
            attachment_key: attachment_key.filter(|k| !k.trim().is_empty()),
            occurred_at: now.clone(),
            created_at: now.clone(),
            updated_at: now,
            deleted_at: None,
            server_seq: 0,
        };
        store.upsert_tx_row(&row, true)?;
        store.enqueue(&format!("tx:{}", row.id), "transaction", tx_payload(&row))?;
        drop(store);
        self.find_tx(&row.id)
    }

    pub fn update_tx_note(&self, id: String, note: Option<String>) -> Result<Tx> {
        let store = self.store.lock().unwrap();
        let mut row = store.find_tx(&id).ok_or_else(|| CoreError::InvalidInput {
            message: "Transaksi tidak ditemukan".to_string(),
        })?;
        row.note = note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        row.updated_at = now_iso();
        store.upsert_tx_row(&row, true)?;
        store.enqueue(&format!("tx:{}", row.id), "transaction", tx_payload(&row))?;
        drop(store);
        self.find_tx(&id)
    }

    pub fn delete_transaction(&self, id: String) -> Result<()> {
        let store = self.store.lock().unwrap();
        let mut row = store.find_tx(&id).ok_or_else(|| CoreError::InvalidInput {
            message: "Transaksi tidak ditemukan".to_string(),
        })?;
        let now = now_iso();
        row.deleted_at = Some(now.clone());
        row.updated_at = now;
        store.upsert_tx_row(&row, true)?;
        store.enqueue(&format!("tx:{}", row.id), "transaction", tx_payload(&row))?;
        Ok(())
    }

    pub fn set_bank_cover(&self, id: String, cover_key: Option<String>) -> Result<Bank> {
        let store = self.store.lock().unwrap();
        let mut row = store.find_bank(&id).ok_or_else(|| CoreError::InvalidInput {
            message: "Celengan tidak ditemukan".to_string(),
        })?;
        row.cover_image_key = cover_key.filter(|k| !k.trim().is_empty());
        row.updated_at = now_iso();
        store.upsert_bank_row(&row, true)?;
        store.enqueue(&format!("pb:{}", row.id), "piggy_bank", bank_payload(&row))?;
        drop(store);
        self.find_bank(&id)
    }

    // Local copy so covers and receipts keep rendering without network (the signed URL expires in an hour).
    pub fn save_local_image(&self, key: String, bytes: Vec<u8>) -> Result<String> {
        let path = self.image_path(&key);
        std::fs::write(&path, bytes).map_err(|err| CoreError::Database {
            message: format!("gagal menyimpan gambar: {err}"),
        })?;
        Ok(path)
    }

    pub fn local_image_path(&self, key: String) -> Option<String> {
        let path = self.image_path(&key);
        if std::path::Path::new(&path).exists() {
            Some(path)
        } else {
            None
        }
    }

    pub async fn upload_image(
        &self,
        folder: String,
        filename: String,
        bytes: Vec<u8>,
        content_type: String,
    ) -> Result<ImageRef> {
        let mut token = self.token()?;
        let folder = if folder.eq_ignore_ascii_case("covers") {
            "covers"
        } else {
            "receipts"
        };
        let safe_name = filename
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' })
            .take(64)
            .collect::<String>();
        let mime = if content_type.trim().is_empty() {
            "application/octet-stream".to_string()
        } else {
            content_type
        };

        // Uploads are the one write a user cannot replay from an outbox, so retry transient
        // failures and renew an expired session before giving up.
        let mut attempt = 0u32;
        let response = loop {
            attempt += 1;
            let part = reqwest::multipart::Part::bytes(bytes.clone())
                .file_name(if safe_name.is_empty() {
                    "photo.jpg".to_string()
                } else {
                    safe_name.clone()
                })
                .mime_str(&mime)
                .map_err(|err| CoreError::InvalidInput {
                    message: err.to_string(),
                })?;
            let form = reqwest::multipart::Form::new()
                .part("file", part)
                .text("folder", folder.to_string());

            let sent = self
                .http
                .post(format!("{}/api/v1/storage/receipts", self.functions_url))
                .bearer_auth(&token)
                .multipart(form)
                .send()
                .await;

            match sent {
                Ok(response) if response.status().is_success() => break response,
                Ok(response)
                    if response.status() == reqwest::StatusCode::UNAUTHORIZED && attempt == 1 =>
                {
                    token = self.refresh_session_token().await?;
                }
                Ok(response) if response.status().is_server_error() && attempt < UPLOAD_ATTEMPTS => {
                    tokio::time::sleep(upload_backoff(attempt)).await;
                }
                Ok(response) => {
                    let status = response.status();
                    let body = response.text().await.unwrap_or_default();
                    return Err(CoreError::Server {
                        message: format!(
                            "unggah gambar gagal ({status}) {}",
                            body.chars().take(160).collect::<String>()
                        ),
                    });
                }
                Err(_err) if attempt < UPLOAD_ATTEMPTS => {
                    tokio::time::sleep(upload_backoff(attempt)).await;
                }
                Err(err) => {
                    return Err(CoreError::Network {
                        message: err.to_string(),
                    });
                }
            }
        };

        let parsed: Value = response.json().await.map_err(|err| CoreError::Network {
            message: err.to_string(),
        })?;
        let key = parsed
            .get("key")
            .and_then(|v| v.as_str())
            .ok_or(CoreError::Server {
                message: "respons unggah tidak memuat key".to_string(),
            })?
            .to_string();
        let url = parsed
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();

        let _ = self.save_local_image(key.clone(), bytes);
        Ok(ImageRef { key, url })
    }

    /// Best-effort removal of a stored object; a missing object is not an error the caller must handle.
    pub async fn delete_image(&self, key: String) -> Result<()> {
        let key = key.trim().to_string();
        if key.is_empty() {
            return Ok(());
        }
        let token = self.token()?;
        let response = self
            .http
            .delete(format!("{}/api/v1/storage/receipts", self.functions_url))
            .query(&[("key", key.as_str())])
            .bearer_auth(token)
            .send()
            .await
            .map_err(|err| CoreError::Network {
                message: err.to_string(),
            })?;

        if response.status().is_success()
            || response.status() == reqwest::StatusCode::NOT_FOUND
        {
            return Ok(());
        }
        Err(CoreError::Server {
            message: format!("hapus gambar gagal ({})", response.status()),
        })
    }

    pub async fn presign_image(&self, key: String) -> Result<String> {
        let token = self.token()?;
        let response = self
            .http
            .get(format!("{}/api/v1/storage/presign", self.functions_url))
            .query(&[("key", key)])
            .bearer_auth(token)
            .send()
            .await
            .map_err(|err| CoreError::Network {
                message: err.to_string(),
            })?;

        if !response.status().is_success() {
            return Err(CoreError::Server {
                message: format!("presign gagal ({})", response.status()),
            });
        }

        let parsed: Value = response.json().await.map_err(|err| CoreError::Network {
            message: err.to_string(),
        })?;
        parsed
            .get("url")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .ok_or(CoreError::Server {
                message: "respons presign tidak memuat url".to_string(),
            })
    }

    pub async fn sign_in(&self, email: String, password: String) -> Result<Account> {
        let email = email.trim().to_lowercase();
        if email.is_empty() || !email.contains('@') {
            return Err(CoreError::InvalidInput {
                message: "Email tidak valid".to_string(),
            });
        }

        if password.trim().is_empty() {
            return self.sign_in_dev(email).await;
        }

        let auth_base = self.auth_url.trim_end_matches('/').to_string();
        if auth_base.is_empty() {
            return Err(CoreError::InvalidInput {
                message: "Auth URL belum dikonfigurasi".to_string(),
            });
        }

        let sign_in_url = format!("{auth_base}/sign-in/email");
        let response = self
            .http
            .post(&sign_in_url)
            .header("Origin", APP_ORIGIN)
            .json(&json!({ "email": email, "password": password }))
            .send()
            .await
            .map_err(|err| CoreError::Network {
                message: err.to_string(),
            })?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(CoreError::Server {
                message: format!("login gagal ({status}) {}", body.chars().take(160).collect::<String>()),
            });
        }

        let token = match self.fetch_auth_jwt(&auth_base).await {
            Some(token) => token,
            None => self.dev_token(&email).await?,
        };

        let store = self.store.lock().unwrap();
        store.set_meta("auth_jwt", &token)?;
        store.set_meta("user_email", &email)?;
        drop(store);

        self.remember_cookies();

        *self.session.lock().unwrap() = Some(Session {
            email: email.clone(),
            token,
        });

        self.current_user().ok_or(CoreError::NotSignedIn)
    }

    pub async fn sign_up(
        &self,
        email: String,
        password: String,
        name: String,
    ) -> Result<Account> {
        let auth_base = self.auth_url.trim_end_matches('/').to_string();
        if auth_base.is_empty() {
            return Err(CoreError::InvalidInput {
                message: "Auth URL belum dikonfigurasi".to_string(),
            });
        }
        let display = if name.trim().is_empty() {
            email.split('@').next().unwrap_or("Penabung").to_string()
        } else {
            name
        };
        let response = self
            .http
            .post(format!("{auth_base}/sign-up/email"))
            .header("Origin", APP_ORIGIN)
            .json(&json!({ "email": email.trim().to_lowercase(), "password": password, "name": display }))
            .send()
            .await
            .map_err(|err| CoreError::Network {
                message: err.to_string(),
            })?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(CoreError::Server {
                message: format!("pendaftaran gagal ({status}) {}", body.chars().take(160).collect::<String>()),
            });
        }

        self.sign_in(email, password).await
    }

    pub async fn sign_out(&self) -> Result<()> {
        let store = self.store.lock().unwrap();
        let _ = store.conn.execute(
            "DELETE FROM meta WHERE key IN ('auth_jwt', 'user_email', 'auth_cookie')",
            [],
        );
        store.clear_all()?;
        drop(store);
        *self.session.lock().unwrap() = None;
        Ok(())
    }

    pub async fn sync(&self) -> Result<SyncReport> {
        let token = self.token()?;
        match self.sync_inner(&token).await {
            Err(CoreError::Unauthorized) => {
                // Neon sessions expire; refresh from the cookie jar (or dev-login) and retry once.
                let fresh = self.refresh_session_token().await?;
                self.sync_inner(&fresh).await
            }
            other => other,
        }
    }

    async fn sync_inner(&self, token: &str) -> Result<SyncReport> {
        let api = self.api_url();

        // Push local outbox first, then pull everything newer than the last cursor.
        let (banks_payload, txs_payload, outbox_ids) = {
            let store = self.store.lock().unwrap();
            let rows = store.outbox_rows()?;
            let (banks, txs) = build_push_batch(&rows);
            (banks, txs, rows.len())
        };

        let mut pushed = 0u32;
        let mut rejected: Vec<String> = Vec::new();
        let mut conflicts: Vec<String> = Vec::new();
        let mut latest_seq = self.last_synced_seq();

        if outbox_ids > 0 {
            let response = self
                .http
                .post(format!("{api}/api/v1/sync/push"))
                .bearer_auth(token)
                .json(&json!({ "piggy_banks": banks_payload, "transactions": txs_payload }))
                .send()
                .await
                .map_err(|err| CoreError::Network {
                    message: err.to_string(),
                })?;

            let status = response.status();
            if status == reqwest::StatusCode::UNAUTHORIZED {
                return Err(CoreError::Unauthorized);
            }
            if !status.is_success() {
                let body = response.text().await.unwrap_or_default();
                return Err(CoreError::Server {
                    message: format!("push gagal ({status}) {}", body.chars().take(160).collect::<String>()),
                });
            }

            #[derive(serde::Deserialize)]
            struct Rejection {
                entity: String,
                id: Uuid,
                reason: String,
                #[serde(default)]
                retryable: bool,
            }

            #[derive(serde::Deserialize)]
            struct PushResponse {
                #[serde(default)]
                accepted_piggy_bank_ids: Vec<Uuid>,
                #[serde(default)]
                accepted_transaction_ids: Vec<Uuid>,
                #[serde(default)]
                rejected: Vec<Rejection>,
                #[serde(default)]
                conflicts: Vec<Value>,
                #[serde(default)]
                latest_seq: i64,
            }

            let parsed: PushResponse = response.json().await.map_err(|err| CoreError::Network {
                message: err.to_string(),
            })?;

            let accepted_banks: Vec<String> =
                parsed.accepted_piggy_bank_ids.iter().map(|id| id.to_string()).collect();
            let accepted_txs: Vec<String> =
                parsed.accepted_transaction_ids.iter().map(|id| id.to_string()).collect();
            pushed = (accepted_banks.len() + accepted_txs.len()) as u32;
            // Keep the pull cursor at the last applied sequence: jumping to the server's current
            // seq here would skip rows written by other devices between our last pull and this push.
            let mut permanent_keys: Vec<String> = Vec::new();
            let mut retryable_keys: Vec<String> = Vec::new();
            for item in &parsed.rejected {
                let prefix = if item.entity == "transaction" { "tx" } else { "pb" };
                let key = format!("{prefix}:{}", item.id);
                if item.retryable {
                    retryable_keys.push(key);
                } else {
                    permanent_keys.push(key);
                }
                rejected.push(item.reason.clone());
            }
            conflicts = parsed
                .conflicts
                .iter()
                .filter_map(|r| r.get("reason").and_then(|v| v.as_str()).map(str::to_string))
                .collect();

            {
                let store = self.store.lock().unwrap();
                store.clear_outbox(&accepted_banks, &accepted_txs)?;
                let parked = store.settle_rejections(&permanent_keys, &retryable_keys)?;
                for key in parked {
                    rejected.push(format!("{key}: dibatalkan setelah {MAX_REJECT_ATTEMPTS} percobaan"));
                }
            }
        }

        let mut pulled = 0u32;
        let mut cursor = latest_seq;
        loop {
            let response = self
                .http
                .get(format!("{api}/api/v1/sync/pull"))
                .query(&[("since_seq", cursor.to_string())])
                .bearer_auth(token)
                .send()
                .await
                .map_err(|err| CoreError::Network {
                    message: err.to_string(),
                })?;

            if !response.status().is_success() {
                let status = response.status();
                return Err(if status == reqwest::StatusCode::UNAUTHORIZED {
                    CoreError::Unauthorized
                } else {
                    CoreError::Server {
                        message: format!("pull gagal ({status})"),
                    }
                });
            }

            let page: SyncPullResponse = response.json().await.map_err(|err| CoreError::Network {
                message: err.to_string(),
            })?;

            {
                let store = self.store.lock().unwrap();
                for bank in &page.piggy_banks {
                    let row = BankRow {
                        id: bank.id.to_string(),
                        name: bank.name.clone(),
                        target_amount: bank.target_amount,
                        initial_balance: bank.initial_balance,
                        currency: bank.currency.clone(),
                        plan_amount: bank.plan_amount,
                        plan_frequency: plan_frequency_str(bank.plan_frequency).to_string(),
                        cover_image_key: bank.cover_image_key.clone(),
                        created_at: iso(bank.created_at),
                        updated_at: iso(bank.updated_at),
                        deleted_at: bank.deleted_at.map(iso),
                        server_seq: bank.server_seq,
                    };
                    store.upsert_bank_row(&row, false)?;
                    pulled += 1;
                }
                for item in &page.transactions {
                    let row = TxRow {
                        id: item.id.to_string(),
                        piggy_bank_id: item.piggy_bank_id.to_string(),
                        tx_type: tx_type_str(item.tx_type).to_string(),
                        amount: item.amount,
                        note: item.note.clone(),
                        attachment_key: item.attachment_key.clone(),
                        occurred_at: iso(item.occurred_at),
                        created_at: iso(item.created_at),
                        updated_at: iso(item.updated_at),
                        deleted_at: item.deleted_at.map(iso),
                        server_seq: item.server_seq,
                    };
                    store.upsert_tx_row(&row, false)?;
                    pulled += 1;
                }
                cursor = page.latest_seq;
                store.set_last_seq(cursor)?;
            }

            if !page.has_more {
                break;
            }
        }

        Ok(SyncReport {
            pushed,
            pulled,
            pending: self.store.lock().unwrap().pending(),
            latest_seq: cursor,
            rejected,
            conflicts,
        })
    }
}

impl CelenganCore {
    fn token(&self) -> Result<String> {
        self.session
            .lock()
            .unwrap()
            .as_ref()
            .map(|s| s.token.clone())
            .ok_or(CoreError::NotSignedIn)
    }

    fn image_path(&self, key: &str) -> String {
        format!("{}/{}", self.images_dir, key.replace('/', "_"))
    }

    async fn refresh_session_token(&self) -> Result<String> {
        let email = {
            let guard = self.session.lock().unwrap();
            guard.as_ref().map(|s| s.email.clone())
        }
        .ok_or(CoreError::NotSignedIn)?;

        let auth_base = self.auth_url.trim_end_matches('/').to_string();
        let token = if auth_base.is_empty() {
            None
        } else {
            self.fetch_auth_jwt(&auth_base).await
        };
        let token = match token {
            Some(token) => token,
            None => self.dev_token(&email).await?,
        };

        {
            let store = self.store.lock().unwrap();
            store.set_meta("auth_jwt", &token)?;
        }
        *self.session.lock().unwrap() = Some(Session {
            email,
            token: token.clone(),
        });
        Ok(token)
    }

    async fn fetch_auth_jwt(&self, auth_base: &str) -> Option<String> {
        let response = self
            .http
            .get(format!("{auth_base}/token"))
            .header("Origin", APP_ORIGIN)
            .send()
            .await
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        let parsed: Value = response.json().await.ok()?;
        let token = parsed
            .get("token")
            .and_then(|v| v.as_str())
            .map(str::to_string)?;
        // The refresh may have rotated the session cookie; keep the saved copy in step.
        self.remember_cookies();
        Some(token)
    }

    /// Persists the auth cookies so a restart can refresh the JWT without a new password sign-in.
    fn remember_cookies(&self) {
        let Ok(url) = reqwest::Url::parse(self.auth_url.trim_end_matches('/')) else {
            return;
        };
        let Some(host) = url.host_str() else {
            return;
        };
        let Some(header) = self.cookies.cookies(&url) else {
            return;
        };
        let Ok(raw) = header.to_str() else {
            return;
        };
        let saved = raw
            .split("; ")
            .filter(|pair| pair.contains('='))
            .map(|pair| format!("{pair}; Domain={host}; Path=/"))
            .collect::<Vec<_>>()
            .join("||");
        if saved.is_empty() {
            return;
        }
        let _ = self.store.lock().unwrap().set_meta("auth_cookie", &saved);
    }

    async fn dev_token(&self, email: &str) -> Result<String> {
        let api = self.api_url();
        let response = self
            .http
            .post(format!("{api}/api/v1/auth/dev-login"))
            .json(&json!({ "email": email }))
            .send()
            .await
            .map_err(|err| CoreError::Network {
                message: err.to_string(),
            })?;
        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(CoreError::Server {
                message: format!("token server gagal ({status}) {}", body.chars().take(160).collect::<String>()),
            });
        }
        let parsed: Value = response.json().await.map_err(|err| CoreError::Network {
            message: err.to_string(),
        })?;
        parsed
            .get("token")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .ok_or(CoreError::Server {
                message: "respons token tidak valid".to_string(),
            })
    }

    async fn sign_in_dev(&self, email: String) -> Result<Account> {
        let token = self.dev_token(&email).await?;
        {
            let store = self.store.lock().unwrap();
            store.set_meta("auth_jwt", &token)?;
            store.set_meta("user_email", &email)?;
        }
        *self.session.lock().unwrap() = Some(Session {
            email: email.clone(),
            token,
        });
        self.current_user().ok_or(CoreError::NotSignedIn)
    }

    fn find_bank(&self, id: &str) -> Result<Bank> {
        self.banks()?
            .into_iter()
            .find(|b| b.id == id)
            .ok_or_else(|| CoreError::InvalidInput {
                message: "Celengan tidak ditemukan".to_string(),
            })
    }

    fn find_tx(&self, id: &str) -> Result<Tx> {
        self.transactions()?
            .into_iter()
            .find(|t| t.id == id)
            .ok_or_else(|| CoreError::InvalidInput {
                message: "Transaksi tidak ditemukan".to_string(),
            })
    }
}

fn iso(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn plan_frequency_str(freq: PlanFrequency) -> &'static str {
    freq.as_str()
}

fn tx_type_str(kind: TxType) -> &'static str {
    match kind {
        TxType::Deposit => "deposit",
        TxType::Withdrawal => "withdrawal",
    }
}

#[allow(dead_code)]
fn parse_ts(value: &str) -> Option<DateTime<Utc>> {
    parse_iso(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_core() -> Arc<CelenganCore> {
        let dir = std::env::temp_dir().join(format!("celengan-core-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("local.db");
        CelenganCore::new(
            path.to_string_lossy().to_string(),
            "http://127.0.0.1:9".to_string(),
            String::new(),
            String::new(),
            dir.join("images").to_string_lossy().to_string(),
        )
        .expect("core")
    }

    #[test]
    fn creating_a_bank_queues_one_mutation() {
        let core = temp_core();
        let bank = core
            .create_bank("Dana Darurat".into(), 1_000_000, 0, "IDR".into(), 0, PlanKind::None)
            .expect("create");

        assert_eq!(bank.name, "Dana Darurat");
        assert!(bank.pending_sync);
        assert_eq!(core.pending_count(), 1);
    }

    #[test]
    fn balance_tracks_deposits_and_withdrawals() {
        let core = temp_core();
        let bank = core
            .create_bank("Motor".into(), 5_000_000, 100_000, "IDR".into(), 0, PlanKind::None)
            .expect("create");

        core.add_transaction(
            bank.id.clone(),
            TxKind::Deposit,
            250_000,
            Some("gajian".into()),
            None,
        )
        .expect("deposit");
        core.add_transaction(bank.id.clone(), TxKind::Withdrawal, 50_000, None, None)
            .expect("withdraw");

        let refreshed = core.banks().expect("banks").into_iter().next().expect("one bank");
        assert_eq!(refreshed.balance, 300_000);
        assert_eq!(refreshed.tx_count, 2);
        assert_eq!(core.pending_count(), 3);
    }

    #[test]
    fn deleting_a_bank_keeps_a_tombstone_payload() {
        let core = temp_core();
        let bank = core
            .create_bank("Laptop".into(), 2_000_000, 0, "IDR".into(), 0, PlanKind::None)
            .expect("create");
        core.delete_bank(bank.id.clone()).expect("delete");

        assert!(core.banks().expect("banks").is_empty());
        let store = core.store.lock().unwrap();
        let payload = store
            .conn
            .query_row(
                "SELECT payload_json FROM outbox WHERE id = ?1",
                [format!("pb:{}", bank.id)],
                |row| row.get::<_, String>(0),
            )
            .expect("payload");
        let value: Value = serde_json::from_str(&payload).expect("json");
        assert!(value.get("deleted_at").map(|v| !v.is_null()).unwrap_or(false));
    }

    #[test]
    fn rejects_blank_names_and_zero_amounts() {
        let core = temp_core();
        assert!(core
            .create_bank("  ".into(), 1000, 0, "IDR".into(), 0, PlanKind::None)
            .is_err());

        let bank = core
            .create_bank("Bensin".into(), 1000, 0, "IDR".into(), 0, PlanKind::None)
            .expect("create");
        assert!(core
            .add_transaction(bank.id, TxKind::Deposit, 0, None, None)
            .is_err());
    }

    #[test]
    fn pulled_row_does_not_clobber_a_newer_pending_local_edit() {
        let core = temp_core();
        let bank = core
            .create_bank("Dana".into(), 1_000_000, 0, "IDR".into(), 0, PlanKind::None)
            .expect("create");
        let local = core.banks().expect("banks").into_iter().next().expect("one");

        // A pull that carries an older copy of the same row must leave the pending edit alone.
        let stale = BankRow {
            name: "server lama".into(),
            updated_at: "2000-01-01T00:00:00.000Z".into(),
            server_seq: 7,
            ..BankRow {
                id: local.id.clone(),
                name: local.name.clone(),
                target_amount: local.target_amount,
                initial_balance: local.initial_balance,
                currency: local.currency.clone(),
                plan_amount: local.plan_amount,
                plan_frequency: local.plan_frequency.as_str().to_string(),
                cover_image_key: local.cover_image_key.clone(),
                created_at: local.created_at.clone(),
                updated_at: local.updated_at.clone(),
                deleted_at: None,
                server_seq: 0,
            }
        };
        core.store.lock().unwrap().upsert_bank_row(&stale, false).expect("upsert");

        let after = core.banks().expect("banks").into_iter().next().expect("one");
        assert_eq!(after.name, local.name);
        assert!(after.pending_sync, "pending edit must survive a stale pull");
        assert_eq!(core.pending_count(), 1);

        // A newer server copy still wins, and clears the pending flag.
        let fresh = BankRow {
            name: "server baru".into(),
            updated_at: "2999-01-01T00:00:00.000Z".into(),
            ..stale.clone()
        };
        core.store.lock().unwrap().upsert_bank_row(&fresh, false).expect("upsert");
        let final_row = core.banks().expect("banks").into_iter().next().expect("one");
        assert_eq!(final_row.name, "server baru");
        assert!(!final_row.pending_sync);
        let _ = bank;
    }

    #[test]
    fn permanent_rejection_drops_the_queued_mutation() {
        let core = temp_core();
        let bank = core
            .create_bank("Palsu".into(), 1_000_000, 0, "IDR".into(), 0, PlanKind::None)
            .expect("create");
        assert_eq!(core.pending_count(), 1);

        let parked = core
            .store
            .lock()
            .unwrap()
            .settle_rejections(&[format!("pb:{}", bank.id)], &[])
            .expect("settle");

        assert!(parked.is_empty());
        assert_eq!(core.pending_count(), 0, "a permanent rejection must not be retried");
        let after = core.banks().expect("banks").into_iter().next().expect("one");
        assert!(!after.pending_sync);
    }

    #[test]
    fn retryable_rejection_is_retried_then_given_up() {
        let core = temp_core();
        let bank = core
            .create_bank("Kuota".into(), 1_000_000, 0, "IDR".into(), 0, PlanKind::None)
            .expect("create");
        let key = format!("pb:{}", bank.id);

        for _ in 1..MAX_REJECT_ATTEMPTS {
            let parked = core
                .store
                .lock()
                .unwrap()
                .settle_rejections(&[], &[key.clone()])
                .expect("settle");
            assert!(parked.is_empty());
            assert_eq!(core.pending_count(), 1, "retryable rejection keeps the row queued");
        }

        let parked = core
            .store
            .lock()
            .unwrap()
            .settle_rejections(&[], &[key.clone()])
            .expect("settle");
        assert_eq!(parked, vec![key]);
        assert_eq!(core.pending_count(), 0, "attempt cap stops the loop");
    }

    fn temp_core_with_auth(auth_url: &str) -> Arc<CelenganCore> {
        let dir = std::env::temp_dir().join(format!("celengan-core-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        CelenganCore::new(
            dir.join("local.db").to_string_lossy().to_string(),
            "http://127.0.0.1:9".to_string(),
            auth_url.to_string(),
            String::new(),
            dir.join("images").to_string_lossy().to_string(),
        )
        .expect("core")
    }

    #[test]
    fn saved_session_cookie_is_replayed_after_a_restart() {
        let auth = "https://auth.example.test";
        let url = reqwest::Url::parse(auth).expect("url");
        let core = temp_core_with_auth(auth);
        let path = core
            .store
            .lock()
            .unwrap()
            .conn
            .path()
            .expect("path")
            .to_string();

        core.cookies
            .add_cookie_str("better-auth.session_token=abc123; Domain=auth.example.test; Path=/", &url);
        core.remember_cookies();
        drop(core);

        let reopened = CelenganCore::new(
            path,
            "http://127.0.0.1:9".to_string(),
            auth.to_string(),
            String::new(),
            std::env::temp_dir().to_string_lossy().to_string(),
        )
        .expect("reopen");
        let header = reopened
            .cookies
            .cookies(&url)
            .expect("cookie replayed from meta");
        assert_eq!(header.to_str().expect("header"), "better-auth.session_token=abc123");
    }

    #[test]
    fn deleting_a_bank_queues_tombstones_for_its_transactions() {
        let core = temp_core();
        let bank = core
            .create_bank("Mobil".into(), 5_000_000, 0, "IDR".into(), 0, PlanKind::None)
            .expect("create");
        let tx = core
            .add_transaction(bank.id.clone(), TxKind::Deposit, 100_000, None, None)
            .expect("deposit");
        core.delete_bank(bank.id.clone()).expect("delete");

        let payload = core
            .store
            .lock()
            .unwrap()
            .conn
            .query_row(
                "SELECT payload_json FROM outbox WHERE id = ?1",
                [format!("tx:{}", tx.id)],
                |row| row.get::<_, String>(0),
            )
            .expect("queued tombstone");
        let value: Value = serde_json::from_str(&payload).expect("json");
        assert!(
            value.get("deleted_at").map(|v| !v.is_null()).unwrap_or(false),
            "the transaction tombstone must reach the server"
        );
    }

    #[test]
    fn push_batch_is_capped_like_the_server_batch_limit() {
        let mut rows = Vec::new();
        for i in 0..(MAX_SYNC_BATCH_SIZE + 20) {
            let entity = if i % 2 == 0 { "piggy_bank" } else { "transaction" };
            rows.push((
                format!("{entity}:{i}"),
                entity.to_string(),
                format!("{{\"id\":\"{i}\"}}"),
            ));
        }

        let (banks, txs) = build_push_batch(&rows);
        assert_eq!(banks.len() + txs.len(), MAX_SYNC_BATCH_SIZE);
    }

    #[test]
    fn outbox_attempts_column_survives_reopen() {
        let core = temp_core();
        let bank = core
            .create_bank("Ulang".into(), 1_000_000, 0, "IDR".into(), 0, PlanKind::None)
            .expect("create");
        let path = core
            .store
            .lock()
            .unwrap()
            .conn
            .path()
            .expect("path")
            .to_string();
        core.store
            .lock()
            .unwrap()
            .settle_rejections(&[], &[format!("pb:{}", bank.id)])
            .expect("settle");
        drop(core);

        let reopened = Store::open(&path).expect("reopen");
        let attempts: i64 = reopened
            .conn
            .query_row("SELECT attempts FROM outbox", [], |row| row.get(0))
            .expect("attempts");
        assert_eq!(attempts, 1);
    }
}
