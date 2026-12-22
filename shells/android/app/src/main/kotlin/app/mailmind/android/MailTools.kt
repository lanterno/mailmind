package app.mailmind.android

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import app.mailmind.core.MailList
import app.mailmind.core.MessageRow
import org.json.JSONObject

/** Mail put aside, which no folder holds: a list of one account's, or of every account's. */
internal enum class AttentionPlace(val title: String, val list: (account: String?) -> MailList) {
    SNOOZED("Snoozed", { MailList.Snoozed(it) }),
    MUTED("Muted", { MailList.Muted(it) }),
    WAITING("Waiting", { MailList.Waiting(it) }),
    REPLY_LATER("Reply Later", { MailList.ReplyLater(it) }),
}

/** The mail the brief lists. */
internal data class Garden(
    val needs: List<MessageRow> = emptyList(), // a conversation once, by its weightiest message
    val commitments: List<JSONObject> = emptyList(),
    val cleanup: List<MessageRow> = emptyList(),
)

internal enum class ToolSection(val title: String, val glyph: MeadowGlyph) {
    BRIEF("Mail garden", MeadowGlyph.MAIL),
    REVIEW("Weekly review", MeadowGlyph.CLOCK),
    DOCUMENTS("Documents", MeadowGlyph.DOCUMENT),
    TASKS("Tasks", MeadowGlyph.CHECK),
    RULES("Rules and filters", MeadowGlyph.SETTINGS),
    SCREENER("Screener", MeadowGlyph.EYE),
}

@Composable
internal fun MailTools(model: MailModel, section: ToolSection, back: () -> Unit, openMail: () -> Unit) {
    Header(section.title, back)
    when (section) {
        ToolSection.BRIEF -> Brief(model, openMail)
        ToolSection.REVIEW -> Review(model)
        ToolSection.DOCUMENTS -> Documents(model)
        ToolSection.TASKS -> Tasks(model)
        ToolSection.RULES -> RulesScreen(model)
        ToolSection.SCREENER -> Screener(model)
    }
}

/** Some of the brief's mail under its name, where there is any. */
private fun <T> LazyListScope.group(label: String, mail: List<T>, line: @Composable (T) -> Unit) {
    if (mail.isEmpty()) return
    item { GroupLabel(label) }
    items(mail) { line(it) }
}

@Composable
private fun Brief(model: MailModel, openMail: () -> Unit) {
    var question by rememberSaveable { mutableStateOf("") }
    var command by rememberSaveable { mutableStateOf("") }
    LazyColumn(Modifier.fillMaxSize().padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        item {
            val narrative = model.brief?.string("narrative").orEmpty()
            if (narrative.isBlank()) MeadowEmpty(model.preferences.theme, MeadowGlyph.DOCUMENT, "No brief has been generated.")
            else Text(narrative)
            TextButton(onClick = { model.loadBrief(generate = true) }, enabled = !model.busy) { MeadowAction(MeadowGlyph.DOCUMENT, "Generate brief") }
        }
        fun rows(label: String, rows: List<MessageRow>) = group(label, rows) { row ->
            DestinationRow(row.title, MeadowGlyph.MAIL, row.summary.ifBlank { row.sender }) {
                model.read(row)
                openMail()
            }
        }
        rows("Needs your reply", model.garden.needs)
        group("Commitments", model.garden.commitments) { source ->
            DestinationRow(source.string("subject").ifBlank { "Open message" }, MeadowGlyph.MAIL, source.string("summary").ifBlank { source.string("from_name") }) {
                model.readSource(source)
                openMail()
            }
        }
        rows("Suggested cleanup", model.garden.cleanup)
        model.tidy?.string("group")?.takeIf { it.isNotBlank() }?.let { group ->
            item { TextButton(onClick = { model.restoreTidy(group) }, enabled = !model.busy) { MeadowAction(MeadowGlyph.REPLY, "Undo last cleanup") } }
        }
        for (group in model.brief?.objects("groups").orEmpty()) {
            item {
                Text(group.string("label"), style = MaterialTheme.typography.titleMedium)
                Text("${group.optInt("count")} messages")
            }
        }
        item { Text("Today and next", style = MaterialTheme.typography.titleMedium) }
        if (model.upcoming.isEmpty()) item { Text("No upcoming invitations") }
        items(model.upcoming) { event ->
            ReaderLink(event, model, event.string("summary"))
            Text(event.string("start"), style = MaterialTheme.typography.bodySmall)
            val location = event.string("location")
            if (location.isNotBlank()) Text(location, style = MaterialTheme.typography.bodySmall)
        }
        item {
            HorizontalDivider()
            MailField(question, { question = it }, "Ask about your mail")
            Button(onClick = { model.ask(question.trim()) }, enabled = !model.busy && question.isNotBlank()) {
                MeadowAction(MeadowGlyph.SEND, "Ask")
            }
        }
        val answer = model.answer
        if (answer != null) {
            item { Text(answer.string("answer")) }
            items(answer.objects("sources")) { source ->
                ReaderLink(source, model, source.string("subject"))
            }
        }
        item {
            HorizontalDivider()
            Text("Bulk actions", style = MaterialTheme.typography.titleMedium)
            MailField(command, { command = it }, "Describe the mail to organize")
            Button(onClick = { model.planMail(command.trim()) }, enabled = command.isNotBlank() && !model.busy) {
                MeadowAction(MeadowGlyph.EYE, "Preview action")
            }
        }
        val plan = model.bulkPlan
        if (plan != null) {
            item {
                if (plan.string("intent") == "act") {
                    val verb = plan.string("verb").replaceFirstChar { it.uppercase() }
                    Text("$verb ${plan.optInt("count")} messages", style = MaterialTheme.typography.titleMedium)
                    Text(plan.string("filter"))
                    if (plan.optBoolean("capped")) Text("This action is capped at ${plan.optInt("cap")} messages.")
                } else {
                    Text("MailMind found a search for this request.")
                    Text(plan.string("filter"))
                }
            }
            items(plan.objects("sample")) { row ->
                Text(row.string("subject"))
                Text(row.string("from"), style = MaterialTheme.typography.bodySmall)
            }
            item {
                Row {
                    if (plan.string("intent") == "act") {
                        TextButton(onClick = model::confirmPlan, enabled = !model.busy) { MeadowAction(MeadowGlyph.CHECK, "Confirm action") }
                    } else {
                        val filter = plan.string("filter")
                        TextButton(onClick = {
                            model.navigate(search = filter)
                            model.clearPlan()
                            openMail()
                        }, enabled = !model.busy && filter.isNotBlank()) { MeadowAction(MeadowGlyph.SEARCH, "Run search") }
                    }
                    TextButton(onClick = model::clearPlan) { Text("Cancel preview") }
                }
            }
        }
    }
}

@Composable
private fun Review(model: MailModel) {
    LazyColumn(Modifier.fillMaxSize().padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        item {
            val narrative = model.review?.string("narrative").orEmpty()
            if (narrative.isBlank()) MeadowEmpty(model.preferences.theme, MeadowGlyph.DOCUMENT, "No weekly review has been generated.")
            else Text(narrative)
            TextButton(onClick = { model.loadReview(generate = true) }, enabled = !model.busy) {
                Text("Generate weekly review")
            }
        }
        items(model.review?.objects("needs").orEmpty()) { source ->
            if (listOf("key", "uid", "account").none(source::isNull)) {
                ReaderLink(source, model, source.string("subject"))
            }
        }
    }
}

@Composable
private fun Documents(model: MailModel) {
    var query by rememberSaveable { mutableStateOf("") }
    Column(Modifier.fillMaxSize().padding(horizontal = 16.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) { MailField(query, { query = it }, "Search attachments") }
            TextButton(onClick = { model.loadDocuments(query.trim()) }, enabled = !model.busy) { MeadowAction(MeadowGlyph.SEARCH, "Search") }
        }
        LazyColumn(Modifier.fillMaxSize()) {
            if (model.documents.isEmpty() && !model.busy) item { MeadowEmpty(model.preferences.theme, MeadowGlyph.CLIP, "No matching attachments") }
            items(model.documents) { document ->
                ReaderLink(document, model, document.string("filename"))
                Text(document.string("subject"), style = MaterialTheme.typography.bodySmall)
                HorizontalDivider()
            }
        }
    }
}

@Composable
private fun Tasks(model: MailModel) {
    LazyColumn(Modifier.fillMaxSize().padding(horizontal = 16.dp)) {
        if (model.tasks.isEmpty() && !model.busy) item { MeadowEmpty(model.preferences.theme, MeadowGlyph.CHECK, "No saved tasks") }
        items(model.tasks, key = { it.getLong("id") }) { task ->
            Row(verticalAlignment = Alignment.CenterVertically) {
                Checkbox(
                    checked = task.optBoolean("done"),
                    onCheckedChange = { model.setTaskDone(task.getLong("id"), it) },
                    enabled = !model.busy,
                )
                Column(Modifier.weight(1f)) {
                    Text(task.string("title"))
                    val due = task.string("due")
                    if (due.isNotBlank()) Text(due, style = MaterialTheme.typography.bodySmall)
                    if (!task.isNull("key") && !task.isNull("uid") && !task.isNull("folder")) {
                        ReaderLink(task, model, "Open source message")
                    }
                }
            }
        }
    }
}

@Composable
private fun ReaderLink(source: JSONObject, model: MailModel, title: String) {
    TextButton(onClick = { model.readSource(source) }) { Text(title.ifBlank { "Open message" }) }
}
