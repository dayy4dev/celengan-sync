package id.celengansync.nativeapp

import android.content.Context
import android.net.Uri
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.celengan_core.Bank
import uniffi.celengan_core.CelenganCore
import uniffi.celengan_core.PlanKind
import uniffi.celengan_core.Tx
import uniffi.celengan_core.TxKind

enum class SyncPhase { IDLE, WORKING, ERROR }

enum class CardLayout { PHOTO, COMPACT }

class AppStore(private val context: Context) {
    companion object {
        const val DEFAULT_API = "http://38.102.126.42:10164"
        const val AUTH_URL =
            "https://ep-odd-breeze-bevzlm2f.neonauth.c-9.us-east-2.aws.neon.tech/neondb/auth"
        const val FUNCTIONS_URL =
            "https://br-gentle-bird-be3hiuzt-api.compute.c-9.us-east-2.aws.neon.tech"
    }

    private val prefs = context.getSharedPreferences("celengan_native", Context.MODE_PRIVATE)

    // Outlives any screen, so a sync started during sign-in survives the screen swap.
    private val background = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    private val imagesDir = File(context.filesDir, "images").apply { mkdirs() }

    val core: CelenganCore = CelenganCore(
        File(context.filesDir, "celengan_native.db").absolutePath,
        prefs.getString("api_url", DEFAULT_API) ?: DEFAULT_API,
        AUTH_URL,
        FUNCTIONS_URL,
        imagesDir.absolutePath,
    )

    var email by mutableStateOf(core.currentUser()?.email)
        private set
    var banks by mutableStateOf<List<Bank>>(emptyList())
        private set
    var transactions by mutableStateOf<List<Tx>>(emptyList())
        private set
    var pending by mutableStateOf(0)
        private set
    var phase by mutableStateOf(SyncPhase.IDLE)
        private set
    var banner by mutableStateOf<String?>(null)
    var darkTheme by mutableStateOf(prefs.getBoolean("dark_theme", false))
        private set
    var cardLayout by mutableStateOf(
        if (prefs.getString("card_layout", "photo") == "compact") CardLayout.COMPACT else CardLayout.PHOTO,
    )
        private set
    var apiUrl by mutableStateOf(core.apiUrl())
        private set
    var busy by mutableStateOf(false)
        private set
    var loaded by mutableStateOf(false)
        private set
    var imageUrls by mutableStateOf<Map<String, String>>(emptyMap())
        private set

    fun toggleTheme() {
        darkTheme = !darkTheme
        prefs.edit().putBoolean("dark_theme", darkTheme).apply()
    }

    fun applyCardLayout(layout: CardLayout) {
        cardLayout = layout
        prefs.edit().putString("card_layout", if (layout == CardLayout.PHOTO) "photo" else "compact").apply()
    }

    fun updateApiUrl(url: String) {
        val trimmed = url.trim()
        if (trimmed.isEmpty()) return
        background.launch {
            withContext(Dispatchers.IO) { core.setApiUrl(trimmed) }
            apiUrl = core.apiUrl()
            prefs.edit().putString("api_url", apiUrl).apply()
        }
    }

    private suspend fun reloadLocal() {
        val snapshot = withContext(Dispatchers.IO) {
            Triple(core.banks(), core.transactions(), core.pendingCount().toInt())
        }
        banks = snapshot.first
        transactions = snapshot.second
        pending = snapshot.third
        resolveImages()
    }

    // Covers/receipts render from the local copy first; the signed URL is only a fallback.
    fun resolveImages() {
        val keys = buildList {
            addAll(banks.mapNotNull { it.coverImageKey })
            addAll(transactions.mapNotNull { it.attachmentKey })
        }.distinct().filter { it.isNotBlank() && !imageUrls.containsKey(it) }
        if (keys.isEmpty() || email == null) return

        background.launch {
            val resolved = withContext(Dispatchers.IO) {
                keys.mapNotNull { key ->
                    val local = core.localImagePath(key)
                    when {
                        local != null -> key to local
                        else -> runCatching { key to core.presignImage(key) }.getOrNull()
                    }
                }
            }
            if (resolved.isNotEmpty()) imageUrls = imageUrls + resolved.toMap()
        }
    }

    fun imageModel(key: String?): Any? {
        if (key.isNullOrBlank()) return null
        val value = imageUrls[key] ?: return null
        return if (value.startsWith("/") || value.contains("celengan_native")) Images.fileFor(value) else value
    }

    fun requestSync() {
        if (email == null) return
        background.launch { syncNow() }
    }

    suspend fun bootstrap() {
        reloadLocal()
        loaded = true
        if (email != null) syncNow()
    }

    suspend fun signIn(emailInput: String, password: String) {
        busy = true
        val result = withContext(Dispatchers.IO) {
            runCatching { core.signIn(emailInput.trim(), password) }
        }
        busy = false
        result.onSuccess { account ->
            email = account.email
            banner = null
            requestSync()
        }.onFailure { err ->
            banner = err.message ?: "Gagal masuk"
        }
    }

    suspend fun signUp(emailInput: String, password: String, name: String) {
        busy = true
        val result = withContext(Dispatchers.IO) {
            runCatching { core.signUp(emailInput.trim(), password, name) }
        }
        busy = false
        result.onSuccess { account ->
            email = account.email
            banner = null
            requestSync()
        }.onFailure { err ->
            banner = err.message ?: "Gagal mendaftar"
        }
    }

    suspend fun signOut() {
        withContext(Dispatchers.IO) { runCatching { core.signOut() } }
        email = null
        banks = emptyList()
        transactions = emptyList()
        pending = 0
        phase = SyncPhase.IDLE
        imageUrls = emptyMap()
    }

    suspend fun syncNow() {
        if (email == null) return
        phase = SyncPhase.WORKING
        val result = withContext(Dispatchers.IO) { runCatching { core.sync() } }
        result.onSuccess { report ->
            phase = SyncPhase.IDLE
            banner = when {
                report.conflicts.isNotEmpty() ->
                    "${report.conflicts.size} perubahan ditimpa versi lebih baru dari perangkat lain"
                report.rejected.isNotEmpty() -> "server menolak: ${report.rejected.first()}"
                else -> null
            }
        }.onFailure { err ->
            phase = SyncPhase.ERROR
            banner = err.message ?: "Gagal sinkron"
        }
        reloadLocal()
    }

    private suspend fun applyMutation(block: () -> Unit) {
        val failure = withContext(Dispatchers.IO) { runCatching { block() }.exceptionOrNull() }
        banner = failure?.message
        reloadLocal()
        requestSync()
    }

    suspend fun createBank(
        name: String,
        target: Long,
        initial: Long,
        currency: String,
        planAmount: Long,
        planFrequency: PlanKind,
        coverUri: Uri?,
    ) {
        var coverKey: String? = null
        if (coverUri != null) coverKey = uploadImage(coverUri, "covers")
        val failure = withContext(Dispatchers.IO) {
            runCatching {
                val bank = core.createBank(name, target, initial, currency, planAmount, planFrequency)
                if (coverKey != null) core.setBankCover(bank.id, coverKey)
            }.exceptionOrNull()
        }
        banner = failure?.message
        reloadLocal()
        requestSync()
    }

    suspend fun updateBank(
        id: String,
        name: String,
        target: Long,
        initial: Long,
        currency: String,
        planAmount: Long,
        planFrequency: PlanKind,
        coverUri: Uri?,
        keepCover: String?,
        clearCover: Boolean,
    ) {
        val newKey = if (coverUri != null) uploadImage(coverUri, "covers") else null
        val failure = withContext(Dispatchers.IO) {
            runCatching {
                core.updateBank(id, name, target, initial, currency, planAmount, planFrequency)
                val finalKey: String? = when {
                    newKey != null -> newKey
                    clearCover -> null
                    else -> keepCover
                }
                if (finalKey != keepCover) core.setBankCover(id, finalKey)
            }.exceptionOrNull()
        }
        banner = failure?.message
        reloadLocal()
        requestSync()
    }

    suspend fun deleteBank(id: String) = applyMutation { core.deleteBank(id) }

    suspend fun addTransaction(
        bankId: String,
        kind: TxKind,
        amount: Long,
        note: String?,
        receiptUri: Uri?,
    ) {
        val attachment = if (receiptUri != null) uploadImage(receiptUri, "receipts") else null
        val failure = withContext(Dispatchers.IO) {
            runCatching {
                core.addTransaction(bankId, kind, amount, note?.takeIf { it.isNotBlank() }, attachment)
            }.exceptionOrNull()
        }
        banner = failure?.message ?: if (receiptUri != null && attachment == null) {
            "Gambar bukti gagal diunggah, transaksi tetap disimpan tanpa bukti"
        } else {
            null
        }
        reloadLocal()
        requestSync()
    }

    suspend fun deleteTransaction(id: String) = applyMutation { core.deleteTransaction(id) }

    suspend fun updateNote(id: String, note: String?) = applyMutation {
        core.updateTxNote(id, note?.takeIf { it.isNotBlank() })
    }

    fun transactionsFor(bankId: String): List<Tx> = transactions.filter { it.piggyBankId == bankId }

    private suspend fun uploadImage(uri: Uri, folder: String): String? {
        val bytes = Images.readBytes(context, uri) ?: run {
            banner = "Gambar tidak bisa dibaca atau lebih dari 5 MB"
            return null
        }
        val name = Images.displayName(context, uri)
        val mime = Images.mimeType(context, uri)
        return withContext(Dispatchers.IO) {
            runCatching { core.uploadImage(folder, name, bytes, mime).key }
                .onFailure { banner = it.message ?: "Unggah gambar gagal" }
                .getOrNull()
        }
    }
}
