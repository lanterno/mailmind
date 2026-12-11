package app.mailmind.android

import android.app.Application
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.provider.OpenableColumns
import android.util.Base64
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import app.mailmind.core.CoreEvent
import app.mailmind.core.HostProblem
import java.util.UUID
import java.util.concurrent.Executors
import org.json.JSONObject

internal class MailModel(application: Application) : AndroidViewModel(application) {
    var ready by mutableStateOf(false)
        private set
    var busy by mutableStateOf(false)
        private set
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
    var query by mutableStateOf("")
        private set
    var page by mutableStateOf(MailPage(emptyList(), false))
        private set
    var reader by mutableStateOf<Pair<MailRow, OpenMail>?>(null)
        private set
    var formatted by mutableStateOf<FormattedDocument?>(null)
        private set
    var composition by mutableStateOf<Composition?>(null)
        private set
    var outbox by mutableStateOf<List<JSONObject>>(emptyList())
        private set
    var undoAvailable by mutableStateOf(false)
        private set

    var snoozePresets by mutableStateOf<List<JSONObject>>(emptyList())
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
    private val ui = Handler(Looper.getMainLooper())
    private var cleared = false
    private var client: MailClient? = null // worker thread only
    private var mailChanged = false
    private var outboxChanged = false
    private val refreshChanged = object : Runnable {
        override fun run() {
            if (cleared) return
            if (busy) {
                ui.postDelayed(this, 250)
                return
            }
            val refreshMail = mailChanged
            val refreshOutbox = outboxChanged
            mailChanged = false
            outboxChanged = false
            withMail({
                val fresh = if (refreshMail) page(query, folder, folderAccount, 0, grouped = preferences.conversations) else null
                val tray = if (refreshOutbox) outbox() to pending() else null
                fresh to tray
            }, background = true) { (fresh, tray) ->
                if (fresh != null) page = fresh
                if (tray != null) {
                    outbox = tray.first
                    pendingChanges = tray.second
                }
            }
        }
    }

    private fun changed(event: CoreEvent) {
        ui.post {
            if (cleared) return@post
            if (event.name == "new-mail" && !foreground && notifications.allowed(preferences)) {
                val data = runCatching { JSONObject(event.data) }.getOrNull()
                if (data != null) worker.execute {
                    val account = data.string("account")
                    val folder = data.string("folder").ifBlank { "INBOX" }
                    val uid = data.optLong("uid")
                    val row = if (account.isNotBlank() && uid > 0) {
                        runCatching { client?.notificationRow(account, folder, uid) }.getOrNull()
                    } else {
                        null
                    }
                    ui.post {
                        if (!cleared && !foreground && notifications.allowed(preferences)) notifications.deliver(data, row)
                    }
                }
            }
            when (event.name) {
                "outbox", "draft-ready" -> outboxChanged = true
                "new-mail", "sync-done", "flags-changed", "reconcile", "folder-synced",
                "commands-changed", "undo-done", "snooze-wake" -> mailChanged = true
                "resync" -> {
                    mailChanged = true
                    outboxChanged = true
                }
                else -> return@post
            }
            ui.removeCallbacks(refreshChanged)
            ui.postDelayed(refreshChanged, 250)
        }
    }

    init {
        reload()
    }

    fun reload(refresh: Boolean = false) = withMail({
        if (refresh) refresh()
        val accounts = accounts()
        val prefs = preferences()
        Triple(accounts, page(query, folder, folderAccount, 0, grouped = prefs.conversations), prefs)
    }) { (available, current, prefs) ->
        preferences = prefs
        ready = true
        accounts = available
        page = current
    }

    fun navigate(nextFolder: String? = null, account: String? = null, search: String = "", role: String? = null) {
        withMail({ page(search, nextFolder, account, 0, grouped = preferences.conversations) }) {
            query = search
            folder = nextFolder
            folderRole = role
            folderAccount = account
            reader = null
            page = it
        }
    }

    fun savePreferences(change: MailPreferences, after: () -> Unit) = withMail({
        savePreferences(change)
        val saved = preferences()
        saved to page(query, folder, folderAccount, 0, grouped = saved.conversations)
    }) { (saved, current) ->
        preferences = saved
        page = current
        notice = "Preferences saved."
        after()
    }

    fun setForeground(active: Boolean) {
        foreground = active
    }

    fun readNotification(target: NotificationTarget) = openReader {
        notificationRow(target.account, target.folder, target.uid)
    }

    var inlineDocument by mutableStateOf<FormattedDocument?>(null)
        private set

    private fun openReader(resolve: MailClient.() -> MailRow) = withMail({
        val row = resolve()
        val body = open(row.copy)
        val seen = try {
            source(row.copy, row.account).seen || mark(row.copy, true).let {
                it.optBoolean("ok") && it.string("msg") != "cancelled"
            }
        } catch (_: Exception) { false }
        val document = if (body.hasHtml) runCatching {
            FormattedDocument(formatted(row.copy, body.imagesAllowed), row.subject, body.imagesAllowed)
        }.getOrNull() else null
        Triple(row.copy(seen = seen), body, document)
    }) { (row, body, document) ->
        formatted = null
        inlineDocument = document
        summary = null
        reader = row to body
        page = page.copy(rows = page.rows.map { if (it.copy == row.copy) row else it })
        if (!row.seen) problem = "The message opened, but could not be marked as read."
    }

    fun more() {
        val offset = page.rows.size
        withMail({ page(query, folder, folderAccount, offset, grouped = preferences.conversations) }) { next ->
            page = next.copy(rows = (page.rows + next.rows).distinctBy(MailRow::copy))
        }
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
        notice = "Account added. Refresh Inbox to check for mail."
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
        notice = "Account settings saved."
        after()
    }

    fun deleteAccount(email: String, deleteMail: Boolean, after: () -> Unit) = withMail({
        deleteAccount(email, deleteMail)
        accounts() to page("", null, null, 0)
    }) { (available, current) ->
        accounts = available
        folderAccount = null
        folderRole = null
        folder = null
        query = ""
        page = current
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

    fun read(row: MailRow, draft: Boolean = false) {
        if (draft) {
            withMail({ resume(row.copy, UUID.randomUUID().toString()) }) { composition = it }
        } else {
            openReader { row }
        }
    }

    fun loadSnoozePresets(open: () -> Unit) = withMail({ snoozePresets() }) {
        snoozePresets = it
        open()
    }

    fun attention(row: MailRow, action: AttentionAction, preset: String? = null) =
        withMail({ attention(row.copy, action, preset); page(query, folder, folderAccount, 0, grouped = preferences.conversations) }) {
            closeReader()
            page = it
        }

    fun loadDocuments(query: String = "") = withMail({ documents(query) }) { documents = it }

    fun loadTasks() = withMail({ tasks() }) { tasks = it }

    fun addTask(copy: Copy, title: String, due: String) = withMail({ addTask(copy, title, due) }) {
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

    fun cleanUp(preview: JSONObject) = withMail({ cleanup(preview) }) {
        cleanupPreview = null
        notice = "Cleanup queued."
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

    fun restoreTidy(group: String) = withMail({ undoTidy(group); latestTidy() }) { tidy = it }

    fun loadReview(generate: Boolean = false) = withMail({ review(generate) }) { review = it }

    fun ask(question: String) = withMail({ ask(question) }) { answer = it }

    fun planMail(command: String) = withMail({ plan(command) }) { bulkPlan = it }

    fun clearPlan() {
        bulkPlan = null
    }

    fun confirmPlan() {
        val token = bulkPlan?.string("plan")?.takeIf { it.isNotBlank() } ?: return
        withMail({
            val result = confirmPlan(token)
            result to page(query, folder, folderAccount, 0, grouped = preferences.conversations)
        }) { (result, current) ->
            bulkPlan = null
            page = current
            undoAvailable = result.optBoolean("undoable")
            val done = result.optInt("count")
            val queued = result.optInt("queued")
            val failed = result.optInt("failed")
            notice = "Updated $done. Queued $queued. Failed $failed."
        }
    }

    fun summarize(copy: Copy) = withMail({ summarize(copy).string("tldr") }) { summary = it }

    fun prepareReply(copy: Copy) {
        if (preferences.prepareReplies && reader?.first?.copy == copy && !busy) withMail({ prepareReply(copy) }) {}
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

    fun extract(copy: Copy, finished: () -> Unit) = withMail({ extract(copy) }) {
        suggestions = it
        finished()
    }

    fun makeEventFile(copy: Copy, proposal: JSONObject, ready: (JSONObject) -> Unit) =
        withMail({ eventFile(copy, proposal) }, finished = ready)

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

    fun rsvp(copy: Copy, decision: String) = withMail({ rsvp(copy, decision) }) {
        notice = "RSVP queued in Outbox."
    }

    fun readSource(source: JSONObject) = openReader { source(Copy(source), source.string("account")) }

    fun loadThread(row: MailRow, after: () -> Unit) = withMail({ thread(row) }) {
        thread = it
        after()
    }

    fun closeReader() {
        inlineDocument = null
        formatted = null
        reader = null
    }

    fun showFormatted(showImages: Boolean? = null) {
        val (row, mail) = reader ?: return
        val allowed = showImages ?: mail.imagesAllowed
        withMail({ formatted(row.copy, allowed) }) {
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
        withMail({
            senderImages(mail.from, allowed)
            formatted(row.copy, allowed)
        }) {
            reader = row to mail.copy(imagesAllowed = allowed)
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
        val (row, _) = reader ?: return
        val draft = composition ?: return
        withMail({ draftReply(row.copy, draft.account) }, finished = ready)
    }

    fun closeFormatted() {
        formatted = null
    }

    fun previewAttachment(copy: Copy, attachment: Attachment) = withMail({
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
            attachmentPreview = attachment to it
        }
    }

    fun closeAttachmentPreview() {
        attachmentPreview = null
        previewBytes = null
    }

    fun saveAttachment(copy: Copy, attachment: Attachment, destination: Uri) = withMail({
        val content = attachment(copy, attachment)
        val resolver = getApplication<Application>().contentResolver
        resolver.openOutputStream(destination, "w")?.use { it.write(content) }
            ?: throw MailProblem("The selected destination could not be opened.")
    }) { notice = "Attachment saved." }

    fun markOrStar(row: MailRow, star: Boolean) = withMail({
        if (star) star(row.copy, !row.flagged) else mark(row.copy, !row.seen)
    }) {
        val updated = if (star) row.copy(flagged = !row.flagged) else row.copy(seen = !row.seen)
        reader = reader?.let { if (it.first.copy == row.copy) updated to it.second else it }
        page = page.copy(rows = page.rows.map { if (it.copy == row.copy) updated else it })
    }

    fun file(row: MailRow, action: Filing) = withMail({ file(row.copy, action) }) {
        filed(row)
    }

    fun fileCopies(copies: Set<Copy>, action: Filing, after: () -> Unit) =
        changeCopies({ fileCopies(copies, action) }, after)

    fun moveCopies(copies: Set<Copy>, folder: String, after: () -> Unit) =
        changeCopies({ moveCopies(copies, folder) }, after)

    private fun changeCopies(action: MailClient.() -> JSONObject, after: () -> Unit) = withMail({
        val result = action()
        result to page(query, folder, folderAccount, 0, grouped = preferences.conversations)
    }) { (result, updated) ->
        page = updated
        undoAvailable = result.optBoolean("undoable")
        val failed = result.optInt("failed")
        val queued = result.optInt("queued")
        notice = if (failed > 0) "Queued $queued changes. $failed could not be applied." else "Mail changes queued."
        after()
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

    fun move(row: MailRow, destination: String) = withMail({ move(row.copy, destination) }) {
        filed(row)
    }

    private fun filed(row: MailRow) {
        if (reader?.first?.copy == row.copy) closeReader()
        page = page.copy(rows = page.rows.filterNot { it.copy == row.copy })
        undoAvailable = true
    }

    fun undo() = withMail({ undo(); page(query, folder, folderAccount, 0, grouped = preferences.conversations) }) {
        page = it
        undoAvailable = false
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
        composition = Composition(
            UUID.randomUUID().toString(), account, mode, opened?.first?.copy?.key,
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
        }) { composition = message.copy(files = message.files + it) }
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
            composition = null
            notice = it
        }
    }

    fun loadOutbox() = withMail({ outbox() to pending() }) { (sends, changes) ->
        outbox = sends
        pendingChanges = changes
    }

    fun retryChange(id: Long) = withMail({ retryChange(id); pending() }) { pendingChanges = it }

    fun discardChange(id: Long) = withMail({ discardChange(id); pending() }) { pendingChanges = it }

    fun cancelSend(id: Long) = withMail({ cancelSend(id); outbox() }) { outbox = it }

    fun sendNow(id: Long) = withMail({ sendNow(id); outbox() }) { outbox = it }

    fun retrySend(id: Long) = withMail({ retrySend(id); outbox() }) { outbox = it }

    fun dismissFeedback() {
        problem = null
        notice = null
    }

    private fun <T> withMail(work: MailClient.() -> T, background: Boolean = false, finished: (T) -> Unit) {
        if (busy) return
        busy = true
        if (!background) dismissFeedback()
        worker.execute {
            try {
                val mail = client ?: MailClient.open(getApplication()).also {
                    client = it
                    it.listen(::changed)
                }
                val result = mail.work()
                ui.post {
                    if (!cleared) {
                        busy = false
                        finished(result)
                    }
                }
            } catch (failure: Exception) {
                val words = when (failure) {
                    is MailProblem -> failure.message
                    is HostProblem.NotOpened -> failure.why
                    else -> null
                } ?: "MailMind could not complete the request."
                ui.post {
                    if (!cleared) {
                        busy = false
                        problem = words
                    }
                }
            } catch (_: LinkageError) {
                ui.post {
                    if (!cleared) {
                        busy = false
                        problem = "The mail engine could not load."
                    }
                }
            }
        }
    }

    override fun onCleared() {
        cleared = true
        ui.removeCallbacks(refreshChanged)
        worker.execute { client?.close() }
        worker.shutdown()
    }
}
