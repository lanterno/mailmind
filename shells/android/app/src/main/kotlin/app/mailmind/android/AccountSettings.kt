package app.mailmind.android

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp

@Composable
internal fun ManageAccount(model: MailModel, account: MailAccount, back: () -> Unit, folders: () -> Unit) {
    var draft by remember(account) { mutableStateOf(account) }
    var replacement by remember { mutableStateOf("") }
    var remove by rememberSaveable { mutableStateOf(false) }
    var deleteMail by rememberSaveable { mutableStateOf(false) }
    Header(account.email, back)
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp)) {
        MailField(draft.alias, { draft = draft.copy(alias = it) }, "Account name")
        OutlinedTextField(
            draft.signature, { draft = draft.copy(signature = it) }, Modifier.fillMaxWidth().padding(vertical = 4.dp),
            label = { Text("Signature") }, minLines = 3,
        )
        OutlinedTextField(
            replacement, { replacement = it }, Modifier.fillMaxWidth().padding(vertical = 4.dp),
            label = { Text(when (account.kind) {
                    "gentlemail" -> "Replacement API key"
                    "proton" -> "Replacement Bridge password"
                    else -> "Replacement password"
                }) },
            singleLine = true, visualTransformation = PasswordVisualTransformation(),
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
        )
        Row(verticalAlignment = Alignment.CenterVertically) {
            Checkbox(!draft.disabled, { draft = draft.copy(disabled = !it) })
            Text("Enable account")
        }
        Button(onClick = { model.editAccount(draft, replacement) { replacement = "" } }, enabled = !model.busy) {
            MeadowAction(MeadowGlyph.CHECK, "Save account settings")
        }
        TextButton(onClick = { model.testSavedAccount(account) }, enabled = !model.busy) { MeadowAction(MeadowGlyph.REFRESH, "Test saved connection") }
        TextButton(onClick = folders, enabled = !model.busy && !account.disabled) { MeadowAction(MeadowGlyph.FOLDER, "Manage folders") }
        TextButton(onClick = { remove = true }, enabled = !model.busy) { MeadowAction(MeadowGlyph.TRASH, "Remove account") }
    }
    if (remove) AlertDialog(
        onDismissRequest = { remove = false },
        title = { Text("Remove ${account.email}?") },
        text = {
            Column {
                Text("MailMind will stop syncing this account and remove its saved credential.")
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Checkbox(deleteMail, { deleteMail = it })
                    Text("Also delete mail stored on this device")
                }
            }
        },
        confirmButton = {
            TextButton(onClick = { model.deleteAccount(account.email, deleteMail, back) }, enabled = !model.busy) {
                Text("Remove account")
            }
        },
        dismissButton = { TextButton(onClick = { remove = false }) { Text("Keep account") } },
    )
}

@Composable
internal fun ManageFolders(model: MailModel, account: String, back: () -> Unit) {
    var editing by remember { mutableStateOf<MailFolder?>(null) }
    var deleting by remember { mutableStateOf<MailFolder?>(null) }
    var creating by remember { mutableStateOf(false) }
    var name by remember { mutableStateOf("") }
    Header("Manage folders", back)
    TextButton(onClick = { name = ""; creating = true }, enabled = !model.busy) { MeadowAction(MeadowGlyph.FOLDER, "New folder") }
    LazyColumn(Modifier.fillMaxSize().padding(horizontal = 16.dp)) {
        items(model.folders, key = MailFolder::name) { folder ->
            Column(Modifier.fillMaxWidth().padding(vertical = 10.dp)) {
                Text(folder.name)
                if (folder.changeable) Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    TextButton(onClick = { name = folder.name; editing = folder }, enabled = !model.busy) { MeadowAction(MeadowGlyph.PEN, "Rename") }
                    TextButton(onClick = { deleting = folder }, enabled = !model.busy) { MeadowAction(MeadowGlyph.TRASH, "Delete") }
                }
            }
            HorizontalDivider()
        }
    }
    if (creating || editing != null) {
        val existing = editing
        val dismiss = { creating = false; editing = null }
        AlertDialog(
            onDismissRequest = dismiss,
            title = { Text(if (existing == null) "New folder" else "Rename folder") },
            text = { MailField(name, { name = it }, "Folder name") },
            confirmButton = {
                TextButton(onClick = {
                    if (existing == null) model.createFolder(account, name.trim())
                    else model.renameFolder(account, existing.name, name.trim())
                    dismiss()
                }, enabled = name.isNotBlank() && !model.busy) { Text("Save folder") }
            },
            dismissButton = { TextButton(onClick = dismiss) { MeadowAction(MeadowGlyph.CLOSE, "Cancel") } },
        )
    }
    deleting?.let { folder ->
        AlertDialog(
            onDismissRequest = { deleting = null },
            title = { Text("Delete ${folder.name}?") },
            text = { Text("Messages in the folder may move to Trash. Gmail leaves those messages in All Mail.") },
            confirmButton = {
                TextButton(onClick = {
                    model.deleteFolder(account, folder.name, confirm = true)
                    deleting = null
                }, enabled = !model.busy) { Text("Delete folder") }
            },
            dismissButton = { TextButton(onClick = { deleting = null }) { Text("Keep folder") } },
        )
    }
}
