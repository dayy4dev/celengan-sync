package id.celengansync.nativeapp

import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import coil3.compose.AsyncImage
import kotlinx.coroutines.launch
import uniffi.celengan_core.Bank
import uniffi.celengan_core.PlanKind
import uniffi.celengan_core.Tx
import uniffi.celengan_core.TxKind

private fun bankRef(bank: Bank) = BankRef(
    targetAmount = bank.targetAmount,
    currency = bank.currency,
    planAmount = bank.planAmount,
    planFrequency = bank.planFrequency,
)

@Composable
fun AppRoot(store: AppStore) {
    val scope = rememberCoroutineScope()
    var detailId by remember { mutableStateOf<String?>(null) }
    var showCreate by remember { mutableStateOf(false) }
    var editing by remember { mutableStateOf<Bank?>(null) }
    var showSettings by remember { mutableStateOf(false) }

    val activeBank = detailId?.let { id -> store.banks.firstOrNull { it.id == id } }

    Scaffold(
        containerColor = MaterialTheme.colorScheme.background,
        floatingActionButton = {
            if (store.email != null && activeBank == null) {
                FloatingActionButton(
                    onClick = { showCreate = true },
                    containerColor = Accent,
                    contentColor = Color.White,
                    shape = CircleShape,
                ) { Text("+", fontSize = 26.sp, fontWeight = FontWeight.Light) }
            }
        },
    ) { padding ->
        Box(Modifier.fillMaxSize().padding(padding)) {
            when {
                store.email == null -> AuthScreen(store)
                activeBank != null -> DetailScreen(
                    store = store,
                    bank = activeBank,
                    onBack = { detailId = null },
                    onEdit = { editing = activeBank },
                    onDelete = {
                        scope.launch {
                            store.deleteBank(activeBank.id)
                            detailId = null
                        }
                    },
                )
                else -> HomeScreen(
                    store = store,
                    onOpen = { detailId = it },
                    onSettings = { showSettings = true },
                )
            }
        }
    }

    if (showCreate) {
        BankEditorDialog(
            store = store,
            busy = store.busy,
            initial = null,
            onDismiss = { showCreate = false },
            onSave = { name, target, initial, currency, planAmount, plan, cover, _ ->
                scope.launch {
                    if (store.createBank(name, target, initial, currency, planAmount, plan, cover)) {
                        showCreate = false
                    }
                }
            },
        )
    }

    editing?.let { bank ->
        BankEditorDialog(
            store = store,
            busy = store.busy,
            initial = bank,
            onDismiss = { editing = null },
            onSave = { name, target, initial, currency, planAmount, plan, cover, clearCover ->
                scope.launch {
                    val saved = store.updateBank(
                        id = bank.id,
                        name = name,
                        target = target,
                        initial = initial,
                        currency = currency,
                        planAmount = planAmount,
                        planFrequency = plan,
                        coverUri = cover,
                        keepCover = bank.coverImageKey,
                        clearCover = clearCover,
                    )
                    if (saved) editing = null
                }
            },
        )
    }

    if (showSettings) {
        SettingsSheet(store = store, onClose = { showSettings = false })
    }
}

@Composable
private fun LogoMark(size: Int = 34) {
    Box(Modifier.size(size.dp).clip(CircleShape).background(Accent))
}

@Composable
private fun AuthScreen(store: AppStore) {
    val scope = rememberCoroutineScope()
    var email by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var name by remember { mutableStateOf("") }
    var signUpMode by remember { mutableStateOf(false) }

    Column(
        modifier = Modifier.fillMaxSize().padding(horizontal = 24.dp),
        verticalArrangement = Arrangement.Center,
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            LogoMark()
            Spacer(Modifier.width(10.dp))
            Column {
                Text("Celengan Sync", fontSize = 22.sp, fontWeight = FontWeight.Bold)
                Text(
                    "Pencatat tabungan offline dengan sinkronisasi cloud",
                    fontSize = 11.sp,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        Spacer(Modifier.height(26.dp))
        SectionCard {
            Text("Masuk ke Akun Tabungan", fontWeight = FontWeight.SemiBold, fontSize = 16.sp)
            Spacer(Modifier.height(4.dp))
            Text(
                "Akun menjaga seluruh celengan dan riwayat transaksi tetap tersinkron antar perangkat.",
                fontSize = 12.sp,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.height(14.dp))
            OutlinedTextField(
                value = email,
                onValueChange = { email = it },
                label = { Text("Email") },
                singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Email),
                modifier = Modifier.fillMaxWidth(),
                shape = RoundedCornerShape(14.dp),
            )
            Spacer(Modifier.height(10.dp))
            OutlinedTextField(
                value = password,
                onValueChange = { password = it },
                label = { Text("Kata sandi") },
                singleLine = true,
                visualTransformation = PasswordVisualTransformation(),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                modifier = Modifier.fillMaxWidth(),
                shape = RoundedCornerShape(14.dp),
            )
            if (signUpMode) {
                Spacer(Modifier.height(10.dp))
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text("Nama (opsional)") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                    shape = RoundedCornerShape(14.dp),
                )
            }
            Spacer(Modifier.height(14.dp))
            Button(
                onClick = {
                    scope.launch {
                        if (signUpMode) store.signUp(email, password, name)
                        else store.signIn(email, password)
                    }
                },
                enabled = !store.busy && email.isNotBlank(),
                modifier = Modifier.fillMaxWidth().height(50.dp),
                shape = CircleShape,
                colors = ButtonDefaults.buttonColors(containerColor = InkLight, contentColor = Color.White),
            ) {
                Text(
                    if (store.busy) "Memproses..." else "Masuk dan Sinkronkan",
                    fontWeight = FontWeight.SemiBold,
                )
            }
            Spacer(Modifier.height(6.dp))
            TextButton(onClick = { signUpMode = !signUpMode }) {
                Text(
                    if (signUpMode) "Sudah punya akun? Masuk" else "Belum punya akun? Daftar di sini",
                    fontSize = 12.sp,
                )
            }
            store.banner?.let {
                Text(it, color = Color(0xFFB91C1C), fontSize = 12.sp)
            }
        }
        Spacer(Modifier.height(14.dp))
        Text(
            "Kata sandi boleh kosong untuk akun uji yang diizinkan server.",
            fontSize = 11.sp,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
private fun HomeScreen(store: AppStore, onOpen: (String) -> Unit, onSettings: () -> Unit) {
    val scope = rememberCoroutineScope()
    var tab by remember { mutableStateOf(0) }

    val running = store.banks.filter { it.balance < it.targetAmount }
    val achieved = store.banks.filter { it.targetAmount > 0 && it.balance >= it.targetAmount }
    val shown = if (tab == 0) running else achieved
    val total = store.banks.sumOf { it.balance }

    Column(Modifier.fillMaxSize().padding(horizontal = 16.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(top = 12.dp, bottom = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            LogoMark(30)
            Spacer(Modifier.width(8.dp))
            Column(Modifier.weight(1f)) {
                Text("Celengan Sync", fontSize = 18.sp, fontWeight = FontWeight.Bold)
                Text(
                    "Sinkron offline-first",
                    fontSize = 10.sp,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            SyncChip(phase = store.phase, pending = store.pending) { scope.launch { store.syncNow() } }
            TextButton(onClick = onSettings, contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 8.dp)) {
                Text("Setelan", fontSize = 11.sp)
            }
        }

        store.banner?.let { message ->
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(12.dp))
                    .background(Color(0xFFFEE2E2))
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(message, fontSize = 11.sp, color = Color(0xFF991B1B), modifier = Modifier.weight(1f))
                TextButton(onClick = { store.banner = null }) { Text("Tutup", fontSize = 11.sp) }
            }
            Spacer(Modifier.height(8.dp))
        }

        SectionCard {
            Text("Total tabungan terkumpul", fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Spacer(Modifier.height(2.dp))
            Text(Currencies.money(total, "IDR"), fontSize = 30.sp, fontWeight = FontWeight.Bold)
            Spacer(Modifier.height(12.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(28.dp)) {
                Column {
                    Text("Berlangsung", fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    Text("${running.size} celengan", fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                }
                Column {
                    Text("Tercapai", fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    Text("${achieved.size} celengan", fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = Color(0xFF16A34A))
                }
            }
        }

        Spacer(Modifier.height(12.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            listOf("Berlangsung (${running.size})", "Tercapai (${achieved.size})").forEachIndexed { index, label ->
                FilterChip(
                    selected = tab == index,
                    onClick = { tab = index },
                    label = { Text(label, fontSize = 12.sp) },
                    shape = CircleShape,
                )
            }
        }

        if (shown.isEmpty()) {
            EmptyState(
                if (tab == 0) "Belum ada celengan yang sedang berjalan." else "Belum ada celengan yang tercapai.",
                if (tab == 0) "Tekan + untuk mulai menabung." else "Teruskan setoranmu hingga 100%.",
            )
        } else {
            LazyColumn(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                items(shown, key = { it.id }) { bank ->
                    if (store.cardLayout == CardLayout.PHOTO) {
                        BankCardPhoto(store, bank) { onOpen(bank.id) }
                    } else {
                        BankCardCompact(store, bank) { onOpen(bank.id) }
                    }
                }
                item { Spacer(Modifier.height(84.dp)) }
            }
        }
    }
}

@Composable
private fun SyncChip(phase: SyncPhase, pending: Int, onClick: () -> Unit) {
    val (label, tint) = when (phase) {
        SyncPhase.WORKING -> "Menyinkron..." to Accent
        SyncPhase.ERROR -> "Gagal sinkron" to Color(0xFFB91C1C)
        SyncPhase.IDLE -> if (pending > 0) "$pending antrean" to Accent else "Tersinkron" to Color(0xFF16A34A)
    }
    Row(
        modifier = Modifier
            .clip(CircleShape)
            .background(tint.copy(alpha = 0.12f))
            .clickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(6.dp).clip(CircleShape).background(tint))
        Spacer(Modifier.width(6.dp))
        Text(label, fontSize = 10.sp, color = tint, fontWeight = FontWeight.Medium)
    }
}

@Composable
private fun BankCardPhoto(store: AppStore, bank: Bank, onClick: () -> Unit) {
    val style = Progress.style(bank.balance, bank.targetAmount)
    val goal = estimateGoal(bank.balance, bankRef(bank))
    val cover = store.imageModel(bank.coverImageKey)

    Card(
        onClick = onClick,
        shape = RoundedCornerShape(20.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceVariant),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Box(Modifier.fillMaxWidth().aspectRatio(16f / 9f).background(MaterialTheme.colorScheme.surfaceVariant)) {
            if (cover != null) {
                AsyncImage(
                    model = cover,
                    contentDescription = "Foto tujuan ${bank.name}",
                    contentScale = ContentScale.Crop,
                    modifier = Modifier.fillMaxSize(),
                )
            } else {
                Column(
                    modifier = Modifier.fillMaxSize(),
                    verticalArrangement = Arrangement.Center,
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Text(
                        bank.name.take(2).uppercase(),
                        fontSize = 30.sp,
                        fontWeight = FontWeight.Light,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Text(bank.currency, fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .align(Alignment.BottomCenter)
                    .background(Brush.verticalGradient(listOf(Color.Transparent, Color(0x99000000))))
                    .padding(horizontal = 14.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    bank.name,
                    color = Color.White,
                    fontWeight = FontWeight.SemiBold,
                    fontSize = 15.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                Pill(
                    text = if (bank.balance < 0) "Minus" else "${style.pct}%",
                    background = Color(style.indicator),
                    foreground = Color.White,
                )
            }
        }
        Column(Modifier.padding(16.dp)) {
            Text(
                Currencies.money(bank.balance, bank.currency),
                fontSize = 20.sp,
                fontWeight = FontWeight.SemiBold,
            )
            Text(
                "dari ${Currencies.money(bank.targetAmount, bank.currency)}",
                fontSize = 11.sp,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.height(10.dp))
            ProgressBar(style.pct, style.track, style.indicator)
            Spacer(Modifier.height(8.dp))
            Text(goal.remainingText, fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
            goal.etaText?.let {
                Text(it, fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            if (bank.pendingSync) {
                Spacer(Modifier.height(6.dp))
                Text("Menunggu sinkron", fontSize = 10.sp, color = Accent)
            }
        }
    }
}

@Composable
private fun BankCardCompact(store: AppStore, bank: Bank, onClick: () -> Unit) {
    val style = Progress.style(bank.balance, bank.targetAmount)
    val goal = estimateGoal(bank.balance, bankRef(bank))
    val cover = store.imageModel(bank.coverImageKey)

    Card(
        onClick = onClick,
        shape = RoundedCornerShape(18.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceVariant),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(14.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Box(
                    Modifier.size(56.dp).clip(RoundedCornerShape(12.dp))
                        .background(MaterialTheme.colorScheme.surface),
                    contentAlignment = Alignment.Center,
                ) {
                    if (cover != null) {
                        AsyncImage(
                            model = cover,
                            contentDescription = "Foto tujuan ${bank.name}",
                            contentScale = ContentScale.Crop,
                            modifier = Modifier.fillMaxSize(),
                        )
                    } else {
                        Text(
                            bank.name.take(2).uppercase(),
                            fontWeight = FontWeight.Medium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
                Spacer(Modifier.width(12.dp))
                Column(Modifier.weight(1f)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(
                            bank.name,
                            fontWeight = FontWeight.Medium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                        Pill(
                            text = if (bank.balance < 0) "Minus" else "${style.pct}%",
                            background = Color(style.indicator),
                            foreground = Color.White,
                        )
                    }
                    Spacer(Modifier.height(2.dp))
                    Text(
                        "${Currencies.money(bank.balance, bank.currency)} dari ${Currencies.money(bank.targetAmount, bank.currency)}",
                        fontSize = 12.sp,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            Spacer(Modifier.height(10.dp))
            ProgressBar(style.pct, style.track, style.indicator)
            Spacer(Modifier.height(6.dp))
            Text(goal.etaText ?: goal.remainingText, fontSize = 10.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable
private fun DetailScreen(
    store: AppStore,
    bank: Bank,
    onBack: () -> Unit,
    onEdit: () -> Unit,
    onDelete: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    var txKind by remember { mutableStateOf<TxKind?>(null) }
    var confirmDeleteBank by remember { mutableStateOf(false) }
    var editingTx by remember { mutableStateOf<Tx?>(null) }
    var deletingTx by remember { mutableStateOf<Tx?>(null) }
    var previewKey by remember { mutableStateOf<String?>(null) }

    val style = Progress.style(bank.balance, bank.targetAmount)
    val goal = estimateGoal(bank.balance, bankRef(bank))
    val rows = remember(store.transactions, bank.id) { store.transactionsFor(bank.id) }
    val cover = store.imageModel(bank.coverImageKey)

    Column(Modifier.fillMaxSize().padding(horizontal = 16.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            TextButton(onClick = onBack) { Text("< Kembali", fontSize = 12.sp) }
            Spacer(Modifier.weight(1f))
            TextButton(onClick = onEdit) { Text("Ubah", fontSize = 12.sp) }
            TextButton(onClick = { confirmDeleteBank = true }) {
                Text("Hapus", fontSize = 12.sp, color = Color(0xFFB91C1C))
            }
        }

        LazyColumn(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            item {
                Card(
                    shape = RoundedCornerShape(20.dp),
                    colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceVariant),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    if (cover != null) {
                        AsyncImage(
                            model = cover,
                            contentDescription = "Foto tujuan ${bank.name}",
                            contentScale = ContentScale.Crop,
                            modifier = Modifier.fillMaxWidth().aspectRatio(16f / 9f),
                        )
                    }
                    Column(Modifier.padding(18.dp)) {
                        Text(bank.name, fontSize = 19.sp, fontWeight = FontWeight.Bold)
                        Spacer(Modifier.height(4.dp))
                        Text(
                            Currencies.money(bank.balance, bank.currency),
                            fontSize = 26.sp,
                            fontWeight = FontWeight.Bold,
                        )
                        Text(
                            "dari ${Currencies.money(bank.targetAmount, bank.currency)} · ${style.pct}% tercapai",
                            fontSize = 11.sp,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        Spacer(Modifier.height(12.dp))
                        ProgressBar(style.pct, style.track, style.indicator)
                        Spacer(Modifier.height(8.dp))
                        Text(goal.remainingText, fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        goal.etaText?.let {
                            Text(it, fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
            }

            item {
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Button(
                        onClick = { txKind = TxKind.DEPOSIT },
                        modifier = Modifier.weight(1f).height(46.dp),
                        shape = CircleShape,
                        colors = ButtonDefaults.buttonColors(containerColor = Accent, contentColor = Color.White),
                    ) { Text("Setor", fontSize = 13.sp) }
                    Button(
                        onClick = { txKind = TxKind.WITHDRAWAL },
                        modifier = Modifier.weight(1f).height(46.dp),
                        shape = CircleShape,
                        colors = ButtonDefaults.buttonColors(
                            containerColor = MaterialTheme.colorScheme.surfaceVariant,
                            contentColor = MaterialTheme.colorScheme.onSurface,
                        ),
                    ) { Text("Tarik", fontSize = 13.sp) }
                }
            }

            if (bank.planAmount > 0 && bank.planFrequency != PlanKind.NONE) {
                item {
                    Button(
                        onClick = {
                            scope.launch {
                                store.addTransaction(
                                    bank.id,
                                    TxKind.DEPOSIT,
                                    bank.planAmount,
                                    "Setoran rencana",
                                    null,
                                )
                            }
                        },
                        shape = CircleShape,
                        modifier = Modifier.fillMaxWidth().height(44.dp),
                        colors = ButtonDefaults.buttonColors(
                            containerColor = Accent.copy(alpha = 0.12f),
                            contentColor = Accent,
                        ),
                    ) {
                        Text(
                            "Setor cepat ${Currencies.money(bank.planAmount, bank.currency)} (${frequencyLabel(bank.planFrequency)})",
                            fontSize = 12.sp,
                        )
                    }
                }
            }

            item {
                Text(
                    "Riwayat transaksi",
                    fontSize = 12.sp,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(top = 6.dp),
                )
            }

            if (rows.isEmpty()) {
                item { EmptyState("Belum ada transaksi", "Setor atau tarik dana untuk mulai") }
            } else {
                items(rows, key = { it.id }) { tx ->
                    TxRow(
                        tx = tx,
                        currency = bank.currency,
                        model = store.imageModel(tx.attachmentKey),
                        onClick = { editingTx = tx },
                        onPreview = { previewKey = tx.attachmentKey },
                        onDelete = { deletingTx = tx },
                    )
                }
            }
            item { Spacer(Modifier.height(36.dp)) }
        }
    }

    txKind?.let { kind ->
        TxDialog(
            kind = kind,
            currency = bank.currency,
            onDismiss = { txKind = null },
            busy = store.busy,
            onSave = { amount, note, receipt ->
                scope.launch {
                    if (store.addTransaction(bank.id, kind, amount, note, receipt)) txKind = null
                }
            },
        )
    }

    editingTx?.let { tx ->
        NoteDialog(
            tx = tx,
            onDismiss = { editingTx = null },
            onSave = { note ->
                scope.launch {
                    store.updateNote(tx.id, note)
                    editingTx = null
                }
            },
        )
    }

    deletingTx?.let { tx ->
        AlertDialog(
            onDismissRequest = { deletingTx = null },
            title = { Text("Hapus transaksi?") },
            text = { Text("Transaksi ${Currencies.money(tx.amount, bank.currency)} akan dihapus dari semua perangkat.") },
            confirmButton = {
                TextButton(onClick = {
                    scope.launch { store.deleteTransaction(tx.id) }
                    deletingTx = null
                }) { Text("Hapus", color = Color(0xFFB91C1C)) }
            },
            dismissButton = { TextButton(onClick = { deletingTx = null }) { Text("Batal") } },
        )
    }

    if (confirmDeleteBank) {
        AlertDialog(
            onDismissRequest = { confirmDeleteBank = false },
            title = { Text("Hapus \"${bank.name}\"?") },
            text = { Text("Celengan beserta riwayat transaksinya akan dihapus dari daftar aktif di semua perangkat.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmDeleteBank = false
                    onDelete()
                }) { Text("Ya, hapus celengan", color = Color(0xFFB91C1C)) }
            },
            dismissButton = { TextButton(onClick = { confirmDeleteBank = false }) { Text("Batal") } },
        )
    }

    previewKey?.let { key ->
        ImageViewerDialog(model = store.imageModel(key), onDismiss = { previewKey = null })
    }
}

@Composable
private fun TxRow(
    tx: Tx,
    currency: String,
    model: Any?,
    onClick: () -> Unit,
    onPreview: () -> Unit,
    onDelete: () -> Unit,
) {
    val deposit = tx.kind == TxKind.DEPOSIT
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(MaterialTheme.colorScheme.surfaceVariant)
            .clickable(onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (model != null) {
            Box(
                Modifier.size(44.dp).clip(RoundedCornerShape(10.dp)).clickable(onClick = onPreview),
            ) {
                AsyncImage(
                    model = model,
                    contentDescription = "Bukti transaksi",
                    contentScale = ContentScale.Crop,
                    modifier = Modifier.fillMaxSize(),
                )
            }
            Spacer(Modifier.width(10.dp))
        }
        Column(Modifier.weight(1f)) {
            Text(
                tx.note?.takeIf { it.isNotBlank() } ?: if (deposit) "Setoran" else "Penarikan",
                fontSize = 13.sp,
                fontWeight = FontWeight.Medium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(relativeDate(tx.occurredAt), fontSize = 10.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Text(
            (if (deposit) "+" else "-") + Currencies.money(tx.amount, currency),
            color = if (deposit) Color(0xFF16A34A) else Color(0xFFB91C1C),
            fontWeight = FontWeight.SemiBold,
            fontSize = 13.sp,
        )
        TextButton(onClick = onDelete, contentPadding = androidx.compose.foundation.layout.PaddingValues(6.dp)) {
            Text("x", fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable
private fun ImageViewerDialog(model: Any?, onDismiss: () -> Unit) {
    if (model == null) {
        onDismiss()
        return
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        confirmButton = { TextButton(onClick = onDismiss) { Text("Tutup") } },
        text = {
            AsyncImage(
                model = model,
                contentDescription = "Pratinjau gambar",
                contentScale = ContentScale.Fit,
                modifier = Modifier.fillMaxWidth().aspectRatio(3f / 4f),
            )
        },
    )
}

@Composable
private fun ImagePicker(
    label: String,
    model: Any?,
    onPick: () -> Unit,
    onClear: (() -> Unit)? = null,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(MaterialTheme.colorScheme.surface)
            .clickable(onClick = onPick)
            .padding(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier.size(52.dp).clip(RoundedCornerShape(10.dp)).background(MaterialTheme.colorScheme.surfaceVariant),
            contentAlignment = Alignment.Center,
        ) {
            if (model != null) {
                AsyncImage(
                    model = model,
                    contentDescription = label,
                    contentScale = ContentScale.Crop,
                    modifier = Modifier.fillMaxSize(),
                )
            } else {
                Text("+", fontSize = 18.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(label, fontSize = 13.sp, fontWeight = FontWeight.Medium)
            Text(
                if (model == null) "Ketuk untuk memilih foto" else "Ketuk untuk mengganti",
                fontSize = 11.sp,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        if (onClear != null) {
            TextButton(onClick = onClear) { Text("Hapus", fontSize = 11.sp, color = Color(0xFFB91C1C)) }
        }
    }
}

@Composable
private fun BankEditorDialog(
    store: AppStore,
    initial: Bank?,
    onDismiss: () -> Unit,
    busy: Boolean,
    onSave: (String, Long, Long, String, Long, PlanKind, Uri?, Boolean) -> Unit,
) {
    var name by remember { mutableStateOf(initial?.name ?: "") }
    var target by remember { mutableStateOf(initial?.targetAmount?.let { Currencies.plain(it) } ?: "") }
    var initialBalance by remember { mutableStateOf(initial?.initialBalance?.let { Currencies.plain(it) } ?: "") }
    var planAmount by remember {
        mutableStateOf(initial?.planAmount?.takeIf { it > 0 }?.let { Currencies.plain(it) } ?: "")
    }
    var currency by remember { mutableStateOf(initial?.currency ?: "IDR") }
    var plan by remember { mutableStateOf(PlanLabels.of(initial?.planFrequency ?: PlanKind.NONE)) }
    var coverUri by remember { mutableStateOf<Uri?>(null) }
    var coverRemoved by remember { mutableStateOf(false) }
    var showCurrencyPicker by remember { mutableStateOf(false) }

    val picker = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        if (uri != null) {
            coverUri = uri
            coverRemoved = false
        }
    }

    val existingCover = if (coverRemoved) null else store.imageModel(initial?.coverImageKey)
    val coverModel: Any? = coverUri ?: existingCover

    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Surface(
            modifier = Modifier.fillMaxWidth(0.94f).fillMaxHeight(0.92f),
            shape = RoundedCornerShape(24.dp),
            color = MaterialTheme.colorScheme.background,
        ) {
            Column(Modifier.fillMaxSize().padding(20.dp)) {
                Text(
                    if (initial == null) "Buat Celengan" else "Ubah Celengan",
                    fontSize = 18.sp,
                    fontWeight = FontWeight.Bold,
                )
                Spacer(Modifier.height(12.dp))
                Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
                    OutlinedTextField(
                        value = name,
                        onValueChange = { name = it },
                        label = { Text("Nama celengan") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(12.dp),
                    )
                    Spacer(Modifier.height(8.dp))
                    OutlinedTextField(
                        value = target,
                        onValueChange = { target = Currencies.plain(Currencies.parse(it)) },
                        label = { Text("Target") },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(12.dp),
                    )
                    Spacer(Modifier.height(8.dp))
                    OutlinedTextField(
                        value = initialBalance,
                        onValueChange = { initialBalance = Currencies.plain(Currencies.parse(it)) },
                        label = { Text("Saldo awal") },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(12.dp),
                    )
                    Spacer(Modifier.height(8.dp))
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(12.dp))
                            .background(MaterialTheme.colorScheme.surfaceVariant)
                            .clickable { showCurrencyPicker = true }
                            .padding(horizontal = 12.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(Modifier.weight(1f)) {
                            Text("Mata uang", fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            Text(Currencies.of(currency).label, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                        }
                        Text("ganti", fontSize = 11.sp, color = Accent)
                    }
                    Spacer(Modifier.height(8.dp))
                    OutlinedTextField(
                        value = planAmount,
                        onValueChange = { planAmount = Currencies.plain(Currencies.parse(it)) },
                        label = { Text("Rencana per periode (opsional)") },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(12.dp),
                    )
                    Spacer(Modifier.height(6.dp))
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        PlanLabels.entries.forEach { option ->
                            FilterChip(
                                selected = plan == option,
                                onClick = { plan = option },
                                label = { Text(option.label, fontSize = 10.sp) },
                                shape = CircleShape,
                            )
                        }
                    }
                    Spacer(Modifier.height(10.dp))
                    ImagePicker(
                        label = "Foto tujuan (opsional)",
                        model = coverModel,
                        onPick = {
                            picker.launch(
                                PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly),
                            )
                        },
                        onClear = if (coverModel != null) {
                            {
                                coverUri = null
                                coverRemoved = true
                            }
                        } else {
                            null
                        },
                    )
                    Spacer(Modifier.height(12.dp))
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                    TextButton(onClick = onDismiss) { Text("Batal") }
                    Spacer(Modifier.width(4.dp))
                    Button(
                        onClick = {
                            onSave(
                                name.trim(),
                                Currencies.parse(target),
                                Currencies.parse(initialBalance),
                                currency,
                                Currencies.parse(planAmount),
                                if (Currencies.parse(planAmount) > 0) plan.kind else PlanKind.NONE,
                                coverUri,
                                coverRemoved,
                            )
                        },
                        enabled = !busy && name.isNotBlank(),
                        shape = CircleShape,
                        colors = ButtonDefaults.buttonColors(containerColor = InkLight, contentColor = Color.White),
                    ) { Text(if (busy) "Menyimpan…" else "Simpan Celengan", fontSize = 13.sp) }
                }
            }
        }
    }

    if (showCurrencyPicker) {
        CurrencyPickerDialog(
            selected = currency,
            onSelect = {
                currency = it
                showCurrencyPicker = false
            },
            onDismiss = { showCurrencyPicker = false },
        )
    }
}

@Composable
private fun CurrencyPickerDialog(selected: String, onSelect: (String) -> Unit, onDismiss: () -> Unit) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Mata uang") },
        text = {
            Column {
                Currencies.all.forEach { meta ->
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(10.dp))
                            .clickable { onSelect(meta.code) }
                            .padding(vertical = 10.dp, horizontal = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(meta.label, fontSize = 13.sp, modifier = Modifier.weight(1f))
                        if (meta.code == selected) {
                            Text("dipilih", fontSize = 10.sp, color = Accent)
                        }
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text("Tutup") } },
    )
}

@Composable
private fun TxDialog(
    kind: TxKind,
    currency: String,
    onDismiss: () -> Unit,
    busy: Boolean,
    onSave: (Long, String?, Uri?) -> Unit,
) {
    var amount by remember { mutableStateOf("") }
    var note by remember { mutableStateOf("") }
    var receipt by remember { mutableStateOf<Uri?>(null) }
    val presets = Currencies.of(currency).presets

    val picker = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        if (uri != null) receipt = uri
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(if (kind == TxKind.DEPOSIT) "Setor Dana" else "Tarik Dana") },
        text = {
            Column {
                OutlinedTextField(
                    value = amount,
                    onValueChange = { amount = Currencies.plain(Currencies.parse(it)) },
                    label = { Text("Nominal") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    modifier = Modifier.fillMaxWidth(),
                    shape = RoundedCornerShape(12.dp),
                )
                Spacer(Modifier.height(6.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    presets.forEach { preset ->
                        TextButton(onClick = { amount = Currencies.plain(preset) }) {
                            Text(Currencies.money(preset, currency), fontSize = 10.sp)
                        }
                    }
                }
                OutlinedTextField(
                    value = note,
                    onValueChange = { note = it },
                    label = { Text("Catatan (opsional)") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                    shape = RoundedCornerShape(12.dp),
                )
                Spacer(Modifier.height(8.dp))
                ImagePicker(
                    label = "Bukti transaksi (opsional)",
                    model = receipt,
                    onPick = {
                        picker.launch(
                            PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly),
                        )
                    },
                    onClear = if (receipt != null) {
                        { receipt = null }
                    } else {
                        null
                    },
                )
            }
        },
        confirmButton = {
            TextButton(
                onClick = { onSave(Currencies.parse(amount), note, receipt) },
                enabled = !busy && Currencies.parse(amount) > 0,
            ) { Text(if (busy) "Menyimpan…" else "Simpan Transaksi") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Batal") } },
    )
}

@Composable
private fun NoteDialog(tx: Tx, onDismiss: () -> Unit, onSave: (String?) -> Unit) {
    var note by remember { mutableStateOf(tx.note ?: "") }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Catatan transaksi") },
        text = {
            OutlinedTextField(
                value = note,
                onValueChange = { note = it },
                label = { Text("Catatan") },
                modifier = Modifier.fillMaxWidth(),
                shape = RoundedCornerShape(12.dp),
            )
        },
        confirmButton = { TextButton(onClick = { onSave(note) }) { Text("Simpan") } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Batal") } },
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SettingsSheet(store: AppStore, onClose: () -> Unit) {
    val scope = rememberCoroutineScope()
    val sheetState = rememberModalBottomSheetState()
    var url by remember { mutableStateOf(store.apiUrl) }

    ModalBottomSheet(onDismissRequest = onClose, sheetState = sheetState) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 4.dp)) {
            Text("Pengaturan", fontSize = 16.sp, fontWeight = FontWeight.Bold)
            Spacer(Modifier.height(14.dp))
            Text("Tema tampilan", fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Spacer(Modifier.height(6.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilterChip(
                    selected = !store.darkTheme,
                    onClick = { if (store.darkTheme) store.toggleTheme() },
                    label = { Text("Terang", fontSize = 12.sp) },
                    shape = CircleShape,
                )
                FilterChip(
                    selected = store.darkTheme,
                    onClick = { if (!store.darkTheme) store.toggleTheme() },
                    label = { Text("Gelap", fontSize = 12.sp) },
                    shape = CircleShape,
                )
            }
            Spacer(Modifier.height(12.dp))
            Text("Tema kartu celengan", fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Spacer(Modifier.height(6.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilterChip(
                    selected = store.cardLayout == CardLayout.PHOTO,
                    onClick = { store.applyCardLayout(CardLayout.PHOTO) },
                    label = { Text("Foto besar", fontSize = 12.sp) },
                    shape = CircleShape,
                )
                FilterChip(
                    selected = store.cardLayout == CardLayout.COMPACT,
                    onClick = { store.applyCardLayout(CardLayout.COMPACT) },
                    label = { Text("Compact", fontSize = 12.sp) },
                    shape = CircleShape,
                )
            }
            Spacer(Modifier.height(14.dp))
            OutlinedTextField(
                value = url,
                onValueChange = { url = it },
                label = { Text("URL server sync") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
                shape = RoundedCornerShape(12.dp),
            )
            Spacer(Modifier.height(4.dp))
            TextButton(onClick = { store.updateApiUrl(url); onClose() }) { Text("Simpan URL") }
            HorizontalDivider(Modifier.padding(vertical = 8.dp))
            Text("Akun aktif", fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Text(store.email ?: "-", fontWeight = FontWeight.Medium)
            Text(
                "Antrean lokal: ${store.pending} · seq ${store.core.lastSyncedSeq()}",
                fontSize = 11.sp,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.height(10.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(onClick = { scope.launch { store.syncNow() } }, shape = CircleShape) {
                    Text("Sinkronkan Sekarang", fontSize = 12.sp)
                }
                TextButton(onClick = { scope.launch { store.signOut(); onClose() } }) {
                    Text("Keluar dari Akun", fontSize = 12.sp, color = Color(0xFFB91C1C))
                }
            }
            Spacer(Modifier.height(28.dp))
        }
    }
}
