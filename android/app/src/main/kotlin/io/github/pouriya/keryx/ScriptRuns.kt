package io.github.pouriya.keryx

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.encodeToJsonElement
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledExecutorService

internal data class ScriptKey(val chat: String, val seq: Long)

internal enum class ScriptPhase {
    Ready,
    Checking,
    Retry,
    Working,
    Approval,
    WaitingScreen,
    WaitingConnection,
    OtherDevice,
    LinkedDevice,
    Finished,
}

internal enum class ScriptDecision { Yes, No, Always, Never }

@Serializable
internal data class ScriptAction(val task: String, val arguments: JsonObject) {
    val type get() = arguments.scriptText("type")
    val place get() = arguments.scriptText("place")
}

internal fun JsonObject.scriptText(key: String) = (get(key) as? JsonPrimitive)?.contentOrNull

internal data class ScriptCardState(
    val phase: ScriptPhase = ScriptPhase.Ready,
    val action: ScriptAction? = null,
    val status: String? = null,
    val result: ScriptResult? = null,
    val otherDevice: Boolean = false,
    val autoStarted: Boolean = false,
    val previous: Long? = null,
)

internal fun ScriptCardState.previewStatus(): String? =
    when (phase) {
        ScriptPhase.Finished -> result?.status ?: status
        ScriptPhase.Approval -> "approval"
        ScriptPhase.Working, ScriptPhase.WaitingConnection, ScriptPhase.WaitingScreen, ScriptPhase.OtherDevice -> "running"
        else -> null
    }

internal data class ScriptUi(
    val cards: Map<ScriptKey, ScriptCardState> = emptyMap(),
    val policies: Map<String, ScriptPolicy> = emptyMap(),
)

internal data class ScriptNavigation(
    val id: String,
    val place: String,
    val chat: String?,
    val seq: Long?,
    val query: String?,
)

/** The account engine owns the state and persists every transition. Only evaluation leaves its thread. */
internal class ScriptRuns(
    private val thread: ScheduledExecutorService,
    private val feed: (Input) -> Unit,
    private val submit: (String, Command) -> Unit,
    private val device: () -> String?,
    private val account: () -> String?,
    private val requestExists: (ScriptKey) -> Boolean,
    private val changed: (ScriptKey, String?) -> Unit,
) {
    private data class Offer(val agent: String, val request: ScriptRequest)

    private class Run(var agent: String) {
        var journal: String? = null
        var waitingSave: SavedStep? = null
        var evaluating = false
        var dispatched: String? = null
        var action: ScriptAction? = null
        var result: ScriptResult? = null
    }

    private data class SavedStep(val revision: Long, val journal: String)

    private data class ClaimLookup(val key: ScriptKey, val manual: Boolean)

    private val offers = HashMap<ScriptKey, Offer>()
    private val runs = HashMap<ScriptKey, Run>()
    private val chats = HashMap<String, ChatItem>()
    private val profiles = HashMap<String, ShownProfile>()
    private val completions = HashMap<ScriptKey, ScriptCompletion>()
    private val claims = HashMap<ScriptKey, ScriptClaim>()
    private val watching = HashSet<ScriptKey>()
    private val probed = HashSet<ScriptKey>()
    private val claimLookups = HashMap<Long, ClaimLookup>()
    private val auto = HashMap<ScriptKey, Long>()
    private val autoStarted = HashSet<ScriptKey>()
    private val actions = HashMap<String, ScriptKey>()
    private val reads = HashMap<String, ScriptKey>()
    private var nextTag = Long.MAX_VALUE
    private var generation = 0L
    private var defaultPolicy = ScriptPolicy()
    private var loaded = false
    private var connected = false
    private var visible = false
    private val state = MutableStateFlow(ScriptUi())
    val ui = state.asStateFlow()
    private val pendingNavigation = MutableStateFlow<ScriptNavigation?>(null)
    val navigation = pendingNavigation.asStateFlow()

    fun reset() {
        generation++
        offers.clear()
        runs.clear()
        chats.clear()
        profiles.clear()
        completions.clear()
        claims.clear()
        watching.clear()
        probed.clear()
        claimLookups.clear()
        auto.clear()
        autoStarted.clear()
        actions.clear()
        reads.clear()
        defaultPolicy = ScriptPolicy()
        loaded = false
        connected = false
        visible = false
        pendingNavigation.value = null
        state.value = ScriptUi()
    }

    fun load() {
        if (!loaded && device() != null) feed(Input.ReadScriptRuns)
    }

    fun storageRetried() {
        for ((key, run) in runs.toMap()) {
            val pending = run.waitingSave ?: continue
            if (requestExists(key)) feed(Input.SaveScriptRun(pending.journal))
        }
    }

    fun observe(key: ScriptKey) =
        thread.execute {
            watching.add(key)
            probe(key)
        }

    fun tap(
        key: ScriptKey,
        action: ScriptClaimAction,
    ) = thread.execute {
        if (!loaded || offers[key] == null || !requestExists(key)) return@execute
        val phase = state.value.cards[key]?.phase ?: ScriptPhase.Ready
        if (phase != ScriptPhase.Ready && phase != ScriptPhase.Retry) return@execute
        if (!connected) {
            card(key, ScriptPhase.Retry)
            return@execute
        }
        claim(key, action, manual = true)
    }

    fun mode(
        agent: String,
        mode: ScriptMode,
    ) = thread.execute {
        if (!loaded || (mode == ScriptMode.Auto && !owns(agent))) return@execute
        val policy = policy(agent).copy(mode = mode)
        feed(Input.SetScriptPolicy(agent, policy))
        state.value = state.value.copy(policies = state.value.policies + (agent to policy))
        refreshApprovals(agent)
    }

    fun decide(
        key: ScriptKey,
        action: ScriptAction,
        decision: ScriptDecision,
    ) = thread.execute {
        val run = runs[key] ?: return@execute
        if (state.value.cards[key]?.action != action || run.waitingSave != null || run.evaluating) return@execute
        step(key, run, "decide") { put("decision", decision.name.lowercase()) }
    }

    fun stop(key: ScriptKey) =
        thread.execute {
            val run = runs[key] ?: return@execute
            if (state.value.cards[key]?.phase == ScriptPhase.Approval && run.waitingSave == null && !run.evaluating) {
                step(key, run, "stop")
            }
        }

    fun visible(on: Boolean) =
        thread.execute {
            visible = on
            if (on) locateNext()
        }

    fun navigated(
        id: String,
        error: String?,
    ) = thread.execute {
        if (pendingNavigation.value?.id != id) return@execute
        pendingNavigation.value = null
        val key = actions[id]
        if (key != null) {
            if (error == "background") {
                card(key, ScriptPhase.WaitingScreen)
                visible = false
            } else {
                outcome(id, error = error)
            }
        }
        locateNext()
    }

    fun event(event: Event) {
        when (event) {
            is Event.ScriptRuns -> restore(event)
            is Event.ScriptRunSaved -> saved(event)
            is Event.ScriptClaimState -> claimEvent(event)
            is Event.ScriptOffered -> offered(ScriptKey(event.chat, event.seq))
            is Event.ScriptSearchHits -> {
                if (reads.remove(event.id) != null) outcome(event.id, event.result ?: JsonNull, event.code)
            }
            is Event.ChatPreviews -> {
                updateChats(event.chat_list)
                for (preview in event.preview_list) {
                    (preview.content as? PreviewContent.Message)?.message?.let(::message)
                }
            }
            is Event.Chats -> updateChats(event.chat_list)
            is Event.Message -> message(event.message)
            is Event.Profile -> {
                val agent = event.profile.account
                val wasOwner = owns(agent)
                profiles[agent] = event.profile
                if (wasOwner != owns(agent)) refreshApprovals(agent)
                for (key in auto.keys.filter { offers[it]?.agent == agent }) tryAuto(key)
            }
            is Event.Outbox -> outbox(event)
            is Event.Answered -> {
                val lookup = claimLookups.remove(event.tag) ?: return
                if (event.code != null) claimFailed(lookup)
            }
            is Event.Removed -> {
                val key = ScriptKey(event.chat, event.seq)
                deleted(key)
            }
            is Event.Deleted -> deleted(ScriptKey(event.chat, event.target_seq))
            is Event.ChatLeft -> {
                chats.remove(event.chat)
                for (key in (runs.keys + offers.keys).filter { it.chat == event.chat }) remove(key)
            }
            Event.ArchiveSynced -> {
                connected = true
                load()
                for (key in watching.toList()) probe(key)
                for (key in auto.keys.toList()) tryAuto(key)
            }
            Event.Offline -> {
                connected = false
                probed.clear()
                val pending = claimLookups.values.toList()
                claimLookups.clear()
                for (lookup in pending) claimFailed(lookup)
            }
            else -> Unit
        }
    }

    private fun updateChats(list: List<ChatItem>) {
        for (chat in list) chats[chat.chat] = chat
        if (loaded) {
            for ((key, run) in runs.toMap()) {
                if (run.agent.isEmpty()) peer(key.chat)?.let { run.agent = it }
                if (run.agent.isNotEmpty() && run.journal != null && !state.value.cards.containsKey(key)) {
                    step(key, run, "resume")
                }
            }
        }
    }

    private fun peer(chat: String): String? =
        chats[chat]?.takeIf { it.type == 1 }?.mark_list?.firstOrNull { it.account != account() }?.account

    private fun owns(agent: String): Boolean = account()?.let { profiles[agent]?.owner == it } == true

    private fun policy(agent: String): ScriptPolicy {
        val saved = state.value.policies[agent] ?: defaultPolicy
        val mode = if (saved.mode == ScriptMode.Auto && !owns(agent)) ScriptMode.Restricted else saved.mode
        return saved.copy(mode = mode, available = defaultPolicy.available)
    }

    private fun restore(event: Event.ScriptRuns) {
        if (loaded) return
        loaded = true
        defaultPolicy = event.default_policy ?: ScriptPolicy()
        state.value = state.value.copy(policies = event.policy_list)
        for (completion in event.completion_list) {
            val key = ScriptKey(completion.chat, completion.request)
            completions[key] = completion
            if (state.value.cards[key]?.phase != ScriptPhase.Finished) {
                card(key, ScriptPhase.Finished, status = completion.status, otherDevice = completion.device != device())
            }
        }
        for (key in offers.keys) markLink(key)
        for (encoded in event.journal_list) {
            val data = runCatching { wire.parseToJsonElement(encoded) as? JsonObject }.getOrNull() ?: continue
            val keyData = data["key"] as? JsonObject ?: continue
            val chat = keyData.scriptText("chat") ?: continue
            val seq = keyData.scriptText("request")?.toLongOrNull() ?: continue
            val key = ScriptKey(chat, seq)
            if (keyData.scriptText("device") != device() || !requestExists(key) || key in completions) continue
            val run = Run(offers[key]?.agent ?: peer(chat).orEmpty())
            run.journal = encoded
            runs[key] = run
            if (run.agent.isNotEmpty()) step(key, run, "resume")
        }
        for (key in watching.toList()) probe(key)
    }

    private fun message(message: Shown) {
        if (!message.encrypted || message.problem != null) return
        val key = ScriptKey(message.chat, message.seq)
        message.script_request?.let { request ->
            val agent = message.account ?: return
            if (message.mine || peer(key.chat)?.let { it != agent } == true) return
            offers[key] = Offer(agent, request)
            markLink(key)
            runs[key]?.let { run ->
                if (run.agent.isEmpty()) {
                    run.agent = agent
                    step(key, run, "resume")
                }
            }
            if (key in watching) probe(key)
        }
        message.script_result?.let { result ->
            if (!message.mine || result.request >= message.seq) return
            val requestKey = ScriptKey(message.chat, result.request)
            val actor = message.device ?: return
            val previous = completions[requestKey]
            if (previous != null && previous.result != message.seq) return
            completions[requestKey] = ScriptCompletion(message.chat, result.request, result.status, message.seq, actor)
            recordResult(requestKey, result, actor != device())
        }
    }

    private fun linkedRun(key: ScriptKey): ScriptCompletion? {
        val previous = offers[key]?.request?.previous_request ?: return null
        if (previous >= key.seq) return null
        val earlier = ScriptKey(key.chat, previous)
        val terminal = completions[earlier] ?: return null
        return terminal.takeIf { it.result < key.seq && it.status != "declined" && requestExists(earlier) }
    }

    private fun markLink(key: ScriptKey) {
        val terminal = linkedRun(key) ?: return
        val phase = state.value.cards[key]?.phase ?: ScriptPhase.Ready
        if (phase == ScriptPhase.Ready || phase == ScriptPhase.Retry) {
            val linkedPhase = if (terminal.device == device()) phase else ScriptPhase.LinkedDevice
            card(key, linkedPhase, previous = terminal.request)
        }
    }

    private fun offered(key: ScriptKey) {
        val offer = offers[key] ?: return
        if (!loaded || state.value.policies[offer.agent]?.mode != ScriptMode.Auto) return
        val terminal = linkedRun(key) ?: return
        if (terminal.device != device()) return
        auto[key] = terminal.request
        tryAuto(key)
    }

    private fun tryAuto(key: ScriptKey) {
        val offer = offers[key] ?: return
        if (!connected || !requestExists(key) || key in runs || key in claims || key in completions) return
        if (policy(offer.agent).mode != ScriptMode.Auto) {
            if (profiles[offer.agent] == null) feed(Input.Run(Command.Profile(offer.agent)))
            return
        }
        if (state.value.cards[key]?.phase != null && state.value.cards[key]?.phase != ScriptPhase.Ready) return
        val previous = auto.remove(key) ?: return
        autoStarted.add(key)
        card(key, ScriptPhase.Ready, previous = previous)
        claim(key, ScriptClaimAction.Run, manual = false)
    }

    private fun probe(key: ScriptKey) {
        if (!connected || !loaded || key in runs || key in completions || key !in offers ||
            state.value.cards[key]?.phase == ScriptPhase.Finished || !probed.add(key)
        ) {
            return
        }
        val tag = nextTag--
        claimLookups[tag] = ClaimLookup(key, manual = false)
        feed(Input.Tagged(tag, Command.ScriptClaimStatus(key.chat, key.seq)))
    }

    private fun claim(
        key: ScriptKey,
        action: ScriptClaimAction,
        manual: Boolean,
    ) {
        if (peer(key.chat) != offers[key]?.agent || key in runs || state.value.cards[key]?.phase == ScriptPhase.Finished ||
            linkedRun(key)?.let { it.device != device() } == true
        ) {
            return
        }
        val tag = nextTag--
        probed.add(key)
        claimLookups[tag] = ClaimLookup(key, manual)
        card(key, ScriptPhase.Checking)
        feed(Input.Tagged(tag, Command.ClaimScript(key.chat, key.seq, action)))
    }

    private fun claimFailed(lookup: ClaimLookup) {
        val key = lookup.key
        if (state.value.cards[key]?.phase == ScriptPhase.Checking) {
            autoStarted.remove(key)
            card(key, if (lookup.manual) ScriptPhase.Retry else ScriptPhase.Ready)
        }
    }

    private fun claimEvent(event: Event.ScriptClaimState) {
        val key = ScriptKey(event.chat, event.seq)
        val claim = event.claim ?: return
        val offer = offers[key] ?: return
        val own = device() ?: return
        claims[key] = claim
        if (key in completions || state.value.cards[key]?.phase == ScriptPhase.Finished) return
        if (claim.device != own) {
            card(key, ScriptPhase.OtherDevice)
        } else if (loaded && key !in runs && requestExists(key)) {
            val run = Run(offer.agent)
            runs[key] = run
            step(key, run, if (claim.action == ScriptClaimAction.Run) "start" else "deny") {
                put(
                    "key",
                    buildJsonObject {
                        put("device", own)
                        put("chat", key.chat)
                        put("request", key.seq)
                    },
                )
                put("request", wire.encodeToJsonElement(offer.request))
            }
        }
    }

    private fun step(
        key: ScriptKey,
        run: Run,
        type: String,
        arguments: kotlinx.serialization.json.JsonObjectBuilder.() -> Unit = {},
    ) {
        if (run.evaluating || run.waitingSave != null || !requestExists(key)) return
        run.evaluating = true
        card(key, ScriptPhase.Working)
        val policy = policy(run.agent)
        val journal = run.journal
        val started = generation
        evaluator.execute {
            val result =
                runCatching {
                    val input =
                        buildJsonObject {
                            put("type", type)
                            put("policy", wire.encodeToJsonElement(policy))
                            journal?.let { put("journal", it) }
                            arguments()
                        }
                    wire.parseToJsonElement(Core.scriptStep(input.toString())) as? JsonObject
                }.getOrNull()
            thread.execute delivery@{
                if (generation != started || runs[key] !== run) return@delivery
                run.evaluating = false
                if (requestExists(key)) acceptStep(key, run, result, policy)
            }
        }
    }

    private fun acceptStep(
        key: ScriptKey,
        run: Run,
        answer: JsonObject?,
        usedPolicy: ScriptPolicy,
    ) {
        when (answer?.scriptText("type")) {
            "save" -> {
                val revision = answer.scriptText("revision")?.toLongOrNull() ?: return
                val journal = answer.scriptText("journal") ?: return
                val changed = wire.decodeFromJsonElement<ScriptPolicy>(answer.getValue("policy"))
                if (usedPolicy.grants != changed.grants) {
                    val current = policy(run.agent)
                    val combined = current.copy(grants = current.grants + changed.grants.filter { usedPolicy.grants[it.key] != it.value })
                    feed(Input.SetScriptPolicy(run.agent, combined))
                    state.value = state.value.copy(policies = state.value.policies + (run.agent to combined))
                }
                run.waitingSave = SavedStep(revision, journal)
                feed(Input.SaveScriptRun(journal))
            }
            "approve" -> {
                val action = wire.decodeFromJsonElement<ScriptAction>(answer.getValue("action"))
                if (policy(run.agent) != usedPolicy) {
                    step(key, run, "resume")
                } else {
                    card(key, ScriptPhase.Approval, action)
                }
            }
            "run" -> dispatch(key, run, answer)
            "finish" -> {
                val id = answer.scriptText("id") ?: return
                val result = wire.decodeFromJsonElement<ScriptResult>(answer.getValue("result"))
                run.result = result
                run.dispatched = id
                actions[id] = key
                card(key, ScriptPhase.WaitingConnection)
                submit(id, Command.SendScriptResult(key.chat, result))
            }
            else -> card(key, ScriptPhase.Finished, status = "script_error")
        }
    }

    private fun saved(event: Event.ScriptRunSaved) {
        val key = ScriptKey(event.chat, event.request)
        val run = runs[key] ?: return
        val pending = run.waitingSave ?: return
        if (pending.revision != event.revision) return
        run.journal = pending.journal
        run.waitingSave = null
        step(key, run, "resume")
    }

    private fun dispatch(
        key: ScriptKey,
        run: Run,
        answer: JsonObject,
    ) {
        val id = answer.scriptText("id") ?: return
        if (run.dispatched != null) return
        val action = wire.decodeFromJsonElement<ScriptAction>(answer.getValue("action"))
        run.dispatched = id
        run.action = action
        actions[id] = key
        when (action.type) {
            "search_messages" -> {
                val query = action.arguments.scriptText("query") ?: return outcome(id, error = "bad_search")
                reads[id] = key
                feed(Input.ScriptSearch(id, query))
            }
            "send_text" -> {
                val command = wire.decodeFromJsonElement<Command>(answer.getValue("command"))
                card(key, ScriptPhase.WaitingConnection)
                submit(id, command)
            }
            "ui_goto" -> {
                card(key, ScriptPhase.WaitingScreen)
                locateNext()
            }
            "share_result" -> outcome(id)
            else -> outcome(id, error = "unavailable")
        }
    }

    private fun locateNext() {
        if (!visible || pendingNavigation.value != null) return
        val entry = runs.entries.firstOrNull { state.value.cards[it.key]?.phase == ScriptPhase.WaitingScreen } ?: return
        val id = entry.value.dispatched ?: return
        val arguments = entry.value.action?.arguments ?: return
        val place = arguments.scriptText("place") ?: return outcome(id, error = "bad_navigation")
        val chat = arguments.scriptText("chat")
        val seq = (arguments["seq"] as? JsonPrimitive)?.longOrNull
        pendingNavigation.value = ScriptNavigation(id, place, chat, seq, arguments.scriptText("query"))
    }

    private fun outbox(event: Event.Outbox) {
        val key = actions[event.id] ?: return
        val run = runs[key] ?: return
        when (event.status.state) {
            "succeeded" -> {
                val seq = event.status.seq ?: return
                val result = run.result
                if (result != null) {
                    device()?.let { completions[key] = ScriptCompletion(key.chat, key.seq, result.status, seq, it) }
                    recordResult(key, result, otherDevice = false)
                } else {
                    outcome(event.id, buildJsonObject { put("seq", seq) })
                }
            }
            "outcome_unknown" -> {
                // Sync can still confirm this write. Keep waiting for its stable action ID.
                card(key, ScriptPhase.WaitingConnection, status = "outcome_unknown")
            }
            "queued", "attempting", "retrying", "unsaved" -> card(key, ScriptPhase.WaitingConnection)
            "failed", "discarded" -> {
                if (run.result != null) {
                    card(key, ScriptPhase.Finished, status = event.status.code ?: "script_error")
                } else {
                    outcome(event.id, error = event.failureCode() ?: "script_action_failed")
                }
            }
        }
    }

    private fun outcome(
        id: String,
        value: JsonElement = JsonNull,
        error: String? = null,
    ) {
        val key = actions.remove(id) ?: return
        val run = runs[key] ?: return
        run.dispatched = null
        run.action = null
        step(key, run, "completed") {
            put("id", id)
            if (error == null) put("value", value) else put("error", error)
        }
    }

    private fun refreshApprovals(agent: String) {
        for ((key, run) in runs) {
            if (run.agent == agent && state.value.cards[key]?.phase == ScriptPhase.Approval) step(key, run, "resume")
        }
    }

    private fun recordResult(
        key: ScriptKey,
        result: ScriptResult,
        otherDevice: Boolean,
    ) {
        runs.remove(key)?.dispatched?.let(actions::remove)
        card(key, ScriptPhase.Finished, status = result.status, result = result, otherDevice = otherDevice)
    }

    private fun deleted(key: ScriptKey) {
        if (key in offers || key in runs || key in completions) remove(key)
        completions.entries.firstOrNull { (request, completion) -> request.chat == key.chat && completion.result == key.seq }?.let {
            card(it.key, ScriptPhase.Finished, status = it.value.status, otherDevice = it.value.device != device())
        }
    }

    private fun remove(key: ScriptKey) {
        offers.remove(key)
        runs.remove(key)?.dispatched?.let { id ->
            actions.remove(id)
            reads.remove(id)
            if (pendingNavigation.value?.id == id) pendingNavigation.value = null
        }
        completions.remove(key)
        claims.remove(key)
        watching.remove(key)
        probed.remove(key)
        auto.remove(key)
        autoStarted.remove(key)
        state.value = state.value.copy(cards = state.value.cards - key)
    }

    private fun card(
        key: ScriptKey,
        phase: ScriptPhase,
        action: ScriptAction? = null,
        status: String? = null,
        result: ScriptResult? = null,
        otherDevice: Boolean = false,
        previous: Long? = state.value.cards[key]?.previous,
    ) {
        val card = ScriptCardState(phase, action, status, result, otherDevice, key in autoStarted, previous)
        state.value = state.value.copy(cards = state.value.cards + (key to card))
        changed(key, card.previewStatus())
    }

    companion object {
        // One interpreter at a time across accounts. UI, WebSocket handling and saves use their own threads.
        private val evaluator = Executors.newSingleThreadExecutor()
    }
}
