use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const MAX_ACTIVE_PIGGY_BANKS: i64 = 50;
pub const MAX_SYNC_BATCH_SIZE: usize = 500;
pub const MAX_PIGGY_BANK_NAME_LEN: usize = 100;
pub const MAX_NOTE_LEN: usize = 250;
pub const MAX_ATTACHMENT_KEY_LEN: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TxType {
    Deposit,
    Withdrawal,
}

impl TxType {
    pub fn as_i16(self) -> i16 {
        match self {
            TxType::Deposit => 1,
            TxType::Withdrawal => -1,
        }
    }

    pub fn from_i16(value: i16) -> Option<Self> {
        match value {
            1 => Some(TxType::Deposit),
            -1 => Some(TxType::Withdrawal),
            _ => None,
        }
    }

    pub fn signed_amount(self, amount: i64) -> i64 {
        match self {
            TxType::Deposit => amount,
            TxType::Withdrawal => -amount,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PlanFrequency {
    #[default]
    None,
    Daily,
    Weekly,
    Monthly,
}

impl PlanFrequency {
    pub fn as_str(self) -> &'static str {
        match self {
            PlanFrequency::None => "none",
            PlanFrequency::Daily => "daily",
            PlanFrequency::Weekly => "weekly",
            PlanFrequency::Monthly => "monthly",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "none" => Some(PlanFrequency::None),
            "daily" => Some(PlanFrequency::Daily),
            "weekly" => Some(PlanFrequency::Weekly),
            "monthly" => Some(PlanFrequency::Monthly),
            _ => None,
        }
    }
}

pub fn default_currency() -> String {
    "IDR".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PiggyBankDto {
    pub id: Uuid,
    pub name: String,
    pub target_amount: i64,
    pub initial_balance: i64,
    #[serde(default = "default_currency")]
    pub currency: String,
    #[serde(default)]
    pub plan_amount: i64,
    #[serde(default)]
    pub plan_frequency: PlanFrequency,
    #[serde(default)]
    pub cover_image_key: Option<String>,
    #[serde(default = "Utc::now")]
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub server_seq: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TransactionDto {
    pub id: Uuid,
    pub piggy_bank_id: Uuid,
    pub tx_type: TxType,
    pub amount: i64,
    pub note: Option<String>,
    #[serde(default)]
    pub attachment_key: Option<String>,
    pub occurred_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    #[serde(default = "Utc::now")]
    pub updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
    pub server_seq: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PiggyBankMutation {
    pub id: Uuid,
    pub name: String,
    pub target_amount: i64,
    pub initial_balance: i64,
    #[serde(default = "default_currency")]
    pub currency: String,
    #[serde(default)]
    pub plan_amount: i64,
    #[serde(default)]
    pub plan_frequency: PlanFrequency,
    #[serde(default)]
    pub cover_image_key: Option<String>,
    #[serde(default)]
    pub client_created_at: Option<DateTime<Utc>>,
    pub client_updated_at: DateTime<Utc>,
    pub deleted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransactionMutation {
    pub id: Uuid,
    pub piggy_bank_id: Uuid,
    pub tx_type: TxType,
    pub amount: i64,
    pub note: Option<String>,
    #[serde(default)]
    pub attachment_key: Option<String>,
    pub occurred_at: DateTime<Utc>,
    #[serde(default)]
    pub client_updated_at: Option<DateTime<Utc>>,
    pub deleted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncPushRequest {
    #[serde(default)]
    pub piggy_banks: Vec<PiggyBankMutation>,
    #[serde(default)]
    pub transactions: Vec<TransactionMutation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SyncEntityKind {
    PiggyBank,
    Transaction,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncRejection {
    pub entity: SyncEntityKind,
    pub id: Uuid,
    pub reason: String,
    /// True when pushing the same mutation again may succeed (e.g. a quota that can free up).
    #[serde(default)]
    pub retryable: bool,
}

impl SyncRejection {
    pub fn permanent(entity: SyncEntityKind, id: Uuid, reason: impl Into<String>) -> Self {
        Self {
            entity,
            id,
            reason: reason.into(),
            retryable: false,
        }
    }

    pub fn retryable(entity: SyncEntityKind, id: Uuid, reason: impl Into<String>) -> Self {
        Self {
            entity,
            id,
            reason: reason.into(),
            retryable: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncPushResponse {
    pub accepted_piggy_bank_ids: Vec<Uuid>,
    pub accepted_transaction_ids: Vec<Uuid>,
    pub rejected: Vec<SyncRejection>,
    /// Accepted (so the client drops its outbox row) but overwritten by a newer server copy.
    #[serde(default)]
    pub conflicts: Vec<SyncRejection>,
    pub latest_seq: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncPullResponse {
    pub piggy_banks: Vec<PiggyBankDto>,
    pub transactions: Vec<TransactionDto>,
    pub latest_seq: i64,
    pub has_more: bool,
}

/// Computes current balance from initial balance and active (non-deleted) transactions.
/// Uses saturating arithmetic to guard against overflow on malformed inputs.
pub fn compute_balance(initial_balance: i64, transactions: &[TransactionDto]) -> i64 {
    transactions
        .iter()
        .filter(|tx| tx.deleted_at.is_none())
        .fold(initial_balance, |acc, tx| {
            acc.saturating_add(tx.tx_type.signed_amount(tx.amount))
        })
}

/// Estimates periods remaining (ceiling division) to reach target_amount from current_balance.
pub fn estimate_periods_remaining(
    current_balance: i64,
    target_amount: i64,
    plan_amount: i64,
    frequency: PlanFrequency,
) -> Option<i64> {
    if frequency == PlanFrequency::None || plan_amount <= 0 || target_amount <= current_balance {
        return None;
    }
    let remaining = target_amount - current_balance;
    Some((remaining + plan_amount - 1) / plan_amount)
}

pub fn validate_piggy_bank_mutation(m: &PiggyBankMutation) -> Result<(), String> {
    let trimmed = m.name.trim();
    if trimmed.is_empty() {
        return Err("Piggy bank name cannot be empty".to_string());
    }
    if trimmed.chars().count() > MAX_PIGGY_BANK_NAME_LEN {
        return Err(format!(
            "Piggy bank name exceeds {MAX_PIGGY_BANK_NAME_LEN} characters"
        ));
    }
    if m.target_amount < 0 {
        return Err("Target amount cannot be negative".to_string());
    }
    if m.initial_balance < 0 {
        return Err("Initial balance cannot be negative".to_string());
    }
    if m.plan_amount < 0 {
        return Err("Plan amount cannot be negative".to_string());
    }
    let currency = m.currency.trim();
    if currency.len() != 3 || !currency.chars().all(|c| c.is_ascii_alphabetic()) {
        return Err("Currency must be a 3-letter ISO code".to_string());
    }
    if let Some(key) = &m.cover_image_key {
        let trimmed_key = key.trim();
        if trimmed_key.len() > MAX_ATTACHMENT_KEY_LEN || trimmed_key.contains("..") {
            return Err("Invalid cover image key".to_string());
        }
    }
    Ok(())
}

pub fn validate_transaction_mutation(m: &TransactionMutation) -> Result<(), String> {
    if m.amount <= 0 {
        return Err("Transaction amount must be greater than zero".to_string());
    }
    if let Some(note) = &m.note {
        if note.chars().count() > MAX_NOTE_LEN {
            return Err(format!("Note exceeds {MAX_NOTE_LEN} characters"));
        }
    }
    if let Some(key) = &m.attachment_key {
        let trimmed = key.trim();
        if trimmed.len() > MAX_ATTACHMENT_KEY_LEN || trimmed.contains("..") {
            return Err("Invalid attachment key".to_string());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balance_ignores_deleted_transactions_and_handles_negative() {
        let now = Utc::now();
        let bank_id = Uuid::new_v4();
        let txs = vec![
            TransactionDto {
                id: Uuid::new_v4(),
                piggy_bank_id: bank_id,
                tx_type: TxType::Deposit,
                amount: 50_000,
                note: None,
                attachment_key: None,
                occurred_at: now,
                created_at: now,
                updated_at: now,
                deleted_at: None,
                server_seq: 1,
            },
            TransactionDto {
                id: Uuid::new_v4(),
                piggy_bank_id: bank_id,
                tx_type: TxType::Withdrawal,
                amount: 200_000,
                note: None,
                attachment_key: None,
                occurred_at: now,
                created_at: now,
                updated_at: now,
                deleted_at: None,
                server_seq: 2,
            },
            TransactionDto {
                id: Uuid::new_v4(),
                piggy_bank_id: bank_id,
                tx_type: TxType::Deposit,
                amount: 999_000,
                note: None,
                attachment_key: None,
                occurred_at: now,
                created_at: now,
                updated_at: now,
                deleted_at: Some(now),
                server_seq: 3,
            },
        ];

        assert_eq!(compute_balance(100_000, &txs), -50_000);
    }

    #[test]
    fn estimate_periods_uses_ceiling_division() {
        assert_eq!(
            estimate_periods_remaining(150_000, 1_000_000, 50_000, PlanFrequency::Daily),
            Some(17)
        );
        assert_eq!(
            estimate_periods_remaining(1_000_000, 1_000_000, 50_000, PlanFrequency::Daily),
            None
        );
        assert_eq!(
            estimate_periods_remaining(0, 100_000, 0, PlanFrequency::Weekly),
            None
        );
    }

    #[test]
    fn validation_rejects_empty_name_and_zero_amount() {
        let now = Utc::now();
        let bad_bank = PiggyBankMutation {
            id: Uuid::new_v4(),
            name: "   ".to_string(),
            target_amount: 100_000,
            initial_balance: 0,
            currency: "IDR".to_string(),
            plan_amount: 0,
            plan_frequency: PlanFrequency::None,
            cover_image_key: None,
            client_created_at: Some(now),
            client_updated_at: now,
            deleted_at: None,
        };
        assert!(validate_piggy_bank_mutation(&bad_bank).is_err());

        let bad_currency = PiggyBankMutation {
            id: Uuid::new_v4(),
            name: "Tabungan USD".to_string(),
            target_amount: 1000,
            initial_balance: 0,
            currency: "US".to_string(),
            plan_amount: 0,
            plan_frequency: PlanFrequency::None,
            cover_image_key: None,
            client_created_at: Some(now),
            client_updated_at: now,
            deleted_at: None,
        };
        assert!(validate_piggy_bank_mutation(&bad_currency).is_err());

        let bad_tx = TransactionMutation {
            id: Uuid::new_v4(),
            piggy_bank_id: Uuid::new_v4(),
            tx_type: TxType::Deposit,
            amount: 0,
            note: None,
            attachment_key: None,
            occurred_at: now,
            client_updated_at: Some(now),
            deleted_at: None,
        };
        assert!(validate_transaction_mutation(&bad_tx).is_err());
    }
}
