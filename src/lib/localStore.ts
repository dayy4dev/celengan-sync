import { Capacitor } from "@capacitor/core";
import { CapacitorSQLite } from "@capacitor-community/sqlite";
import type {
  OutboxMutation,
  PiggyBank,
  PlanFrequency,
  TransactionItem,
  TxType,
} from "./types";

const IDB_NAME = "celengan_sync_db";
const IDB_VERSION = 1;
const SQLITE_DB = "celengan_sync_native";

let sqliteReadyPromise: Promise<void> | null = null;

function isNative(): boolean {
  return Capacitor.isNativePlatform();
}

async function ensureSqlite(): Promise<void> {
  if (sqliteReadyPromise) return sqliteReadyPromise;
  sqliteReadyPromise = (async () => {
    try {
      const openRes = await CapacitorSQLite.isDBOpen({ database: SQLITE_DB });
      if (!openRes.result) {
        await CapacitorSQLite.createConnection({
          database: SQLITE_DB,
          encrypted: false,
          mode: "no-encryption",
          version: 1,
          readonly: false,
        });
        await CapacitorSQLite.open({ database: SQLITE_DB });
      }
    } catch {
      await CapacitorSQLite.createConnection({
        database: SQLITE_DB,
        encrypted: false,
        mode: "no-encryption",
        version: 1,
        readonly: false,
      }).catch(() => {});
      await CapacitorSQLite.open({ database: SQLITE_DB });
    }

    await CapacitorSQLite.execute({
      database: SQLITE_DB,
      statements: `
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
      `,
    });
  })();
  return sqliteReadyPromise;
}

function openIdb(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open(IDB_NAME, IDB_VERSION);
    req.onupgradeneeded = () => {
      const db = req.result;
      if (!db.objectStoreNames.contains("piggy_banks")) {
        db.createObjectStore("piggy_banks", { keyPath: "id" });
      }
      if (!db.objectStoreNames.contains("transactions")) {
        db.createObjectStore("transactions", { keyPath: "id" });
      }
      if (!db.objectStoreNames.contains("outbox")) {
        db.createObjectStore("outbox", { keyPath: "id" });
      }
      if (!db.objectStoreNames.contains("meta")) {
        db.createObjectStore("meta", { keyPath: "key" });
      }
    };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
}

async function getAllIdb<T>(storeName: string): Promise<T[]> {
  const db = await openIdb();
  return new Promise((resolve, reject) => {
    const tx = db.transaction(storeName, "readonly");
    const req = tx.objectStore(storeName).getAll();
    req.onsuccess = () => resolve(req.result as T[]);
    req.onerror = () => reject(req.error);
  });
}

async function putIdb(storeName: string, value: unknown): Promise<void> {
  const db = await openIdb();
  return new Promise((resolve, reject) => {
    const tx = db.transaction(storeName, "readwrite");
    tx.objectStore(storeName).put(value);
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error);
  });
}

export async function getMeta<T>(key: string): Promise<T | null> {
  if (isNative()) {
    await ensureSqlite();
    const res = await CapacitorSQLite.query({
      database: SQLITE_DB,
      statement: "SELECT value_json FROM meta WHERE key = ?",
      values: [key],
    });
    const row = res.values?.[0] as { value_json?: string } | undefined;
    return row?.value_json ? (JSON.parse(row.value_json) as T) : null;
  }

  const db = await openIdb();
  return new Promise((resolve, reject) => {
    const tx = db.transaction("meta", "readonly");
    const req = tx.objectStore("meta").get(key);
    req.onsuccess = () => {
      const row = req.result as { key: string; value: T } | undefined;
      resolve(row ? row.value : null);
    };
    req.onerror = () => reject(req.error);
  });
}

export async function setMeta<T>(key: string, value: T): Promise<void> {
  if (isNative()) {
    await ensureSqlite();
    await CapacitorSQLite.run({
      database: SQLITE_DB,
      statement:
        "INSERT OR REPLACE INTO meta (key, value_json) VALUES (?, ?)",
      values: [key, JSON.stringify(value)],
    });
    return;
  }
  await putIdb("meta", { key, value });
}

export async function loadLocalState(): Promise<{
  piggyBanks: PiggyBank[];
  transactions: TransactionItem[];
  outbox: OutboxMutation[];
  lastSyncedSeq: number;
}> {
  if (isNative()) {
    await ensureSqlite();
    const [bankRes, txRes, outboxRes, seq] = await Promise.all([
      CapacitorSQLite.query({
        database: SQLITE_DB,
        statement: "SELECT * FROM piggy_banks",
        values: [],
      }),
      CapacitorSQLite.query({
        database: SQLITE_DB,
        statement: "SELECT * FROM transactions",
        values: [],
      }),
      CapacitorSQLite.query({
        database: SQLITE_DB,
        statement: "SELECT * FROM outbox",
        values: [],
      }),
      getMeta<number>("last_synced_seq"),
    ]);

    const piggyBanks: PiggyBank[] = (bankRes.values ?? []).map((r) => ({
      id: String(r.id),
      name: String(r.name),
      target_amount: Number(r.target_amount),
      initial_balance: Number(r.initial_balance),
      currency: String(r.currency ?? "IDR"),
      plan_amount: Number(r.plan_amount ?? 0),
      plan_frequency: (r.plan_frequency ?? "none") as PlanFrequency,
      cover_image_key: r.cover_image_key ? String(r.cover_image_key) : null,
      created_at: String(r.created_at),
      updated_at: String(r.updated_at),
      deleted_at: r.deleted_at ? String(r.deleted_at) : null,
      server_seq: Number(r.server_seq ?? 0),
      pending_sync: Boolean(r.pending_sync),
    }));

    const transactions: TransactionItem[] = (txRes.values ?? []).map((r) => ({
      id: String(r.id),
      piggy_bank_id: String(r.piggy_bank_id),
      tx_type: String(r.tx_type) as TxType,
      amount: Number(r.amount),
      note: r.note ? String(r.note) : null,
      attachment_key: r.attachment_key ? String(r.attachment_key) : null,
      occurred_at: String(r.occurred_at),
      created_at: String(r.created_at),
      updated_at: String(r.updated_at),
      deleted_at: r.deleted_at ? String(r.deleted_at) : null,
      server_seq: Number(r.server_seq ?? 0),
      pending_sync: Boolean(r.pending_sync),
    }));

    const outbox: OutboxMutation[] = (outboxRes.values ?? []).map((r) => ({
      id: String(r.id),
      entity: String(r.entity) as "piggy_bank" | "transaction",
      payload: JSON.parse(String(r.payload_json)) as Record<string, unknown>,
      queued_at: String(r.queued_at),
    }));

    return {
      piggyBanks,
      transactions,
      outbox,
      lastSyncedSeq: seq ?? 0,
    };
  }

  const [piggyBanks, transactions, outbox, seq] = await Promise.all([
    getAllIdb<PiggyBank>("piggy_banks"),
    getAllIdb<TransactionItem>("transactions"),
    getAllIdb<OutboxMutation>("outbox"),
    getMeta<number>("last_synced_seq"),
  ]);

  return {
    piggyBanks,
    transactions,
    outbox,
    lastSyncedSeq: seq ?? 0,
  };
}

function buildBankMutationPayload(bank: PiggyBank): Record<string, unknown> {
  return {
    id: bank.id,
    name: bank.name,
    target_amount: bank.target_amount,
    initial_balance: bank.initial_balance,
    currency: bank.currency ?? "IDR",
    plan_amount: bank.plan_amount ?? 0,
    plan_frequency: bank.plan_frequency ?? "none",
    cover_image_key: bank.cover_image_key ?? null,
    client_created_at: bank.created_at,
    client_updated_at: bank.updated_at,
    deleted_at: bank.deleted_at,
  };
}

function buildTxMutationPayload(item: TransactionItem): Record<string, unknown> {
  return {
    id: item.id,
    piggy_bank_id: item.piggy_bank_id,
    tx_type: item.tx_type,
    amount: item.amount,
    note: item.note,
    attachment_key: item.attachment_key,
    occurred_at: item.occurred_at,
    client_updated_at: item.updated_at,
    deleted_at: item.deleted_at,
  };
}

async function upsertBankSqlite(bank: PiggyBank, pending: boolean): Promise<void> {
  await CapacitorSQLite.run({
    database: SQLITE_DB,
    statement: `
      INSERT OR REPLACE INTO piggy_banks
        (id, name, target_amount, initial_balance, currency, plan_amount, plan_frequency, cover_image_key, created_at, updated_at, deleted_at, server_seq, pending_sync)
      VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
    `,
    values: [
      bank.id,
      bank.name,
      bank.target_amount,
      bank.initial_balance,
      bank.currency ?? "IDR",
      bank.plan_amount ?? 0,
      bank.plan_frequency ?? "none",
      bank.cover_image_key ?? null,
      bank.created_at ?? bank.updated_at,
      bank.updated_at,
      bank.deleted_at,
      bank.server_seq ?? 0,
      pending ? 1 : 0,
    ],
  });
}

async function upsertTxSqlite(item: TransactionItem, pending: boolean): Promise<void> {
  await CapacitorSQLite.run({
    database: SQLITE_DB,
    statement: `
      INSERT OR REPLACE INTO transactions
        (id, piggy_bank_id, tx_type, amount, note, attachment_key, occurred_at, created_at, updated_at, deleted_at, server_seq, pending_sync)
      VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
    `,
    values: [
      item.id,
      item.piggy_bank_id,
      item.tx_type,
      item.amount,
      item.note,
      item.attachment_key,
      item.occurred_at,
      item.created_at,
      item.updated_at ?? item.created_at,
      item.deleted_at,
      item.server_seq ?? 0,
      pending ? 1 : 0,
    ],
  });
}

export async function savePiggyBankLocal(bank: PiggyBank): Promise<void> {
  const payload = buildBankMutationPayload(bank);
  const queuedAt = new Date().toISOString();

  if (isNative()) {
    await ensureSqlite();
    await upsertBankSqlite(bank, true);
    await CapacitorSQLite.run({
      database: SQLITE_DB,
      statement:
        "INSERT OR REPLACE INTO outbox (id, entity, payload_json, queued_at) VALUES (?, ?, ?, ?)",
      values: [`pb:${bank.id}`, "piggy_bank", JSON.stringify(payload), queuedAt],
    });
    return;
  }

  await putIdb("piggy_banks", bank);
  await putIdb("outbox", {
    id: `pb:${bank.id}`,
    entity: "piggy_bank",
    payload,
    queued_at: queuedAt,
  } satisfies OutboxMutation);
}

export async function saveTransactionLocal(item: TransactionItem): Promise<void> {
  const payload = buildTxMutationPayload(item);
  const queuedAt = new Date().toISOString();

  if (isNative()) {
    await ensureSqlite();
    await upsertTxSqlite(item, true);
    await CapacitorSQLite.run({
      database: SQLITE_DB,
      statement:
        "INSERT OR REPLACE INTO outbox (id, entity, payload_json, queued_at) VALUES (?, ?, ?, ?)",
      values: [`tx:${item.id}`, "transaction", JSON.stringify(payload), queuedAt],
    });
    return;
  }

  await putIdb("transactions", item);
  await putIdb("outbox", {
    id: `tx:${item.id}`,
    entity: "transaction",
    payload,
    queued_at: queuedAt,
  } satisfies OutboxMutation);
}

export async function clearOutboxIds(
  bankIds: string[],
  txIds: string[],
): Promise<void> {
  if (isNative()) {
    await ensureSqlite();
    for (const id of bankIds) {
      await CapacitorSQLite.run({
        database: SQLITE_DB,
        statement: "DELETE FROM outbox WHERE id = ?",
        values: [`pb:${id}`],
      });
      await CapacitorSQLite.run({
        database: SQLITE_DB,
        statement: "UPDATE piggy_banks SET pending_sync = 0 WHERE id = ?",
        values: [id],
      });
    }
    for (const id of txIds) {
      await CapacitorSQLite.run({
        database: SQLITE_DB,
        statement: "DELETE FROM outbox WHERE id = ?",
        values: [`tx:${id}`],
      });
      await CapacitorSQLite.run({
        database: SQLITE_DB,
        statement: "UPDATE transactions SET pending_sync = 0 WHERE id = ?",
        values: [id],
      });
    }
    return;
  }

  const db = await openIdb();
  return new Promise((resolve, reject) => {
    const tx = db.transaction(["outbox", "piggy_banks", "transactions"], "readwrite");
    const outboxStore = tx.objectStore("outbox");
    const bankStore = tx.objectStore("piggy_banks");
    const txStore = tx.objectStore("transactions");

    for (const id of bankIds) {
      outboxStore.delete(`pb:${id}`);
      const req = bankStore.get(id);
      req.onsuccess = () => {
        if (req.result) {
          bankStore.put({ ...req.result, pending_sync: false });
        }
      };
    }

    for (const id of txIds) {
      outboxStore.delete(`tx:${id}`);
      const req = txStore.get(id);
      req.onsuccess = () => {
        if (req.result) {
          txStore.put({ ...req.result, pending_sync: false });
        }
      };
    }

    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error);
  });
}

export async function applyPulledRecords(
  banks: PiggyBank[],
  transactions: TransactionItem[],
  latestSeq: number,
): Promise<void> {
  if (isNative()) {
    await ensureSqlite();
    for (const bank of banks) {
      await upsertBankSqlite(bank, false);
    }
    for (const item of transactions) {
      await upsertTxSqlite(item, false);
    }
    await setMeta("last_synced_seq", latestSeq);
    return;
  }

  const db = await openIdb();
  return new Promise((resolve, reject) => {
    const tx = db.transaction(["piggy_banks", "transactions", "meta"], "readwrite");
    const bankStore = tx.objectStore("piggy_banks");
    const txStore = tx.objectStore("transactions");
    const metaStore = tx.objectStore("meta");

    for (const bank of banks) {
      bankStore.put({ ...bank, pending_sync: false });
    }
    for (const item of transactions) {
      txStore.put({ ...item, pending_sync: false });
    }
    metaStore.put({ key: "last_synced_seq", value: latestSeq });

    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error);
  });
}

export async function clearAllLocalData(): Promise<void> {
  if (isNative()) {
    await ensureSqlite();
    await CapacitorSQLite.execute({
      database: SQLITE_DB,
      statements: `
        DELETE FROM piggy_banks;
        DELETE FROM transactions;
        DELETE FROM outbox;
        DELETE FROM meta;
      `,
    });
    return;
  }

  const db = await openIdb();
  return new Promise((resolve, reject) => {
    const tx = db.transaction(["piggy_banks", "transactions", "outbox", "meta"], "readwrite");
    tx.objectStore("piggy_banks").clear();
    tx.objectStore("transactions").clear();
    tx.objectStore("outbox").clear();
    tx.objectStore("meta").clear();
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error);
  });
}

export function computeBalance(
  initialBalance: number,
  transactions: TransactionItem[],
): number {
  let balance = initialBalance;
  for (const item of transactions) {
    if (item.deleted_at !== null) continue;
    balance += item.tx_type === "deposit" ? item.amount : -item.amount;
  }
  return balance;
}
