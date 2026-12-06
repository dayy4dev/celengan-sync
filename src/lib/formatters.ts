export interface CurrencyMeta {
  code: string;
  label: string;
  locale: string;
  presets: number[];
}

export const CURRENCIES: CurrencyMeta[] = [
  { code: "IDR", label: "IDR (Rp) - Rupiah", locale: "id-ID", presets: [10000, 20000, 50000, 100000] },
  { code: "USD", label: "USD ($) - US Dollar", locale: "en-US", presets: [5, 10, 25, 50] },
  { code: "SGD", label: "SGD (S$) - Singapore Dollar", locale: "en-SG", presets: [10, 20, 50, 100] },
  { code: "MYR", label: "MYR (RM) - Ringgit", locale: "ms-MY", presets: [10, 20, 50, 100] },
  { code: "EUR", label: "EUR (€) - Euro", locale: "de-DE", presets: [10, 20, 50, 100] },
  { code: "JPY", label: "JPY (¥) - Yen", locale: "ja-JP", presets: [500, 1000, 5000, 10000] },
  { code: "GBP", label: "GBP (£) - Pound", locale: "en-GB", presets: [10, 20, 50, 100] },
  { code: "AUD", label: "AUD (A$) - Australian Dollar", locale: "en-AU", presets: [10, 20, 50, 100] },
];

export function getCurrencyMeta(code?: string): CurrencyMeta {
  const upper = (code ?? "IDR").toUpperCase();
  return CURRENCIES.find((c) => c.code === upper) ?? CURRENCIES[0];
}

export function formatMoney(amount: number, currency = "IDR"): string {
  const meta = getCurrencyMeta(currency);
  return new Intl.NumberFormat(meta.locale, {
    style: "currency",
    currency: meta.code,
    maximumFractionDigits: 0,
  }).format(amount);
}

export function formatNumericInput(raw: string, currency = "IDR"): string {
  const digits = raw.replace(/\D/g, "");
  if (!digits) return "";
  const parsed = Number.parseInt(digits, 10);
  if (Number.isNaN(parsed)) return "";
  const meta = getCurrencyMeta(currency);
  return new Intl.NumberFormat(meta.locale, {
    maximumFractionDigits: 0,
  }).format(parsed);
}

export function parseNumericInput(formatted: string): number {
  const digits = formatted.replace(/\D/g, "");
  if (!digits) return Number.NaN;
  return Number.parseInt(digits, 10);
}

export function getProgressStyle(
  balance: number,
  target: number,
): {
  pct: number;
  bgVar: string;
  fgVar: string;
} {
  if (balance < 0) {
    return {
      pct: 0,
      bgVar: "var(--prog-neg-bg)",
      fgVar: "var(--prog-neg-fg)",
    };
  }
  const pct = target <= 0 ? (balance > 0 ? 100 : 0) : Math.max(0, Math.min(100, Math.round((balance / target) * 100)));

  if (target > 0 && balance >= target) {
    return { pct: 100, bgVar: "var(--prog-done-bg)", fgVar: "var(--prog-done-fg)" };
  }
  if (pct >= 60) {
    return { pct, bgVar: "var(--prog-high-bg)", fgVar: "var(--prog-high-fg)" };
  }
  if (pct >= 25) {
    return { pct, bgVar: "var(--prog-mid-bg)", fgVar: "var(--prog-mid-fg)" };
  }
  return { pct, bgVar: "var(--prog-low-bg)", fgVar: "var(--prog-low-fg)" };
}
