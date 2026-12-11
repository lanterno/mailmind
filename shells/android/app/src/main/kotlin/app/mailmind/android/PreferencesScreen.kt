package app.mailmind.android

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import org.json.JSONObject

internal data class MailPreferences(
    val theme: String = "auto",
    val highContrast: Boolean = false,
    val density: String = "comfortable",
    val readFont: String = "sans",
    val readSize: String = "m",
    val readWidth: String = "medium",
    val conversations: Boolean = false,
    val notifyNewMail: Boolean = false,
    val quietHours: Boolean = false,
    val quietFrom: String = "22:00",
    val quietUntil: String = "07:00",
    val undoSendSeconds: Int = 0,
    val prepareReplies: Boolean = false,
) {
    constructor(prefs: JSONObject) : this(
        prefs.getString("theme"), prefs.getBoolean("high_contrast"), prefs.getString("density"),
        prefs.getString("read_font"), prefs.getString("read_size"), prefs.getString("read_width"),
        prefs.getBoolean("conversations"), prefs.getBoolean("notify_new_mail"), prefs.getBoolean("quiet_hours"),
        prefs.getString("quiet_from"), prefs.getString("quiet_until"), prefs.getInt("undo_send_seconds"), prefs.optBoolean("draft_ahead") && prefs.optBoolean("ai_enabled"),
    )

    fun body(): JSONObject = JSONObject()
        .put("theme", theme).put("high_contrast", highContrast).put("density", density)
        .put("read_font", readFont).put("read_size", readSize).put("read_width", readWidth)
        .put("conversations", conversations).put("notify_new_mail", notifyNewMail).put("quiet_hours", quietHours)
        .put("quiet_from", quietFrom).put("quiet_until", quietUntil).put("undo_send_seconds", undoSendSeconds)
}

@Composable
internal fun PreferencesScreen(model: MailModel, back: () -> Unit) {
    var showSenders by remember { mutableStateOf(false) }
    val loaded = model.preferences
    var draft by remember(loaded) { mutableStateOf(loaded) }
    var undoSeconds by remember(loaded) { mutableStateOf(loaded.undoSendSeconds.toString()) }
    val context = LocalContext.current
    var canNotify by remember(context) {
        mutableStateOf(
            Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
                ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) ==
                PackageManager.PERMISSION_GRANTED,
        )
    }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { allowed ->
        canNotify = allowed
        draft = draft.copy(notifyNewMail = allowed)
    }
    Header("Preferences", back)
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text("Appearance", style = MaterialTheme.typography.titleMedium)
        PreferenceChoice("Theme", draft.theme, mapOf("auto" to "Automatic", "day" to "Day", "dusk" to "Dusk", "night" to "Night")) {
            draft = draft.copy(theme = it)
        }
        TogglePreference("High contrast", draft.highContrast) { draft = draft.copy(highContrast = it) }
        PreferenceChoice("Inbox density", draft.density, mapOf("comfortable" to "Comfortable", "cozy" to "Cozy", "compact" to "Compact")) {
            draft = draft.copy(density = it)
        }
        TogglePreference("Group conversations", draft.conversations) { draft = draft.copy(conversations = it) }

        Text("Reading", style = MaterialTheme.typography.titleMedium)
        PreferenceChoice("Font", draft.readFont, mapOf("sans" to "Sans serif", "serif" to "Serif", "mono" to "Monospace")) {
            draft = draft.copy(readFont = it)
        }
        PreferenceChoice("Text size", draft.readSize, mapOf("s" to "Small", "m" to "Medium", "l" to "Large", "xl" to "Extra large")) {
            draft = draft.copy(readSize = it)
        }
        PreferenceChoice("Reading width", draft.readWidth, mapOf("narrow" to "Narrow", "medium" to "Medium", "wide" to "Wide")) {
            draft = draft.copy(readWidth = it)
        }

        TextButton(onClick = { model.loadImageSenders(); showSenders = true }, enabled = !model.busy) {
            MeadowAction(MeadowGlyph.DOCUMENT, "Allowed image senders")
        }
        Text("Notifications", style = MaterialTheme.typography.titleMedium)
        TogglePreference("New mail notifications", draft.notifyNewMail && canNotify) { enabled ->
            if (enabled && !canNotify && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                permission.launch(Manifest.permission.POST_NOTIFICATIONS)
            } else {
                draft = draft.copy(notifyNewMail = enabled)
            }
        }
        TogglePreference("Quiet hours", draft.quietHours) { draft = draft.copy(quietHours = it) }
        if (draft.quietHours) {
            MailField(draft.quietFrom, { draft = draft.copy(quietFrom = it) }, "Quiet from (HH:mm)")
            MailField(draft.quietUntil, { draft = draft.copy(quietUntil = it) }, "Quiet until (HH:mm)")
        }
        Text("Sending", style = MaterialTheme.typography.titleMedium)
        MailField(undoSeconds, { undoSeconds = it }, "Undo Send seconds", KeyboardType.Number)
        Button(
            onClick = {
                val seconds = undoSeconds.toIntOrNull() ?: return@Button
                model.savePreferences(draft.copy(notifyNewMail = draft.notifyNewMail && canNotify, undoSendSeconds = seconds), back)
            },
            enabled = !model.busy && undoSeconds.toIntOrNull() != null,
        ) { MeadowAction(MeadowGlyph.CHECK, "Save preferences") }
    }
    if (showSenders) Picker("Allowed image senders", { showSenders = false }) {
        if (model.allowedImageSenders.isEmpty() && !model.busy) Text("No senders are allowed.")
        for (sender in model.allowedImageSenders) {
            Text(sender)
            TextButton(onClick = { model.stopImagesFor(sender) }, enabled = !model.busy) { Text("Stop showing images") }
        }
    }

}

@Composable
private fun TogglePreference(label: String, checked: Boolean, change: (Boolean) -> Unit) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(label, Modifier.weight(1f))
        Switch(checked = checked, onCheckedChange = change, modifier = Modifier.semantics { contentDescription = label })
    }
}

@Composable
private fun PreferenceChoice(label: String, current: String, choices: Map<String, String>, change: (String) -> Unit) {
    var choosing by remember { mutableStateOf(false) }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(label, Modifier.weight(1f))
        androidx.compose.material3.FilledTonalButton(onClick = { choosing = true }) { MeadowAction(MeadowGlyph.CHEVRON, choices[current] ?: current) }
    }
    if (choosing) Picker(label, { choosing = false }) {
        for ((key, title) in choices) {
            TextButton(onClick = { change(key); choosing = false }) { Text(title) }
        }
    }
}
