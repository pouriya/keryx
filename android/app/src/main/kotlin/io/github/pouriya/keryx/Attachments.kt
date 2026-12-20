package io.github.pouriya.keryx

import android.Manifest
import android.annotation.SuppressLint
import android.content.ContentValues
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.media.MediaCodec
import android.media.MediaExtractor
import android.media.MediaMetadataRetriever
import android.media.MediaMuxer
import android.media.MediaPlayer
import android.media.MediaRecorder
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.SystemClock
import android.provider.MediaStore
import android.text.format.Formatter
import android.util.Xml
import android.widget.Toast
import android.widget.VideoView
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.blur
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.invisibleToUser
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import java.io.DataInputStream
import java.io.File
import java.io.IOException
import java.io.OutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.text.NumberFormat
import java.time.OffsetDateTime
import java.time.format.DateTimeFormatter
import java.util.Locale
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream

@Serializable
internal data class AttachmentPlace(val chat: String, val topic: String?, val thread: Long?, val reply: Pointer?)

internal data class StagedAttachment(val name: String, val spec: FileSpec?, val source: Uri, val action: String)

internal data class UploadAttachment(
    val place: AttachmentPlace,
    val handle: String,
    val name: String,
    val kind: Int,
    val done: Long,
    val total: Long,
    val active: Boolean,
    val failure: String?,
    val duration: Long?,
    val waveform: List<Int>?,
    val canRetry: Boolean,
    val canSkip: Boolean,
)

internal data class DownloadAttachment(
    val done: Long,
    val total: Long,
    val failed: Boolean,
    val reason: String? = null,
    // Counts match on the last chunk and after finalization. Publish availability to redraw the control.
    val available: Boolean = false,
)

internal data class AttachmentTransfers(
    val uploads: List<UploadAttachment> = emptyList(),
    val downloads: Map<String, DownloadAttachment> = emptyMap(),
    val exports: List<AttachmentExportProgress> = emptyList(),
)

internal enum class AttachmentSource { Media, Files, Music }

internal fun attachmentBubbleWidth(kind: Int) =
    when (kind) {
        3, 5 -> 280.dp
        1, 4 -> 264.dp
        else -> 260.dp
    }

internal object AttachmentGlyphs {
    val clip = listOf("M8 13.5l6-6a2.2 2.2 0 0 1 3.1 3.1l-7.3 7.3a3.7 3.7 0 0 1-5.2-5.2l8.3-8.3a5 5 0 0 1 7.1 7.1l-8 8")
    val mic = listOf("M9 6a3 3 0 0 1 6 0v6a3 3 0 0 1-6 0zm-3 5v1a6 6 0 0 0 12 0v-1m-6 7v3m-3 0h6")
    val photo = listOf("M3 6a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zm0 11 5-5 4 4 3-3 6 5m-5-11h.01")
    val file = listOf("M7 3h7l5 5v13H7a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zm7 0v6h5m-9 4h5m-5 4h5")
    val music =
        listOf(
            "M9 18V6l11-2v12M9 18c0 1.2-1.4 2.2-3 2.2s-3-1-3-2.2 1.4-2.2 3-2.2 3 1 3 2.2z " +
                "m11-2c0 1.2-1.4 2.2-3 2.2s-3-1-3-2.2 1.4-2.2 3-2.2 3 1 3 2.2z",
        )
    val close = listOf("M6 6l12 12M18 6 6 18")
    val up = listOf("M6 15l6-6 6 6")
    val next = listOf("M9 6l6 6-6 6")
    val previous = listOf("M15 6l-6 6 6 6")
    val download = listOf("M12 3v12m-5-5 5 5 5-5M4 17v4h16v-4")
    val external = listOf("M13 4h7v7m0-7-9 9m6 0v7H4V7h7")
    val play = listOf("M9 5v14l11-7-11-7Z")
    val pause = listOf("M9 6v12m6-12v12")
    val voicePlay = listOf("M8 5a1 1 0 0 0-1.6.9v12.2a1 1 0 0 0 1.6.9l10.2-6.1a1 1 0 0 0 0-1.8Z")
    val voicePause = listOf("M9 5v14m6-14v14")
    val voiceDownload = listOf("M12 3v11m-4-4 4 4 4-4M5 15v4h14v-4")
    val folder = listOf("M3 7a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z")
    val archive = listOf("M5 4h14v4H5zm1 4v12h12V8m-8 5h4")
    val describe = listOf("M4 4h16v13H9l-5 4zm4 5h8m-8 4h6")
    val check = listOf("m5 12 4 4L19 6")
    val zoom = listOf("M15 15l5 5M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0zm-4 0H7m3-3v6")
    val lock = listOf("M6 10h12v10H6zm3 0V7a3 3 0 0 1 6 0v3")
    val retry = listOf("M19 8a8 8 0 1 0 1 7m-1-11v5h-5")
}

private val attachmentBlue = Color(0xFF4576C4)
internal val viewerBackground = Color(0xFF10161D)
private val viewerLink = Color(0xFFC5D4E8)
private val lightAttachmentCanvas = Color(0xFFEEEFF2)

@Composable
private fun attachmentLink() = actionLinkColor(Color(0xFF315E9C))

@Composable
private fun attachmentSoft() = if (isDark()) Color(0xFF23354C) else Color(0xFFE6EEF9)

@Composable
private fun attachmentWave() = if (isDark()) Color(0xFF708EAF) else Color(0xFF879FBF)

@Composable
private fun AttachmentAction(
    label: String,
    enabled: Boolean = true,
    action: () -> Unit,
    mark: @Composable () -> Unit,
) {
    Box(
        Modifier.size(44.dp).clip(CircleShape).background(attachmentBlue.copy(alpha = if (enabled) 1f else .48f))
            .semantics { contentDescription = label }.clickable(enabled = enabled, role = Role.Button, onClick = action),
        contentAlignment = Alignment.Center,
    ) { mark() }
}

@Composable
private fun SheetHandle() {
    Box(Modifier.size(34.dp, 4.dp).clip(CircleShape).background(ink().line))
}

internal data class CaptionPart(val text: String, val label: Int = R.string.attachment_caption_title)

@Composable
internal fun CaptionPreview(
    parts: List<CaptionPart>,
    color: Color,
    onRead: ((List<CaptionPart>) -> Unit)?,
    modifier: Modifier = Modifier,
    link: Color = attachmentLink(),
    fontSize: Int = 15,
    shareTime: Boolean = false,
) {
    val body = parts.firstOrNull()?.text ?: return
    var layout by remember(body) { mutableStateOf<TextLayoutResult?>(null) }
    val readMore = onRead != null && (layout?.hasVisualOverflow == true || parts.size > 1)
    Column(modifier) {
        Text(
            AnnotatedString(body).withPersianFont(),
            Modifier.fillMaxWidth().then(
                if (shareTime) {
                    Modifier.messageLastLine { layout?.takeUnless { onRead != null && (it.hasVisualOverflow || parts.size > 1) } }
                } else {
                    Modifier
                },
            ),
            color = color,
            fontSize = fontSize.sp,
            lineHeight = (fontSize + 5).sp,
            maxLines = 3,
            overflow = TextOverflow.Ellipsis,
            style = TextStyle(textDirection = TextDirection.ContentOrLtr, letterSpacing = 0.sp),
            onTextLayout = { layout = it },
        )
        if (onRead != null && readMore) {
            Box(
                Modifier.heightIn(min = 40.dp).clickable(role = Role.Button) { onRead(parts) }.padding(end = 12.dp),
                contentAlignment = Alignment.CenterStart,
            ) {
                Text(stringResource(R.string.attachment_read_more), color = link, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
            }
        }
    }
}

@Composable
internal fun CaptionReader(
    parts: List<CaptionPart>,
    close: () -> Unit,
) {
    BackHandler(onBack = close)
    val ink = ink()
    SheetSurface(close, .55f, .75f) {
        Row(Modifier.fillMaxWidth().padding(start = 18.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(
                stringResource(R.string.attachment_caption_title),
                Modifier.weight(1f),
                color = ink.text,
                fontSize = 17.sp,
                fontWeight = FontWeight.Bold,
            )
            IconButton(stringResource(R.string.chat_close), close, 44.dp) { Glyph(AttachmentGlyphs.close, ink.muted) }
        }
        Column(Modifier.fillMaxWidth().weight(1f, fill = false).verticalScroll(rememberScrollState()).padding(18.dp, 4.dp, 18.dp, 12.dp)) {
            parts.forEachIndexed { index, part ->
                if (parts.size > 1) {
                    Text(
                        stringResource(part.label),
                        Modifier.padding(top = if (index == 0) 0.dp else 18.dp, bottom = 6.dp),
                        color = ink.muted,
                        fontSize = 13.sp,
                    )
                }
                Text(
                    part.text,
                    color = ink.text,
                    fontSize = 15.sp,
                    lineHeight = 20.sp,
                    style = TextStyle(textDirection = TextDirection.Content),
                )
            }
        }
    }
}

@Composable
private fun SheetSurface(
    close: () -> Unit,
    opacity: Float,
    maxFraction: Float,
    content: @Composable ColumnScope.() -> Unit,
) {
    val scrim = remember { MutableInteractionSource() }
    BoxWithConstraints(Modifier.fillMaxSize().modalSurfaceInput()) {
        Box(Modifier.matchParentSize().background(viewerBackground.copy(alpha = opacity)).clickable(scrim, null, onClick = close))
        Column(
            Modifier.align(Alignment.BottomCenter).fillMaxWidth().heightIn(max = maxHeight * maxFraction)
                .clip(RoundedCornerShape(topStart = 24.dp, topEnd = 24.dp)).background(ink().page).modalSurfaceInput(),
            content = content,
        )
    }
}

@Composable
internal fun AttachmentPicker(
    open: Boolean,
    onClose: () -> Unit,
    onPicked: (AttachmentSource, List<Uri>) -> Unit,
) {
    val latest by rememberUpdatedState(onPicked)
    val media =
        rememberLauncherForActivityResult(ActivityResultContracts.PickMultipleVisualMedia(20)) {
            if (it.isNotEmpty()) latest(AttachmentSource.Media, it)
        }
    val files =
        rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) {
            if (it.isNotEmpty()) latest(AttachmentSource.Files, it)
        }
    val music =
        rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) {
            if (it.isNotEmpty()) latest(AttachmentSource.Music, it)
        }
    if (!open) return
    val ink = ink()
    SheetSurface(onClose, .55f, 1f) {
        Box(Modifier.fillMaxWidth().padding(top = 8.dp, bottom = 8.dp), contentAlignment = Alignment.Center) { SheetHandle() }
        Text(
            stringResource(R.string.attachment_attach),
            Modifier.padding(start = 18.dp, top = 4.dp, bottom = 7.dp),
            color = ink.text,
            fontSize = 17.sp,
            fontWeight = FontWeight.Bold,
        )
        val entries =
            listOf(
                Triple(R.string.attachment_media, AttachmentGlyphs.photo) {
                    media.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageAndVideo))
                },
                Triple(R.string.attachment_files, AttachmentGlyphs.folder) { files.launch(arrayOf("*/*")) },
                Triple(R.string.kind_music, AttachmentGlyphs.music) { music.launch(arrayOf("audio/*")) },
            )
        Row(Modifier.fillMaxWidth().padding(horizontal = 14.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            entries.forEachIndexed { index, (label, glyph, launch) ->
                Column(
                    Modifier.weight(1f).clip(RoundedCornerShape(14.dp)).clickable(role = Role.Button) {
                        onClose()
                        launch()
                    }.padding(top = 8.dp, bottom = 12.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Box(
                        Modifier.size(51.dp).clip(RoundedCornerShape(18.dp))
                            .background(if (index == 0) attachmentBlue else attachmentSoft()),
                        contentAlignment = Alignment.Center,
                    ) { Glyph(glyph, if (index == 0) Color.White else attachmentLink(), 24.dp) }
                    Text(stringResource(label), color = ink.text, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                }
            }
        }
    }
}

@Composable
internal fun AttachmentReview(
    source: AttachmentSource,
    selection: List<StagedAttachment>?,
    caption: String,
    onCaption: (String) -> Unit,
    slow: Boolean,
    blocked: Boolean,
    allowed: (Int) -> Boolean,
    reply: (@Composable () -> Unit)?,
    onMove: (Int, Int) -> Unit,
    onRemove: (Int) -> Unit,
    onDescribe: (Int, String) -> Unit,
    onClose: () -> Unit,
    onBack: () -> Unit,
    onSend: () -> Unit,
) {
    val ink = ink()
    val media = source == AttachmentSource.Media
    val items = selection.orEmpty()
    val album = media && items.size > 1
    val tooMany = !album && slow && items.size > 1
    val invalid =
        items.any {
            val kind = it.spec?.kind
            kind == null || (media && kind != 3 && kind != 5) || !allowed(if (album) 9 else kind)
        }
    var selected by remember { mutableStateOf<StagedAttachment?>(null) }
    var describing by remember { mutableStateOf(false) }
    val index =
        items.indexOfFirst { picked -> picked.action == selected?.action }
            .takeIf { it >= 0 } ?: 0
    val active = items.getOrNull(index)
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    val focus = LocalFocusManager.current
    val title =
        when {
            describing -> R.string.attachment_description
            album -> R.string.attachment_album_review
            media -> R.string.attachment_media_review
            source == AttachmentSource.Music -> R.string.attachment_music_review
            else -> R.string.attachment_file_review
        }
    val back: () -> Unit = {
        if (describing) {
            focus.clearFocus()
            describing = false
        } else {
            onBack()
        }
    }
    BackHandler(onBack = back)

    val contents: @Composable ColumnScope.() -> Unit = {
        if (!media) {
            Box(Modifier.fillMaxWidth().padding(top = 8.dp), contentAlignment = Alignment.Center) { SheetHandle() }
        }
        Row(
            Modifier.fillMaxWidth().height(if (media) 56.dp else 50.dp).padding(start = 4.dp, end = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconButton(stringResource(R.string.back), back, 44.dp) {
                Glyph(if (rtl) AttachmentGlyphs.next else AttachmentGlyphs.previous, ink.muted, width = 1.7f)
            }
            val heading = stringResource(title)
            Text(
                if (describing || items.isEmpty()) heading else "$heading · ${attachmentNumber(items.size)}",
                Modifier.weight(1f),
                color = ink.text,
                fontSize = 17.sp,
                fontWeight = FontWeight.Bold,
            )
            if (media && active != null && !describing) {
                val hasDescription = !active.spec?.description.isNullOrBlank()
                Row {
                    IconButton(stringResource(R.string.attachment_description), { describing = true }, 44.dp) {
                        Box(
                            Modifier.fillMaxSize().background(if (hasDescription) attachmentSoft() else Color.Transparent),
                            contentAlignment = Alignment.Center,
                        ) { Glyph(AttachmentGlyphs.describe, if (hasDescription) attachmentLink() else ink.muted) }
                    }
                    IconButton(stringResource(R.string.attachment_remove, active.name), {
                        selected = items.getOrNull(index + 1) ?: items.getOrNull(index - 1)
                        onRemove(index)
                    }, 44.dp) { TrashMark(ink.muted) }
                }
            }
        }
        HorizontalDivider(color = ink.line)
        if (selection == null) {
            Box(Modifier.fillMaxWidth().height(62.dp), contentAlignment = Alignment.Center) {
                CircularProgressIndicator(Modifier.size(24.dp), color = attachmentBlue, strokeWidth = 2.dp)
            }
            if (media) Spacer(Modifier.weight(1f))
        } else if (media) {
            Box(
                Modifier.fillMaxWidth().weight(1f).background(if (isDark()) viewerBackground else lightAttachmentCanvas),
                contentAlignment = Alignment.Center,
            ) {
                if (active != null) {
                    MediaPicture(null, active.spec?.kind, null, active.name, Modifier.fillMaxSize(), ContentScale.Fit, uri = active.source)
                    if (active.spec == null) Text(stringResource(R.string.attachment_unreadable), color = ink.text)
                    if (active.spec?.kind == 5) {
                        videoDuration(active.source)?.let {
                            Text(
                                attachmentClock(it),
                                Modifier.align(Alignment.BottomStart).padding(12.dp)
                                    .background(viewerBackground.copy(alpha = .79f), RoundedCornerShape(7.dp))
                                    .padding(horizontal = 6.dp, vertical = 3.dp),
                                color = Color.White,
                                fontSize = 11.sp,
                                lineHeight = 14.sp,
                            )
                        }
                    }
                }
            }
            if (active != null) {
                val scroll = filmstripScroll(index)
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.Center,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (album) {
                        StepButton(-1, index > 0 && !describing, {
                            selected = active
                            onMove(index, index - 1)
                        })
                    }
                    Row(
                        Modifier.weight(1f, fill = false).horizontalScroll(scroll).padding(12.dp, 8.dp),
                        horizontalArrangement = Arrangement.spacedBy(7.dp),
                    ) {
                        val latestItems by rememberUpdatedState(items)
                        val move by rememberUpdatedState(onMove)
                        items.forEachIndexed { itemIndex, item ->
                            key(item.spec?.handle ?: -itemIndex.toLong() - 1) {
                                val drag =
                                    if (item.spec != null && album && !describing) {
                                        Modifier.pointerInput(item.action, rtl) {
                                            var distance = 0f
                                            val step = 67.dp.toPx()
                                            detectDragGesturesAfterLongPress(
                                                onDragStart = {
                                                    selected = item
                                                    distance = 0f
                                                },
                                            ) { change, amount ->
                                                change.consume()
                                                distance += if (rtl) -amount.x else amount.x
                                                if (kotlin.math.abs(distance) >= step / 2f) {
                                                    val direction = if (distance > 0) 1 else -1
                                                    val from = latestItems.indexOfFirst { it.action == item.action }
                                                    val to = from + direction
                                                    if (from >= 0 && to in latestItems.indices) move(from, to)
                                                    distance -= step * direction
                                                }
                                            }
                                        }
                                    } else {
                                        Modifier
                                    }
                                MediaThumb(
                                    null,
                                    item.spec?.kind,
                                    null,
                                    item.name,
                                    itemIndex == index,
                                    attachmentNumber(itemIndex + 1),
                                    { if (!describing) selected = item },
                                    drag,
                                    uri = item.source,
                                )
                            }
                        }
                    }
                    if (album) {
                        StepButton(1, index < items.lastIndex && !describing, {
                            selected = active
                            onMove(index, index + 1)
                        })
                    }
                }
            }
        } else {
            val context = LocalContext.current
            LazyColumn(Modifier.fillMaxWidth().weight(1f, fill = false).heightIn(min = 62.dp)) {
                itemsIndexed(items, key = { i, item -> item.spec?.handle ?: -i.toLong() - 1 }) { i, item ->
                    Row(
                        Modifier.fillMaxWidth().heightIn(min = 62.dp).padding(start = 13.dp, end = 8.dp, top = 6.dp, bottom = 6.dp),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Box(
                            Modifier.size(44.dp).clip(RoundedCornerShape(12.dp)).background(attachmentSoft()),
                            contentAlignment = Alignment.Center,
                        ) { Glyph(fileGlyph(item.spec?.kind), attachmentLink()) }
                        Column(Modifier.weight(1f)) {
                            BidiLabel(
                                bidiName(item.name),
                                color = ink.text,
                                fontSize = 14.sp,
                                fontWeight = FontWeight.SemiBold,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            val spec = item.spec
                            Text(
                                if (spec == null) {
                                    stringResource(R.string.attachment_unreadable)
                                } else {
                                    fileDetail(spec.name, spec.mime, Formatter.formatShortFileSize(context, spec.size))
                                },
                                color = if (spec == null) ink.danger else ink.muted,
                                fontSize = 12.sp,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        IconButton(stringResource(R.string.attachment_remove, item.name), { onRemove(i) }, 44.dp) {
                            Glyph(AttachmentGlyphs.close, ink.muted, 18.dp)
                        }
                    }
                    if (i != items.lastIndex) HorizontalDivider(color = ink.line)
                }
            }
        }
        if (!media) HorizontalDivider(color = ink.line)
        Column(Modifier.fillMaxWidth().padding(8.dp, 6.dp, 8.dp, 5.dp)) {
            reply?.invoke()
            if (tooMany || invalid) {
                Text(
                    stringResource(if (tooMany) R.string.attachment_slow else R.string.attachment_bad_selection),
                    Modifier.padding(4.dp, 4.dp, 4.dp, 2.dp),
                    color = ink.danger,
                    fontSize = 12.sp,
                )
            }
            Row(
                Modifier.fillMaxWidth().heightIn(min = 50.dp),
                verticalAlignment = Alignment.Bottom,
                horizontalArrangement = Arrangement.spacedBy(7.dp),
            ) {
                Box(Modifier.weight(1f).padding(bottom = 1.dp)) {
                    if (describing) {
                        AttachmentField(active?.spec?.description.orEmpty(), stringResource(R.string.attachment_describe_hint)) {
                            onDescribe(index, it)
                        }
                    } else {
                        AttachmentField(caption, stringResource(R.string.attachment_caption), onCaption)
                    }
                }
                Box(Modifier.padding(bottom = 3.dp)) {
                    if (describing) {
                        AttachmentAction(stringResource(R.string.attachment_done), action = back) {
                            Glyph(AttachmentGlyphs.check, Color.White)
                        }
                    } else {
                        AttachmentAction(
                            stringResource(R.string.attachment_send),
                            items.isNotEmpty() && !invalid && !tooMany && !blocked,
                            onSend,
                        ) { AttachmentSendMark() }
                    }
                }
            }
            if (!media && !tooMany && items.size > 1) {
                Text(
                    stringResource(R.string.attachment_first_caption),
                    Modifier.padding(4.dp, 4.dp, 4.dp, 0.dp),
                    color = ink.muted,
                    fontSize = 12.sp,
                )
            }
        }
    }
    if (media) {
        Column(Modifier.fillMaxSize().background(ink.page).modalSurfaceInput(), content = contents)
    } else {
        SheetSurface(onClose, .58f, .85f, contents)
    }
}

private fun fileGlyph(kind: Int?): List<String> =
    when (kind) {
        1 -> AttachmentGlyphs.mic
        3, 5 -> AttachmentGlyphs.photo
        4 -> AttachmentGlyphs.music
        7 -> AttachmentGlyphs.archive
        else -> AttachmentGlyphs.file
    }

@Composable
private fun filmstripScroll(index: Int): ScrollState {
    val scroll = rememberScrollState()
    val density = LocalDensity.current
    LaunchedEffect(index, scroll.viewportSize) {
        if (scroll.viewportSize <= 0) return@LaunchedEffect
        val start = with(density) { (12 + index * 67).dp.roundToPx() }
        val end = start + with(density) { 60.dp.roundToPx() }
        val visible = scroll.value
        val next =
            when {
                start < visible -> start
                end > visible + scroll.viewportSize -> end - scroll.viewportSize
                else -> visible
            }
        if (next != visible) scroll.animateScrollTo(next.coerceIn(0, scroll.maxValue))
    }
    return scroll
}

@Composable
private fun fileDetail(
    name: String,
    mime: String,
    size: String,
): String {
    val type =
        name.substringAfterLast('.', "").takeIf { it.length in 1..6 && it.all(Char::isLetterOrDigit) }
            ?: mime.substringAfter('/').takeIf { it.length in 1..6 }
    val format = type?.uppercase(Locale.ROOT) ?: return size
    if (LocalLayoutDirection.current == LayoutDirection.Rtl) {
        // Keep the format and localized size in separate bidi isolates.
        return "\u2067\u2068$format\u2069 · \u2068$size\u2069\u2069"
    }
    return "$format · $size"
}

@Composable
private fun StepButton(
    direction: Int,
    enabled: Boolean,
    action: () -> Unit,
    color: Color = ink().muted,
) {
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    val label = stringResource(if (direction < 0) R.string.attachment_previous else R.string.attachment_next)
    Box(
        Modifier.size(44.dp).clip(CircleShape).semantics { contentDescription = label }
            .clickable(enabled = enabled, role = Role.Button, onClick = action),
        contentAlignment = Alignment.Center,
    ) {
        Glyph(
            if ((direction < 0) != rtl) AttachmentGlyphs.previous else AttachmentGlyphs.next,
            color.copy(alpha = if (enabled) 1f else .48f),
            width = 1.7f,
        )
    }
}

@Composable
private fun MediaThumb(
    path: File?,
    kind: Int?,
    blur: String?,
    name: String,
    selected: Boolean,
    badge: String?,
    tap: () -> Unit,
    modifier: Modifier = Modifier,
    uri: Uri? = null,
) {
    val shape = RoundedCornerShape(10.dp)
    Box(
        Modifier.size(60.dp).clip(shape).background(ink().field)
            .border(2.dp, if (selected) attachmentBlue else Color.Transparent, shape)
            .then(modifier).semantics { this.selected = selected }.clickable(role = Role.Button, onClick = tap),
    ) {
        MediaPicture(path, kind, blur, name, Modifier.matchParentSize(), ContentScale.Crop, target = 160, uri = uri)
        badge?.let {
            Text(
                it,
                Modifier.align(Alignment.BottomEnd).padding(4.dp)
                    .background(viewerBackground.copy(alpha = .78f), RoundedCornerShape(5.dp)).padding(horizontal = 5.dp, vertical = 1.dp),
                color = Color.White,
                fontSize = 10.sp,
            )
        }
    }
}

@Composable
private fun AttachmentField(
    text: String,
    hint: String,
    edit: (String) -> Unit,
) {
    val ink = ink()
    val shape = RoundedCornerShape(26.dp)
    BasicTextField(
        text,
        edit,
        Modifier.fillMaxWidth().heightIn(min = 48.dp, max = 132.dp).clip(shape).background(ink.field)
            .border(1.dp, ink.line, shape).padding(horizontal = 12.dp, vertical = 8.dp),
        textStyle = TextStyle(color = ink.text, fontSize = 16.sp, lineHeight = 22.sp, textDirection = TextDirection.Content),
        visualTransformation = BidiInput,
        cursorBrush = SolidColor(attachmentBlue),
        decorationBox = { field ->
            Box(contentAlignment = Alignment.CenterStart) {
                if (text.isEmpty()) Text(hint, color = ink.muted, fontSize = 16.sp)
                field()
            }
        },
    )
}

@Composable
internal fun AttachmentUploads(
    rows: List<UploadAttachment>,
    link: Link,
    resolve: (String, Boolean) -> Unit,
) {
    if (rows.isEmpty()) return
    val dark = isDark()
    val ink = ink()
    val fill = if (dark) Color(0xFF2A436B) else Color(0xFFD6E2F4)
    val maxWidth = (LocalConfiguration.current.screenWidthDp * .78f).dp
    Column(
        Modifier.fillMaxWidth()
            .background(if (dark) viewerBackground else lightAttachmentCanvas)
            .heightIn(max = 198.dp)
            .padding(start = 10.dp, end = 10.dp, top = 5.dp, bottom = 7.dp),
        horizontalAlignment = Alignment.End,
    ) {
        LazyColumn(reverseLayout = true, verticalArrangement = Arrangement.spacedBy(5.dp)) {
            itemsIndexed(rows.asReversed(), key = { _, row -> row.handle }) { _, row ->
                Column(
                    Modifier.width(attachmentBubbleWidth(row.kind).coerceAtMost(maxWidth))
                        .clip(RoundedCornerShape(14.dp, 14.dp, 5.dp, 14.dp)).background(fill),
                ) {
                    val label =
                        when {
                            row.failure != null -> attachmentFailure(row.failure, R.string.attachment_upload_failed)
                            link != Link.Connected -> stringResource(R.string.attachment_waiting)
                            row.active -> stringResource(R.string.attachment_uploading)
                            else -> stringResource(R.string.attachment_pending)
                        }
                    val status = DownloadAttachment(row.done, row.total, row.failure != null)
                    val icon = if (row.failure != null) AttachmentGlyphs.retry else AttachmentGlyphs.up
                    if (row.kind == 1) {
                        val wave = row.waveform?.takeIf { it.size == 64 }
                        AttachmentContentRow(
                            title = if (wave == null) stringResource(R.string.kind_voice) else null,
                            detail = row.duration?.let { attachmentClock(it) }.orEmpty(),
                            color = ink.text,
                            quiet = attachmentLink(),
                            wave = wave,
                            stamp = { Clock(it) },
                        ) {
                            AttachmentIndicator(
                                label,
                                icon,
                                status.takeIf { row.active },
                                ready = false,
                            )
                        }
                    } else {
                        AttachmentContentRow(
                            title = row.name,
                            detail = label,
                            color = ink.text,
                            quiet = if (row.failure != null) recordDanger() else attachmentLink(),
                        ) {
                            AttachmentIndicator(
                                label,
                                icon,
                                status.takeIf { row.active },
                                ready = false,
                                fill = attachmentSoft(),
                                tone = attachmentLink(),
                            )
                        }
                    }
                    if (row.canRetry || row.canSkip) {
                        Row(
                            Modifier.align(Alignment.End).padding(end = 8.dp, bottom = 6.dp),
                            horizontalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            if (row.canSkip) UploadChoice(R.string.attachment_skip, false) { resolve(row.handle, false) }
                            if (row.canRetry) UploadChoice(R.string.attachment_retry, true) { resolve(row.handle, true) }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun UploadChoice(
    label: Int,
    primary: Boolean,
    action: () -> Unit,
) {
    Box(
        Modifier.sizeIn(minWidth = 58.dp, minHeight = 36.dp).clip(RoundedCornerShape(18.dp))
            .background(if (primary) attachmentBlue else Color.Transparent)
            .clickable(role = Role.Button, onClick = action).padding(horizontal = 10.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            stringResource(label),
            color = if (primary) Color.White else attachmentLink(),
            fontSize = 13.sp,
            fontWeight = FontWeight.SemiBold,
        )
    }
}

private fun percent(
    done: Long,
    total: Long,
): Int = if (total <= 0) 0 else (done * 100 / total).toInt().coerceIn(0, 100)

internal class AttachmentPlayer {
    var key by mutableStateOf<String?>(null)
        private set
    var playing by mutableStateOf(false)
        private set
    var failed by mutableStateOf(false)
        private set
    var duration by mutableLongStateOf(0)
        private set
    var position by mutableLongStateOf(0)
        private set
    private var prepared = false
    private var player: MediaPlayer? = null

    fun toggle(
        id: String,
        path: File,
    ) {
        if (key == id && !failed) {
            if (prepared) {
                if (playing) player?.pause() else player?.start()
                playing = !playing
            }
            return
        }
        close()
        key = id
        val media = MediaPlayer()
        player = media
        try {
            media.setDataSource(path.path)
            media.setOnPreparedListener {
                if (player === media) {
                    prepared = true
                    duration = media.duration.toLong().coerceAtLeast(0)
                    media.start()
                    playing = true
                }
            }
            media.setOnCompletionListener {
                if (player === media) {
                    playing = false
                    media.seekTo(0)
                    position = 0
                }
            }
            media.setOnErrorListener { _, _, _ ->
                if (player === media) {
                    close()
                    key = id
                    failed = true
                }
                true
            }
            media.prepareAsync()
        } catch (_: Exception) {
            close()
            key = id
            failed = true
        }
    }

    fun tick() {
        if (prepared && playing) position = player?.currentPosition?.toLong() ?: 0
    }

    fun seek(ms: Long) {
        if (!prepared) return
        position = ms.coerceIn(0, duration)
        player?.seekTo(position, MediaPlayer.SEEK_CLOSEST)
    }

    fun close() {
        player?.release()
        player = null
        key = null
        playing = false
        prepared = false
        failed = false
        duration = 0
        position = 0
    }
}

internal data class AttachmentMedia(
    val files: List<FileInfo>,
    val title: String,
    val time: String,
    val caption: String?,
)

internal data class AttachmentAccess(
    val downloads: Map<String, DownloadAttachment>,
    private val readyFile: (FileInfo) -> File?,
    val fetch: (FileInfo) -> Unit,
    val open: (FileInfo) -> Unit,
    val view: (AttachmentMedia, Int) -> Unit,
    val player: AttachmentPlayer,
) {
    fun ready(file: FileInfo): File? = if (downloads[file.id]?.available == true) readyFile(file) else null
}

@Composable
internal fun AttachmentBubble(
    media: AttachmentMedia,
    color: Color,
    quiet: Color,
    selecting: Boolean,
    access: AttachmentAccess,
    onRead: (List<CaptionPart>) -> Unit,
) {
    val files = media.files
    val first = files.first()
    val visuals = files.all { it.kind == 3 || it.kind == 5 }
    val parts = listOfNotNull(media.caption?.takeIf(String::isNotBlank)?.let { CaptionPart(it) })
    val link = attachmentLink()
    if (visuals) {
        Column(Modifier.fillMaxWidth()) {
            val tile: @Composable (Int, Modifier) -> Unit = { index, modifier ->
                val file = files[index]
                val ready = access.ready(file)
                val status = access.downloads[file.id]
                Box(
                    modifier.clipToBounds().background(Color(0xFF273C51))
                        .clickable(enabled = !selecting, role = Role.Button) {
                            if (ready != null) access.view(media, index) else access.fetch(file)
                        },
                    contentAlignment = Alignment.Center,
                ) {
                    MediaPicture(
                        ready,
                        file.kind,
                        file.blurhash,
                        file.name,
                        Modifier.matchParentSize().then(
                            if (ready == null) {
                                Modifier.blur(12.dp).graphicsLayer {
                                    scaleX = 1.16f
                                    scaleY = 1.16f
                                }
                            } else {
                                Modifier
                            },
                        ),
                        ContentScale.Crop,
                        target = 720,
                    )
                    if (ready == null) Box(Modifier.matchParentSize().background(Color.Black.copy(alpha = .27f)))
                    if (ready == null || file.kind == 5) {
                        AttachmentIndicator(
                            downloadLabel(ready, status, R.string.attachment_play),
                            downloadIcon(ready, status, AttachmentGlyphs.play),
                            status,
                            ready = ready != null,
                            size = 42.dp,
                            fill = viewerBackground.copy(alpha = .77f),
                            tone = Color.White,
                        )
                    }
                    val badge =
                        if (index == 2 && files.size > 3) {
                            "+${files.size - 3}"
                        } else if (file.kind == 5) {
                            videoDuration(ready)?.let { attachmentClock(it) }
                        } else {
                            null
                        }
                    badge?.let {
                        Text(
                            it,
                            Modifier.align(Alignment.TopStart).padding(7.dp)
                                .background(viewerBackground.copy(alpha = .79f), RoundedCornerShape(7.dp))
                                .padding(horizontal = 6.dp, vertical = 3.dp),
                            color = Color.White,
                            fontSize = 11.sp,
                            lineHeight = 14.sp,
                        )
                    }
                }
            }
            Box(Modifier.padding(2.dp).clip(RoundedCornerShape(12.dp))) {
                when (files.size) {
                    1 -> tile(0, Modifier.fillMaxWidth().aspectRatio(if (first.kind == 5) 16f / 9f else 4f / 3f))
                    2 -> {
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                            tile(0, Modifier.weight(1.35f).height(132.dp))
                            tile(1, Modifier.weight(1f).height(132.dp))
                        }
                    }
                    else -> {
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                            tile(0, Modifier.weight(1.35f).height(202.dp))
                            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                tile(1, Modifier.fillMaxWidth().height(100.dp))
                                tile(2, Modifier.fillMaxWidth().height(100.dp))
                            }
                        }
                    }
                }
            }
            if (parts.isNotEmpty()) AttachmentCaption(parts, color, link, onRead.takeUnless { selecting })
        }
        return
    }
    val context = LocalContext.current
    val voice = first.kind == 1
    val audio = voice || first.kind == 4
    val ready = access.ready(first)
    val status = access.downloads[first.id]
    val player = access.player
    val current = player.key == first.id
    val playing = current && player.playing
    val position = if (current) player.position else 0L
    val duration = first.duration ?: player.duration.takeIf { current && it > 0 }
    val progress = playbackFraction(position, duration ?: 0L)
    val title =
        when (first.kind) {
            1 -> stringResource(R.string.kind_voice)
            4 -> first.title ?: first.name
            else -> first.name
        }
    val detail =
        when {
            current && player.failed -> stringResource(R.string.attachment_play_failed)
            ready == null && status?.failed == true -> attachmentFailure(status.reason, R.string.attachment_download_failed)
            audio ->
                listOfNotNull(
                    first.artist.takeUnless { current },
                    duration?.let {
                        val total = attachmentClock(it)
                        when {
                            position <= 0 -> total
                            voice -> attachmentClock(position)
                            else -> "${attachmentClock(position)} / $total"
                        }
                    },
                ).joinToString(" · ")
            else -> fileDetail(first.name, first.mime, Formatter.formatShortFileSize(context, first.size))
        }
    val readyIcon =
        when {
            !audio -> fileGlyph(first.kind)
            voice -> if (playing) AttachmentGlyphs.voicePause else AttachmentGlyphs.voicePlay
            playing -> AttachmentGlyphs.pause
            else -> AttachmentGlyphs.play
        }
    val label =
        downloadLabel(
            ready,
            status,
            if (!audio) {
                R.string.attachment_open
            } else if (playing) {
                R.string.attachment_pause
            } else {
                R.string.attachment_play
            },
        )
    val seek: ((Float) -> Unit)? =
        if (current && player.duration > 0 && !selecting) {
            { fraction -> player.seek((player.duration * fraction).toLong()) }
        } else {
            null
        }
    val indicator: @Composable () -> Unit = {
        val action =
            Modifier.clickable(enabled = !selecting, role = Role.Button) {
                when {
                    ready == null -> access.fetch(first)
                    audio -> player.toggle(first.id, ready)
                    else -> access.open(first)
                }
            }
        val dark = isDark()
        val voiceLink = voiceLink(dark)
        val playable = audio && ready != null
        val fill =
            when {
                playable && voice && dark -> voiceLink
                playable -> attachmentBlue
                voice -> lerp(incomingMessageFill(dark), voiceLink, .15f)
                else -> attachmentSoft()
            }
        val tone =
            when {
                playable && voice && dark -> Color(0xFF141B24)
                playable -> Color.White
                voice -> voiceLink
                else -> attachmentLink()
            }
        AttachmentIndicator(
            label,
            if (voice && ready == null && (status == null || status.available)) {
                AttachmentGlyphs.voiceDownload
            } else {
                downloadIcon(ready, status, readyIcon)
            },
            status,
            action,
            ready != null,
            fill = fill,
            tone = tone,
        )
    }
    Column(Modifier.fillMaxWidth()) {
        if (voice) {
            VoiceNoteControls(first.waveform?.takeIf { it.size == 64 }, detail, quiet, progress, seek, parts.isEmpty(), indicator) {
                if (parts.isNotEmpty()) {
                    CaptionPreview(parts, color, onRead.takeUnless { selecting }, Modifier.fillMaxWidth(), link, shareTime = true)
                }
            }
        } else {
            AttachmentContentRow(
                title = title,
                detail = detail,
                color = color,
                quiet = quiet,
                progress = progress.takeIf { current && player.duration > 0 && audio },
                seek = seek,
                indicator = indicator,
            )
            if (parts.isNotEmpty()) AttachmentCaption(parts, color, link, onRead.takeUnless { selecting })
        }
    }
}

private fun voiceLink(dark: Boolean) = if (dark) Color(0xFFA9CCFF) else Color(0xFF245594)

@Composable
private fun VoiceNoteControls(
    wave: List<Int>?,
    detail: String,
    quiet: Color,
    progress: Float,
    seek: ((Float) -> Unit)?,
    shareTime: Boolean,
    indicator: @Composable () -> Unit,
    caption: @Composable () -> Unit,
) {
    val direction = LocalLayoutDirection.current
    val dark = isDark()
    val waveTone = if (dark) Color(0xFF91A6C4) else Color(0xFF8096B5)
    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
    CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 10.dp).padding(top = 7.dp),
            verticalAlignment = Alignment.Top,
            horizontalArrangement = Arrangement.spacedBy(9.dp),
        ) {
            indicator()
            Column(Modifier.weight(1f)) {
                Box(Modifier.fillMaxWidth().height(26.dp), contentAlignment = Alignment.Center) {
                    if (wave != null) {
                        Waveform(wave, waveTone, voiceLink(dark), progress, height = 22.dp, seek = seek, maxBars = 40)
                    } else {
                        PlaybackTrack(progress, seek, Modifier.fillMaxWidth())
                    }
                }
                Text(
                    detail,
                    Modifier.fillMaxWidth().heightIn(min = 19.dp).wrapContentHeight()
                        .then(if (shareTime) Modifier.messageLastLine { layout } else Modifier),
                    color = quiet,
                    fontFamily = if (direction == LayoutDirection.Rtl) keryxVazir else null,
                    fontSize = 11.sp,
                    lineHeight = 14.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    onTextLayout = { layout = it },
                )
                CompositionLocalProvider(LocalLayoutDirection provides direction, content = caption)
            }
        }
    }
}

@Composable
private fun AttachmentContentRow(
    title: String?,
    detail: String,
    color: Color,
    quiet: Color,
    wave: List<Int>? = null,
    progress: Float? = null,
    seek: ((Float) -> Unit)? = null,
    stamp: (@Composable (Color) -> Unit)? = null,
    indicator: @Composable () -> Unit,
) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 58.dp).padding(horizontal = 8.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(9.dp),
    ) {
        indicator()
        Column(Modifier.weight(1f)) {
            if (title != null) {
                BidiLabel(
                    bidiName(title),
                    color = color,
                    fontSize = 14.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    style = TextStyle(textDirection = TextDirection.Content),
                )
            }
            if (wave != null) {
                Waveform(wave, attachmentWave(), attachmentLink(), progress ?: 0f, seek = seek)
            } else if (progress != null) {
                PlaybackTrack(progress, seek, Modifier.fillMaxWidth())
            }
            Row(
                Modifier.fillMaxWidth().then(if (wave != null) Modifier.heightIn(min = 18.dp) else Modifier),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(5.dp),
            ) {
                Text(detail, Modifier.weight(1f), color = quiet, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                stamp?.invoke(quiet)
            }
        }
    }
}

@Composable
private fun AttachmentCaption(
    parts: List<CaptionPart>,
    color: Color,
    link: Color,
    onRead: ((List<CaptionPart>) -> Unit)?,
) {
    CaptionPreview(parts, color, onRead, Modifier.fillMaxWidth().padding(horizontal = 11.dp).padding(top = 6.dp), link, shareTime = true)
}

@Composable
private fun downloadLabel(
    ready: File?,
    status: DownloadAttachment?,
    action: Int,
): String =
    when {
        ready != null -> stringResource(action)
        status?.failed == true -> stringResource(R.string.attachment_retry)
        status != null && !status.available -> stringResource(R.string.attachment_downloading, percent(status.done, status.total))
        else -> stringResource(R.string.attachment_download)
    }

private fun downloadIcon(
    ready: File?,
    status: DownloadAttachment?,
    action: List<String>,
): List<String> =
    when {
        ready != null -> action
        status?.failed == true -> AttachmentGlyphs.retry
        else -> AttachmentGlyphs.download
    }

@Composable
private fun AttachmentIndicator(
    label: String,
    icon: List<String>,
    status: DownloadAttachment?,
    modifier: Modifier = Modifier,
    ready: Boolean,
    size: Dp = 44.dp,
    fill: Color = attachmentBlue,
    tone: Color = Color.White,
) {
    Box(
        Modifier.size(size).clip(CircleShape).background(fill).then(modifier).semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        if (!ready && status != null && !status.available && !status.failed) {
            AttachmentProgress(percent(status.done, status.total), size - 6.dp, tone)
        } else {
            Glyph(
                icon,
                tone,
                22.dp,
                width = if (icon == AttachmentGlyphs.voicePause) 2.8f else 1.7f,
                filled = icon == AttachmentGlyphs.play || icon == AttachmentGlyphs.voicePlay,
            )
        }
    }
}

@Composable
internal fun AttachmentProgress(
    amount: Int,
    size: Dp,
    tone: Color,
) {
    val progress = amount / 100f
    val label = NumberFormat.getPercentInstance(attachmentLocale()).format(progress.toDouble())
    val small = size <= 20.dp
    Box(Modifier.size(size), contentAlignment = Alignment.Center) {
        CircularProgressIndicator(
            progress = { progress },
            modifier = Modifier.matchParentSize(),
            color = tone,
            strokeWidth = if (small) 1.5.dp else 2.dp,
            trackColor = tone.copy(alpha = .35f),
        )
        Text(label, color = tone, fontSize = if (small) 7.sp else 10.sp, fontWeight = FontWeight.SemiBold, maxLines = 1)
    }
}

@Composable
private fun videoDuration(path: File?): Long? = path?.let { videoDuration(Uri.fromFile(it)) }

@Composable
private fun videoDuration(uri: Uri): Long? {
    val context = LocalContext.current
    var duration by remember(uri) { mutableStateOf<Long?>(null) }
    LaunchedEffect(uri) {
        duration =
            withContext(Dispatchers.IO) {
                val metadata = MediaMetadataRetriever()
                try {
                    if (uri.scheme == "file") metadata.setDataSource(uri.path) else metadata.setDataSource(context, uri)
                    metadata.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION)?.toLongOrNull()
                } catch (_: RuntimeException) {
                    null
                } finally {
                    metadata.release()
                }
            }
    }
    return duration
}

@Composable
private fun MediaPicture(
    path: File?,
    kind: Int?,
    blur: String?,
    name: String,
    modifier: Modifier,
    scale: ContentScale,
    target: Int = 2048,
    uri: Uri? = null,
) {
    val context = LocalContext.current
    var bitmap by remember(path, uri, blur, kind, target) { mutableStateOf<Bitmap?>(null) }
    LaunchedEffect(path, uri, blur, kind, target) {
        bitmap =
            withContext(Dispatchers.IO) {
                val picture =
                    if (path == null && uri == null) {
                        null
                    } else {
                        runCatching {
                            when (kind) {
                                3 ->
                                    ImageDecoder.decodeBitmap(
                                        if (path != null) {
                                            ImageDecoder.createSource(path)
                                        } else {
                                            ImageDecoder.createSource(context.contentResolver, requireNotNull(uri))
                                        },
                                    ) { decoder, info, _ ->
                                        decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
                                        val larger = maxOf(info.size.width, info.size.height)
                                        if (larger > target) decoder.setTargetSampleSize((larger + target - 1) / target)
                                    }
                                5 ->
                                    if (path != null) {
                                        android.media.ThumbnailUtils.createVideoThumbnail(path, android.util.Size(target, target), null)
                                    } else {
                                        val metadata = MediaMetadataRetriever()
                                        try {
                                            metadata.setDataSource(context, requireNotNull(uri))
                                            metadata.getScaledFrameAtTime(-1, MediaMetadataRetriever.OPTION_CLOSEST_SYNC, target, target)
                                        } finally {
                                            metadata.release()
                                        }
                                    }
                                else -> null
                            }
                        }.getOrNull()
                    }
                picture ?: blur?.let { hash ->
                    Core.blurhash(hash, 32, 32)?.let { pixels ->
                        Bitmap.createBitmap(32, 32, Bitmap.Config.ARGB_8888).apply { copyPixelsFromBuffer(ByteBuffer.wrap(pixels)) }
                    }
                }
            }
    }
    bitmap?.let { Image(it.asImageBitmap(), name, modifier, contentScale = scale) }
}

@Composable
internal fun AttachmentViewer(
    media: AttachmentMedia,
    first: Int,
    access: AttachmentAccess,
    close: () -> Unit,
) {
    val files = media.files
    val pager = rememberPagerState(first) { files.size }
    val scope = rememberCoroutineScope()
    var zoom by remember(pager.currentPage) { mutableFloatStateOf(1f) }
    var offset by remember(pager.currentPage) { mutableStateOf(Offset.Zero) }
    var reading by remember { mutableStateOf<List<CaptionPart>?>(null) }
    val current = files[pager.currentPage]
    val path = access.ready(current)
    val video = remember(current.id, path) { AttachmentVideoState() }
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    val dark = isDark()
    val ink = ink()
    val text = if (dark) Color.White else ink.text
    val controls = if (dark) viewerLink else ink.muted
    val canvas = if (dark) viewerBackground else lightAttachmentCanvas
    val caption = media.caption?.takeIf(String::isNotBlank)
    val parts =
        listOfNotNull(
            current.description?.takeIf(String::isNotBlank)?.let { CaptionPart(it, R.string.attachment_description) },
            caption?.let { CaptionPart(it, if (files.size > 1) R.string.attachment_album_caption else R.string.attachment_caption_title) },
        )
    ViewerSurface(if (dark) viewerBackground else ink.page, close) {
        Column(Modifier.fillMaxSize().coveredByModal(reading != null)) {
            Row(
                Modifier.fillMaxWidth().height(56.dp).padding(start = 4.dp, end = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                IconButton(stringResource(R.string.back), close, 44.dp) {
                    Glyph(if (rtl) AttachmentGlyphs.next else AttachmentGlyphs.previous, text, width = 1.7f)
                }
                Column(Modifier.weight(1f)) {
                    BidiLabel(
                        bidiName(media.title),
                        color = text,
                        fontSize = 15.sp,
                        fontWeight = FontWeight.Bold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        if (files.size > 1) "${attachmentNumber(pager.currentPage + 1)} / ${attachmentNumber(files.size)}" else media.time,
                        color = controls,
                        fontSize = 12.sp,
                        maxLines = 1,
                    )
                }
                if (current.kind == 3 && path != null) {
                    IconButton(
                        stringResource(R.string.attachment_zoom),
                        {
                            zoom = if (zoom > 1f) 1f else 1.9f
                            offset = Offset.Zero
                        },
                        44.dp,
                    ) { Glyph(AttachmentGlyphs.zoom, text) }
                }
            }
            HorizontalDivider(color = ink.line)
            Box(
                Modifier.fillMaxWidth().weight(1f).clipToBounds()
                    .background(canvas),
            ) {
                HorizontalPager(pager, Modifier.matchParentSize(), userScrollEnabled = zoom <= 1f) { index ->
                    val file = files[index]
                    val ready = access.ready(file)
                    val status = access.downloads[file.id]
                    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                        val picture = Modifier.matchParentSize()
                        when {
                            ready == null -> {
                                MediaPicture(
                                    null,
                                    file.kind,
                                    file.blurhash,
                                    file.name,
                                    picture.blur(12.dp).graphicsLayer {
                                        scaleX = 1.16f
                                        scaleY = 1.16f
                                    },
                                    ContentScale.Fit,
                                )
                                if (dark) Box(picture.background(Color.Black.copy(alpha = .27f)))
                                AttachmentIndicator(
                                    downloadLabel(null, status, R.string.attachment_download),
                                    downloadIcon(null, status, AttachmentGlyphs.download),
                                    status,
                                    Modifier.clickable(role = Role.Button) { access.fetch(file) },
                                    ready = false,
                                    size = 42.dp,
                                    fill = viewerBackground.copy(alpha = .77f),
                                    tone = Color.White,
                                )
                            }
                            file.kind == 5 && index == pager.currentPage && index == pager.settledPage -> {
                                key(file.id, ready) { AttachmentVideo(ready, video) }
                            }
                            file.kind == 3 -> {
                                MediaPicture(
                                    ready,
                                    file.kind,
                                    file.blurhash,
                                    file.name,
                                    picture.pointerInput(file.id) {
                                        detectTransformGestures { _, delta, factor, _ ->
                                            if (index == pager.currentPage) {
                                                zoom = (zoom * factor).coerceIn(1f, 5f)
                                                val x = size.width * (zoom - 1f) / 2f
                                                val y = size.height * (zoom - 1f) / 2f
                                                offset =
                                                    Offset(
                                                        (offset.x + delta.x).coerceIn(-x, x),
                                                        (offset.y + delta.y).coerceIn(-y, y),
                                                    )
                                            }
                                        }
                                    }.graphicsLayer {
                                        if (index == pager.currentPage) {
                                            scaleX = zoom
                                            scaleY = zoom
                                            translationX = offset.x
                                            translationY = offset.y
                                        }
                                    },
                                    ContentScale.Fit,
                                )
                            }
                            else -> MediaPicture(ready, file.kind, file.blurhash, file.name, picture, ContentScale.Fit)
                        }
                    }
                }
                Column(Modifier.align(Alignment.BottomCenter).fillMaxWidth()) {
                    ViewerCaption(parts, canvas, dark) { reading = it }
                    if (current.kind == 5 && path != null && !video.failed) VideoControls(video)
                }
            }
            if (files.size > 1) {
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.Center,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    StepButton(-1, pager.currentPage > 0, {
                        scope.launch { pager.animateScrollToPage(pager.currentPage - 1) }
                    }, controls)
                    val scroll = filmstripScroll(pager.currentPage)
                    Box(Modifier.weight(1f, fill = false), contentAlignment = Alignment.Center) {
                        Row(
                            Modifier.horizontalScroll(scroll).padding(12.dp, 8.dp),
                            horizontalArrangement = Arrangement.spacedBy(7.dp),
                        ) {
                            files.forEachIndexed { index, file ->
                                val ready = access.ready(file)
                                MediaThumb(
                                    ready,
                                    file.kind,
                                    file.blurhash,
                                    file.name,
                                    index == pager.currentPage,
                                    if (file.kind == 5) videoDuration(ready)?.let { attachmentClock(it) } else null,
                                    { scope.launch { pager.animateScrollToPage(index) } },
                                )
                            }
                        }
                    }
                    StepButton(1, pager.currentPage < files.lastIndex, {
                        scope.launch { pager.animateScrollToPage(pager.currentPage + 1) }
                    }, controls)
                }
            }
        }
        reading?.let { CaptionReader(it) { reading = null } }
    }
}

@Composable
internal fun ViewerSurface(
    background: Color,
    close: () -> Unit,
    content: @Composable () -> Unit,
) {
    BackHandler(onBack = close)
    Box(Modifier.fillMaxSize().background(background).modalSurfaceInput()) {
        content()
    }
}

// Hit-test empty foreground space without consuming events before the foreground controls see them.
internal fun Modifier.modalSurfaceInput(): Modifier =
    pointerInput(Unit) {
        awaitPointerEventScope {
            while (true) awaitPointerEvent()
        }
    }

internal fun Modifier.coveredByModal(covered: Boolean): Modifier =
    if (!covered) {
        this
    } else {
        clearAndSetSemantics { invisibleToUser() }.pointerInput(Unit) {
            awaitPointerEventScope {
                while (true) {
                    awaitPointerEvent(PointerEventPass.Initial).changes.forEach { it.consume() }
                }
            }
        }
    }

@Composable
internal fun ViewerCaption(
    parts: List<CaptionPart>,
    canvas: Color,
    darkOverlay: Boolean,
    onRead: (List<CaptionPart>) -> Unit,
) {
    if (parts.isEmpty()) return
    val ink = ink()
    CaptionPreview(
        parts,
        if (darkOverlay) Color.White else ink.text,
        onRead,
        Modifier.fillMaxWidth().background(
            Brush.verticalGradient(
                0f to canvas.copy(alpha = 0f),
                .36f to canvas.copy(alpha = .92f),
                1f to canvas,
            ),
        ).padding(start = 20.dp, end = 20.dp, top = 22.dp, bottom = 12.dp),
        if (darkOverlay) viewerLink else attachmentLink(),
        fontSize = 14,
    )
}

private class AttachmentVideoState {
    var view: VideoView? = null
    var failed by mutableStateOf(false)
    var playing by mutableStateOf(false)
    var position by mutableLongStateOf(0)
    var duration by mutableLongStateOf(0)

    fun toggle() {
        val video = view ?: return
        if (duration <= 0) return
        if (playing) video.pause() else video.start()
        playing = !playing
    }

    fun seek(fraction: Float) {
        position = (duration * fraction).toLong()
        view?.seekTo(position.toInt())
    }
}

@Composable
private fun AttachmentVideo(
    file: File,
    state: AttachmentVideoState,
) {
    LaunchedEffect(state, state.playing) {
        while (state.playing) {
            state.position = state.view?.currentPosition?.toLong() ?: 0L
            delay(100)
        }
    }
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        if (state.failed) {
            Text(stringResource(R.string.attachment_play_failed), color = ink().text)
        } else {
            AndroidView(
                factory = { context ->
                    VideoView(context).apply {
                        state.view = this
                        setOnPreparedListener {
                            state.duration = it.duration.toLong().coerceAtLeast(0)
                            seekTo(1)
                        }
                        setOnCompletionListener {
                            state.playing = false
                            state.seek(0f)
                        }
                        setOnErrorListener { _, _, _ ->
                            state.failed = true
                            true
                        }
                        setVideoPath(file.path)
                    }
                },
                modifier = Modifier.fillMaxSize(),
                onRelease = {
                    it.stopPlayback()
                    if (state.view === it) state.view = null
                },
                update = {},
            )
            if (!state.playing) {
                AttachmentIndicator(
                    stringResource(R.string.attachment_play),
                    AttachmentGlyphs.play,
                    null,
                    Modifier.clickable(role = Role.Button, onClick = state::toggle),
                    ready = true,
                    size = 52.dp,
                    fill = viewerBackground.copy(alpha = .77f),
                )
            }
        }
    }
}

@Composable
private fun VideoControls(state: AttachmentVideoState) {
    Row(
        Modifier.fillMaxWidth().background(viewerBackground.copy(alpha = .92f)).heightIn(min = 48.dp)
            .padding(horizontal = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(7.dp),
    ) {
        IconButton(stringResource(if (state.playing) R.string.attachment_pause else R.string.attachment_play), state::toggle, 44.dp) {
            Glyph(if (state.playing) AttachmentGlyphs.pause else AttachmentGlyphs.play, Color.White, width = 1.7f, filled = !state.playing)
        }
        Text(attachmentClock(state.position), color = Color.White, fontSize = 12.sp)
        PlaybackTrack(
            playbackFraction(state.position, state.duration),
            (state::seek).takeIf { state.duration > 0 },
            Modifier.weight(1f),
            viewer = true,
        )
        Text(attachmentClock(state.duration), color = Color.White, fontSize = 12.sp)
    }
}

private fun playbackFraction(
    position: Long,
    duration: Long,
): Float = if (duration > 0) (position.toFloat() / duration).coerceIn(0f, 1f) else 0f

@Composable
private fun Modifier.seekControl(
    progress: Float,
    seek: ((Float) -> Unit)?,
): Modifier {
    if (seek == null) return this
    val latest by rememberUpdatedState(seek)
    val label = stringResource(R.string.attachment_seek)
    return semantics {
        contentDescription = label
        progressBarRangeInfo = ProgressBarRangeInfo(progress, 0f..1f)
        setProgress {
            latest(it.coerceIn(0f, 1f))
            true
        }
    }.pointerInput(Unit) {
        detectTapGestures { latest((it.x / size.width.coerceAtLeast(1)).coerceIn(0f, 1f)) }
    }.pointerInput(Unit) {
        detectHorizontalDragGestures(
            onDragStart = { latest((it.x / size.width.coerceAtLeast(1)).coerceIn(0f, 1f)) },
        ) { change, _ ->
            change.consume()
            latest((change.position.x / size.width.coerceAtLeast(1)).coerceIn(0f, 1f))
        }
    }
}

@Composable
private fun Waveform(
    samples: List<Int>,
    color: Color,
    played: Color,
    progress: Float,
    height: Dp = 25.dp,
    seek: ((Float) -> Unit)? = null,
    maxBars: Int = samples.size,
) {
    Canvas(Modifier.fillMaxWidth().height(height).seekControl(progress, seek)) {
        val count = minOf(samples.size, maxBars, (size.width / 2.8.dp.toPx()).toInt().coerceAtLeast(1))
        if (count == 0) return@Canvas
        val step = size.width / count
        for (index in 0 until count) {
            val sample = samples[index * samples.size / count]
            val half = 1.dp.toPx() + (size.height - 2.dp.toPx()) * sample.coerceIn(0, 255) / 510f
            val x = (index + .5f) * step
            drawLine(
                if (index < count * progress) played else color,
                Offset(x, size.height / 2 - half),
                Offset(x, size.height / 2 + half),
                strokeWidth = (step * .44f).coerceIn(.75.dp.toPx(), 3.dp.toPx()),
                cap = StrokeCap.Round,
            )
        }
    }
}

@Composable
private fun PlaybackTrack(
    progress: Float,
    seek: ((Float) -> Unit)?,
    modifier: Modifier = Modifier,
    viewer: Boolean = false,
) {
    val base = if (viewer) Color(0xFF7B8FA9) else attachmentWave()
    val played = if (viewer) viewerLink else attachmentLink()
    Canvas(modifier.height(16.dp).seekControl(progress, seek)) {
        val center = size.height / 2f
        drawLine(base, Offset(0f, center), Offset(size.width, center), strokeWidth = 3.dp.toPx(), cap = StrokeCap.Round)
        if (progress > 0f) {
            drawLine(played, Offset(0f, center), Offset(size.width * progress, center), strokeWidth = 3.dp.toPx(), cap = StrokeCap.Round)
        }
    }
}

@Composable
private fun attachmentLocale(): Locale =
    if (LocalLayoutDirection.current == LayoutDirection.Rtl) {
        Locale.forLanguageTag(
            "fa",
        )
    } else {
        Locale.ROOT
    }

@Composable
private fun attachmentNumber(number: Int): String = String.format(attachmentLocale(), "%d", number)

@Composable
private fun attachmentClock(ms: Long): String = String.format(attachmentLocale(), "%d:%02d", ms / 60000, ms / 1000 % 60)

internal data class VoiceNote(val path: File, val duration: Long, val waveform: List<Int>)

internal class VoiceRecorder(private val context: Context) {
    enum class State { Idle, Held, Locked, Paused }

    var state by mutableStateOf(State.Idle)
        private set
    var elapsed by mutableLongStateOf(0)
        private set
    var failed by mutableStateOf(false)
        private set
    private var recorder: MediaRecorder? = null
    private var current: File? = null
    private var started = 0L
    private var previous = 0L
    private val segments = mutableListOf<File>()
    private val amplitudes = mutableListOf<Pair<Long, Int>>()
    val preview = AttachmentPlayer()
    private var previewFile: File? = null

    @Suppress("DEPRECATION")
    @SuppressLint("MissingPermission")
    fun start(hold: Boolean) {
        if (state == State.Held || state == State.Locked) return
        preview.close()
        previewFile?.delete()
        previewFile = null
        failed = false
        val recording =
            runCatching {
                val file = File.createTempFile("voice-", ".ogg", context.cacheDir)
                current = file
                val media = if (Build.VERSION.SDK_INT >= 31) MediaRecorder(context) else MediaRecorder()
                recorder = media
                media.setAudioSource(MediaRecorder.AudioSource.MIC)
                media.setOutputFormat(MediaRecorder.OutputFormat.OGG)
                media.setAudioEncoder(MediaRecorder.AudioEncoder.OPUS)
                media.setAudioChannels(1)
                media.setAudioSamplingRate(48000)
                media.setAudioEncodingBitRate(24000)
                media.setOutputFile(file.path)
                media.prepare()
                media.start()
                started = SystemClock.elapsedRealtime()
            }.isSuccess
        if (recording) {
            state = if (hold) State.Held else State.Locked
        } else {
            recorder?.release()
            recorder = null
            current?.delete()
            current = null
            failed = true
        }
    }

    fun lock() {
        if (state == State.Held) state = State.Locked
    }

    fun tick() {
        if (recorder != null) {
            elapsed = previous + SystemClock.elapsedRealtime() - started
            val amplitude = runCatching { recorder?.maxAmplitude ?: 0 }.getOrDefault(0)
            amplitudes.add(elapsed to (amplitude * 255 / 32767).coerceIn(0, 255))
        }
        preview.tick()
    }

    fun pause() {
        val media = recorder ?: return
        tick()
        recorder = null
        val file = current
        current = null
        val ended = runCatching { media.stop() }.isSuccess
        media.release()
        if (ended && file != null && file.length() > 0) {
            segments.add(file)
            previous = elapsed
        } else {
            file?.delete()
            elapsed = previous
            amplitudes.removeAll { it.first > previous }
        }
        state = State.Paused
    }

    suspend fun preview() {
        if (state != State.Paused) return
        val existing = previewFile
        if (existing != null) {
            preview.toggle(existing.path, existing)
            return
        }
        val parts = segments.toList()
        val path = combine(parts)
        if (state != State.Paused || segments != parts) {
            if (path != null && path !in parts) path.delete()
            return
        }
        if (path == null) {
            failed = true
            return
        }
        // A single part is already finalized and stays in the segment list.
        if (path !in parts) previewFile = path
        preview.toggle(path.path, path)
    }

    fun waveform(): List<Int> {
        if (amplitudes.isEmpty()) return List(64) { 0 }
        var cursor = 0
        return List(64) { index ->
            val from = index * elapsed / 64
            val to = (index + 1) * elapsed / 64
            var peak = -1
            while (cursor < amplitudes.size && amplitudes[cursor].first <= to) {
                peak = maxOf(peak, amplitudes[cursor++].second)
            }
            val before = amplitudes.getOrNull(cursor - 1)
            val after = amplitudes.getOrNull(cursor)
            when {
                peak >= 0 -> peak
                after == null -> before?.second ?: 0
                before == null || after.first - from < from - before.first -> after.second
                else -> before.second
            }
        }
    }

    suspend fun finish(): VoiceNote? {
        pause()
        preview.close()
        val parts = segments.toList()
        val duration = previous
        val wave = waveform()
        val prepared = combine(parts, forSend = true)
        if (state != State.Paused || segments != parts) {
            if (prepared != null && prepared !in parts) prepared.delete()
            return null
        }
        if (prepared != null) segments.remove(prepared)
        discard()
        if (prepared == null) {
            failed = true
            return null
        }
        return VoiceNote(prepared, duration, wave)
    }

    fun discard() {
        val media = recorder
        recorder = null
        if (media != null) {
            runCatching { media.stop() }
            media.release()
        }
        current?.delete()
        current = null
        preview.close()
        previewFile?.delete()
        previewFile = null
        segments.forEach { it.delete() }
        segments.clear()
        amplitudes.clear()
        elapsed = 0
        previous = 0
        state = State.Idle
        failed = false
    }

    /** Pausing finalizes each segment for preview. Only the upload needs the corrected Ogg pages. */
    private suspend fun combine(
        parts: List<File>,
        forSend: Boolean = false,
    ): File? =
        withContext(Dispatchers.IO) {
            val source = if (parts.size <= 1) parts.firstOrNull() else mergeVoiceParts(parts)
            if (source == null || !forSend) return@withContext source
            var output: File? = null
            try {
                val normalized = File.createTempFile("voice-", ".ogg", context.cacheDir)
                output = normalized
                finalizeVoiceOgg(source, normalized)
                normalized
            } catch (_: Exception) {
                output?.delete()
                null
            } finally {
                if (source !in parts) source.delete()
            }
        }

    /** Remux paused segments without re-encoding. */
    private fun mergeVoiceParts(parts: List<File>): File? {
        var file: File? = null
        val result =
            runCatching {
                val output = File.createTempFile("voice-", ".ogg", context.cacheDir)
                file = output
                val muxer = MediaMuxer(output.path, MediaMuxer.OutputFormat.MUXER_OUTPUT_OGG)
                try {
                    var track = -1
                    var last = -20_000L
                    val bytes = ByteBuffer.allocate(64 * 1024)
                    val info = MediaCodec.BufferInfo()
                    for (segment in parts) {
                        val extractor = MediaExtractor()
                        try {
                            extractor.setDataSource(segment.path)
                            extractor.selectTrack(0)
                            if (track == -1) {
                                track = muxer.addTrack(extractor.getTrackFormat(0))
                                muxer.start()
                            }
                            val base = last + 20_000L - extractor.sampleTime
                            while (true) {
                                val length = extractor.readSampleData(bytes, 0)
                                if (length < 0) break
                                last = base + extractor.sampleTime
                                val sync = extractor.sampleFlags and MediaExtractor.SAMPLE_FLAG_SYNC != 0
                                val flags = if (sync) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
                                info.set(0, length, last, flags)
                                muxer.writeSampleData(track, bytes, info)
                                extractor.advance()
                            }
                        } finally {
                            extractor.release()
                        }
                    }
                    muxer.stop()
                } finally {
                    muxer.release()
                }
                output
            }.getOrElse {
                file?.delete()
                null
            }
        return result
    }
}

private val voiceOggCrcTable =
    IntArray(256) { index ->
        var crc = index shl 24
        repeat(8) {
            crc = (crc shl 1) xor if (crc < 0) 0x04c11db7 else 0
        }
        crc
    }

private class VoiceOggPage(val header: ByteArray, val lacing: ByteArray, val body: ByteArray) {
    val fields: ByteBuffer = ByteBuffer.wrap(header).order(ByteOrder.LITTLE_ENDIAN)
    val flags: Int get() = header[5].toInt()

    fun checksum(): Int {
        var crc = 0
        for (part in arrayOf(header, lacing, body)) {
            for (byte in part) {
                crc = (crc shl 8) xor voiceOggCrcTable[(crc ushr 24) xor (byte.toInt() and 0xff)]
            }
        }
        return crc
    }

    fun audioSamples(): Long {
        var samples = 0L
        var start = 0
        var size = 0
        for (lace in lacing) {
            val length = lace.toInt() and 0xff
            size += length
            if (length == 255) continue
            require(size > 0)
            val toc = body[start].toInt() and 0xff
            val frames =
                when (toc and 3) {
                    0 -> 1
                    3 -> {
                        require(size >= 2)
                        body[start + 1].toInt() and 63
                    }
                    else -> 2
                }
            // The Opus TOC gives the frame duration. Ogg counts it on the 48 kHz granule clock.
            val duration = (toc shr 3) and 3
            val frameSamples =
                when {
                    toc and 0x80 != 0 -> 120 shl duration
                    toc and 0x60 == 0x60 -> if (duration and 1 == 0) 480 else 960
                    duration == 3 -> 2880
                    else -> 480 shl duration
                }
            val packetSamples = frames * frameSamples
            require(packetSamples in 120..5760)
            samples += packetSamples
            start += size
            size = 0
        }
        // Android flushes complete Opus packets, so a continued packet indicates a partial file.
        require(samples > 0 && size == 0)
        return samples
    }
}

private fun readVoiceOggPage(input: DataInputStream): VoiceOggPage? {
    val first = input.read()
    if (first < 0) return null
    val header = ByteArray(27)
    header[0] = first.toByte()
    input.readFully(header, 1, header.size - 1)
    require(header.copyOfRange(0, 4).decodeToString() == "OggS" && header[4] == 0.toByte())
    val lacing = ByteArray(header[26].toInt() and 0xff)
    input.readFully(lacing)
    val body = ByteArray(lacing.sumOf { it.toInt() and 0xff })
    input.readFully(body)
    return VoiceOggPage(header, lacing, body).also { page ->
        val expected = page.fields.getInt(22)
        page.fields.putInt(22, 0)
        require(page.checksum() == expected)
    }
}

/** Android's Ogg writer can store packet start positions and omit the final EOS flag. */
private fun finalizeVoiceOgg(
    source: File,
    output: File,
) {
    DataInputStream(source.inputStream().buffered()).use { input ->
        output.outputStream().buffered().use { sink ->
            var page = requireNotNull(readVoiceOggPage(input))
            val serial = page.fields.getInt(14)
            var sequence = 0
            var samples = 0L
            var preSkip = 0L
            var hasEndPositions = true
            while (true) {
                val next = readVoiceOggPage(input)
                require(page.fields.getInt(14) == serial && page.fields.getInt(18) == sequence)
                val flags = page.flags
                require(if (sequence == 0) flags == 2 else flags == 0 || (next == null && flags == 4))
                val oldPosition = page.fields.getLong(6)
                val position =
                    when (sequence) {
                        0 -> {
                            require(page.body.size >= 19 && page.body.copyOfRange(0, 8).decodeToString() == "OpusHead")
                            preSkip = (ByteBuffer.wrap(page.body).order(ByteOrder.LITTLE_ENDIAN).getShort(10).toInt() and 0xffff).toLong()
                            0L
                        }
                        1 -> {
                            require(page.body.size >= 8 && page.body.copyOfRange(0, 8).decodeToString() == "OpusTags")
                            0L
                        }
                        else -> {
                            val before = samples
                            samples += page.audioSamples()
                            if (next == null && flags == 4 && hasEndPositions && oldPosition in maxOf(before, preSkip + 1)..samples) {
                                oldPosition
                            } else {
                                if (oldPosition != samples) hasEndPositions = false
                                samples
                            }
                        }
                    }
                if (next == null) {
                    require(sequence >= 2 && position > preSkip)
                    page.header[5] = 4
                }
                page.fields.putLong(6, position)
                page.fields.putInt(22, page.checksum())
                sink.write(page.header)
                sink.write(page.lacing)
                sink.write(page.body)
                if (next == null) break
                page = next
                sequence++
            }
        }
    }
}

@Composable
internal fun AttachmentMic(
    recorder: VoiceRecorder,
    enabled: Boolean,
    send: () -> Unit,
    modifier: Modifier,
    fill: Color,
    tone: Color,
) {
    val context = LocalContext.current
    val label = stringResource(R.string.attachment_mic)
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    val latestSend by rememberUpdatedState(send)
    val permission =
        rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            if (!granted) Toast.makeText(context, R.string.attachment_mic_permission, Toast.LENGTH_SHORT).show()
        }

    fun start(hold: Boolean) {
        if (ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
            recorder.start(hold)
        } else {
            permission.launch(Manifest.permission.RECORD_AUDIO)
        }
    }
    Box(
        modifier.background(fill.copy(alpha = if (enabled) 1f else .45f))
            .semantics {
                role = Role.Button
                contentDescription = label
                if (enabled) {
                    onClick {
                        start(false)
                        true
                    }
                }
            }.pointerInput(enabled, rtl) {
                if (!enabled) return@pointerInput
                awaitEachGesture {
                    val down = awaitFirstDown()
                    down.consume()
                    start(true)
                    if (recorder.state != VoiceRecorder.State.Held) return@awaitEachGesture
                    val threshold = 57.dp.toPx()
                    try {
                        while (recorder.state == VoiceRecorder.State.Held) {
                            val next = awaitPointerEvent().changes.firstOrNull { it.id == down.id } ?: break
                            val delta = next.position - down.position
                            val cancel = if (rtl) delta.x >= threshold else delta.x <= -threshold
                            when {
                                cancel -> recorder.discard()
                                delta.y <= -threshold -> recorder.lock()
                                !next.pressed -> {
                                    recorder.pause()
                                    latestSend()
                                }
                            }
                            next.consume()
                        }
                    } finally {
                        if (recorder.state == VoiceRecorder.State.Held) recorder.discard()
                    }
                }
            },
        contentAlignment = Alignment.Center,
    ) { Glyph(AttachmentGlyphs.mic, tone, 20.dp) }
}

@Composable
internal fun HeldVoice(
    recorder: VoiceRecorder,
    modifier: Modifier = Modifier,
) {
    val ink = ink()
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    Row(modifier, verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.padding(start = 7.dp, end = 8.dp).size(8.dp).background(recordDanger(), CircleShape))
        Text(attachmentClock(recorder.elapsed), color = ink.text, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
        Row(
            Modifier.weight(1f).height(44.dp).clickable(role = Role.Button, onClick = recorder::discard),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp, Alignment.CenterHorizontally),
        ) {
            Glyph(if (rtl) AttachmentGlyphs.next else AttachmentGlyphs.previous, ink.muted, 17.dp)
            Text(stringResource(R.string.attachment_slide), color = ink.muted, fontSize = 13.sp, maxLines = 1)
        }
    }
}

@Composable
internal fun VoiceLock(
    recorder: VoiceRecorder,
    modifier: Modifier = Modifier,
) {
    val shape = RoundedCornerShape(24.dp)
    val ink = ink()
    val label = stringResource(R.string.attachment_swipe_lock)
    Column(
        modifier.size(46.dp, 68.dp).clip(shape).background(ink.field).border(1.dp, ink.line, shape)
            .semantics { contentDescription = label }.clickable(role = Role.Button, onClick = recorder::lock),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(5.dp, Alignment.CenterVertically),
    ) {
        Glyph(AttachmentGlyphs.up, attachmentLink(), 15.dp)
        Glyph(AttachmentGlyphs.lock, attachmentLink(), 19.dp)
    }
}

@Composable
private fun recordDanger() = if (isDark()) Color(0xFFFF929D) else Color(0xFFA52735)

@Composable
internal fun AttachmentVoiceControls(
    recorder: VoiceRecorder,
    sending: Boolean,
    send: () -> Unit,
) {
    val ink = ink()
    val scope = rememberCoroutineScope()
    val state = recorder.state
    if (recorder.failed) {
        Text(
            stringResource(R.string.attachment_record_failed),
            Modifier.padding(horizontal = 12.dp),
            color = ink.danger,
            fontSize = 13.sp,
        )
    }
    if (state != VoiceRecorder.State.Locked && state != VoiceRecorder.State.Paused) return
    val locked = state == VoiceRecorder.State.Locked
    val player = recorder.preview
    val shape = RoundedCornerShape(26.dp)
    Row(
        Modifier.fillMaxWidth().padding(8.dp, 6.dp, 8.dp, 5.dp)
            .heightIn(min = 50.dp).clip(shape).background(ink.field).border(1.dp, ink.line, shape).padding(horizontal = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        RecordButton(stringResource(R.string.attachment_discard), !sending, recorder::discard) {
            Box(Modifier.padding(start = 8.dp)) { TrashMark(recordDanger()) }
        }
        if (locked) {
            Row(Modifier.width(44.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                Box(Modifier.size(8.dp).background(recordDanger(), CircleShape))
                Text(attachmentClock(recorder.elapsed), color = ink.text, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, maxLines = 1)
            }
        } else {
            RecordButton(
                stringResource(if (player.playing) R.string.attachment_pause else R.string.attachment_preview),
                !sending,
                { scope.launch { recorder.preview() } },
                alignment = Alignment.CenterStart,
            ) {
                Box(Modifier.size(36.dp).background(attachmentSoft(), CircleShape), contentAlignment = Alignment.Center) {
                    Glyph(
                        if (player.playing) AttachmentGlyphs.pause else AttachmentGlyphs.play,
                        attachmentLink(),
                        width = 1.7f,
                        filled = !player.playing,
                    )
                }
            }
        }
        Column(Modifier.weight(1f).padding(start = 9.dp, end = 3.dp), verticalArrangement = Arrangement.Center) {
            Waveform(
                recorder.waveform(),
                attachmentWave(),
                attachmentLink(),
                playbackFraction(player.position, player.duration),
                height = 21.dp,
                seek =
                    if (!locked && player.duration > 0 && !sending) {
                        { fraction -> player.seek((player.duration * fraction).toLong()) }
                    } else {
                        null
                    },
            )
            if (!locked) {
                val total = attachmentClock(recorder.elapsed)
                Text(
                    if (player.position > 0) "${attachmentClock(player.position)} / $total" else total,
                    color = ink.muted,
                    fontSize = 11.sp,
                    lineHeight = 13.sp,
                    maxLines = 1,
                )
            }
        }
        RecordButton(
            stringResource(if (locked) R.string.attachment_pause else R.string.attachment_resume),
            !sending,
            { if (locked) recorder.pause() else recorder.start(false) },
        ) { Glyph(if (locked) AttachmentGlyphs.pause else AttachmentGlyphs.mic, ink.muted, 20.dp) }
        AttachmentAction(stringResource(R.string.attachment_send), !sending, send) { AttachmentSendMark() }
    }
}

@Composable
private fun RecordButton(
    label: String,
    enabled: Boolean,
    action: () -> Unit,
    alignment: Alignment = Alignment.Center,
    mark: @Composable () -> Unit,
) {
    Box(
        Modifier.size(44.dp).clip(CircleShape).semantics { contentDescription = label }
            .clickable(enabled = enabled, role = Role.Button, onClick = action),
        contentAlignment = alignment,
    ) { mark() }
}

@Composable
private fun AttachmentSendMark() {
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    Box(Modifier.graphicsLayer { scaleX = if (rtl) -1f else 1f }) { SendMark(Color.White) }
}

internal enum class AttachmentDestination { Downloads, Gallery }

internal data class AttachmentExportProgress(val gallery: Boolean, val files: List<String>, val percent: Int, val failed: Boolean)

private val invalidFilename = Regex("[\\\\/:*?\"<>|\\p{Cntrl}]")
private val nameSpaces = Regex("\\s+")
private val exportTime = DateTimeFormatter.ofPattern("uuuu-MM-dd'T'HH-mm-ssxxx", Locale.ROOT)

internal fun createAttachmentExport(
    context: Context,
    name: String,
    mime: String,
    destination: AttachmentDestination,
): Uri {
    val gallery = destination == AttachmentDestination.Gallery
    val video = gallery && mime.startsWith("video/")
    val location =
        when {
            !gallery -> Environment.DIRECTORY_DOWNLOADS
            video -> "${Environment.DIRECTORY_MOVIES}/Keryx"
            else -> "${Environment.DIRECTORY_PICTURES}/Keryx"
        }
    val volume = MediaStore.VOLUME_EXTERNAL_PRIMARY
    val collection =
        when {
            !gallery -> MediaStore.Downloads.getContentUri(volume)
            video -> MediaStore.Video.Media.getContentUri(volume)
            else -> MediaStore.Images.Media.getContentUri(volume)
        }
    val values =
        ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, name.replace(invalidFilename, "_").trim().trimStart('.').ifBlank { "file" })
            put(MediaStore.MediaColumns.MIME_TYPE, mime)
            put(MediaStore.MediaColumns.RELATIVE_PATH, location)
            put(MediaStore.MediaColumns.IS_PENDING, 1)
        }
    return context.contentResolver.insert(collection, values) ?: throw IOException("No MediaStore destination")
}

/** Null means Android has removed the destination. False means it was already published. */
internal fun pendingAttachmentExport(
    context: Context,
    uri: Uri,
): Boolean? =
    context.contentResolver.query(uri, arrayOf(MediaStore.MediaColumns.IS_PENDING), null, null, null)?.use {
        if (it.moveToFirst()) it.getInt(0) != 0 else null
    }

internal fun writeAttachmentExport(
    context: Context,
    uri: Uri,
    write: (OutputStream) -> Unit,
) {
    val output = context.contentResolver.openOutputStream(uri, "wt") ?: throw IOException("Unable to open MediaStore destination")
    output.use(write)
}

internal fun finishAttachmentExport(
    context: Context,
    uri: Uri,
) {
    val values = ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) }
    if (context.contentResolver.update(uri, values, null, null) != 1) throw IOException("Unable to publish export")
}

internal fun graphExport(
    context: Context,
    graph: JsonObject,
    excel: Boolean,
) {
    val csv = graph.graphCsv ?: throw IOException("Missing graph CSV")
    val title = graph.graphTitle.orEmpty().replace(invalidFilename, "-").replace(nameSpaces, "-").trim('.', '-')
    // Leave room for the time and extension even when every character in the title takes four bytes.
    val name = title.codePoints().limit(48).toArray().let { String(it, 0, it.size) }.ifEmpty { "graph" }
    val time = exportTime.format(OffsetDateTime.now()).replace(':', '-')
    val suffix = if (excel) "xlsx" else "csv"
    val mime = if (excel) "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" else "text/csv"
    val uri = createAttachmentExport(context, "${name}_$time.$suffix", mime, AttachmentDestination.Downloads)
    try {
        writeAttachmentExport(context, uri) { output ->
            if (excel) {
                val kind = graph.graphKind
                graphWorkbook(csv, kind == GraphKind.Pie || kind == GraphKind.Bar, output)
            } else {
                output.write(csv.toByteArray(Charsets.UTF_8))
            }
        }
        finishAttachmentExport(context, uri)
    } catch (error: Exception) {
        runCatching { context.contentResolver.delete(uri, null, null) }
        throw error
    }
}

internal val JsonObject?.graphCsv: String?
    get() = (this?.get("csv") as? JsonPrimitive)?.takeIf { it.isString }?.content

/** Read quoted fields including escaped quotes and embedded line breaks, as the graph renderer does. */
private fun graphRows(csv: String): Sequence<List<String>> =
    sequence {
        val row = mutableListOf<String>()
        val field = StringBuilder()
        var fieldStart = true
        var quoted = false
        var record = false
        var index = if (csv.startsWith('\uFEFF')) 1 else 0

        fun finishField() {
            row.add(field.toString())
            field.clear()
            fieldStart = true
        }
        while (index < csv.length) {
            val char = csv[index++]
            when {
                quoted && char == '"' -> {
                    if (index < csv.length && csv[index] == '"') {
                        field.append('"')
                        index++
                    } else {
                        quoted = false
                    }
                }
                quoted -> field.append(char)
                fieldStart && char == '"' -> {
                    quoted = true
                    fieldStart = false
                    record = true
                }
                char == ',' -> {
                    finishField()
                    record = true
                }
                char == '\r' || char == '\n' -> {
                    if (char == '\r' && index < csv.length && csv[index] == '\n') index++
                    if (record) {
                        finishField()
                        yield(row.toList())
                        row.clear()
                        record = false
                    }
                }
                else -> {
                    record = true
                    fieldStart = false
                    field.append(char)
                }
            }
        }
        if (record) {
            finishField()
            yield(row.toList())
        }
    }

private const val SPREADSHEET_NS = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
private const val OFFICE_REL_NS = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
private const val PACKAGE_REL_NS = "http://schemas.openxmlformats.org/package/2006/relationships"
private val escapedExcelText = Regex("_x[0-9a-fA-F]{4}_|[\\x00-\\x08\\x0b-\\x1f\\uFFFE\\uFFFF]")

private fun excelText(value: String): String =
    escapedExcelText.replace(value) { match ->
        val text = match.value
        if (text.length == 1) "_x${text[0].code.toString(16).padStart(4, '0')}_" else "_x005f_${text.drop(1)}"
    }

private fun graphWorkbook(
    csv: String,
    firstColumnIsLabel: Boolean,
    output: OutputStream,
) {
    ZipOutputStream(output).use { zip ->
        fun part(
            path: String,
            body: String,
        ) {
            zip.putNextEntry(ZipEntry(path))
            zip.write(body.trimIndent().toByteArray(Charsets.UTF_8))
            zip.closeEntry()
        }
        part(
            "[Content_Types].xml",
            """
            <Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
              <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
              <Default Extension="xml" ContentType="application/xml"/>
              <Override PartName="/xl/workbook.xml"
                ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
              <Override PartName="/xl/worksheets/sheet1.xml"
                ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
            </Types>
            """,
        )
        part(
            "_rels/.rels",
            """
            <Relationships xmlns="$PACKAGE_REL_NS">
              <Relationship Id="rId1" Type="$OFFICE_REL_NS/officeDocument" Target="xl/workbook.xml"/>
            </Relationships>
            """,
        )
        part(
            "xl/workbook.xml",
            """
            <workbook xmlns="$SPREADSHEET_NS" xmlns:r="$OFFICE_REL_NS">
              <sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets>
            </workbook>
            """,
        )
        part(
            "xl/_rels/workbook.xml.rels",
            """
            <Relationships xmlns="$PACKAGE_REL_NS">
              <Relationship Id="rId1" Type="$OFFICE_REL_NS/worksheet" Target="worksheets/sheet1.xml"/>
            </Relationships>
            """,
        )
        zip.putNextEntry(ZipEntry("xl/worksheets/sheet1.xml"))
        val xml = Xml.newSerializer()
        xml.setOutput(zip, "UTF-8")
        xml.startDocument("UTF-8", true)
        xml.setPrefix("", SPREADSHEET_NS)
        xml.startTag(SPREADSHEET_NS, "worksheet").startTag(SPREADSHEET_NS, "sheetData")
        var columns = 0
        graphRows(csv).forEachIndexed { row, cells ->
            if (row == 0) columns = cells.size
            require(columns in 2..16384 && cells.size == columns && row < 1048576)
            xml.startTag(SPREADSHEET_NS, "row").attribute(null, "r", (row + 1).toString())
            cells.forEachIndexed { col, cell ->
                xml.startTag(SPREADSHEET_NS, "c")
                if (row == 0 || (firstColumnIsLabel && col == 0)) {
                    xml.attribute(null, "t", "inlineStr")
                    xml.startTag(SPREADSHEET_NS, "is").startTag(SPREADSHEET_NS, "t")
                        .attribute("http://www.w3.org/XML/1998/namespace", "space", "preserve")
                        .text(excelText(cell)).endTag(SPREADSHEET_NS, "t").endTag(SPREADSHEET_NS, "is")
                } else {
                    val value = cell.trim().toDouble()
                    require(value.isFinite())
                    xml.startTag(SPREADSHEET_NS, "v").text(value.toString()).endTag(SPREADSHEET_NS, "v")
                }
                xml.endTag(SPREADSHEET_NS, "c")
            }
            xml.endTag(SPREADSHEET_NS, "row")
        }
        xml.endTag(SPREADSHEET_NS, "sheetData").endTag(SPREADSHEET_NS, "worksheet")
        xml.endDocument()
        zip.closeEntry()
    }
}

@Composable
private fun attachmentFailure(
    code: String?,
    fallback: Int,
): String {
    if (code == "outcome_unknown") return stringResource(R.string.queue_outcome_unknown)
    val label = stringResource(fallback)
    val error = StorageError.entries.firstOrNull { it.code() == code }
    return if (error == null) label else "$label · ${stringResource(storageLabel(error))}"
}
