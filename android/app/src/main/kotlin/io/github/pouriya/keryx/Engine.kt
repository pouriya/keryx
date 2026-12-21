// One background thread holds core's client, the WebSocket, the requests, the timer, the locked
// files and file chunks going up and coming down, like the web's worker. It does what core asks
// and feeds back what happened. Commands and events go through as they are. Nothing here logs, since what passes
// through holds passwords, words, tokens and messages.

package io.github.pouriya.keryx

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.provider.OpenableColumns
import android.widget.Toast
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.put
import okhttp3.Call
import okhttp3.Callback
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import java.io.File
import java.io.FileInputStream
import java.io.IOException
import java.net.URLEncoder
import java.nio.ByteBuffer
import java.util.Locale
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledFuture
import java.util.concurrent.ThreadLocalRandom
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicLong
import kotlin.coroutines.resume

/** How long a sticker's or photo's fetch is left to answer before it may be asked for again. */
private const val STICKER_RETRY_MS = 30_000L
private const val ATTACHMENT_CHUNK = 1024L * 1024

/** What pickers call an MP3, which goes as music: android/AGENTS.md. */
private val MP3_TYPES = setOf("audio/mpeg", "audio/mp3", "audio/mpeg3")

@Serializable
private data class AttachmentExport(
    val id: Long,
    val gallery: Boolean,
    val files: List<FileInfo>,
    val done: Int = 0,
    val uri: String? = null,
    val failed: Boolean = false,
    val attachments: List<Attachment> = emptyList(),
)

@Serializable
private data class KeptAttachments(
    val exports: List<AttachmentExport> = emptyList(),
)

private data class SubmissionKey(val command: Command, val dependencies: List<String>)

/** The JNI glue in android/ffi. */
object Core {
    init {
        System.loadLibrary("keryx_ffi")
    }

    @JvmStatic external fun create(
        platform: String,
        scope: String,
    ): Long

    @JvmStatic external fun ulid(): String

    @JvmStatic external fun step(
        handle: Long,
        input: String,
        now: Long,
    ): String

    /** `step` for `chunk_read` and `fetched`, whose bytes cross beside their JSON. */
    @JvmStatic external fun stepBytes(
        handle: Long,
        input: String,
        bytes: ByteArray,
        now: Long,
    ): String

    /** The bytes a `put_chunk` or `write_chunk` held back, once. */
    @JvmStatic external fun chunk(
        handle: Long,
        chunk: Long,
    ): ByteArray?

    /** The opened PNG and a sealed replacement when the cached copy could not be used. */
    @JvmStatic external fun graphImage(
        handle: Long,
        chat: String,
        seq: Long,
        graph: String,
        dark: Boolean,
        cached: ByteArray,
    ): Array<ByteArray?>?

    /** A BlurHash drawn as RGBA pixels, or null if it is not one. */
    @JvmStatic external fun blurhash(
        hash: String,
        width: Int,
        height: Int,
    ): ByteArray?

    /** A folder's name trimmed and folded as accepting a suggestion matches it. */
    @JvmStatic external fun fold(name: String): String

    @JvmStatic external fun scriptStep(input: String): String

    @JvmStatic external fun drop(handle: Long)

    /** Connects the call the last `join_call` named. Blocks for up to 10 seconds. */
    @JvmStatic external fun openRecording(
        handle: Long,
        chat: String,
        callSeq: Long,
        bytes: ByteArray,
    ): ByteArray?

    @JvmStatic external fun callConnect(
        handle: Long,
        server: String,
    ): Boolean

    @JvmStatic external fun callAudio(
        handle: Long,
        ts: Long,
        bytes: ByteArray,
    )

    @JvmStatic external fun callVideo(
        handle: Long,
        ts: Long,
        bytes: ByteArray,
        keyframe: Boolean,
    )

    @JvmStatic external fun callState(
        handle: Long,
        state: String,
    )

    /** Null on a timeout, or byte 0 as the kind and then the frame: see android/AGENTS.md. */
    @JvmStatic external fun callNext(
        handle: Long,
        timeout: Long,
    ): ByteArray?
}

/** A small bitmap's pixels as RGBA, from which core makes a BlurHash. */
internal fun thumbnailOf(bitmap: Bitmap): Thumbnail {
    val width = bitmap.width
    val height = bitmap.height
    val pixels = IntArray(width * height)
    bitmap.getPixels(pixels, 0, width, 0, 0, width, height)
    val rgba = ByteArray(pixels.size * 4)
    for ((at, pixel) in pixels.withIndex()) {
        rgba[at * 4] = (pixel shr 16).toByte()
        rgba[at * 4 + 1] = (pixel shr 8).toByte()
        rgba[at * 4 + 2] = pixel.toByte()
        rgba[at * 4 + 3] = (pixel ushr 24).toByte()
    }
    return Thumbnail(width, height, rgba)
}

/** What asking a server for its public features found. */
enum class Reach {
    Answers,
    NotAddress,
    Unreachable,
    NotKeryx,
}

class Engine internal constructor(
    private val context: Context,
    private val vault: Vault,
    private val platform: Platform,
    private val show: (Event) -> Unit,
    private val calls: (Output) -> Unit,
    private val unread: (Unread) -> Unit,
    private val callEnded: (String, Long, CallArchiveStatus) -> Unit,
    private val trying: () -> Unit,
    private val boundAccount: (SavedAccount) -> Unit,
    private val delegateLogin: (String, String, Command.LogIn, Long?) -> Boolean,
    private val clearedAccount: (SavedAccount) -> Unit,
    scriptChanged: (ScriptKey, String?) -> Unit,
) {
    private val thread = Executors.newSingleThreadScheduledExecutor()
    private val http = OkHttpClient()

    @Volatile private var server: String? = null

    @Volatile private var client = -1L

    /** Whether the app is on screen, kept so each new client starts with it. */
    private var inApp = false

    /** The client's handle, for the call's own threads. */
    val handle get() = client

    /** The server's address, for the call's connection. */
    val base get() = server

    /** Bumped with each new client, so a reply meant for an old one is dropped. */
    private var generation = 0

    @Volatile private var bound: String? = null
    private var archive: Archive? = null
    private var openCallDetail: Pair<String, Long>? = null
    private var socket: WebSocket? = null
    private var online = false
    private var timer: ScheduledFuture<*>? = null

    /** Files are read and their thumbnails made here, off the engine's thread. */
    private val preparing = Executors.newSingleThreadExecutor()
    private val files = Executors.newSingleThreadExecutor()
    private val handles = AtomicLong(1)

    private var keptAttachments = KeptAttachments()
    private var attachmentVault: Pair<String, String>? = null
    private val attachmentLocations = ConcurrentHashMap<String, Attachment>()
    private val downloadedJobs = ConcurrentHashMap<String, Event.FileJob>()
    private val uploadProgress = HashMap<String, Event.FileJob>()
    internal val scripts =
        ScriptRuns(
            thread,
            ::feed,
            { id, command -> enqueue(id, command) },
            { storedAccount?.device },
            { bound },
            { key ->
                try {
                    val row = archive?.message(key.chat, key.seq)
                    row?.content_kind == CONTENT_SCRIPT_REQUEST && row.kind == 0 && !row.hidden
                } catch (_: android.database.SQLException) {
                    false
                }
            },
            scriptChanged,
        )

    private val requestedDownloads = HashSet<String>()
    private val stickersAsked = HashMap<String, Long>()
    private var writingExport: Long? = null
    private val attachmentState = MutableStateFlow(AttachmentTransfers())
    internal val attachmentTransfers = attachmentState.asStateFlow()

    @Volatile private var storedAccount: SavedAccount? = null
    internal val savedAccount get() = storedAccount
    private var eventStore: EventStore? = null

    @Volatile private var fileStore: FileStore? = null

    private data class LoginAttempt(val command: Command.LogIn, val tag: Long?)

    private var login: LoginAttempt? = null
    private var waitingForStore: LoginAttempt? = null
    private var storageLoaded = false
    private var cleanupRunning = false
    private var finishingSignIn: Event.SignedIn? = null
    private var storageFault: StorageError? = null
    private var bootstrapToken: String? = null
    private val draftIds = HashSet<String>()
    private val tags = HashMap<String, Long>()
    private val unsaved = HashMap<String, Input.Submit>()
    private val failedSubmissions = ConcurrentHashMap<SubmissionKey, String>()
    private val unsavedPhotos = HashMap<String, Pair<JsonObject, ByteArray>>()
    private val savedCallbacks = HashMap<String, (Boolean) -> Unit>()
    private val completionCallbacks = HashMap<String, (Event.Outbox) -> Unit>()
    private val pendingUpdates = MutableStateFlow<Map<String, Event.Outbox>>(emptyMap())
    internal val pendingActions = pendingUpdates.asStateFlow()
    private val savedRules = MutableStateFlow<Set<RulesSeen>>(emptySet())
    internal val rulesSeen = savedRules.asStateFlow()
    private val accountError = MutableStateFlow<StorageError?>(null)
    internal val storageError = accountError.asStateFlow()

    internal fun refreshUnread() = thread.execute { reportUnread() }

    internal fun hasPendingWork(): Boolean =
        pendingUpdates.value.isNotEmpty() || attachmentState.value.downloads.values.any { it.done < it.total } ||
            attachmentState.value.exports.isNotEmpty()

    internal fun localId(): String = Core.ulid().also { id -> thread.execute { draftIds.add(id) } }

    internal fun retryStorage() =
        thread.execute {
            val account = storedAccount
            if (account?.cleanup == true && !storageLoaded) {
                finishInterruptedCleanup(account)
                return@execute
            }
            feed(Input.RetryStorage)
            scripts.storageRetried()
            if (account != null && !account.cleanup) {
                try {
                    val token = vault.get(account.address, account.account, "token")?.toString(Charsets.UTF_8)
                    feed(Input.StartStorage(true, token))
                } catch (failure: Exception) {
                    storageFailed(failure.storageError())
                }
            }
        }

    internal fun retryUnsaved(id: String) =
        thread.execute {
            feed(Input.RetryStorage)
            val photo = unsavedPhotos[id]
            if (photo != null) feedBytes(photo.first, photo.second) else unsaved[id]?.let { feed(it) }
        }

    internal fun sendPassword(
        id: String,
        password: String,
    ) = thread.execute { feed(Input.OutboxPassword(id, password)) }

    internal fun retryFile(id: String) = thread.execute { feed(Input.RetryFile(id)) }

    internal fun discardUpload(id: String) = thread.execute { feed(Input.DiscardUpload(id)) }

    internal fun submit(
        command: Command,
        id: String? = null,
        dependsOn: List<String> = emptyList(),
        finished: ((Event.Outbox) -> Unit)? = null,
        saved: ((Boolean) -> Unit)? = null,
    ): String {
        val action = id ?: submissionId(command, dependsOn)
        thread.execute {
            if (saved != null) savedCallbacks[action] = saved
            if (finished != null) completionCallbacks[action] = finished
            enqueue(action, command, dependsOn)
        }
        return action
    }

    private fun submissionId(
        command: Command,
        dependsOn: List<String> = emptyList(),
    ): String = failedSubmissions[SubmissionKey(command, dependsOn)] ?: Core.ulid()

    private fun enqueue(
        id: String,
        command: Command,
        dependsOn: List<String> = emptyList(),
    ) {
        val newIds =
            when (command) {
                is Command.Folders -> command.folder_list.map { it.id }
                is Command.Topics -> command.topic_list.map { it.id }
                else -> emptyList()
            }.filter { it in draftIds }
        val safe = if (command is Command.SetNames) command.copy(password = null) else command
        val input = Input.Submit(id, safe, depends_on = dependsOn, new_ids = newIds)
        if (failedSubmissions[SubmissionKey(safe, dependsOn)] == id) feed(Input.RetryStorage)
        unsaved[id] = input
        feed(input)
    }

    private fun publish(event: Event.Outbox) {
        val intent = unsaved[event.id]
        val previous = pendingUpdates.value[event.id]
        val provided = intent?.command
        val visibleIntent =
            when (provided) {
                null, is Command.Terminate, is Command.RevokeAgentToken, is Command.DisableAgent,
                is Command.AgentPhoto, is Command.ChatPhoto, is Command.TopicPhoto,
                -> null
                else ->
                    if (event.command == null && previous == null) {
                        wire.encodeToJsonElement(
                            Command.serializer(),
                            provided,
                        ).jsonObject
                    } else {
                        null
                    }
            }
        val shown = event.copy(command = event.command ?: previous?.command ?: visibleIntent)
        val status = event.status.state
        val unsavedFailure = status == "unsaved" || (status == "failed" && event.command == null && intent != null)
        if (intent != null) {
            val key = SubmissionKey(intent.command, intent.depends_on)
            if (unsavedFailure) failedSubmissions[key] = event.id else failedSubmissions.remove(key, event.id)
        }
        if (!unsavedFailure) {
            unsaved.remove(event.id)
            unsavedPhotos.remove(event.id)
        }
        if (status == "queued" && intent?.command is Command.Seen) {
            val seen = intent.command
            try {
                archive?.seenUpTo(seen.chat, seen.up_to_seq, seen.topic, seen.thread)
                reportUnread()
            } catch (failure: android.database.SQLException) {
                storageFailed(failure.storageError())
            }
        }
        savedCallbacks.remove(event.id)?.let { callback ->
            context.mainExecutor.execute { callback(!unsavedFailure) }
        }
        pendingUpdates.value =
            if (status == "succeeded" || status == "discarded") {
                pendingUpdates.value - event.id
            } else {
                pendingUpdates.value + (event.id to shown)
            }
        val code = event.failureCode()
        if (status == "succeeded" || status == "discarded" || code != null) {
            tags.remove(event.id)?.let { show(Event.Answered(it, code = code)) }
            completionCallbacks.remove(event.id)?.let { callback ->
                context.mainExecutor.execute { callback(event) }
            }
        }
    }

    internal fun readyAttachment(file: FileInfo): File? {
        val job = downloadedJobs[file.id] ?: return null
        if (job.status.state != "available") return null
        return fileStore?.available(job.job)?.takeIf { it.isFile && it.length() == file.size }
    }

    internal suspend fun inspectAttachments(uris: List<Uri>): List<StagedAttachment> =
        withContext(Dispatchers.IO) {
            uris.map { uri ->
                ensureActive()
                FileStore.keepAccess(context, uri)
                val spec = runCatching { spec(uri) }.getOrNull()
                val name = spec?.name ?: uri.lastPathSegment.orEmpty().substringAfterLast('/').ifBlank { "file" }
                StagedAttachment(name, spec, uri, Core.ulid())
            }
        }

    internal fun sendAttachments(
        place: AttachmentPlace,
        items: List<StagedAttachment>,
        album: Boolean,
        caption: String?,
        batch: String?,
        saved: (List<StagedAttachment>) -> Unit,
    ) {
        if (items.isEmpty() || items.any { it.spec == null }) {
            saved(items)
            return
        }
        val messages = if (album) listOf(items) else items.map(::listOf)
        val unsaved = ArrayList<StagedAttachment>()
        var remaining = messages.size
        for ((index, group) in messages.withIndex()) {
            submit(
                Command.SendAttachments(
                    place.chat,
                    group.map { UploadSource(it.source.toString(), requireNotNull(it.spec)) },
                    caption.takeIf { index == 0 },
                    place.topic,
                    place.thread,
                    place.reply,
                    batch,
                ),
                id = group.first().action,
            ) { kept ->
                if (!kept) unsaved.addAll(group)
                remaining -= 1
                if (remaining == 0) saved(items.filter { it in unsaved })
            }
        }
    }

    internal fun sendVoiceAttachment(
        place: AttachmentPlace,
        note: VoiceNote,
    ) {
        val spec =
            FileSpec(
                handles.getAndIncrement(),
                1,
                "voice.ogg",
                "audio/ogg",
                note.path.length(),
                duration = note.duration,
                waveform = note.waveform,
            )
        sendAttachments(place, listOf(StagedAttachment(spec.name, spec, Uri.fromFile(note.path), Core.ulid())), false, null, null) {}
    }

    internal fun resolveAttachment(
        id: String,
        retry: Boolean,
    ) {
        if (retry) {
            if (pendingUpdates.value[id]?.status?.state == "unsaved") retryUnsaved(id) else retryFile(id)
        } else {
            discardUpload(id)
        }
    }

    internal fun fetchAttachment(file: FileInfo) = thread.execute { requestAttachment(file, retry = true) }

    private fun requestAttachment(
        file: FileInfo,
        retry: Boolean = false,
    ) {
        if (readyAttachment(file) != null || file.id in requestedDownloads) return
        val location = attachmentLocations[file.id] ?: return
        val active = downloadedJobs[file.id]?.takeUnless { it.job == "00000000000000000000000000" }
        if (active != null) {
            if (active.status.state == "available" || retry && active.status.state in setOf("failed", "paused")) {
                feed(Input.RetryFile(active.job))
            }
            return
        }
        requestedDownloads.add(file.id)
        feed(Input.DownloadAttachment(location))
    }

    internal fun saveAttachments(
        files: List<FileInfo>,
        gallery: Boolean,
    ) = thread.execute {
        if (files.isEmpty() || gallery && files.any { it.kind != 3 && it.kind != 5 }) return@execute
        val ids = files.map(FileInfo::id)
        val previous = keptAttachments.exports.firstOrNull { it.gallery == gallery && it.files.map(FileInfo::id) == ids }
        if (previous != null && previous.id == writingExport) return@execute
        val job =
            previous?.copy(failed = false)
                ?: AttachmentExport(
                    ThreadLocalRandom.current().nextLong(1, Long.MAX_VALUE), gallery, files,
                    attachments = files.mapNotNull { attachmentLocations[it.id] },
                )
        if (!saveExport(job)) {
            exportToast(R.string.attachment_export_failed)
            return@execute
        }
        files.drop(job.done).forEach { requestAttachment(it, retry = true) }
        continueExports()
    }

    internal fun saveGraph(
        graph: JsonObject,
        excel: Boolean,
    ) = preparing.execute {
        val saved = runCatching { graphExport(context, graph, excel) }.isSuccess
        exportToast(if (saved) R.string.attachment_saved_downloads else R.string.attachment_export_failed)
    }

    private fun saveExport(job: AttachmentExport): Boolean {
        val exports = keptAttachments.exports
        val next =
            if (job.done == job.files.size) {
                exports.filterNot { it.id == job.id }
            } else if (exports.any { it.id == job.id }) {
                exports.map { if (it.id == job.id) job else it }
            } else {
                exports + job
            }
        return keepAttachments(keptAttachments.copy(exports = next))
    }

    private fun continueExports() {
        if (!inApp || writingExport != null || attachmentVault == null) return
        for (job in keptAttachments.exports) {
            if (job.failed) continue
            // Each job keeps its destination before writing so a published file can be recognized after a restart.
            val file = job.files[job.done]
            val existing = job.uri?.let(Uri::parse)
            val pending =
                try {
                    existing?.let { pendingAttachmentExport(context, it) }
                } catch (_: Exception) {
                    saveExport(job.copy(failed = true))
                    continue
                }
            if (pending == false) {
                finishExport(job)
                return
            }
            val path = readyAttachment(file)
            if (path == null) {
                requestAttachment(file)
                continue
            }
            val destination = if (job.gallery) AttachmentDestination.Gallery else AttachmentDestination.Downloads
            val uri =
                if (pending == true && existing != null) {
                    existing
                } else {
                    try {
                        createAttachmentExport(context, file.name, file.mime, destination)
                    } catch (_: Exception) {
                        saveExport(job.copy(failed = true))
                        exportToast(R.string.attachment_export_failed)
                        continue
                    }
                }
            val ready = job.copy(uri = uri.toString())
            if (ready != job && !saveExport(ready)) {
                runCatching { context.contentResolver.delete(uri, null, null) }
                exportToast(R.string.attachment_export_failed)
                return
            }
            val expected = generation
            writingExport = ready.id
            preparing.execute {
                val written =
                    runCatching {
                        FileInputStream(path).use { input ->
                            writeAttachmentExport(context, uri) { output ->
                                if (input.copyTo(output) != file.size) throw IOException("Attachment changed before export")
                            }
                        }
                    }.isSuccess
                thread.execute complete@{
                    if (expected != generation) return@complete
                    writingExport = null
                    if (written && readyAttachment(file) != null && runCatching { finishAttachmentExport(context, uri) }.isSuccess) {
                        finishExport(ready)
                    } else {
                        saveExport(ready.copy(failed = true))
                        exportToast(R.string.attachment_export_failed)
                        continueExports()
                    }
                }
            }
            return
        }
    }

    private fun finishExport(job: AttachmentExport) {
        val next = job.copy(done = job.done + 1, uri = null)
        if (!saveExport(next)) {
            exportToast(R.string.attachment_export_failed)
            return
        }
        if (next.done == next.files.size) {
            exportToast(if (next.gallery) R.string.attachment_saved_gallery else R.string.attachment_saved_downloads)
        }
        thread.execute { continueExports() }
    }

    private fun exportToast(label: Int) {
        context.mainExecutor.execute { Toast.makeText(context, label, Toast.LENGTH_SHORT).show() }
    }

    private fun keepAttachments(next: KeptAttachments): Boolean {
        val (base, owner) = attachmentVault ?: return false
        return try {
            vault.put(base, owner, "attachment-state", wire.encodeToString(KeptAttachments.serializer(), next).toByteArray())
            keptAttachments = next
            showAttachments()
            true
        } catch (_: Exception) {
            false
        }
    }

    private fun showAttachments() {
        val uploads =
            pendingUpdates.value.values.mapNotNull { action ->
                val payload = action.command ?: return@mapNotNull null
                if ((payload["type"] as? JsonPrimitive)?.contentOrNull != "send_attachments") return@mapNotNull null
                val command = wire.decodeFromJsonElement(Command.serializer(), payload) as Command.SendAttachments
                val first = command.files.firstOrNull()?.spec ?: return@mapNotNull null
                val jobs = uploadProgress.values.filter { it.action == action.id }
                UploadAttachment(
                    AttachmentPlace(command.chat, command.topic, command.thread, command.reply),
                    action.id,
                    command.files.joinToString { it.spec.name },
                    first.kind,
                    jobs.sumOf { it.done },
                    jobs.sumOf { it.total }.takeIf { it > 0 } ?: command.files.sumOf {
                        ((it.spec.size - 1).coerceAtLeast(0) / ATTACHMENT_CHUNK + 1)
                    },
                    jobs.any { it.status.state == "active" } || action.status.state == "attempting",
                    action.failureCode(),
                    first.duration,
                    first.waveform,
                    canRetry = action.status.state == "attachment_paused" || action.status.state == "unsaved",
                    canSkip = action.status.state == "attachment_paused",
                )
            }
        val downloads =
            downloadedJobs.mapValues { (_, job) ->
                DownloadAttachment(
                    job.done,
                    job.total,
                    job.status.state in setOf("failed", "paused"),
                    job.status.code ?: job.status.error?.code(),
                    available = job.status.state == "available",
                )
            }
        val exports =
            keptAttachments.exports.map { export ->
                val remaining = export.files.drop(export.done)
                val progress =
                    remaining.sumOf { file ->
                        val download = downloads[file.id]
                        when {
                            readyAttachment(file) != null -> 100
                            download != null -> (download.done * 100 / download.total.coerceAtLeast(1)).coerceIn(0, 100).toInt()
                            else -> 0
                        }
                    }
                AttachmentExportProgress(
                    export.gallery,
                    export.files.map(FileInfo::id),
                    (export.done * 100 + progress) / export.files.size,
                    export.failed || remaining.any { downloads[it.id]?.failed == true },
                )
            }
        attachmentState.value = AttachmentTransfers(uploads, downloads, exports)
    }

    private fun loadAttachments(
        base: String,
        owner: String,
    ) {
        if (attachmentVault == (base to owner)) return
        attachmentVault = base to owner
        try {
            keptAttachments = vault.get(base, owner, "attachment-state")?.let {
                wire.decodeFromString<KeptAttachments>(it.toString(Charsets.UTF_8))
            } ?: KeptAttachments()
            for (export in keptAttachments.exports) for (attachment in export.attachments) {
                attachmentLocations[attachment.file] = attachment
            }
        } catch (failure: Exception) {
            storageFailed(failure.storageError())
        }
        showAttachments()
        continueExports()
    }

    private fun attachmentEvent(event: Event) {
        when (event) {
            Event.ArchiveSynced -> continueExports()
            is Event.Outbox -> {
                if (event.status.state == "succeeded" || event.status.state == "discarded") {
                    uploadProgress.entries.removeAll { it.value.action == event.id }
                }
                showAttachments()
            }
            is Event.FileJob -> {
                val attachment = event.attachment
                if (attachment != null) {
                    requestedDownloads.remove(attachment.file)
                    if (event.status.state == "removed") {
                        downloadedJobs.remove(attachment.file)
                        attachmentLocations.remove(attachment.file)
                    } else {
                        downloadedJobs[attachment.file] = event
                    }
                    showAttachments()
                    if (event.status.state == "available") continueExports()
                } else if (event.action != null) {
                    uploadProgress[event.job] = event
                    showAttachments()
                }
            }
            is Event.Message -> for (file in event.message.files.orEmpty()) {
                attachmentLocations[file.id] = Attachment(event.message.chat, event.message.seq, file.id)
            }
            is Event.Edited -> for (file in event.message.files.orEmpty()) {
                attachmentLocations[file.id] = Attachment(event.message.chat, event.target_seq, file.id)
            }
            is Event.Removed, is Event.Deleted -> {
                val (chat, seq) =
                    when (event) {
                        is Event.Removed -> event.chat to event.seq
                        is Event.Deleted -> event.chat to event.seq
                        else -> return
                    }
                val blocked = attachmentLocations.values.filter { it.chat == chat && it.seq == seq }.map(Attachment::file)
                for (id in blocked) {
                    attachmentLocations.remove(id)
                    downloadedJobs.remove(id)
                }
                if (blocked.isNotEmpty()) showAttachments()
            }
            else -> Unit
        }
    }

    fun stickerFile(id: String) = File(File(context.cacheDir, "stickers"), "$id.webp")

    /** Fetches a sticker unless it is kept, or was asked for in the last 30 seconds. */
    fun sticker(id: String) =
        thread.execute {
            val now = System.currentTimeMillis()
            if (stickerFile(id).exists() || (stickersAsked[id] ?: 0L) > now - STICKER_RETRY_MS) return@execute
            stickersAsked[id] = now
            handle(Command.StickerImage(id))
        }

    /** Keeps a fetched sticker's WebP, written whole or not at all. */
    private fun keepSticker(event: Event.StickerImage): Boolean {
        stickersAsked.remove(event.sticker)
        val target = stickerFile(event.sticker)
        return try {
            target.parentFile?.mkdirs()
            val part = File(target.parentFile, "${event.sticker}.part")
            part.writeBytes(java.util.Base64.getDecoder().decode(event.bytes))
            part.renameTo(target)
        } catch (_: Exception) {
            false
        }
    }

    /** Photos asked for and not yet answered, by id, with when: on the engine's thread. */
    private val photosAsked = HashMap<String, Long>()

    /** This account, its photo when the upload began, the JPEG going up, and the photo its save named. */
    private var account: String? = null
    private var ownPhoto: String? = null
    private var uploadFrom: String? = null
    private var uploading: ByteArray? = null
    private var savedPhoto: String? = null

    /**
     * Where an opened photo is kept, in the cache folder, as android/AGENTS.md chose. A photo id is
     * never reused, so it is fetched again only if Android cleared the cache.
     */
    fun photoFile(id: String) = File(File(context.cacheDir, "photos"), "$id.jpg")

    /** Fetches and opens the photo a shown profile names, unless it is kept or was just asked for. */
    fun photo(
        account: String,
        id: String,
    ) = thread.execute {
        val now = System.currentTimeMillis()
        if (photoFile(id).exists() || (photosAsked[id] ?: 0L) > now - STICKER_RETRY_MS) return@execute
        photosAsked[id] = now
        handle(Command.Photo(account))
    }

    /** Fetches and opens the photo a group's or channel's profile names, unless it is kept or was just asked for. */
    fun chatPhoto(
        chat: String,
        id: String,
    ) = thread.execute {
        val now = System.currentTimeMillis()
        if (photoFile(id).exists() || (photosAsked[id] ?: 0L) > now - STICKER_RETRY_MS) return@execute
        photosAsked[id] = now
        handle(Command.ChatPhotoGet(chat))
    }

    /** Fetches and opens the photo a topic's profile names, unless it is kept or was just asked for. */
    fun topicPhoto(
        chat: String,
        topic: String,
        id: String,
    ) = thread.execute {
        val now = System.currentTimeMillis()
        if (photoFile(id).exists() || (photosAsked[id] ?: 0L) > now - STICKER_RETRY_MS) return@execute
        photosAsked[id] = now
        handle(Command.TopicPhotoGet(chat, topic))
    }

    /**
     * A group's or channel's kept history, newest first, handed back on the main thread's side by `then`.
     * The rows holding a delete's or edit's copies go to core too, which opens them and shows each again.
     */
    fun history(
        chat: String,
        then: (List<ChatEvent>) -> Unit,
    ) = thread.execute {
        val events =
            try {
                archive?.history(chat) ?: emptyList()
            } catch (_: android.database.SQLException) {
                emptyList()
            }
        then(events)
        val copied = events.filter { it.copy_list.isNotEmpty() }
        if (copied.isNotEmpty()) handle(Command.OpenHistory(chat, copied))
    }

    /** Opens one call for the detail and drops the selection when the detail closes. */
    fun callDetail(
        chat: String?,
        seq: Long? = null,
    ) = thread.execute {
        openCallDetail = if (chat != null && seq != null) chat to seq else null
        val looking = openCallDetail
        if (looking == null) handle(Command.CloseCallArchive) else openCallArchive(looking.first, looking.second)
    }

    private fun openCallArchive(
        chat: String,
        seq: Long,
    ) {
        val rows =
            try {
                archive?.call(chat, seq).orEmpty()
            } catch (_: android.database.SQLException) {
                emptyList()
            }
        handle(Command.OpenCallArchive(chat, seq, rows))
    }

    /** Download sealed bytes only once the archive has supplied its verified replay keys. */
    suspend fun replay(
        chat: String,
        callSeq: Long,
    ): ByteArray? =
        suspendCancellableCoroutine { waiting ->
            thread.execute {
                if (!waiting.isActive) return@execute
                val builder = recordingRequest(chat, callSeq)
                if (builder == null) {
                    waiting.resume(null)
                    return@execute
                }
                val handle = client
                val request = http.newCall(builder.build())
                waiting.invokeOnCancellation { request.cancel() }
                request.enqueue(
                    object : Callback {
                        override fun onFailure(
                            call: Call,
                            e: IOException,
                        ) {
                            if (waiting.isActive) waiting.resume(null)
                        }

                        override fun onResponse(
                            call: Call,
                            response: Response,
                        ) {
                            val opened =
                                runCatching {
                                    response.use {
                                        if (it.isSuccessful && waiting.isActive) {
                                            it.body?.bytes()?.let { file -> Core.openRecording(handle, chat, callSeq, file) }
                                        } else {
                                            null
                                        }
                                    }
                                }.getOrNull()
                            if (waiting.isActive) waiting.resume(opened)
                        }
                    },
                )
            }
        }

    suspend fun removeRecording(
        chat: String,
        callSeq: Long,
    ): Boolean =
        suspendCancellableCoroutine { waiting ->
            thread.execute {
                if (!waiting.isActive) return@execute
                val builder = recordingRequest(chat, callSeq)
                if (builder == null) {
                    waiting.resume(false)
                    return@execute
                }
                val request = http.newCall(builder.delete().build())
                waiting.invokeOnCancellation { request.cancel() }
                request.enqueue(
                    object : Callback {
                        override fun onFailure(
                            call: Call,
                            e: IOException,
                        ) {
                            if (waiting.isActive) waiting.resume(false)
                        }

                        override fun onResponse(
                            call: Call,
                            response: Response,
                        ) {
                            val removed = response.use { it.isSuccessful }
                            if (waiting.isActive) waiting.resume(removed)
                        }
                    },
                )
            }
        }

    private fun recordingRequest(
        chat: String,
        callSeq: Long,
    ): Request.Builder? {
        val base = server ?: return null
        val account = bound ?: return null
        if (openCallDetail != (chat to callSeq)) return null
        val token = vault.get(base, account, "token")?.toString(Charsets.UTF_8) ?: return null
        return Request.Builder().url("$base/api/v1/calls/$chat/$callSeq/recording").header("Authorization", "Bearer $token")
    }

    /** Opens or renders the current account's graph. The private cache holds only sealed bytes. */
    internal suspend fun graphImage(
        chat: String,
        seq: Long,
        graph: JsonObject,
        dark: Boolean,
    ): Bitmap? =
        suspendCancellableCoroutine { waiting ->
            thread.execute {
                if (!waiting.isActive) return@execute
                val base = server
                val account = bound
                if (base == null || account == null || client < 0) {
                    waiting.resume(null)
                    return@execute
                }
                val theme = if (dark) "dark" else "light"
                val folder = File(context.cacheDir, "graphs/${URLEncoder.encode(base, "UTF-8")}/$account/$chat")
                val target = File(folder, "$seq-$theme")
                val cached =
                    try {
                        target.readBytes()
                    } catch (_: IOException) {
                        ByteArray(0)
                    }
                // The title is laid out by the bubble and viewer, outside the PNG.
                val chart = JsonObject(graph - "title")
                val result = Core.graphImage(client, chat, seq, chart.toString(), dark, cached)
                val png = result?.get(0)
                val image = png?.let { BitmapFactory.decodeByteArray(it, 0, it.size) }
                if (image != null) result?.get(1)?.let { keep(target, it) }
                waiting.resume(image)
            }
        }

    /** Keeps bytes as a file, written whole or not at all. */
    private fun keep(
        target: File,
        bytes: ByteArray,
    ): Boolean =
        try {
            target.parentFile?.mkdirs()
            val part = File(target.parentFile, "${target.name}.part")
            part.writeBytes(bytes)
            part.renameTo(target)
        } catch (_: Exception) {
            false
        }

    /**
     * Sends a new photo: a square JPEG and its small pixels, which cross JNI as bytes beside the
     * JSON. Once its save names it, the JPEG is kept as that photo, so it is never fetched back.
     */
    fun setPhoto(
        jpeg: ByteArray,
        thumbnail: Thumbnail,
    ): String {
        val id = Core.ulid()
        thread.execute {
            uploadFrom = ownPhoto
            uploading = jpeg
            savedPhoto = null
            val input =
                buildJsonObject {
                    put("type", "set_photo")
                    put("id", id)
                    put("thumbnail", wire.encodeToJsonElement(Thumbnail.serializer(), thumbnail))
                }
            unsavedPhotos[id] = input to jpeg
            feedBytes(input, jpeg)
        }
        return id
    }

    /** Follows this account's own photo, and keeps an upload once its save named it. */
    private fun ownProfile(event: Event) {
        when (event) {
            is Event.SignedIn -> account = event.account
            is Event.Profile ->
                if (event.profile.account == account) {
                    ownPhoto = event.profile.photo?.id
                    savedPhoto = ownPhoto
                }
            is Event.ProfileSaved -> {
                val jpeg = uploading
                val named = savedPhoto
                if (jpeg != null && named != null && named != uploadFrom) {
                    keep(photoFile(named), jpeg)
                    uploading = null
                }
            }
            is Event.Error -> uploading = null
            is Event.LoggedOut -> {
                account = null
                ownPhoto = null
                uploading = null
            }
            else -> Unit
        }
    }

    fun sendFiles(
        chat: String,
        uris: List<Uri>,
        caption: String,
    ) = preparing.execute {
        val items =
            uris.map { uri ->
                FileStore.keepAccess(context, uri)
                val spec = runCatching { spec(uri) }.getOrNull()
                StagedAttachment(spec?.name.orEmpty(), spec, uri, Core.ulid())
            }
        val album = items.size > 1 && items.all { it.spec?.kind in listOf(3, 5) }
        context.mainExecutor.execute {
            sendAttachments(
                AttachmentPlace(chat, null, null, null),
                items,
                album,
                caption.ifBlank { null },
                Core.ulid().takeUnless { album },
            ) {}
        }
    }

    private fun spec(uri: Uri): FileSpec? {
        val resolver = context.contentResolver
        var name = "file"
        var size = -1L
        try {
            resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use {
                if (it.moveToFirst()) {
                    name = it.getString(0) ?: name
                    if (!it.isNull(1)) size = it.getLong(1)
                }
            }
            if (size < 0) {
                size = resolver.openFileDescriptor(uri, "r")?.use { it.statSize } ?: -1
            }
            if (size < 0) {
                size =
                    resolver.openInputStream(uri)?.use { input ->
                        val buffer = ByteArray(128 * 1024)
                        var count = 0L
                        while (true) {
                            val read = input.read(buffer)
                            if (read < 0) break
                            count = Math.addExact(count, read.toLong())
                        }
                        count
                    } ?: -1
            }
        } catch (_: Exception) {
            return null
        }
        if (size < 0) {
            return null
        }
        val picked = resolver.getType(uri) ?: "application/octet-stream"
        // An MP3 is music whatever the picker called it, and always goes as audio/mpeg.
        val mp3 = picked in MP3_TYPES || name.lowercase(Locale.ROOT).endsWith(".mp3")
        val kind = if (mp3) 4 else kindOf(picked)
        val tags =
            if (mp3) {
                try {
                    tags(uri)
                } catch (_: Exception) {
                    null
                }
            } else {
                null
            }
        val picture =
            try {
                when (kind) {
                    3 -> image(ImageDecoder.createSource(resolver, uri))
                    4 -> tags?.cover
                    5 -> video(uri)
                    else -> null
                }
            } catch (_: Exception) {
                null
            }
        return FileSpec(
            handle = handles.getAndIncrement(),
            kind = kind,
            name = name,
            mime = if (mp3) "audio/mpeg" else picked,
            size = size,
            width = picture?.first,
            height = picture?.second,
            thumbnail = picture?.third,
            title = tags?.title,
            artist = tags?.artist,
            duration = tags?.duration,
        )
    }

    private fun kindOf(mime: String) =
        when {
            mime.startsWith("image/") -> 3
            mime.startsWith("video/") -> 5
            mime == "application/pdf" || mime == "application/msword" ||
                mime.startsWith("application/vnd.openxmlformats-officedocument.") ||
                mime.startsWith("application/vnd.ms-") ||
                mime.startsWith("application/vnd.oasis.opendocument.") -> 6
            else -> 7
        }

    private class Tags(
        val title: String?,
        val artist: String?,
        val duration: Long?,
        val cover: Triple<Int, Int, Thumbnail>?,
    )

    /** An MP3's title, artist and length in milliseconds from its tags, and its cover small. */
    private fun tags(uri: Uri): Tags {
        val retriever = MediaMetadataRetriever()
        try {
            retriever.setDataSource(context, uri)
            val text = { key: Int -> retriever.extractMetadata(key)?.takeIf { it.isNotBlank() } }
            val cover =
                retriever.embeddedPicture?.let { bytes ->
                    try {
                        image(ImageDecoder.createSource(ByteBuffer.wrap(bytes)))
                    } catch (_: Exception) {
                        null
                    }
                }
            return Tags(
                title = text(MediaMetadataRetriever.METADATA_KEY_TITLE),
                artist = text(MediaMetadataRetriever.METADATA_KEY_ARTIST),
                duration = text(MediaMetadataRetriever.METADATA_KEY_DURATION)?.toLongOrNull(),
                cover = cover,
            )
        } finally {
            retriever.release()
        }
    }

    /** An image's size, and its pixels decoded small for the BlurHash. */
    private fun image(source: ImageDecoder.Source): Triple<Int, Int, Thumbnail> {
        var width = 0
        var height = 0
        val bitmap =
            ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
                width = info.size.width
                height = info.size.height
                val (small, smallHeight) = fit(width, height)
                decoder.setTargetSize(small, smallHeight)
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            }
        return Triple(width, height, thumbnailOf(bitmap))
    }

    /** A video's size as shown, and its first frame small for the BlurHash. */
    private fun video(uri: Uri): Triple<Int, Int, Thumbnail>? {
        val retriever = MediaMetadataRetriever()
        try {
            retriever.setDataSource(context, uri)
            val number = { key: Int -> retriever.extractMetadata(key)?.toIntOrNull() ?: 0 }
            val turned = number(MediaMetadataRetriever.METADATA_KEY_VIDEO_ROTATION) % 180 != 0
            val wide = number(MediaMetadataRetriever.METADATA_KEY_VIDEO_WIDTH)
            val high = number(MediaMetadataRetriever.METADATA_KEY_VIDEO_HEIGHT)
            val (width, height) = if (turned) high to wide else wide to high
            val frame = retriever.getFrameAtTime(0) ?: return null
            val (small, smallHeight) = fit(frame.width, frame.height)
            return Triple(width, height, thumbnailOf(Bitmap.createScaledBitmap(frame, small, smallHeight, true)))
        } finally {
            retriever.release()
        }
    }

    /** At most 32 pixels on the longer side, which is plenty for a BlurHash. */
    private fun fit(
        width: Int,
        height: Int,
    ): Pair<Int, Int> {
        if (width <= 0 || height <= 0) {
            return 32 to 32
        }
        val longer = maxOf(width, height)
        return maxOf(1, width * 32 / longer) to maxOf(1, height * 32 / longer)
    }

    /**
     * Talks to this server from now on, after checking it answers as a keryx server.
     * [Reach.NotAddress] is not a URL, [Reach.Unreachable] did not answer, and [Reach.NotKeryx]
     * answered as something else.
     */
    fun use(
        address: String,
        answer: (Reach) -> Unit,
    ) {
        look(address) { reach, _ ->
            if (reach == Reach.Answers) {
                thread.execute { start(address.trim().trimEnd('/')) }
            }
            answer(reach)
        }
    }

    /**
     * The same features check as [use], without starting a client. [Reach.NotKeryx] answered as
     * something else. [Reach.Unreachable] did not answer, so a later try can.
     */
    fun look(
        address: String,
        answer: (Reach, String?) -> Unit,
    ) {
        val base = address.trim().trimEnd('/')
        val scheme = base.substringBefore("://", "").lowercase()
        if (scheme != "http" && scheme != "https") {
            answer(Reach.NotAddress, null)
            return
        }
        val request =
            try {
                Request.Builder().url("$base/api/v1/public/features").build()
            } catch (_: IllegalArgumentException) {
                answer(Reach.NotAddress, null)
                return
            }
        http.newCall(request).enqueue(
            object : Callback {
                override fun onFailure(
                    call: Call,
                    e: IOException,
                ) = answer(Reach.Unreachable, null)

                override fun onResponse(
                    call: Call,
                    response: Response,
                ) {
                    response.use {
                        if (it.code == 429 || it.code >= 500) {
                            answer(Reach.Unreachable, null)
                            return
                        }
                        val body =
                            try {
                                if (it.isSuccessful) it.body?.string() else null
                            } catch (_: IOException) {
                                answer(Reach.Unreachable, null)
                                return
                            }
                        val features =
                            try {
                                val reply = body?.let { org.json.JSONObject(it) }
                                if (reply?.optBoolean("ok") == true) reply.optJSONObject("data") else null
                            } catch (_: org.json.JSONException) {
                                null
                            }
                        val valid = features != null && features.opt("registration") is Boolean && features.opt("captcha") is Boolean
                        val name = features?.optString("name")?.trim()?.ifEmpty { null }
                        answer(if (valid) Reach.Answers else Reach.NotKeryx, name.takeIf { valid })
                    }
                }
            },
        )
    }

    fun send(command: Command) = thread.execute { handle(command) }

    fun send(
        tag: Long,
        command: Command,
    ) = thread.execute { handle(command, tag) }

    internal fun requestPresence(account: String) =
        thread.execute {
            if (online) feed(Input.Run(Command.PresenceOf(account)))
        }

    /** The app came on screen or left it: core sends it now if connected, and on every connection. */
    fun inApp(on: Boolean) =
        thread.execute {
            inApp = on
            if (client >= 0) feed(Input.Run(Command.InApp(on)))
            if (on) continueExports()
        }

    internal fun openSaved(account: SavedAccount) = thread.execute { startStored(account) }

    /**
     * Stops for good once its screen is gone: the socket closes and the client is dropped. The
     * threads stay idle rather than shut down, since a late socket callback still hands them work,
     * which the new generation turns away.
     */
    fun close() =
        thread.execute {
            socket?.close(1000, null)
            socket = null
            timer?.cancel(false)
            closeArchive()
            scripts.reset()
            files.shutdown()
            preparing.shutdown()
            generation += 1
            if (client >= 0) {
                Core.drop(client)
                client = -1
            }
        }

    /** A call event as `Core.callNext` handed it over, fed back into core to be opened. */
    fun callEvent(json: String) =
        thread.execute {
            val event =
                try {
                    wire.parseToJsonElement(json).jsonObject
                } catch (_: IllegalArgumentException) {
                    return@execute
                }
            feed(Input.CallEvent(event))
        }

    private fun start(base: String) {
        if (storedAccount != null) return
        server = base
        release()
        feed(Input.Loaded(null, null, true, null))
    }

    /** Drops whatever device is in memory, with a new client in its place. What is kept stays. */
    private fun release(scope: SavedAccount? = null) {
        socket?.close(1000, null)
        socket = null
        online = false
        timer?.cancel(false)
        bound = null
        scripts.reset()
        storedAccount = scope
        fileStore = null
        login = null
        waitingForStore = null
        storageLoaded = false
        storageFault = null
        savedRules.value = emptySet()
        bootstrapToken = null
        accountError.value = null
        attachmentLocations.clear()
        downloadedJobs.clear()
        uploadProgress.clear()
        requestedDownloads.clear()
        writingExport = null
        attachmentVault = null
        keptAttachments = KeptAttachments()
        showAttachments()
        closeArchive()
        if (client >= 0) {
            Core.drop(client)
        }
        val identity =
            scope?.let {
                buildJsonObject {
                    put("hostname", it.hostname)
                    put("account", it.account)
                }.toString()
            }.orEmpty()
        client = Core.create(wire.encodeToString(Platform.serializer(), platform), identity)
        generation += 1
        feed(Input.Run(Command.InApp(inApp)))
    }

    private fun startStored(account: SavedAccount) {
        server = account.address
        release(account)
        bound = account.account
        fileStore =
            FileStore(
                context,
                File(context.filesDir, "attachments/${URLEncoder.encode(account.hostname, "UTF-8")}/${account.account}"),
            )
        boundAccount(account)
        if (account.cleanup) {
            finishInterruptedCleanup(account)
            return
        }
        try {
            val token = vault.get(account.address, account.account, "token")?.toString(Charsets.UTF_8)
            feed(Input.StartStorage(true, token))
        } catch (failure: Exception) {
            storageFailed(failure.storageError())
        }
    }

    /** A login found its account: hands core that account's snapshot, if this phone keeps one. */
    private fun open(account: String) {
        val base = server ?: return
        val request = login
        if (request != null && delegateLogin(base, account, request.command, request.tag)) {
            login = null
            return
        }
        login = null
        bound = account
        feed(Input.Opened(null, null))
    }

    private fun handle(
        command: Command,
        tag: Long? = null,
    ) {
        if (storedAccount?.cleanup == true) return
        when (command) {
            is Command.LogIn ->
                if (storedAccount == null) {
                    release()
                    login = LoginAttempt(command, tag)
                } else if (!storageLoaded) {
                    waitingForStore = LoginAttempt(command, tag)
                    storageFault?.let { show(Event.StorageFailed(it)) }
                    return
                }
            is Command.SignUp, is Command.Setup -> if (storedAccount == null) release()
            else -> Unit
        }
        when {
            client < 0 && tag != null -> show(Event.Answered(tag, code = "offline"))
            storedAccount != null && durable(command) -> {
                val id = submissionId(command)
                if (tag != null) tags[id] = tag
                enqueue(id, command)
            }
            tag != null -> feed(Input.Tagged(tag, command))
            else -> feed(Input.Run(command))
        }
    }

    private fun durable(command: Command): Boolean =
        when (command) {
            is Command.SendText, is Command.SendAttachments, is Command.SendSticker,
            is Command.SendReaction, is Command.Edit, is Command.EditAnswer, is Command.Delete, is Command.SendAnswer,
            is Command.DeclineSuggestion, is Command.AcceptSuggestion, is Command.Seen, is Command.Draft,
            is Command.ChatPhoto, is Command.AddMembers, is Command.RemoveMembers, is Command.LetIn, is Command.SetRole,
            is Command.Leave, is Command.RemoveChat, is Command.AskToJoin, is Command.CancelAsk, is Command.DeclineAsk,
            is Command.AnswerInvite, is Command.CreateTopic, is Command.Topics, is Command.ChatProfile, is Command.TopicProfile,
            is Command.TopicPhoto, is Command.TopicOptions, is Command.TopicRole, is Command.SetOptions,
            is Command.Findable, is Command.StartChat, is Command.CreateChat, is Command.SaveProfile, is Command.RemovePhoto,
            is Command.SetNames,
            is Command.Kv, is Command.Folders, is Command.UpdateAgent, is Command.AgentProfile, is Command.AgentPhoto,
            is Command.RevokeAgentToken, is Command.DisableAgent,
            -> true
            is Command.Terminate -> command.device != storedAccount?.device
            else -> false
        }

    private fun feed(input: Input) {
        if (client < 0) {
            return
        }
        outputs(Core.step(client, wire.encodeToString(Input.serializer(), input), System.currentTimeMillis()))
    }

    /** Feeds `chunk_read` or `fetched`, with their bytes beside the JSON. */
    private fun feedBytes(
        input: JsonObject,
        bytes: ByteArray,
    ) {
        if (client < 0) {
            return
        }
        outputs(Core.stepBytes(client, input.toString(), bytes, System.currentTimeMillis()))
    }

    private fun outputs(text: String) {
        val decoded =
            try {
                wire.decodeFromString(kotlinx.serialization.builtins.ListSerializer(Output.serializer()), text)
            } catch (_: IllegalArgumentException) {
                storageFailed(StorageError.Corrupt)
                return
            }
        for (output in decoded) {
            run(output)
        }
    }

    /** Feeds what a callback on another thread learned, unless the client it was for is gone. */
    private fun later(
        meant: Int,
        input: () -> Input,
    ) = thread.execute {
        if (meant == generation) {
            feed(input())
        }
    }

    /** Feeds bytes a callback on another thread fetched, unless the client is gone. */
    private fun laterBytes(
        meant: Int,
        input: JsonObject,
        bytes: ByteArray,
    ) = thread.execute {
        if (meant == generation) {
            feedBytes(input, bytes)
        }
    }

    private fun putChunk(
        base: String,
        asked: Output.PutChunk,
    ) {
        val meant = generation
        val bytes = Core.chunk(client, asked.chunk) ?: ByteArray(0)
        val builder =
            Request
                .Builder()
                .url(base + asked.path)
                .method(asked.method, bytes.toRequestBody("application/octet-stream".toMediaType()))
        asked.bearer?.let { builder.header("Authorization", "Bearer $it") }
        http.newCall(builder.build()).enqueue(
            object : Callback {
                override fun onFailure(
                    call: Call,
                    e: IOException,
                ) = later(meant) { Input.Reply(asked.id, 0, "") }

                override fun onResponse(
                    call: Call,
                    response: Response,
                ) {
                    val body =
                        try {
                            response.use { it.body?.string() ?: "" }
                        } catch (_: IOException) {
                            return later(meant) { Input.Reply(asked.id, 0, "") }
                        }
                    later(meant) { Input.Reply(asked.id, response.code, body) }
                }
            },
        )
    }

    private fun getChunk(
        base: String,
        asked: Output.GetChunk,
    ) {
        val meant = generation
        val fetched = { status: Int ->
            buildJsonObject {
                put("type", "fetched")
                put("id", asked.id)
                put("status", status)
            }
        }
        val builder = Request.Builder().url(base + asked.path)
        asked.bearer?.let { builder.header("Authorization", "Bearer $it") }
        http.newCall(builder.build()).enqueue(
            object : Callback {
                override fun onFailure(
                    call: Call,
                    e: IOException,
                ) = laterBytes(meant, fetched(0), ByteArray(0))

                override fun onResponse(
                    call: Call,
                    response: Response,
                ) {
                    val bytes =
                        try {
                            response.use { it.body?.bytes() ?: ByteArray(0) }
                        } catch (_: IOException) {
                            return laterBytes(meant, fetched(0), ByteArray(0))
                        }
                    laterBytes(meant, fetched(response.code), bytes)
                }
            },
        )
    }

    private fun run(output: Output) {
        val base = server ?: return
        when (output) {
            is Output.StoreEvents -> {
                val meant = generation
                thread.execute {
                    if (meant == generation) storeEvents(output)
                }
            }
            is Output.StoreFiles -> storeFiles(output)
            is Output.Send -> socket?.send(output.text)
            is Output.Request -> request(base, output)
            is Output.Connect -> connect(base, output.bearer)
            is Output.Disconnect -> {
                val closing = socket
                socket = null
                closing?.close(1000, null)
            }
            is Output.Save -> {
                val account = bound
                try {
                    if (account == null) {
                        throw IOException("no account")
                    }
                    keptEvents(base, account).saveSnapshot(output.slot, output.bytes)
                    val signed = finishingSignIn
                    if (signed?.device != null && storedAccount == null) {
                        val saved = SavedAccount(base, signed.account, signed.username, signed.device)
                        bootstrapToken?.let { vault.put(base, account, "token", it.toByteArray()) }
                        vault.remember(saved)
                        val meant = generation
                        thread.execute { if (meant == generation) startStored(saved) }
                    }
                    feed(Input.Saved(output.id))
                } catch (failure: Exception) {
                    storageFailed(failure.storageError())
                    feed(Input.SaveFailed(output.id))
                }
            }
            is Output.Wipe -> {
                bound?.let { account ->
                    val result = keptEvents(base, account).run(EventStoreRequest.Clear)
                    if (result is EventStoreResult.Failed) storageFailed(result.error)
                }
            }
            is Output.Open -> open(output.account)
            is Output.WakeAt -> {
                timer?.cancel(false)
                val meant = generation
                timer =
                    thread.schedule(
                        { if (meant == generation) feed(Input.Timer) },
                        maxOf(0, output.at - System.currentTimeMillis()),
                        TimeUnit.MILLISECONDS,
                    )
            }
            is Output.JoinCall, is Output.LeaveCall -> calls(output)
            is Output.ReadChunk ->
                feedBytes(
                    buildJsonObject {
                        put("type", "chunk_read")
                        put("handle", output.handle)
                        put("n", output.n)
                    },
                    ByteArray(0),
                )
            is Output.PutChunk -> putChunk(base, output)
            is Output.GetChunk -> getChunk(base, output)
            is Output.WriteChunk -> {
                Core.chunk(client, output.chunk)
                feed(Input.ChunkWritten(output.handle, output.n, false))
            }
            is Output.SaveTransfer -> feed(Input.TransferSaved(output.id, output.upload, false))
            is Output.SaveRows -> saveRows(output)
            is Output.ReadRows -> readRows(output)
            is Output.ScanRows -> scanRows(output)
            is Output.Show -> {
                val showing = publishedRow(rememberedCall(output.event))
                ownProfile(showing)
                when (val event = showing) {
                    is Event.SignedIn -> {
                        bound = event.account
                        if (storedAccount == null && event.device != null) {
                            finishingSignIn = event
                            return
                        }
                        storedAccount?.let { saved ->
                            if (saved.username != event.username) {
                                val renamed = saved.copy(username = event.username)
                                try {
                                    vault.remember(renamed)
                                    storedAccount = renamed
                                    boundAccount(renamed)
                                } catch (failure: Exception) {
                                    storageFailed(failure.storageError())
                                }
                            }
                        }
                    }
                    is Event.Chats -> {
                        archive?.seen(event.chat_list)
                        reportUnread()
                    }
                    is Event.ChatPreviews -> {
                        archive?.seen(event.chat_list)
                        reportUnread()
                    }
                    is Event.OwnDevices -> {
                        archive?.devices(event.device_list)
                        reportUnread()
                    }
                    // Mentions are inside the encryption, so the archive learns of one as core opens it.
                    is Event.Message ->
                        if (account != null && account in event.message.mentions) {
                            try {
                                archive?.mentioned(event.message.chat, event.message.seq)
                            } catch (_: android.database.SQLException) {
                                Unit
                            }
                            reportUnread()
                        }
                    is Event.Topics -> {
                        try {
                            archive?.topicsOn(event.chat, event.on)
                        } catch (_: android.database.SQLException) {
                            Unit
                        }
                        reportUnread()
                    }
                    is Event.TopicPhoto -> {
                        photosAsked.remove(event.photo)
                        val opened =
                            try {
                                java.util.Base64.getDecoder().decode(event.bytes)
                            } catch (_: IllegalArgumentException) {
                                return
                            }
                        if (!keep(photoFile(event.photo), opened)) return
                    }
                    is Event.ChatPhoto -> {
                        photosAsked.remove(event.photo)
                        val opened =
                            try {
                                java.util.Base64.getDecoder().decode(event.bytes)
                            } catch (_: IllegalArgumentException) {
                                return
                            }
                        if (!keep(photoFile(event.photo), opened)) return
                    }
                    is Event.Token ->
                        bound?.let { account ->
                            val token = event.token
                            try {
                                if (token == null) {
                                    bootstrapToken = null
                                } else if (storedAccount == null) {
                                    bootstrapToken = token
                                } else {
                                    vault.put(base, account, "token", token.toByteArray())
                                }
                            } catch (failure: Exception) {
                                storageFailed(failure.storageError())
                            }
                        }
                    Event.Online -> online = true
                    Event.Offline -> online = false
                    is Event.NeedLogin -> {
                        online = false
                        if (storedAccount?.cleanup == false) {
                            try {
                                bound?.let { vault.remove(base, it, "token") }
                            } catch (failure: Exception) {
                                storageFailed(failure.storageError())
                            }
                        }
                    }
                    Event.LoggedOut -> {
                        online = false
                        rememberDeviceEnd()
                    }
                    is Event.Outbox -> publish(event)
                    is Event.StorageFailed -> {
                        storageFault = event.error
                        accountError.value = event.error
                    }
                    is Event.StickerImage -> if (!keepSticker(event)) return
                    is Event.Photo -> {
                        photosAsked.remove(event.photo)
                        val opened =
                            try {
                                java.util.Base64.getDecoder().decode(event.bytes)
                            } catch (_: IllegalArgumentException) {
                                return
                            }
                        if (!keep(photoFile(event.photo), opened)) return
                    }
                    is Event.StickerMissing -> stickersAsked.remove(event.sticker)
                    else -> Unit
                }
                attachmentEvent(showing)
                // Apply the archive event first so a card status can update its original preview.
                show(showing)
                scripts.event(showing)
            }
        }
    }

    private fun storageFailed(error: StorageError) {
        storageFault = error
        accountError.value = error
        show(Event.StorageFailed(error))
    }

    private fun publishedRow(event: Event): Event {
        if (event !is Event.Outbox || event.chat == null || event.status.state != "succeeded") return event
        val seq = event.status.seq ?: return event
        return try {
            event.copy(stored = archive?.message(event.chat, seq))
        } catch (failure: Exception) {
            storageFailed(failure.storageError())
            event
        }
    }

    private fun rememberDeviceEnd() {
        val account = storedAccount?.copy(cleanup = true) ?: return
        storedAccount = account
        downloadedJobs.clear()
        try {
            vault.remember(account)
            boundAccount(account)
        } catch (failure: Exception) {
            storageFailed(failure.storageError())
        }
    }

    private fun finishInterruptedCleanup(account: SavedAccount) {
        if (cleanupRunning) return
        val store = fileStore ?: return
        cleanupRunning = true
        val meant = generation
        files.execute {
            val result = store.run(FileStoreRequest.Clear, null)
            thread.execute finish@{
                if (meant != generation) return@finish
                cleanupRunning = false
                if (result is FileStoreResult.Failed) {
                    storageFailed(result.error)
                    return@finish
                }
                try {
                    closeArchive()
                    for (name in listOf("archive.db-journal", "archive.db-wal", "archive.db-shm", "archive.db")) {
                        vault.remove(account.address, account.account, name)
                    }
                    eraseAccountRecord(account)
                    clearedAccount(account)
                } catch (failure: Exception) {
                    storageFailed(failure.storageError())
                }
            }
        }
    }

    private fun eraseAccountRecord(account: SavedAccount) {
        // The cleanup marker is in account, which stays until all the other data is gone.
        for (name in listOf("token", "kv", "attachment-state", "account")) {
            vault.remove(account.address, account.account, name)
        }
    }

    private fun keptEvents(
        base: String,
        account: String,
    ): EventStore {
        eventStore?.let { return it }
        val dir = vault.accountDir(base, account)
        ensureStoreDirectory(dir)
        val database = File(dir, "archive.db")
        val canOpen = !database.exists() || (database.canRead() && database.canWrite())
        if (!dir.canRead() || !dir.canWrite() || !dir.canExecute() || !canOpen) {
            throw StoreFailure(StorageError.PermissionDenied)
        }
        val opened = Archive.open(database)
        val store =
            try {
                EventStore(opened, vault)
            } catch (failure: Exception) {
                opened.close()
                throw failure
            }
        archive = opened
        eventStore = store
        return store
    }

    private fun storeEvents(output: Output.StoreEvents) {
        val scope = storedAccount ?: return
        val result =
            try {
                val stored = keptEvents(scope.address, scope.account).run(output.request)
                if (stored is EventStoreResult.Cleared) eraseAccountRecord(scope)
                stored
            } catch (failure: Exception) {
                EventStoreResult.Failed(failure.storageError())
            }
        if (result is EventStoreResult.Loaded || result is EventStoreResult.Committed || result is EventStoreResult.Cleared) {
            storageFault = null
            accountError.value = null
        }
        if (result is EventStoreResult.Committed && output.request is EventStoreRequest.Commit) {
            output.request.transaction.archive?.let { archived(it.call_list) }
            savedRules.value += output.request.transaction.rules_seen
        }
        if (result is EventStoreResult.Loaded) {
            savedRules.value = result.rules_seen.toSet()
        }
        if (result is EventStoreResult.Cleared) {
            savedRules.value = emptySet()
            pendingUpdates.value = emptyMap()
            unsaved.clear()
            failedSubmissions.clear()
            unsavedPhotos.clear()
            keptAttachments = KeptAttachments()
            attachmentVault = null
            attachmentLocations.clear()
            downloadedJobs.clear()
            uploadProgress.clear()
            requestedDownloads.clear()
            showAttachments()
        }
        feed(Input.StoredEvent(output.id, result))
        if (result is EventStoreResult.Loaded && storageFault == null) {
            storageLoaded = true
            scripts.load()
            loadAttachments(scope.address, scope.account)
            feed(Input.Run(Command.InApp(inApp)))
            waitingForStore?.let { attempt ->
                waitingForStore = null
                handle(attempt.command, attempt.tag)
            }
            finishingSignIn?.let {
                finishingSignIn = null
                ownProfile(it)
                show(it)
            }
        }
        if (result is EventStoreResult.Cleared) clearedAccount(scope)
    }

    private fun storeFiles(output: Output.StoreFiles) {
        val meant = generation
        val store = fileStore ?: return
        val request = output.request
        val bytes = (request as? FileStoreRequest.Write)?.let { Core.chunk(client, it.chunk) }
        files.execute {
            if (request is FileStoreRequest.Read) {
                try {
                    val read = store.read(request)
                    laterBytes(
                        meant,
                        buildJsonObject {
                            put("type", "file_store_read")
                            put("id", output.id)
                        },
                        read,
                    )
                } catch (failure: Exception) {
                    later(meant) { Input.StoredFile(output.id, FileStoreResult.Failed(failure.storageError())) }
                }
            } else {
                val result = store.run(request, bytes)
                later(meant) { Input.StoredFile(output.id, result) }
            }
        }
    }

    private fun closeArchive() {
        openCallDetail = null
        archive?.close()
        archive = null
        eventStore = null
        unread(Unread())
    }

    private fun reportUnread() {
        val counts =
            try {
                archive?.unread() ?: Unread()
            } catch (_: android.database.SQLException) {
                Unread()
            }
        unread(counts)
    }

    private fun saveRows(asked: Output.SaveRows) {
        val kept = archive
        if (kept == null) {
            feed(Input.RowsSaveFailed(asked.id))
            return
        }
        try {
            kept.save(asked.message_list, asked.call_list, asked.chat_event_list)
        } catch (_: android.database.SQLException) {
            feed(Input.RowsSaveFailed(asked.id))
            return
        }
        archived(asked.call_list)
        feed(Input.RowsSaved(asked.id))
    }

    private fun archived(calls: List<CallRow>) {
        reportUnread()
        for ((chat, seq) in calls.filter {
            it.kind == 2 || it.kind == 4 || it.kind == 8 || it.kind == 10
        }.map { it.chat to it.call_seq }.distinct()) {
            val status = storedCall(chat, seq) ?: continue
            callEnded(chat, seq, status)
        }
        openCallDetail?.let { (chat, seq) ->
            if (calls.any { it.chat == chat && it.call_seq == seq }) openCallArchive(chat, seq)
        }
    }

    /** A call opened before its end was noticed keeps the end this archive already has. */
    private fun rememberedCall(event: Event): Event {
        if (event is Event.Message && event.message.content_kind == CONTENT_CALL) {
            val status = storedCall(event.message.chat, event.message.seq) ?: return event
            return event.copy(
                message =
                    event.message.copy(
                        call_outcome = status.outcome,
                        callDeclined = status.declined,
                        callDurationMillis = status.durationMillis,
                        callRecordingMillis = status.recordedMillis,
                    ),
            )
        }
        if (event is Event.CallEvent && event.event.kind == 4 && event.event.outcome == null) {
            val status = storedCall(event.event.chat, event.event.call_seq) ?: return event
            return event.copy(event = event.event.copy(outcome = status.outcome))
        }
        return event
    }

    private fun storedCall(
        chat: String,
        seq: Long,
    ): CallArchiveStatus? =
        try {
            archive?.callStatus(chat, seq)
        } catch (_: android.database.SQLException) {
            null
        }

    private fun readRows(asked: Output.ReadRows) {
        val read =
            try {
                archive?.read(asked.chat, asked.before_seq, asked.limit)
            } catch (_: android.database.SQLException) {
                null
            }
        val (messages, calls, events) = read ?: Triple(emptyList(), emptyList(), emptyList())
        feed(Input.RowsRead(asked.id, messages, calls, events))
    }

    private fun scanRows(asked: Output.ScanRows) {
        val read =
            try {
                archive?.let { it.scan(asked.before, asked.limit) to it.count() }
            } catch (_: android.database.SQLException) {
                null
            }
        val (messages, total) = read ?: (emptyList<MessageFrame>() to 0L)
        feed(Input.RowsScanned(asked.id, messages, total))
    }

    private fun request(
        base: String,
        asked: Output.Request,
    ) {
        val meant = generation
        // OkHttp refuses a POST or PUT with no body, which core sends where there is nothing to say.
        val body = asked.body ?: if (asked.method == "GET" || asked.method == "DELETE") null else ""
        val built =
            try {
                val builder =
                    Request
                        .Builder()
                        .url(base + asked.path)
                        .method(asked.method, body?.toRequestBody("application/json".toMediaType()))
                asked.bearer?.let { builder.header("Authorization", "Bearer $it") }
                builder.build()
            } catch (_: IllegalArgumentException) {
                return later(meant) { Input.Reply(asked.id, 0, "") }
            }
        http.newCall(built).enqueue(
            object : Callback {
                override fun onFailure(
                    call: Call,
                    e: IOException,
                ) = later(meant) { Input.Reply(asked.id, 0, "") }

                override fun onResponse(
                    call: Call,
                    response: Response,
                ) {
                    val body =
                        try {
                            response.use { it.body?.string() ?: "" }
                        } catch (_: IOException) {
                            return later(meant) { Input.Reply(asked.id, 0, "") }
                        }
                    later(meant) { Input.Reply(asked.id, response.code, body) }
                }
            },
        )
    }

    private fun connect(
        base: String,
        bearer: String?,
    ) {
        socket?.close(1000, null)
        online = false
        val meant = generation
        trying()
        val url = base.replaceFirst("http", "ws") + "/api/v1/ws"
        val builder = Request.Builder().url(url).header("Sec-WebSocket-Protocol", "keryx.v1")
        bearer?.let { builder.header("Authorization", "Bearer $it") }
        socket =
            http.newWebSocket(
                builder.build(),
                object : WebSocketListener() {
                    fun mine(webSocket: WebSocket) = meant == generation && socket === webSocket

                    override fun onOpen(
                        webSocket: WebSocket,
                        response: Response,
                    ) = thread.execute { if (mine(webSocket)) feed(Input.Connected) }

                    override fun onMessage(
                        webSocket: WebSocket,
                        text: String,
                    ) = thread.execute { if (mine(webSocket)) feed(Input.Frame(text)) }

                    override fun onClosing(
                        webSocket: WebSocket,
                        code: Int,
                        reason: String,
                    ) {
                        webSocket.close(code, null)
                        thread.execute {
                            if (mine(webSocket)) {
                                socket = null
                                online = false
                                feed(Input.Closed(code, reason))
                            }
                        }
                    }

                    override fun onFailure(
                        webSocket: WebSocket,
                        t: Throwable,
                        response: Response?,
                    ) = thread.execute {
                        if (mine(webSocket)) {
                            socket = null
                            online = false
                            feed(Input.ConnectFailed(response?.code))
                        }
                    }
                },
            )
    }
}
