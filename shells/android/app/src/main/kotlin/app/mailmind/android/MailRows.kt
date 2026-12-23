package app.mailmind.android

import app.mailmind.core.CommandDone
import app.mailmind.core.FilingVerb
import app.mailmind.core.MailConversation
import app.mailmind.core.MailList
import app.mailmind.core.MessageCopy
import app.mailmind.core.MessageRow
import app.mailmind.core.RowName
import org.json.JSONObject

/** The copy a row is, which names it to the core. */
internal fun MessageRow.asCopy() = MessageCopy(key, folder, uid)

/** A row as a command names it: with its conversation where it stands for one whole and the person groups by them. */
internal fun MessageRow.named(grouped: Boolean) =
    RowName(asCopy(), if (grouped && whole) MailConversation(account, thread) else null)

/** Whom a row names, in the words for it, and whose initials stand beside it. */
internal class Who(val words: String, val initials: String)

/**
 * Whom a row names: who sent it, or for mail from one of a person's own mailboxes (`mine`, each without a tag) the people
 * it went to, each by the whole name. One's own that went to no one else is named by who wrote it.
 */
internal fun MessageRow.who(mine: Set<String>): Who {
    fun own(address: String) = mailboxWithoutTag(address.trim()) in mine
    val others = if (own(senderAddress)) sentTo.filterNot { own(it.address) } else emptyList()
    if (others.isEmpty()) return Who(sender, sender)
    val names = others.map { it.name.orEmpty().ifBlank { it.address } }
    return Who("To ${names.joinToString()}${if (sentToMore > 0u) " +$sentToMore" else ""}", names.first())
}

/** Whether a list says why each row is in it, in place of when it came: more words than a date's place holds. */
internal val MailList?.saysWhy: Boolean
    get() = this is MailList.Snoozed || this is MailList.Waiting || this is MailList.ReplyLater

internal val MessageRow.title: String
    get() = subject.ifBlank { "(No subject)" }

internal fun MessageCopy.query(): Map<String, Any> = mapOf("key" to key, "folder" to folder, "uid" to uid)
internal fun MessageCopy.body(): JSONObject = JSONObject(query())

internal val FilingVerb.title: String
    get() = when (this) {
        FilingVerb.ARCHIVE -> "Archive"
        FilingVerb.TRASH -> "Trash"
        FilingVerb.JUNK -> "Mark as junk"
    }

/** What filing by the verb did, as the words for it begin. */
internal val FilingVerb.did: String
    get() = when (this) {
        FilingVerb.ARCHIVE -> "Archived"
        FilingVerb.TRASH -> "Trashed"
        FilingVerb.JUNK -> "Marked junk"
    }

/** What a plan's verb did, in the same words. */
internal fun planDid(verb: String): String = when (verb) {
    "snooze" -> "Snoozed"
    else -> FilingVerb.entries.find { it.name.equals(verb, ignoreCase = true) }?.did ?: "Updated"
}

/** What a command came to, where there is more to say than that its one message left the list. */
internal fun CommandDone.words(did: String): String? {
    val missed = maxOf(failed, rowsFailed)
    return when {
        missed > 0u -> "$did $count. $missed could not be changed."
        count > 1u -> "$did $count messages."
        else -> null
    }
}

/** What an Undo would take back: what was done, in words, and the group that the core gathered it in. */
internal data class Undoable(val did: String, val group: String)

/** What a command did that can be taken back; none where nothing can. */
internal fun CommandDone.undoable(did: String): Undoable? =
    undoGroup?.let { Undoable(if (count > 1u) "$did $count" else did, it) }

/** The same of a route's answer. */
internal fun JSONObject.undoable(did: String): Undoable? =
    string("undo_group").ifBlank { null }?.let { Undoable(did, it) }

/** Why a change the core had accepted was given back: its mail server would not have it, and the message is back. */
internal fun givenBackWords(change: JSONObject): String {
    val what = when (change.string("op")) {
        "archive" -> "archive a message"
        "trash" -> "delete a message"
        "junk" -> "mark a message as junk"
        "move" -> "move a message"
        "flag" -> "change a message's mark"
        else -> "make a change"
    }
    val why = when (change.string("why")) {
        "refused" -> "the server refused it"
        "no_folder" -> "there is no folder to move it to"
        "folder_gone" -> "its folder was deleted or renamed in another app"
        "account removed" -> "its account is gone"
        else -> "the server could not be reached"
    }
    return "MailMind could not $what: $why."
}
