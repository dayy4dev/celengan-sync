import type { OutboxMutation, PiggyBank, TransactionItem } from "./types";

const DB_NAME = "celengan_sync_db";
const DB_VERSION = 1;

function openDb(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open(DB_NAME, DB_VERSION);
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

async function getAllFromStore<T>(storeName: string): Promise<T[]> {
  const db = await openDb();
  return new Promise((resolve, reject) => {
    const tx = db.transaction(storeName, "readonly");
    const store = tx.objectStore(storeName);
    const req = store.getAll();
    req.onsuccess = () => resolve(req.result as T[]);
    req.onerror = () => reject(req.error);
  });
}

async function putInStore(storeName: string, value: unknown): Promise<void> {
  const db = await openDb();
  return new Promise((resolve, reject) => {
    const tx = db.transaction(storeName, "readwrite");
    tx.objectStore(storeName).put(value);
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error);
  });
}

export async function getMeta<T>(key: string): Promise<T | null> {
  const db = await openDb();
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
  await putInStore("meta", { key, value });
}

export async function loadLocalState(): Promise<{
  piggyBanks: PiggyBank[];
  transactions: TransactionItem[];
  outbox: OutboxMutation[];
  lastSyncedSeq: number;
}> {
  const [piggyBanks, transactions, outbox, seq] = await Promise.all([
    getAllFromStore<PiggyBank>("piggy_banks"),
    getAllFromStore<TransactionItem>("transactions"),
    getAllFromStore<OutboxMutation>("outbox"),
    getMeta<number>("last_synced_seq"),
  ]);

  return {
    piggyBanks,
    transactions,
    outbox,
    lastSyncedSeq: seq ?? 0,
  };
}

export async function savePiggyBankLocal(bank: PiggyBank): Promise<void> {
  await putInStore("piggy_banks", bank);
  await putInStore("outbox", {
    id: `pb:${bank.id}`,
    entity: "piggy_bank",
    payload: {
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
    },
    queued_at: new Date().toISOString(),
  } satisfies OutboxMutation);
}

export async function saveTransactionLocal(item: TransactionItem): Promise<void> {
  await putInStore("transactions", item);
  await putInStore("outbox", {
    id: `tx:${item.id}`,
    entity: "transaction",
    payload: {
      id: item.id,
      piggy_bank_id: item.piggy_bank_id,
      tx_type: item.tx_type,
      amount: item.amount,
      note: item.note,
      attachment_key: item.attachment_key,
      occurred_at: item.occurred_at,
      client_updated_at: item.updated_at,
      deleted_at: item.deleted_at,
    },
    queued_at: new Date().toISOString(),
  } satisfies OutboxMutation);
}

export async function clearOutboxIds(
  bankIds: string[],
  txIds: string[],
): Promise<void> {
  const db = await openDb();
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
  const db = await openDb();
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
  const db = await openDb();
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
