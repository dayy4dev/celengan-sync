import { createAuthClient } from "@neon/auth";
import { createRealtimeClient } from "@neon/realtime/client";
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";

const RUST_API = process.env.VITE_RUST_API_URL ?? "http://127.0.0.1:8080";
const NEON_FN =
  process.env.VITE_NEON_FUNCTION_URL ??
  "https://br-gentle-bird-be3hiuzt-api.compute.c-9.us-east-2.aws.neon.tech";
const NEON_AUTH_URL = process.env.NEON_AUTH_BASE_URL!;
const NEON_REALTIME_URL = process.env.NEON_REALTIME_URL!;

assert.ok(NEON_AUTH_URL, "NEON_AUTH_BASE_URL missing");
assert.ok(NEON_REALTIME_URL, "NEON_REALTIME_URL missing");

async function main() {
  console.log("1. Checking Rust backend health + Neon Postgres...");
  const rustHealth = await fetch(`${RUST_API}/health`);
  const rustHealthJson = await rustHealth.json();
  assert.equal(rustHealth.status, 200);
  assert.equal(rustHealthJson.database, "connected");
  console.log("   PASS:", rustHealthJson);

  console.log("2. Checking Neon Function health + Postgres...");
  const fnHealth = await fetch(`${NEON_FN}/api/v1/health`);
  const fnHealthJson = await fnHealth.json();
  assert.equal(fnHealth.status, 200);
  assert.equal(fnHealthJson.database, "connected");
  console.log("   PASS:", fnHealthJson);

  console.log("3. Testing Neon Auth sign-up/sign-in + JWT verification...");
  const unauthRes = await fetch(`${RUST_API}/api/v1/sync/pull`);
  assert.equal(unauthRes.status, 401, "Unauthenticated pull must be rejected");

  // Node fetch lacks browser Origin and cookie jar, so emulate them for Neon Auth calls.
  const authCookies = new Map<string, string>();
  const origFetch = globalThis.fetch;
  globalThis.fetch = async (input: RequestInfo | URL, init?: RequestInit) => {
    const urlStr = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
    if (!urlStr.startsWith(NEON_AUTH_URL)) {
      return origFetch(input, init);
    }
    const headers = new Headers(init?.headers);
    if (!headers.has("Origin")) {
      headers.set("Origin", "http://localhost:4173");
    }
    if (authCookies.size > 0) {
      const cookieStr = Array.from(authCookies.entries())
        .map(([k, v]) => `${k}=${v}`)
        .join("; ");
      headers.set("Cookie", cookieStr);
    }
    const res = await origFetch(input, { ...init, headers });
    const setCookies = res.headers.getSetCookie?.() ?? [];
    for (const raw of setCookies) {
      const [pair] = raw.split(";");
      const eqIdx = pair.indexOf("=");
      if (eqIdx > 0) {
        authCookies.set(pair.slice(0, eqIdx).trim(), pair.slice(eqIdx + 1).trim());
      }
    }
    return res;
  };

  const auth = createAuthClient(NEON_AUTH_URL);
  const testEmail = `e2e-${Date.now()}@example.com`;
  const testPassword = "CelenganTestPassword!2026";
  const signUpRes = await auth.signUp.email({
    email: testEmail,
    password: testPassword,
    name: "E2E Verifier",
  });
  if (signUpRes.error) {
    throw new Error(`Neon Auth signUp failed: ${signUpRes.error.message}`);
  }
  const sessionRes = await auth.getSession();
  const token = sessionRes.data?.session?.token;
  assert.ok(token, "Neon Auth JWT token missing from session");
  globalThis.fetch = origFetch;

  const meRes = await fetch(`${RUST_API}/api/v1/auth/me`, {
    headers: { Authorization: `Bearer ${token}` },
  });
  assert.equal(meRes.status, 200, "Rust backend must accept Neon Auth JWKS JWT");
  const meJson = await meRes.json();
  console.log("   PASS: Neon Auth JWT verified by Rust JWKS, user_id =", meJson.user_id);

  console.log("4. Testing Neon Object Storage upload + presigned download...");
  const receiptBytes = new TextEncoder().encode("E2E receipt proof 12345");
  const form = new FormData();
  form.append(
    "file",
    new Blob([receiptBytes], { type: "text/plain" }),
    "e2e-receipt.txt",
  );
  const uploadRes = await fetch(`${NEON_FN}/api/v1/storage/receipts`, {
    method: "POST",
    headers: { Authorization: `Bearer ${token}` },
    body: form,
  });
  assert.equal(uploadRes.status, 201, "Object storage upload must succeed");
  const uploadJson = (await uploadRes.json()) as { key: string; url: string };
  assert.ok(uploadJson.key && uploadJson.url);

  const downloadRes = await fetch(uploadJson.url);
  assert.equal(downloadRes.status, 200);
  const downloadedText = await downloadRes.text();
  assert.equal(downloadedText, "E2E receipt proof 12345");
  console.log("   PASS: Uploaded and verified presigned download for", uploadJson.key);

  console.log("5. Testing Rust Sync Push (idempotent) + Pull + Neon Function Summary...");
  const bankId = randomUUID();
  const tx1Id = randomUUID();
  const tx2Id = randomUUID();
  const now = new Date().toISOString();

  const pushPayload = {
    piggy_banks: [
      {
        id: bankId,
        name: "E2E Celengan Liburan",
        target_amount: 1000000,
        initial_balance: 100000,
        client_updated_at: now,
        deleted_at: null,
      },
    ],
    transactions: [
      {
        id: tx1Id,
        piggy_bank_id: bankId,
        tx_type: "deposit",
        amount: 50000,
        note: "Setoran uji",
        attachment_key: uploadJson.key,
        occurred_at: now,
        deleted_at: null,
      },
      {
        id: tx2Id,
        piggy_bank_id: bankId,
        tx_type: "withdrawal",
        amount: 20000,
        note: "Tarik uji",
        attachment_key: null,
        occurred_at: now,
        deleted_at: null,
      },
    ],
  };

  const push1 = await fetch(`${RUST_API}/api/v1/sync/push`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${token}`,
    },
    body: JSON.stringify(pushPayload),
  });
  assert.equal(push1.status, 200);
  const push1Json = await push1.json();
  assert.equal(push1Json.rejected.length, 0);

  // Repeat identical push to prove idempotency.
  const push2 = await fetch(`${RUST_API}/api/v1/sync/push`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${token}`,
    },
    body: JSON.stringify(pushPayload),
  });
  assert.equal(push2.status, 200);

  const pullRes = await fetch(`${RUST_API}/api/v1/sync/pull?since_seq=0`, {
    headers: { Authorization: `Bearer ${token}` },
  });
  const pullJson = await pullRes.json();
  assert.equal(pullJson.piggy_banks.length, 1);
  assert.equal(pullJson.transactions.length, 2);

  const summaryRes = await fetch(`${NEON_FN}/api/v1/summary`, {
    headers: { Authorization: `Bearer ${token}` },
  });
  assert.equal(summaryRes.status, 200);
  const summaryJson = await summaryRes.json();
  assert.equal(summaryJson.piggy_banks[0].current_balance, "130000");
  console.log("   PASS: Idempotent sync + shared Postgres balance = Rp130.000");

  console.log("6. Testing Neon Realtime sealed live query...");
  const sealRes = await fetch(`${NEON_FN}/api/v1/realtime/seal`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${token}`,
    },
    body: JSON.stringify({ target: "piggy_banks" }),
  });
  assert.equal(sealRes.status, 200);
  const sealed = await sealRes.json();

  const rtClient = createRealtimeClient({ url: NEON_REALTIME_URL });
  const liveRows = await new Promise<unknown[]>((resolve, reject) => {
    const timer = setTimeout(() => {
      sub.unsubscribe();
      rtClient.close();
      reject(new Error("Neon Realtime subscription timed out after 15s"));
    }, 15_000);

    const sub = rtClient.subscribe(sealed);
    sub.onChange((snapshot) => {
      if (snapshot.status === "error") {
        clearTimeout(timer);
        sub.unsubscribe();
        rtClient.close();
        reject(new Error(`Realtime error: ${snapshot.error.message}`));
        return;
      }
      if (snapshot.status === "live" && Array.isArray(snapshot.data)) {
        clearTimeout(timer);
        sub.unsubscribe();
        rtClient.close();
        resolve(snapshot.data);
      }
    });
  });
  assert.ok(liveRows.length >= 1, "Realtime snapshot must contain the synced piggy bank");
  console.log("   PASS: Neon Realtime live snapshot received", liveRows.length, "row(s)");

  console.log("7. Testing Neon AI Gateway endpoints...");
  const aiModelsRes = await fetch(`${NEON_FN}/api/v1/ai/models`, {
    headers: { Authorization: `Bearer ${token}` },
  });
  assert.equal(aiModelsRes.status, 200);
  const aiModelsJson = (await aiModelsRes.json()) as { data?: Array<{ id: string; enabled: boolean }> };
  assert.ok(Array.isArray(aiModelsJson.data), "AI Gateway /v1/models must return catalog array");

  const aiInsightRes = await fetch(`${NEON_FN}/api/v1/ai/insight`, {
    method: "POST",
    headers: { Authorization: `Bearer ${token}` },
  });
  assert.equal(aiInsightRes.status, 200);
  const aiInsightJson = await aiInsightRes.json();
  console.log(
    "   PASS: AI Gateway models =",
    aiModelsJson.data.length,
    "| insight status =",
    aiInsightJson.available ? "completed" : `graceful (${aiInsightJson.status})`,
  );

  console.log("8. Cleaning up E2E test records and storage object...");
  const delAt = new Date().toISOString();
  await fetch(`${RUST_API}/api/v1/sync/push`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${token}`,
    },
    body: JSON.stringify({
      piggy_banks: [
        {
          id: bankId,
          name: "E2E Celengan Liburan",
          target_amount: 1000000,
          initial_balance: 100000,
          client_updated_at: delAt,
          deleted_at: delAt,
        },
      ],
      transactions: [
        {
          id: tx1Id,
          piggy_bank_id: bankId,
          tx_type: "deposit",
          amount: 50000,
          note: "Setoran uji",
          attachment_key: uploadJson.key,
          occurred_at: now,
          deleted_at: delAt,
        },
        {
          id: tx2Id,
          piggy_bank_id: bankId,
          tx_type: "withdrawal",
          amount: 20000,
          note: "Tarik uji",
          attachment_key: null,
          occurred_at: now,
          deleted_at: delAt,
        },
      ],
    }),
  });
  await fetch(
    `${NEON_FN}/api/v1/storage/receipts?key=${encodeURIComponent(uploadJson.key)}`,
    {
      method: "DELETE",
      headers: { Authorization: `Bearer ${token}` },
    },
  );
  console.log("ALL END-TO-END CHECKS PASSED.");
  process.exit(0);
}

main().catch((err) => {
  console.error("E2E verification failed:", err);
  process.exit(1);
});
