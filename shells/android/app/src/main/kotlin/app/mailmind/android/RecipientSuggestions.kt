package app.mailmind.android

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.ContactsContract.CommonDataKinds.Email
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

@Composable
internal fun ContactPermission(content: @Composable (Boolean) -> Unit) {
    val context = LocalContext.current
    var granted by remember { mutableStateOf(context.checkSelfPermission(Manifest.permission.READ_CONTACTS) == PackageManager.PERMISSION_GRANTED) }
    val request = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted = it }
    val prefs = remember { context.getSharedPreferences("contact_suggestions", Context.MODE_PRIVATE) }
    LaunchedEffect(Unit) {
        if (!granted && !prefs.getBoolean("asked", false)) {
            prefs.edit().putBoolean("asked", true).apply()
            request.launch(Manifest.permission.READ_CONTACTS)
        }
    }
    content(granted)
    if (!granted) TextButton(onClick = { request.launch(Manifest.permission.READ_CONTACTS) }) {
        MeadowAction(MeadowGlyph.ACCOUNTS, "Suggest from contacts")
    }
}

@Composable
internal fun RecipientField(label: String, value: String, contacts: Boolean, change: (String) -> Unit) {
    val context = LocalContext.current
    var focused by remember { mutableStateOf(false) }
    val start = value.lastIndexOfAny(charArrayOf(',', ';')) + 1
    val term = value.substring(start).trim()
    TextField(value, change, Modifier.fillMaxWidth().onFocusChanged { focused = it.isFocused },
        colors = draftFieldColors(), label = { Text(label) }, singleLine = true, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Email))
    ContactMatches(term, contacts && focused) { email ->
        change(value.take(start) + (if (start > 0) " " else "") + email + ", ")
    }
}

@Composable
internal fun draftFieldColors() = TextFieldDefaults.colors(
    focusedContainerColor = androidx.compose.ui.graphics.Color.Transparent,
    unfocusedContainerColor = androidx.compose.ui.graphics.Color.Transparent,
    unfocusedIndicatorColor = MaterialTheme.colorScheme.outlineVariant,
)

@Composable
internal fun ContactMatches(term: String, contacts: Boolean, select: (String) -> Unit) {
    val context = LocalContext.current
    var matches by remember(term, contacts) { mutableStateOf(emptyList<Pair<String,String>>()) }
    LaunchedEffect(term, contacts) {
        if (contacts && term.length >= 2) {
            delay(180)
            matches = withContext(Dispatchers.IO) { findEmails(context, term) }
        }
    }
    matches.forEach { (name, email) ->
        DestinationRow(name.ifBlank { email }, MeadowGlyph.ACCOUNTS, email.takeIf { name.isNotBlank() }) {
            select(email)
        }
    }
}

private fun findEmails(context: Context, term: String): List<Pair<String,String>> {
    val uri = Uri.withAppendedPath(Email.CONTENT_FILTER_URI, Uri.encode(term))
    return try {
        val matches = linkedMapOf<String,Pair<String,String>>()
        context.contentResolver.query(uri, arrayOf(Email.DISPLAY_NAME, Email.ADDRESS), null, null, null)?.use { cursor ->
            while (matches.size < 6 && cursor.moveToNext()) {
                val email = cursor.getString(1)?.trim().orEmpty()
                if (email.isNotEmpty()) matches.putIfAbsent(email.lowercase(), cursor.getString(0).orEmpty() to email)
            }
        }
        matches.values.toList()
    } catch (_: SecurityException) { emptyList() }
}
