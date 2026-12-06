package id.celengansync.nativeapp

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import uniffi.celengan_core.Bank
import uniffi.celengan_core.PlanKind
import uniffi.celengan_core.Tx
import uniffi.celengan_core.TxKind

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
                ) { Text("+", fontSize = 24.sp, fontWeight = FontWeight.Medium) }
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
            initial = null,
            onDismiss = { showCreate = false },
            onSave = { name, target, initial, currency, planAmount, plan ->
                scope.launch {
                    store.createBank(name, target, initial, currency, planAmount, plan)
                    showCreate = false
                }
            },
        )
    }

    editing?.let { bank ->
        BankEditorDialog(
            initial = bank,
            onDismiss = { editing = null },
            onSave = { name, target, initial, currency, planAmount, plan ->
                scope.launch {
                    store.updateBank(bank.id, name, target, initial, currency, planAmount, plan)
                    editing = null
                }
            },
        )
    }

    if (showSettings) {
        SettingsSheet(store = store, onClose = { showSettings = false })
    }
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
            Box(Modifier.size(34.dp).clip(CircleShape).background(Accent))
            Spacer(Modifier.width(10.dp))
            Column {
                Text("Celengan Sync", fontSize = 22.sp, fontWeight = FontWeight.Bold)
                Text(
                    "Pencatat tabungan offline dengan sinkronisasi cloud",
                    fontSize = 12.sp,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        Spacer(Modifier.height(24.dp))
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
            )
            if (signUpMode) {
                Spacer(Modifier.height(10.dp))
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text("Nama (opsional)") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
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
                modifier = Modifier.fillMaxWidth().height(48.dp),
                shape = CircleShape,
                colors = ButtonDefaults.buttonColors(containerColor = InkLight, contentColor = Color.White),
            ) {
                Text(if (store.busy) "Memproses..." else "Masuk dan Sinkronkan", fontWeight = FontWeight.SemiBold)
            }
            Spacer(Modifier.height(6.dp))
            TextButton(onClick = { signUpMode = !signUpMode }) {
                Text(if (signUpMode) "Sudah punya akun? Masuk" else "Belum punya akun? Daftar di sini", fontSize = 12.sp)
            }
            store.banner?.let {
                Text(it, color = Color(0xFFB91C1C), fontSize = 12.sp)
            }
        }
        Spacer(Modifier.height(16.dp))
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

    Column(Modifier.fillMaxSize().padding(horizontal = 18.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(top = 14.dp, bottom = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f)) {
                Text("Celengan Sync", fontSize = 20.sp, fontWeight = FontWeight.Bold)
                Text(
                    "Pencatat tabungan offline dengan sinkronisasi cloud",
                    fontSize = 11.sp,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            TextButton(onClick = { scope.launch { store.syncNow() } }) {
                Text(
                    when (store.phase) {
                        SyncPhase.WORKING -> "Menyinkron..."
                        SyncPhase.ERROR -> "Gagal sinkron"
                        SyncPhase.IDLE -> if (store.pending > 0) "Tersinkron (${store.pending} antrean)" else "Tersinkron"
                    },
                    fontSize = 11.sp,
                )
            }
            TextButton(onClick = onSettings) { Text("Setelan", fontSize = 11.sp) }
        }

        store.banner?.let { message ->
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(12.dp))
                    .background(Color(0xFFFEE2E2))
                    .padding(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(message, fontSize = 11.sp, color = Color(0xFF991B1B), modifier = Modifier.weight(1f))
                TextButton(onClick = { store.banner = null }) { Text("Tutup", fontSize = 11.sp) }
            }
            Spacer(Modifier.height(8.dp))
        }

        SectionCard {
            Text("Total tabungan terkumpul", fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Spacer(Modifier.height(4.dp))
            Text(Currencies.money(total, "IDR"), fontSize = 28.sp, fontWeight = FontWeight.Bold)
            Spacer(Modifier.height(12.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(24.dp)) {
                RowStat("Berlangsung", "${running.size} celengan")
                RowStat("Tercapai", "${achieved.size} celengan")
            }
        }

        Spacer(Modifier.height(12.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            listOf("Berlangsung (${running.size})", "Tercapai (${achieved.size})").forEachIndexed { index, label ->
                FilterChip(
                    selected = tab == index,
                    onClick = { tab = index },
                    label = { Text(label, fontSize = 12.sp) },
                )
            }
        }

        if (shown.isEmpty()) {
            EmptyState(
                if (tab == 0) "Belum ada celengan yang sedang berjalan." else "Belum ada celengan yang tercapai.",
                "Tekan tombol + untuk mulai",
            )
        } else {
            LazyColumn(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                items(shown, key = { it.id }) { bank -> BankCard(bank) { onOpen(bank.id) } }
                item { Spacer(Modifier.height(80.dp)) }
            }
        }
    }
}

@Composable
private fun BankCard(bank: Bank, onClick: () -> Unit) {
    val style = Progress.style(bank.balance, bank.targetAmount)
    Card(
        onClick = onClick,
        shape = RoundedCornerShape(18.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceVariant),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(16.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                InitialBadge(bank.name)
                Spacer(Modifier.width(12.dp))
                Column(Modifier.weight(1f)) {
                    Text(bank.name, fontWeight = FontWeight.SemiBold)
                    Text(
                        "${Currencies.money(bank.balance, bank.currency)} dari ${Currencies.money(bank.targetAmount, bank.currency)}",
                        fontSize = 12.sp,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                Text("${style.pct}%", fontWeight = FontWeight.Bold, fontSize = 13.sp, color = Color(style.indicator))
            }
            Spacer(Modifier.height(10.dp))
            ProgressBar(style.pct, style.track, style.indicator)
            if (bank.pendingSync) {
                Spacer(Modifier.height(8.dp))
                Text("Menunggu sinkron", fontSize = 10.sp, color = Accent)
            }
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

    val style = Progress.style(bank.balance, bank.targetAmount)
    val rows = store.transactionsFor(bank.id)

    Column(Modifier.fillMaxSize().padding(horizontal = 18.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(top = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            TextButton(onClick = onBack) { Text("< Kembali", fontSize = 12.sp) }
            Spacer(Modifier.weight(1f))
            TextButton(onClick = onEdit) { Text("Ubah", fontSize = 12.sp) }
            TextButton(onClick = { confirmDeleteBank = true }) {
                Text("Hapus", fontSize = 12.sp, color = Color(0xFFB91C1C))
            }
        }

        SectionCard {
            Text(bank.name, fontSize = 18.sp, fontWeight = FontWeight.Bold)
            Spacer(Modifier.height(2.dp))
            Text(
                "${Currencies.money(bank.balance, bank.currency)} dari ${Currencies.money(bank.targetAmount, bank.currency)}",
                fontSize = 12.sp,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.height(10.dp))
            ProgressBar(style.pct, style.track, style.indicator)
            Spacer(Modifier.height(6.dp))
            Text("${style.pct}% tercapai", fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }

        Spacer(Modifier.height(10.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Button(
                onClick = { txKind = TxKind.DEPOSIT },
                modifier = Modifier.weight(1f).height(44.dp),
                shape = CircleShape,
                colors = ButtonDefaults.buttonColors(containerColor = Accent, contentColor = Color.White),
            ) { Text("Setor", fontSize = 13.sp) }
            Button(
                onClick = { txKind = TxKind.WITHDRAWAL },
                modifier = Modifier.weight(1f).height(44.dp),
                shape = CircleShape,
                colors = ButtonDefaults.buttonColors(
                    containerColor = MaterialTheme.colorScheme.surfaceVariant,
                    contentColor = MaterialTheme.colorScheme.onSurface,
                ),
            ) { Text("Tarik", fontSize = 13.sp) }
        }

        Spacer(Modifier.height(12.dp))
        Text("Riwayat transaksi", fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        if (rows.isEmpty()) {
            EmptyState("Belum ada transaksi", "Setor atau tarik dana untuk mulai")
        } else {
            LazyColumn(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                items(rows, key = { it.id }) { tx ->
                    TxRow(tx = tx, currency = bank.currency, onClick = { editingTx = tx }, onLongClick = { deletingTx = tx })
                }
                item { Spacer(Modifier.height(80.dp)) }
            }
        }
    }

    txKind?.let { kind ->
        TxDialog(
            kind = kind,
            currency = bank.currency,
            onDismiss = { txKind = null },
            onSave = { amount, note ->
                scope.launch {
                    store.addTransaction(bank.id, kind, amount, note)
                    txKind = null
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
}

@Composable
private fun TxRow(tx: Tx, currency: String, onClick: () -> Unit, onLongClick: () -> Unit) {
    val deposit = tx.kind == TxKind.DEPOSIT
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(MaterialTheme.colorScheme.surfaceVariant)
            .clickable(onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(
                (tx.note?.takeIf { it.isNotBlank() } ?: if (deposit) "Setoran" else "Penarikan"),
                fontSize = 13.sp,
                fontWeight = FontWeight.Medium,
            )
            Text(relativeDate(tx.occurredAt), fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Text(
            (if (deposit) "+" else "-") + Currencies.money(tx.amount, currency),
            color = if (deposit) Color(0xFF16A34A) else Color(0xFFB91C1C),
            fontWeight = FontWeight.SemiBold,
            fontSize = 13.sp,
        )
        Spacer(Modifier.width(6.dp))
        TextButton(onClick = onLongClick) { Text("x", fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant) }
    }
}

@Composable
private fun BankEditorDialog(
    initial: Bank?,
    onDismiss: () -> Unit,
    onSave: (String, Long, Long, String, Long, PlanKind) -> Unit,
) {
    var name by remember { mutableStateOf(initial?.name ?: "") }
    var target by remember { mutableStateOf(initial?.targetAmount?.let { Currencies.plain(it) } ?: "") }
    var initialBalance by remember { mutableStateOf(initial?.initialBalance?.let { Currencies.plain(it) } ?: "") }
    var planAmount by remember { mutableStateOf(initial?.planAmount?.takeIf { it > 0 }?.let { Currencies.plain(it) } ?: "") }
    var currency by remember { mutableStateOf(initial?.currency ?: "IDR") }
    var plan by remember { mutableStateOf(PlanLabels.of(initial?.planFrequency ?: PlanKind.NONE)) }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(if (initial == null) "Buat Celengan" else "Ubah Celengan") },
        text = {
            Column {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text("Nama celengan") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Spacer(Modifier.height(8.dp))
                OutlinedTextField(
                    value = target,
                    onValueChange = { target = Currencies.plain(Currencies.parse(it)) },
                    label = { Text("Target") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    modifier = Modifier.fillMaxWidth(),
                )
                Spacer(Modifier.height(8.dp))
                OutlinedTextField(
                    value = initialBalance,
                    onValueChange = { initialBalance = Currencies.plain(Currencies.parse(it)) },
                    label = { Text("Saldo awal") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    modifier = Modifier.fillMaxWidth(),
                )
                Spacer(Modifier.height(8.dp))
                Text("Mata uang", fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                LazyColumn(Modifier.height(96.dp)) {
                    items(Currencies.all) { meta ->
                        Row(
                            Modifier.fillMaxWidth()
                                .clip(RoundedCornerShape(10.dp))
                                .clickable { currency = meta.code }
                                .padding(vertical = 8.dp, horizontal = 4.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(meta.label, fontSize = 12.sp, modifier = Modifier.weight(1f))
                            if (currency == meta.code) Text("dipilih", fontSize = 10.sp, color = Accent)
                        }
                    }
                }
                Spacer(Modifier.height(6.dp))
                OutlinedTextField(
                    value = planAmount,
                    onValueChange = { planAmount = Currencies.plain(Currencies.parse(it)) },
                    label = { Text("Rencana per periode (opsional)") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    modifier = Modifier.fillMaxWidth(),
                )
                Spacer(Modifier.height(6.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    PlanLabels.entries.forEach { option ->
                        FilterChip(
                            selected = plan == option,
                            onClick = { plan = option },
                            label = { Text(option.label, fontSize = 10.sp) },
                        )
                    }
                }
            }
        },
        confirmButton = {
            TextButton(
                onClick = {
                    onSave(
                        name.trim(),
                        Currencies.parse(target),
                        Currencies.parse(initialBalance),
                        currency,
                        Currencies.parse(planAmount),
                        plan.kind,
                    )
                },
                enabled = name.isNotBlank(),
            ) { Text("Simpan Celengan") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Batal") } },
    )
}

@Composable
private fun TxDialog(
    kind: TxKind,
    currency: String,
    onDismiss: () -> Unit,
    onSave: (Long, String?) -> Unit,
) {
    var amount by remember { mutableStateOf("") }
    var note by remember { mutableStateOf("") }
    val presets = Currencies.of(currency).presets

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
                )
                Spacer(Modifier.height(8.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    presets.forEach { preset ->
                        TextButton(onClick = { amount = Currencies.plain(preset) }) {
                            Text(Currencies.money(preset, currency), fontSize = 10.sp)
                        }
                    }
                }
                Spacer(Modifier.height(4.dp))
                OutlinedTextField(
                    value = note,
                    onValueChange = { note = it },
                    label = { Text("Catatan (opsional)") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            TextButton(
                onClick = { onSave(Currencies.parse(amount), note) },
                enabled = Currencies.parse(amount) > 0,
            ) { Text("Simpan Transaksi") }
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
        Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp)) {
            Text("Pengaturan", fontSize = 16.sp, fontWeight = FontWeight.Bold)
            Spacer(Modifier.height(12.dp))
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text("Tema", fontWeight = FontWeight.Medium)
                    Text(
                        if (store.darkTheme) "Gelap" else "Terang",
                        fontSize = 12.sp,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                Button(onClick = { store.toggleTheme() }, shape = CircleShape) {
                    Text("Ganti tema", fontSize = 12.sp)
                }
            }
            Spacer(Modifier.height(14.dp))
            OutlinedTextField(
                value = url,
                onValueChange = { url = it },
                label = { Text("URL server sync") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            Spacer(Modifier.height(6.dp))
            TextButton(onClick = { store.updateApiUrl(url); onClose() }) { Text("Simpan URL") }
            HorizontalDivider(Modifier.padding(vertical = 8.dp))
            Text("Akun aktif", fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Text(store.email ?: "-", fontWeight = FontWeight.Medium)
            Text("Antrean lokal: ${store.pending}", fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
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
