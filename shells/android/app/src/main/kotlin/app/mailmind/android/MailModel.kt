package app.mailmind.android

import android.app.Application
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.provider.OpenableColumns
import android.util.Base64
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import app.mailmind.core.Command
import app.mailmind.core.CommandDone
import app.mailmind.core.CoreEvent
import app.mailmind.core.FilingVerb
import app.mailmind.core.HostProblem
import app.mailmind.core.MailFlag
import app.mailmind.core.MailList
import app.mailmind.core.MessageCopy
import app.mailmind.core.MessageRow
import app.mailmind.core.RowName
import app.mailmind.core.SnoozePreset
import app.mailmind.core.SnoozeWhen
import java.util.UUID
import java.util.concurrent.Executor
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import org.json.JSONObject

internal class MailModel(application: Application) : AndroidViewModel(application) {
    var ready by mutableStateOf(false)
        private set
    /** How many things asked of the core one at a time are still to be answered. */
    private var unanswered by mutableIntStateOf(0)
    val busy: Boolean
        get() = unanswered > 0
    var problem by mutableStateOf<String?>(null)
        private set
    var notice by mutableStateOf<String?>(null)
        private set
    var accounts by mutableStateOf<List<MailAccount>>(emptyList())
        private set
    var folders by mutableStateOf<List<MailFolder>>(emptyList())
        private set
    var folderAccount by mutableStateOf<String?>(null)
        private set
    var folder by mutableStateOf<String?>(null)
        private set
    var folderRole by mutableStateOf<String?>(null)
        private set
    var place by mutableStateOf<AttentionPlace?>(null)
        private set
    var query by mutableStateOf("")
        private set
    var reader by mutableStateOf<Pair<MessageRow, OpenMail>?>(null)
        private set
    var formatted by mutableStateOf<FormattedDocument?>(null)
        private set
    var composition by mutableStateOf<Composition?>(null)
        private set
    var outbox by mutableStateOf<List<JSONObject>>(emptyList())
        private set
    /** The last thing done that can be taken back, in words that name it. One done since that cannot be leaves it. */
    var undoable by mutableStateOf<Undoable?>(null)
        private set
    /** The undo groups with nothing left to take back, whichever app saw to it. */
    private val undone = HashSet<String>() // an answer still to come may name one

    var snoozePresets by mutableStateOf<List<SnoozeChoice>>(emptyList())
        private set
    var documents by mutableStateOf<List<JSONObject>>(emptyList())
        private set
    var tasks by mutableStateOf<List<JSONObject>>(emptyList())
        private set
    var garden by mutableStateOf<List<JSONObject>>(emptyList())
        private set
    var tidy by mutableStateOf<JSONObject?>(null)
        private set
    var brief by mutableStateOf<JSONObject?>(null)
        private set
    var review by mutableStateOf<JSONObject?>(null)
        private set
    var answer by mutableStateOf<JSONObject?>(null)
        private set
    var summary by mutableStateOf<String?>(null)
        private set

    var aiSettings by mutableStateOf<AiSettings?>(null)
        private set
    var suggestions by mutableStateOf<JSONObject?>(null)
        private set

    var rules by mutableStateOf<JSONObject?>(null)
        private set
    var screener by mutableStateOf<List<JSONObject>>(emptyList())
        private set
    var cleanupPreview by mutableStateOf<JSONObject?>(null)
        private set

    var upcoming by mutableStateOf<List<JSONObject>>(emptyList())
        private set

    var thread by mutableStateOf<List<JSONObject>>(emptyList())
        private set

    var preferences by mutableStateOf(MailPreferences())
        private set

    private val notifications = MailNotifications(application)
    private var foreground = true

    var bulkPlan by mutableStateOf<JSONObject?>(null)
        private set
    var pendingChanges by mutableStateOf<List<JSONObject>>(emptyList())
        private set

    var allowedImageSenders by mutableStateOf<List<String>>(emptyList())
        private set

    var attachmentPreview by mutableStateOf<Pair<Attachment, PreviewPage>?>(null)
        private set
    private var previewBytes: ByteArray? = null

    var suggestionsForSearch by mutableStateOf<List<JSONObject>>(emptyList())
        private set
    var savedViews by mutableStateOf<List<SavedView>>(emptyList())
        private set
    var snippets by mutableStateOf<List<JSONObject>>(emptyList())
        private set

    private val worker = Executors.newSingleThreadExecutor()
    // Changes to mail go one after another, as they were asked. Each is answered once the core has accepted it.
    private val changes = Executors.newSingleThreadExecutor()
    // What may wait on a mail server has a thread of its own, so that nothing waits for it: a message opened, an Undo.
    private val threads = Executors.newCachedThreadPool()
    private val ui = Handler(Looper.getMainLooper())
    private var cleared = false

    // Set on the worker by the first thing asked of it. Everything asked off the worker comes after that was answered.
    @Volatile
    private var client: MailClient? = null

    /** The list on the screen. */
    val list = MailListModel(
        { checkNotNull(client) }, reading = { reader?.first?.let(::named) }, onAnswer = ::followList,
    )

    private val readTray = Runnable { withMail({ outbox() to pending() }, background = true, finished = ::showTray) }

    private fun trayChanged() {
        ui.removeCallbacks(readTray)
        ui.postDelayed(readTray, 250)
    }

    private fun showTray(tray: Pair<List<JSONObject>, List<JSONObject>>) {
        outbox = tray.first
        pendingChanges = tray.second
    }

    /** What an event of the core's stream changes here. The list on the screen hears whatever may have changed it. */
    private fun heard(event: CoreEvent) {
        ui.post {
            if (cleared) return@post
            val data = runCatching { JSONObject(event.data) }.getOrDefault(JSONObject())
            when (event.name) {
                "new-mail" -> {
                    list.hear()
                    notifyOf(data)
                }
                "snooze-wake", "mute", "flags-changed", "followup", "undo-done", "summarized" -> list.hear()
                // An account that was removed has no lists of its own to hear anything.
                "reconcile" -> if (!data.optBoolean("removed") || data.string("account") != folderAccount) list.hear()
                "folder-synced" -> list.synced(data.string("account"), data.string("folder"), data.optBoolean("ok"))
                // A first scan's mail is not new, so no new-mail tells of it: the sync that stored it does.
                "sync-done" -> if (data.optInt("kept") + data.optInt("junk") > 0) list.hear()
                "commands-changed" -> {
                    list.hear()
                    trayChanged()
                    data.optJSONObject("given_back")?.let { problem = givenBackWords(it) }
                }
                "undo-gone" -> {
                    undone += data.string("group")
                    offer(undoable)
                }
                "outbox", "draft-ready" -> trayChanged()
                "resync" -> {
                    list.hear()
                    trayChanged()
                }
            }
        }
    }

    private fun notifyOf(newMail: JSONObject) {
        if (foreground || !notifications.allowed(preferences)) return
        worker.execute {
            val account = newMail.string("account")
            val folder = newMail.string("folder").ifBlank { "INBOX" }
            val uid = newMail.optLong("uid")
            val row = if (account.isNotBlank() && uid > 0) {
                runCatching { client?.row(account, folder, uid) }.getOrNull()
            } else {
                null
            }
            ui.post {
                if (!cleared && !foreground && notifications.allowed(preferences)) notifications.deliver(newMail, row)
            }
        }
    }

    init {
        reload()
    }

    fun reload(refresh: Boolean = false) = withMail({
        if (refresh) refresh()
        accounts() to preferences()
    }) { (available, prefs) ->
        preferences = prefs
        ready = true
        accounts = available
        val wanted = listToShow()
        if (wanted == list.of) list.reopen() else list.open(wanted)
    }

    fun navigate(
        nextFolder: String? = null,
        account: String? = null,
        search: String = "",
        role: String? = null,
        nextPlace: AttentionPlace? = null,
    ) {
        dismissFeedback()
        query = search
        folder = nextFolder
        folderRole = role
        folderAccount = account
        place = nextPlace
        closeReader()
        list.open(listToShow())
    }

    private fun listToShow(): MailList {
        val account = folderAccount
        val place = place
        val grouped = preferences.conversations
        return when {
            query.isNotBlank() -> MailList.Search(query, account, thread = null, lane = false)
            place != null -> place.list(account)
            account == null -> MailList.Inboxes(grouped, only = null)
            else -> MailList.Folder(account, folder ?: "INBOX", grouped, only = null)
        }
    }

    fun savePreferences(change: MailPreferences, after: () -> Unit) = withMail({
        savePreferences(change)
        preferences()
    }) { saved ->
        preferences = saved
        val wanted = listToShow()
        if (wanted != list.of) list.open(wanted)
        notice = "Preferences saved."
        after()
    }

    fun setForeground(active: Boolean) {
        foreground = active
    }

    var inlineDocument by mutableStateOf<FormattedDocument?>(null)
        private set

    /** A message a person opened, by where it is. Each asking is its own, so that the last can be told apart. */
    private class Asked(val account: String, val folder: String, val uid: Long) {
        /** What went from the lists while it was on its way: one filed with its conversation is known by its row alone. */
        val gone = mutableSetOf<MessageCopy>()
        fun isOf(row: MessageRow) = row.account == account && row.folder == folder && row.uid == uid
    }

    private var coming by mutableStateOf<Asked?>(null)

    /** Whether a message a person opened is still on its way. */
    val fetching: Boolean
        get() = coming != null

    /**
     * Fetch a message a person opened, whatever else goes on: it neither waits for `busy` nor sets it. The last one
     * asked for is shown, unless it was filed while it was fetched, or the person went elsewhere.
     */
    private fun <T> fetch(asked: Asked, work: MailClient.() -> T, shown: (T) -> Unit) {
        coming = asked
        threads.execute {
            val answer = runCatching { checkNotNull(client).work() }
            ui.post {
                if (!cleared && coming === asked) {
                    coming = null
                    answer.onSuccess(shown).onFailure { problem = words(it) }
                }
            }
        }
    }

    fun read(row: MessageRow, draft: Boolean = false) {
        dismissFeedback()
        val asked = Asked(row.account, row.folder, row.uid)
        if (draft) {
            fetch(asked, { resume(row.asCopy(), UUID.randomUUID().toString()) }) { composition = it }
        } else {
            fetch(asked, { readable(row) }) { show(asked, it) }
        }
    }

    /** What the screen says stays: a notification may have waited for a message to be sent, and that is what it says. */
    fun readNotification(target: NotificationTarget) = readAt(target.account, target.folder, target.uid)

    fun readSource(source: JSONObject) {
        dismissFeedback()
        readAt(source.string("account"), source.string("folder"), source.optLong("uid"))
    }

    /** Open a message that a person did not come to from a list, whose row is still to be found. */
    private fun readAt(account: String, folder: String, uid: Long) {
        val asked = Asked(account, folder, uid)
        fetch(asked, { readable(row(account, folder, uid)) }) { show(asked, it) }
    }

    private fun MailClient.readable(row: MessageRow): Triple<MessageRow, OpenMail, FormattedDocument?> {
        val body = open(row.asCopy())
        val document = if (body.hasHtml) runCatching {
            FormattedDocument(formatted(row.asCopy(), body.imagesAllowed), row.title, body.imagesAllowed)
        }.getOrNull() else null
        return Triple(row, body, document)
    }

    private fun show(asked: Asked, opened: Triple<MessageRow, OpenMail, FormattedDocument?>) {
        val (row, body, document) = opened
        if (row.asCopy() in asked.gone) return
        closeAttachmentPreview()
        formatted = null
        inlineDocument = document
        summary = null
        reader = row to body
        // The one message that was read, whatever its row stands for. It is said once the reader has the row, which the
        // list then holds in its place. Nobody asked for the mark, so nothing is said where it is not made.
        if (row.unread) {
            val opened = RowName(row.asCopy(), conversation = null)
            mark(opened, MailFlag.SEEN, on = true, Command.Opened(listOf(opened))) {}
        }
    }

    /**
     * Once the list was answered, the reader's row reads as the list's own does, where it holds one for that message or
     * its whole conversation, which new mail makes another message's. What a conversation has left unread, and a mark
     * that its mail server refused later, only the list hears. A mark still in flight is ahead of the list.
     */
    private fun followList() {
        val (open, mail) = reader ?: return
        if (marking > 0) return
        val whole = named(open).conversation
        val now = list.rows.values.find {
            if (whole == null) named(it) == named(open) else named(it).conversation == whole && it.folder == open.folder
        } ?: return
        val follows = open.copy(unread = now.unread, flagged = now.flagged)
        if (follows != open) reader = follows to mail
    }

    fun loadFolders(account: String, after: () -> Unit) =
        withMail({ folders(account) }) { folders = it; after() }

    fun detectProvider(email: String, after: (ProviderPreset) -> Unit) =
        withMail({ providerPreset(email) }, finished = after)

    fun testAccount(input: AccountInput) = withMail({ test(input) }) { notice = "Connection successful." }

    fun addAccount(input: AccountInput, after: () -> Unit) = withMail({
        add(input)
        accounts()
    }) {
        accounts = it
        list.reopen() // only an opening says how the reading of its mail goes
        notice = "Account added."
        after()
    }

    fun testSavedAccount(account: MailAccount) = withMail({ testSavedAccount(account.email) }) {
        notice = "Connection successful."
    }

    fun editAccount(account: MailAccount, password: String, after: () -> Unit) = withMail({
        editAccount(account, password)
        accounts()
    }) {
        accounts = it
        list.reopen()
        notice = "Account settings saved."
        after()
    }

    fun deleteAccount(email: String, deleteMail: Boolean, after: () -> Unit) = withMail({
        deleteAccount(email, deleteMail)
        accounts()
    }) {
        accounts = it
        if (reader?.first?.account == email) closeReader()
        // Any other list hears that the account's mail has gone.
        if (folderAccount == email) navigate()
        notice = "Account removed."
        after()
    }

    fun createFolder(account: String, name: String) = withMail({
        createFolder(account, name)
        folders(account)
    }) {
        folders = it
        notice = "Folder created."
    }

    fun renameFolder(account: String, folder: String, name: String) = withMail({
        renameFolder(account, folder, name)
        folders(account)
    }) {
        folders = it
        notice = "Folder renamed."
    }

    fun deleteFolder(account: String, folder: String, confirm: Boolean) = withMail({
        deleteFolder(account, folder, confirm)
        folders(account)
    }) {
        folders = it
        notice = "Folder deleted."
    }

    fun loadSnoozePresets(open: () -> Unit) = withMail({ snoozePresets() }) {
        snoozePresets = it
        open()
    }

    fun snooze(row: MessageRow, preset: SnoozePreset) =
        takeOffList(listOf(row), "Snoozed", leaves = list.leavesOut?.snoozed == true) {
            Command.Snooze(it, SnoozeWhen.Preset(preset))
        }

    fun unsnooze(row: MessageRow) = takeOffList(listOf(row), "Unsnoozed") { Command.Unsnooze(it) }

    fun mute(row: MessageRow) =
        takeOffList(listOf(row), "Muted", leaves = list.leavesOut?.muted == true) { Command.Mute(it) }

    fun unmute(row: MessageRow) = takeOffList(listOf(row), "Unmuted") { Command.Unmute(it) }

    /** Put a row's conversation in Reply Later, which leaves it in the list it is in, or take it off there. */
    fun replyLater(row: MessageRow, on: Boolean) {
        if (!on) return takeOffList(listOf(row), "Removed") { Command.ReplyLater(on = false, rows = it) }
        dismissFeedback()
        clearReader()
        change(Command.ReplyLater(on = true, rows = listOf(named(row)))) { notice = "Saved to Reply Later." }
    }

    fun loadDocuments(query: String = "") = withMail({ documents(query) }) { documents = it }

    fun loadTasks() = withMail({ tasks() }) { tasks = it }

    fun addTask(copy: MessageCopy, title: String, due: String) = withMail({ addTask(copy, title, due) }) {
        notice = "Task saved."
    }

    fun setTaskDone(id: Long, done: Boolean) = withMail({ setTaskDone(id, done); tasks() }) { tasks = it }

    fun loadRules() = withMail({ rules() }) { rules = it }

    fun previewShelfLife(token: String, hours: Int, after: (JSONObject) -> Unit) =
        withMail({ previewShelfLife(token, hours) }, finished = after)

    fun changeRule(token: String, verdict: String, hours: Int? = null, after: () -> Unit = {}) = withMail({
        rule(token, verdict, hours)
        rules() to screener()
    }) { (updated, pending) ->
        rules = updated
        screener = pending
        if (verdict == "expire") notice = if (hours == 0) "Shelf life cleared." else "Shelf life saved."
        after()
    }

    fun saveFilter(query: String, read: Boolean, star: Boolean) = withMail({
        saveFilter(query, read, star)
        rules()
    }) { rules = it }

    fun removeFilter(id: String) = withMail({
        removeFilter(id)
        rules()
    }) { rules = it }

    fun loadScreener() = withMail({ screener() }) { screener = it }

    fun previewCleanup(sender: String) = withMail({ cleanupPreview(sender) }) { cleanupPreview = it }

    fun dismissCleanup() {
        cleanupPreview = null
    }

    fun cleanUp(preview: JSONObject) = withMail({ cleanup(preview) }) { result ->
        cleanupPreview = null
        val did = "Cleaned up ${preview.string("from_addr")}"
        undoable = Undoable(did, result.string("undo_group"))
        notice = "$did. ${result.optInt("swept")} moved to Trash."
    }

    fun loadBrief(generate: Boolean = false) = withMail({
        val desk = digestItems() to latestTidy()
        Triple(brief(generate), upcoming(), desk)
    }) { (loaded, events, desk) ->
        garden = desk.first
        tidy = desk.second
        brief = loaded
        upcoming = events
    }

    fun restoreTidy(group: String) = takeBack(Undoable("Cleanup", group)) {
        withMail({ latestTidy() }, background = true) { tidy = it }
    }

    fun loadReview(generate: Boolean = false) = withMail({ review(generate) }) { review = it }

    fun ask(question: String) = withMail({ ask(question) }) { answer = it }

    fun planMail(command: String) = withMail({ plan(command) }) { bulkPlan = it }

    fun clearPlan() {
        bulkPlan = null
    }

    fun confirmPlan() {
        val token = bulkPlan?.string("plan")?.takeIf { it.isNotBlank() } ?: return
        withMail({ confirmPlan(token) }) { result ->
            bulkPlan = null
            list.hear()
            val done = "${planDid(result.string("verb"))} ${result.optInt("count")}"
            val gone = result.optInt("gone")
            val group = result.string("undo_group")
            if (group.isNotBlank()) offer(Undoable(done, group), undoable)
            notice = if (gone > 0) "$done. $gone had moved." else "$done."
        }
    }

    fun summarize(copy: MessageCopy) = withOpen(copy, { summarize(copy).string("tldr") }) { summary = it }

    fun prepareReply(copy: MessageCopy) {
        if (preferences.prepareReplies && reader?.first?.asCopy() == copy) withMail({ prepareReply(copy) }, background = true) {}
    }

    fun providerModels(provider: String, ready: (List<String>) -> Unit) =
        withMail({ providerModels(provider) }, finished = ready)

    fun loadAiSettings() = withMail({ aiSettings() }) { aiSettings = it }

    fun saveAiSettings(settings: AiSettings, key: String, finished: () -> Unit) = withMail({
        saveAi(settings, key)
        aiSettings()
    }) {
        aiSettings = it
        preferences = preferences.copy(prepareReplies = it.enabled && "draft_ahead" in it.routines)
        notice = "AI settings saved."
        finished()
    }

    fun extract(copy: MessageCopy, finished: () -> Unit) = withOpen(copy, { extract(copy) }) {
        suggestions = it
        finished()
    }

    fun makeEventFile(copy: MessageCopy, proposal: JSONObject, ready: (JSONObject) -> Unit) =
        withOpen(copy, { eventFile(copy, proposal) }, finished = ready)

    fun saveEventFile(file: JSONObject, uri: Uri) = withMail({
        val resolver = getApplication<Application>().contentResolver
        resolver.openOutputStream(uri, "w")?.bufferedWriter(Charsets.UTF_8)?.use {
            it.write(file.getString("ics"))
        } ?: throw MailProblem("The selected destination could not be opened.")
    }) {
        notice = "Calendar file saved."
    }

    fun rewrite(operation: String, ready: (String) -> Unit) {
        val text = composition?.text ?: return
        withMail({ rewrite(text, operation) }, finished = ready)
    }

    fun rsvp(copy: MessageCopy, decision: String) = withMail({ rsvp(copy, decision) }) {
        notice = "RSVP queued in Outbox."
    }

    fun loadThread(row: MessageRow, after: () -> Unit) = withOpen(row.asCopy(), { thread(row) }) {
        thread = it
        after()
    }

    /** Show no message: neither the one open, nor one still on its way. */
    fun closeReader() {
        coming = null
        clearReader()
    }

    private fun clearReader() {
        inlineDocument = null
        formatted = null
        reader = null
    }

    fun showFormatted(showImages: Boolean? = null) {
        val (row, mail) = reader ?: return
        val allowed = showImages ?: mail.imagesAllowed
        withOpen(row.asCopy(), { formatted(row.asCopy(), allowed) }) {
            formatted = FormattedDocument(it, "Formatted message", allowed)
        }
    }

    fun loadImageSenders() = withMail({ allowedImageSenders() }) { allowedImageSenders = it }

    fun stopImagesFor(address: String) = withMail({
        senderImages(address, false)
        allowedImageSenders()
    }) { allowedImageSenders = it }

    fun rememberImages(allowed: Boolean) {
        val (row, mail) = reader ?: return
        if (mail.from.isBlank()) return
        withOpen(row.asCopy(), {
            senderImages(mail.from, allowed)
            formatted(row.asCopy(), allowed)
        }) {
            reader = reader?.copy(second = mail.copy(imagesAllowed = allowed))
            formatted = FormattedDocument(it, "Formatted message", allowed)
        }
    }

    fun composePreview(ready: (FormattedDocument) -> Unit) {
        val draft = composition ?: return
        withMail({ composePreview(draft.text) }) {
            ready(FormattedDocument(it, "Message preview", allowsImages = false))
        }
    }

    fun draftReply(ready: (String) -> Unit) {
        val draft = composition ?: return
        val answers = draft.originalKey ?: return
        withMail({ draftReply(answers, draft.account) }, finished = ready)
    }

    fun closeFormatted() {
        formatted = null
    }

    fun previewAttachment(copy: MessageCopy, attachment: Attachment) = withOpen(copy, {
        val content = attachment(copy, attachment)
        val page = makeAttachmentPreview(getApplication(), content, attachment.contentType, 0)
        content to page
    }) { (content, page) ->
        previewBytes = content
        attachmentPreview = attachment to page
    }

    fun previewPage(index: Int) {
        val (attachment, _) = attachmentPreview ?: return
        val content = previewBytes ?: return
        withMail({ makeAttachmentPreview(getApplication(), content, attachment.contentType, index) }) {
            // The preview may have been closed, or be of another attachment by now.
            if (previewBytes === content) attachmentPreview = attachment to it
        }
    }

    fun closeAttachmentPreview() {
        attachmentPreview = null
        previewBytes = null
    }

    fun saveAttachment(copy: MessageCopy, attachment: Attachment, destination: Uri) = withMail({
        val content = attachment(copy, attachment)
        val resolver = getApplication<Application>().contentResolver
        resolver.openOutputStream(destination, "w")?.use { it.write(content) }
            ?: throw MailProblem("The selected destination could not be opened.")
    }) { notice = "Attachment saved." }

    fun star(row: MessageRow) = markByHand(row, MailFlag.FLAGGED, !row.flagged)

    fun markRead(row: MessageRow, read: Boolean) = markByHand(row, MailFlag.SEEN, read)

    private fun markByHand(row: MessageRow, flag: MailFlag, on: Boolean) {
        dismissFeedback()
        mark(named(row), flag, on) { problem = words(it) }
    }

    /** The reader shows a mark at once, and takes it back where the core refuses it. The list shows the core's own. */
    private fun mark(
        name: RowName, flag: MailFlag, on: Boolean, asked: Command = Command.Flag(flag, on, listOf(name)),
        refused: (Throwable) -> Unit,
    ) {
        showMark(name, flag, on)
        marking += 1
        change(asked, refused = {
            marking -= 1
            showMark(name, flag, !on)
            refused(it)
        }) { marking -= 1 }
    }

    private var marking = 0 // marks the core has not answered for

    /** On a row that goes by that name: one message of a conversation says nothing of how the rest of it reads. */
    private fun showMark(name: RowName, flag: MailFlag, on: Boolean) {
        val (open, mail) = reader ?: return
        if (named(open) != name) return
        reader = when (flag) {
            MailFlag.FLAGGED -> open.copy(flagged = on)
            MailFlag.SEEN -> open.copy(unread = !on)
        } to mail
    }

    fun file(rows: List<MessageRow>, verb: FilingVerb) = takeOffList(rows, verb.did) { Command.File(verb, it) }

    fun move(rows: List<MessageRow>, folder: String) = takeOffList(rows, "Moved") { Command.Move(folder, it) }

    /**
     * A command that takes rows off the list they are in: one command, and so one Undo, however many they are. A list
     * that goes on holding them, as a search does what is muted, keeps them, and the reader stays.
     */
    private fun takeOffList(
        rows: List<MessageRow>, did: String, leaves: Boolean = true, command: (List<RowName>) -> Command,
    ) {
        dismissFeedback()
        val copies = rows.map { it.asCopy() }
        if (leaves) {
            if (reader?.first?.asCopy() in copies) clearReader()
            if (rows.any { coming?.isOf(it) == true }) coming = null
        }
        // From the tap on this is the last thing done, so what was done before is not offered until it is answered.
        val before = undoable
        undoable = null
        change(command(rows.map(::named)), leaving = if (leaves) copies else emptyList(), refused = {
            offer(undoable, before)
            problem = words(it)
        }) { done ->
            // A conversation's other messages went with its row, the one open or on its way perhaps among them.
            if (reader?.first?.asCopy() in done.filed) clearReader()
            coming?.gone?.addAll(done.filed)
            offer(done.undoable(did), undoable, before)
            // One message that left the list says enough by that.
            notice = done.words(did) ?: "$did.".takeUnless { leaves }
        }
    }

    private fun named(row: MessageRow) = row.named(grouped = preferences.conversations)

    /** Ask the core for a change to mail. The rows leaving go at once, and show again where the list still has them. */
    private fun change(
        command: Command,
        leaving: List<MessageCopy> = emptyList(),
        on: Executor = changes,
        refused: (Throwable) -> Unit = { problem = words(it) },
        done: (CommandDone) -> Unit,
    ) {
        list.leave(leaving)
        on.execute {
            val answer = runCatching { checkNotNull(client).run(command) }
            ui.post {
                if (!cleared) {
                    list.answered(leaving, took = answer.isSuccess)
                    answer.onSuccess(done).onFailure(refused)
                }
            }
        }
    }

    fun suggestSearch(query: String, after: () -> Unit) = withMail({ searchSuggestions(query) }) {
        suggestionsForSearch = it
        after()
    }

    fun loadSavedViews(after: () -> Unit) = withMail({ savedViews() }) {
        savedViews = it
        after()
    }

    fun createView(name: String, query: String, after: () -> Unit) = withMail({ createView(name, query) }) {
        notice = "View saved."
        after()
    }

    fun deleteView(view: SavedView, after: () -> Unit) = withMail({ deleteView(view.id) }) {
        savedViews = it
        after()
    }

    fun loadSnippets(after: () -> Unit) = withMail({ snippets() }) {
        snippets = it
        after()
    }

    fun saveSnippet(trigger: String, text: String) = withMail({
        saveSnippet(trigger, text)
        snippets()
    }) { snippets = it }

    fun deleteSnippet(trigger: String) = withMail({
        deleteSnippet(trigger)
        snippets()
    }) { snippets = it }

    /** The first of these that has something left to take back is what Undo offers. */
    private fun offer(vararg latestFirst: Undoable?) {
        undoable = latestFirst.firstOrNull { it != null && it.group !in undone }
    }

    /** Take back the last thing done that can be. */
    fun undo() {
        val offer = undoable ?: return
        undoable = null
        takeBack(offer)
    }

    /**
     * Take back what `offer` names, apart from other changes: its group says what goes back, whatever is done meanwhile.
     * What could not go back is offered again, as the core still keeps it, unless a later offer stands.
     */
    private fun takeBack(offer: Undoable, then: () -> Unit = {}) {
        dismissFeedback()
        change(Command.Undo(offer.group), on = threads, refused = {
            val nothingThere = it is MailProblem && it.status == 404
            val away = it is MailProblem && it.status == 502
            problem = when {
                nothingThere -> "There is nothing to undo."
                away -> "${offer.did} could not be undone.${offeredAgain(offer)}"
                else -> words(it).also { offeredAgain(offer) }
            }
            then()
        }) { done ->
            if (done.failed > 0u) {
                problem = "${offer.did}: ${done.failed} could not be restored.${offeredAgain(offer)}"
            } else {
                notice = "${offer.did} undone."
            }
            then()
        }
    }

    /** `offer` stands again, unless a later one does: what is said of that. */
    private fun offeredAgain(offer: Undoable): String {
        undoable = undoable ?: offer
        return if (undoable == offer) " Undo again to retry." else ""
    }

    fun compose(mode: String = "new") {
        val opened = reader.takeUnless { mode == "new" }
        val account = opened?.first?.account ?: folderAccount?.takeIf { id -> accounts.any { it.email == id && !it.disabled } } ?: accounts.firstOrNull { !it.disabled }?.email ?: return
        val reply = mode == "reply" || mode == "replyall"
        val subject = opened?.first?.subject.orEmpty()
        val mail = opened?.second
        val recipient = if (reply && mail != null) mailAddresses(mail.replyTo.ifBlank { mail.from }) else emptyList()
        val copied = if (mode == "replyall" && mail != null) {
            mailAddresses(mail.to) + mailAddresses(mail.cc)
        } else {
            emptyList()
        }
        coming = null // no message opens beneath the one being written
        composition = Composition(
            UUID.randomUUID().toString(), account, mode, opened?.first?.key,
            to = recipient.joinToString(", "),
            cc = copied.distinct().filter { it != account && it !in recipient }.joinToString(", "),
            subject = when {
                reply && !subject.startsWith("Re:", ignoreCase = true) -> "Re: $subject"
                mode == "forward" && !subject.startsWith("Fwd:", ignoreCase = true) -> "Fwd: $subject"
                else -> subject
            },
        )
    }

    fun composeLink(link: android.net.MailTo): Boolean {
        val account = accounts.firstOrNull { !it.disabled } ?: return false
        if (composition != null) return false
        coming = null
        composition = Composition(
            idempotencyKey = UUID.randomUUID().toString(),
            account = account.email,
            to = link.to.orEmpty(),
            cc = link.cc.orEmpty(),
            bcc = link.headers["bcc"].orEmpty(),
            subject = link.subject.orEmpty(),
            text = link.body.orEmpty(),
        )
        return true
    }

    fun changeComposition(value: Composition) {
        composition = value
    }

    fun closeComposer() {
        composition = null
    }

    fun attach(uri: Uri) {
        val message = composition ?: return
        withMail({
            val resolver = getApplication<Application>().contentResolver
            val name = resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
                if (it.moveToFirst()) it.getString(0) else null
            } ?: "Attachment"
            val type = resolver.getType(uri) ?: "application/octet-stream"
            val bytes = resolver.openInputStream(uri)?.use { input ->
                val buffer = java.io.ByteArrayOutputStream()
                val block = ByteArray(16_384)
                while (true) {
                    val count = input.read(block)
                    if (count < 0) break
                    if (buffer.size() + count > 10 * 1024 * 1024) {
                        throw MailProblem("Choose a file up to 10 MB.")
                    }
                    buffer.write(block, 0, count)
                }
                buffer.toByteArray()
            } ?: throw MailProblem("The selected file could not be opened.")
            JSONObject().put("filename", name).put("content_type", type)
                .put("b64", Base64.encodeToString(bytes, Base64.NO_WRAP))
        }) { file ->
            // What was written while the file was read stays; another message being written by now takes no file of it.
            composition = composition?.let { if (it.idempotencyKey == message.idempotencyKey) it.copy(files = it.files + file) else it }
        }
    }

    fun deliver(draft: Boolean, scheduledAt: Long? = null) {
        val message = composition ?: return
        withMail({
            if (draft) {
                if (save(message)) "Draft saved." else "The draft was empty."
            } else {
                send(message, scheduledAt)
                if (scheduledAt != null) "Message scheduled in Outbox." else "Message queued in Outbox."
            }
        }) {
            // Another message may be being written by now, and stays.
            if (composition?.idempotencyKey == message.idempotencyKey) composition = null
            notice = it
        }
    }

    fun loadOutbox() = withMail({ outbox() to pending() }, finished = ::showTray)

    fun retryChange(id: Long) = withMail({ run(Command.RetryChange(id)); pending() }) { pendingChanges = it }

    fun discardChange(id: Long) = withMail({ run(Command.DiscardChange(id)); pending() }) { pendingChanges = it }

    fun cancelSend(id: Long) = withMail({ cancelSend(id); outbox() }) { outbox = it }

    fun sendNow(id: Long) = withMail({ sendNow(id); outbox() }) { outbox = it }

    fun retrySend(id: Long) = withMail({ retrySend(id); outbox() }) { outbox = it }

    fun dismissFeedback() {
        problem = null
        notice = null
    }

    /** One thing a person asked at a time, or one read in the background, which they neither see nor wait for. */
    private fun <T> withMail(work: MailClient.() -> T, background: Boolean = false, finished: (T) -> Unit) {
        if (!background) {
            unanswered += 1
            dismissFeedback()
        }
        fun answer(shown: () -> Unit) = ui.post {
            if (!cleared) {
                if (!background) unanswered -= 1
                shown()
            }
        }
        worker.execute {
            try {
                val mail = client ?: MailClient.open(getApplication()).also {
                    client = it
                    it.listen(::heard)
                }
                val result = mail.work()
                answer { finished(result) }
            } catch (failure: Exception) {
                answer { problem = words(failure) }
            } catch (missing: LinkageError) {
                answer { problem = words(missing) }
            }
        }
    }

    /** Something asked of the message open, whose answer is for that one: another may have opened before it came. */
    private fun <T> withOpen(copy: MessageCopy, work: MailClient.() -> T, finished: (T) -> Unit) =
        withMail(work) { if (reader?.first?.asCopy() == copy) finished(it) }

    private fun words(failure: Throwable): String = when (failure) {
        is MailProblem -> failure.message
        is HostProblem.NotOpened -> failure.why
        is LinkageError -> "The mail engine could not load."
        else -> null
    } ?: "MailMind could not complete the request."

    override fun onCleared() {
        cleared = true
        ui.removeCallbacks(readTray)
        list.end()
        changes.shutdown()
        threads.shutdown()
        worker.execute {
            // What was asked last still reaches the core before it closes. One it is still answering keeps it open.
            changes.awaitTermination(10, TimeUnit.SECONDS)
            threads.awaitTermination(10, TimeUnit.SECONDS)
            client?.close()
        }
        worker.shutdown()
    }
}
