package io.github.pouriya.keryx

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

internal data class ScriptCardControls(
    val state: ScriptCardState?,
    val onRead: () -> Unit,
    val onRun: (() -> Unit)?,
    val onDeny: (() -> Unit)?,
    val onReview: () -> Unit,
    val onStop: () -> Unit,
    val onPrevious: (Long) -> Unit,
)

@Composable
internal fun ScriptCard(
    request: ScriptRequest,
    controls: ScriptCardControls,
    selecting: Boolean,
    onSelect: () -> Unit,
    stamp: @Composable () -> Unit,
    quote: (@Composable () -> Unit)?,
    modifier: Modifier = Modifier,
) {
    val ink = ink()
    val state = controls.state
    val accent = accentText()
    val quiet = ink.muted
    val danger = if (isDark()) Color(0xFFFFADB6) else Color(0xFFA33A46)
    Column(modifier.padding(start = 11.dp, end = 11.dp, top = 10.dp, bottom = 5.dp)) {
        quote?.invoke()
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Row(
                Modifier.weight(1f),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Glyph(Glyphs.script, accent, 15.dp)
                Text(stringResource(R.string.script_request), color = accent, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
            }
            if (!selecting) ScriptButton(stringResource(R.string.script_view), accent, onClick = controls.onRead)
        }
        state?.previous?.let { previous ->
            ScriptButton(stringResource(R.string.script_previous), accent, enabled = !selecting) { controls.onPrevious(previous) }
        }
        Text(
            request.title,
            Modifier.padding(top = 5.dp),
            color = ink.text,
            fontWeight = FontWeight.Bold,
            fontSize = 16.sp,
            lineHeight = 21.sp,
            style = scriptTextStyle,
        )
        Text(
            request.preview,
            Modifier.padding(top = 3.dp),
            color = quiet,
            fontSize = 13.sp,
            lineHeight = 18.sp,
            style = scriptTextStyle,
        )
        if (state != null && state.phase != ScriptPhase.Ready) {
            Column(
                Modifier.padding(top = 8.dp).fillMaxWidth()
                    .background(ink.page, RoundedCornerShape(10.dp)).padding(8.dp),
                verticalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                Text(
                    scriptStatus(state),
                    color = if (state.phase == ScriptPhase.Retry || state.result?.status == "declined") danger else ink.text,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.Bold,
                )
                state.action?.let {
                    Text(stringResource(it.operationLabel()), color = quiet, fontSize = 12.sp)
                }
                scriptFailureDetail(state.result?.status ?: state.status)?.let {
                    Text(stringResource(it), color = quiet, fontSize = 12.sp)
                }
                if (state.autoStarted) Text(stringResource(R.string.script_auto_started), color = quiet, fontSize = 12.sp)
                state.result?.let { result ->
                    (result.output as? JsonPrimitive)?.contentOrNull?.let { output ->
                        Text(stringResource(R.string.script_output_sent), color = quiet, fontSize = 12.sp)
                        Text(output, color = ink.text, fontSize = 13.sp, lineHeight = 18.sp, style = scriptTextStyle)
                    }
                    val receipts = result.action_list.filterIsInstance<JsonObject>()
                    if (receipts.isNotEmpty()) {
                        Text(
                            stringResource(R.string.script_recorded_actions, exact(receipts.size.toLong())),
                            color = quiet,
                            fontSize = 12.sp,
                        )
                    }
                }
            }
        }
        if (selecting) {
            Box(Modifier.fillMaxWidth().heightIn(min = 16.dp).clickable(onClick = onSelect))
        } else {
            when (state?.phase) {
                null, ScriptPhase.Ready, ScriptPhase.Retry ->
                    if (controls.onDeny != null || controls.onRun != null) {
                        ScriptButtonRow(Modifier.padding(top = 8.dp)) {
                            controls.onDeny?.let {
                                ScriptButton(
                                    stringResource(R.string.script_deny),
                                    danger,
                                    Modifier.weight(1f),
                                    tinted = true,
                                    onClick = it,
                                )
                            }
                            controls.onRun?.let {
                                ScriptButton(
                                    stringResource(R.string.script_run),
                                    Color.White,
                                    Modifier.weight(1f),
                                    primary = true,
                                    onClick = it,
                                )
                            }
                        }
                    }
                ScriptPhase.Approval -> {
                    val label = if (state.action?.type == "share_result") R.string.script_review_result else R.string.script_review_action
                    ScriptButtonRow(Modifier.padding(top = 8.dp)) {
                        ScriptButton(
                            stringResource(R.string.script_stop),
                            danger,
                            Modifier.weight(1f),
                            tinted = true,
                            onClick = controls.onStop,
                        )
                        ScriptButton(stringResource(label), Color.White, Modifier.weight(1f), primary = true, onClick = controls.onReview)
                    }
                }
                else -> Unit
            }
        }
        CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
            Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.CenterEnd) { stamp() }
        }
    }
}

private val scriptTextStyle = TextStyle(textDirection = TextDirection.Content, fontFamily = keryxVazir)

@Composable
private fun scriptStatus(state: ScriptCardState): String =
    stringResource(
        when (state.phase) {
            ScriptPhase.Ready -> R.string.script_request
            ScriptPhase.Checking -> R.string.script_connecting
            ScriptPhase.Retry -> R.string.script_retry
            ScriptPhase.Working -> R.string.script_working
            ScriptPhase.Approval -> if (state.action?.type == "share_result") R.string.script_result_ready else R.string.script_approval
            ScriptPhase.OtherDevice -> R.string.script_other_active
            ScriptPhase.LinkedDevice -> R.string.script_linked_device
            ScriptPhase.WaitingConnection ->
                if (state.status == "outcome_unknown") R.string.script_confirming_send else R.string.script_wait_connection
            ScriptPhase.WaitingScreen -> R.string.script_wait_screen
            ScriptPhase.Finished ->
                when (state.result?.status ?: state.status) {
                    "declined" -> R.string.script_declined
                    "stopped" -> R.string.script_stopped
                    "done" -> if (state.otherDevice) R.string.script_other_completed else R.string.script_completed
                    else -> R.string.script_failed
                }
        },
    )

private fun scriptFailureDetail(status: String?): Int? =
    when (status) {
        "bad_script_task" -> R.string.script_bad_task
        "bad_argument" -> R.string.script_bad_argument
        "bad_script" -> R.string.script_bad_source
        "unsupported" -> R.string.script_unsupported
        "script_timeout" -> R.string.script_timeout
        "script_memory_limit" -> R.string.script_memory_limit
        "script_action_limit" -> R.string.script_action_limit
        "script_output_limit" -> R.string.script_output_limit
        "script_replay_mismatch" -> R.string.script_replay_mismatch
        else -> null
    }

@Composable
internal fun ScriptModeChip(
    mode: ScriptMode,
    onClick: () -> Unit,
) {
    val ink = ink()
    val shape = RoundedCornerShape(8.dp)
    Row(
        Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = onClick),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier.clip(shape).border(1.dp, ink.muted.copy(alpha = 0.46f), shape).padding(horizontal = 8.dp, vertical = 6.dp),
            horizontalArrangement = Arrangement.spacedBy(5.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                stringResource(mode.label()),
                color = ink.text,
                fontFamily = keryxVazir,
                fontSize = 12.sp,
                fontWeight = FontWeight.Bold,
                maxLines = 1,
            )
            Glyph(GroupGlyphs.down, ink.muted, 14.dp)
        }
    }
}

private fun ScriptMode.label(): Int =
    when (this) {
        ScriptMode.ReadOnly -> R.string.script_read_only
        ScriptMode.Restricted -> R.string.script_restricted
        ScriptMode.Auto -> R.string.script_auto
    }

@Composable
internal fun ScriptModeDialog(
    mode: ScriptMode,
    ownsAgent: Boolean,
    onClose: () -> Unit,
    onMode: (ScriptMode) -> Unit,
) {
    val ink = ink()
    Dialog(
        onDismissRequest = onClose,
        properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
    ) {
        Box(Modifier.fillMaxSize()) {
            Box(Modifier.matchParentSize().pointerInput(onClose) { detectTapGestures { onClose() } })
            Box(
                Modifier.fillMaxSize().safeDrawingPadding().padding(horizontal = 24.dp, vertical = 16.dp),
                contentAlignment = Alignment.Center,
            ) {
                val shape = RoundedCornerShape(16.dp)
                Column(
                    Modifier.widthIn(max = 360.dp).fillMaxWidth().clip(shape).background(ink.page).border(1.dp, ink.line, shape)
                        .verticalScroll(rememberScrollState()).padding(start = 16.dp, top = 6.dp, end = 12.dp, bottom = 12.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    ScriptPanelTitle(stringResource(R.string.script_mode), onClose)
                    Text(
                        stringResource(R.string.script_mode_device),
                        Modifier.padding(bottom = 4.dp),
                        color = ink.muted,
                        fontSize = 13.sp,
                    )
                    for (option in listOf(ScriptMode.Restricted, ScriptMode.ReadOnly, ScriptMode.Auto)) {
                        ScriptModeOption(option, option == mode, option != ScriptMode.Auto || ownsAgent) { onMode(option) }
                    }
                }
            }
        }
    }
}

@Composable
private fun ScriptModeOption(
    option: ScriptMode,
    chosen: Boolean,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    val ink = ink()
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).background(if (chosen) ink.line.copy(alpha = 0.55f) else Color.Transparent)
            .semantics { selected = chosen }.clickable(enabled = enabled, role = Role.RadioButton, onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 9.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
            Text(
                stringResource(option.label()),
                color = if (enabled) ink.text else ink.muted,
                fontWeight = FontWeight.Bold,
                fontSize = 15.sp,
            )
            Text(
                stringResource(
                    when {
                        !enabled -> R.string.script_mode_owner
                        option == ScriptMode.Restricted -> R.string.script_mode_restricted
                        option == ScriptMode.ReadOnly -> R.string.script_mode_read
                        else -> R.string.script_mode_auto
                    },
                ),
                color = ink.muted,
                fontSize = 13.sp,
                lineHeight = 18.sp,
            )
        }
        if (chosen) Glyph(Glyphs.check, accentText(), 18.dp)
    }
}

@Composable
internal fun ScriptActionSheet(
    action: ScriptAction,
    agentName: String,
    chatName: (String) -> String?,
    personName: (String) -> String?,
    onClose: () -> Unit,
    onDecide: (ScriptDecision) -> Unit,
) {
    ScriptSheet(stringResource(action.operationLabel()), onClose) {
        val ink = ink()
        Column(
            Modifier.fillMaxWidth().background(accentText().copy(alpha = 0.09f), RoundedCornerShape(12.dp)).padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            ScriptFact(R.string.script_agent_task, action.task)
        }
        val args = action.arguments
        val chat = args.scriptText("chat")
        if (action.type == "share_result") {
            ScriptFact(R.string.script_recipient, agentName)
        }
        if (chat != null) {
            ScriptFact(
                if (action.type == "send_text") R.string.script_recipient else R.string.script_conversation,
                chatName(chat) ?: chat,
            )
        }
        for ((key, label) in scriptArguments) {
            args.scriptText(key)?.let { ScriptFact(label, it) }
        }
        if (action.type == "send_text") {
            val mentions = (args["mentions"] as? kotlinx.serialization.json.JsonArray).orEmpty().filterIsInstance<JsonPrimitive>()
            if (mentions.isNotEmpty()) {
                ScriptFact(R.string.script_mentions, mentions.joinToString { personName(it.content) ?: it.content })
            }
        }
        args.scriptText("text")?.let {
            ScriptFact(if (action.type == "share_result") R.string.script_exact_output else R.string.script_message_text, it)
        }
        val caution = if (isDark()) Color(0xFFF0CB83) else Color(0xFF885800)
        ScriptButtonRow {
            ScriptButton(stringResource(R.string.script_no), caution, Modifier.weight(1f), tinted = true) { onDecide(ScriptDecision.No) }
            ScriptButton(stringResource(R.string.script_yes), Color.White, Modifier.weight(1f), primary = true) {
                onDecide(ScriptDecision.Yes)
            }
        }
        ScriptButtonRow {
            ScriptButton(stringResource(R.string.script_never), ink.danger, Modifier.weight(1f), tinted = true) {
                onDecide(ScriptDecision.Never)
            }
            ScriptButton(stringResource(R.string.script_always), ink.reached, Modifier.weight(1f), tinted = true) {
                onDecide(ScriptDecision.Always)
            }
        }
        Text(stringResource(R.string.script_grant_scope), color = ink.muted, fontSize = 12.sp, lineHeight = 17.sp)
    }
}

private val scriptArguments =
    listOf(
        "query" to R.string.script_query,
        "seq" to R.string.script_message_number,
        "topic" to R.string.script_topic,
        "thread" to R.string.script_thread,
        "reply" to R.string.script_reply,
    )

private fun ScriptAction.operationLabel(): Int =
    when (type) {
        "search_messages" -> R.string.script_search
        "send_text" -> R.string.script_send
        "ui_goto" ->
            when (place) {
                "message" -> R.string.script_open_message
                "search" -> R.string.script_open_search
                else -> R.string.script_open_chat
            }
        "share_result" -> R.string.script_share
        else -> R.string.script_approval
    }

@Composable
private fun ScriptFact(
    label: Int,
    value: String,
) {
    val ink = ink()
    Column(verticalArrangement = Arrangement.spacedBy(3.dp)) {
        Text(stringResource(label), color = ink.muted, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
        Text(value, color = ink.text, fontSize = 14.sp, lineHeight = 20.sp, style = scriptTextStyle)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ScriptSheet(
    title: String,
    onClose: () -> Unit,
    content: @Composable () -> Unit,
) {
    val ink = ink()
    ModalBottomSheet(
        onDismissRequest = onClose,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = ink.page,
    ) {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(start = 18.dp, end = 18.dp, bottom = 20.dp),
            verticalArrangement = Arrangement.spacedBy(11.dp),
        ) {
            ScriptPanelTitle(title, onClose)
            content()
        }
    }
}

@Composable
private fun ScriptPanelTitle(
    title: String,
    onClose: () -> Unit,
) {
    val ink = ink()
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text(title, Modifier.weight(1f), color = ink.text, fontSize = 20.sp, fontWeight = FontWeight.Bold)
        IconButton(stringResource(R.string.script_close), onClose, 48.dp) { Glyph(Glyphs.cross, ink.muted) }
    }
}

@Composable
private fun ScriptButtonRow(
    modifier: Modifier = Modifier,
    content: @Composable RowScope.() -> Unit,
) {
    Row(modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp), content = content)
}

@Composable
private fun ScriptButton(
    label: String,
    tone: Color,
    modifier: Modifier = Modifier,
    primary: Boolean = false,
    tinted: Boolean = false,
    enabled: Boolean = true,
    onClick: () -> Unit,
) {
    val shape = RoundedCornerShape(10.dp)
    val surface =
        when {
            primary -> Modifier.background(buttonBlue)
            tinted -> Modifier.background(tone.copy(alpha = 0.10f)).border(1.dp, tone.copy(alpha = 0.55f), shape)
            else -> Modifier.border(1.dp, ink().muted.copy(alpha = 0.46f), shape)
        }
    Box(
        modifier.heightIn(min = 48.dp).clip(shape).then(surface).clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .padding(horizontal = 8.dp, vertical = 6.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            label,
            color = tone,
            fontFamily = keryxVazir,
            fontSize = 12.sp,
            fontWeight = FontWeight.Bold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
internal fun ScriptSourceViewer(
    request: ScriptRequest,
    onClose: () -> Unit,
) {
    val ink = ink()
    val dark = isDark()
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    val lines = remember(request.source) { request.source.lines() }
    Dialog(onDismissRequest = onClose, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        Column(
            Modifier.fillMaxSize().background(ink.page)
                .windowInsetsPadding(WindowInsets.statusBars).windowInsetsPadding(WindowInsets.navigationBars),
        ) {
            Row(
                Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(horizontal = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                IconButton(stringResource(R.string.back), onClose, 48.dp) { BackMark(ink.text, rtl) }
                Column(Modifier.weight(1f)) {
                    Text(stringResource(R.string.script_source), color = ink.text, fontSize = 18.sp, fontWeight = FontWeight.Bold)
                    Text(stringResource(R.string.script_read_only), color = ink.muted, fontSize = 13.sp)
                }
            }
            Text(
                request.title,
                Modifier.fillMaxWidth().padding(horizontal = 17.dp, vertical = 9.dp),
                color = ink.text,
                fontWeight = FontWeight.SemiBold,
                fontSize = 14.sp,
                style = scriptTextStyle,
            )
            CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
                val horizontal = rememberScrollState()
                // All rows share one horizontal offset, while vertical composition stays lazy for large scripts.
                androidx.compose.foundation.lazy.LazyColumn(
                    Modifier.fillMaxSize().background(incomingMessageFill(dark)).horizontalScroll(horizontal),
                    contentPadding = androidx.compose.foundation.layout.PaddingValues(12.dp),
                ) {
                    items(lines.size) { i ->
                        val line = lines[i]
                        val code = remember(line, dark) { highlightScript(line, dark) }
                        Row(Modifier.heightIn(min = 20.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text(
                                (i + 1).toString(),
                                Modifier.width(46.dp),
                                color = ink.muted,
                                fontSize = 12.sp,
                                fontFamily = FontFamily.Monospace,
                            )
                            Text(
                                code,
                                Modifier.widthIn(min = 240.dp),
                                color = ink.text,
                                fontSize = 13.sp,
                                fontFamily = FontFamily.Monospace,
                                softWrap = false,
                                style = TextStyle(textDirection = TextDirection.Ltr),
                            )
                        }
                    }
                }
            }
        }
    }
}

private val scriptTokens =
    Regex(
        """#[^\n]*|"(?:(?:\\.)|[^"\\])*"|'(?:(?:\\.)|[^'\\])*'|""" +
            """\b(?:and|break|continue|def|elif|else|False|for|if|in|lambda|None|not|or|pass|return|True)\b|""" +
            """\b\d+(?:\.\d+)?\b|\b(?:keryx|print)\b""",
    )

private fun highlightScript(
    line: String,
    dark: Boolean,
) = buildAnnotatedString {
    append(line.ifEmpty { " " })
    for (match in scriptTokens.findAll(line)) {
        val tone =
            when (match.value.first()) {
                '#' -> if (dark) Color(0xFFA4B2C4) else Color(0xFF586675)
                '"', '\'' -> if (dark) Color(0xFFA6DEB7) else Color(0xFF275F38)
                in '0'..'9' -> if (dark) Color(0xFFFFCA91) else Color(0xFF88480B)
                else -> if (dark) Color(0xFFB8C5FF) else Color(0xFF414D9B)
            }
        addStyle(SpanStyle(color = tone), match.range.first, match.range.last + 1)
    }
}
