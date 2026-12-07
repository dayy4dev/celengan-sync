use std::{
    collections::{HashMap, HashSet},
    convert::Infallible,
    time::Duration,
};

use axum::{
    extract::{Query, State},
    response::sse::{Event, KeepAlive, Sse},
    Json,
};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use serde::{Deserialize, Serialize};
use shared::{
    validate_piggy_bank_mutation, validate_transaction_mutation, PiggyBankDto, PiggyBankMutation,
    PlanFrequency, SyncEntityKind, SyncPullResponse, SyncPushRequest, SyncPushResponse,
    SyncRejection, TransactionDto, TransactionMutation, TxType, MAX_ACTIVE_PIGGY_BANKS,
    MAX_SYNC_BATCH_SIZE,
};
use sqlx::{FromRow, Postgres, Transaction};
use tokio_stream::{wrappers::BroadcastStream, Stream, StreamExt};
use uuid::Uuid;

use crate::{auth::AuthUser, error::AppError, state::AppState};

const STALE_REASON: &str = "Versi di server lebih baru; perubahan ini diabaikan";

#[derive(Deserialize)]
pub struct PullQuery {
    pub since_seq: Option<i64>,
    pub limit: Option<i64>,
}

#[derive(FromRow)]
struct PiggyBankRow {
    id: Uuid,
    name: String,
    target_amount: i64,
    initial_balance: i64,
    currency: String,
    plan_amount: i64,
    plan_frequency: String,
    cover_image_key: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    deleted_at: Option<DateTime<Utc>>,
    server_seq: i64,
}

impl TryFrom<PiggyBankRow> for PiggyBankDto {
    type Error = AppError;

    fn try_from(r: PiggyBankRow) -> Result<Self, Self::Error> {
        let plan_frequency = PlanFrequency::from_str(&r.plan_frequency).ok_or_else(|| {
            AppError::Internal(format!("Invalid plan_frequency {} in database", r.plan_frequency))
        })?;
        Ok(Self {
            id: r.id,
            name: r.name,
            target_amount: r.target_amount,
            initial_balance: r.initial_balance,
            currency: r.currency,
            plan_amount: r.plan_amount,
            plan_frequency,
            cover_image_key: r.cover_image_key,
            created_at: r.created_at,
            updated_at: r.updated_at,
            deleted_at: r.deleted_at,
            server_seq: r.server_seq,
        })
    }
}

#[derive(FromRow)]
struct TransactionRow {
    id: Uuid,
    piggy_bank_id: Uuid,
    tx_type: i16,
    amount: i64,
    note: Option<String>,
    attachment_key: Option<String>,
    occurred_at: DateTime<Utc>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    deleted_at: Option<DateTime<Utc>>,
    server_seq: i64,
}

impl TryFrom<TransactionRow> for TransactionDto {
    type Error = AppError;

    fn try_from(r: TransactionRow) -> Result<Self, Self::Error> {
        let tx_type = TxType::from_i16(r.tx_type).ok_or_else(|| {
            AppError::Internal(format!("Invalid tx_type {} in database", r.tx_type))
        })?;
        Ok(Self {
            id: r.id,
            piggy_bank_id: r.piggy_bank_id,
            tx_type,
            amount: r.amount,
            note: r.note,
            attachment_key: r.attachment_key,
            occurred_at: r.occurred_at,
            created_at: r.created_at,
            updated_at: r.updated_at,
            deleted_at: r.deleted_at,
            server_seq: r.server_seq,
        })
    }
}

#[derive(FromRow)]
struct ExistingBankState {
    id: Uuid,
    user_id: Uuid,
    updated_at: DateTime<Utc>,
}

#[derive(FromRow)]
struct ExistingTxState {
    id: Uuid,
    user_id: Uuid,
    deleted_at: Option<DateTime<Utc>>,
    updated_at: DateTime<Utc>,
}

#[derive(Default)]
struct BatchOutcome {
    changed: Vec<Uuid>,
    noop: Vec<Uuid>,
    stale: Vec<Uuid>,
    rejected: Vec<SyncRejection>,
}

impl BatchOutcome {
    /// Ids the client may drop from its outbox: applied, replayed, and LWW losses alike.
    fn accepted(&self) -> Vec<Uuid> {
        let mut ids = Vec::with_capacity(self.changed.len() + self.noop.len() + self.stale.len());
        ids.extend(&self.changed);
        ids.extend(&self.noop);
        ids.extend(&self.stale);
        ids
    }
}

#[derive(Default)]
struct BankWrites {
    inserts: Vec<BankWrite>,
    updates: Vec<BankWrite>,
}

struct BankWrite {
    id: Uuid,
    name: String,
    target_amount: i64,
    initial_balance: i64,
    currency: String,
    plan_amount: i64,
    plan_frequency: String,
    cover_image_key: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    deleted_at: Option<DateTime<Utc>>,
}

#[derive(Default)]
struct TxWrites {
    inserts: Vec<TxWrite>,
    tombstones: Vec<TxTombstone>,
    notes: Vec<TxNote>,
}

struct TxWrite {
    id: Uuid,
    piggy_bank_id: Uuid,
    tx_type: i16,
    amount: i64,
    note: Option<String>,
    attachment_key: Option<String>,
    occurred_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    deleted_at: Option<DateTime<Utc>>,
}

struct TxTombstone {
    id: Uuid,
    deleted_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

struct TxNote {
    id: Uuid,
    note: Option<String>,
    updated_at: DateTime<Utc>,
}

#[derive(Serialize)]
struct SseSyncPayload {
    latest_seq: i64,
}

pub async fn push(
    State(state): State<AppState>,
    user: AuthUser,
    Json(req): Json<SyncPushRequest>,
) -> Result<Json<SyncPushResponse>, AppError> {
    let total_items = req.piggy_banks.len() + req.transactions.len();
    if total_items > MAX_SYNC_BATCH_SIZE {
        return Err(AppError::BadRequest(format!(
            "Batch exceeds maximum of {MAX_SYNC_BATCH_SIZE} mutations"
        )));
    }

    let mut db_tx = state.pool.begin().await?;
    ensure_user_exists(&mut db_tx, &user).await?;

    // Banks first: a transaction may point at a bank created in this same batch.
    let bank_outcome = apply_piggy_bank_batch(&mut db_tx, user.id, &req.piggy_banks).await?;
    let tx_outcome = apply_transaction_batch(&mut db_tx, user.id, &req.transactions).await?;

    let any_changed = !bank_outcome.changed.is_empty() || !tx_outcome.changed.is_empty();
    let accepted_piggy_bank_ids = bank_outcome.accepted();
    let accepted_transaction_ids = tx_outcome.accepted();
    let mut rejected = bank_outcome.rejected;
    rejected.extend(tx_outcome.rejected);
    let mut conflicts: Vec<SyncRejection> = bank_outcome
        .stale
        .into_iter()
        .map(|id| SyncRejection {
            entity: SyncEntityKind::PiggyBank,
            id,
            reason: STALE_REASON.to_string(),
        })
        .collect();
    conflicts.extend(tx_outcome.stale.into_iter().map(|id| SyncRejection {
        entity: SyncEntityKind::Transaction,
        id,
        reason: STALE_REASON.to_string(),
    }));

    let latest_seq = fetch_current_seq(&mut *db_tx).await?;
    db_tx.commit().await?;

    if any_changed {
        state.notify_user(user.id, latest_seq);
    }

    Ok(Json(SyncPushResponse {
        accepted_piggy_bank_ids,
        accepted_transaction_ids,
        rejected,
        conflicts,
        latest_seq,
    }))
}

pub async fn pull(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<PullQuery>,
) -> Result<Json<SyncPullResponse>, AppError> {
    let since_seq = query.since_seq.unwrap_or(0).max(0);
    let limit = query.limit.unwrap_or(500).clamp(1, 1000);
    let fetch_limit = limit + 1;

    let mut bank_rows: Vec<PiggyBankRow> = sqlx::query_as(
        "SELECT id, name, target_amount, initial_balance, currency, plan_amount, plan_frequency, cover_image_key, created_at, updated_at, deleted_at, server_seq
         FROM piggy_banks
         WHERE user_id = $1 AND server_seq > $2
         ORDER BY server_seq ASC
         LIMIT $3",
    )
    .bind(user.id)
    .bind(since_seq)
    .bind(fetch_limit)
    .fetch_all(&state.pool)
    .await?;

    let mut tx_rows: Vec<TransactionRow> = sqlx::query_as(
        "SELECT id, piggy_bank_id, tx_type, amount, note, attachment_key, occurred_at, created_at, updated_at, deleted_at, server_seq
         FROM transactions
         WHERE user_id = $1 AND server_seq > $2
         ORDER BY server_seq ASC
         LIMIT $3",
    )
    .bind(user.id)
    .bind(since_seq)
    .bind(fetch_limit)
    .fetch_all(&state.pool)
    .await?;

    let banks_truncated = bank_rows.len() > limit as usize;
    if banks_truncated {
        bank_rows.truncate(limit as usize);
    }

    let txs_truncated = tx_rows.len() > limit as usize;
    if txs_truncated {
        tx_rows.truncate(limit as usize);
    }

    let has_more = banks_truncated || txs_truncated;

    // If a table hit the page cap, advance cursor only up to the smallest truncated tail
    // so subsequent pulls never skip records from the other table.
    let latest_seq = if has_more {
        let mut caps = Vec::new();
        if banks_truncated {
            if let Some(last) = bank_rows.last() {
                caps.push(last.server_seq);
            }
        }
        if txs_truncated {
            if let Some(last) = tx_rows.last() {
                caps.push(last.server_seq);
            }
        }
        caps.into_iter().min().unwrap_or(since_seq)
    } else {
        let bank_max = bank_rows.last().map(|r| r.server_seq).unwrap_or(since_seq);
        let tx_max = tx_rows.last().map(|r| r.server_seq).unwrap_or(since_seq);
        bank_max.max(tx_max)
    };

    let piggy_banks: Vec<PiggyBankDto> = bank_rows
        .into_iter()
        .map(TryInto::try_into)
        .collect::<Result<Vec<_>, _>>()?;
    let transactions: Vec<TransactionDto> = tx_rows
        .into_iter()
        .map(TryInto::try_into)
        .collect::<Result<Vec<_>, _>>()?;

    Ok(Json(SyncPullResponse {
        piggy_banks,
        transactions,
        latest_seq,
        has_more,
    }))
}

pub async fn events(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, AppError> {
    let current_seq = fetch_current_seq(&state.pool).await?;
    let rx = state.subscribe_user(user.id);

    let initial_payload = serde_json::to_string(&SseSyncPayload {
        latest_seq: current_seq,
    })
    .unwrap_or_else(|_| "{\"latest_seq\":0}".to_string());
    let initial = tokio_stream::once(Ok(Event::default()
        .event("connected")
        .data(initial_payload)));

    let updates = BroadcastStream::new(rx).filter_map(|msg| match msg {
        Ok(seq) => {
            let payload = serde_json::to_string(&SseSyncPayload { latest_seq: seq })
                .unwrap_or_else(|_| "{\"latest_seq\":0}".to_string());
            Some(Ok(Event::default().event("sync_update").data(payload)))
        }
        Err(_) => None,
    });

    let stream = initial.chain(updates);
    Ok(Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(20))
            .text("keep-alive"),
    ))
}

async fn ensure_user_exists(
    db_tx: &mut Transaction<'_, Postgres>,
    user: &AuthUser,
) -> Result<(), AppError> {
    let fallback_email = format!("{}@users.local", user.id);
    let email = user.email.as_deref().unwrap_or(&fallback_email);

    sqlx::query("INSERT INTO users (id, email) VALUES ($1, $2) ON CONFLICT (id) DO NOTHING")
        .bind(user.id)
        .bind(email)
        .execute(&mut **db_tx)
        .await?;

    Ok(())
}

async fn apply_piggy_bank_batch(
    db_tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    mutations: &[PiggyBankMutation],
) -> Result<BatchOutcome, AppError> {
    let mut outcome = BatchOutcome::default();
    if mutations.is_empty() {
        return Ok(outcome);
    }

    let ids: Vec<Uuid> = mutations.iter().map(|m| m.id).collect();
    let existing: Vec<ExistingBankState> =
        sqlx::query_as("SELECT id, user_id, updated_at FROM piggy_banks WHERE id = ANY($1)")
            .bind(&ids)
            .fetch_all(&mut **db_tx)
            .await?;
    let existing: HashMap<Uuid, ExistingBankState> =
        existing.into_iter().map(|row| (row.id, row)).collect();

    // Clamp client clock skew so a misconfigured device clock cannot lock future edits.
    let now_limit = Utc::now() + ChronoDuration::minutes(5);
    let mut writes = BankWrites::default();
    let mut pending_inserts: Vec<BankWrite> = Vec::new();
    let mut seen: HashSet<Uuid> = HashSet::with_capacity(mutations.len());

    for m in mutations {
        if !seen.insert(m.id) {
            continue;
        }
        if let Err(reason) = validate_piggy_bank_mutation(m) {
            outcome.rejected.push(SyncRejection {
                entity: SyncEntityKind::PiggyBank,
                id: m.id,
                reason,
            });
            continue;
        }

        let effective_updated_at = m.client_updated_at.min(now_limit);
        match existing.get(&m.id) {
            Some(row) if row.user_id != user_id => outcome.rejected.push(SyncRejection {
                entity: SyncEntityKind::PiggyBank,
                id: m.id,
                reason: "Piggy bank belongs to another account".to_string(),
            }),
            Some(row) => {
                if effective_updated_at > row.updated_at {
                    writes
                        .updates
                        .push(bank_write(m, effective_updated_at, effective_updated_at));
                    outcome.changed.push(m.id);
                } else if effective_updated_at == row.updated_at {
                    outcome.noop.push(m.id);
                } else {
                    outcome.stale.push(m.id);
                }
            }
            None => pending_inserts.push(bank_write(
                m,
                m.client_created_at.unwrap_or(effective_updated_at).min(now_limit),
                effective_updated_at,
            )),
        }
    }

    if !pending_inserts.is_empty() {
        let mut active: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM piggy_banks WHERE user_id = $1 AND deleted_at IS NULL",
        )
        .bind(user_id)
        .fetch_one(&mut **db_tx)
        .await?;

        for write in pending_inserts {
            // Only live rows consume the quota; tombstones are always accepted.
            if write.deleted_at.is_none() {
                if active >= MAX_ACTIVE_PIGGY_BANKS {
                    outcome.rejected.push(SyncRejection {
                        entity: SyncEntityKind::PiggyBank,
                        id: write.id,
                        reason: format!("Active piggy bank limit ({MAX_ACTIVE_PIGGY_BANKS}) reached"),
                    });
                    continue;
                }
                active += 1;
            }
            outcome.changed.push(write.id);
            writes.inserts.push(write);
        }
    }

    flush_bank_writes(db_tx, user_id, &writes).await?;
    Ok(outcome)
}

fn bank_write(
    m: &PiggyBankMutation,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
) -> BankWrite {
    BankWrite {
        id: m.id,
        name: m.name.trim().to_string(),
        target_amount: m.target_amount,
        initial_balance: m.initial_balance,
        currency: m.currency.trim().to_ascii_uppercase(),
        plan_amount: m.plan_amount,
        plan_frequency: m.plan_frequency.as_str().to_string(),
        cover_image_key: m
            .cover_image_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        created_at,
        updated_at,
        deleted_at: m.deleted_at,
    }
}

async fn flush_bank_writes(
    db_tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    writes: &BankWrites,
) -> Result<(), AppError> {
    if !writes.inserts.is_empty() {
        sqlx::query(
            "INSERT INTO piggy_banks
                (id, user_id, name, target_amount, initial_balance, currency, plan_amount,
                 plan_frequency, cover_image_key, created_at, updated_at, deleted_at, server_seq)
             SELECT u.id, $1, u.name, u.target_amount, u.initial_balance, u.currency, u.plan_amount,
                    u.plan_frequency, u.cover_image_key, u.created_at, u.updated_at, u.deleted_at,
                    nextval('sync_seq')
             FROM unnest($2::uuid[], $3::text[], $4::bigint[], $5::bigint[], $6::text[],
                        $7::bigint[], $8::text[], $9::text[], $10::timestamptz[],
                        $11::timestamptz[], $12::timestamptz[])
                  AS u(id, name, target_amount, initial_balance, currency, plan_amount,
                       plan_frequency, cover_image_key, created_at, updated_at, deleted_at)",
        )
        .bind(user_id)
        .bind(writes.inserts.iter().map(|w| w.id).collect::<Vec<_>>())
        .bind(writes.inserts.iter().map(|w| w.name.clone()).collect::<Vec<_>>())
        .bind(writes.inserts.iter().map(|w| w.target_amount).collect::<Vec<_>>())
        .bind(writes.inserts.iter().map(|w| w.initial_balance).collect::<Vec<_>>())
        .bind(writes.inserts.iter().map(|w| w.currency.clone()).collect::<Vec<_>>())
        .bind(writes.inserts.iter().map(|w| w.plan_amount).collect::<Vec<_>>())
        .bind(writes.inserts.iter().map(|w| w.plan_frequency.clone()).collect::<Vec<_>>())
        .bind(writes.inserts.iter().map(|w| w.cover_image_key.clone()).collect::<Vec<_>>())
        .bind(writes.inserts.iter().map(|w| w.created_at).collect::<Vec<_>>())
        .bind(writes.inserts.iter().map(|w| w.updated_at).collect::<Vec<_>>())
        .bind(writes.inserts.iter().map(|w| w.deleted_at).collect::<Vec<_>>())
        .execute(&mut **db_tx)
        .await?;
    }

    if !writes.updates.is_empty() {
        sqlx::query(
            "UPDATE piggy_banks AS b
             SET name = u.name,
                 target_amount = u.target_amount,
                 initial_balance = u.initial_balance,
                 currency = u.currency,
                 plan_amount = u.plan_amount,
                 plan_frequency = u.plan_frequency,
                 cover_image_key = u.cover_image_key,
                 updated_at = u.updated_at,
                 deleted_at = u.deleted_at,
                 server_seq = nextval('sync_seq')
             FROM unnest($2::uuid[], $3::text[], $4::bigint[], $5::bigint[], $6::text[],
                        $7::bigint[], $8::text[], $9::text[], $10::timestamptz[],
                        $11::timestamptz[])
                  AS u(id, name, target_amount, initial_balance, currency, plan_amount,
                       plan_frequency, cover_image_key, updated_at, deleted_at)
             WHERE b.id = u.id AND b.user_id = $1",
        )
        .bind(user_id)
        .bind(writes.updates.iter().map(|w| w.id).collect::<Vec<_>>())
        .bind(writes.updates.iter().map(|w| w.name.clone()).collect::<Vec<_>>())
        .bind(writes.updates.iter().map(|w| w.target_amount).collect::<Vec<_>>())
        .bind(writes.updates.iter().map(|w| w.initial_balance).collect::<Vec<_>>())
        .bind(writes.updates.iter().map(|w| w.currency.clone()).collect::<Vec<_>>())
        .bind(writes.updates.iter().map(|w| w.plan_amount).collect::<Vec<_>>())
        .bind(writes.updates.iter().map(|w| w.plan_frequency.clone()).collect::<Vec<_>>())
        .bind(writes.updates.iter().map(|w| w.cover_image_key.clone()).collect::<Vec<_>>())
        .bind(writes.updates.iter().map(|w| w.updated_at).collect::<Vec<_>>())
        .bind(writes.updates.iter().map(|w| w.deleted_at).collect::<Vec<_>>())
        .execute(&mut **db_tx)
        .await?;
    }

    Ok(())
}

async fn apply_transaction_batch(
    db_tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    mutations: &[TransactionMutation],
) -> Result<BatchOutcome, AppError> {
    let mut outcome = BatchOutcome::default();
    if mutations.is_empty() {
        return Ok(outcome);
    }

    let bank_ids: Vec<Uuid> = mutations
        .iter()
        .map(|m| m.piggy_bank_id)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let owned: HashSet<Uuid> = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM piggy_banks WHERE id = ANY($1) AND user_id = $2",
    )
    .bind(&bank_ids)
    .bind(user_id)
    .fetch_all(&mut **db_tx)
    .await?
    .into_iter()
    .collect();

    let ids: Vec<Uuid> = mutations.iter().map(|m| m.id).collect();
    let existing: Vec<ExistingTxState> = sqlx::query_as(
        "SELECT id, user_id, deleted_at, updated_at FROM transactions WHERE id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&mut **db_tx)
    .await?;
    let existing: HashMap<Uuid, ExistingTxState> =
        existing.into_iter().map(|row| (row.id, row)).collect();

    let now_limit = Utc::now() + ChronoDuration::minutes(5);
    let mut writes = TxWrites::default();
    let mut seen: HashSet<Uuid> = HashSet::with_capacity(mutations.len());

    for m in mutations {
        if !seen.insert(m.id) {
            continue;
        }
        if let Err(reason) = validate_transaction_mutation(m) {
            outcome.rejected.push(SyncRejection {
                entity: SyncEntityKind::Transaction,
                id: m.id,
                reason,
            });
            continue;
        }
        if !owned.contains(&m.piggy_bank_id) {
            outcome.rejected.push(SyncRejection {
                entity: SyncEntityKind::Transaction,
                id: m.id,
                reason: "Target piggy bank does not exist for this account".to_string(),
            });
            continue;
        }

        let effective_updated_at = m.client_updated_at.unwrap_or(m.occurred_at).min(now_limit);
        let clean_note = m
            .note
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        match existing.get(&m.id) {
            Some(row) if row.user_id != user_id => outcome.rejected.push(SyncRejection {
                entity: SyncEntityKind::Transaction,
                id: m.id,
                reason: "Transaction belongs to another account".to_string(),
            }),
            Some(row) => {
                // Amount and tx_type stay immutable; only note and soft-delete tombstone move via LWW.
                if let Some(deleted_at) = m.deleted_at.filter(|_| row.deleted_at.is_none()) {
                    writes.tombstones.push(TxTombstone {
                        id: m.id,
                        deleted_at,
                        updated_at: effective_updated_at,
                    });
                    outcome.changed.push(m.id);
                } else if row.deleted_at.is_none() && effective_updated_at > row.updated_at {
                    writes.notes.push(TxNote {
                        id: m.id,
                        note: clean_note,
                        updated_at: effective_updated_at,
                    });
                    outcome.changed.push(m.id);
                } else if effective_updated_at == row.updated_at {
                    outcome.noop.push(m.id);
                } else {
                    outcome.stale.push(m.id);
                }
            }
            None => {
                writes.inserts.push(TxWrite {
                    id: m.id,
                    piggy_bank_id: m.piggy_bank_id,
                    tx_type: m.tx_type.as_i16(),
                    amount: m.amount,
                    note: clean_note,
                    attachment_key: m
                        .attachment_key
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                    occurred_at: m.occurred_at,
                    updated_at: effective_updated_at,
                    deleted_at: m.deleted_at,
                });
                outcome.changed.push(m.id);
            }
        }
    }

    flush_tx_writes(db_tx, user_id, &writes).await?;
    Ok(outcome)
}

async fn flush_tx_writes(
    db_tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    writes: &TxWrites,
) -> Result<(), AppError> {
    if !writes.inserts.is_empty() {
        sqlx::query(
            "INSERT INTO transactions
                (id, user_id, piggy_bank_id, tx_type, amount, note, attachment_key, occurred_at,
                 updated_at, deleted_at, server_seq)
             SELECT u.id, $1, u.piggy_bank_id, u.tx_type, u.amount, u.note, u.attachment_key,
                    u.occurred_at, u.updated_at, u.deleted_at, nextval('sync_seq')
             FROM unnest($2::uuid[], $3::uuid[], $4::smallint[], $5::bigint[], $6::text[],
                        $7::text[], $8::timestamptz[], $9::timestamptz[], $10::timestamptz[])
                  AS u(id, piggy_bank_id, tx_type, amount, note, attachment_key, occurred_at,
                       updated_at, deleted_at)",
        )
        .bind(user_id)
        .bind(writes.inserts.iter().map(|w| w.id).collect::<Vec<_>>())
        .bind(writes.inserts.iter().map(|w| w.piggy_bank_id).collect::<Vec<_>>())
        .bind(writes.inserts.iter().map(|w| w.tx_type).collect::<Vec<_>>())
        .bind(writes.inserts.iter().map(|w| w.amount).collect::<Vec<_>>())
        .bind(writes.inserts.iter().map(|w| w.note.clone()).collect::<Vec<_>>())
        .bind(writes.inserts.iter().map(|w| w.attachment_key.clone()).collect::<Vec<_>>())
        .bind(writes.inserts.iter().map(|w| w.occurred_at).collect::<Vec<_>>())
        .bind(writes.inserts.iter().map(|w| w.updated_at).collect::<Vec<_>>())
        .bind(writes.inserts.iter().map(|w| w.deleted_at).collect::<Vec<_>>())
        .execute(&mut **db_tx)
        .await?;
    }

    if !writes.tombstones.is_empty() {
        sqlx::query(
            "UPDATE transactions AS t
             SET deleted_at = u.deleted_at, updated_at = u.updated_at, server_seq = nextval('sync_seq')
             FROM unnest($2::uuid[], $3::timestamptz[], $4::timestamptz[])
                  AS u(id, deleted_at, updated_at)
             WHERE t.id = u.id AND t.user_id = $1",
        )
        .bind(user_id)
        .bind(writes.tombstones.iter().map(|w| w.id).collect::<Vec<_>>())
        .bind(writes.tombstones.iter().map(|w| w.deleted_at).collect::<Vec<_>>())
        .bind(writes.tombstones.iter().map(|w| w.updated_at).collect::<Vec<_>>())
        .execute(&mut **db_tx)
        .await?;
    }

    if !writes.notes.is_empty() {
        sqlx::query(
            "UPDATE transactions AS t
             SET note = u.note, updated_at = u.updated_at, server_seq = nextval('sync_seq')
             FROM unnest($2::uuid[], $3::text[], $4::timestamptz[])
                  AS u(id, note, updated_at)
             WHERE t.id = u.id AND t.user_id = $1",
        )
        .bind(user_id)
        .bind(writes.notes.iter().map(|w| w.id).collect::<Vec<_>>())
        .bind(writes.notes.iter().map(|w| w.note.clone()).collect::<Vec<_>>())
        .bind(writes.notes.iter().map(|w| w.updated_at).collect::<Vec<_>>())
        .execute(&mut **db_tx)
        .await?;
    }

    Ok(())
}

async fn fetch_current_seq<'e, E>(executor: E) -> Result<i64, AppError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    let seq: i64 =
        sqlx::query_scalar("SELECT CASE WHEN is_called THEN last_value ELSE 0 END FROM sync_seq")
            .fetch_one(executor)
            .await?;
    Ok(seq)
}
