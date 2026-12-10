package app.mailmind.android

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.AlertDialog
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
import java.time.LocalDate

internal data class SavedView(
    val id: String,
    val name: String,
    val query: String,
    val builtIn: Boolean,
    val dynamic: String,
) {
    fun resolvedQuery(): String =
        if (dynamic == "last7" || query == "__LAST7__") "after:${LocalDate.now().minusDays(7)}" else query
}

@Composable
internal fun SaveViewDialog(query: String, busy: Boolean, close: () -> Unit, save: (String) -> Unit) {
    var name by rememberSaveable(query) { mutableStateOf(query.take(40)) }
    AlertDialog(
        onDismissRequest = { if (!busy) close() },
        title = { Text("Save search as view") },
        text = { MailField(name, { name = it }, "View name") },
        confirmButton = {
            TextButton(onClick = { save(name.trim()) }, enabled = !busy && name.isNotBlank()) { MeadowAction(MeadowGlyph.CHECK, "Save view") }
        },
        dismissButton = { TextButton(onClick = close, enabled = !busy) { MeadowAction(MeadowGlyph.CLOSE, "Cancel") } },
    )
}

@Composable
internal fun SavedViewsDialog(model: MailModel, close: () -> Unit, open: (SavedView) -> Unit) {
    var removing by remember { mutableStateOf<SavedView?>(null) }
    if (removing == null) Picker("Saved views", close) {
        for (view in model.savedViews) {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TextButton(onClick = { open(view) }, modifier = Modifier.weight(1f), enabled = !model.busy) {
                    MeadowAction(MeadowGlyph.FOLDER, view.name)
                }
                if (!view.builtIn) {
                    TextButton(onClick = { removing = view }, enabled = !model.busy) { MeadowAction(MeadowGlyph.TRASH, "Remove") }
                }
            }
        }
    }
    removing?.let { view ->
        AlertDialog(
            onDismissRequest = { if (!model.busy) removing = null },
            title = { Text("Remove ${view.name}?") },
            confirmButton = {
                TextButton(onClick = { model.deleteView(view) { removing = null } }, enabled = !model.busy) {
                    MeadowAction(MeadowGlyph.TRASH, "Remove view")
                }
            },
            dismissButton = { TextButton(onClick = { removing = null }, enabled = !model.busy) { MeadowAction(MeadowGlyph.CLOSE, "Cancel") } },
        )
    }
}
