@file:OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)

package app.mailmind.android

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.nestedscroll.nestedScroll
import android.app.DatePickerDialog
import android.app.TimePickerDialog
import android.net.Uri
import android.text.format.DateFormat
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.TextField
import androidx.compose.material3.IconToggleButton
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationRail
import androidx.compose.material3.NavigationRailItem
import androidx.compose.material3.PrimaryTabRow
import androidx.compose.material3.Tab
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.material3.Checkbox
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.mailmind.core.FilingVerb
import app.mailmind.core.FolderSync
import app.mailmind.core.MessageCopy
import app.mailmind.core.MessageRow
import kotlinx.coroutines.delay
import java.time.Instant
import java.time.LocalDate
import java.time.LocalTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle

@Composable
internal fun MailScreens(model: MailModel, tryDemo: () -> Unit) {
    var section by rememberSaveable { mutableStateOf("mail") }
    var selectedAccount by rememberSaveable { mutableStateOf<String?>(null) }
    val tools = ToolSection.entries.firstOrNull { it.name == section }
    val reading = model.reader != null || model.fetching
    // Another section shows no message: neither the one open, nor one still on its way.
    fun go(to: String) {
        model.closeReader()
        section = to
    }
    // The way on from the section shown: an answer that was asked for there leads no one on who has left it since.
    fun onward(to: String): () -> Unit {
        val from = section
        return { if (section == from) go(to) }
    }
    // A notification opens its message from any section: a tool shows it in its own place, and any other in Mail's.
    LaunchedEffect(model.reader != null) { if (model.reader != null && tools == null) section = "mail" }
    BackHandler(
        enabled = section != "mail" || reading || model.composition != null || model.attachmentPreview != null,
    ) {
        val over = model.attachmentPreview != null || model.formatted != null
        when {
            model.composition != null -> Unit // The composer owns the draft confirmation.
            reading && !over -> model.closeReader()
            // An answer still to come would show again what was closed, or lead on from the section that was left.
            model.busy -> Unit
            model.attachmentPreview != null -> model.closeAttachmentPreview()
            model.formatted != null -> model.closeFormatted()
            tools != null || section == "outbox" -> go("mailboxes")
            section == "connect" -> go("accounts")
            section == "account-folders" -> go("manage-account")
            section == "manage-account" || section == "ai" || section == "preferences" -> go("accounts")
            else -> go("mail")
        }
    }

    Surface(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize().safeDrawingPadding()) {
            if (model.busy || model.fetching) LinearProgressIndicator(Modifier.fillMaxWidth())
            Feedback(model.problem ?: model.notice, model.problem != null, model::dismissFeedback)
            val navigationVisible = model.ready && model.accounts.isNotEmpty() &&
                section in setOf("mail", "mailboxes", "accounts") && model.reader == null && model.composition == null
            MailNavigation(section, navigationVisible, { go(it) }) {
                when {
                    !model.ready -> {
                        Header("MailMind")
                        if (!model.busy) TextButton(onClick = { model.reload() }) { MeadowAction(MeadowGlyph.REFRESH, "Try again") }
                        TextButton(onClick = tryDemo) { MeadowAction(MeadowGlyph.EYE, "Try demo") }
                    }
                    model.composition != null -> Composer(model, checkNotNull(model.composition))
                    model.attachmentPreview != null -> {
                        val (attachment, page) = checkNotNull(model.attachmentPreview)
                        AttachmentPreview(attachment.filename, page, model.busy, model::previewPage, model::closeAttachmentPreview)
                    }
                    section == "mailboxes" -> Mailboxes(model, { go("mail") }, { go("outbox") }, { go(it.name) })
                    section == "connect" || (section == "accounts" && model.accounts.isEmpty()) -> ConnectAccount(
                        model, back = { go(if (model.accounts.isEmpty()) "mail" else "accounts") },
                        connected = onward("mail"), tryDemo = tryDemo,
                    )
                    section == "accounts" -> Accounts(
                        model,
                        add = { go("connect") },
                        openAccount = { selectedAccount = it.email; go("manage-account") },
                        aiSettings = { model.loadAiSettings(); go("ai") },
                        preferences = { go("preferences") },
                    )
                    section == "manage-account" -> {
                        val account = model.accounts.firstOrNull { it.email == selectedAccount }
                        if (account == null) Header("Accounts") { go("accounts") }
                        else ManageAccount(model, account, onward("accounts")) {
                            model.loadFolders(account.email, onward("account-folders"))
                        }
                    }
                    section == "account-folders" -> selectedAccount?.let {
                        ManageFolders(model, it) { go("manage-account") }
                    }
                    section == "ai" -> AiSettingsScreen(model, onward("accounts"))
                    section == "preferences" -> PreferencesScreen(model, onward("accounts"))
                    section == "outbox" -> Outbox(model) { go("mailboxes") }
                    model.formatted != null -> {
                        val document = checkNotNull(model.formatted)
                        val mail = model.reader?.second
                        FormattedMail(document, model::closeFormatted) {
                            if (mail != null && (mail.blockedImages || document.allowsImages)) {
                                if (!document.allowsImages) {
                                    TextButton(onClick = { model.showFormatted(showImages = true) }, enabled = !model.busy) {
                                        MeadowAction(MeadowGlyph.EYE, "Show images")
                                    }
                                }
                                if (mail.from.isNotBlank()) {
                                    TextButton(onClick = { model.rememberImages(!mail.imagesAllowed) }, enabled = !model.busy) {
                                        Text(if (mail.imagesAllowed) "Stop always showing" else "Always for this sender")
                                    }
                                }
                            }
                        }
                    }
                    tools != null && model.reader == null ->
                        // Mail's place, for a message that was just asked for: it is still on its way.
                        MailTools(model, tools, back = { go("mailboxes") }, openMail = { section = "mail" })
                    model.accounts.isEmpty() -> Column(Modifier.verticalScroll(rememberScrollState())) {
                        MeadowHeading("MailMind", model.preferences.theme, welcome = true)
                        Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                            Text("Connect a mailbox to read, search and send mail.")
                            Button(onClick = { go("accounts") }) { MeadowAction(MeadowGlyph.MAIL, "Add account") }
                            TextButton(onClick = tryDemo) { MeadowAction(MeadowGlyph.EYE, "Try demo") }
                        }
                    }
                    else -> BoxWithConstraints(Modifier.fillMaxSize()) {
                        // By its copy: what was under way with one message, a panel or a picker, goes as another opens.
                        val opened = model.reader
                        if (maxWidth >= 720.dp && opened != null) {
                            Row(Modifier.fillMaxSize()) {
                                Column(Modifier.weight(1f).fillMaxHeight()) {
                                    Inbox(model) { go(it) }
                                }
                                Column(Modifier.weight(1.25f).fillMaxHeight()) {
                                    key(opened.first.asCopy()) { Reader(model, opened.first, opened.second) }
                                }
                            }
                        } else if (opened != null) {
                            key(opened.first.asCopy()) { Reader(model, opened.first, opened.second) }
                        } else {
                            Inbox(model) { go(it) }
                        }
                    }
                }
            }
        }
    }
}

private enum class MailDestination(val route: String, val label: String, val glyph: MeadowGlyph) {
    MAIL("mail", "Mail", MeadowGlyph.MAIL),
    MAILBOXES("mailboxes", "Mailboxes", MeadowGlyph.FOLDER),
    ACCOUNTS("accounts", "Accounts", MeadowGlyph.ACCOUNTS),
}

@Composable
private fun MailNavigation(section: String, visible: Boolean, navigate: (String) -> Unit, content: @Composable () -> Unit) {
    Column(Modifier.fillMaxSize()) {
        Column(Modifier.weight(1f)) { content() }
        if (visible) NavigationBar(windowInsets = WindowInsets(0)) {
            for (destination in MailDestination.entries) NavigationBarItem(
                selected = section == destination.route, onClick = { navigate(destination.route) },
                icon = { MeadowIcon(destination.glyph) }, label = { Text(destination.label) },
            )
        }
    }
}

@Composable
private fun Inbox(model: MailModel, navigate: (String) -> Unit) {
    var assistant by rememberSaveable { mutableStateOf(false) }
    var recent by rememberSaveable(model.folderAccount) { mutableStateOf(arrayListOf<String>()) }
    var profile by rememberSaveable { mutableStateOf(false) }
    if (assistant) AssistantPanel(model, { assistant = false }, navigate)
    if (profile) ProfilePanel(model, { profile = false }, navigate)
    var search by rememberSaveable(model.query) { mutableStateOf(model.query) }
    var selecting by remember(model.list.of) { mutableStateOf(false) }
    // Each row as it was when it was chosen: the list lets go of those scrolled far away.
    var selected by remember(model.list.of) { mutableStateOf(mapOf<MessageCopy, MessageRow>()) }
    var bulkTools by remember { mutableStateOf(false) }
    var bulkMoveAccount by remember { mutableStateOf<String?>(null) }
    var suggest by remember { mutableStateOf(false) }
    var viewQueryToSave by rememberSaveable { mutableStateOf<String?>(null) }
    fun clearSelection() {
        selecting = false
        selected = emptyMap()
    }
    fun toggle(row: MessageRow) {
        val copy = row.asCopy()
        selected = if (copy in selected) selected - copy else selected + (copy to row)
    }
    BackHandler(enabled = selecting) { clearSelection() }
    val scroll = TopAppBarDefaults.enterAlwaysScrollBehavior()
    var searching by rememberSaveable(model.query) { mutableStateOf(model.query.isNotBlank()) }
    BackHandler(enabled = searching && !selecting) {
        searching = false
        search = ""
        if (model.query.isNotBlank()) model.navigate(account = model.folderAccount)
    }
    Column(Modifier.fillMaxSize().nestedScroll(scroll.nestedScrollConnection)) {
        val focus = LocalFocusManager.current
        val submitSearch = {
            focus.clearFocus()
            val term = search.trim()
            if (term.isNotEmpty()) recent = ArrayList((listOf(term) + recent).distinct().take(6))
            model.navigate(account = model.folderAccount, search = search.trim())
        }
        if (!searching || selecting) TopAppBar(
            title = {
                if (selecting) Text("${selected.size} selected") else Surface(
                    modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(50),
                    color = MaterialTheme.colorScheme.surfaceContainerHigh,
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        TextButton(onClick = { searching = true }, modifier = Modifier.weight(1f)) {
                            MeadowAction(MeadowGlyph.SEARCH, "Search mail")
                        }
                        IconButton(onClick = { assistant = true }, modifier = Modifier.semantics { contentDescription = "Ask MailMind" }) {
                            MeadowIcon(MeadowGlyph.SPARK)
                        }
                    }
                }
            },
            navigationIcon = {
                if (selecting) IconButton(onClick = ::clearSelection, modifier = Modifier.semantics { contentDescription = "Exit selection" }) {
                    MeadowIcon(MeadowGlyph.CLOSE)
                }
            },
            windowInsets = WindowInsets(0), scrollBehavior = if (selecting) null else scroll,
            actions = {
                if (selecting) FilledTonalButton(onClick = { bulkTools = true }, enabled = selected.isNotEmpty()) {
                    MeadowAction(MeadowGlyph.SETTINGS, "Actions")
                } else IconButton(onClick = { profile = true }, modifier = Modifier.semantics { contentDescription = "Switch account" }) {
                    SenderSeal(model.folderAccount ?: "MailMind", unread = false)
                }
                var menuOpen by remember { mutableStateOf(false) }
                Box {
                    IconButton(onClick = { menuOpen = true }, modifier = Modifier.semantics { contentDescription = "Inbox actions" }) {
                        MeadowIcon(MeadowGlyph.MORE)
                    }
                    DropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
                        DropdownMenuItem(text = { Text("MailMind AI") }, leadingIcon = { MeadowIcon(MeadowGlyph.SPARK) }, onClick = { menuOpen = false; assistant = true })
                        DropdownMenuItem(text = { Text("Refresh") }, leadingIcon = { MeadowIcon(MeadowGlyph.REFRESH) },
                            enabled = !model.busy, onClick = { menuOpen = false; model.reload(refresh = true) })
                        DropdownMenuItem(text = { Text(if (selecting) "Exit selection" else "Select") },
                            leadingIcon = { MeadowIcon(MeadowGlyph.CHECK) }, enabled = model.list.total > 0,
                            onClick = { menuOpen = false; if (selecting) clearSelection() else selecting = true })
                        DropdownMenuItem(text = { Text("Suggestions") }, leadingIcon = { MeadowIcon(MeadowGlyph.SEARCH) },
                            enabled = search.isNotBlank() && !model.busy,
                            onClick = { menuOpen = false; model.suggestSearch(search.trim()) { suggest = true } })
                        model.undoable?.let { offer ->
                            DropdownMenuItem(text = { Text("Undo: ${offer.did}") },
                                leadingIcon = { MeadowIcon(MeadowGlyph.REPLY) },
                                onClick = { menuOpen = false; model.undo() })
                        }
                    }
                }
            }
        )
        AnimatedVisibility(searching) {
            Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp)) {
                val requester = remember { FocusRequester() }
                OutlinedTextField(search, { search = it }, Modifier.fillMaxWidth().focusRequester(requester),
                    placeholder = { Text("Search mail") }, singleLine = true,
                    leadingIcon = { IconButton(onClick = submitSearch,
                        modifier = Modifier.semantics { contentDescription = "Submit search" }) { MeadowIcon(MeadowGlyph.SEARCH) } },
                    trailingIcon = { IconButton(onClick = {
                        searching = false
                        search = ""
                        focus.clearFocus()
                        if (model.query.isNotBlank()) model.navigate(account = model.folderAccount)
                    }, modifier = Modifier.semantics { contentDescription = "Close search" }) { MeadowIcon(MeadowGlyph.CLOSE) } },
                    shape = RoundedCornerShape(24.dp), keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                    keyboardActions = KeyboardActions(onSearch = { submitSearch() }))
                ContactPermission {
                    ContactMatches(search.trim(), it) { address -> search = "from:$address"; submitSearch() }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    for ((label, token) in listOf("Unread" to "is:unread", "Starred" to "is:starred", "Files" to "has:attachment")) {
                        val tokens = search.split(' ').filter(String::isNotBlank)
                        FilterChip(selected = token in tokens, label = { Text(label) }, onClick = {
                            search = (if (token in tokens) tokens - token else tokens + token).joinToString(" ")
                            submitSearch()
                        })
                    }
                }
                if (search.isBlank()) for (term in recent) TextButton(onClick = { search = term; submitSearch() }) {
                    MeadowAction(MeadowGlyph.CLOCK, term)
                }
                LaunchedEffect(Unit) { requester.requestFocus() }
            }
        }
        if (model.query.isNotBlank()) {
            TextButton(
                onClick = { viewQueryToSave = model.query },
                modifier = Modifier.padding(horizontal = 12.dp),
                enabled = !model.busy,
            ) { MeadowAction(MeadowGlyph.DOCUMENT, "Save search as view") }
        }
        val tabs = listOf(null, AttentionPlace.REPLY_LATER, AttentionPlace.SNOOZED)
        val activeTab = if (model.folder == null) tabs.indexOf(model.place) else -1
        if (!selecting && model.query.isBlank() && activeTab >= 0) {
            PrimaryTabRow(selectedTabIndex = activeTab) {
                listOf("Inbox", "Reply Later", "Snoozed").forEachIndexed { index, label ->
                    Tab(selected = index == activeTab,
                        onClick = { model.navigate(account = model.folderAccount, nextPlace = tabs[index]) },
                        text = { Text(label, maxLines = 1) })
                }
            }
        }
        // A list with no mail to show says why in its place (`emptyWords`).
        if (model.list.total > 0) Feedback(model.list.problem, error = true)
        androidx.compose.material3.pulltorefresh.PullToRefreshBox(
            isRefreshing = model.busy || model.list.opening,
            onRefresh = { if (!model.busy) model.reload(refresh = true) },
            modifier = Modifier.weight(1f).fillMaxWidth(),
        ) {
            val mine = model.accounts.map { mailboxWithoutTag(it.email) }.toSet()
            val verticalPadding = when (model.preferences.density) {
                "compact" -> 6.dp
                "cozy" -> 10.dp
                else -> 13.dp
            }
            MessageList(
                model.list,
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 2.dp, bottom = 88.dp),
                empty = {
                    if (!model.list.opening) MeadowEmpty(model.preferences.theme, MeadowGlyph.INBOX, emptyWords(model))
                },
                placeholder = { Box(Modifier.padding(bottom = 6.dp)) { MailboxCardPlaceholder() } },
            ) { row ->
                val checked = row.asCopy() in selected
                val rowAction = if (selecting) {
                    Modifier.toggleable(checked, role = Role.Checkbox) { toggle(row) }
                } else {
                    Modifier.combinedClickable(onLongClickLabel = "Select message",
                        onLongClick = { selecting = true; toggle(row) },
                        onClick = { model.read(row, draft = model.folderRole == "drafts") })
                }
                Box(Modifier.padding(bottom = 6.dp)) {
                    ArchiveGesture(enabled = !selecting && model.folderRole != "archive",
                        archive = { model.file(listOf(row), FilingVerb.ARCHIVE) }) {
                        MailboxMessageCard(
                            row, row.who(mine), saysWhy = model.list.of.saysWhy, selecting = selecting, checked = checked,
                            verticalPadding = verticalPadding, modifier = rowAction,
                        )
                    }
                }
            }
            if (!selecting && model.accounts.any { !it.disabled }) {
                // Told only as it changes: the bar's fraction moves each frame of a scroll, and would draw every card again.
                val wide by remember(scroll) { derivedStateOf { scroll.state.collapsedFraction < .5f } }
                ExtendedFloatingActionButton(
                    expanded = wide,
                    onClick = { model.compose() },
                    modifier = Modifier.align(Alignment.BottomEnd).padding(16.dp).semantics { contentDescription = "Compose" },
                    icon = { MeadowIcon(MeadowGlyph.PEN) }, text = { Text("Compose") },
                )
            }
        }

    }
    viewQueryToSave?.let { query ->
        SaveViewDialog(query, model.busy, close = { viewQueryToSave = null }) { name ->
            model.createView(name, query) { viewQueryToSave = null }
        }
    }
    if (suggest) Picker("Search suggestions", { suggest = false }) {
        if (model.suggestionsForSearch.isEmpty()) Text("No suggestions")
        for (item in model.suggestionsForSearch) {
            TextButton(onClick = {
                search = item.string("value")
                suggest = false
                if (item.optBoolean("complete")) model.navigate(search = search)
            }) { Text(item.string("label")) }
            if (item.string("detail").isNotBlank()) Text(item.string("detail"), style = MaterialTheme.typography.bodySmall)
        }
    }
    if (bulkTools) Picker("${selected.size} messages", { bulkTools = false }) {
        for (verb in FilingVerb.entries) {
            TextButton(onClick = {
                bulkTools = false
                model.file(selected.values.toList(), verb)
                clearSelection()
            }) { MeadowAction(verb.glyph, verb.title) }
        }
        val account = selected.values.map { it.account }.distinct().singleOrNull()
        if (account != null) {
            TextButton(onClick = {
                bulkTools = false
                model.loadFolders(account) { bulkMoveAccount = account }
            }, enabled = !model.busy) { MeadowAction(MeadowGlyph.FOLDER, "Move to folder") }
        }
    }
    if (bulkMoveAccount != null) Picker("Move selected messages", { bulkMoveAccount = null }) {
        for (folder in model.folders) {
            TextButton(onClick = {
                bulkMoveAccount = null
                model.move(selected.values.toList(), folder.name)
                clearSelection()
            }) { Text(folder.name) }
        }
    }
}

/** What stands in a list that shows no mail: why it could not be read, or that there is none. */
private fun emptyWords(model: MailModel): String = model.list.problem ?: when {
    model.list.sync == FolderSync.SYNCING -> "Reading this folder for the first time"
    model.list.sync == FolderSync.FAILED -> "This folder could not be read. Pull down to try again."
    model.query.isBlank() -> "No messages"
    else -> "No matching messages"
}

@Composable
private fun Mailboxes(model: MailModel, openMail: () -> Unit, outbox: () -> Unit, tools: (ToolSection) -> Unit) {
    var folderChoice by rememberSaveable { mutableStateOf<String?>(null) }
    var showingViews by rememberSaveable { mutableStateOf(false) }
    if (showingViews) SavedViewsDialog(
        model, close = { showingViews = false }, open = { view ->
            model.navigate(account = model.folderAccount, search = view.resolvedQuery())
            openMail()
        },
    )
    Dashboard("Mailboxes", first = {
        GroupLabel("Mail")
        CommandGrid(listOf(
            MailCommand("Inbox", MeadowGlyph.INBOX) { model.navigate(); openMail() },
            MailCommand("Outbox", MeadowGlyph.SEND) { model.loadOutbox(); outbox() },
        ))
        DestinationRow("Saved views", MeadowGlyph.STAR) { model.loadSavedViews { showingViews = true } }
        GroupLabel("Follow up")
        CommandGrid(AttentionPlace.entries.map { place ->
            val glyph = when (place) {
                AttentionPlace.SNOOZED -> MeadowGlyph.CLOCK
                AttentionPlace.MUTED -> MeadowGlyph.BLOCK
                AttentionPlace.WAITING -> MeadowGlyph.MAIL
                AttentionPlace.REPLY_LATER -> MeadowGlyph.REPLY
            }
            MailCommand(place.title, glyph) { model.navigate(nextPlace = place); openMail() }
        })
    }, second = {
        GroupLabel("Tools")
        for (tool in ToolSection.entries) {
            DestinationRow(tool.title, tool.glyph) {
                when (tool) {
                    ToolSection.BRIEF -> model.loadBrief()
                    ToolSection.REVIEW -> model.loadReview()
                    ToolSection.DOCUMENTS -> model.loadDocuments()
                    ToolSection.TASKS -> model.loadTasks()
                    ToolSection.RULES -> model.loadRules()
                    ToolSection.SCREENER -> model.loadScreener()
                }
                tools(tool)
            }
        }
        GroupLabel("Folders by account")
        for (account in model.accounts.filterNot { it.disabled }) {
            DestinationRow(account.label(), MeadowGlyph.FOLDER) {
                model.loadFolders(account.email) { folderChoice = account.email }
            }
        }
    })
    folderChoice?.let { account ->
        Picker("Folders", dismiss = { folderChoice = null }) {
            for (folder in model.folders) {
                TextButton(onClick = { model.navigate(folder.name, account, role = folder.role); openMail() }) {
                    Text(folder.name)
                }
            }
        }
    }
}

@Composable
private fun Accounts(
    model: MailModel,
    add: () -> Unit,
    openAccount: (MailAccount) -> Unit,
    aiSettings: () -> Unit,
    preferences: () -> Unit,
) {
    Dashboard("Accounts", first = {
        GroupLabel("Mail accounts")
        for (account in model.accounts) {
            AccountIdentity(account, model.preferences.theme) { openAccount(account) }
        }
        FilledTonalButton(onClick = add, modifier = Modifier.padding(vertical = 8.dp)) {
            MeadowAction(MeadowGlyph.ACCOUNTS, "Add account")
        }
    }, second = {
        GroupLabel("Settings")
        DestinationRow("Preferences", MeadowGlyph.SETTINGS, click = preferences)
        DestinationRow("AI settings", MeadowGlyph.DOCUMENT, click = aiSettings)
    })
}
@Composable
private fun ConnectAccount(model: MailModel, back: () -> Unit, connected: () -> Unit, tryDemo: () -> Unit) {
    var input by remember { mutableStateOf(AccountInput()) }
    var provider by remember { mutableStateOf<ProviderPreset?>(null) }
    Header("Connect account", back)
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.TopCenter) {
        Column(Modifier.widthIn(max = 620.dp).fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp)) {
            GroupLabel("Mail provider")
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for ((kind, name) in listOf("gmail" to "Gmail", "imap" to "Other IMAP", "gentlemail" to "GentleMail")) {
                    FilterChip(selected = input.kind == kind, label = { Text(name) },
                        leadingIcon = if (input.kind == kind) ({ MeadowIcon(MeadowGlyph.CHECK) }) else null,
                        onClick = {
                            if (input.kind != kind) {
                                input = AccountInput(email = input.email, kind = kind)
                                provider = null
                            }
                        })
                }
            }
            MailField(input.email, {
                input = input.copy(email = it)
                provider = null
            }, "Email address", KeyboardType.Email)
            if (input.kind != "gentlemail") {
                val email = input.email.trim()
                val domain = email.substringAfterLast('@', "")
                TextButton(
                    onClick = {
                        model.detectProvider(email) { found ->
                            if (input.email.trim() == email && input.kind != "gentlemail") {
                                if (found.isProton) input = input.copy(password = "")
                                provider = found
                            }
                        }
                    },
                    enabled = !model.busy && email.substringBefore('@').isNotBlank() && '.' in domain && domain.none(Char::isWhitespace),
                ) { MeadowAction(MeadowGlyph.SEARCH, "Find provider settings") }
                provider?.let { found ->
                    if (found.name.isBlank()) {
                        Text("No provider settings found. Enter your IMAP and SMTP servers.")
                        if (input.kind != "imap") {
                            TextButton(onClick = { input = input.copy(kind = "imap", trash = null) }) { MeadowAction(MeadowGlyph.SETTINGS, "Enter server settings") }
                        }
                    } else {
                        Text(if (found.sure) found.name else "Suggested provider: ${found.name}", style = MaterialTheme.typography.titleSmall)
                        if (found.note.isNotBlank()) Text(found.note, style = MaterialTheme.typography.bodySmall)
                        found.settings?.takeUnless { found.isProton }?.let { settings ->
                            TextButton(onClick = {
                                input = settings.copy(email = input.email)
                                provider = null
                            }) {
                                Text("Use ${found.name} settings")
                            }
                        }
                    }
                }
            }
            if (provider?.isProton != true) {
                OutlinedTextField(
                    input.password, { input = input.copy(password = it) }, Modifier.fillMaxWidth().padding(vertical = 4.dp),
                    label = {
                        Text(when (input.kind) {
                            "gmail" -> "Google app password"
                            "gentlemail" -> "Mailbox API key"
                            else -> "Password"
                        })
                    },
                    singleLine = true, visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                )
                if (input.kind == "gentlemail") {
                    MailField(input.host, { input = input.copy(host = it) }, "GentleMail hostname")
                }
                if (input.kind == "imap") {
                    MailField(input.host, { input = input.copy(host = it, trash = null) }, "IMAP server")
                    MailField(input.imapPort, { input = input.copy(imapPort = it) }, "IMAP port", KeyboardType.Number)
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Checkbox(input.startTls, { input = input.copy(startTls = it) })
                        Text("Use IMAP STARTTLS")
                    }
                    MailField(input.smtpHost, { input = input.copy(smtpHost = it) }, "SMTP server")
                    MailField(input.smtpPort, { input = input.copy(smtpPort = it) }, "SMTP port", KeyboardType.Number)
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Checkbox(input.smtpStartTls, { input = input.copy(smtpStartTls = it) })
                        Text("Use SMTP STARTTLS")
                    }
                }
                val canSubmit = !model.busy && input.email.isNotBlank() && input.password.isNotBlank() &&
                    (input.kind == "gmail" || input.host.isNotBlank())
                Row(Modifier.padding(vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    TextButton(onClick = { model.testAccount(input) }, enabled = canSubmit) { MeadowAction(MeadowGlyph.REFRESH, "Test connection") }
                    Button(onClick = { model.addAccount(input, connected) }, enabled = canSubmit) { MeadowAction(MeadowGlyph.CHECK, "Add account") }
                }
            }
            if (model.accounts.isEmpty()) TextButton(onClick = tryDemo) { MeadowAction(MeadowGlyph.EYE, "Try demo") }
        }
    }
}

@Composable
private fun Reader(model: MailModel, row: MessageRow, mail: OpenMail) {
    LaunchedEffect(row.asCopy()) {
        delay(1500)
        model.prepareReply(row.asCopy())
    }
    var actions by remember { mutableStateOf(false) }
    var snoozing by remember { mutableStateOf(false) }
    var addingTask by remember { mutableStateOf(false) }
    var showSuggestions by remember { mutableStateOf(false) }
    var showThread by remember { mutableStateOf(false) }
    var find by remember { mutableStateOf(false) }
    var term by rememberSaveable { mutableStateOf("") }
    var taskTitle by rememberSaveable { mutableStateOf("") }
    var taskDue by rememberSaveable { mutableStateOf("") }
    var move by remember { mutableStateOf(false) }
    var attachment by remember { mutableStateOf<Attachment?>(null) }
    var eventFile by remember { mutableStateOf<org.json.JSONObject?>(null) }
    val saveEvent = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("text/calendar")) { uri: Uri? ->
        val file = eventFile
        if (uri != null && file != null) model.saveEventFile(file, uri)
        eventFile = null
    }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { uri: Uri? ->
        val part = attachment
        if (uri != null && part != null) model.saveAttachment(row.asCopy(), part, uri)
        attachment = null
    }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp)) {
        TopAppBar(title = {}, windowInsets = WindowInsets(0), navigationIcon = {
            IconButton(onClick = model::closeReader, modifier = Modifier.semantics { contentDescription = "Back" }) { MeadowIcon(MeadowGlyph.BACK) }
        }, actions = {
            IconToggleButton(checked = row.flagged, onCheckedChange = { model.star(row) },
                modifier = Modifier.semantics { contentDescription = "Favorite" }) {
                MeadowIcon(MeadowGlyph.STAR, filled = row.flagged)
            }
            IconButton(onClick = { model.file(listOf(row), FilingVerb.ARCHIVE) },
                modifier = Modifier.semantics { contentDescription = "Archive" }) { MeadowIcon(MeadowGlyph.ARCHIVE) }
            IconButton(onClick = { actions = true }, modifier = Modifier.semantics { contentDescription = "Message actions" }) { MeadowIcon(MeadowGlyph.MORE) }
        })
        Text(row.title, style = MaterialTheme.typography.headlineMedium, fontFamily = FontFamily.Serif)
        Surface(
            modifier = Modifier.fillMaxWidth().padding(vertical = 12.dp),
            shape = RoundedCornerShape(24.dp),
            color = MaterialTheme.colorScheme.surfaceContainer,
            border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
        ) {
            Row(Modifier.padding(16.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                SenderSeal(row.sender, unread = false)
                Column(verticalArrangement = Arrangement.spacedBy(3.dp)) {
                    Text(row.sender, style = MaterialTheme.typography.titleMedium)
                    Text(mail.from, style = MaterialTheme.typography.bodyMedium)
                    if (mail.to.isNotBlank()) Text("To ${mail.to}", style = MaterialTheme.typography.bodySmall)
                    if (mail.cc.isNotBlank()) Text("Cc ${mail.cc}", style = MaterialTheme.typography.bodySmall)
                    if (mail.date.isNotBlank()) Text(mail.date, style = MaterialTheme.typography.labelMedium)
                }
            }
        }
        Row {
            if (row.thread.isNotBlank()) {
                TextButton(onClick = { model.loadThread(row) { showThread = true } }, enabled = !model.busy) {
                    MeadowAction(MeadowGlyph.REPLY, "Conversation")
                }
            }
            TextButton(onClick = { find = !find }) { MeadowAction(MeadowGlyph.SEARCH, "Find in message") }
        }
        if (mail.hasHtml) {
            TextButton(onClick = model::showFormatted, enabled = !model.busy) { MeadowAction(MeadowGlyph.EYE, "View formatted message") }
        }
        mail.invite?.let { invite ->
            HorizontalDivider()
            Text(invite.string("summary"), style = MaterialTheme.typography.titleMedium)
            Text(invite.string("when"))
            val location = invite.string("location")
            if (location.isNotBlank()) Text(location)
            if (invite.string("method").equals("REQUEST", ignoreCase = true)) {
                Row {
                    for ((label, decision) in listOf("Accept" to "accept", "Maybe" to "tentative", "Decline" to "decline")) {
                        TextButton(onClick = { model.rsvp(row.asCopy(), decision) }, enabled = !model.busy) { Text(label) }
                    }
                }
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            TextButton(onClick = { model.summarize(row.asCopy()) }, enabled = !model.busy) { MeadowAction(MeadowGlyph.SPARK, "Summarize") }
            TextButton(onClick = { model.extract(row.asCopy()) { showSuggestions = true } }, enabled = !model.busy) {
                MeadowAction(MeadowGlyph.CHECK, "Dates and tasks")
            }
        }
        model.summary?.let { summary ->
            HorizontalDivider()
            Text("Summary", style = MaterialTheme.typography.titleMedium)
            Text(summary)
        }
        HorizontalDivider()
        if (find) MailField(term, { term = it }, "Find text")
        val body = mail.text.ifBlank {
            if (mail.hasHtml) "Open the formatted message to read it." else "This message has no text."
        }
        val fill = MaterialTheme.colorScheme.tertiaryContainer
        val ink = MaterialTheme.colorScheme.onTertiaryContainer
        val highlighted = remember(body, term, find, fill, ink) {
            buildAnnotatedString {
                append(body)
                if (find && term.isNotBlank()) {
                    var offset = body.indexOf(term, ignoreCase = true)
                    while (offset >= 0) {
                        val end = offset + term.length
                        addStyle(SpanStyle(color = ink, background = fill), offset, end)
                        offset = body.indexOf(term, end, ignoreCase = true)
                    }
                }
            }
        }
        val measure = when (model.preferences.readWidth) {
            "narrow" -> 460.dp
            "wide" -> 850.dp
            else -> 620.dp
        }
        val font = when (model.preferences.readFont) {
            "mono" -> FontFamily.Monospace
            "serif" -> FontFamily.Serif
            else -> FontFamily.SansSerif
        }
        val size = when (model.preferences.readSize) {
            "s" -> 14.sp
            "l" -> 19.sp
            "xl" -> 23.sp
            else -> 16.sp
        }
        val document = model.inlineDocument
        if (document != null && !find) FormattedMail(document, model::closeReader, inline = true) else Text(highlighted, Modifier.widthIn(max = measure).padding(vertical = 16.dp), fontFamily = font, fontSize = size)
        for (part in mail.attachments) {
            Column {
                Text(part.filename)
                Row {
                    if (part.canPreview) {
                        TextButton(onClick = { model.previewAttachment(row.asCopy(), part) }, enabled = !model.busy) { MeadowAction(MeadowGlyph.EYE, "Preview attachment") }
                    }
                    TextButton(onClick = { attachment = part; save.launch(part.filename) }, enabled = !model.busy) {
                        Text("Save attachment")
                    }
                }
            }
        }
        Row(Modifier.fillMaxWidth().padding(vertical = 12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FilledTonalButton(onClick = { model.compose("reply") }, enabled = !model.busy, modifier = Modifier.weight(1f)) { MeadowAction(MeadowGlyph.REPLY, "Reply") }
            FilledTonalButton(onClick = { model.compose("forward") }, enabled = !model.busy, modifier = Modifier.weight(1f)) { MeadowAction(MeadowGlyph.SEND, "Forward") }
        }
    }
    if (actions) {
        val snoozed = model.place == AttentionPlace.SNOOZED
        val muted = model.place == AttentionPlace.MUTED
        val later = model.place == AttentionPlace.REPLY_LATER
        // `asks` something of the core that waits for what is under way: it can't be asked meanwhile.
        fun command(label: String, icon: MeadowGlyph, asks: Boolean = false, run: () -> Unit) =
            MailCommand(label, icon, enabled = !asks || !model.busy) { actions = false; run() }
        MessageActionPanel(row.title, { actions = false }) {
            GroupLabel("Respond")
            CommandGrid(listOf(
                command("Reply", MeadowGlyph.REPLY) { model.compose("reply") },
                command("Reply all", MeadowGlyph.REPLY) { model.compose("replyall") },
                command("Forward", MeadowGlyph.SEND) { model.compose("forward") },
            ), compact = true)
            val organize = listOf(
                command(if (row.unread) "Mark read" else "Mark unread", MeadowGlyph.MAIL) {
                    model.markRead(row, row.unread)
                },
                command(if (row.flagged) "Unstar" else "Star", MeadowGlyph.STAR) { model.star(row) },
                command("Move to folder", MeadowGlyph.FOLDER, asks = true) { model.loadFolders(row.account) { move = true } },
            ) + FilingVerb.entries.map { command(it.title, it.glyph) { model.file(listOf(row), it) } }
            val followUp = listOf(
                command(if (snoozed) "Unsnooze" else "Snooze", MeadowGlyph.CLOCK, asks = !snoozed) {
                    if (snoozed) model.unsnooze(row)
                    else model.loadSnoozePresets { snoozing = true }
                },
                command(if (muted) "Unmute" else "Mute", MeadowGlyph.BLOCK) {
                    if (muted) model.unmute(row) else model.mute(row)
                },
                command(if (later) "Remove from Reply Later" else "Reply later", MeadowGlyph.REPLY) {
                    model.replyLater(row, on = !later)
                },
                command("Save task", MeadowGlyph.CHECK) { addingTask = true },
                command("Summarize", MeadowGlyph.DOCUMENT, asks = true) { model.summarize(row.asCopy()) },
                command("Find dates and tasks", MeadowGlyph.SEARCH, asks = true) {
                    model.extract(row.asCopy()) { showSuggestions = true }
                },
            )
            ActionPages(organize, followUp)
        }
    }
    if (snoozing) Picker("Snooze until", { snoozing = false }) {
        for ((preset, until) in model.snoozePresets) {
            val title = preset.name.lowercase().replace('_', ' ').replaceFirstChar { it.uppercase() }
            val wake = DateTimeFormatter.ofLocalizedDateTime(FormatStyle.MEDIUM, FormatStyle.SHORT)
                .format(Instant.ofEpochSecond(until).atZone(ZoneId.systemDefault()))
            TextButton(onClick = { snoozing = false; model.snooze(row, preset) }) {
                Column {
                    Text(title)
                    Text(wake, style = MaterialTheme.typography.bodySmall)
                }
            }
        }
    }
    if (showThread) Picker("Conversation", { showThread = false }) {
        for (message in model.thread) {
            val label = message.string("subject").ifBlank { "(No subject)" }
            TextButton(onClick = {
                showThread = false
                model.readSource(message.put("account", row.account))
            }) { Text(label) }
            Text(message.string("from_name").ifBlank { message.string("from_addr") }, style = MaterialTheme.typography.bodySmall)
        }
    }
    if (showSuggestions) Picker("Dates and tasks", { showSuggestions = false }) {
        val tasks = model.suggestions?.objects("tasks").orEmpty()
        val events = model.suggestions?.objects("events").orEmpty()
        if (tasks.isEmpty() && events.isEmpty()) Text("No dates or tasks found.")
        for (task in tasks) {
            TextButton(onClick = {
                taskTitle = task.string("title")
                taskDue = task.string("due")
                showSuggestions = false
                addingTask = true
            }) { Text(task.string("title")) }
        }
        for (event in events) {
            Text(event.string("title"), style = MaterialTheme.typography.titleMedium)
            Text(event.string("start"))
            TextButton(onClick = {
                model.makeEventFile(row.asCopy(), event) {
                    eventFile = it
                    saveEvent.launch(it.string("filename").ifBlank { "event.ics" })
                }
            }, enabled = !model.busy) { MeadowAction(MeadowGlyph.DOCUMENT, "Save calendar file") }
        }
    }
    if (addingTask) AlertDialog(
        onDismissRequest = { addingTask = false },
        title = { Text("Save task from message") },
        text = {
            Column {
                MailField(taskTitle, { taskTitle = it }, "Task")
                MailField(taskDue, { taskDue = it }, "Due date (YYYY-MM-DD)")
            }
        },
        confirmButton = {
            TextButton(enabled = taskTitle.isNotBlank() && !model.busy, onClick = {
                model.addTask(row.asCopy(), taskTitle.trim(), taskDue.trim())
                addingTask = false
            }) { MeadowAction(MeadowGlyph.CHECK, "Save") }
        },
        dismissButton = { TextButton(onClick = { addingTask = false }) { MeadowAction(MeadowGlyph.CLOSE, "Cancel") } },
    )
    if (move) Picker("Move to folder", { move = false }) {
        for (folder in model.folders.filter { it.name != row.folder }) {
            TextButton(onClick = { move = false; model.move(listOf(row), folder.name) }) { Text(folder.name) }
        }
    }
}

@Composable
private fun Composer(model: MailModel, draft: Composition) {
    var close by remember { mutableStateOf(false) }
    var choosing by remember { mutableStateOf(false) }
    var scheduling by remember { mutableStateOf(false) }
    var schedulingProblem by remember { mutableStateOf<String?>(null) }
    var sendReview by remember { mutableStateOf<SendReview?>(null) }
    fun requestSend(at: Long? = null) {
        val review = checkSend(draft, model.accounts.map { it.email }, at)
        if (review == null) model.deliver(draft = false, scheduledAt = at)
        else sendReview = review
    }
    val context = LocalContext.current
    var chooseRewrite by remember { mutableStateOf(false) }
    var chooseSnippet by remember { mutableStateOf(false) }
    var makeSnippet by remember { mutableStateOf(false) }
    var snippetTrigger by rememberSaveable { mutableStateOf("") }
    var snippetText by rememberSaveable { mutableStateOf("") }
    var rewritten by remember { mutableStateOf<String?>(null) }
    var preview by remember { mutableStateOf<FormattedDocument?>(null) }
    val shownPreview = preview
    BackHandler(enabled = shownPreview != null) { preview = null }
    if (shownPreview != null) {
        FormattedMail(shownPreview, { preview = null })
        return
    }
    val filePicker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri: Uri? ->
        if (uri != null) model.attach(uri)
    }
    BackHandler { if (!model.busy) close = true }
    Column(Modifier.fillMaxSize()) {

        val title = when (draft.mode) {
            "reply", "replyall" -> "Reply"
            "forward" -> "Forward"
            else -> "New message"
        }
        TopAppBar(
            title = { Text(title) },
            navigationIcon = { IconButton(onClick = { close = true }, modifier = Modifier.semantics { contentDescription = "Back" }) { MeadowIcon(MeadowGlyph.BACK) } },
            actions = {
                IconButton(onClick = { filePicker.launch(arrayOf("*/*")) }, enabled = !model.busy,
                    modifier = Modifier.semantics { contentDescription = "Attach file" }) { MeadowIcon(MeadowGlyph.CLIP) }
                Button(onClick = { requestSend() }, enabled = !model.busy) { MeadowAction(MeadowGlyph.SEND, "Send") } },
            windowInsets = androidx.compose.foundation.layout.WindowInsets(0),
        )
        Column(Modifier.verticalScroll(rememberScrollState()).padding(horizontal = 16.dp)) {
            TextButton(onClick = { choosing = true }, enabled = !model.busy) { MeadowAction(MeadowGlyph.ACCOUNTS, "From ${draft.account}") }
            ContactPermission { contacts ->
                RecipientField("To", draft.to, contacts) { model.changeComposition(draft.copy(to = it)) }
                var showCopies by rememberSaveable(draft.idempotencyKey) {
                    mutableStateOf(draft.cc.isNotBlank() || draft.bcc.isNotBlank())
                }
                if (!showCopies) TextButton(onClick = { showCopies = true }) { MeadowAction(MeadowGlyph.ACCOUNTS, "Add Cc or Bcc") }
                androidx.compose.animation.AnimatedVisibility(visible = showCopies) {
                    Column {
                        RecipientField("Cc", draft.cc, contacts) { model.changeComposition(draft.copy(cc = it)) }
                        RecipientField("Bcc", draft.bcc, contacts) { model.changeComposition(draft.copy(bcc = it)) }
                    }
                }
            }
            TextField(colors = draftFieldColors(), textStyle = MaterialTheme.typography.headlineSmall, value = draft.subject, onValueChange = { model.changeComposition(draft.copy(subject = it)) }, modifier = Modifier.fillMaxWidth(), placeholder = { Text("Subject", style = MaterialTheme.typography.headlineSmall) }, singleLine = true)
            HorizontalDivider()
            TextField(
                draft.text, { model.changeComposition(draft.copy(text = it)) }, Modifier.fillMaxWidth().padding(vertical = 4.dp),
                colors = draftFieldColors(), placeholder = { Text("Write your message") }, minLines = 8, enabled = !model.busy,
            )
            for ((index, file) in draft.files.withIndex()) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(file.string("filename"), Modifier.weight(1f))
                    TextButton(onClick = {
                        model.changeComposition(draft.copy(files = draft.files.filterIndexed { position, _ -> position != index }))
                    }, enabled = !model.busy) { MeadowAction(MeadowGlyph.TRASH, "Remove") }
                }
            }
            var writingTools by rememberSaveable { mutableStateOf(false) }
            TextButton(onClick = { chooseRewrite = true }, enabled = draft.text.isNotBlank() && !model.busy) { MeadowAction(MeadowGlyph.SPARK, "Rewrite draft") }
            TextButton(onClick = { writingTools = !writingTools }) { MeadowAction(MeadowGlyph.MORE, "Writing tools") }
            AnimatedVisibility(writingTools) { Column {
            FlowRow {
                TextButton(onClick = { scheduling = true }, enabled = !model.busy) { MeadowAction(MeadowGlyph.CLOCK, "Send later") }
                TextButton(onClick = { chooseRewrite = true }, enabled = !model.busy && draft.text.isNotBlank()) {
                    MeadowAction(MeadowGlyph.PEN, "Rewrite")
                }
            }
            FlowRow {
                TextButton(onClick = { model.composePreview { preview = it } }, enabled = !model.busy) { MeadowAction(MeadowGlyph.EYE, "Preview") }
                TextButton(onClick = { model.loadSnippets { chooseSnippet = true } }, enabled = !model.busy) { MeadowAction(MeadowGlyph.DOCUMENT, "Snippets") }
                if (draft.mode == "reply" || draft.mode == "replyall") {
                    TextButton(onClick = { model.draftReply { rewritten = it } }, enabled = !model.busy) { MeadowAction(MeadowGlyph.PEN, "Draft with AI") }
                }
            }
            } }
            Row(Modifier.padding(vertical = 12.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                TextButton(onClick = { model.deliver(draft = true) }, enabled = !model.busy) { MeadowAction(MeadowGlyph.PEN, "Save draft") }
            }
        }
    }
    if (choosing) Picker("From", { choosing = false }) {
        for (account in model.accounts.filterNot { it.disabled }) {
            TextButton(onClick = {
                choosing = false
                model.changeComposition(draft.copy(account = account.email))
            }) { MeadowAction(MeadowGlyph.ACCOUNTS, account.label()) }
        }
    }
    if (chooseSnippet) Picker("Snippets", { chooseSnippet = false }) {
        if (model.snippets.isEmpty()) Text("No saved snippets")
        for (snippet in model.snippets) {
            val trigger = snippet.string("trigger")
            Row(verticalAlignment = Alignment.CenterVertically) {
                TextButton(onClick = {
                    val text = draft.text
                    val addition = snippet.string("text")
                    model.changeComposition(draft.copy(text = if (text.isBlank()) addition else "$text\n\n$addition"))
                    chooseSnippet = false
                }, modifier = Modifier.weight(1f), enabled = !model.busy) { Text(trigger) }
                TextButton(onClick = { model.deleteSnippet(trigger) }, enabled = !model.busy) { MeadowAction(MeadowGlyph.TRASH, "Remove") }
            }
        }
        TextButton(onClick = {
            snippetTrigger = ""
            snippetText = ""
            chooseSnippet = false
            makeSnippet = true
        }) { MeadowAction(MeadowGlyph.PEN, "New snippet") }
    }
    if (makeSnippet) AlertDialog(
        onDismissRequest = { makeSnippet = false },
        title = { MeadowAction(MeadowGlyph.PEN, "New snippet") },
        text = {
            Column {
                MailField(snippetTrigger, { snippetTrigger = it }, "Trigger")
                OutlinedTextField(snippetText, { snippetText = it }, label = { Text("Text") }, minLines = 3)
            }
        },
        confirmButton = {
            TextButton(onClick = {
                model.saveSnippet(snippetTrigger.trim(), snippetText)
                makeSnippet = false
            }, enabled = !model.busy && snippetTrigger.isNotBlank() && snippetText.isNotBlank()) { MeadowAction(MeadowGlyph.DOCUMENT, "Save snippet") }
        },
        dismissButton = { TextButton(onClick = { makeSnippet = false }) { MeadowAction(MeadowGlyph.CLOSE, "Cancel") } },
    )
    if (chooseRewrite) Picker("Rewrite message", { chooseRewrite = false }) {
        for ((operation, label) in listOf(
            "shorten" to "Shorten", "elaborate" to "Expand", "formal" to "More formal",
            "friendly" to "More friendly", "fix" to "Fix grammar",
        )) {
            TextButton(onClick = {
                chooseRewrite = false
                model.rewrite(operation) { rewritten = it }
            }) { Text(label) }
        }
    }
    rewritten?.let { proposed ->
        AlertDialog(
            onDismissRequest = { rewritten = null },
            title = { Text("Review rewrite") },
            text = { Text(proposed, Modifier.verticalScroll(rememberScrollState())) },
            confirmButton = {
                TextButton(onClick = {
                    model.changeComposition(draft.copy(text = proposed))
                    rewritten = null
                }) { MeadowAction(MeadowGlyph.PEN, "Use rewrite") }
            },
            dismissButton = { TextButton(onClick = { rewritten = null }) { Text("Keep original") } },
        )
    }
    if (scheduling) Picker("Send later", { scheduling = false }) {
        Text("Keep MailMind open for delivery.")
        for ((label, seconds) in listOf("In one hour" to 3_600, "In 24 hours" to 86_400)) {
            TextButton(onClick = {
                scheduling = false
                requestSend(Instant.now().epochSecond + seconds)
            }) { Text(label) }
        }
        TextButton(onClick = {
            scheduling = false
            val today = LocalDate.now()
            val now = LocalTime.now()
            DatePickerDialog(context, { _, year, month, day ->
                val date = LocalDate.of(year, month + 1, day)
                TimePickerDialog(context, { _, hour, minute ->
                    val delivery = date.atTime(hour, minute).atZone(ZoneId.systemDefault()).toEpochSecond()
                    if (delivery <= Instant.now().epochSecond) {
                        schedulingProblem = "Choose a time in the future."
                    } else {
                        requestSend(delivery)
                    }
                }, now.hour, now.minute, DateFormat.is24HourFormat(context)).show()
            }, today.year, today.monthValue - 1, today.dayOfMonth).apply {
                datePicker.minDate = today.atStartOfDay(ZoneId.systemDefault()).toInstant().toEpochMilli()
            }.show()
        }) { MeadowAction(MeadowGlyph.CLOCK, "Choose date and time") }
    }
    schedulingProblem?.let { problem ->
        AlertDialog(
            onDismissRequest = { schedulingProblem = null },
            title = { Text("Send later") },
            text = { Text(problem) },
            confirmButton = { TextButton(onClick = { schedulingProblem = null; scheduling = true }) { MeadowAction(MeadowGlyph.CLOCK, "Choose again") } },
        )
    }
    sendReview?.let { review ->
        var armed by remember(review) { mutableStateOf(false) }
        LaunchedEffect(review) {
            delay(700)
            armed = true
        }
        AlertDialog(
            onDismissRequest = { sendReview = null },
            title = { Text("Review before sending") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    for (warning in review.warnings) Text(warning)
                }
            },
            confirmButton = {
                if (review.requiresEdit) TextButton(onClick = { sendReview = null }) { MeadowAction(MeadowGlyph.PEN, "Keep editing") }
                else TextButton(enabled = armed && !model.busy, onClick = {
                    sendReview = null
                    val at = review.scheduledAt
                    if (at != null && at <= Instant.now().epochSecond) {
                        schedulingProblem = "Choose a time in the future."
                    } else {
                        model.deliver(draft = false, scheduledAt = at)
                    }
                }) { Text(if (review.scheduledAt == null) "Send anyway" else "Schedule anyway") }
            },
            dismissButton = {
                if (!review.requiresEdit) TextButton(onClick = { sendReview = null }) { MeadowAction(MeadowGlyph.PEN, "Keep editing") }
            },
        )
    }
    if (close) AlertDialog(
        onDismissRequest = { close = false },
        title = { Text("Close composer?") },
        confirmButton = {
            // Not while the message is being sent, which would leave a draft of it.
            TextButton(onClick = { close = false; model.deliver(draft = true) }, enabled = !model.busy) {
                MeadowAction(MeadowGlyph.PEN, "Save draft")
            }
        },
        dismissButton = { TextButton(onClick = model::closeComposer) { MeadowAction(MeadowGlyph.TRASH, "Discard") } },
    )
}

@Composable
private fun Outbox(model: MailModel, back: () -> Unit) {
    Header("Outbox", back)
    TextButton(onClick = model::loadOutbox, enabled = !model.busy) { MeadowAction(MeadowGlyph.REFRESH, "Refresh outbox") }
    LazyColumn(Modifier.fillMaxSize()) {
        if (model.outbox.isEmpty() && model.pendingChanges.isEmpty() && !model.busy) item {
            MeadowEmpty(model.preferences.theme, MeadowGlyph.SEND, "Outbox is empty")
        }
        items(model.outbox) { item ->
            Column(Modifier.padding(16.dp)) {
                Text(item.string("subject").ifBlank { "(No subject)" }, style = MaterialTheme.typography.titleMedium)
                val state = item.string("state")
                Text(state.replaceFirstChar { it.uppercase() })
                if (state == "queued") {
                    TextButton(onClick = { model.sendNow(item.getLong("id")) }, enabled = !model.busy) { MeadowAction(MeadowGlyph.SEND, "Send now") }
                    TextButton(onClick = { model.cancelSend(item.getLong("id")) }, enabled = !model.busy) { MeadowAction(MeadowGlyph.BLOCK, "Cancel send") }
                } else if (state == "error" && !item.optBoolean("unsure")) {
                    TextButton(onClick = { model.retrySend(item.getLong("id")) }, enabled = !model.busy) { MeadowAction(MeadowGlyph.REFRESH, "Retry") }
                }
            }
            HorizontalDivider()
        }
        if (model.pendingChanges.isNotEmpty()) item {
            Text("Pending mail changes", Modifier.padding(16.dp), style = MaterialTheme.typography.titleMedium)
        }
        items(model.pendingChanges) { change ->
            val id = change.getLong("id")
            val state = change.string("state")
            Column(Modifier.padding(16.dp)) {
                Text(change.string("subject").ifBlank { change.string("folder") }, style = MaterialTheme.typography.titleMedium)
                Text("${change.string("op")} · $state")
                if (change.string("error").isNotBlank()) Text(change.string("error"))
                Row {
                    // One still waiting is asked again on its own.
                    if (state == "error") TextButton(onClick = { model.retryChange(id) }, enabled = !model.busy) {
                        MeadowAction(MeadowGlyph.REFRESH, "Retry change")
                    }
                    TextButton(onClick = { model.discardChange(id) }, enabled = !model.busy) { MeadowAction(MeadowGlyph.TRASH, "Discard change") }
                }
            }
            HorizontalDivider()
        }

    }
}

@Composable
internal fun Header(title: String, back: (() -> Unit)? = null) {
    TopAppBar(
        title = { Text(title, maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis) },
        navigationIcon = {
            if (back != null) IconButton(onClick = back, modifier = Modifier.semantics { contentDescription = "Back" }) {
                MeadowIcon(MeadowGlyph.BACK)
            }
        },
        windowInsets = androidx.compose.foundation.layout.WindowInsets(0),
    )
}

@Composable
internal fun Picker(title: String, dismiss: () -> Unit, contents: @Composable ColumnScope.() -> Unit) {
    ModalBottomSheet(onDismissRequest = dismiss, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 24.dp)) {
            Text(title, style = MaterialTheme.typography.headlineSmall)
            Column(Modifier.fillMaxWidth().weight(1f, fill = false).verticalScroll(rememberScrollState()), content = contents)
            TextButton(onClick = dismiss, modifier = Modifier.align(Alignment.End)) { MeadowAction(MeadowGlyph.CLOSE, "Close") }
        }
    }
}

@Composable
internal fun MailField(value: String, change: (String) -> Unit, label: String, keyboard: KeyboardType = KeyboardType.Text) {
    OutlinedTextField(
        value, change, Modifier.fillMaxWidth().padding(vertical = 4.dp), label = { Text(label) },
        shape = MaterialTheme.shapes.medium, singleLine = true, keyboardOptions = KeyboardOptions(keyboardType = keyboard),
    )
}

@Composable
private fun Feedback(words: String?, error: Boolean, dismiss: (() -> Unit)? = null) {
    if (words == null) return
    Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(
            words, Modifier.weight(1f),
            color = if (error) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface,
        )
        if (dismiss != null) TextButton(onClick = dismiss) { MeadowAction(MeadowGlyph.CLOSE, "Dismiss") }
    }
}

internal fun MailAccount.label(): String = if (alias.isBlank()) email else "$alias · $email"
