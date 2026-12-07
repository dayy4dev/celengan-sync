# Celengan Sync Cloud

Offline-first digital piggy bank application with a Rust (`axum` + `sqlx`) sync backend, Neon backend primitives (Lakebase Postgres, Neon Auth, Realtime, Object Storage, Functions, AI Gateway), and a lightweight Svelte + Vite PWA (Capacitor-ready for Android APK).

## Architecture

- `shared/`: Shared Rust DTOs, integer IDR balance calculation, and mutation validation.
- `backend/`: Rust (`axum` + `sqlx`) idempotent sync server (`POST /api/v1/sync/push`, `GET /api/v1/sync/pull`, `GET /api/v1/sync/events` SSE), running migrations on `DATABASE_URL_UNPOOLED` and serving queries on pooled `DATABASE_URL` with Neon Auth JWKS verification.
- `functions/api.ts`: Neon Function (Hono on Node 24) integrating `pg` + `@neon/functions`, Neon Auth (`jose`), Neon Realtime sealing (`@neon/realtime/server`), Neon Object Storage (`files-sdk/neon`), and Neon AI Gateway.
- `src/`: Svelte 5 + Tailwind CSS v4 offline-first PWA backed by IndexedDB (`src/lib/localStore.ts`), syncing with the Rust backend and Neon services.

## Local Development & Verification

1. Pull Neon environment variables (already configured in `.env.local` via `neon deploy`):
   ```bash
   neon env pull
   ```
2. Start the Rust backend:
   ```bash
   cargo run -p backend
   ```
3. Start the Svelte frontend:
   ```bash
   npm run dev
   ```
4. Build and verify:
   ```bash
   cargo test --workspace
   npm run check
   npm run build
   ```

## Operations

Orphaned uploads (a local write that never reached the server, or a device that was wiped) stay in the `uploads` bucket without a row pointing at them. `POST /api/v1/storage/prune` on the Neon Function sweeps them:

```bash
# dry run first: reports counts, deletes nothing
curl -X POST -H "x-prune-auth: $STORAGE_PRUNE_SECRET" \
  "https://<functions-host>/api/v1/storage/prune?dry_run=1&min_age_hours=24"
```

Without `x-prune-auth` matching the function's `STORAGE_PRUNE_SECRET` it answers `403`, so leaving the secret unset disables the endpoint. `min_age_hours` (default 24) keeps fresh keys that a client has not pushed yet.
