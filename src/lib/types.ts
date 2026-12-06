export type TxType = "deposit" | "withdrawal";
export type PlanFrequency = "none" | "daily" | "weekly" | "monthly";

export interface PiggyBank {
  id: string;
  name: string;
  target_amount: number;
  initial_balance: number;
  currency: string;
  plan_amount: number;
  plan_frequency: PlanFrequency;
  cover_image_key: string | null;
  created_at: string;
  updated_at: string;
  deleted_at: string | null;
  server_seq: number;
  pending_sync?: boolean;
}

export interface TransactionItem {
  id: string;
  piggy_bank_id: string;
  tx_type: TxType;
  amount: number;
  note: string | null;
  attachment_key: string | null;
  occurred_at: string;
  created_at: string;
  updated_at: string;
  deleted_at: string | null;
  server_seq: number;
  pending_sync?: boolean;
}

export interface OutboxMutation {
  id: string;
  entity: "piggy_bank" | "transaction";
  payload: Record<string, unknown>;
  queued_at: string;
}

export interface SyncPushResponse {
  accepted_piggy_bank_ids: string[];
  accepted_transaction_ids: string[];
  rejected: Array<{ entity: string; id: string; reason: string }>;
  latest_seq: number;
}

export interface SyncPullResponse {
  piggy_banks: PiggyBank[];
  transactions: TransactionItem[];
  latest_seq: number;
  has_more: boolean;
}
