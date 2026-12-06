<script lang="ts">
  import { onMount } from "svelte";
  import {
    applyPulledRecords,
    clearAllLocalData,
    clearOutboxIds,
    computeBalance,
    loadLocalState,
    savePiggyBankLocal,
    saveTransactionLocal,
  } from "./lib/localStore";
  import {
    authClient,
    devLogin,
    fetchAiSavingsInsight,
    fetchSealedLiveQuery,
    getAuthBearerToken,
    getReceiptPresignedUrl,
    pullUpdates,
    pushMutations,
    realtimeClient,
    uploadReceiptFile,
  } from "./lib/neonClient";
  import type { OutboxMutation, PiggyBank, TransactionItem, TxType } from "./lib/types";

  let loading = $state(true);
  let errorBanner = $state<string | null>(null);
  let syncState = $state<"idle" | "syncing" | "offline" | "error">("idle");
  let online = $state(typeof navigator !== "undefined" ? navigator.onLine : true);
  let lastSyncedSeq = $state(0);

  let userEmail = $state<string | null>(null);
  let authMode = $state<"signin" | "signup">("signin");
  let authEmailInput = $state("");
  let authPasswordInput = $state("");
  let authNameInput = $state("");
  let authPending = $state(false);
  let authError = $state<string | null>(null);

  let piggyBanks = $state<PiggyBank[]>([]);
  let transactions = $state<TransactionItem[]>([]);
  let outbox = $state<OutboxMutation[]>([]);
  let selectedBankId = $state<string | null>(null);

  let showCreateModal = $state(false);
  let bankNameInput = $state("");
  let bankTargetInput = $state("");
  let bankInitialInput = $state("0");
  let editingBankId = $state<string | null>(null);

  let txTypeInput = $state<TxType>("deposit");
  let txAmountInput = $state("");
  let txNoteInput = $state("");
  let txFileInput = $state<File | null>(null);
  let txSubmitting = $state(false);

  let aiInsight = $state<string | null>(null);
  let aiStatus = $state<string | null>(null);
  let aiLoading = $state(false);

  let eventSource: EventSource | null = null;
  let realtimeSub: { unsubscribe: () => void } | null = null;

  const activeBanks = $derived(
    piggyBanks
      .filter((b) => b.deleted_at === null)
      .sort((a, b) => b.updated_at.localeCompare(a.updated_at)),
  );

  const selectedBank = $derived(
    activeBanks.find((b) => b.id === selectedBankId) ?? activeBanks[0] ?? null,
  );

  const selectedTransactions = $derived(
    selectedBank
      ? transactions
          .filter((t) => t.piggy_bank_id === selectedBank.id && t.deleted_at === null)
          .sort((a, b) => b.occurred_at.localeCompare(a.occurred_at))
      : [],
  );

  const totalSavings = $derived(
    activeBanks.reduce((sum, bank) => {
      const bankTxs = transactions.filter((t) => t.piggy_bank_id === bank.id);
      return sum + computeBalance(bank.initial_balance, bankTxs);
    }, 0),
  );

  function formatIdr(amount: number): string {
    return new Intl.NumberFormat("id-ID", {
      style: "currency",
      currency: "IDR",
      maximumFractionDigits: 0,
    }).format(amount);
  }

  function bankBalance(bank: PiggyBank): number {
    const bankTxs = transactions.filter((t) => t.piggy_bank_id === bank.id);
    return computeBalance(bank.initial_balance, bankTxs);
  }

  function progressPercent(balance: number, target: number): number {
    if (target <= 0) return balance > 0 ? 100 : 0;
    return Math.max(0, Math.min(100, Math.round((balance / target) * 100)));
  }

  async function refreshFromLocal() {
    const local = await loadLocalState();
    piggyBanks = local.piggyBanks;
    transactions = local.transactions;
    outbox = local.outbox;
    lastSyncedSeq = local.lastSyncedSeq;
    if (!selectedBankId && activeBanks.length > 0) {
      selectedBankId = activeBanks[0].id;
    }
  }

  async function syncNow() {
    if (!online) {
      syncState = "offline";
      return;
    }
    const token = await getAuthBearerToken();
    if (!token) return;

    syncState = "syncing";
    errorBanner = null;
    try {
      if (outbox.length > 0) {
        const pushRes = await pushMutations(token, outbox);
        await clearOutboxIds(
          pushRes.accepted_piggy_bank_ids,
          pushRes.accepted_transaction_ids,
        );
        if (pushRes.rejected.length > 0) {
          errorBanner = `Sebagian perubahan ditolak server: ${pushRes.rejected.map((r) => r.reason).join(", ")}`;
        }
      }

      let cursor = lastSyncedSeq;
      let hasMore = true;
      while (hasMore) {
        const pullRes = await pullUpdates(token, cursor);
        await applyPulledRecords(
          pullRes.piggy_banks,
          pullRes.transactions,
          pullRes.latest_seq,
        );
        cursor = pullRes.latest_seq;
        hasMore = pullRes.has_more;
      }

      await refreshFromLocal();
      syncState = "idle";
    } catch (err) {
      syncState = "error";
      errorBanner = err instanceof Error ? err.message : "Gagal menyinkronkan data.";
    }
  }

  async function startLiveStreams() {
    stopLiveStreams();
    const token = await getAuthBearerToken();
    if (!token) return;

    const rustBase = import.meta.env.VITE_RUST_API_URL ?? "";
    const sseUrl = `${rustBase}/api/v1/sync/events?token=${encodeURIComponent(token)}`;
    eventSource = new EventSource(sseUrl);
    eventSource.addEventListener("sync_update", () => {
      syncNow();
    });

    if (realtimeClient) {
      const sealed = await fetchSealedLiveQuery(token, "piggy_banks");
      if (sealed) {
        const sub = realtimeClient.subscribe(sealed);
        sub.onChange(() => {
          syncNow();
        });
        realtimeSub = sub;
      }
    }
  }

  function stopLiveStreams() {
    if (eventSource) {
      eventSource.close();
      eventSource = null;
    }
    if (realtimeSub) {
      realtimeSub.unsubscribe();
      realtimeSub = null;
    }
  }

  async function restoreSession() {
    if (authClient) {
      try {
        const { data } = await authClient.getSession();
        if (data?.user?.email) {
          userEmail = data.user.email;
          return;
        }
      } catch {
        // Ignore offline auth check failure; local state remains readable.
      }
    }
    const storedEmail = localStorage.getItem("celengan_user_email");
    if (storedEmail && localStorage.getItem("celengan_dev_token")) {
      userEmail = storedEmail;
    }
  }

  onMount(() => {
    const handleOnline = () => {
      online = true;
      syncNow();
      startLiveStreams();
    };
    const handleOffline = () => {
      online = false;
      syncState = "offline";
      stopLiveStreams();
    };
    const handleKeydown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && showCreateModal) {
        showCreateModal = false;
      }
    };

    window.addEventListener("online", handleOnline);
    window.addEventListener("offline", handleOffline);
    window.addEventListener("keydown", handleKeydown);

    (async () => {
      await refreshFromLocal();
      await restoreSession();
      loading = false;
      if (userEmail && online) {
        await syncNow();
        await startLiveStreams();
      } else if (!online) {
        syncState = "offline";
      }
    })();

    return () => {
      window.removeEventListener("online", handleOnline);
      window.removeEventListener("offline", handleOffline);
      window.removeEventListener("keydown", handleKeydown);
      stopLiveStreams();
    };
  });

  async function handleAuthSubmit(e: SubmitEvent) {
    e.preventDefault();
    authError = null;
    authPending = true;
    try {
      if (authClient) {
        if (authMode === "signup") {
          const { data, error } = await authClient.signUp.email({
            email: authEmailInput.trim(),
            password: authPasswordInput,
            name: authNameInput.trim() || authEmailInput.trim().split("@")[0],
          });
          if (error) throw new Error(error.message ?? "Pendaftaran gagal.");
          userEmail = data?.user?.email ?? authEmailInput.trim();
        } else {
          const { data, error } = await authClient.signIn.email({
            email: authEmailInput.trim(),
            password: authPasswordInput,
          });
          if (error) throw new Error(error.message ?? "Email atau kata sandi salah.");
          userEmail = data?.user?.email ?? authEmailInput.trim();
        }
      } else {
        const res = await devLogin(authEmailInput.trim());
        localStorage.setItem("celengan_user_email", res.email);
        userEmail = res.email;
      }
      authPasswordInput = "";
      await syncNow();
      await startLiveStreams();
    } catch (err) {
      authError = err instanceof Error ? err.message : "Autentikasi gagal.";
    } finally {
      authPending = false;
    }
  }

  async function handleLogout() {
    stopLiveStreams();
    if (authClient) {
      await authClient.signOut().catch(() => {});
    }
    localStorage.removeItem("celengan_dev_token");
    localStorage.removeItem("celengan_user_email");
    await clearAllLocalData();
    userEmail = null;
    piggyBanks = [];
    transactions = [];
    outbox = [];
    selectedBankId = null;
  }

  function openNewBankModal() {
    editingBankId = null;
    bankNameInput = "";
    bankTargetInput = "";
    bankInitialInput = "0";
    showCreateModal = true;
  }

  function openEditBankModal(bank: PiggyBank) {
    editingBankId = bank.id;
    bankNameInput = bank.name;
    bankTargetInput = String(bank.target_amount);
    bankInitialInput = String(bank.initial_balance);
    showCreateModal = true;
  }

  async function handleSaveBank(e: SubmitEvent) {
    e.preventDefault();
    const name = bankNameInput.trim();
    const target = Number.parseInt(bankTargetInput, 10);
    const initial = Number.parseInt(bankInitialInput || "0", 10);

    if (!name || Number.isNaN(target) || target < 0 || Number.isNaN(initial) || initial < 0) {
      errorBanner = "Isi nama celengan, target, dan saldo awal dengan angka valid (>= 0).";
      return;
    }

    const bank: PiggyBank = {
      id: editingBankId ?? crypto.randomUUID(),
      name,
      target_amount: target,
      initial_balance: initial,
      updated_at: new Date().toISOString(),
      deleted_at: null,
      server_seq: 0,
      pending_sync: true,
    };

    await savePiggyBankLocal(bank);
    await refreshFromLocal();
    selectedBankId = bank.id;
    showCreateModal = false;
    await syncNow();
  }

  async function handleDeleteBank(bank: PiggyBank) {
    const deleted: PiggyBank = {
      ...bank,
      updated_at: new Date().toISOString(),
      deleted_at: new Date().toISOString(),
      pending_sync: true,
    };
    await savePiggyBankLocal(deleted);
    await refreshFromLocal();
    if (selectedBankId === bank.id) {
      selectedBankId = activeBanks[0]?.id ?? null;
    }
    await syncNow();
  }

  async function handleAddTransaction(e: SubmitEvent) {
    e.preventDefault();
    if (!selectedBank) return;
    const amount = Number.parseInt(txAmountInput, 10);
    if (Number.isNaN(amount) || amount <= 0) {
      errorBanner = "Nominal transaksi harus lebih dari Rp0.";
      return;
    }

    txSubmitting = true;
    errorBanner = null;
    try {
      let attachmentKey: string | null = null;
      if (txFileInput && online) {
        const token = await getAuthBearerToken();
        if (token) {
          const uploaded = await uploadReceiptFile(token, txFileInput);
          attachmentKey = uploaded.key;
        }
      }

      const now = new Date().toISOString();
      const item: TransactionItem = {
        id: crypto.randomUUID(),
        piggy_bank_id: selectedBank.id,
        tx_type: txTypeInput,
        amount,
        note: txNoteInput.trim() || null,
        attachment_key: attachmentKey,
        occurred_at: now,
        created_at: now,
        deleted_at: null,
        server_seq: 0,
        pending_sync: true,
      };

      await saveTransactionLocal(item);
      await refreshFromLocal();
      txAmountInput = "";
      txNoteInput = "";
      txFileInput = null;
      await syncNow();
    } catch (err) {
      errorBanner = err instanceof Error ? err.message : "Gagal menyimpan transaksi.";
    } finally {
      txSubmitting = false;
    }
  }

  async function handleDeleteTransaction(item: TransactionItem) {
    const deleted: TransactionItem = {
      ...item,
      deleted_at: new Date().toISOString(),
      pending_sync: true,
    };
    await saveTransactionLocal(deleted);
    await refreshFromLocal();
    await syncNow();
  }

  async function handleOpenAttachment(key: string) {
    const token = await getAuthBearerToken();
    if (!token) return;
    try {
      const url = await getReceiptPresignedUrl(token, key);
      window.open(url, "_blank", "noopener,noreferrer");
    } catch (err) {
      errorBanner = err instanceof Error ? err.message : "Gagal membuka lampiran.";
    }
  }

  async function handleFetchInsight() {
    const token = await getAuthBearerToken();
    if (!token) return;
    aiLoading = true;
    aiStatus = null;
    try {
      const res = await fetchAiSavingsInsight(token);
      if (res.available && res.text) {
        aiInsight = res.text;
      } else {
        aiStatus = res.reason ?? "AI Gateway belum tersedia.";
      }
    } finally {
      aiLoading = false;
    }
  }
</script>

<div class="min-h-screen flex flex-col">
  <header class="border-b border-[#D6D3CD] bg-white">
    <div class="mx-auto max-w-5xl px-4 py-3 flex flex-wrap items-center justify-between gap-3">
      <div>
        <h1 class="text-xl font-bold tracking-tight text-[#1C1917]">Celengan Sync</h1>
        <p class="text-sm text-[#57534E]">Buku tabungan digital yang tersimpan lokal dan tersinkron ke cloud.</p>
      </div>

      {#if userEmail}
        <div class="flex flex-wrap items-center gap-2">
          <span
            class="inline-flex items-center gap-2 rounded-md border border-[#D6D3CD] bg-[#FAF7F2] px-3 py-1.5 text-sm font-medium text-[#1C1917]"
          >
            <span
              class="h-2.5 w-2.5 rounded-full {online
                ? syncState === 'error'
                  ? 'bg-[#991B1B]'
                  : 'bg-[#14532D]'
                : 'bg-[#57534E]'}"
              aria-hidden="true"
            ></span>
            {#if !online}
              Offline ({outbox.length} antrean)
            {:else if syncState === "syncing"}
              Menyinkronkan...
            {:else if syncState === "error"}
              Gagal sinkron ({outbox.length} antrean)
            {:else}
              Tersinkron ({outbox.length} antrean)
            {/if}
          </span>

          <button
            type="button"
            onclick={() => syncNow()}
            disabled={!online || syncState === "syncing"}
            class="min-h-[44px] rounded-md border border-[#14532D] px-3 py-2 text-sm font-semibold text-[#14532D] hover:bg-[#14532D] hover:text-white disabled:opacity-50"
          >
            Sinkronkan
          </button>

          <button
            type="button"
            onclick={() => handleLogout()}
            class="min-h-[44px] rounded-md border border-[#D6D3CD] px-3 py-2 text-sm font-medium text-[#1C1917] hover:bg-[#FAF7F2]"
          >
            Keluar ({userEmail})
          </button>
        </div>
      {/if}
    </div>
  </header>

  <main class="mx-auto w-full max-w-5xl flex-1 px-4 py-6">
    {#if errorBanner}
      <div
        role="alert"
        class="mb-4 flex items-center justify-between gap-3 rounded-md border border-[#991B1B] bg-[#FEF2F2] px-4 py-3 text-sm text-[#991B1B]"
      >
        <span>{errorBanner}</span>
        <button
          type="button"
          onclick={() => (errorBanner = null)}
          class="min-h-[44px] px-2 font-semibold underline"
        >
          Tutup
        </button>
      </div>
    {/if}

    {#if loading}
      <div class="rounded-lg border border-[#D6D3CD] bg-white p-8 text-center text-[#57534E]">
        Memuat catatan celengan dari penyimpanan perangkat...
      </div>
    {:else if !userEmail}
      <section class="mx-auto max-w-md rounded-lg border border-[#D6D3CD] bg-white p-6">
        <h2 class="text-lg font-semibold text-[#1C1917]">
          {authMode === "signin" ? "Masuk ke Akun Tabungan" : "Buat Akun Baru"}
        </h2>
        <p class="mt-1 text-sm text-[#57534E]">
          Akun menjaga seluruh celengan dan riwayat transaksi tetap tersinkron antar perangkat.
        </p>

        {#if authError}
          <p role="alert" class="mt-3 rounded-md border border-[#991B1B] bg-[#FEF2F2] p-3 text-sm text-[#991B1B]">
            {authError}
          </p>
        {/if}

        <form onsubmit={handleAuthSubmit} class="mt-4 space-y-4">
          {#if authMode === "signup"}
            <div>
              <label for="auth-name" class="block text-sm font-medium text-[#1C1917]">Nama</label>
              <input
                id="auth-name"
                type="text"
                bind:value={authNameInput}
                placeholder="Nama kamu"
                class="mt-1 min-h-[44px] w-full rounded-md border border-[#D6D3CD] bg-white px-3 py-2 text-[#1C1917]"
              />
            </div>
          {/if}

          <div>
            <label for="auth-email" class="block text-sm font-medium text-[#1C1917]">Email</label>
            <input
              id="auth-email"
              type="email"
              required
              bind:value={authEmailInput}
              placeholder="email@example.com"
              class="mt-1 min-h-[44px] w-full rounded-md border border-[#D6D3CD] bg-white px-3 py-2 text-[#1C1917]"
            />
          </div>

          {#if authClient}
            <div>
              <label for="auth-password" class="block text-sm font-medium text-[#1C1917]">Kata Sandi</label>
              <input
                id="auth-password"
                type="password"
                required
                minlength="8"
                bind:value={authPasswordInput}
                placeholder="Minimal 8 karakter"
                class="mt-1 min-h-[44px] w-full rounded-md border border-[#D6D3CD] bg-white px-3 py-2 text-[#1C1917]"
              />
            </div>
          {/if}

          <button
            type="submit"
            disabled={authPending}
            class="min-h-[44px] w-full rounded-md bg-[#14532D] px-4 py-2.5 text-sm font-semibold text-white hover:bg-[#166534] disabled:opacity-50"
          >
            {authPending
              ? "Memproses..."
              : authMode === "signin"
                ? "Masuk dan Sinkronkan"
                : "Daftar Akun"}
          </button>
        </form>

        {#if authClient}
          <div class="mt-4 text-center text-sm text-[#57534E]">
            {#if authMode === "signin"}
              Belum punya akun?
              <button
                type="button"
                onclick={() => {
                  authMode = "signup";
                  authError = null;
                }}
                class="min-h-[44px] px-1 font-semibold text-[#14532D] underline"
              >
                Daftar di sini
              </button>
            {:else}
              Sudah punya akun?
              <button
                type="button"
                onclick={() => {
                  authMode = "signin";
                  authError = null;
                }}
                class="min-h-[44px] px-1 font-semibold text-[#14532D] underline"
              >
                Masuk
              </button>
            {/if}
          </div>
        {/if}
      </section>
    {:else}
      <section aria-label="Ringkasan tabungan" class="mb-6 grid grid-cols-1 gap-3 sm:grid-cols-3">
        <div class="rounded-lg border border-[#D6D3CD] bg-white p-4">
          <p class="text-sm text-[#57534E]">Total Saldo Celengan</p>
          <p class="mt-1 text-2xl font-bold text-[#1C1917] tabular-nums">{formatIdr(totalSavings)}</p>
        </div>
        <div class="rounded-lg border border-[#D6D3CD] bg-white p-4">
          <p class="text-sm text-[#57534E]">Celengan Aktif</p>
          <p class="mt-1 text-2xl font-bold text-[#1C1917] tabular-nums">{activeBanks.length}</p>
        </div>
        <div class="rounded-lg border border-[#D6D3CD] bg-white p-4 flex items-center justify-between gap-3">
          <div>
            <p class="text-sm text-[#57534E]">Catatan AI Tabungan</p>
            <p class="mt-1 text-xs text-[#57534E]">
              {aiInsight ? aiInsight : aiStatus ?? "Opsional via Neon AI Gateway"}
            </p>
          </div>
          <button
            type="button"
            onclick={() => handleFetchInsight()}
            disabled={aiLoading || !online}
            class="min-h-[44px] shrink-0 rounded-md border border-[#D6D3CD] px-3 py-2 text-xs font-semibold text-[#1C1917] hover:bg-[#FAF7F2] disabled:opacity-50"
          >
            {aiLoading ? "Memuat..." : "Cek Saran"}
          </button>
        </div>
      </section>

      <div class="grid grid-cols-1 gap-6 lg:grid-cols-12">
        <section class="lg:col-span-5 space-y-3" aria-label="Daftar celengan">
          <div class="flex items-center justify-between">
            <h2 class="text-lg font-semibold text-[#1C1917]">Daftar Celengan</h2>
            <button
              type="button"
              onclick={() => openNewBankModal()}
              class="min-h-[44px] rounded-md bg-[#14532D] px-4 py-2 text-sm font-semibold text-white hover:bg-[#166534]"
            >
              Buat Celengan
            </button>
          </div>

          {#if activeBanks.length === 0}
            <div class="rounded-lg border border-dashed border-[#D6D3CD] bg-white p-6 text-center">
              <p class="text-sm font-medium text-[#1C1917]">Belum ada celengan.</p>
              <p class="mt-1 text-sm text-[#57534E]">
                Buat celengan pertama untuk mulai mencatat setoran dan target tabunganmu.
              </p>
            </div>
          {:else}
            <ul class="space-y-3">
              {#each activeBanks as bank (bank.id)}
                {@const bal = bankBalance(bank)}
                {@const pct = progressPercent(bal, bank.target_amount)}
                {@const isSelected = selectedBank?.id === bank.id}
                <li
                  class="rounded-lg border p-4 {isSelected
                    ? 'border-[#14532D] bg-white ring-1 ring-[#14532D]'
                    : 'border-[#D6D3CD] bg-white'}"
                >
                  <div class="flex items-start justify-between gap-2">
                    <button
                      type="button"
                      onclick={() => (selectedBankId = bank.id)}
                      class="min-h-[44px] flex-1 text-left"
                    >
                      <div class="font-semibold text-[#1C1917]">{bank.name}</div>
                      <div class="mt-0.5 text-lg font-bold text-[#14532D] tabular-nums">
                        {formatIdr(bal)}
                      </div>
                      <div class="text-xs text-[#57534E] tabular-nums">
                        Target {formatIdr(bank.target_amount)} ({pct}%)
                      </div>
                    </button>

                    <div class="flex gap-1">
                      <button
                        type="button"
                        onclick={() => openEditBankModal(bank)}
                        class="min-h-[44px] min-w-[44px] rounded-md px-2 text-xs font-medium text-[#57534E] hover:bg-[#FAF7F2] hover:text-[#1C1917]"
                      >
                        Ubah
                      </button>
                      <button
                        type="button"
                        onclick={() => handleDeleteBank(bank)}
                        class="min-h-[44px] min-w-[44px] rounded-md px-2 text-xs font-medium text-[#991B1B] hover:bg-[#FEF2F2]"
                      >
                        Hapus
                      </button>
                    </div>
                  </div>

                  <div class="mt-3 h-2 w-full overflow-hidden rounded-full bg-[#E7E5E4]">
                    <div
                      class="h-full {bal < 0 ? 'bg-[#991B1B]' : 'bg-[#14532D]'}"
                      style="width: {pct}%"
                    ></div>
                  </div>

                  {#if bal < 0}
                    <p class="mt-2 text-xs font-medium text-[#991B1B]">
                      Saldo negatif akibat penarikan melebihi dana tercatat.
                    </p>
                  {/if}
                </li>
              {/each}
            </ul>
          {/if}
        </section>

        <section class="lg:col-span-7 space-y-4" aria-label="Detail dan transaksi celengan">
          {#if selectedBank}
            <div class="rounded-lg border border-[#D6D3CD] bg-white p-5">
              <h2 class="text-lg font-semibold text-[#1C1917]">
                Catat Transaksi: {selectedBank.name}
              </h2>

              <form onsubmit={handleAddTransaction} class="mt-4 space-y-4">
                <div class="grid grid-cols-2 gap-2" role="group" aria-label="Jenis transaksi">
                  <button
                    type="button"
                    onclick={() => (txTypeInput = "deposit")}
                    class="min-h-[44px] rounded-md border px-3 py-2 text-sm font-semibold {txTypeInput === 'deposit'
                      ? 'border-[#14532D] bg-[#14532D] text-white'
                      : 'border-[#D6D3CD] bg-white text-[#1C1917]'}"
                  >
                    Setor Dana
                  </button>
                  <button
                    type="button"
                    onclick={() => (txTypeInput = "withdrawal")}
                    class="min-h-[44px] rounded-md border px-3 py-2 text-sm font-semibold {txTypeInput === 'withdrawal'
                      ? 'border-[#991B1B] bg-[#991B1B] text-white'
                      : 'border-[#D6D3CD] bg-white text-[#1C1917]'}"
                  >
                    Tarik Dana
                  </button>
                </div>

                <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
                  <div>
                    <label for="tx-amount" class="block text-sm font-medium text-[#1C1917]">
                      Nominal (Rp)
                    </label>
                    <input
                      id="tx-amount"
                      type="number"
                      min="1"
                      step="1"
                      required
                      bind:value={txAmountInput}
                      placeholder="50000"
                      class="mt-1 min-h-[44px] w-full rounded-md border border-[#D6D3CD] px-3 py-2 text-[#1C1917] tabular-nums"
                    />
                  </div>
                  <div>
                    <label for="tx-note" class="block text-sm font-medium text-[#1C1917]">
                      Catatan (opsional)
                    </label>
                    <input
                      id="tx-note"
                      type="text"
                      maxlength="250"
                      bind:value={txNoteInput}
                      placeholder="Misal: Sisihan gaji"
                      class="mt-1 min-h-[44px] w-full rounded-md border border-[#D6D3CD] px-3 py-2 text-[#1C1917]"
                    />
                  </div>
                </div>

                <div>
                  <label for="tx-file" class="block text-sm font-medium text-[#1C1917]">
                    Bukti foto/struk (opsional, disimpan saat online)
                  </label>
                  <input
                    id="tx-file"
                    type="file"
                    accept="image/*,application/pdf"
                    onchange={(ev) => {
                      const target = ev.currentTarget as HTMLInputElement;
                      txFileInput = target.files?.[0] ?? null;
                    }}
                    class="mt-1 block w-full text-sm text-[#57534E]"
                  />
                </div>

                <button
                  type="submit"
                  disabled={txSubmitting}
                  class="min-h-[44px] w-full rounded-md bg-[#14532D] px-4 py-2.5 text-sm font-semibold text-white hover:bg-[#166534] disabled:opacity-50"
                >
                  {txSubmitting ? "Menyimpan..." : "Simpan Transaksi"}
                </button>
              </form>
            </div>

            <div class="rounded-lg border border-[#D6D3CD] bg-white p-5">
              <h3 class="text-base font-semibold text-[#1C1917]">Riwayat Transaksi</h3>

              {#if selectedTransactions.length === 0}
                <p class="mt-3 text-sm text-[#57534E]">
                  Belum ada transaksi untuk celengan ini. Catat setoran pertamamu di atas.
                </p>
              {:else}
                <ul class="mt-3 divide-y divide-[#E7E5E4]">
                  {#each selectedTransactions as item (item.id)}
                    <li class="flex flex-wrap items-center justify-between gap-2 py-3">
                      <div>
                        <div class="flex items-center gap-2">
                          <span
                            class="font-semibold tabular-nums {item.tx_type === 'deposit'
                              ? 'text-[#14532D]'
                              : 'text-[#991B1B]'}"
                          >
                            {item.tx_type === "deposit" ? "+" : "-"}
                            {formatIdr(item.amount)}
                          </span>
                          {#if item.pending_sync}
                            <span class="rounded border border-[#D6D3CD] bg-[#FAF7F2] px-2 py-0.5 text-xs text-[#57534E]">
                              Menunggu sync
                            </span>
                          {/if}
                        </div>
                        {#if item.note}
                          <p class="text-sm text-[#1C1917]">{item.note}</p>
                        {/if}
                        <p class="text-xs text-[#57534E]">
                          {new Date(item.occurred_at).toLocaleString("id-ID")}
                        </p>
                      </div>

                      <div class="flex items-center gap-2">
                        {#if item.attachment_key}
                          <button
                            type="button"
                            onclick={() => handleOpenAttachment(item.attachment_key!)}
                            class="min-h-[44px] rounded-md border border-[#D6D3CD] px-3 text-xs font-medium text-[#1C1917] hover:bg-[#FAF7F2]"
                          >
                            Lihat Bukti
                          </button>
                        {/if}
                        <button
                          type="button"
                          onclick={() => handleDeleteTransaction(item)}
                          class="min-h-[44px] rounded-md px-3 text-xs font-medium text-[#991B1B] hover:bg-[#FEF2F2]"
                        >
                          Hapus
                        </button>
                      </div>
                    </li>
                  {/each}
                </ul>
              {/if}
            </div>
          {:else}
            <div class="rounded-lg border border-[#D6D3CD] bg-white p-6 text-sm text-[#57534E]">
              Pilih atau buat celengan terlebih dahulu untuk melihat riwayat dan mencatat transaksi.
            </div>
          {/if}
        </section>
      </div>
    {/if}
  </main>

  <footer class="border-t border-[#D6D3CD] bg-white py-3 text-center text-xs text-[#57534E]">
    Celengan Sync, penyimpanan lokal IndexedDB + sinkronisasi Neon Lakebase Postgres.
  </footer>
</div>

{#if showCreateModal}
  <div
    class="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4"
    role="dialog"
    aria-modal="true"
    aria-labelledby="modal-title"
  >
    <div class="w-full max-w-md rounded-lg border border-[#D6D3CD] bg-white p-6 shadow-lg">
      <div class="flex items-center justify-between">
        <h2 id="modal-title" class="text-lg font-semibold text-[#1C1917]">
          {editingBankId ? "Ubah Celengan" : "Buat Celengan Baru"}
        </h2>
        <button
          type="button"
          onclick={() => (showCreateModal = false)}
          aria-label="Tutup dialog"
          class="min-h-[44px] min-w-[44px] rounded-md text-sm font-medium text-[#57534E] hover:bg-[#FAF7F2]"
        >
          Tutup
        </button>
      </div>

      <form onsubmit={handleSaveBank} class="mt-4 space-y-4">
        <div>
          <label for="bank-name" class="block text-sm font-medium text-[#1C1917]">
            Nama Celengan
          </label>
          <input
            id="bank-name"
            type="text"
            required
            maxlength="100"
            bind:value={bankNameInput}
            placeholder="Misal: Dana Darurat"
            class="mt-1 min-h-[44px] w-full rounded-md border border-[#D6D3CD] px-3 py-2 text-[#1C1917]"
          />
        </div>

        <div>
          <label for="bank-target" class="block text-sm font-medium text-[#1C1917]">
            Target Nominal (Rp)
          </label>
          <input
            id="bank-target"
            type="number"
            min="0"
            step="1"
            required
            bind:value={bankTargetInput}
            placeholder="5000000"
            class="mt-1 min-h-[44px] w-full rounded-md border border-[#D6D3CD] px-3 py-2 text-[#1C1917] tabular-nums"
          />
        </div>

        <div>
          <label for="bank-initial" class="block text-sm font-medium text-[#1C1917]">
            Saldo Awal (Rp)
          </label>
          <input
            id="bank-initial"
            type="number"
            min="0"
            step="1"
            required
            bind:value={bankInitialInput}
            class="mt-1 min-h-[44px] w-full rounded-md border border-[#D6D3CD] px-3 py-2 text-[#1C1917] tabular-nums"
          />
        </div>

        <div class="flex justify-end gap-2 pt-2">
          <button
            type="button"
            onclick={() => (showCreateModal = false)}
            class="min-h-[44px] rounded-md border border-[#D6D3CD] px-4 py-2 text-sm font-medium text-[#1C1917]"
          >
            Batal
          </button>
          <button
            type="submit"
            class="min-h-[44px] rounded-md bg-[#14532D] px-4 py-2 text-sm font-semibold text-white hover:bg-[#166534]"
          >
            Simpan Celengan
          </button>
        </div>
      </form>
    </div>
  </div>
{/if}
