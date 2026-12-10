package app.mailmind.android

import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp

@Composable
internal fun ProfilePanel(model: MailModel, close: () -> Unit, navigate: (String) -> Unit) {
    Picker("Mail accounts", close) {
        DestinationRow("All inboxes", MeadowGlyph.INBOX) { model.navigate(); close() }
        for (account in model.accounts.filterNot { it.disabled }) {
            DestinationRow(account.alias.ifBlank { account.email }, MeadowGlyph.ACCOUNTS,
                if (account.email == model.folderAccount) "Selected" else account.email.takeIf { account.alias.isNotBlank() }) {
                model.navigate(account = account.email)
                close()
            }
        }
        DestinationRow("Add account", MeadowGlyph.MAIL) { close(); navigate("connect") }
        DestinationRow("Manage accounts", MeadowGlyph.SETTINGS) { close(); navigate("accounts") }
    }
}

@Composable
internal fun AssistantPanel(model: MailModel, close: () -> Unit) {
    var prompt by rememberSaveable { mutableStateOf("") }
    Picker("Ask MailMind", close) {
        listOf("What needs a reply?", "Which deadlines are coming up?").forEach { question ->
            TextButton(onClick = { prompt = question }) { Text(question) }
        }
        OutlinedTextField(prompt, { prompt = it }, Modifier.fillMaxWidth(), label = { Text("Ask about your mail") })
        Button(onClick = { model.ask(prompt.trim()) }, enabled = prompt.isNotBlank() && !model.busy) {
            MeadowAction(MeadowGlyph.SEND, "Ask")
        }
        if (model.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        model.problem?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        model.answer?.let { Text(it.string("answer")) }
    }
}

@Composable
internal fun ArchiveGesture(enabled: Boolean, archive: () -> Unit, content: @Composable () -> Unit) {
    val state = rememberSwipeToDismissBoxState()
    LaunchedEffect(state.currentValue) {
        if (state.currentValue != SwipeToDismissBoxValue.Settled) {
            if (enabled) archive()
            state.reset()
        }
    }
    SwipeToDismissBox(state, gesturesEnabled = enabled, backgroundContent = {
        if (state.targetValue != SwipeToDismissBoxValue.Settled || state.dismissDirection != SwipeToDismissBoxValue.Settled) {
            Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.secondaryContainer, shape = MaterialTheme.shapes.large) {
                Box(Modifier.padding(16.dp), contentAlignment = if (state.dismissDirection == SwipeToDismissBoxValue.StartToEnd)
                    Alignment.CenterStart else Alignment.CenterEnd) { MeadowAction(MeadowGlyph.ARCHIVE, "Archive") }
            }
        }
    }) { content() }
}
