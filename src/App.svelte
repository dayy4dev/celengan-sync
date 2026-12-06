<script lang="ts">
  import { onMount } from "svelte";
  import {
    CURRENCIES,
    formatMoney,
    formatNumericInput,
    getCurrencyMeta,
    getProgressStyle,
    parseNumericInput,
  } from "./lib/formatters";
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
    fetchSealedLiveQuery,
    getAuthBearerToken,
    getReceiptPresignedUrl,
    pullUpdates,
    pushMutations,
    realtimeClient,
    uploadReceiptFile,
  } from "./lib/neonClient";
  import type {
    OutboxMutation,
    PiggyBank,
    PlanFrequency,
    TransactionItem,
    TxType,
  } from "./lib/types";

  let loading = $state(true);
  let errorBanner = $state<string | null>(null);
  let syncState = $state<"idle" | "syncing" | "offline" | "error">("idle");
  let online = $state(typeof navigator !== "undefined" ? navigator.onLine : true);
  let lastSyncedSeq = $state(0);
  let theme = $state<"light" | "dark">("light");
  let cardLayout = $state<"compact" | "photo">("photo");
  let activeView = $state<"list" | "detail">("list");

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
  let goalTab = $state<"ongoing" | "achieved">("ongoing");
  let confirmDeleteBankId = $state<string | null>(null);
  let coverUrls = $state<Record<string, string>>({});

  let showCreateModal = $state(false);
  let bankNameInput = $state("");
  let bankCurrencyInput = $state("IDR");
  let bankTargetInput = $state("");
  let bankInitialInput = $state("0");
  let bankPlanAmountInput = $state("0");
  let bankPlanFrequencyInput = $state<PlanFrequency>("none");
  let bankCoverFileInput = $state<File | null>(null);
  let bankSaving = $state(false);
  let editingBankId = $state<string | null>(null);
  let editingCoverKey = $state<string | null>(null);

  let txTypeInput = $state<TxType>("deposit");
  let txAmountInput = $state("");
  let txNoteInput = $state("");
  let txFileInput = $state<File | null>(null);
  let txSubmitting = $state(false);

  let eventSource: EventSource | null = null;
  let realtimeSub: { unsubscribe: () => void } | null = null;

  const activeBanks = $derived(
    piggyBanks
      .filter((b) => b.deleted_at === null)
      .sort((a, b) => b.updated_at.localeCompare(a.updated_at)),
  );

  const ongoingBanks = $derived(
    activeBanks.filter((b) => {
      const bal = bankBalance(b);
      return !(b.target_amount > 0 && bal >= b.target_amount);
    }),
  );

  const achievedBanks = $derived(
    activeBanks.filter((b) => {
      const bal = bankBalance(b);
      return b.target_amount > 0 && bal >= b.target_amount;
    }),
  );

  const visibleBanks = $derived(goalTab === "ongoing" ? ongoingBanks : achievedBanks);

  const selectedBank = $derived(
    activeBanks.find((b) => b.id === selectedBankId) ?? null,
  );

  const selectedTransactions = $derived(
    selectedBank
      ? transactions
          .filter((t) => t.piggy_bank_id === selectedBank.id && t.deleted_at === null)
          .sort((a, b) => b.occurred_at.localeCompare(a.occurred_at))
      : [],
  );

  // Group totals per currency so multi-currency savings are never summed across units.
  const totalsByCurrency = $derived.by(() => {
    const map = new Map<string, number>();
    for (const bank of activeBanks) {
      const code = (bank.currency || "IDR").toUpperCase();
      const bal = bankBalance(bank);
      map.set(code, (map.get(code) ?? 0) + bal);
    }
    return Array.from(map.entries()).map(([currency, total]) => ({
      currency,
      total,
    }));
  });

  function bankBalance(bank: PiggyBank): number {
    const bankTxs = transactions.filter((t) => t.piggy_bank_id === bank.id);
    return computeBalance(bank.initial_balance, bankTxs);
  }

  function frequencyLabel(freq: PlanFrequency): string {
    switch (freq) {
      case "daily":
        return "hari";
      case "weekly":
        return "minggu";
      case "monthly":
        return "bulan";
      default:
        return "";
    }
  }

  function estimateGoal(bank: PiggyBank, balance: number): {
    remainingText: string;
    etaText: string | null;
    isAchieved: boolean;
  } {
    const cur = bank.currency || "IDR";
    if (bank.target_amount > 0 && balance >= bank.target_amount) {
      return {
        remainingText: "Target tercapai",
        etaText: null,
        isAchieved: true,
      };
    }

    const remaining = Math.max(0, bank.target_amount - balance);
    const remainingText =
      bank.target_amount > 0
        ? `Kurang ${formatMoney(remaining, cur)}`
        : "Tanpa target nominal";

    if (
      bank.plan_frequency === "none" ||
      !bank.plan_amount ||
      bank.plan_amount <= 0 ||
      remaining <= 0
    ) {
      return { remainingText, etaText: null, isAchieved: false };
    }

    const periods = Math.ceil(remaining / bank.plan_amount);
    const unit = frequencyLabel(bank.plan_frequency);
    const estDate = new Date();
    if (bank.plan_frequency === "daily") {
      estDate.setDate(estDate.getDate() + periods);
    } else if (bank.plan_frequency === "weekly") {
      estDate.setDate(estDate.getDate() + periods * 7);
    } else if (bank.plan_frequency === "monthly") {
      estDate.setMonth(estDate.getMonth() + periods);
    }

    const formattedDate = estDate.toLocaleDateString("id-ID", {
      day: "numeric",
      month: "short",
      year: "numeric",
    });

    return {
      remainingText,
      etaText: `Rencana ${formatMoney(bank.plan_amount, cur)}/${unit}, estimasi ${periods} ${unit} lagi (${formattedDate})`,
      isAchieved: false,
    };
  }

  function applyTheme(next: "light" | "dark") {
    theme = next;
    document.documentElement.dataset.theme = next;
    localStorage.setItem("celengan_theme", next);
  }

  function toggleTheme() {
    applyTheme(theme === "light" ? "dark" : "light");
  }

  function setCardLayout(next: "compact" | "photo") {
    cardLayout = next;
    localStorage.setItem("celengan_card_layout", next);
  }

  function openBankDetail(bank: PiggyBank) {
    selectedBankId = bank.id;
    confirmDeleteBankId = null;
    txAmountInput = "";
    txNoteInput = "";
    txFileInput = null;
    activeView = "detail";
    window.scrollTo({ top: 0, behavior: "smooth" });
  }

  function backToList() {
    confirmDeleteBankId = null;
    activeView = "list";
  }

  async function resolveCoverUrls(banks: PiggyBank[]) {
    if (!online) return;
    const token = await getAuthBearerToken();
    if (!token) return;

    for (const bank of banks) {
      if (bank.cover_image_key && !coverUrls[bank.cover_image_key]) {
        try {
          const url = await getReceiptPresignedUrl(token, bank.cover_image_key);
          coverUrls = { ...coverUrls, [bank.cover_image_key]: url };
        } catch {
          // Keep monogram fallback if cover image cannot be fetched offline.
        }
      }
    }
  }

  async function refreshFromLocal() {
    const local = await loadLocalState();
    piggyBanks = local.piggyBanks.map((b) => ({
      ...b,
      currency: b.currency ?? "IDR",
      plan_amount: b.plan_amount ?? 0,
      plan_frequency: b.plan_frequency ?? "none",
      cover_image_key: b.cover_image_key ?? null,
    }));
    transactions = local.transactions;
    outbox = local.outbox;
    lastSyncedSeq = local.lastSyncedSeq;

    if (activeView === "detail" && selectedBankId) {
      const stillExists = piggyBanks.some(
        (b) => b.id === selectedBankId && b.deleted_at === null,
      );
      if (!stillExists) {
        activeView = "list";
        selectedBankId = null;
      }
    }
    resolveCoverUrls(piggyBanks);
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
    const savedTheme = localStorage.getItem("celengan_theme");
    applyTheme(savedTheme === "dark" ? "dark" : "light");

    const savedLayout = localStorage.getItem("celengan_card_layout");
    if (savedLayout === "compact" || savedLayout === "photo") {
      cardLayout = savedLayout;
    }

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
    authMode = "signin";
    authEmailInput = "";
    authNameInput = "";
    authPasswordInput = "";
    authError = null;
    activeView = "list";
    piggyBanks = [];
    transactions = [];
    outbox = [];
    coverUrls = {};
    selectedBankId = null;
  }

  function openNewBankModal() {
    editingBankId = null;
    editingCoverKey = null;
    bankNameInput = "";
    bankCurrencyInput = "IDR";
    bankTargetInput = "";
    bankInitialInput = "0";
    bankPlanAmountInput = "0";
    bankPlanFrequencyInput = "none";
    bankCoverFileInput = null;
    showCreateModal = true;
  }

  function openEditBankModal(bank: PiggyBank) {
    const cur = bank.currency || "IDR";
    editingBankId = bank.id;
    editingCoverKey = bank.cover_image_key ?? null;
    bankNameInput = bank.name;
    bankCurrencyInput = cur;
    bankTargetInput = formatNumericInput(String(bank.target_amount), cur);
    bankInitialInput = formatNumericInput(String(bank.initial_balance), cur) || "0";
    bankPlanAmountInput = formatNumericInput(String(bank.plan_amount ?? 0), cur) || "0";
    bankPlanFrequencyInput = bank.plan_frequency ?? "none";
    bankCoverFileInput = null;
    showCreateModal = true;
  }

  function reformatModalNominals(nextCurrency: string) {
    bankCurrencyInput = nextCurrency;
    bankTargetInput = formatNumericInput(bankTargetInput, nextCurrency);
    bankInitialInput = formatNumericInput(bankInitialInput, nextCurrency) || "0";
    bankPlanAmountInput = formatNumericInput(bankPlanAmountInput, nextCurrency) || "0";
  }

  async function handleSaveBank(e: SubmitEvent) {
    e.preventDefault();
    const name = bankNameInput.trim();
    const target = parseNumericInput(bankTargetInput);
    const initial = bankInitialInput.trim() === "" ? 0 : parseNumericInput(bankInitialInput);
    const planAmt =
      bankPlanAmountInput.trim() === "" ? 0 : parseNumericInput(bankPlanAmountInput);

    if (
      !name ||
      Number.isNaN(target) ||
      target < 0 ||
      Number.isNaN(initial) ||
      initial < 0 ||
      Number.isNaN(planAmt) ||
      planAmt < 0
    ) {
      errorBanner = "Isi nama celengan dan nominal angka yang valid (>= 0).";
      return;
    }

    bankSaving = true;
    errorBanner = null;
    try {
      let coverKey = editingCoverKey;
      if (bankCoverFileInput && online) {
        const token = await getAuthBearerToken();
        if (token) {
          const uploaded = await uploadReceiptFile(token, bankCoverFileInput, "covers");
          coverKey = uploaded.key;
          coverUrls = { ...coverUrls, [uploaded.key]: uploaded.url };
        }
      }

      const bank: PiggyBank = {
        id: editingBankId ?? crypto.randomUUID(),
        name,
        target_amount: target,
        initial_balance: initial,
        currency: bankCurrencyInput,
        plan_amount: planAmt,
        plan_frequency: planAmt > 0 ? bankPlanFrequencyInput : "none",
        cover_image_key: coverKey,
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
    } catch (err) {
      errorBanner = err instanceof Error ? err.message : "Gagal menyimpan celengan.";
    } finally {
      bankSaving = false;
    }
  }

  async function handleDeleteBank(bank: PiggyBank) {
    const deleted: PiggyBank = {
      ...bank,
      updated_at: new Date().toISOString(),
      deleted_at: new Date().toISOString(),
      pending_sync: true,
    };
    await savePiggyBankLocal(deleted);
    confirmDeleteBankId = null;
    activeView = "list";
    selectedBankId = null;
    await refreshFromLocal();
    await syncNow();
  }

  async function recordTransaction(
    bank: PiggyBank,
    txType: TxType,
    amount: number,
    note: string | null,
    file: File | null,
  ) {
    txSubmitting = true;
    errorBanner = null;
    try {
      let attachmentKey: string | null = null;
      if (file && online) {
        const token = await getAuthBearerToken();
        if (token) {
          const uploaded = await uploadReceiptFile(token, file, "receipts");
          attachmentKey = uploaded.key;
        }
      }

      const now = new Date().toISOString();
      const item: TransactionItem = {
        id: crypto.randomUUID(),
        piggy_bank_id: bank.id,
        tx_type: txType,
        amount,
        note,
        attachment_key: attachmentKey,
        occurred_at: now,
        created_at: now,
        deleted_at: null,
        server_seq: 0,
        pending_sync: true,
      };

      await saveTransactionLocal(item);
      await refreshFromLocal();
      await syncNow();
    } catch (err) {
      errorBanner = err instanceof Error ? err.message : "Gagal menyimpan transaksi.";
    } finally {
      txSubmitting = false;
    }
  }

  async function handleAddTransaction(e: SubmitEvent) {
    e.preventDefault();
    if (!selectedBank) return;
    const amount = parseNumericInput(txAmountInput);
    if (Number.isNaN(amount) || amount <= 0) {
      errorBanner = "Nominal transaksi harus lebih dari 0.";
      return;
    }

    await recordTransaction(
      selectedBank,
      txTypeInput,
      amount,
      txNoteInput.trim() || null,
      txFileInput,
    );
    txAmountInput = "";
    txNoteInput = "";
    txFileInput = null;
  }

  async function handleQuickPlanDeposit(bank: PiggyBank) {
    if (bank.plan_amount <= 0) return;
    await recordTransaction(
      bank,
      "deposit",
      bank.plan_amount,
      "Setoran sesuai rencana",
      null,
    );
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
</script>

<div class="min-h-screen flex flex-col">
  <header class="border-b border-[var(--surface-plate)] bg-[var(--surface-canvas)]">
    <div class="mx-auto max-w-[1280px] px-4 sm:px-8 py-4 flex flex-wrap items-center justify-between gap-3">
      <div class="flex items-center gap-3">
        <svg width="24" height="24" viewBox="0 0 24 24" aria-hidden="true" class="shrink-0">
          <circle cx="10" cy="12" r="7" fill="#0447ff" opacity="0.88" />
          <circle cx="15" cy="12" r="6" fill="#ff4704" opacity="0.85" />
        </svg>
        <div>
          <span class="text-lg font-medium tracking-tight text-[var(--text-ink)]">Celengan Sync</span>
          <p class="text-xs text-[var(--text-smoke)]">Pencatat tabungan offline dengan sinkronisasi cloud</p>
        </div>
      </div>

      <div class="flex flex-wrap items-center gap-2">
        <button
          type="button"
          onclick={() => toggleTheme()}
          class="min-h-[44px] rounded-full border border-[var(--btn-outline-border)] bg-[var(--btn-outline-bg)] px-4 py-2 text-sm font-medium text-[var(--btn-outline-text)] hover:bg-[var(--surface-card)]"
        >
          {theme === "light" ? "Mode Gelap" : "Mode Terang"}
        </button>

        {#if userEmail}
          <span
            class="inline-flex min-h-[44px] items-center gap-2 rounded-full border border-[var(--surface-plate)] bg-[var(--surface-card)] px-4 py-2 text-xs font-medium text-[var(--text-graphite)]"
          >
            <span
              class="h-2 w-2 rounded-full {online
                ? syncState === 'error'
                  ? 'bg-[var(--semantic-withdrawal)]'
                  : 'bg-[var(--semantic-deposit)]'
                : 'bg-[var(--text-smoke)]'}"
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
            class="min-h-[44px] rounded-full border border-[var(--btn-outline-border)] bg-[var(--btn-outline-bg)] px-4 py-2 text-sm font-medium text-[var(--btn-outline-text)] hover:bg-[var(--surface-card)] disabled:opacity-50"
          >
            Sinkronkan
          </button>

          <button
            type="button"
            onclick={() => handleLogout()}
            class="min-h-[44px] rounded-full border border-[var(--btn-outline-border)] bg-[var(--btn-outline-bg)] px-4 py-2 text-sm font-medium text-[var(--btn-outline-text)] hover:bg-[var(--surface-card)]"
          >
            Keluar ({userEmail})
          </button>
        {/if}
      </div>
    </div>
  </header>

  <main class="mx-auto w-full max-w-[1280px] flex-1 px-4 sm:px-8 py-8">
    {#if errorBanner}
      <div
        role="alert"
        class="mb-6 flex items-center justify-between gap-3 rounded-[20px] border border-[var(--semantic-withdrawal)] bg-[var(--semantic-alert-bg)] px-5 py-3 text-sm text-[var(--semantic-withdrawal)]"
      >
        <span>{errorBanner}</span>
        <button
          type="button"
          onclick={() => (errorBanner = null)}
          class="min-h-[44px] rounded-full px-3 font-medium underline"
        >
          Tutup
        </button>
      </div>
    {/if}

    {#if loading}
      <div class="rounded-[20px] bg-[var(--surface-card)] p-8 text-center text-sm text-[var(--text-smoke)]">
        Memuat catatan celengan dari penyimpanan perangkat...
      </div>
    {:else if !userEmail}
      <section class="mx-auto max-w-md rounded-[24px] bg-[var(--surface-card)] p-7 sm:p-8">
        <h1 class="display-whisper text-3xl text-[var(--text-ink)]">
          {authMode === "signin" ? "Masuk ke Akun Tabungan" : "Buat Akun Baru"}
        </h1>
        <p class="mt-2 text-sm text-[var(--text-smoke)]">
          Akun menjaga seluruh celengan dan riwayat transaksi tetap tersinkron antar perangkat.
        </p>

        {#if authError}
          <p
            role="alert"
            class="mt-4 rounded-lg border border-[var(--semantic-withdrawal)] bg-[var(--semantic-alert-bg)] p-3 text-sm text-[var(--semantic-withdrawal)]"
          >
            {authError}
          </p>
        {/if}

        <form onsubmit={handleAuthSubmit} class="mt-6 space-y-4">
          {#if authMode === "signup"}
            <div>
              <label for="auth-name" class="block text-sm font-medium text-[var(--text-graphite)]">
                Nama
              </label>
              <input
                id="auth-name"
                type="text"
                bind:value={authNameInput}
                placeholder="Nama kamu"
                class="mt-1.5 min-h-[44px] w-full rounded-lg border border-[var(--surface-plate)] bg-[var(--surface-elevated)] px-3 py-2 text-[var(--text-ink)]"
              />
            </div>
          {/if}

          <div>
            <label for="auth-email" class="block text-sm font-medium text-[var(--text-graphite)]">
              Email
            </label>
            <input
              id="auth-email"
              type="email"
              required
              bind:value={authEmailInput}
              placeholder="email@example.com"
              class="mt-1.5 min-h-[44px] w-full rounded-lg border border-[var(--surface-plate)] bg-[var(--surface-elevated)] px-3 py-2 text-[var(--text-ink)]"
            />
          </div>

          {#if authClient}
            <div>
              <label for="auth-password" class="block text-sm font-medium text-[var(--text-graphite)]">
                Kata Sandi
              </label>
              <input
                id="auth-password"
                type="password"
                required
                minlength="8"
                bind:value={authPasswordInput}
                placeholder="Minimal 8 karakter"
                class="mt-1.5 min-h-[44px] w-full rounded-lg border border-[var(--surface-plate)] bg-[var(--surface-elevated)] px-3 py-2 text-[var(--text-ink)]"
              />
            </div>
          {/if}

          <button
            type="submit"
            disabled={authPending}
            class="min-h-[44px] w-full rounded-full bg-[var(--btn-primary-bg)] px-5 py-2.5 text-sm font-medium text-[var(--btn-primary-text)] hover:opacity-90 disabled:opacity-50"
          >
            {authPending
              ? "Memproses..."
              : authMode === "signin"
                ? "Masuk dan Sinkronkan"
                : "Daftar Akun"}
          </button>
        </form>

        {#if authClient}
          <div class="mt-5 text-center text-sm text-[var(--text-smoke)]">
            {#if authMode === "signin"}
              Belum punya akun?
              <button
                type="button"
                onclick={() => {
                  authMode = "signup";
                  authError = null;
                }}
                class="min-h-[44px] px-1 font-medium text-[var(--text-ink)] underline"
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
                class="min-h-[44px] px-1 font-medium text-[var(--text-ink)] underline"
              >
                Masuk
              </button>
            {/if}
          </div>
        {/if}
      </section>
    {:else if activeView === "list"}
      <!-- PAGE 1: Piggy Bank Overview & Selection List -->
      <section
        aria-label="Ringkasan tabungan"
        class="mb-8 rounded-[24px] bg-[var(--surface-card)] p-6 sm:p-8 flex flex-col gap-6 md:flex-row md:items-end md:justify-between"
      >
        <div>
          <p class="text-sm text-[var(--text-smoke)]">Total tabungan terkumpul</p>
          {#if totalsByCurrency.length <= 1}
            <h1 class="display-whisper mt-1 text-3xl sm:text-5xl text-[var(--text-ink)] tabular-nums">
              {formatMoney(
                totalsByCurrency[0]?.total ?? 0,
                totalsByCurrency[0]?.currency ?? "IDR",
              )}
            </h1>
          {:else}
            <h1 class="display-whisper mt-1 text-3xl sm:text-4xl text-[var(--text-ink)] tabular-nums">
              {formatMoney(totalsByCurrency[0].total, totalsByCurrency[0].currency)}
            </h1>
            <div class="mt-2 flex flex-wrap gap-2">
              {#each totalsByCurrency.slice(1) as item}
                <span class="rounded-full border border-[var(--surface-plate)] bg-[var(--surface-elevated)] px-3 py-1 text-xs font-medium text-[var(--text-graphite)] tabular-nums">
                  + {formatMoney(item.total, item.currency)} ({item.currency})
                </span>
              {/each}
            </div>
          {/if}
        </div>

        <div class="flex flex-wrap items-center gap-6">
          <div>
            <p class="text-xs text-[var(--text-smoke)]">Berlangsung</p>
            <p class="mt-0.5 text-xl font-medium text-[var(--text-ink)] tabular-nums">
              {ongoingBanks.length} celengan
            </p>
          </div>
          <div class="h-8 w-px bg-[var(--surface-plate)]" aria-hidden="true"></div>
          <div>
            <p class="text-xs text-[var(--text-smoke)]">Tercapai</p>
            <p class="mt-0.5 text-xl font-medium text-[var(--semantic-deposit)] tabular-nums">
              {achievedBanks.length} celengan
            </p>
          </div>
          <button
            type="button"
            onclick={() => openNewBankModal()}
            class="min-h-[44px] rounded-full bg-[var(--btn-primary-bg)] px-5 py-2.5 text-sm font-medium text-[var(--btn-primary-text)] hover:opacity-90"
          >
            Buat Celengan
          </button>
        </div>
      </section>

      <section aria-label="Daftar celengan" class="space-y-5">
        <div class="flex flex-wrap items-center justify-between gap-3">
          <div
            class="inline-flex rounded-full border border-[var(--surface-plate)] bg-[var(--surface-card)] p-1"
            role="tablist"
          >
            <button
              type="button"
              role="tab"
              aria-selected={goalTab === "ongoing"}
              onclick={() => (goalTab = "ongoing")}
              class="min-h-[44px] inline-flex items-center gap-2 rounded-full px-4 text-sm font-medium {goalTab === 'ongoing'
                ? 'bg-[var(--surface-elevated)] text-[var(--text-ink)] shadow-sm'
                : 'text-[var(--text-smoke)] hover:text-[var(--text-ink)]'}"
            >
              {#if goalTab === "ongoing"}
                <span class="h-1.5 w-1.5 rounded-full bg-[#ff4704]" aria-hidden="true"></span>
              {/if}
              Berlangsung ({ongoingBanks.length})
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={goalTab === "achieved"}
              onclick={() => (goalTab = "achieved")}
              class="min-h-[44px] inline-flex items-center gap-2 rounded-full px-4 text-sm font-medium {goalTab === 'achieved'
                ? 'bg-[var(--surface-elevated)] text-[var(--text-ink)] shadow-sm'
                : 'text-[var(--text-smoke)] hover:text-[var(--text-ink)]'}"
            >
              {#if goalTab === "achieved"}
                <span class="h-1.5 w-1.5 rounded-full bg-[var(--semantic-deposit)]" aria-hidden="true"></span>
              {/if}
              Tercapai ({achievedBanks.length})
            </button>
          </div>

          <div
            class="inline-flex rounded-full border border-[var(--surface-plate)] bg-[var(--surface-card)] p-1"
            role="group"
            aria-label="Tema tampilan kartu"
          >
            <button
              type="button"
              onclick={() => setCardLayout("photo")}
              aria-pressed={cardLayout === "photo"}
              class="min-h-[44px] rounded-full px-4 text-xs font-medium {cardLayout === 'photo'
                ? 'bg-[var(--surface-elevated)] text-[var(--text-ink)] shadow-sm'
                : 'text-[var(--text-smoke)] hover:text-[var(--text-ink)]'}"
            >
              Foto Besar
            </button>
            <button
              type="button"
              onclick={() => setCardLayout("compact")}
              aria-pressed={cardLayout === "compact"}
              class="min-h-[44px] rounded-full px-4 text-xs font-medium {cardLayout === 'compact'
                ? 'bg-[var(--surface-elevated)] text-[var(--text-ink)] shadow-sm'
                : 'text-[var(--text-smoke)] hover:text-[var(--text-ink)]'}"
            >
              Compact
            </button>
          </div>
        </div>

        {#if visibleBanks.length === 0}
          <div class="rounded-[20px] border border-dashed border-[var(--surface-plate)] bg-[var(--surface-card)] p-8 text-center">
            <p class="text-sm font-medium text-[var(--text-ink)]">
              {goalTab === "ongoing"
                ? "Belum ada celengan yang sedang berjalan."
                : "Belum ada celengan yang mencapai target."}
            </p>
            <p class="mt-1 text-sm text-[var(--text-smoke)]">
              {goalTab === "ongoing"
                ? "Tekan Buat Celengan di atas untuk mulai menabung."
                : "Teruskan setoranmu pada tab Berlangsung hingga mencapai 100%."}
            </p>
          </div>
        {:else}
          <ul
            class="grid grid-cols-1 gap-4 {cardLayout === 'photo'
              ? 'md:grid-cols-2 lg:grid-cols-3'
              : 'md:grid-cols-2'}"
          >
            {#each visibleBanks as bank (bank.id)}
              {@const cur = bank.currency || "IDR"}
              {@const bal = bankBalance(bank)}
              {@const prog = getProgressStyle(bal, bank.target_amount)}
              {@const goal = estimateGoal(bank, bal)}
              <li>
                <button
                  type="button"
                  onclick={() => openBankDetail(bank)}
                  class="w-full text-left rounded-[20px] border border-[var(--surface-plate)] bg-[var(--surface-card)] hover:bg-[var(--surface-elevated)] transition-colors overflow-hidden flex flex-col"
                >
                  {#if cardLayout === "photo"}
                    <div class="w-full aspect-[16/9] bg-[var(--surface-plate)] overflow-hidden">
                      {#if bank.cover_image_key && coverUrls[bank.cover_image_key]}
                        <img
                          src={coverUrls[bank.cover_image_key]}
                          alt={`Foto tujuan ${bank.name}`}
                          width="640"
                          height="360"
                          class="h-full w-full object-cover"
                        />
                      {:else}
                        <div class="h-full w-full flex flex-col items-center justify-center gap-1 px-4 text-center">
                          <span class="display-whisper text-3xl text-[var(--text-graphite)]">
                            {bank.name.slice(0, 2).toUpperCase()}
                          </span>
                          <span class="text-xs text-[var(--text-smoke)]">{cur}</span>
                        </div>
                      {/if}
                    </div>
                  {/if}

                  <div class="p-5 w-full">
                    <div class="flex items-start gap-3.5">
                      {#if cardLayout === "compact"}
                        {#if bank.cover_image_key && coverUrls[bank.cover_image_key]}
                          <img
                            src={coverUrls[bank.cover_image_key]}
                            alt={`Foto tujuan ${bank.name}`}
                            width="56"
                            height="56"
                            class="h-14 w-14 shrink-0 rounded-xl object-cover border border-[var(--surface-plate)]"
                          />
                        {:else}
                          <div
                            class="flex h-14 w-14 shrink-0 items-center justify-center rounded-xl bg-[var(--surface-plate)] text-base font-medium text-[var(--text-graphite)]"
                            aria-hidden="true"
                          >
                            {bank.name.slice(0, 2).toUpperCase()}
                          </div>
                        {/if}
                      {/if}

                      <div class="min-w-0 flex-1">
                        <div class="flex items-center justify-between gap-2">
                          <span class="truncate font-medium text-[var(--text-ink)]">
                            {bank.name}
                          </span>
                          <span
                            class="shrink-0 rounded-full px-3 py-0.5 text-xs font-semibold tabular-nums"
                            style="background-color: {prog.bgVar}; color: {prog.fgVar};"
                          >
                            {bal < 0 ? "Minus" : `${prog.pct}%`}
                          </span>
                        </div>
                        <div class="mt-1 text-xl font-medium text-[var(--text-ink)] tabular-nums">
                          {formatMoney(bal, cur)}
                        </div>
                        <div class="text-xs text-[var(--text-smoke)] tabular-nums">
                          Target {formatMoney(bank.target_amount, cur)} ({cur}) · {goal.remainingText}
                        </div>
                      </div>
                    </div>

                    <div class="mt-3.5 h-2.5 w-full overflow-hidden rounded-full bg-[var(--surface-plate)]">
                      <div
                        class="h-full rounded-full transition-all"
                        style="width: {bal < 0 ? 100 : prog.pct}%; background-color: {prog.fgVar};"
                      ></div>
                    </div>

                    {#if goal.etaText}
                      <p class="mt-2.5 text-xs text-[var(--text-smoke)]">{goal.etaText}</p>
                    {/if}

                    <div class="mt-3 flex items-center justify-between text-xs text-[var(--text-graphite)] pt-2.5 border-t border-[var(--surface-plate)]">
                      <span>Ketuk untuk setor, tarik & riwayat</span>
                      <span aria-hidden="true">→</span>
                    </div>
                  </div>
                </button>
              </li>
            {/each}
          </ul>
        {/if}
      </section>
    {:else if selectedBank}
      <!-- PAGE 2: Dedicated Piggy Bank Detail & Transaction Page -->
      {@const cur = selectedBank.currency || "IDR"}
      {@const curMeta = getCurrencyMeta(cur)}
      {@const selBal = bankBalance(selectedBank)}
      {@const selProg = getProgressStyle(selBal, selectedBank.target_amount)}
      {@const selGoal = estimateGoal(selectedBank, selBal)}

      <div class="mb-5 flex flex-wrap items-center justify-between gap-3">
        <button
          type="button"
          onclick={() => backToList()}
          class="min-h-[44px] rounded-full border border-[var(--btn-outline-border)] bg-[var(--btn-outline-bg)] px-4 py-2 text-sm font-medium text-[var(--btn-outline-text)] hover:bg-[var(--surface-card)]"
        >
          ← Kembali ke Daftar
        </button>

        <div class="flex flex-wrap items-center gap-2">
          <button
            type="button"
            onclick={() => openEditBankModal(selectedBank)}
            class="min-h-[44px] rounded-full border border-[var(--btn-outline-border)] bg-[var(--btn-outline-bg)] px-4 py-2 text-sm font-medium text-[var(--btn-outline-text)] hover:bg-[var(--surface-card)]"
          >
            Ubah Celengan
          </button>

          {#if confirmDeleteBankId === selectedBank.id}
            <button
              type="button"
              onclick={() => handleDeleteBank(selectedBank)}
              class="min-h-[44px] rounded-full bg-[var(--semantic-withdrawal)] px-4 py-2 text-sm font-medium text-white"
            >
              Ya, Hapus
            </button>
            <button
              type="button"
              onclick={() => (confirmDeleteBankId = null)}
              class="min-h-[44px] rounded-full border border-[var(--btn-outline-border)] px-4 py-2 text-sm text-[var(--text-smoke)]"
            >
              Batal
            </button>
          {:else}
            <button
              type="button"
              onclick={() => (confirmDeleteBankId = selectedBank.id)}
              class="min-h-[44px] rounded-full border border-[var(--surface-plate)] px-4 py-2 text-sm font-medium text-[var(--semantic-withdrawal)] hover:bg-[var(--semantic-alert-bg)]"
            >
              Hapus Celengan
            </button>
          {/if}
        </div>
      </div>

      <div class="grid grid-cols-1 gap-6 lg:grid-cols-12">
        <!-- Left Detail Column: Goal Banner & Progress -->
        <section class="lg:col-span-5 space-y-4">
          <div
            class="rounded-[24px] border border-[var(--surface-plate)] bg-[var(--surface-elevated)] overflow-hidden"
            style="box-shadow: var(--shadow-subtle);"
          >
            {#if selectedBank.cover_image_key && coverUrls[selectedBank.cover_image_key]}
              <div class="w-full aspect-[16/9] bg-[var(--surface-plate)]">
                <img
                  src={coverUrls[selectedBank.cover_image_key]}
                  alt={`Foto tujuan ${selectedBank.name}`}
                  width="640"
                  height="360"
                  class="h-full w-full object-cover"
                />
              </div>
            {/if}

            <div class="p-6 space-y-4">
              <div class="flex flex-wrap items-start justify-between gap-2">
                <div>
                  <span class="text-xs font-medium text-[var(--text-smoke)]">Mata Uang: {cur}</span>
                  <h1 class="display-whisper mt-0.5 text-3xl text-[var(--text-ink)]">
                    {selectedBank.name}
                  </h1>
                </div>

                <span
                  class="rounded-full px-3.5 py-1 text-xs font-semibold tabular-nums"
                  style="background-color: {selProg.bgVar}; color: {selProg.fgVar};"
                >
                  {selBal < 0 ? "Saldo Minus" : `${selProg.pct}%`}
                </span>
              </div>

              <div>
                <p class="text-xs text-[var(--text-smoke)]">Saldo terkumpul</p>
                <p class="display-whisper mt-0.5 text-4xl text-[var(--text-ink)] tabular-nums">
                  {formatMoney(selBal, cur)}
                </p>
                <p class="mt-1 text-sm text-[var(--text-smoke)] tabular-nums">
                  Target {formatMoney(selectedBank.target_amount, cur)} · {selGoal.remainingText}
                </p>
              </div>

              <div class="h-3 w-full overflow-hidden rounded-full bg-[var(--surface-plate)]">
                <div
                  class="h-full rounded-full transition-all"
                  style="width: {selBal < 0 ? 100 : selProg.pct}%; background-color: {selProg.fgVar};"
                ></div>
              </div>

              {#if selGoal.etaText}
                <p class="text-xs text-[var(--text-smoke)]">{selGoal.etaText}</p>
              {/if}

              {#if selBal < 0}
                <p class="text-xs font-medium text-[var(--semantic-withdrawal)]">
                  Saldo negatif akibat penarikan melebihi dana tercatat.
                </p>
              {/if}

              {#if selectedBank.plan_amount > 0 && !selGoal.isAchieved}
                <button
                  type="button"
                  disabled={txSubmitting}
                  onclick={() => handleQuickPlanDeposit(selectedBank)}
                  class="min-h-[44px] w-full rounded-full bg-[var(--btn-primary-bg)] px-5 py-2.5 text-sm font-medium text-[var(--btn-primary-text)] hover:opacity-90 disabled:opacity-50 tabular-nums"
                >
                  + Setor Cepat {formatMoney(selectedBank.plan_amount, cur)}
                </button>
              {/if}
            </div>
          </div>
        </section>

        <!-- Right Detail Column: Add/Withdraw Form & History -->
        <section class="lg:col-span-7 space-y-5">
          <div
            class="rounded-[24px] border border-[var(--surface-plate)] bg-[var(--surface-elevated)] p-6"
            style="box-shadow: var(--shadow-subtle);"
          >
            <h2 class="text-lg font-medium text-[var(--text-ink)]">Catat Setoran atau Penarikan</h2>

            <form onsubmit={handleAddTransaction} class="mt-4 space-y-4">
              <div class="grid grid-cols-2 gap-2" role="group" aria-label="Jenis transaksi">
                <button
                  type="button"
                  onclick={() => (txTypeInput = "deposit")}
                  class="min-h-[44px] rounded-full border px-4 py-2 text-sm font-medium {txTypeInput === 'deposit'
                    ? 'border-transparent bg-[var(--btn-primary-bg)] text-[var(--btn-primary-text)]'
                    : 'border-[var(--btn-outline-border)] bg-[var(--btn-outline-bg)] text-[var(--btn-outline-text)]'}"
                >
                  Setor Dana
                </button>
                <button
                  type="button"
                  onclick={() => (txTypeInput = "withdrawal")}
                  class="min-h-[44px] rounded-full border px-4 py-2 text-sm font-medium {txTypeInput === 'withdrawal'
                    ? 'border-transparent bg-[var(--semantic-withdrawal)] text-white'
                    : 'border-[var(--btn-outline-border)] bg-[var(--btn-outline-bg)] text-[var(--btn-outline-text)]'}"
                >
                  Tarik Dana
                </button>
              </div>

              <div class="flex flex-wrap gap-2" aria-label="Pilihan nominal cepat">
                {#each curMeta.presets as preset}
                  <button
                    type="button"
                    onclick={() => (txAmountInput = formatNumericInput(String(preset), cur))}
                    class="min-h-[44px] rounded-full border border-[var(--btn-outline-border)] bg-[var(--surface-card)] px-3.5 text-xs font-medium text-[var(--text-ink)] hover:border-[var(--text-ink)] tabular-nums"
                  >
                    {formatMoney(preset, cur)}
                  </button>
                {/each}
              </div>

              <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div>
                  <label for="tx-amount" class="block text-sm font-medium text-[var(--text-graphite)]">
                    Nominal ({cur})
                  </label>
                  <input
                    id="tx-amount"
                    type="text"
                    inputmode="numeric"
                    required
                    value={txAmountInput}
                    oninput={(ev) => {
                      const target = ev.currentTarget as HTMLInputElement;
                      txAmountInput = formatNumericInput(target.value, cur);
                    }}
                    placeholder={formatNumericInput("50000", cur)}
                    class="mt-1.5 min-h-[44px] w-full rounded-lg border border-[var(--surface-plate)] bg-[var(--surface-canvas)] px-3 py-2 text-[var(--text-ink)] tabular-nums"
                  />
                </div>
                <div>
                  <label for="tx-note" class="block text-sm font-medium text-[var(--text-graphite)]">
                    Catatan (opsional)
                  </label>
                  <input
                    id="tx-note"
                    type="text"
                    maxlength="250"
                    bind:value={txNoteInput}
                    placeholder="Misal: Sisihan harian"
                    class="mt-1.5 min-h-[44px] w-full rounded-lg border border-[var(--surface-plate)] bg-[var(--surface-canvas)] px-3 py-2 text-[var(--text-ink)]"
                  />
                </div>
              </div>

              <div>
                <label for="tx-file" class="block text-sm font-medium text-[var(--text-graphite)]">
                  Bukti foto atau struk (opsional, diunggah saat online)
                </label>
                <input
                  id="tx-file"
                  type="file"
                  accept="image/*,application/pdf"
                  onchange={(ev) => {
                    const target = ev.currentTarget as HTMLInputElement;
                    txFileInput = target.files?.[0] ?? null;
                  }}
                  class="mt-1.5 block w-full text-sm text-[var(--text-smoke)]"
                />
              </div>

              <button
                type="submit"
                disabled={txSubmitting}
                class="min-h-[44px] w-full rounded-full bg-[var(--btn-primary-bg)] px-5 py-2.5 text-sm font-medium text-[var(--btn-primary-text)] hover:opacity-90 disabled:opacity-50"
              >
                {txSubmitting ? "Menyimpan..." : "Simpan Transaksi"}
              </button>
            </form>
          </div>

          <div class="rounded-[20px] bg-[var(--surface-card)] p-6">
            <h3 class="text-base font-medium text-[var(--text-ink)]">Riwayat Transaksi</h3>

            {#if selectedTransactions.length === 0}
              <p class="mt-3 text-sm text-[var(--text-smoke)]">
                Belum ada transaksi untuk celengan ini. Catat setoran pertamamu di atas.
              </p>
            {:else}
              <ul class="mt-3 divide-y divide-[var(--surface-plate)]">
                {#each selectedTransactions as item (item.id)}
                  <li class="flex flex-wrap items-center justify-between gap-2 py-3.5">
                    <div>
                      <div class="flex items-center gap-2">
                        <span
                          class="font-medium tabular-nums {item.tx_type === 'deposit'
                            ? 'text-[var(--semantic-deposit)]'
                            : 'text-[var(--semantic-withdrawal)]'}"
                        >
                          {item.tx_type === "deposit" ? "+" : "-"}
                          {formatMoney(item.amount, cur)}
                        </span>
                        {#if item.pending_sync}
                          <span class="rounded-full border border-[var(--surface-plate)] bg-[var(--surface-elevated)] px-2.5 py-0.5 text-xs text-[var(--text-smoke)]">
                            Menunggu sync
                          </span>
                        {/if}
                      </div>
                      {#if item.note}
                        <p class="text-sm text-[var(--text-ink)]">{item.note}</p>
                      {/if}
                      <p class="text-xs text-[var(--text-smoke)]">
                        {new Date(item.occurred_at).toLocaleString("id-ID")}
                      </p>
                    </div>

                    <div class="flex items-center gap-2">
                      {#if item.attachment_key}
                        <button
                          type="button"
                          onclick={() => handleOpenAttachment(item.attachment_key!)}
                          class="min-h-[44px] rounded-full border border-[var(--btn-outline-border)] bg-[var(--btn-outline-bg)] px-3.5 text-xs font-medium text-[var(--btn-outline-text)]"
                        >
                          Lihat Bukti
                        </button>
                      {/if}
                      <button
                        type="button"
                        onclick={() => handleDeleteTransaction(item)}
                        class="min-h-[44px] rounded-full px-3 text-xs font-medium text-[var(--semantic-withdrawal)] hover:bg-[var(--semantic-alert-bg)]"
                      >
                        Hapus
                      </button>
                    </div>
                  </li>
                {/each}
              </ul>
            {/if}
          </div>
        </section>
      </div>
    {/if}
  </main>

  <footer class="border-t border-[var(--surface-plate)] bg-[var(--surface-canvas)] py-4 text-center text-xs text-[var(--text-smoke)]">
    Celengan Sync, penyimpanan lokal IndexedDB dengan sinkronisasi Neon Lakebase Postgres.
  </footer>
</div>

{#if showCreateModal}
  <div
    class="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4"
    role="dialog"
    aria-modal="true"
    aria-labelledby="modal-title"
  >
    <div
      class="w-full max-w-md max-h-[90dvh] overflow-y-auto rounded-[24px] border border-[var(--surface-plate)] bg-[var(--surface-elevated)] p-6"
      style="box-shadow: var(--shadow-subtle);"
    >
      <div class="flex items-center justify-between gap-2">
        <h2 id="modal-title" class="display-whisper text-2xl text-[var(--text-ink)]">
          {editingBankId ? "Ubah Celengan" : "Buat Celengan Baru"}
        </h2>
        <button
          type="button"
          onclick={() => (showCreateModal = false)}
          aria-label="Tutup dialog"
          class="min-h-[44px] rounded-full px-3.5 text-sm font-medium text-[var(--text-smoke)] hover:bg-[var(--surface-card)]"
        >
          Tutup
        </button>
      </div>

      <form onsubmit={handleSaveBank} class="mt-5 space-y-4">
        <div class="grid grid-cols-1 gap-3 sm:grid-cols-3">
          <div class="sm:col-span-2">
            <label for="bank-name" class="block text-sm font-medium text-[var(--text-graphite)]">
              Nama Celengan
            </label>
            <input
              id="bank-name"
              type="text"
              required
              maxlength="100"
              bind:value={bankNameInput}
              placeholder="Misal: Dana Darurat"
              class="mt-1.5 min-h-[44px] w-full rounded-lg border border-[var(--surface-plate)] bg-[var(--surface-canvas)] px-3 py-2 text-[var(--text-ink)]"
            />
          </div>

          <div>
            <label for="bank-currency" class="block text-sm font-medium text-[var(--text-graphite)]">
              Mata Uang
            </label>
            <select
              id="bank-currency"
              value={bankCurrencyInput}
              onchange={(ev) => {
                const target = ev.currentTarget as HTMLSelectElement;
                reformatModalNominals(target.value);
              }}
              class="mt-1.5 min-h-[44px] w-full rounded-lg border border-[var(--surface-plate)] bg-[var(--surface-canvas)] px-3 py-2 text-sm text-[var(--text-ink)]"
            >
              {#each CURRENCIES as c}
                <option value={c.code}>{c.code}</option>
              {/each}
            </select>
          </div>
        </div>

        <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div>
            <label for="bank-target" class="block text-sm font-medium text-[var(--text-graphite)]">
              Target Nominal ({bankCurrencyInput})
            </label>
            <input
              id="bank-target"
              type="text"
              inputmode="numeric"
              required
              value={bankTargetInput}
              oninput={(ev) => {
                const target = ev.currentTarget as HTMLInputElement;
                bankTargetInput = formatNumericInput(target.value, bankCurrencyInput);
              }}
              placeholder={formatNumericInput("5000000", bankCurrencyInput)}
              class="mt-1.5 min-h-[44px] w-full rounded-lg border border-[var(--surface-plate)] bg-[var(--surface-canvas)] px-3 py-2 text-[var(--text-ink)] tabular-nums"
            />
          </div>

          <div>
            <label for="bank-initial" class="block text-sm font-medium text-[var(--text-graphite)]">
              Saldo Awal ({bankCurrencyInput})
            </label>
            <input
              id="bank-initial"
              type="text"
              inputmode="numeric"
              required
              value={bankInitialInput}
              oninput={(ev) => {
                const target = ev.currentTarget as HTMLInputElement;
                bankInitialInput = formatNumericInput(target.value, bankCurrencyInput);
              }}
              class="mt-1.5 min-h-[44px] w-full rounded-lg border border-[var(--surface-plate)] bg-[var(--surface-canvas)] px-3 py-2 text-[var(--text-ink)] tabular-nums"
            />
          </div>
        </div>

        <div class="rounded-[16px] bg-[var(--surface-card)] p-4 space-y-3">
          <p class="text-xs font-medium text-[var(--text-graphite)]">
            Rencana Pengisian (opsional, untuk hitung estimasi tercapai)
          </p>
          <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <div>
              <label for="bank-plan-freq" class="block text-xs text-[var(--text-smoke)]">
                Frekuensi
              </label>
              <select
                id="bank-plan-freq"
                bind:value={bankPlanFrequencyInput}
                class="mt-1 min-h-[44px] w-full rounded-lg border border-[var(--surface-plate)] bg-[var(--surface-elevated)] px-3 py-2 text-sm text-[var(--text-ink)]"
              >
                <option value="none">Tidak diatur</option>
                <option value="daily">Harian</option>
                <option value="weekly">Mingguan</option>
                <option value="monthly">Bulanan</option>
              </select>
            </div>
            <div>
              <label for="bank-plan-amount" class="block text-xs text-[var(--text-smoke)]">
                Nominal per Periode ({bankCurrencyInput})
              </label>
              <input
                id="bank-plan-amount"
                type="text"
                inputmode="numeric"
                value={bankPlanAmountInput}
                oninput={(ev) => {
                  const target = ev.currentTarget as HTMLInputElement;
                  bankPlanAmountInput = formatNumericInput(target.value, bankCurrencyInput);
                }}
                disabled={bankPlanFrequencyInput === "none"}
                placeholder={formatNumericInput("50000", bankCurrencyInput)}
                class="mt-1 min-h-[44px] w-full rounded-lg border border-[var(--surface-plate)] bg-[var(--surface-elevated)] px-3 py-2 text-sm text-[var(--text-ink)] tabular-nums disabled:opacity-50"
              />
            </div>
          </div>
        </div>

        <div>
          <label for="bank-cover" class="block text-sm font-medium text-[var(--text-graphite)]">
            Foto tujuan celengan (opsional, diunggah saat online)
          </label>
          <input
            id="bank-cover"
            type="file"
            accept="image/*"
            onchange={(ev) => {
              const target = ev.currentTarget as HTMLInputElement;
              bankCoverFileInput = target.files?.[0] ?? null;
            }}
            class="mt-1.5 block w-full text-sm text-[var(--text-smoke)]"
          />
        </div>

        <div class="flex justify-end gap-2 pt-2">
          <button
            type="button"
            onclick={() => (showCreateModal = false)}
            class="min-h-[44px] rounded-full border border-[var(--btn-outline-border)] bg-[var(--btn-outline-bg)] px-5 py-2 text-sm font-medium text-[var(--btn-outline-text)]"
          >
            Batal
          </button>
          <button
            type="submit"
            disabled={bankSaving}
            class="min-h-[44px] rounded-full bg-[var(--btn-primary-bg)] px-5 py-2 text-sm font-medium text-[var(--btn-primary-text)] hover:opacity-90 disabled:opacity-50"
          >
            {bankSaving ? "Menyimpan..." : "Simpan Celengan"}
          </button>
        </div>
      </form>
    </div>
  </div>
{/if}
