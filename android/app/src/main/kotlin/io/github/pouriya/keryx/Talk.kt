package io.github.pouriya.keryx

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.serialization.json.JsonObject

/** One message of the open chat, confirmed (it has a sequence id) or still waiting (it has a local id). */
internal data class Bubble(
    val seq: Long?,
    val local: Long?,
    val mine: Boolean,
    val account: String?,
    val kind: Int?,
    val text: String?,
    /** The sequence id of the message this one answers, once known. */
    val reply: Long? = null,
    /** The local id of a still-waiting message this one answers, until that one has a sequence id. */
    val replyLocal: Long? = null,
    val files: List<FileInfo> = emptyList(),
    val call: CallBody? = null,
    val callOutcome: Int? = null,
    val callDeclined: Boolean = false,
    val callDurationMillis: Long? = null,
    val callRecordingMillis: Long? = null,
    val problem: String? = null,
    val at: Long,
    val edited: Boolean = false,
    val failed: Boolean = false,
    /** A sticker message's sticker, by its id on the server. */
    val sticker: String? = null,
    /** A question message's tree. Its intro is `text`. */
    val question: Question? = null,
    /** A new device's notice, shown as a line across the chat, with what it says. */
    val notice: String? = null,
    /** An answer message's answer. */
    val answer: Answer? = null,
    /** A graph's chart payload. Its caption is `text`. */
    val graph: JsonObject? = null,
    val script: ScriptRequest? = null,
    val ownershipOffer: List<OwnershipOfferChat> = emptyList(),
    val aiGenerated: Boolean = false,
    /** A suggestion message's action. Its text is `text`. */
    val suggestion: Suggestion? = null,
    /** A group's or channel's topic, none for General. */
    val topic: String? = null,
    /** The main-list message whose thread this is in. */
    val thread: Long? = null,
    /** The accounts its text mentions. */
    val mentions: List<String> = emptyList(),
    /** A membership line the server wrote: its action word, and whom it names. */
    val line: LineInfo? = null,
    val queued: String? = null,
    val replyQueued: String? = null,
) {
    val key: String get() = if (seq != null) "s$seq" else queued ?: "l$local"

    /** This device holds no key for it: nothing opened, and it is not a call or a file. */
    val locked: Boolean get() =
        text == null && files.isEmpty() && call == null && kind != CONTENT_CALL &&
            sticker == null && question == null && answer == null && graph == null && problem != "bad_graph" &&
            script == null && ownershipOffer.isEmpty() && suggestion == null && line == null && notice == null
}

/** A membership line: "added", "left" and so on, the actor being the bubble's account. */
internal data class LineInfo(
    val action: String,
    val accountList: List<String>,
)

/** One reaction in the open chat: confirmed (a sequence id) or still waiting (a local id), on a message by either. */
internal data class Reaction(
    val seq: Long?,
    val local: Long?,
    val on: Long?,
    val onLocal: Long?,
    val emoji: String,
    val mine: Boolean,
    val queued: String? = null,
    val onQueued: String? = null,
)

/** One ack in the open chat, folded into its suggestion's bubble: confirmed (a sequence id) or still waiting (a local id). */
internal data class AckMark(
    val seq: Long?,
    val local: Long?,
    val on: Long,
    val accepted: Boolean,
    val mine: Boolean,
    val account: String?,
    val chat: String? = null,
)

/** One chip under a message: an exact emoji, how many reactions carry it, and this account's newest of them. */
internal data class Chip(
    val emoji: String,
    val count: Int,
    val mine: Reaction?,
)

internal const val CONTENT_TEXT = 0

internal const val CONTENT_REACTION = 2
internal const val CONTENT_CALL = 8
internal const val CONTENT_QUESTION = 10
internal const val CONTENT_ANSWER = 11
internal const val CONTENT_STICKER = 12
internal const val CONTENT_SUGGESTION = 13
internal const val CONTENT_ACK = 14
internal const val CONTENT_ACTIVITY = 15
internal const val CONTENT_GRAPH = 16
internal const val CONTENT_SCRIPT_REQUEST = 17
internal const val CONTENT_SCRIPT_RESULT = 18
internal const val CONTENT_SCRIPT_CAPABILITY = 19
internal const val CONTENT_OWNERSHIP_OFFER = 20

/** The open chat's messages, oldest first, kept up to date from core's events. */
internal class Talk {
    val bubbles = mutableStateListOf<Bubble>()
    val selected = mutableStateListOf<String>()

    /** The open chat's reactions, added up into each message's chips. */
    val reactions = mutableStateListOf<Reaction>()

    /** This account's reactions with a delete waiting, by key, hidden until the delete lands or fails. */
    private val unreacting = mutableStateMapOf<String, Long>()

    /** The open chat's acks, each shown in its suggestion's bubble and never as a bubble of its own. */
    val acks = mutableStateListOf<AckMark>()

    /** The suggestion being accepted, by sequence id, until its ack is pending or core refuses it. */
    var accepting by mutableStateOf<Long?>(null)
        private set

    /** Why accepting a suggestion was refused, by its sequence id: core's code, until Accept or Decline is tapped again. */
    val refusals = mutableStateMapOf<Long, String>()
    val pendingChatSuggestions = mutableStateMapOf<Long, Pair<String, OutboxStatus>>()

    /** Messages removed for everyone, so a reply to one can say so. */
    val gone = mutableStateMapOf<Long, Boolean>()
    var chat by mutableStateOf<String?>(null)
        private set
    var hasOlder by mutableStateOf(false)
        private set

    /** A completed archive read can advance the cursor without adding any bubbles. */
    var pagesLoaded by mutableIntStateOf(0)
        private set
    val paged: Boolean get() = pagesLoaded > 0

    /** A draft the server sent for the open chat, waiting for the screen to take it. */
    var restored by mutableStateOf<DraftText?>(null)
        private set

    /** A reply's original that is being looked for above the loaded page. */
    var seeking by mutableStateOf<Long?>(null)

    fun open(chat: String) {
        this.chat = chat
        actions.clear()
        bubbles.clear()
        reactions.clear()
        unreacting.clear()
        acks.clear()
        accepting = null
        refusals.clear()
        pendingChatSuggestions.clear()
        selected.clear()
        gone.clear()
        hasOlder = false
        pagesLoaded = 0
        seeking = null
        restored = drafts[chat]
    }

    fun close() {
        chat = null
        restored = null
        bubbles.clear()
        reactions.clear()
        unreacting.clear()
        acks.clear()
        accepting = null
        refusals.clear()
        pendingChatSuggestions.clear()
        selected.clear()
        gone.clear()
        seeking = null
    }

    fun reset() {
        close()
        drafts.clear()
        actions.clear()
        resolved.clear()
        confirmed.clear()
    }

    /** The newest draft known for each chat, so reopening one brings it back. */
    private val drafts = mutableMapOf<String, DraftText>()

    fun drafted(event: Event.Draft) {
        keep(event.chat, event.draft)
        if (event.chat == chat && event.draft != null) restored = event.draft
    }

    fun keep(
        chat: String,
        draft: DraftText?,
    ) {
        if (draft == null) drafts.remove(chat) else drafts[chat] = draft
    }

    fun taken() {
        restored = null
    }

    fun bySeq(seq: Long): Bubble? = bubbles.firstOrNull { it.seq == seq }

    /** The newest loaded answer to the question at `seq`, by anyone, or only by this account. */
    fun answerTo(
        seq: Long,
        mine: Boolean = false,
    ): Bubble? = bubbles.lastOrNull { it.answer?.question == seq && (!mine || it.mine) }

    /**
     * A message's chips, one per exact emoji in the order they first came, leaving out reactions with a
     * delete waiting. A chip counts reactions, not people, since one person may repeat an emoji.
     */
    fun chips(bubble: Bubble): List<Chip> {
        val on =
            reactions.filter {
                (
                    bubble.seq != null && it.on == bubble.seq || bubble.local != null && it.onLocal == bubble.local ||
                        bubble.queued != null && it.onQueued == bubble.queued
                ) &&
                    reactionKey(it) !in unreacting
            }
        if (on.isEmpty()) return emptyList()
        return on.groupBy { it.emoji }.map { (emoji, list) -> Chip(emoji, list.size, list.lastOrNull { it.mine }) }
    }

    /** This account's newest ack on the suggestion at `seq`, waiting or confirmed. */
    fun ackOf(seq: Long): AckMark? = acks.lastOrNull { it.on == seq && it.mine }

    /** Another account's newest ack on the suggestion at `seq`. */
    fun theirAck(seq: Long): AckMark? = acks.lastOrNull { it.on == seq && !it.mine }

    /** Accept or Decline was tapped: any earlier refusal goes, and Accept turns while it saves. */
    fun answering(
        seq: Long,
        accepting: Boolean,
    ) {
        refusals.remove(seq)
        if (accepting) this.accepting = seq
    }

    /** Core refused something: when a suggestion was being accepted, that is why, shown under its buttons. */
    fun refused(code: String) {
        val seq = accepting ?: return
        accepting = null
        refusals[seq] = code
    }

    private fun acked(shown: Shown) {
        val ack = shown.ack ?: return
        if (gone[shown.seq] == true || acks.any { it.seq == shown.seq }) return
        acks.add(AckMark(shown.seq, null, ack.suggestion, ack.accepted, shown.mine, shown.account, ack.chat))
    }

    private fun reactionKey(reaction: Reaction): String =
        if (reaction.seq != null) "s${reaction.seq}" else reaction.queued ?: "l${reaction.local}"

    private fun reacted(shown: Shown) {
        val emoji = shown.emoji ?: return
        val on = shown.on ?: return
        if (gone[shown.seq] == true || reactions.any { it.seq == shown.seq }) return
        reactions.add(Reaction(shown.seq, null, on, null, emoji, shown.mine))
    }

    fun message(shown: Shown) {
        if (shown.chat != chat) return
        val kind = shown.content_kind ?: return
        if (kind == CONTENT_REACTION) return reacted(shown)
        if (kind == CONTENT_ACK) return acked(shown)
        if (kind == CONTENT_SCRIPT_RESULT || kind == CONTENT_SCRIPT_CAPABILITY) return
        val bubble =
            Bubble(
                seq = shown.seq,
                local = null,
                mine = shown.mine,
                account = shown.account,
                kind = kind,
                text = shown.text,
                reply = shown.reply,
                files = shown.files,
                call = shown.call,
                callOutcome = shown.call_outcome,
                callDeclined = shown.callDeclined,
                callDurationMillis = shown.callDurationMillis,
                callRecordingMillis = shown.callRecordingMillis,
                problem = shown.problem,
                at = if (shown.saved_at > 0) shown.saved_at else shown.sent_at,
                sticker = shown.sticker,
                question = shown.question,
                answer = shown.answer,
                graph = shown.graph,
                script = shown.script_request,
                ownershipOffer = shown.ownership_offer,
                aiGenerated = shown.ai_generated,
                suggestion = shown.suggestion,
                topic = shown.topic,
                thread = shown.thread_seq,
                mentions = shown.mentions,
            )
        val at = bubbles.indexOfFirst { it.seq == shown.seq }
        if (at >= 0) {
            val kept = bubbles[at]
            bubbles[at] =
                bubble.copy(
                    edited = kept.edited,
                    callOutcome = bubble.callOutcome ?: kept.callOutcome,
                    callDeclined = bubble.callDeclined || kept.callDeclined,
                    callDurationMillis = bubble.callDurationMillis ?: kept.callDurationMillis,
                    callRecordingMillis = bubble.callRecordingMillis ?: kept.callRecordingMillis,
                )
            return
        }
        if (gone[shown.seq] == true) return
        var index = bubbles.indexOfFirst { it.seq == null || it.seq > shown.seq }
        if (index < 0) index = bubbles.size
        bubbles.add(index, bubble)
    }

    /** The call's end updates its original bubble at the same sequence. */
    fun callEnded(
        chat: String,
        seq: Long,
        outcome: Int,
        status: CallArchiveStatus? = null,
    ) {
        if (chat != this.chat) return
        val index = bubbles.indexOfFirst { it.seq == seq && it.kind == CONTENT_CALL }
        if (index < 0) return
        val bubble = bubbles[index]
        val next =
            bubble.copy(
                callOutcome = outcome,
                callDeclined = status?.declined ?: bubble.callDeclined,
                callDurationMillis = status?.durationMillis ?: bubble.callDurationMillis,
                callRecordingMillis = if (status == null) bubble.callRecordingMillis else status.recordedMillis,
            )
        if (next != bubble) bubbles[index] = next
    }

    /** A new device's notice, as a line in the self chat, chosen by the author; shown again when its device's name is known. */
    fun notice(
        event: Event.Notice,
        text: String,
    ) {
        if (event.chat != chat) return
        val bubble =
            Bubble(
                seq = event.seq,
                local = null,
                mine = false,
                account = null,
                kind = null,
                text = null,
                at = event.saved_at,
                notice = text,
            )
        val at = bubbles.indexOfFirst { it.seq == event.seq }
        if (at >= 0) {
            bubbles[at] = bubble
            return
        }
        var index = bubbles.indexOfFirst { it.seq == null || it.seq > event.seq }
        if (index < 0) index = bubbles.size
        bubbles.add(index, bubble)
    }

    /** A membership line, as a small pill in the chat that acts as a message. */
    fun line(event: Event.Line) {
        if (event.chat != chat || gone[event.seq] == true) return
        val bubble =
            Bubble(
                seq = event.seq,
                local = null,
                mine = event.mine,
                account = event.account,
                kind = null,
                text = null,
                at = event.saved_at,
                line = LineInfo(event.action, event.account_list),
            )
        val at = bubbles.indexOfFirst { it.seq == event.seq }
        if (at >= 0) {
            bubbles[at] = bubble
            return
        }
        var index = bubbles.indexOfFirst { it.seq == null || it.seq > event.seq }
        if (index < 0) index = bubbles.size
        bubbles.add(index, bubble)
    }

    /** This device's own edits and deletes by local id: the server never echoes them back. */
    private val actions = HashMap<Long, Event.Pending>()
    private val resolved = HashMap<Long, Long>()
    private val confirmed = HashMap<String, Long>()

    private fun seqOf(pointer: Pointer?): Long? = pointer?.seq ?: pointer?.local?.let { resolved[it] }

    fun replyPointer(bubble: Bubble): Pointer {
        val seq = bubble.seq ?: bubble.queued?.let(confirmed::get) ?: bubble.local?.let(resolved::get)
        return if (seq == null) Pointer(local = bubble.local, queued = bubble.queued) else Pointer(seq = seq)
    }

    fun outbox(
        event: Event.Outbox,
        account: String?,
    ) {
        if (event.chat != chat || chat == null) return
        val id = event.id
        val status = event.status
        val command =
            event.command?.let {
                runCatching { wire.decodeFromJsonElement(Command.serializer(), it) }.getOrNull()
            }
        if (command is Command.AcceptSuggestion && command.suggestion.createChat != null) {
            when (status.state) {
                "queued", "attempting", "retrying", "waiting_for_invitation" -> {
                    pendingChatSuggestions[command.seq] = id to status
                    refusals.remove(command.seq)
                }
                else -> {
                    if (pendingChatSuggestions[command.seq]?.first == id) pendingChatSuggestions.remove(command.seq)
                    val code = event.failureCode() ?: "storage_io".takeIf { status.state == "unsaved" }
                    if (code != null) refusals[command.seq] = code
                }
            }
            return
        }
        val at = bubbles.indexOfFirst { it.queued == id }
        if (status.state == "unsaved" || status.state == "discarded") {
            if (at >= 0) bubbles.removeAt(at)
            return
        }
        val seq = status.seq
        if (status.state == "succeeded" && seq != null) {
            confirmed[id] = seq
            for (i in bubbles.indices) {
                val bubble = bubbles[i]
                if (bubble.replyQueued == id) bubbles[i] = bubble.copy(reply = seq, replyQueued = null)
            }
            for (i in reactions.indices) {
                val reaction = reactions[i]
                if (reaction.onQueued == id) reactions[i] = reaction.copy(on = seq, onQueued = null)
            }
        }
        val failed = event.failureCode() != null
        if (command is Command.SendReaction) {
            reactions.removeAll { it.queued == id }
            if (!failed && (seq == null || reactions.none { it.seq == seq })) {
                reactions.add(Reaction(seq, null, command.on.seq, null, command.emoji, true, id.takeIf { seq == null }, command.on.queued))
            }
            return
        }
        if (seq != null && command is Command.Delete) {
            (command.target.seq ?: command.target.queued?.let(confirmed::get))?.let(::removed)
        }
        if (seq != null && command is Command.Edit) {
            val target = command.target.seq ?: command.target.queued?.let(confirmed::get)
            val index = bubbles.indexOfFirst { it.seq == target && target != null }
            if (index >= 0) bubbles[index] = bubbles[index].copy(text = command.text, edited = true)
        }
        val pending =
            when (command) {
                is Command.SendText ->
                    Bubble(
                        seq, null, true, account, CONTENT_TEXT, command.text, command.reply?.seq,
                        at = event.stored?.server_saved_at ?: System.currentTimeMillis(), topic = command.topic, thread = command.thread,
                        queued = id.takeIf { seq == null }, replyQueued = command.reply?.queued,
                    )
                is Command.SendSticker ->
                    Bubble(
                        seq, null, true, account, CONTENT_STICKER, null, command.reply?.seq,
                        at = event.stored?.server_saved_at ?: System.currentTimeMillis(),
                        topic = command.topic, thread = command.thread, sticker = command.sticker,
                        queued = id.takeIf { seq == null }, replyQueued = command.reply?.queued,
                    )
                is Command.SendAnswer ->
                    Bubble(
                        seq, null, true, account, CONTENT_ANSWER, null,
                        at = event.stored?.server_saved_at ?: System.currentTimeMillis(),
                        answer = command.answer, queued = id.takeIf { seq == null },
                    )
                else -> return
            }.copy(failed = failed)
        if (at >= 0) bubbles.removeAt(at)
        if (seq != null && (gone[seq] == true || bySeq(seq) != null)) return
        val index =
            if (seq == null) {
                at.takeIf { it >= 0 } ?: bubbles.size
            } else {
                bubbles.indexOfFirst { it.seq == null || it.seq > seq }.takeIf { it >= 0 } ?: bubbles.size
            }
        bubbles.add(index, pending)
    }

    fun pending(event: Event.Pending) {
        if (event.chat != chat) return
        if (event.kind == KIND_EDIT || event.kind == KIND_DELETE) {
            actions[event.local] = event
            val target = event.target
            val reaction =
                reactions.firstOrNull {
                    target != null && (it.seq != null && it.seq == target.seq || it.local != null && it.local == target.local)
                }
            if (event.kind == KIND_DELETE && reaction != null) unreacting[reactionKey(reaction)] = event.local
            return
        }
        if (event.kind != KIND_CONTENT) return
        val ack = event.ack
        if (ack != null) {
            acks.add(AckMark(null, event.local, ack.suggestion, ack.accepted, true, null, ack.chat))
            refusals.remove(ack.suggestion)
            if (accepting == ack.suggestion) accepting = null
            return
        }
        val emoji = event.emoji
        if (emoji != null) {
            reactions.add(Reaction(null, event.local, event.target?.seq, event.target?.local, emoji, true))
            return
        }
        if (event.text == null && event.sticker == null && event.answer == null && event.content_kind != CONTENT_CALL) return
        bubbles.add(
            Bubble(
                seq = null,
                local = event.local,
                mine = true,
                account = null,
                kind =
                    when {
                        event.sticker != null -> CONTENT_STICKER
                        event.answer != null -> CONTENT_ANSWER
                        event.content_kind == CONTENT_CALL -> CONTENT_CALL
                        else -> CONTENT_TEXT
                    },
                text = event.text,
                reply = event.target?.seq,
                replyLocal = event.target?.local,
                at = System.currentTimeMillis(),
                sticker = event.sticker,
                answer = event.answer,
                topic = event.topic,
                thread = event.thread,
            ),
        )
    }

    fun sent(event: Event.Sent) {
        if (event.chat != chat) return
        resolved[event.local] = event.seq
        actions.remove(event.local)?.let { action ->
            val target = seqOf(action.target) ?: return@let
            if (action.kind == KIND_DELETE) {
                removed(target)
            } else {
                val at = bubbles.indexOfFirst { it.seq == target }
                if (at >= 0) {
                    val answer = action.answer
                    bubbles[at] =
                        if (answer != null) {
                            bubbles[at].copy(answer = answer, edited = true)
                        } else {
                            bubbles[at].copy(text = action.text, edited = true)
                        }
                }
            }
        }
        val waiting = reactions.indexOfFirst { it.local == event.local }
        if (waiting >= 0) {
            val reaction = reactions.removeAt(waiting)
            val key = "l${event.local}"
            unreacting.remove(key)?.let { unreacting["s${event.seq}"] = it }
            if (reactions.none { it.seq == event.seq } && gone[event.seq] != true) {
                reactions.add(waiting, reaction.copy(seq = event.seq, local = null))
            }
        }
        for (i in reactions.indices) {
            val one = reactions[i]
            if (one.onLocal == event.local) reactions[i] = one.copy(on = event.seq, onLocal = null)
        }
        val acked = acks.indexOfFirst { it.local == event.local }
        if (acked >= 0) {
            val ack = acks.removeAt(acked)
            if (acks.none { it.seq == event.seq } && gone[event.seq] != true) acks.add(acked, ack.copy(seq = event.seq, local = null))
        }
        val at = bubbles.indexOfFirst { it.local == event.local }
        if (bubbles.any { it.seq == event.seq }) {
            if (at >= 0) bubbles.removeAt(at)
        } else if (at >= 0) {
            val waiting = bubbles.removeAt(at)
            var index = bubbles.indexOfFirst { it.seq == null || it.seq > event.seq }
            if (index < 0) index = bubbles.size
            bubbles.add(index, waiting.copy(seq = event.seq, local = null, at = event.saved_at))
        }
        for (i in bubbles.indices) {
            val one = bubbles[i]
            if (one.replyLocal == event.local) bubbles[i] = one.copy(reply = event.seq, replyLocal = null)
        }
    }

    fun failed(event: Event.Failed) {
        actions.remove(event.local)
        unreacting.entries.removeAll { it.value == event.local }
        reactions.removeAll { it.local == event.local }
        acks.removeAll { it.local == event.local }
        val at = bubbles.indexOfFirst { it.local == event.local }
        if (at >= 0) bubbles[at] = bubbles[at].copy(failed = true)
    }

    fun edited(event: Event.Edited) {
        if (event.message.chat != chat) return
        val at = bubbles.indexOfFirst { it.seq == event.target_seq }
        if (at >= 0) {
            val message = event.message
            bubbles[at] = bubbles[at].copy(text = message.text, answer = message.answer ?: bubbles[at].answer, edited = true)
        }
    }

    /** A message of [from] was removed, by a delete or as an empty row from the server. */
    fun deleted(
        from: String,
        target: Long,
    ) {
        if (from == chat) removed(target)
    }

    fun removed(seq: Long) {
        gone[seq] = true
        reactions.removeAll { it.seq == seq }
        unreacting.remove("s$seq")
        acks.removeAll { it.seq == seq }
        bubbles.removeAll { it.seq == seq }
        selected.remove("s$seq")
    }

    fun page(hasOlder: Boolean) {
        this.hasOlder = hasOlder
        pagesLoaded++
    }

    fun toggle(bubble: Bubble) {
        if (bubble.key in selected) selected.remove(bubble.key) else selected.add(bubble.key)
    }

    fun picked(): List<Bubble> = bubbles.filter { it.key in selected }
}

private const val KIND_CONTENT = 0
private const val KIND_EDIT = 1
private const val KIND_DELETE = 2

/** A directional run in a message. The displayed text keeps the original characters for each action. */
internal data class MessageRun(
    val start: Int,
    val end: Int,
    val kind: Kind,
    val account: String? = null,
) {
    enum class Kind { Link, Number, CopyNumber, Mention }
}

private val MESSAGE_TOKEN =
    Regex(
        """https?://[^\s\p{Z}<>«»“”]+""" +
            """|\+\p{Nd}{1,3}(?:[ \u00a0]\(?\p{Nd}{2,4}\)?){2,4}(?!\p{Nd})""" +
            """|[+−-]?\p{Nd}+(?:[.,:/٬٫–-]\p{Nd}+)*(?:[%٪])?|@[a-z_][a-z0-9_]*""",
        RegexOption.IGNORE_CASE,
    )

/** Keep balanced brackets in links, and leave punctuation from the sentence outside the link. */
private fun linkEnd(value: String): Int {
    val opening = "([{"
    val closing = ")]}"
    val balance = IntArray(opening.length)
    for (character in value) {
        val open = opening.indexOf(character)
        val close = closing.indexOf(character)
        if (open >= 0) balance[open]++
        if (close >= 0) balance[close]--
    }
    var end = value.length
    while (end > 0) {
        val tail = value[end - 1]
        val close = closing.indexOf(tail)
        when {
            tail in ".,!?;:،؛؟…»”’" -> end--
            close >= 0 && balance[close] < 0 -> {
                balance[close]++
                end--
            }
            else -> break
        }
    }
    return end
}

/** Links and numbers are read left to right. Only actual mentions open a profile. */
internal fun messageRuns(
    text: String,
    mentioned: Map<String, String>,
    isolateMentions: Boolean = false,
): List<MessageRun> =
    MESSAGE_TOKEN.findAll(text).mapNotNull { match ->
        val value = match.value
        val start = match.range.first
        val end = match.range.last + 1
        when {
            value.startsWith("http", ignoreCase = true) -> {
                val length = linkEnd(value)
                val uri = android.net.Uri.parse(value.take(length))
                if (uri.host.isNullOrBlank()) null else MessageRun(start, start + length, MessageRun.Kind.Link)
            }
            value.startsWith('@') -> {
                val account = mentioned[value.drop(1)]
                if (account == null && !isolateMentions) return@mapNotNull null
                MessageRun(start, end, MessageRun.Kind.Mention, account)
            }
            value.codePoints().filter(Character::isDigit).limit(5).count() >= 5 -> MessageRun(start, end, MessageRun.Kind.CopyNumber)
            else -> MessageRun(start, end, MessageRun.Kind.Number)
        }
    }.toList()

/** A question message's first question, its preview when it has no intro. */
internal fun firstQuestion(question: Question): String = question.nodes.firstOrNull { it.id == question.first }?.text.orEmpty()

internal fun nodeOf(
    question: Question,
    id: String,
): QuestionNode? = question.nodes.firstOrNull { it.id == id }

/** The next question after `item`, by the first rule that matches, as core's `next_of`. Null ends the form. */
internal fun nextOf(
    node: QuestionNode,
    item: AnswerItem,
): String? {
    for (rule in node.next) {
        val picked = rule.picked
        val range = rule.range
        val matched =
            when {
                picked != null -> !item.skipped && picked.any { it in item.picked }
                range != null -> {
                    val number = item.number
                    !item.skipped && number != null && range.size == 2 && range[0] <= number && number <= range[1]
                }
                rule.own != null -> !item.skipped && item.own != null
                rule.skipped != null -> item.skipped
                else -> true
            }
        if (matched) return rule.to
    }
    return null
}

/** One question's answer while the sheet is open: what is picked, typed or written in. */
internal data class Draft(
    val picked: List<String> = emptyList(),
    val own: String = "",
    val ownOn: Boolean = false,
    val number: String = "",
) {
    companion object {
        fun of(item: AnswerItem) =
            Draft(
                picked = item.picked,
                own = item.own.orEmpty(),
                ownOn = item.own != null,
                number = item.number?.let(::plain).orEmpty(),
            )
    }
}

/** Why a typed number cannot be sent, or null when it can. */
internal enum class NumberProblem { Empty, NotNumber, Range, Step }

internal fun numberProblem(
    range: NumberRange,
    typed: String,
): NumberProblem? {
    if (typed.isBlank()) return NumberProblem.Empty
    val value = readNumber(typed) ?: return NumberProblem.NotNumber
    if (value < range.min || value > range.max) return NumberProblem.Range
    val steps = (value - range.min) / (range.step ?: 1.0)
    if (kotlin.math.abs(steps - kotlin.math.round(steps)) > 1e-9) return NumberProblem.Step
    return null
}

/** A typed number, with Persian and Arabic digits and decimal marks read too. */
internal fun readNumber(typed: String): Double? {
    val ascii = StringBuilder()
    for (char in typed.trim()) {
        ascii.append(
            when (char) {
                in '۰'..'۹' -> '0' + (char - '۰')
                in '٠'..'٩' -> '0' + (char - '٠')
                '٫', ',' -> '.'
                else -> char
            },
        )
    }
    return ascii.toString().toDoubleOrNull()
}

/** A number as people write it: 2, not 2.0. */
internal fun plain(value: Double): String =
    if (value == kotlin.math.floor(value) && kotlin.math.abs(value) < 1e15) value.toLong().toString() else value.toString()

/**
 * What a question's draft answers, or null while it is not a full answer. Write your own replaces the
 * number on a number, replaces the pick on a single choice, and adds to the picks on a multi choice.
 */
internal fun itemOf(
    node: QuestionNode,
    draft: Draft,
): AnswerItem? {
    val own = if (draft.ownOn) draft.own.trim() else ""
    if (draft.ownOn && own.isEmpty()) return null
    val range = node.number
    if (range != null) {
        if (own.isNotEmpty()) return AnswerItem(node.id, own = own)
        if (numberProblem(range, draft.number) != null) return null
        return AnswerItem(node.id, number = readNumber(draft.number))
    }
    if (draft.picked.isEmpty() && own.isEmpty()) return null
    return AnswerItem(node.id, picked = draft.picked, own = own.ifEmpty { null })
}
