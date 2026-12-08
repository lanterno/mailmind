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
    var formatted by mutableStateOf<String?>(null)
        private set
    var composition by mutableStateOf<Composition?>(null)
        private set
    var outbox by mutableStateOf<List<JSONObject>>(emptyList())
        private set
    var undoAvailable by mutableStateOf(false)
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
                val fresh = if (refreshMail) page(query, folder, folderAccount, 0) else null
                val tray = if (refreshOutbox) outbox() else null
                fresh to tray
            }, background = true) { (fresh, tray) ->
                if (fresh != null) page = fresh
                if (tray != null) outbox = tray
            }
        }
    }

    private fun changed(topic: String) {
        ui.post {
            if (cleared) return@post
            when (topic) {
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
        accounts to page(query, folder, folderAccount, 0)
    }) { (available, current) ->
        ready = true
        accounts = available
        page = current
    }

    fun navigate(nextFolder: String? = null, account: String? = null, search: String = "", role: String? = null) {
        withMail({ page(search, nextFolder, account, 0) }) {
            query = search
            folder = nextFolder
            folderRole = role
            folderAccount = account
            reader = null
            page = it
        }
    }

    fun more() {
        val offset = page.rows.size
        withMail({ page(query, folder, folderAccount, offset) }) { next ->
            page = next.copy(rows = (page.rows + next.rows).distinctBy(MailRow::copy))
        }
    }

    fun loadFolders(account: String, after: () -> Unit) =
        withMail({ folders(account) }) { folders = it; after() }

    fun testAccount(input: AccountInput) = withMail({ test(input) }) { notice = "Connection successful." }

    fun addAccount(input: AccountInput, after: () -> Unit) = withMail({
        add(input)
        accounts()
    }) {
        accounts = it
        notice = "Account added. Refresh Inbox to check for mail."
        after()
    }

    fun read(row: MailRow, draft: Boolean = false) {
        if (draft) {
            withMail({ resume(row.copy, UUID.randomUUID().toString()) }) { composition = it }
        } else {
            withMail({ open(row.copy) }) {
                formatted = null
                reader = row to it
            }
        }
    }

    fun closeReader() {
        formatted = null
        reader = null
    }

    fun showFormatted() {
        val copy = reader?.first?.copy ?: return
        withMail({ formatted(copy) }) { formatted = it }
    }

    fun closeFormatted() {
        formatted = null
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
        reader = reader?.let { updated to it.second }
        page = page.copy(rows = page.rows.map { if (it.copy == row.copy) updated else it })
    }

    fun file(row: MailRow, action: Filing) = withMail({ file(row.copy, action) }) {
        filed(row)
    }

    fun move(row: MailRow, destination: String) = withMail({ move(row.copy, destination) }) {
        filed(row)
    }

    private fun filed(row: MailRow) {
        closeReader()
        page = page.copy(rows = page.rows.filterNot { it.copy == row.copy })
        undoAvailable = true
    }

    fun undo() = withMail({ undo(); page(query, folder, folderAccount, 0) }) {
        page = it
        undoAvailable = false
    }

    fun compose(mode: String = "new") {
        val opened = reader.takeUnless { mode == "new" }
        val account = opened?.first?.account ?: accounts.firstOrNull { !it.disabled }?.email ?: return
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

    fun loadOutbox() = withMail({ outbox() }) { outbox = it }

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
