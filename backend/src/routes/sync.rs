use std::{convert::Infallible, time::Duration};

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
    user_id: Uuid,
    updated_at: DateTime<Utc>,
}

#[derive(FromRow)]
struct ExistingTxState {
    user_id: Uuid,
    deleted_at: Option<DateTime<Utc>>,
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

    let mut accepted_piggy_bank_ids = Vec::with_capacity(req.piggy_banks.len());
    let mut accepted_transaction_ids = Vec::with_capacity(req.transactions.len());
    let mut rejected = Vec::new();
    let mut conflicts = Vec::new();
    let mut any_changed = false;

    // Process piggy banks before transactions so newly created banks satisfy FK constraints in the same batch.
    for bank in &req.piggy_banks {
        match apply_piggy_bank_mutation(&mut db_tx, user.id, bank).await? {
            MutationOutcome::Changed => {
                any_changed = true;
                accepted_piggy_bank_ids.push(bank.id);
            }
            MutationOutcome::IdempotentNoop => {
                accepted_piggy_bank_ids.push(bank.id);
            }
            MutationOutcome::StaleDiscarded => {
                accepted_piggy_bank_ids.push(bank.id);
                conflicts.push(SyncRejection {
                    entity: SyncEntityKind::PiggyBank,
                    id: bank.id,
                    reason: STALE_REASON.to_string(),
                });
            }
            MutationOutcome::Rejected(reason) => {
                rejected.push(SyncRejection {
                    entity: SyncEntityKind::PiggyBank,
                    id: bank.id,
                    reason,
                });
            }
        }
    }

    for tx_item in &req.transactions {
        match apply_transaction_mutation(&mut db_tx, user.id, tx_item).await? {
            MutationOutcome::Changed => {
                any_changed = true;
                accepted_transaction_ids.push(tx_item.id);
            }
            MutationOutcome::IdempotentNoop => {
                accepted_transaction_ids.push(tx_item.id);
            }
            MutationOutcome::StaleDiscarded => {
                accepted_transaction_ids.push(tx_item.id);
                conflicts.push(SyncRejection {
                    entity: SyncEntityKind::Transaction,
                    id: tx_item.id,
                    reason: STALE_REASON.to_string(),
                });
            }
            MutationOutcome::Rejected(reason) => {
                rejected.push(SyncRejection {
                    entity: SyncEntityKind::Transaction,
                    id: tx_item.id,
                    reason,
                });
            }
        }
    }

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

enum MutationOutcome {
    Changed,
    IdempotentNoop,
    /// Same entity, but the stored copy is strictly newer: the mutation is dropped.
    StaleDiscarded,
    Rejected(String),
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

async fn apply_piggy_bank_mutation(
    db_tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    m: &PiggyBankMutation,
) -> Result<MutationOutcome, AppError> {
    if let Err(reason) = validate_piggy_bank_mutation(m) {
        return Ok(MutationOutcome::Rejected(reason));
    }

    let trimmed_name = m.name.trim();
    let normalized_currency = m.currency.trim().to_ascii_uppercase();
    let clean_cover_key = m
        .cover_image_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    // Clamp client clock skew so a misconfigured device clock cannot lock future edits.
    let effective_updated_at = m.client_updated_at.min(Utc::now() + ChronoDuration::minutes(5));

    let existing: Option<ExistingBankState> =
        sqlx::query_as("SELECT user_id, updated_at FROM piggy_banks WHERE id = $1")
            .bind(m.id)
            .fetch_optional(&mut **db_tx)
            .await?;

    match existing {
        Some(row) if row.user_id != user_id => Ok(MutationOutcome::Rejected(
            "Piggy bank belongs to another account".to_string(),
        )),
        Some(row) => {
            if effective_updated_at > row.updated_at {
                sqlx::query(
                    "UPDATE piggy_banks
                     SET name = $1,
                         target_amount = $2,
                         initial_balance = $3,
                         currency = $4,
                         plan_amount = $5,
                         plan_frequency = $6,
                         cover_image_key = $7,
                         updated_at = $8,
                         deleted_at = $9,
                         server_seq = nextval('sync_seq')
                     WHERE id = $10 AND user_id = $11",
                )
                .bind(trimmed_name)
                .bind(m.target_amount)
                .bind(m.initial_balance)
                .bind(&normalized_currency)
                .bind(m.plan_amount)
                .bind(m.plan_frequency.as_str())
                .bind(clean_cover_key)
                .bind(effective_updated_at)
                .bind(m.deleted_at)
                .bind(m.id)
                .bind(user_id)
                .execute(&mut **db_tx)
                .await?;
                Ok(MutationOutcome::Changed)
            } else if effective_updated_at == row.updated_at {
                Ok(MutationOutcome::IdempotentNoop)
            } else {
                Ok(MutationOutcome::StaleDiscarded)
            }
        }
        None => {
            if m.deleted_at.is_none() {
                let active_count: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM piggy_banks WHERE user_id = $1 AND deleted_at IS NULL",
                )
                .bind(user_id)
                .fetch_one(&mut **db_tx)
                .await?;

                if active_count >= MAX_ACTIVE_PIGGY_BANKS {
                    return Ok(MutationOutcome::Rejected(format!(
                        "Active piggy bank limit ({MAX_ACTIVE_PIGGY_BANKS}) reached"
                    )));
                }
            }

            let max_allowed_time = Utc::now() + ChronoDuration::minutes(5);
            let effective_created_at = m
                .client_created_at
                .unwrap_or(effective_updated_at)
                .min(max_allowed_time);

            sqlx::query(
                "INSERT INTO piggy_banks
                    (id, user_id, name, target_amount, initial_balance, currency, plan_amount, plan_frequency, cover_image_key, created_at, updated_at, deleted_at, server_seq)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, nextval('sync_seq'))",
            )
            .bind(m.id)
            .bind(user_id)
            .bind(trimmed_name)
            .bind(m.target_amount)
            .bind(m.initial_balance)
            .bind(&normalized_currency)
            .bind(m.plan_amount)
            .bind(m.plan_frequency.as_str())
            .bind(clean_cover_key)
            .bind(effective_created_at)
            .bind(effective_updated_at)
            .bind(m.deleted_at)
            .execute(&mut **db_tx)
            .await?;

            Ok(MutationOutcome::Changed)
        }
    }
}

async fn apply_transaction_mutation(
    db_tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    m: &TransactionMutation,
) -> Result<MutationOutcome, AppError> {
    if let Err(reason) = validate_transaction_mutation(m) {
        return Ok(MutationOutcome::Rejected(reason));
    }

    let owns_bank: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM piggy_banks WHERE id = $1 AND user_id = $2)",
    )
    .bind(m.piggy_bank_id)
    .bind(user_id)
    .fetch_one(&mut **db_tx)
    .await?;

    if !owns_bank {
        return Ok(MutationOutcome::Rejected(
            "Target piggy bank does not exist for this account".to_string(),
        ));
    }

    let clean_note = m
        .note
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let effective_updated_at = m
        .client_updated_at
        .unwrap_or(m.occurred_at)
        .min(Utc::now() + ChronoDuration::minutes(5));

    let existing: Option<ExistingTxState> =
        sqlx::query_as("SELECT user_id, deleted_at, updated_at FROM transactions WHERE id = $1")
            .bind(m.id)
            .fetch_optional(&mut **db_tx)
            .await?;

    match existing {
        Some(row) if row.user_id != user_id => Ok(MutationOutcome::Rejected(
            "Transaction belongs to another account".to_string(),
        )),
        Some(row) => {
            // Amount and tx_type stay immutable; only note and soft-delete tombstone can update via LWW.
            if m.deleted_at.is_some() && row.deleted_at.is_none() {
                sqlx::query(
                    "UPDATE transactions
                     SET deleted_at = $1, updated_at = $2, server_seq = nextval('sync_seq')
                     WHERE id = $3 AND user_id = $4",
                )
                .bind(m.deleted_at)
                .bind(effective_updated_at)
                .bind(m.id)
                .bind(user_id)
                .execute(&mut **db_tx)
                .await?;
                Ok(MutationOutcome::Changed)
            } else if row.deleted_at.is_none() && effective_updated_at > row.updated_at {
                sqlx::query(
                    "UPDATE transactions
                     SET note = $1, updated_at = $2, server_seq = nextval('sync_seq')
                     WHERE id = $3 AND user_id = $4",
                )
                .bind(clean_note)
                .bind(effective_updated_at)
                .bind(m.id)
                .bind(user_id)
                .execute(&mut **db_tx)
                .await?;
                Ok(MutationOutcome::Changed)
            } else if effective_updated_at == row.updated_at {
                Ok(MutationOutcome::IdempotentNoop)
            } else {
                Ok(MutationOutcome::StaleDiscarded)
            }
        }
        None => {
            let clean_attachment = m
                .attachment_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());

            sqlx::query(
                "INSERT INTO transactions
                    (id, user_id, piggy_bank_id, tx_type, amount, note, attachment_key, occurred_at, updated_at, deleted_at, server_seq)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, nextval('sync_seq'))",
            )
            .bind(m.id)
            .bind(user_id)
            .bind(m.piggy_bank_id)
            .bind(m.tx_type.as_i16())
            .bind(m.amount)
            .bind(clean_note)
            .bind(clean_attachment)
            .bind(m.occurred_at)
            .bind(effective_updated_at)
            .bind(m.deleted_at)
            .execute(&mut **db_tx)
            .await?;

            Ok(MutationOutcome::Changed)
        }
    }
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
