package app.mailmind.android

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp

internal data class AiSettings(
    val enabled: Boolean,
    val gentleMailCloud: Boolean,
    val provider: String,
    val model: String,
    val url: String,
    val routines: Set<String>,
    val weekCalls: Int,
    val monthCalls: Int,
    val storedKeys: Set<String>,
)

internal val aiRoutines = linkedMapOf("morning_brief" to "Morning brief", "weekly_review" to "Weekly review",
    "draft_ahead" to "Prepare replies ahead", "auto_tidy" to "Automatically file suggested cleanup")

private val aiProviders = linkedMapOf(
    "anthropic" to "Claude",
    "openai" to "OpenAI",
    "gemini" to "Gemini",
    "local" to "Local model server",
    "compatible" to "Compatible service",
)

@Composable
internal fun AiSettingsScreen(model: MailModel, back: () -> Unit) {
    val loaded = model.aiSettings
    // Read again as only its counts moved, it leaves what is being typed.
    var settings by remember(loaded?.copy(weekCalls = 0, monthCalls = 0)) { mutableStateOf(loaded) }
    var key by remember { mutableStateOf("") }
    var available by remember { mutableStateOf<List<String>?>(null) }
    var choosing by remember { mutableStateOf(false) }

    Header("AI settings", back)
    val draft = settings ?: return
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("Enable AI", Modifier.weight(1f), style = MaterialTheme.typography.titleMedium)
            Switch(checked = draft.enabled, onCheckedChange = { settings = draft.copy(enabled = it) })
        }
        Text("When enabled, MailMind shares the mail needed for AI features with the provider you choose.")
        if (draft.enabled) {
            if (model.accounts.any { it.kind == "gentlemail" } && draft.provider != "local") {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("Include GentleMail in cloud AI", Modifier.weight(1f))
                    Switch(checked = draft.gentleMailCloud, onCheckedChange = { settings = draft.copy(gentleMailCloud = it) })
                }
            }
            TextButton(onClick = { choosing = true }) { Text(aiProviders[draft.provider] ?: "Choose a provider") }
            MailField(draft.model, { settings = draft.copy(model = it) }, "Model (optional)")
            TextButton(onClick = { model.providerModels(draft.provider) { available = it } }, enabled = !model.busy) {
                Text("Choose available model")
            }
            if (draft.provider in listOf("local", "compatible")) {
                MailField(draft.url, { settings = draft.copy(url = it) }, "Server URL")
            }
            if (draft.provider != "local") {
                val label = if (draft.provider in draft.storedKeys) "Replace saved API key" else "API key"
                OutlinedTextField(
                    key, { key = it }, Modifier.fillMaxWidth(),
                    label = { Text(label) }, singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                )
            }
        }
        if (draft.enabled) {
            GroupLabel("Assistant routines")
            for ((id, label) in aiRoutines) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(label, Modifier.weight(1f))
                    Switch(checked = id in draft.routines, onCheckedChange = { on ->
                        settings = draft.copy(routines = if (on) draft.routines + id else draft.routines - id)
                    })
                }
            }
            loaded?.let { Text("AI requests · ${it.weekCalls} this week · ${it.monthCalls} this month") }
        }
        Button(onClick = {
            model.saveAiSettings(draft, key) { key = ""; back() }
        }, enabled = !model.busy) { MeadowAction(MeadowGlyph.CHECK, "Save settings") }
    }
    available?.let { models -> Picker("Available models", { available = null }) {
        if (models.isEmpty()) Text("No models returned by the provider.")
        for (name in models) TextButton(onClick = { settings = draft.copy(model = name); available = null }) { Text(name) }
    } }
    if (choosing) Picker("AI provider", { choosing = false }) {
        for ((id, title) in aiProviders) {
            TextButton(onClick = {
                settings = draft.copy(provider = id, model = "", url = "")
                key = ""
                choosing = false
            }) { Text(title) }
        }
    }
}
