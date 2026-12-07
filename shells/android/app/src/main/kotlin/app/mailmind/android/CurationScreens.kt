package app.mailmind.android

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.AlertDialog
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
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import org.json.JSONObject

@Composable
internal fun RulesScreen(model: MailModel) {
    var address by rememberSaveable { mutableStateOf("") }
    var hours by rememberSaveable { mutableStateOf("") }
    var query by rememberSaveable { mutableStateOf("") }
    var markRead by rememberSaveable { mutableStateOf(false) }
    var star by rememberSaveable { mutableStateOf(false) }
    val books = model.rules
    val token = address.trim()
    LazyColumn(Modifier.fillMaxSize().padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        item {
            Text("Sender rules", style = MaterialTheme.typography.titleMedium)
            MailField(address, { address = it }, "Sender address or domain")
            Row {
                TextButton(onClick = { model.changeRule(token, "keep") }, enabled = token.isNotBlank() && !model.busy) {
                    Text("Keep")
                }
                TextButton(onClick = { model.changeRule(token, "block") }, enabled = token.isNotBlank() && !model.busy) {
                    Text("Block")
                }
            }
            MailField(hours, { hours = it }, "Shelf life in hours (0 clears)", KeyboardType.Number)
            val lifetime = hours.toIntOrNull()?.takeIf { it >= 0 }
            TextButton(
                onClick = { model.changeRule(token, "expire", lifetime) },
                enabled = token.isNotBlank() && lifetime != null && !model.busy,
            ) { Text("Save shelf life") }
        }
        for ((key, title) in listOf(
            "keep_senders" to "Kept senders",
            "keep_domains" to "Kept domains",
            "block_senders" to "Blocked senders",
            "block_domains" to "Blocked domains",
        )) {
            val tokens = books?.textList(key).orEmpty()
            if (tokens.isNotEmpty()) item { Text(title, style = MaterialTheme.typography.titleSmall) }
            items(tokens) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(it, Modifier.weight(1f))
                    TextButton(onClick = { model.changeRule(it, "remove") }, enabled = !model.busy) { Text("Remove") }
                }
            }
        }
        val shelfLives = books?.optJSONObject("expire_hours")
        if (shelfLives != null && shelfLives.length() > 0) {
            item { Text("Shelf lives", style = MaterialTheme.typography.titleSmall) }
            items(shelfLives.keys().asSequence().toList().sorted()) { sender ->
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("$sender · ${shelfLives.optInt(sender)} hours", Modifier.weight(1f))
                    TextButton(onClick = { model.changeRule(sender, "expire", 0) }, enabled = !model.busy) { Text("Clear") }
                }
            }
        }
        item {
            HorizontalDivider()
            Text("Arrival filters", style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(top = 8.dp))
            MailField(query, { query = it }, "Search expression")
            Row(verticalAlignment = Alignment.CenterVertically) {
                Checkbox(markRead, { markRead = it })
                Text("Mark read")
                Checkbox(star, { star = it })
                Text("Star")
            }
            Button(
                onClick = { model.saveFilter(query.trim(), markRead, star) },
                enabled = query.isNotBlank() && (markRead || star) && !model.busy,
            ) { Text("Add filter") }
        }
        items(books?.objects("filters").orEmpty()) { filter ->
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(filter.string("q"))
                    val actions = buildList {
                        if (filter.optBoolean("read")) add("Mark read")
                        if (filter.optBoolean("star")) add("Star")
                    }
                    Text(actions.joinToString(" · "), style = MaterialTheme.typography.bodySmall)
                }
                TextButton(
                    onClick = { model.removeFilter(filter.getString("id")) },
                    enabled = !model.busy,
                ) { Text("Remove") }
            }
        }
    }
}

@Composable
internal fun Screener(model: MailModel) {
    LazyColumn(Modifier.fillMaxSize().padding(horizontal = 16.dp)) {
        if (model.screener.isEmpty() && !model.busy) item { Text("No senders to review") }
        items(model.screener) { item ->
            val sender = item.string("from_addr")
            Text(item.string("from_name").ifBlank { sender }, style = MaterialTheme.typography.titleMedium)
            Text("$sender · ${item.optInt("count")} messages", style = MaterialTheme.typography.bodySmall)
            Row {
                TextButton(onClick = { model.changeRule(sender, "keep") }, enabled = !model.busy) { Text("Keep") }
                TextButton(onClick = { model.changeRule(sender, "block") }, enabled = !model.busy) { Text("Block") }
                TextButton(onClick = { model.previewCleanup(sender) }, enabled = !model.busy) { Text("Preview cleanup") }
            }
            HorizontalDivider()
        }
    }
    model.cleanupPreview?.let { preview ->
        AlertDialog(
            onDismissRequest = model::dismissCleanup,
            title = { Text("Preview cleanup") },
            text = {
                Text("Move ${preview.optInt("sweep_count")} messages from ${preview.string("from_addr")} to Trash?")
            },
            confirmButton = {
                TextButton(
                    onClick = { model.cleanUp(preview) },
                    enabled = !model.busy && preview.optInt("sweep_count") > 0,
                ) { Text("Move to Trash") }
            },
            dismissButton = { TextButton(onClick = model::dismissCleanup) { Text("Cancel") } },
        )
    }
}

private fun JSONObject.textList(name: String): List<String> {
    val items = optJSONArray(name) ?: return emptyList()
    return List(items.length()) { items.getString(it) }
}
