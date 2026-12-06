package id.celengansync.nativeapp

import uniffi.celengan_core.PlanKind

data class CurrencyMeta(
    val code: String,
    val label: String,
    val locale: String,
    val presets: List<Long>,
)

object Currencies {
    val all = listOf(
        CurrencyMeta("IDR", "IDR (Rp) - Rupiah", "in-ID", listOf(10_000, 20_000, 50_000, 100_000)),
        CurrencyMeta("USD", "USD ($) - US Dollar", "en-US", listOf(5, 10, 25, 50)),
        CurrencyMeta("SGD", "SGD (S$) - Singapore Dollar", "en-SG", listOf(10, 20, 50, 100)),
        CurrencyMeta("MYR", "MYR (RM) - Ringgit", "ms-MY", listOf(10, 20, 50, 100)),
        CurrencyMeta("EUR", "EUR (€) - Euro", "de-DE", listOf(10, 20, 50, 100)),
        CurrencyMeta("JPY", "JPY (¥) - Yen", "ja-JP", listOf(500, 1_000, 5_000, 10_000)),
        CurrencyMeta("GBP", "GBP (£) - Pound", "en-GB", listOf(10, 20, 50, 100)),
        CurrencyMeta("AUD", "AUD (A$) - Australian Dollar", "en-AU", listOf(10, 20, 50, 100)),
    )

    fun of(code: String?): CurrencyMeta =
        all.firstOrNull { it.code == (code ?: "IDR").uppercase() } ?: all.first()

    fun money(amount: Long, code: String?): String {
        val meta = of(code)
        val formatter = java.text.NumberFormat.getCurrencyInstance(java.util.Locale.forLanguageTag(meta.locale))
        formatter.maximumFractionDigits = 0
        return formatter.format(amount)
    }

    fun plain(amount: Long): String {
        val formatter = java.text.NumberFormat.getIntegerInstance(java.util.Locale.forLanguageTag("in-ID"))
        return formatter.format(amount)
    }

    fun parse(input: String): Long = input.filter { it.isDigit() }.toLongOrNull() ?: 0L
}

enum class PlanLabels(val kind: PlanKind, val label: String) {
    NONE(PlanKind.NONE, "Tanpa rencana"),
    DAILY(PlanKind.DAILY, "Harian"),
    WEEKLY(PlanKind.WEEKLY, "Mingguan"),
    MONTHLY(PlanKind.MONTHLY, "Bulanan");

    companion object {
        fun of(kind: PlanKind): PlanLabels = entries.firstOrNull { it.kind == kind } ?: NONE
    }
}

data class ProgressStyle(val pct: Int, val track: Long, val indicator: Long)

object Progress {
    // 0xFF... colors mirror the web build: negative = red, low = orange, mid = amber, high = green.
    private const val NEG_TRACK = 0xFFFFE4E1.toLong()
    private const val NEG_FILL = 0xFFE11D48.toLong()
    private const val LOW_TRACK = 0xFFFFEAD5.toLong()
    private const val LOW_FILL = 0xFFF97316.toLong()
    private const val MID_TRACK = 0xFFFEF3C7.toLong()
    private const val MID_FILL = 0xFFD97706.toLong()
    private const val HIGH_TRACK = 0xFFDCFCE7.toLong()
    private const val HIGH_FILL = 0xFF16A34A.toLong()

    fun style(balance: Long, target: Long): ProgressStyle {
        if (balance < 0) return ProgressStyle(0, NEG_TRACK, NEG_FILL)
        val pct = when {
            target <= 0L -> if (balance > 0L) 100 else 0
            else -> ((balance * 100.0) / target).toInt().coerceIn(0, 100)
        }
        if (target > 0L && balance >= target) return ProgressStyle(100, HIGH_TRACK, HIGH_FILL)
        return when {
            pct >= 60 -> ProgressStyle(pct, HIGH_TRACK, HIGH_FILL)
            pct >= 25 -> ProgressStyle(pct, MID_TRACK, MID_FILL)
            else -> ProgressStyle(pct, LOW_TRACK, LOW_FILL)
        }
    }
}

data class GoalInfo(
    val remainingText: String,
    val etaText: String?,
    val isAchieved: Boolean,
)

fun frequencyLabel(kind: PlanKind): String = when (kind) {
    PlanKind.DAILY -> "hari"
    PlanKind.WEEKLY -> "minggu"
    PlanKind.MONTHLY -> "bulan"
    else -> ""
}

// Mirrors estimateGoal() in the Svelte app so both clients explain the plan the same way.
fun estimateGoal(balance: Long, bank: BankRef): GoalInfo {
    if (bank.targetAmount > 0 && balance >= bank.targetAmount) {
        return GoalInfo("Target tercapai", null, true)
    }
    val remaining = (bank.targetAmount - balance).coerceAtLeast(0)
    val remainingText = if (bank.targetAmount > 0) {
        "Kurang ${Currencies.money(remaining, bank.currency)}"
    } else {
        "Tanpa target nominal"
    }
    if (bank.planFrequency == PlanKind.NONE || bank.planAmount <= 0 || remaining <= 0) {
        return GoalInfo(remainingText, null, false)
    }
    val periods = ((remaining + bank.planAmount - 1) / bank.planAmount)
    val unit = frequencyLabel(bank.planFrequency)
    val est = when (bank.planFrequency) {
        PlanKind.DAILY -> java.time.LocalDate.now().plusDays(periods)
        PlanKind.WEEKLY -> java.time.LocalDate.now().plusWeeks(periods)
        PlanKind.MONTHLY -> java.time.LocalDate.now().plusMonths(periods)
        else -> java.time.LocalDate.now()
    }
    val formatted = est.format(
        java.time.format.DateTimeFormatter.ofPattern("d MMM yyyy", java.util.Locale.forLanguageTag("in-ID")),
    )
    return GoalInfo(
        remainingText,
        "Rencana ${Currencies.money(bank.planAmount, bank.currency)}/$unit, estimasi $periods $unit lagi ($formatted)",
        false,
    )
}

data class BankRef(
    val targetAmount: Long,
    val currency: String,
    val planAmount: Long,
    val planFrequency: PlanKind,
)

fun relativeDate(iso: String): String {
    return try {
        val instant = java.time.Instant.parse(iso)
        val formatter = java.time.format.DateTimeFormatter
            .ofPattern("d MMM yyyy", java.util.Locale.forLanguageTag("in-ID"))
            .withZone(java.time.ZoneId.systemDefault())
        formatter.format(instant)
    } catch (_: Exception) {
        iso.take(10)
    }
}
