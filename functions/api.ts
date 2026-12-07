import { Hono } from "hono";
import { cors } from "hono/cors";
import { Pool } from "pg";
import { attachDatabasePool } from "@neon/functions";
import { createRemoteJWKSet, jwtVerify } from "jose";
import { createRealtime, pgParam, rawSql } from "@neon/realtime/server";
import { Files } from "files-sdk";
import { neon as neonStorage } from "files-sdk/neon";
import { createHash, timingSafeEqual } from "node:crypto";

type EnvVariables = {
  userId: string;
  userUuid: string;
};

const databaseUrl = (process.env.DATABASE_URL ?? "").replace(
  "sslmode=require",
  "sslmode=verify-full",
);
const dbName = (() => {
  try {
    return new URL(databaseUrl).pathname.replace(/^\//, "") || "neondb";
  } catch {
    return "neondb";
  }
})();

// Reuse a single bounded pool across requests on the same Neon Function isolate.
const pool = new Pool({
  connectionString: databaseUrl,
  max: 5,
});
attachDatabasePool(pool);
pool.on("error", (err) => {
  console.error("Postgres pool error:", err.message);
});

let cachedJwks: ReturnType<typeof createRemoteJWKSet> | null = null;
function getJwksAndOrigin(): {
  jwks: ReturnType<typeof createRemoteJWKSet>;
  issuer: string;
} | null {
  const baseUrl = process.env.NEON_AUTH_BASE_URL ?? "";
  const jwksUrl = process.env.NEON_AUTH_JWKS_URL ?? "";
  if (!baseUrl || !jwksUrl) return null;
  if (!cachedJwks) {
    cachedJwks = createRemoteJWKSet(new URL(jwksUrl));
  }
  return { jwks: cachedJwks, issuer: new URL(baseUrl).origin };
}

let cachedRealtime: ReturnType<typeof createRealtime> | null = null;
function getRealtime() {
  if (!cachedRealtime) {
    const secret =
      process.env.NEON_REALTIME_SECRET || process.env.REALTIME_SEALING_SECRET;
    if (!secret) {
      throw new Error("Realtime sealing secret is not set in function environment");
    }
    cachedRealtime = createRealtime({
      secret,
      db: dbName,
      debugMode: process.env.NODE_ENV === "development",
    });
  }
  return cachedRealtime;
}

let cachedReceiptFiles: Files | null = null;
function getReceiptFiles(): Files {
  if (!cachedReceiptFiles) {
    cachedReceiptFiles = new Files({
      adapter: neonStorage({ bucket: "uploads" }),
    });
  }
  return cachedReceiptFiles;
}

// Deterministic UUIDv5 fallback matches backend/src/auth.rs when a JWT sub is non-UUID.
function toUserUuid(sub: string): string {
  const uuidRegex =
    /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
  if (uuidRegex.test(sub)) {
    return sub.toLowerCase();
  }
  const namespaceUrl = Buffer.from(
    "6ba7b8119dad11d180b400c04fd430c8",
    "hex",
  );
  const hash = createHash("sha1")
    .update(Buffer.concat([namespaceUrl, Buffer.from(sub, "utf8")]))
    .digest();
  hash[6] = (hash[6] & 0x0f) | 0x50;
  hash[8] = (hash[8] & 0x3f) | 0x80;
  const hex = hash.subarray(0, 16).toString("hex");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20, 32)}`;
}

async function requireAuth(
  c: { req: { header: (name: string) => string | undefined }; set: (k: "userId" | "userUuid", v: string) => void; json: (data: unknown, status?: number) => Response },
  next: () => Promise<void>,
) {
  const authCfg = getJwksAndOrigin();
  if (!authCfg) {
    return c.json({ error: "Neon Auth is not configured" }, 500);
  }
  const authHeader = c.req.header("authorization");
  if (!authHeader?.toLowerCase().startsWith("bearer ")) {
    return c.json({ error: "Unauthorized" }, 401);
  }
  const token = authHeader.slice(7).trim();
  try {
    const { payload } = await jwtVerify(token, authCfg.jwks, {
      issuer: authCfg.issuer,
    });
    if (!payload.sub) {
      return c.json({ error: "Unauthorized" }, 401);
    }
    c.set("userId", payload.sub);
    c.set("userUuid", toUserUuid(payload.sub));
    await next();
    return;
  } catch {
    // Not a Neon session; a backend-issued token from dev-login is checked below.
  }

  const devSecret = process.env.JWT_SECRET;
  if (devSecret) {
    try {
      const { payload } = await jwtVerify(
        token,
        new TextEncoder().encode(devSecret),
        { algorithms: ["HS256"] },
      );
      if (payload.sub) {
        c.set("userId", payload.sub);
        c.set("userUuid", toUserUuid(payload.sub));
        await next();
        return;
      }
    } catch {
      // fall through to 401
    }
  }

  return c.json({ error: "Unauthorized" }, 401);
}

const app = new Hono<{ Variables: EnvVariables }>();

app.use(
  "*",
  cors({
    origin: "*",
    allowMethods: ["GET", "POST", "DELETE", "OPTIONS"],
    allowHeaders: ["Authorization", "Content-Type"],
  }),
);

app.get("/api/v1/health", async (c) => {
  await pool.query("SELECT 1");
  return c.json({
    status: "ok",
    database: "connected",
    branch: process.env.NEON_BRANCH ?? "unknown",
  });
});

app.get("/api/v1/summary", requireAuth, async (c) => {
  const userUuid = c.get("userUuid");
  const result = await pool.query(
    `SELECT
       pb.id,
       pb.name,
       pb.currency,
       pb.target_amount::text AS target_amount,
       pb.initial_balance::text AS initial_balance,
       (pb.initial_balance + COALESCE(SUM(
         CASE WHEN t.deleted_at IS NULL THEN t.tx_type::bigint * t.amount ELSE 0 END
       ), 0))::text AS current_balance
     FROM piggy_banks pb
     LEFT JOIN transactions t ON t.piggy_bank_id = pb.id
     WHERE pb.user_id = $1 AND pb.deleted_at IS NULL
     GROUP BY pb.id
     ORDER BY pb.updated_at DESC`,
    [userUuid],
  );
  return c.json({ piggy_banks: result.rows });
});

app.post("/api/v1/realtime/seal", requireAuth, async (c) => {
  const userUuid = c.get("userUuid");
  const body = await c.req
    .json<{ target?: string; piggyBankId?: string }>()
    .catch(() => ({} as { target?: string; piggyBankId?: string }));
  const target = body.target ?? "piggy_banks";

  if (target === "piggy_banks") {
    const query = rawSql(
      `SELECT id, name, target_amount, initial_balance, currency, plan_amount, plan_frequency, cover_image_key, created_at, updated_at, deleted_at, server_seq
       FROM piggy_banks
       WHERE user_id = $1
       ORDER BY server_seq DESC
       LIMIT 100`,
      [pgParam.text("uuid", userUuid)],
    );
    const sealed = await getRealtime().seal({ query });
    return c.json(sealed);
  }

  if (target === "transactions") {
    const query = body.piggyBankId
      ? rawSql(
          `SELECT id, piggy_bank_id, tx_type, amount, note, attachment_key, occurred_at, created_at, updated_at, deleted_at, server_seq
           FROM transactions
           WHERE user_id = $1 AND piggy_bank_id = $2
           ORDER BY occurred_at DESC
           LIMIT 200`,
          [pgParam.text("uuid", userUuid), pgParam.text("uuid", body.piggyBankId)],
        )
      : rawSql(
          `SELECT id, piggy_bank_id, tx_type, amount, note, attachment_key, occurred_at, created_at, updated_at, deleted_at, server_seq
           FROM transactions
           WHERE user_id = $1
           ORDER BY server_seq DESC
           LIMIT 200`,
          [pgParam.text("uuid", userUuid)],
        );
    const sealed = await getRealtime().seal({ query });
    return c.json(sealed);
  }

  return c.json({ error: "Unsupported realtime target" }, 400);
});

app.post("/api/v1/storage/receipts", requireAuth, async (c) => {
  const userUuid = c.get("userUuid");
  const form = await c.req.formData().catch(() => null);
  const file = form?.get("file");
  const folder = form?.get("folder") === "covers" ? "covers" : "receipts";

  if (!file || !(file instanceof File)) {
    return c.json({ error: "Multipart field 'file' is required" }, 400);
  }
  if (file.size === 0 || file.size > 5 * 1024 * 1024) {
    return c.json({ error: "File must be between 1 byte and 5 MB" }, 400);
  }

  const safeName = file.name.replace(/[^a-zA-Z0-9._-]/g, "_").slice(0, 64) || "receipt.bin";
  const key = `${folder}/${userUuid}/${crypto.randomUUID()}-${safeName}`;
  const bytes = new Uint8Array(await file.arrayBuffer());

  const files = getReceiptFiles();
  await files.upload(key, bytes, {
    contentType: file.type || "application/octet-stream",
  });
  const url = await files.url(key, { expiresIn: 3600 });

  return c.json({ key, url }, 201);
});

function isOwnedStorageKey(userUuid: string, key: string): boolean {
  if (key.includes("..")) return false;
  return (
    key.startsWith(`receipts/${userUuid}/`) ||
    key.startsWith(`covers/${userUuid}/`)
  );
}

app.get("/api/v1/storage/presign", requireAuth, async (c) => {
  const userUuid = c.get("userUuid");
  const key = c.req.query("key") ?? "";
  if (!isOwnedStorageKey(userUuid, key)) {
    return c.json({ error: "Forbidden object key" }, 403);
  }
  const files = getReceiptFiles();
  const exists = await files.exists(key);
  if (!exists) {
    return c.json({ error: "Receipt not found" }, 404);
  }
  const url = await files.url(key, { expiresIn: 3600 });
  return c.json({ key, url });
});

app.delete("/api/v1/storage/receipts", requireAuth, async (c) => {
  const userUuid = c.get("userUuid");
  const key = c.req.query("key") ?? "";
  if (!isOwnedStorageKey(userUuid, key)) {
    return c.json({ error: "Forbidden object key" }, 403);
  }
  await getReceiptFiles().delete(key);
  return c.json({ deleted: true, key });
});

function secretMatches(provided: string | undefined, expected: string): boolean {
  if (!provided || !expected) return false;
  const a = createHash("sha256").update(provided).digest();
  const b = createHash("sha256").update(expected).digest();
  return timingSafeEqual(a, b);
}

// Uploads whose local write never reached the server (rejected, discarded, or authored on a
// device that was wiped) leave objects nothing references. A scheduled caller can sweep them.
app.post("/api/v1/storage/prune", async (c) => {
  if (!secretMatches(c.req.header("x-prune-auth"), process.env.STORAGE_PRUNE_SECRET ?? "")) {
    return c.json({ error: "Forbidden" }, 403);
  }

  const dryRun = c.req.query("dry_run") === "1";
  const minAgeHours = Number(c.req.query("min_age_hours") ?? "24");
  if (!Number.isFinite(minAgeHours) || minAgeHours < 0) {
    return c.json({ error: "min_age_hours must be a non-negative number" }, 400);
  }
  const minAgeMs = minAgeHours * 3600_000;

  const referenced = new Set<string>();
  const rows = await pool.query<{ key: string | null }>(
    `SELECT cover_image_key AS key FROM piggy_banks WHERE cover_image_key IS NOT NULL
     UNION
     SELECT attachment_key AS key FROM transactions WHERE attachment_key IS NOT NULL`,
  );
  for (const row of rows.rows) {
    if (row.key) referenced.add(row.key);
  }

  const files = getReceiptFiles();
  const orphans: string[] = [];
  for (const prefix of ["receipts/", "covers/"]) {
    for await (const file of files.listAll({ prefix })) {
      if (referenced.has(file.key)) continue;
      // A fresh key may belong to a client that has not pushed yet.
      if (file.lastModified && Date.now() - file.lastModified < minAgeMs) continue;
      orphans.push(file.key);
    }
  }

  if (!dryRun) {
    for (const key of orphans) {
      await files.delete(key);
    }
  }

  return c.json({
    dry_run: dryRun,
    min_age_hours: minAgeHours,
    referenced: referenced.size,
    orphans: orphans.length,
    deleted: dryRun ? 0 : orphans.length,
    keys: orphans.slice(0, 100),
  });
});

app.get("/api/v1/ai/models", requireAuth, async (c) => {
  const baseUrl = process.env.NEON_AI_GATEWAY_BASE_URL;
  const token = process.env.NEON_AI_GATEWAY_TOKEN;
  if (!baseUrl || !token) {
    return c.json({ error: "Neon AI Gateway is not configured" }, 500);
  }

  const res = await fetch(`${baseUrl}/v1/models`, {
    headers: { Authorization: `Bearer ${token}` },
  });
  const body = await res.json().catch(() => ({}));
  return c.json(body, res.status as 200);
});

app.post("/api/v1/ai/insight", requireAuth, async (c) => {
  const baseUrl = process.env.NEON_AI_GATEWAY_BASE_URL;
  const token = process.env.NEON_AI_GATEWAY_TOKEN;
  if (!baseUrl || !token) {
    return c.json({ error: "Neon AI Gateway is not configured" }, 500);
  }

  const userUuid = c.get("userUuid");
  const summaryRes = await pool.query(
    `SELECT
       pb.name,
       pb.target_amount,
       (pb.initial_balance + COALESCE(SUM(
         CASE WHEN t.deleted_at IS NULL THEN t.tx_type::bigint * t.amount ELSE 0 END
       ), 0)) AS balance
     FROM piggy_banks pb
     LEFT JOIN transactions t ON t.piggy_bank_id = pb.id
     WHERE pb.user_id = $1 AND pb.deleted_at IS NULL
     GROUP BY pb.id`,
    [userUuid],
  );

  const prompt =
    summaryRes.rows.length === 0
      ? "Give one short practical Indonesian savings tip for starting a first piggy bank."
      : `Give one concise Indonesian encouragement tip based on these savings goals (IDR): ${JSON.stringify(summaryRes.rows)}`;

  const aiRes = await fetch(`${baseUrl}/v1/chat/completions`, {
    method: "POST",
    headers: {
      Authorization: `Bearer ${token}`,
      "Content-Type": "application/json",
    },
    body: JSON.stringify({
      model: "gpt-5-mini",
      messages: [{ role: "user", content: prompt }],
      max_tokens: 150,
    }),
  });

  const payload = (await aiRes.json().catch(() => ({}))) as Record<string, unknown>;
  if (!aiRes.ok) {
    return c.json({
      available: false,
      status: aiRes.status,
      detail: payload,
    });
  }

  return c.json({ available: true, completion: payload });
});

export default app;
