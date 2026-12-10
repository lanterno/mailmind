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
internal fun AssistantPanel(model: MailModel, close: () -> Unit, navigate: (String) -> Unit) {
    var prompt by rememberSaveable { mutableStateOf("") }
    Picker("Ask MailMind", close) {
        DestinationRow("Mail garden", MeadowGlyph.SPARK, "Daily brief, commitments and cleanup") { close(); model.loadBrief(); navigate(ToolSection.BRIEF.name) }
        DestinationRow("Weekly review", MeadowGlyph.CLOCK) { close(); model.loadReview(); navigate(ToolSection.REVIEW.name) }
        DestinationRow("Tasks and commitments", MeadowGlyph.CHECK) { close(); model.loadTasks(); navigate(ToolSection.TASKS.name) }
        DestinationRow("AI settings", MeadowGlyph.SETTINGS) { close(); model.loadAiSettings(); navigate("ai") }
        listOf("What needs a reply?", "Which deadlines are coming up?").forEach { question ->
            TextButton(onClick = { prompt = question }) { Text(question) }
        }
        OutlinedTextField(prompt, { prompt = it }, Modifier.fillMaxWidth(), label = { Text("Ask about your mail") })
        Button(onClick = { model.ask(prompt.trim()) }, enabled = prompt.isNotBlank() && !model.busy) {
            MeadowAction(MeadowGlyph.SEND, "Ask")
        }
        if (model.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        model.problem?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        model.answer?.let { answer ->
            Text(answer.string("answer"))
            for (source in answer.objects("sources")) {
                DestinationRow(source.string("subject").ifBlank { "Open message" }, MeadowGlyph.MAIL) {
                    close()
                    model.readSource(source)
                }
            }
        }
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
