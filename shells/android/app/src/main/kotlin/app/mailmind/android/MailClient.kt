package app.mailmind.android

import android.content.Context
import android.net.Uri
import android.text.util.Rfc822Tokenizer
import app.mailmind.core.CoreAnswer
import app.mailmind.core.CoreEvent
import app.mailmind.core.CoreHost
import app.mailmind.core.EventListener
import app.mailmind.core.EventSubscription
import java.io.File
import org.json.JSONArray
import org.json.JSONObject

internal data class Copy(val key: Long, val folder: String, val uid: Long) {
    constructor(item: JSONObject) : this(item.getLong("key"), item.getString("folder"), item.getLong("uid"))

    fun query(): Map<String, Any> = mapOf("key" to key, "folder" to folder, "uid" to uid)
    fun body(): JSONObject = JSONObject(query())
}

internal data class MailRow(
    val copy: Copy,
    val account: String,
    val sender: String,
    val subject: String,
    val snippet: String,
    val date: String,
    val seen: Boolean,
    val flagged: Boolean,
    val threadId: String,
) {
    constructor(row: JSONObject) : this(
        Copy(row),
        row.getString("account"),
        row.string("from_name").ifBlank { row.string("from_addr") },
        row.string("subject").ifBlank { "(No subject)" },
        row.string("snippet"), row.string("when"), row.getBoolean("seen"), row.getBoolean("flagged"),
        row.string("thread_id"),
    )
}

internal data class MailPage(val rows: List<MailRow>, val hasMore: Boolean)
internal data class MailFolder(val name: String, val role: String, val changeable: Boolean)
internal data class MailAccount(
    val email: String,
    val alias: String,
    val kind: String,
    val disabled: Boolean,
    val signature: String,
)
internal data class Attachment(val part: String, val filename: String, val contentType: String) {
    val canPreview: Boolean
        get() = contentType.equals("application/pdf", ignoreCase = true) || contentType.startsWith("image/", ignoreCase = true)
}
internal data class OpenMail(
    val text: String,
    val hasHtml: Boolean,
    val from: String,
    val replyTo: String,
    val to: String,
    val cc: String,
    val date: String,
    val attachments: List<Attachment>,
    val invite: JSONObject?,
    val imagesAllowed: Boolean,
    val blockedImages: Boolean,
)

internal data class AccountInput(
    val email: String = "",
    val password: String = "",
    val kind: String = "gmail",
    val host: String = "",
    val imapPort: String = "993",
    val smtpHost: String = "",
    val smtpPort: String = "587",
    val startTls: Boolean = false,
    val smtpStartTls: Boolean = true,
    val trash: String? = null,
) {
    fun body(): JSONObject {
        val fields = JSONObject()
            .put("email", email.trim())
            .put("type", kind)
            .put("credential", JSONObject().put("style", "keychain").put("value", password))
        if (kind == "gentlemail") fields.put("host", host.trim())
        if (kind == "imap") {
            val imap = imapPort.toIntOrNull()?.takeIf { it in 1..65535 }
            val smtp = smtpPort.toIntOrNull()?.takeIf { it in 1..65535 }
            if (imap == null || smtp == null) throw MailProblem("Enter valid IMAP and SMTP ports.")
            fields.put("host", host.trim()).put("port", imap).put("starttls", startTls)
                .put("smtp_host", smtpHost.trim()).put("smtp_port", smtp).put("smtp_starttls", smtpStartTls)
        }
        return fields
    }
}

internal data class ProviderPreset(
    val name: String,
    val note: String,
    val sure: Boolean,
    val settings: AccountInput?,
    val isProton: Boolean,
)

internal data class Composition(
    val idempotencyKey: String,
    val account: String,
    val mode: String = "new",
    val originalKey: Long? = null,
    val draftId: Long? = null,
    val version: Long? = null,
    val resume: JSONObject? = null,
    val files: List<JSONObject> = emptyList(),
    val to: String = "",
    val cc: String = "",
    val bcc: String = "",
    val subject: String = "",
    val text: String = "",
) {
    fun body(): JSONObject = JSONObject()
        .put("idempotency_key", idempotencyKey).put("account", account).put("mode", mode)
        .put("original_key", originalKey).put("draft_id", draftId)
        .put("subject", subject).put("text", text)
        .put("base_version", version).put("resume", resume).put("attachments", JSONArray(files))
        .put("to", recipients(to)).put("cc", recipients(cc)).put("bcc", recipients(bcc))

    private fun recipients(value: String): JSONArray = JSONArray(
        mailAddresses(value),
    )
}

internal class MailProblem(message: String) : Exception(message)

/** Uses the same in-process route handlers as Apple. All calls are blocking and belong off the UI thread. */
internal class MailClient private constructor(private val host: CoreHost) : AutoCloseable {
    private var subscription: EventSubscription? = null

    fun listen(onChange: (CoreEvent) -> Unit) {
        subscription = host.subscribe(object : EventListener {
            override fun onEvent(event: CoreEvent) = onChange(event)
            override fun onEnd() = Unit
        })
    }

    fun accounts(): List<MailAccount> = get("/api/accounts").objects("accounts").map {
        MailAccount(
            it.getString("email"), it.string("alias"), it.getString("type"),
            it.getBoolean("disabled"), it.string("signature"),
        )
    }

    fun folders(account: String): List<MailFolder> =
        get("/api/folders", mapOf("account" to account)).objects("folders").map {
            MailFolder(it.getString("name"), it.getString("role"), it.optBoolean("changeable"))
        }

    fun page(query: String, folder: String?, account: String?, offset: Int, grouped: Boolean = false): MailPage {
        val options = mutableMapOf<String, Any>("offset" to offset, "limit" to 60)
        if (account != null) options["account"] = account
        if (grouped && folder != "__snoozed__") options["group"] = "thread"
        val path = when {
            query.isNotBlank() -> "/api/search".also { options["q"] = query }
            folder == null && account == null -> "/api/inboxes"
            else -> "/api/messages".also { options["folder"] = folder ?: "INBOX" }
        }
        val payload = get(path, options)
        return MailPage(payload.objects("items").map(::MailRow), payload.optBoolean("has_more"))
    }

    fun open(copy: Copy): OpenMail {
        val mail = get("/api/message/body", copy.query())
        return OpenMail(
            mail.string("text"), mail.getBoolean("has_html"), mail.string("from_addr"),
            mail.string("reply_to"), mail.string("to"), mail.string("cc"), mail.string("date"),
            mail.objects("attachments").filter { it.optInt("is_inline") == 0 }.map {
                Attachment(
                    it.getString("part_id"), it.string("filename").ifBlank { "Attachment" }, it.string("content_type"),
                )
            },
            mail.optJSONObject("invite"),
            mail.optBoolean("images_allowed"),
            mail.optInt("blocked_images") > 0 || mail.optInt("blocked_css_urls") > 0,
        )
    }

    fun thread(row: MailRow) = get("/api/thread", mapOf("account" to row.account, "thread_id" to row.threadId))
        .objects("items")

    fun formatted(copy: Copy, images: Boolean): String =
        request("GET", "/api/message/body.html", copy.query() + ("images" to if (images) 1 else 0))
            .body.toString(Charsets.UTF_8)

    fun allowedImageSenders(): List<String> {
        val senders = get("/api/sender/images").getJSONArray("senders")
        return List(senders.length()) { senders.getString(it) }
    }

    fun senderImages(address: String, allowed: Boolean) {
        post("/api/sender/images", JSONObject().put("address", address).put("allow", allowed))
    }

    fun composePreview(text: String): String =
        post("/api/compose/preview", JSONObject().put("text", text)).getString("html")

    fun prepareReply(copy: Copy) = get("/api/ai/draft-ahead", copy.query())
    fun providerModels(provider: String): List<String> {
        val models = get("/api/ai/models", mapOf("provider" to provider)).getJSONArray("models")
        return List(models.length()) { models.getString(it) }
    }

    fun draftReply(copy: Copy, account: String): String =
        get("/api/ai/draft-ahead", copy.query() + ("peek" to 1)).string("body").ifBlank {
            post("/api/ai/draft-reply", copy.body().put("account", account)).getString("body")
        }

    fun attachment(copy: Copy, attachment: Attachment): ByteArray =
        request("GET", "/api/message/attachment", copy.query() + ("part_id" to attachment.part)).body

    fun test(input: AccountInput) {
        val answer = post("/api/accounts/test", JSONObject().put("draft", input.body()))
        if (!answer.optBoolean("connect")) {
            throw MailProblem(answer.string("says").ifBlank { "The connection test failed." })
        }
    }

    fun add(input: AccountInput) {
        post("/api/accounts/add", input.body())
    }

    fun testSavedAccount(email: String) {
        val reply = post("/api/accounts/test", JSONObject().put("email", email))
        if (!reply.optBoolean("connect")) {
            throw MailProblem(reply.string("says").ifBlank { "The connection test failed." })
        }
    }

    fun editAccount(account: MailAccount, password: String) {
        val fields = JSONObject().put("email", account.email).put("alias", account.alias.trim())
            .put("signature", account.signature).put("disabled", account.disabled)
        if (password.isNotBlank()) {
            fields.put("credential", JSONObject().put("style", "keychain").put("value", password))
        }
        post("/api/accounts/edit", fields)
    }

    fun deleteAccount(email: String, deleteMail: Boolean) {
        post("/api/accounts/delete", JSONObject().put("email", email).put("delete_mail", deleteMail))
    }

    fun createFolder(account: String, name: String) {
        post("/api/folders/create", JSONObject().put("account", account).put("name", name))
    }

    fun renameFolder(account: String, folder: String, name: String) {
        post("/api/folders/rename", JSONObject().put("account", account).put("folder", folder).put("name", name))
    }

    fun deleteFolder(account: String, folder: String, confirm: Boolean) {
        post("/api/folders/delete", JSONObject().put("account", account).put("folder", folder).put("confirm", confirm))
    }

    fun refresh() = post("/api/refresh", JSONObject())

    fun mark(copy: Copy, seen: Boolean) = post("/api/seen", copy.body().put("seen", seen))

    fun star(copy: Copy, on: Boolean) =
        post("/api/flag", copy.body().put("flag", "flagged").put("on", on))

    fun file(copy: Copy, action: Filing) = post(action.path, copy.body())

    fun fileCopies(copies: Set<Copy>, action: Filing): JSONObject =
        post("/api/bulk/file", JSONObject()
            .put("rows", JSONArray(copies.map(Copy::body)))
            .put("verb", action.path.substringAfterLast('/')))

    fun moveCopies(copies: Set<Copy>, folder: String): JSONObject =
        post("/api/bulk/move", JSONObject().put("rows", JSONArray(copies.map(Copy::body))).put("to", folder))

    fun providerPreset(email: String): ProviderPreset {
        val result = get("/api/accounts/preset", mapOf("email" to email))
        val fields = result.optJSONObject("settings")
        val settings = fields?.takeIf { it.string("type") in setOf("gmail", "imap") }?.let {
            AccountInput(
                email = email,
                kind = it.getString("type"),
                host = it.string("host"),
                imapPort = it.optInt("port", 993).toString(),
                smtpHost = it.string("smtp_host"),
                smtpPort = it.optInt("smtp_port", 587).toString(),
                startTls = it.optBoolean("starttls"),
                smtpStartTls = it.optBoolean("smtp_starttls", true),
                trash = it.string("trash").ifBlank { null },
            )
        }
        val isProton = result.string("preset") == "proton"
        val note = if (isProton) {
            "Proton Mail does not support direct sign-in from third-party Android mail apps."
        } else result.string("note")
        return ProviderPreset(result.string("name"), note, result.optBoolean("sure"), settings, isProton)
    }

    fun searchSuggestions(query: String) = get("/api/suggest", mapOf("q" to query)).objects("items")

    fun savedViews() = get("/api/views").objects("views").map(::savedView)

    fun createView(name: String, query: String) {
        post("/api/views", JSONObject().put("verb", "create").put("name", name).put("q", query))
    }

    fun deleteView(id: String) = post("/api/views", JSONObject().put("verb", "delete").put("id", id))
        .objects("views").map(::savedView)

    private fun savedView(row: JSONObject) = SavedView(
        row.getString("id"), row.getString("name"), row.getString("q"),
        row.optBoolean("builtin"), row.string("dynamic"),
    )

    fun snippets() = get("/api/snippets").objects("snippets")

    fun saveSnippet(trigger: String, text: String) {
        post("/api/snippets", JSONObject().put("trigger", trigger).put("text", text).put("verb", "save"))
    }

    fun deleteSnippet(trigger: String) {
        post("/api/snippets", JSONObject().put("trigger", trigger).put("verb", "delete"))
    }

    fun move(copy: Copy, folder: String) = post("/api/move", copy.body().put("to", folder))

    fun undo() = post("/api/undo", JSONObject())

    fun snoozePresets() = get("/api/snooze/presets").objects("presets")

    fun attention(copy: Copy, action: AttentionAction, preset: String?) {
        val body = copy.body()
        if (preset != null) body.put("preset", preset)
        when (action) {
            AttentionAction.SNOOZE -> post("/api/snooze", body)
            AttentionAction.UNSNOOZE -> post("/api/unsnooze", body)
            AttentionAction.MUTE -> post("/api/mute", body)
            AttentionAction.UNMUTE -> post("/api/unmute", body)
            AttentionAction.REPLY_LATER -> post("/api/replylater", body.put("on", true))
            AttentionAction.REPLY_LATER_CLEAR -> post("/api/replylater", body.put("on", false))
        }
    }

    fun documents(query: String) = get("/api/documents", mapOf("q" to query, "limit" to 100)).objects("docs")

    fun tasks() = get("/api/tasks").objects("items")

    fun addTask(copy: Copy, title: String, due: String) {
        post("/api/tasks", copy.body().put("title", title).put("due", due.ifBlank { null }))
    }

    fun setTaskDone(id: Long, done: Boolean) {
        post("/api/tasks/done", JSONObject().put("id", id).put("done", done))
    }

    fun rules() = get("/api/rules").getJSONObject("rules")

    fun previewShelfLife(token: String, hours: Int) =
        get("/api/rules/expiry", mapOf("token" to token, "hours" to hours))

    fun rule(token: String, verdict: String, hours: Int? = null) {
        post("/api/rules", JSONObject().put("token", token).put("verdict", verdict).put("hours", hours))
    }

    fun saveFilter(query: String, read: Boolean, star: Boolean) {
        post("/api/filters", JSONObject().put("q", query).put("read", read).put("star", star).put("verb", "create"))
    }

    fun removeFilter(id: String) {
        post("/api/filters", JSONObject().put("id", id).put("verb", "delete"))
    }

    fun screener() = get("/api/screener").objects("items")

    fun cleanupPreview(sender: String) = get("/api/cleanup/sender", mapOf("addr" to sender))

    fun cleanup(preview: JSONObject) {
        val fields = JSONObject().put("from_addr", preview.getString("from_addr"))
            .put("confirm_token", preview.getString("confirm_token"))
        post("/api/cleanup/execute", fields)
    }

    fun upcoming() = get("/api/upcoming").objects("items")

    fun eventFile(copy: Copy, proposal: JSONObject): JSONObject = post(
        "/api/calendar/event",
        copy.body().put("title", proposal.string("title")).put("start", proposal.string("start"))
            .put("end", proposal.string("end").ifBlank { null }).put("place", proposal.string("place")),
    )

    fun rewrite(text: String, operation: String): String =
        post("/api/ai/rewrite", JSONObject().put("text", text).put("op", operation)).getString("text")

    fun digestItems() = get("/api/digest").objects("items")
    fun latestTidy() = get("/api/tidy")
    fun undoTidy(group: String) = post("/api/tidy/undo", JSONObject().put("group", group))

    fun brief(generate: Boolean) = if (generate) post("/api/briefing", JSONObject()) else get("/api/briefing")

    fun review(generate: Boolean) = if (generate) post("/api/review", JSONObject()) else get("/api/review")

    fun ask(question: String) = post("/api/ai/ask", JSONObject().put("question", question))

    fun plan(command: String) = post("/api/ai/do-plan", JSONObject().put("cmd", command))

    fun confirmPlan(plan: String) = post("/api/ai/do-confirm", JSONObject().put("plan", plan))

    fun summarize(copy: Copy) = post("/api/ai/summarize", copy.body())

    fun preferences(): MailPreferences = MailPreferences(get("/api/preferences").getJSONObject("preferences"))

    fun savePreferences(preferences: MailPreferences) {
        post("/api/preferences", preferences.body())
    }

    fun notificationRow(account: String, folder: String, uid: Long): MailRow =
        MailRow(get("/api/message/row", mapOf("account" to account, "folder" to folder, "uid" to uid)).getJSONObject("row"))

    fun aiSettings(): AiSettings {
        val prefs = get("/api/preferences").getJSONObject("preferences")
        val kept = get("/api/ai/key").optJSONArray("kept") ?: JSONArray()
        val spending = get("/api/ai/spending")
        return AiSettings(
            enabled = prefs.optBoolean("ai_enabled"),
            gentleMailCloud = prefs.optBoolean("gentlemail_cloud_ai"),
            provider = prefs.string("ai_provider"),
            model = prefs.string("ai_model"),
            url = prefs.string("ai_base_url"),
            routines = aiRoutines.keys.filter { prefs.optBoolean(it) }.toSet(),
            weekCalls = spending.optJSONObject("week")?.optInt("calls") ?: 0,
            monthCalls = spending.optJSONObject("month")?.optInt("calls") ?: 0,
            storedKeys = List(kept.length()) { kept.getString(it) }.toSet(),
        )
    }

    fun saveAi(settings: AiSettings, key: String) {
        if (settings.enabled && key.isNotBlank()) {
            post("/api/ai/key", JSONObject().put("provider", settings.provider).put("key", key.trim()))
        }
        val fields = JSONObject().put("ai_enabled", settings.enabled).put("gentlemail_cloud_ai", settings.gentleMailCloud)
        for (id in aiRoutines.keys) fields.put(id, id in settings.routines)
        if (settings.enabled) {
            fields.put("ai_provider", settings.provider)
                .put("ai_model", settings.model.trim()).put("ai_base_url", settings.url.trim())
        }
        post("/api/preferences", fields)
    }

    fun extract(copy: Copy) = post("/api/ai/extract", copy.body())

    fun rsvp(copy: Copy, decision: String) = post("/api/invite/rsvp", copy.body().put("decision", decision))

    fun source(copy: Copy, account: String): MailRow {
        val row = get("/api/message/row", copy.query() + ("account" to account)).getJSONObject("row")
        return MailRow(row)
    }

    fun save(composition: Composition): Boolean = !post("/api/draft", composition.body()).optBoolean("empty")

    fun resume(copy: Copy, newToken: String): Composition {
        val draft = post("/api/draft/resume", copy.body())
        val continuation = JSONObject().put("tail_text", draft.string("tail_text"))
            .put("in_reply_to", draft.string("in_reply_to")).put("references", draft.string("references"))
        return Composition(
            idempotencyKey = newToken,
            account = draft.getString("account"),
            mode = draft.getString("mode"),
            originalKey = draft.longOrNull("original_key"),
            draftId = draft.getLong("draft_id"),
            version = draft.getLong("version"),
            resume = continuation,
            files = draft.objects("files"),
            to = draft.addresses("to"), cc = draft.addresses("cc"), bcc = draft.addresses("bcc"),
            subject = draft.string("subject"), text = draft.string("text"),
        )
    }

    fun retrySend(id: Long) = post("/api/outbox/retry", JSONObject().put("id", id))

    fun sendNow(id: Long) = post("/api/outbox/sendnow", JSONObject().put("id", id))

    fun send(composition: Composition, at: Long?): Long {
        val fields = composition.body().put("send_after", at)
        return post("/api/send", fields).getLong("outbox_id")
    }

    fun outbox(): List<JSONObject> = get("/api/outbox").objects("items")

    fun pending() = get("/api/pending").objects("items")

    fun retryChange(id: Long) = post("/api/pending/retry", JSONObject().put("id", id))

    fun discardChange(id: Long) = post("/api/pending/discard", JSONObject().put("id", id))

    fun cancelSend(id: Long) = post("/api/outbox/cancel", JSONObject().put("id", id))

    override fun close() {
        subscription?.cancel()
        subscription?.close()
        host.close()
    }

    private fun get(path: String, query: Map<String, Any> = emptyMap()): JSONObject =
        JSONObject(request("GET", path, query).body.toString(Charsets.UTF_8))

    private fun post(path: String, body: JSONObject): JSONObject =
        JSONObject(request("POST", path, body = body).body.toString(Charsets.UTF_8))

    private fun request(
        method: String,
        path: String,
        query: Map<String, Any> = emptyMap(),
        body: JSONObject? = null,
    ): CoreAnswer {
        val parameters = Uri.Builder().apply {
            for ((name, value) in query) appendQueryParameter(name, value.toString())
        }.build()
        val target = parameters.encodedQuery?.let { "$path?$it" } ?: path
        val bytes = body?.toString()?.toByteArray(Charsets.UTF_8) ?: byteArrayOf()
        val response = try {
            host.request(method, target, bytes)
        } finally {
            bytes.fill(0)
        }
        if (response.status.toInt() !in 200..299) {
            val message = try {
                JSONObject(response.body.toString(Charsets.UTF_8)).string("detail")
            } catch (_: org.json.JSONException) {
                ""
            }
            throw MailProblem(message.ifBlank { "MailMind could not complete the request." })
        }
        return response
    }

    companion object {
        fun open(context: Context): MailClient {
            val home = File(context.noBackupFilesDir, "mailmind")
            if (!home.isDirectory && !home.mkdirs()) throw MailProblem("The mail folder could not be opened.")
            return MailClient(CoreHost.openDevice(home.absolutePath, AndroidCredentials(context)))
        }
    }
}

internal enum class Filing(val title: String, val path: String) {
    ARCHIVE("Archive", "/api/archive"),
    TRASH("Trash", "/api/trash"),
    JUNK("Mark as junk", "/api/junk"),
}

internal fun JSONObject.string(name: String): String = if (isNull(name)) "" else optString(name)
internal fun JSONObject.objects(name: String): List<JSONObject> {
    val items = optJSONArray(name) ?: JSONArray()
    return List(items.length()) { items.getJSONObject(it) }
}

private fun JSONObject.longOrNull(name: String): Long? = if (isNull(name)) null else getLong(name)

private fun JSONObject.addresses(name: String): String {
    val items = optJSONArray(name) ?: JSONArray()
    return List(items.length()) { items.getString(it) }.joinToString(", ")
}

internal fun mailAddresses(value: String): List<String> =
    Rfc822Tokenizer.tokenize(value).mapNotNull { it.address?.takeIf(String::isNotBlank) }
