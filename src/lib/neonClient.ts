import { createAuthClient } from "@neon/auth";
import { createRealtimeClient, type SealedLiveQuery } from "@neon/realtime/client";
import type { OutboxMutation, SyncPullResponse, SyncPushResponse } from "./types";

const neonAuthUrl = import.meta.env.VITE_NEON_AUTH_URL ?? "";
const neonRealtimeUrl = import.meta.env.VITE_NEON_REALTIME_URL ?? "";
const defaultRustApiBase = import.meta.env.VITE_RUST_API_URL ?? "";
const neonFunctionBase = import.meta.env.VITE_NEON_FUNCTION_URL ?? "";

export function getRustApiUrl(): string {
  if (typeof localStorage !== "undefined") {
    const custom = localStorage.getItem("celengan_rust_api_url");
    if (custom && custom.trim().length > 0) {
      return custom.trim().replace(/\/+$/, "");
    }
  }
  return defaultRustApiBase.replace(/\/+$/, "");
}

export function setRustApiUrl(url: string): void {
  if (typeof localStorage === "undefined") return;
  const trimmed = url.trim().replace(/\/+$/, "");
  if (trimmed) {
    localStorage.setItem("celengan_rust_api_url", trimmed);
  } else {
    localStorage.removeItem("celengan_rust_api_url");
  }
}

export const authClient = neonAuthUrl ? createAuthClient(neonAuthUrl) : null;

export const realtimeClient = neonRealtimeUrl
  ? createRealtimeClient({ url: neonRealtimeUrl })
  : null;

export async function getAuthBearerToken(): Promise<string | null> {
  const devToken = localStorage.getItem("celengan_dev_token");
  if (authClient) {
    try {
      const { data } = await authClient.getSession();
      if (data?.session?.token) return data.session.token;
    } catch {
      // Fall back to dev token only if Neon Auth has no active session.
    }
  }
  return devToken;
}

export async function devLogin(email: string): Promise<{
  token: string;
  user_id: string;
  email: string;
}> {
  const res = await fetch(`${getRustApiUrl()}/api/v1/auth/dev-login`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ email }),
  });
  if (!res.ok) {
    const body = await res.json().catch(() => ({}));
    throw new Error(body.error ?? `Login gagal (${res.status})`);
  }
  const data = await res.json();
  localStorage.setItem("celengan_dev_token", data.token);
  return data;
}

export async function pushMutations(
  token: string,
  outbox: OutboxMutation[],
): Promise<SyncPushResponse> {
  const piggy_banks = outbox
    .filter((m) => m.entity === "piggy_bank")
    .map((m) => m.payload);
  const transactions = outbox
    .filter((m) => m.entity === "transaction")
    .map((m) => m.payload);

  const res = await fetch(`${getRustApiUrl()}/api/v1/sync/push`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${token}`,
    },
    body: JSON.stringify({ piggy_banks, transactions }),
  });

  if (!res.ok) {
    const body = await res.json().catch(() => ({}));
    throw new Error(body.error ?? `Push sync gagal (${res.status})`);
  }
  return res.json();
}

export async function pullUpdates(
  token: string,
  sinceSeq: number,
): Promise<SyncPullResponse> {
  const res = await fetch(
    `${getRustApiUrl()}/api/v1/sync/pull?since_seq=${encodeURIComponent(String(sinceSeq))}`,
    {
      headers: { Authorization: `Bearer ${token}` },
    },
  );

  if (!res.ok) {
    const body = await res.json().catch(() => ({}));
    throw new Error(body.error ?? `Pull sync gagal (${res.status})`);
  }
  return res.json();
}

export async function fetchSealedLiveQuery(
  token: string,
  target: "piggy_banks" | "transactions",
): Promise<SealedLiveQuery<Record<string, unknown>> | null> {
  if (!neonFunctionBase) return null;
  const res = await fetch(`${neonFunctionBase}/api/v1/realtime/seal`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${token}`,
    },
    body: JSON.stringify({ target }),
  });
  if (!res.ok) return null;
  return res.json();
}

export async function uploadReceiptFile(
  token: string,
  file: File,
  folder: "receipts" | "covers" = "receipts",
): Promise<{ key: string; url: string }> {
  if (!neonFunctionBase) {
    throw new Error("URL Neon Function belum dikonfigurasi");
  }
  const form = new FormData();
  form.append("file", file);
  form.append("folder", folder);

  const res = await fetch(`${neonFunctionBase}/api/v1/storage/receipts`, {
    method: "POST",
    headers: { Authorization: `Bearer ${token}` },
    body: form,
  });

  if (!res.ok) {
    const body = await res.json().catch(() => ({}));
    throw new Error(body.error ?? `Upload berkas gagal (${res.status})`);
  }
  return res.json();
}

export async function getReceiptPresignedUrl(
  token: string,
  key: string,
): Promise<string> {
  if (!neonFunctionBase) {
    throw new Error("URL Neon Function belum dikonfigurasi");
  }
  const res = await fetch(
    `${neonFunctionBase}/api/v1/storage/presign?key=${encodeURIComponent(key)}`,
    { headers: { Authorization: `Bearer ${token}` } },
  );
  if (!res.ok) {
    throw new Error(`Gagal membuka tautan bukti (${res.status})`);
  }
  const data = await res.json();
  return data.url;
}

export async function fetchAiSavingsInsight(token: string): Promise<{
  available: boolean;
  text?: string;
  reason?: string;
}> {
  if (!neonFunctionBase) {
    return { available: false, reason: "URL Neon Function belum dikonfigurasi" };
  }
  const res = await fetch(`${neonFunctionBase}/api/v1/ai/insight`, {
    method: "POST",
    headers: { Authorization: `Bearer ${token}` },
  });
  const data = await res.json().catch(() => ({}));
  if (data.available && data.completion?.choices?.[0]?.message?.content) {
    return {
      available: true,
      text: data.completion.choices[0].message.content,
    };
  }
  return {
    available: false,
    reason:
      data.detail?.error?.unavailable_reason ??
      data.detail?.error?.message ??
      "AI Gateway belum memiliki kredit aktif pada akun Neon.",
  };
}
