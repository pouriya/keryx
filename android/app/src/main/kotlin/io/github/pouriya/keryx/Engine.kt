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
import android.os.ParcelFileDescriptor
import android.provider.OpenableColumns
import android.widget.Toast
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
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
import java.io.RandomAccessFile
import java.net.URLEncoder
import java.nio.ByteBuffer
import java.nio.channels.FileChannel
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
private data class AttachmentBatch(
    val place: AttachmentPlace,
    val messages: List<List<FileSpec>>,
    val caption: String?,
    val after: Long,
    val checkpoint: String? = null,
    val files: List<String> = emptyList(),
    val failed: String? = null,
) {
    val current get() = messages.first()
    val handle get() = current.first().handle
}

@Serializable
private data class AttachmentDownload(
    val handle: Long,
    val file: FileInfo,
    val done: Long = 0,
    val checkpoint: String? = null,
    val failed: Boolean = false,
)

@Serializable
private data class AttachmentExport(
    val id: Long,
    val gallery: Boolean,
    val files: List<FileInfo>,
    val done: Int = 0,
    val uri: String? = null,
    val failed: Boolean = false,
)

@Serializable
private data class KeptAttachments(
    val batches: List<AttachmentBatch> = emptyList(),
    val downloads: List<AttachmentDownload> = emptyList(),
    val exports: List<AttachmentExport> = emptyList(),
)

/** The JNI glue in android/ffi. */
object Core {
    init {
        System.loadLibrary("keryx_ffi")
    }

    @JvmStatic external fun create(platform: String): Long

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

class Engine(
    private val context: Context,
    private val vault: Vault,
    private val platform: Platform,
    private val show: (Event) -> Unit,
    private val calls: (Output) -> Unit,
    private val unread: (Unread) -> Unit,
    private val callEnded: (String, Long, CallArchiveStatus) -> Unit,
    private val trying: () -> Unit,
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
    private var timer: ScheduledFuture<*>? = null

    /** Files are read and their thumbnails made here, off the engine's thread. */
    private val preparing = Executors.newSingleThreadExecutor()
    private val handles = AtomicLong(1)

    /** Files going up, by handle: picked, then opened at their first chunk. */
    private val picked = HashMap<Long, Uri>()
    private val reading = HashMap<Long, Pair<ParcelFileDescriptor, FileChannel>>()

    /** Files coming down, by handle, into the app's cache. */
    private val downloads = ConcurrentHashMap<Long, File>()

    private val staged = HashMap<Long, File>()
    private var keptAttachments = KeptAttachments()
    private var attachmentVault: Pair<String, String>? = null
    private var attachmentSynced = false
    private var activeBatch: Long? = null
    private var activeLocal: Long? = null
    private var beforeMatch: Long? = null
    private val sendingProgress = HashMap<Long, Pair<Long, Long>>()
    private val activeDownloads = HashSet<Long>()
    private var writingExport: Long? = null
    private val attachmentState = MutableStateFlow(AttachmentTransfers())
    internal val attachmentTransfers = attachmentState.asStateFlow()

    /** Where a download is written, once asked for. */
    fun downloadedFile(handle: Long): File? = downloads[handle]

    internal fun readyAttachment(file: FileInfo): File? {
        val base = server ?: return null
        val owner = bound ?: return null
        return attachmentTarget(base, owner, file).takeIf { it.isFile && it.length() == file.size }
    }

    private fun attachmentTarget(
        base: String,
        owner: String,
        file: FileInfo,
    ): File = attachmentTarget(base, owner, file.id, file.name)

    private fun attachmentTarget(
        base: String,
        owner: String,
        id: String,
        filename: String,
    ): File {
        val name = filename.replace('/', '_').replace('\\', '_').replace('\u0000', '_').trimStart('.').ifBlank { "file" }
        val parent = File(context.cacheDir, "files/${URLEncoder.encode(base, "UTF-8")}/$owner/$id")
        return File(File(parent, "ready"), name)
    }

    private fun makeAttachmentReady(
        source: File,
        target: File,
        size: Long,
    ): Boolean {
        if (target.isFile && target.length() == size) return true
        if (!source.isFile || source.length() != size) return false
        val folder = target.parentFile ?: return false
        return (folder.isDirectory || folder.mkdirs()) && source.renameTo(target)
    }

    private fun attachmentPart(job: AttachmentDownload): File {
        val (base, owner) = checkNotNull(attachmentVault)
        return File(attachmentTarget(base, owner, job.file).parentFile?.parentFile, "part")
    }

    private fun stageFile(
        base: String,
        owner: String,
        handle: Long,
    ): File = File(File(vault.accountDir(base, owner), "attachments"), handle.toString())

    internal suspend fun stageAttachments(uris: List<Uri>): List<StagedAttachment> {
        val base = server ?: return emptyList()
        val owner = bound ?: return emptyList()
        val picked = mutableListOf<StagedAttachment>()
        try {
            return withContext(Dispatchers.IO) {
                for (uri in uris) {
                    ensureActive()
                    val handle = ThreadLocalRandom.current().nextLong(1, Long.MAX_VALUE)
                    val path = stageFile(base, owner, handle)
                    var name = uri.lastPathSegment.orEmpty().substringAfterLast('/').ifBlank { "file" }
                    val item =
                        runCatching {
                            val resolver = context.contentResolver
                            resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
                                if (it.moveToFirst()) name = it.getString(0) ?: name
                            }
                            path.parentFile?.mkdirs()
                            resolver.openInputStream(uri)?.use { input ->
                                path.outputStream().use { output ->
                                    input.copyTo(output)
                                    output.fd.sync()
                                }
                            } ?: throw IOException("no source")
                            val spec = spec(uri, path, name)?.copy(handle = handle) ?: throw IOException("no spec")
                            StagedAttachment(name, spec, path)
                        }.getOrElse {
                            path.delete()
                            StagedAttachment(name, null, null)
                        }
                    picked.add(item)
                }
                picked
            }
        } catch (error: CancellationException) {
            picked.forEach { it.path?.delete() }
            throw error
        }
    }

    internal fun sendAttachments(
        place: AttachmentPlace,
        items: List<StagedAttachment>,
        album: Boolean,
        caption: String?,
    ) = thread.execute {
        val specs = items.mapNotNull { it.spec }
        val scope = attachmentVault
        if (scope == null || specs.isEmpty() || specs.size != items.size ||
            items.any {
                it.path != stageFile(scope.first, scope.second, checkNotNull(it.spec).handle)
            }
        ) {
            items.forEach { it.path?.delete() }
            show(Event.Error("save_failed", "Could not keep the attachments"))
            return@execute
        }
        val messages = if (album) listOf(specs) else specs.map(::listOf)
        val after = archive?.latestSeq(place.chat) ?: 0
        val batch = AttachmentBatch(place, messages, caption, after)
        if (keepAttachments(keptAttachments.copy(batches = keptAttachments.batches + batch))) {
            continueAttachments()
        } else {
            items.forEach { it.path?.delete() }
            show(Event.Error("save_failed", "Could not keep the attachments"))
        }
    }

    internal fun sendVoiceAttachment(
        place: AttachmentPlace,
        note: VoiceNote,
    ) = thread.execute {
        val scope = attachmentVault
        if (scope == null) {
            note.path.delete()
            return@execute
        }
        val handle = ThreadLocalRandom.current().nextLong(1, Long.MAX_VALUE)
        val path = stageFile(scope.first, scope.second, handle)
        val saved =
            runCatching {
                path.parentFile?.mkdirs()
                RandomAccessFile(note.path, "rw").use { it.fd.sync() }
                note.path.renameTo(path)
            }.getOrDefault(false)
        if (saved) {
            val spec = FileSpec(handle, 1, "voice.ogg", "audio/ogg", path.length(), duration = note.duration, waveform = note.waveform)
            sendAttachments(place, listOf(StagedAttachment(spec.name, spec, path)), false, null)
        } else {
            note.path.delete()
            show(Event.Error("save_failed", "Could not keep the voice note"))
        }
    }

    internal fun resolveAttachment(
        handle: Long,
        retry: Boolean,
    ) = thread.execute {
        val batch = keptAttachments.batches.firstOrNull() ?: return@execute
        if (batch.handle != handle || batch.failed == null) return@execute
        if (retry) {
            if (batch.place.reply?.local != null) return@execute
            if (keepAttachments(keptAttachments.copy(batches = listOf(batch.copy(failed = null)) + keptAttachments.batches.drop(1)))) {
                continueAttachments()
            }
        } else {
            finishAttachment(batch, sent = false)
        }
    }

    internal fun fetchAttachment(file: FileInfo) = thread.execute { requestAttachment(file) }

    private fun requestAttachment(file: FileInfo) {
        if (readyAttachment(file) != null || attachmentVault == null) return
        val previous = keptAttachments.downloads.firstOrNull { it.file.id == file.id }
        if (previous?.handle in activeDownloads) return
        val job = previous?.copy(failed = false) ?: AttachmentDownload(ThreadLocalRandom.current().nextLong(1, Long.MAX_VALUE), file)
        if (keepAttachments(keptAttachments.copy(downloads = keptAttachments.downloads.filterNot { it.file.id == file.id } + job))) {
            if (job.checkpoint == null) {
                activeDownloads.add(job.handle)
                handle(Command.DownloadRetained(file, job.handle))
            } else if (attachmentSynced) {
                resumeDownload(job)
            }
        }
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
                ?: AttachmentExport(ThreadLocalRandom.current().nextLong(1, Long.MAX_VALUE), gallery, files)
        if (!saveExport(job)) {
            exportToast(R.string.attachment_export_failed)
            return@execute
        }
        files.drop(job.done).filter { file ->
            keptAttachments.downloads.any { it.file.id == file.id && it.failed }
        }.forEach(::requestAttachment)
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
                val download = keptAttachments.downloads.firstOrNull { it.file.id == file.id }
                if (download == null && attachmentSynced) requestAttachment(file)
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
                    if (written && runCatching { finishAttachmentExport(context, uri) }.isSuccess) {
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
        attachmentState.value =
            AttachmentTransfers(
                uploads =
                    keptAttachments.batches.flatMap { batch ->
                        batch.messages.mapIndexed { index, files ->
                            val progress =
                                files.map { spec ->
                                    sendingProgress[spec.handle] ?: (0L to ((spec.size - 1).coerceAtLeast(0) / ATTACHMENT_CHUNK + 1))
                                }
                            UploadAttachment(
                                batch.place,
                                files.first().handle,
                                files.joinToString { it.name },
                                files.first().kind,
                                progress.sumOf { it.first },
                                progress.sumOf { it.second },
                                activeBatch == batch.handle && index == 0,
                                batch.failed.takeIf { index == 0 },
                                files.first().duration,
                                files.first().waveform,
                            )
                        }
                    },
                downloads = keptAttachments.downloads.associate { it.file.id to DownloadAttachment(it.done, it.file.chunks, it.failed) },
                exports =
                    keptAttachments.exports.map { export ->
                        val remaining = export.files.drop(export.done)
                        val progress =
                            remaining.sumOf { file ->
                                val download = keptAttachments.downloads.firstOrNull { it.file.id == file.id }
                                when {
                                    readyAttachment(file) != null -> 100
                                    download != null -> (download.done * 100 / file.chunks.coerceAtLeast(1)).coerceIn(0, 100).toInt()
                                    else -> 0
                                }
                            }
                        val failed =
                            export.failed ||
                                remaining.any { file ->
                                    keptAttachments.downloads.any { it.file.id == file.id && it.failed }
                                }
                        val percent = (export.done * 100 + progress) / export.files.size
                        AttachmentExportProgress(export.gallery, export.files.map(FileInfo::id), percent, failed)
                    },
            )
    }

    private fun loadAttachments(
        base: String,
        owner: String,
    ) {
        if (attachmentVault == (base to owner)) return
        attachmentVault = base to owner
        keptAttachments = runCatching {
            vault.get(base, owner, "attachment-state")?.let { wire.decodeFromString<KeptAttachments>(it.toString(Charsets.UTF_8)) }
        }.getOrNull() ?: KeptAttachments()
        // A local message ID belongs only to the previous engine's in-memory queue.
        keptAttachments =
            keptAttachments.copy(
                batches =
                    keptAttachments.batches.map { batch ->
                        if (batch.place.reply?.local != null) batch.copy(failed = "missing_target") else batch
                    },
            )
        showAttachments()
        continueExports()
    }

    private fun continueAttachments() {
        if (!attachmentSynced || activeBatch != null) return
        val batch = keptAttachments.batches.firstOrNull() ?: return
        if (batch.failed != null || batch.place.reply?.local != null) return
        activeBatch = batch.handle
        beforeMatch = Long.MAX_VALUE
        if (batch.checkpoint != null && batch.files.size == batch.current.size) {
            matchAttachment(batch)
        } else {
            runAttachment(batch)
        }
    }

    private fun matchAttachment(batch: AttachmentBatch) {
        val before = beforeMatch ?: return
        val rows = runCatching { archive?.attachmentCandidates(batch.place.chat, batch.after, before) }.getOrNull()
        if (rows == null) {
            failAttachment(batch, "archive_failed")
        } else if (rows.isEmpty()) {
            beforeMatch = null
            runAttachment(batch)
        } else {
            beforeMatch = rows.last().seq
            handle(Command.MatchFiles(batch.handle, batch.place.chat, batch.files, rows))
        }
    }

    private fun runAttachment(batch: AttachmentBatch) {
        val (base, owner) = attachmentVault ?: return
        for (spec in batch.current) {
            val path = stageFile(base, owner, spec.handle)
            if (!path.isFile || path.length() != spec.size) {
                failAttachment(batch, "read_failed")
                return
            }
            staged[spec.handle] = path
        }
        showAttachments()
        val place = batch.place
        val checkpoint = batch.checkpoint
        if (checkpoint == null) {
            handle(Command.SendFilesRetained(place.chat, batch.current, batch.caption, place.topic, place.thread, place.reply))
        } else {
            handle(Command.ResumeUpload(batch.handle, checkpoint))
        }
    }

    private fun finishAttachment(
        batch: AttachmentBatch,
        sent: Boolean,
    ) {
        val scope = attachmentVault
        if (sent && scope != null && batch.files.size == batch.current.size) {
            // The picker or recorder already gave us the original bytes. Publish them in the
            // same cache used by received files, now that their server IDs are confirmed.
            for ((spec, id) in batch.current.zip(batch.files)) {
                val staged = stageFile(scope.first, scope.second, spec.handle)
                val target = attachmentTarget(scope.first, scope.second, id, spec.name)
                makeAttachmentReady(staged, target, spec.size)
            }
        }
        val rest = batch.messages.drop(1)
        val next =
            if (rest.isEmpty()) {
                emptyList()
            } else {
                listOf(
                    batch.copy(messages = rest, caption = null, checkpoint = null, files = emptyList(), failed = null),
                )
            }
        if (!keepAttachments(keptAttachments.copy(batches = next + keptAttachments.batches.drop(1)))) {
            failAttachment(batch, "save_failed")
            return
        }
        for (spec in batch.current) {
            if (scope != null) stageFile(scope.first, scope.second, spec.handle).delete()
            staged.remove(spec.handle)
            sendingProgress.remove(spec.handle)
        }
        activeBatch = null
        activeLocal = null
        beforeMatch = null
        continueAttachments()
    }

    private fun failAttachment(
        batch: AttachmentBatch,
        code: String,
    ) {
        activeBatch = null
        activeLocal = null
        beforeMatch = null
        val failed = batch.copy(failed = code)
        val next = keptAttachments.copy(batches = listOf(failed) + keptAttachments.batches.drop(1))
        if (!keepAttachments(next)) {
            keptAttachments = next
            showAttachments()
        }
    }

    private fun resumeDownload(job: AttachmentDownload) {
        val checkpoint = job.checkpoint ?: return
        if (readyAttachment(job.file) != null || job.done == job.file.chunks && attachmentPart(job).length() == job.file.size) {
            finishDownload(job)
            return
        }
        val size = minOf(job.file.size, job.done * ATTACHMENT_CHUNK)
        val kept = job.takeIf { size == 0L || attachmentPart(it).length() >= size } ?: job.copy(done = 0)
        if (kept != job &&
            !keepAttachments(
                keptAttachments.copy(
                    downloads =
                        keptAttachments.downloads.map {
                            if (it.handle == job.handle) kept else it
                        },
                ),
            )
        ) {
            return
        }
        if (activeDownloads.add(job.handle)) handle(Command.ResumeDownload(job.handle, checkpoint, kept.done))
    }

    private fun finishDownload(job: AttachmentDownload) {
        activeDownloads.remove(job.handle)
        val (base, owner) = attachmentVault ?: return
        val target = attachmentTarget(base, owner, job.file)
        val part = attachmentPart(job)
        val ready = makeAttachmentReady(part, target, job.file.size)
        val next =
            if (ready) {
                keptAttachments.downloads.filterNot { it.handle == job.handle }
            } else {
                keptAttachments.downloads.map {
                    if (it.handle == job.handle) it.copy(failed = true) else it
                }
            }
        keepAttachments(keptAttachments.copy(downloads = next))
        continueExports()
    }

    private fun attachmentEvent(event: Event) {
        val batch = keptAttachments.batches.firstOrNull()
        when (event) {
            Event.Offline -> attachmentSynced = false
            Event.ArchiveSynced -> {
                attachmentSynced = true
                for (job in keptAttachments.downloads) if (!job.failed && job.handle !in activeDownloads) resumeDownload(job)
                continueAttachments()
                continueExports()
            }
            is Event.FilesMatched -> {
                if (batch != null && activeBatch == event.handle) {
                    if (event.seq != null) finishAttachment(batch, sent = true) else matchAttachment(batch)
                }
            }
            is Event.Pending -> if (batch != null && activeBatch == batch.handle && batch.handle in event.handles) activeLocal = event.local
            is Event.Sent -> {
                if (batch != null && activeLocal == event.local) finishAttachment(batch, sent = true)
                resolveAttachmentReply(event.chat, event.local, event.seq)
            }
            is Event.Failed -> {
                if (batch != null && activeLocal == event.local) failAttachment(batch, event.code)
                resolveAttachmentReply(event.chat, event.local, null)
            }
            is Event.Progress ->
                if (batch != null && batch.current.any { it.handle == event.handle }) {
                    sendingProgress[event.handle] = event.done to event.total
                    showAttachments()
                }
            is Event.TransferFailed -> {
                if (batch != null && activeBatch == batch.handle && batch.current.any { it.handle == event.handle }) {
                    failAttachment(
                        batch,
                        event.code,
                    )
                }
                if (activeDownloads.remove(event.handle)) {
                    keepAttachments(
                        keptAttachments.copy(
                            downloads =
                                keptAttachments.downloads.map {
                                    if (it.handle == event.handle) it.copy(failed = true) else it
                                },
                        ),
                    )
                }
            }
            is Event.Downloaded -> keptAttachments.downloads.firstOrNull { it.handle == event.handle }?.let(::finishDownload)
            else -> Unit
        }
    }

    private fun resolveAttachmentReply(
        chat: String,
        local: Long,
        seq: Long?,
    ) {
        val batches =
            keptAttachments.batches.map { batch ->
                if (batch.place.chat != chat || batch.place.reply?.local != local || batch.failed != null) {
                    batch
                } else if (seq == null) {
                    batch.copy(failed = "missing_target")
                } else {
                    batch.copy(place = batch.place.copy(reply = Pointer(seq = seq)))
                }
            }
        if (batches != keptAttachments.batches && keepAttachments(keptAttachments.copy(batches = batches))) continueAttachments()
    }

    /** Stickers asked for and not yet answered, by id, with when: on the engine's thread. */
    private val stickersAsked = HashMap<String, Long>()

    /**
     * Where a sticker's WebP is kept once fetched, in the cache folder. A sticker's bytes never change,
     * as an id is never reused, so it is fetched again only if Android cleared the cache.
     */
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
    ) = thread.execute {
        uploadFrom = ownPhoto
        uploading = jpeg
        savedPhoto = null
        feedBytes(
            buildJsonObject {
                put("type", "set_photo")
                put("thumbnail", wire.encodeToJsonElement(Thumbnail.serializer(), thumbnail))
            },
            jpeg,
        )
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

    /**
     * Sends the picked files as one message, with the caption unless it is blank. One file's kind
     * comes from its MIME type, and several go as a bundle, which core takes only as images and
     * videos, as android/AGENTS.md chose.
     */
    fun sendFiles(
        chat: String,
        uris: List<Uri>,
        caption: String,
    ) = preparing.execute {
        val specs = uris.mapNotNull { uri -> spec(uri)?.let { uri to it } }
        if (specs.isEmpty()) {
            return@execute
        }
        thread.execute {
            for ((uri, spec) in specs) {
                picked[spec.handle] = uri
            }
            handle(Command.SendFiles(chat, specs.map { it.second }, caption.ifBlank { null }))
        }
    }

    /** Fetches a shown file into the app's cache, and returns the handle its progress names. */
    fun download(file: FileInfo): Long {
        val handle = handles.getAndIncrement()
        val folder = File(File(context.cacheDir, "files"), file.id)
        val target = File(folder, file.name.replace('/', '_').trimStart('.').ifBlank { "file" })
        downloads[handle] = target
        thread.execute {
            folder.mkdirs()
            target.delete()
            handle(Command.Download(file, handle))
        }
        return handle
    }

    private fun spec(
        uri: Uri,
        stagedFile: File? = null,
        stagedName: String? = null,
    ): FileSpec? {
        val resolver = context.contentResolver
        var name = stagedName ?: "file"
        var size = stagedFile?.length() ?: -1L
        try {
            if (stagedFile == null) {
                resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use {
                    if (it.moveToFirst()) {
                        name = it.getString(0) ?: name
                        if (!it.isNull(1)) size = it.getLong(1)
                    }
                }
            }
            if (size < 0) {
                size = resolver.openFileDescriptor(uri, "r")?.use { it.statSize } ?: -1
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
        val media = stagedFile?.let(Uri::fromFile) ?: uri
        val tags =
            if (mp3) {
                try {
                    tags(media)
                } catch (_: Exception) {
                    null
                }
            } else {
                null
            }
        val picture =
            try {
                when (kind) {
                    3 -> image(stagedFile?.let(ImageDecoder::createSource) ?: ImageDecoder.createSource(resolver, uri))
                    4 -> tags?.cover
                    5 -> video(media)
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
                    val body = response.use { if (it.isSuccessful) it.body?.string().orEmpty() else "" }
                    val fine = body.contains("\"ok\":true")
                    answer(if (fine) Reach.Answers else Reach.NotKeryx, if (fine) readName(body) else null)
                }
            },
        )
    }

    /** The server's name from a features body. Missing or blank means the client shows the host. */
    private fun readName(body: String): String? =
        try {
            org.json.JSONObject(body).optJSONObject("data")?.optString("name")?.trim()?.ifEmpty { null }
        } catch (_: org.json.JSONException) {
            null
        }

    fun send(command: Command) = thread.execute { handle(command) }

    fun send(
        tag: Long,
        command: Command,
    ) = thread.execute {
        if (client < 0) {
            show(Event.Answered(tag, code = "offline"))
        } else {
            feed(Input.Tagged(tag, command))
        }
    }

    /** The app came on screen or left it: core sends it now if connected, and on every connection. */
    fun inApp(on: Boolean) =
        thread.execute {
            inApp = on
            if (client >= 0) feed(Input.Run(Command.InApp(on)))
            if (on) continueExports()
        }

    /** Opens the last account kept for this server. The name check stays with the list. */
    fun openLast(address: String) {
        thread.execute { start(address.trim().trimEnd('/')) }
    }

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
            reading.values.forEach { it.first.close() }
            reading.clear()
            picked.clear()
            closeArchive()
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
        vault.setNote("server", base)
        server = base
        release()
        val last = vault.note("last")
        if (last != null && last in vault.accounts(base)) {
            bind(last, true)
        } else {
            feed(Input.Loaded(null, null, true, null))
        }
    }

    /** Drops whatever device is in memory, with a new client in its place. What is kept stays. */
    private fun release() {
        socket?.close(1000, null)
        socket = null
        timer?.cancel(false)
        bound = null
        reading.values.forEach { it.first.close() }
        reading.clear()
        picked.clear()
        staged.clear()
        activeDownloads.clear()
        writingExport = null
        sendingProgress.clear()
        attachmentSynced = false
        activeBatch = null
        activeLocal = null
        beforeMatch = null
        attachmentVault = null
        keptAttachments = KeptAttachments()
        showAttachments()
        closeArchive()
        if (client >= 0) {
            Core.drop(client)
        }
        client = Core.create(wire.encodeToString(Platform.serializer(), platform))
        generation += 1
        feed(Input.Run(Command.InApp(inApp)))
    }

    /** Resumes the last account's own snapshot, kept by its id, at start. */
    private fun bind(
        account: String,
        resume: Boolean,
    ) {
        val base = server ?: return
        bound = account
        vault.setNote("last", account)
        openArchive(base, account)
        val token = vault.get(base, account, "token")?.toString(Charsets.UTF_8)
        feed(Input.Loaded(vault.get(base, account, "slot0"), vault.get(base, account, "slot1"), resume, token))
    }

    /** A login found its account: hands core that account's snapshot, if this phone keeps one. */
    private fun open(account: String) {
        val base = server ?: return
        bound = account
        if (account in vault.accounts(base)) openArchive(base, account)
        feed(Input.Opened(vault.get(base, account, "slot0"), vault.get(base, account, "slot1")))
    }

    private fun handle(command: Command) {
        when (command) {
            // Core asks the server which account this is, then says which folder to open.
            is Command.LogIn, is Command.SignUp, is Command.Setup -> release()
            else -> Unit
        }
        feed(Input.Run(command))
        // The server sends no list back for this device's own seen, so the count drops here.
        if (command is Command.Seen) {
            try {
                archive?.seenUpTo(command.chat, command.up_to_seq, command.topic, command.thread)
            } catch (_: android.database.SQLException) {
                return
            }
            reportUnread()
        }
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
        for (output in wire.decodeFromString(kotlinx.serialization.builtins.ListSerializer(Output.serializer()), text)) {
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

    /** Stops reading a file that went up, or will not. */
    private fun doneReading(handle: Long) {
        reading.remove(handle)?.first?.close()
        picked.remove(handle)
    }

    private fun readChunk(asked: Output.ReadChunk) {
        val bytes =
            try {
                val buffer = ByteBuffer.allocate(asked.length.toInt())
                val path = staged[asked.handle]
                if (path != null) {
                    RandomAccessFile(path, "r").use {
                        it.seek(asked.offset)
                        it.readFully(buffer.array())
                    }
                    buffer.position(buffer.capacity())
                } else {
                    val (_, channel) =
                        reading.getOrPut(asked.handle) {
                            val uri = picked[asked.handle] ?: throw IOException("not picked")
                            val opened = context.contentResolver.openFileDescriptor(uri, "r") ?: throw IOException("not opened")
                            opened to FileInputStream(opened.fileDescriptor).channel
                        }
                    channel.position(asked.offset)
                    while (buffer.hasRemaining() && channel.read(buffer) >= 0) {
                        continue
                    }
                }
                buffer.array().copyOf(buffer.position())
            } catch (_: Exception) {
                ByteArray(0)
            }
        feedBytes(
            buildJsonObject {
                put("type", "chunk_read")
                put("handle", asked.handle)
                put("n", asked.n)
            },
            bytes,
        )
    }

    private fun writeChunk(asked: Output.WriteChunk) {
        val bytes = Core.chunk(client, asked.chunk)
        val job = keptAttachments.downloads.firstOrNull { it.handle == asked.handle }
        if (job != null) {
            val saved =
                bytes != null &&
                    runCatching {
                        val part = attachmentPart(job)
                        part.parentFile?.mkdirs()
                        RandomAccessFile(part, "rw").use {
                            if (asked.n == 0L) it.setLength(0)
                            it.seek(asked.offset)
                            it.write(bytes)
                            it.fd.sync()
                        }
                        keepAttachments(
                            keptAttachments.copy(
                                downloads =
                                    keptAttachments.downloads.map {
                                        if (it.handle == job.handle) it.copy(done = asked.n + 1) else it
                                    },
                            ),
                        )
                    }.getOrDefault(false)
            feed(Input.ChunkWritten(asked.handle, asked.n, saved))
            return
        }
        if (bytes == null) return
        val target = downloads[asked.handle] ?: return
        try {
            RandomAccessFile(target, "rw").use {
                it.seek(asked.offset)
                it.write(bytes)
            }
        } catch (_: IOException) {
            // Core counts the chunk written either way, and opening the file shows what is missing.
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
                    vault.put(base, account, "slot${output.slot}", output.bytes)
                    feed(Input.Saved(output.id))
                } catch (_: Exception) {
                    feed(Input.SaveFailed(output.id))
                }
            }
            is Output.Wipe -> {
                bound?.let { account ->
                    vault.remove(base, account, "slot0")
                    vault.remove(base, account, "slot1")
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
            is Output.ReadChunk -> readChunk(output)
            is Output.PutChunk -> putChunk(base, output)
            is Output.GetChunk -> getChunk(base, output)
            is Output.WriteChunk -> writeChunk(output)
            is Output.SaveTransfer -> {
                val saved =
                    if (output.upload) {
                        val batch = keptAttachments.batches.firstOrNull()?.takeIf { it.handle == output.handle }
                        if (batch == null) {
                            false
                        } else {
                            val updated = batch.copy(checkpoint = output.checkpoint, files = output.files)
                            keepAttachments(keptAttachments.copy(batches = listOf(updated) + keptAttachments.batches.drop(1)))
                        }
                    } else {
                        keepAttachments(
                            keptAttachments.copy(
                                downloads =
                                    keptAttachments.downloads.map {
                                        if (it.handle == output.handle) it.copy(checkpoint = output.checkpoint) else it
                                    },
                            ),
                        )
                    }
                feed(Input.TransferSaved(output.id, output.upload, saved))
            }
            is Output.SaveRows -> saveRows(output)
            is Output.ReadRows -> readRows(output)
            is Output.ScanRows -> scanRows(output)
            is Output.Show -> {
                val showing = rememberedCall(output.event)
                ownProfile(showing)
                when (val event = showing) {
                    is Event.SignedIn -> {
                        bound = event.account
                        vault.setNote("last", event.account)
                        if (archive == null) openArchive(base, event.account)
                        loadAttachments(base, event.account)
                    }
                    is Event.Chats -> {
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
                            if (token == null) {
                                vault.remove(base, account, "token")
                            } else {
                                vault.put(base, account, "token", token.toByteArray())
                            }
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
                    is Event.Progress -> if (event.done >= event.total) doneReading(event.handle)
                    is Event.TransferFailed -> doneReading(event.handle)
                    else -> Unit
                }
                attachmentEvent(showing)
                show(showing)
            }
        }
    }

    private fun openArchive(
        base: String,
        account: String,
    ) {
        archive?.close()
        archive = null
        val dir = vault.accountDir(base, account)
        dir.mkdirs()
        archive =
            try {
                Archive.open(File(dir, "archive.db"))
            } catch (_: android.database.SQLException) {
                null
            }
    }

    private fun closeArchive() {
        openCallDetail = null
        archive?.close()
        archive = null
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
        reportUnread()
        for ((chat, seq) in asked.call_list.filter {
            it.kind == 2 || it.kind == 4 || it.kind == 8 || it.kind == 10
        }.map { it.chat to it.call_seq }.distinct()) {
            val status = storedCall(chat, seq) ?: continue
            callEnded(chat, seq, status)
        }
        feed(Input.RowsSaved(asked.id))
        openCallDetail?.let { (chat, seq) ->
            if (asked.call_list.any { it.chat == chat && it.call_seq == seq }) openCallArchive(chat, seq)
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
                            feed(Input.Closed(1006, ""))
                        }
                    }
                },
            )
    }
}
