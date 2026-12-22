package app.mailmind.android

import java.text.Normalizer

internal data class SendReview(
    val warnings: List<String>,
    val requiresEdit: Boolean,
    val scheduledAt: Long?,
)

private val attachmentWords = Regex(
    """(?<![\p{L}\p{N}])(?:attached|attaching|enclosed|enclosing|ci[- ]?jointe?s?|en annexe|(?:te|le|les|os) adjunto|em anexo|anbei|im anhang|beigefugt|in allegato|bijgevoegd|[وف]?[بل]?(?:مرفق|ارفقت|ارفِق|نرفق|ارفاق)[ء-ي]{0,3})(?![\p{L}\p{N}])""",
)
private val namedFile = Regex(
    """(?<![\p{L}\p{N}_-])[\p{L}\p{N}_-]+\.(?:pdf|docx?|xlsx?|pptx?|odt|ods|odp|rtf|csv|zip)(?![\p{L}\p{N}])""",
)
private val replyPrefix = Regex("""^(?:\s*(?:re|fwd?|fw)\s*:\s*)+""", RegexOption.IGNORE_CASE)
private val marks = Regex("""\p{M}""")

internal fun checkSend(draft: Composition, accounts: List<String>, at: Long?): SendReview? {
    val toAndCc = mailAddresses(draft.to) + mailAddresses(draft.cc)
    val recipients = toAndCc + mailAddresses(draft.bcc)
    if (recipients.isEmpty()) return SendReview(listOf("Add at least one recipient."), requiresEdit = true, at)

    val warnings = buildList {
        val subject = draft.subject.replace(replyPrefix, "").trim()
        if (subject.isEmpty()) add("There’s no subject.")
        if (draft.files.isEmpty()) {
            val authored = draft.text.lineSequence()
                .takeWhile { it.trimEnd() != "--" && !it.startsWith("---------- Forwarded message") }
                .filterNot { it.trimStart().startsWith(">") }
                .joinToString("\n").take(50_000)
            val attachmentText = if (draft.mode == "new") "$subject\n$authored" else authored
            val folded = Normalizer.normalize(attachmentText.lowercase(), Normalizer.Form.NFD).replace(marks, "")
            val hasFileReference = attachmentWords.containsMatchIn(folded) ||
                ((draft.mode == "new" || draft.mode == "forward") && namedFile.containsMatchIn(folded))
            if (hasFileReference) add("Your message mentions an attachment. Add a file or confirm sending.")
        }
        if (draft.mode == "replyall") {
            val mine = accounts.map(::mailboxWithoutTag).toSet()
            val people = toAndCc.asSequence().map(::mailboxWithoutTag).distinct().count { it !in mine }
            if (people > 5) add("This reply goes to $people people.")
        }
    }
    return warnings.takeIf { it.isNotEmpty() }?.let { SendReview(it, requiresEdit = false, at) }
}

/** The mailbox an address is of, whatever tag it carries: ada+notes@… is ada@…. */
internal fun mailboxWithoutTag(address: String): String {
    val lower = address.lowercase()
    val at = lower.lastIndexOf('@')
    val plus = lower.indexOf('+')
    return if (plus in 1 until at) lower.removeRange(plus, at) else lower
}
