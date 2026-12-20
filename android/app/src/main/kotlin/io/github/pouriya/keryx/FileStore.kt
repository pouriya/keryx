package io.github.pouriya.keryx

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.system.Os
import android.system.OsConstants
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import java.io.File
import java.io.RandomAccessFile

@Serializable
data class Attachment(val chat: String, val seq: Long, val file: String)

@Serializable
data class UploadSource(val source: String, val spec: FileSpec)

@Serializable
sealed interface FileStoreRequest {
    @Serializable
    @SerialName("stage")
    data class Stage(val job: String, val source: String, val size: Long) : FileStoreRequest

    @Serializable
    @SerialName("read")
    data class Read(val job: String, val source: String?, val offset: Long, val length: Int, val size: Long) : FileStoreRequest

    @Serializable
    @SerialName("write")
    data class Write(val job: String, val offset: Long, val chunk: Long) : FileStoreRequest

    @Serializable
    @SerialName("finalize")
    data class Finalize(val job: String, val size: Long) : FileStoreRequest

    @Serializable
    @SerialName("promote")
    data class Promote(val job: String, val size: Long) : FileStoreRequest

    @Serializable
    @SerialName("remove")
    data class Remove(val job: String) : FileStoreRequest

    @Serializable
    @SerialName("clear")
    data object Clear : FileStoreRequest
}

@Serializable
sealed interface FileStoreResult {
    @Serializable
    @SerialName("done")
    data object Done : FileStoreResult

    @Serializable
    @SerialName("failed")
    data class Failed(val error: StorageError) : FileStoreResult
}

@Serializable
data class TransferStatus(val state: String, val at: Long? = null, val code: String? = null, val error: StorageError? = null)

/** Private bytes for one account. A single file executor orders writes, publication, and removal. */
internal class FileStore(private val context: Context, private val dir: File) {
    fun run(
        request: FileStoreRequest,
        bytes: ByteArray?,
    ): FileStoreResult =
        try {
            when (request) {
                is FileStoreRequest.Stage -> stage(request)
                is FileStoreRequest.Write -> write(request, requireNotNull(bytes))
                is FileStoreRequest.Finalize -> publish(request.job, request.size, "partial")
                is FileStoreRequest.Promote -> publish(request.job, request.size, "stage")
                is FileStoreRequest.Remove -> remove(request.job)
                FileStoreRequest.Clear -> clear()
                is FileStoreRequest.Read -> error("Read requires a byte result")
            }
            FileStoreResult.Done
        } catch (failure: Exception) {
            FileStoreResult.Failed(failure.storageError())
        }

    fun read(request: FileStoreRequest.Read): ByteArray {
        val (job, source, offset, length, size) = request
        require(offset in 0..size && length >= 0 && length <= size - offset)
        if (source == null) {
            RandomAccessFile(path(job, "stage"), "r").use {
                if (it.length() != size) throw StoreFailure(StorageError.SourceChanged)
                it.seek(offset)
                return ByteArray(length).also(it::readFully)
            }
        }
        openSource(source).use { descriptor ->
            val actual = descriptor.statSize
            if (actual >= 0 && actual != size) throw StoreFailure(StorageError.SourceChanged)
            ParcelFileDescriptor.AutoCloseInputStream(descriptor).use { input ->
                if (actual >= 0) {
                    input.channel.position(offset)
                } else if (input.skipUpTo(offset) != offset) {
                    throw StoreFailure(StorageError.SourceChanged)
                }
                val bytes = ByteArray(length)
                var done = 0
                while (done < length) {
                    val n = input.read(bytes, done, length - done)
                    if (n < 0) throw StoreFailure(StorageError.SourceChanged)
                    done += n
                }
                if (actual < 0 && offset + length == size && input.read() != -1) {
                    throw StoreFailure(StorageError.SourceChanged)
                }
                return bytes
            }
        }
    }

    fun available(job: String): File = path(job, "ready")

    private fun stage(request: FileStoreRequest.Stage) {
        val (job, source, size) = request
        val staged = path(job, "stage")
        if (staged.isFile && staged.length() == size) {
            syncDirectory()
            return
        }
        ensureStoreDirectory(dir)
        val next = path(job, "next")
        val descriptor = openSource(source)
        ParcelFileDescriptor.AutoCloseInputStream(descriptor).use { input ->
            next.outputStream().use { output ->
                val buffer = ByteArray(128 * 1024)
                var remaining = size
                while (remaining > 0) {
                    val n = input.read(buffer, 0, minOf(buffer.size.toLong(), remaining).toInt())
                    if (n < 0) throw StoreFailure(StorageError.SourceChanged)
                    output.write(buffer, 0, n)
                    remaining -= n
                }
                if (input.read() != -1) throw StoreFailure(StorageError.SourceChanged)
                Os.fsync(output.fd)
            }
        }
        Os.rename(next.path, staged.path)
        syncDirectory()
    }

    private fun write(
        request: FileStoreRequest.Write,
        bytes: ByteArray,
    ) {
        require(request.offset >= 0)
        ensureStoreDirectory(dir)
        RandomAccessFile(path(request.job, "partial"), "rw").use {
            it.seek(request.offset)
            it.write(bytes)
            Os.fsync(it.fd)
        }
        syncDirectory()
    }

    private fun publish(
        job: String,
        size: Long,
        suffix: String,
    ) {
        val ready = available(job)
        if (ready.isFile && ready.length() == size) {
            syncDirectory()
            return
        }
        val source = path(job, suffix)
        if (!source.isFile) {
            throw StoreFailure(if (suffix == "stage") StorageError.SourceMissing else StorageError.Corrupt)
        }
        if (source.length() != size) throw StoreFailure(StorageError.Corrupt)
        Os.rename(source.path, ready.path)
        syncDirectory()
    }

    private fun remove(job: String) {
        if (!dir.isDirectory) return
        for (suffix in listOf("ready", "partial", "stage", "next")) unlink(path(job, suffix))
        syncDirectory()
    }

    private fun clear() {
        if (!dir.isDirectory) return
        val files = dir.listFiles() ?: throw StoreFailure(StorageError.PermissionDenied)
        for (file in files) unlink(file)
        syncDirectory()
    }

    private fun unlink(file: File) {
        try {
            Os.remove(file.path)
        } catch (failure: android.system.ErrnoException) {
            if (failure.errno != OsConstants.ENOENT) throw failure
        }
    }

    private fun syncDirectory() = syncStoreDirectory(dir)

    private fun path(
        job: String,
        suffix: String,
    ): File {
        require(job.length == 26 && job.all { it in "0123456789ABCDEFGHJKMNPQRSTVWXYZ" })
        return File(dir, "$job.$suffix")
    }

    private fun openSource(source: String): ParcelFileDescriptor {
        val uri = Uri.parse(source)
        return when (uri.scheme) {
            "content" ->
                context.contentResolver.openFileDescriptor(uri, "r")
                    ?: throw StoreFailure(StorageError.SourceMissing)
            "file" -> {
                val path = File(requireNotNull(uri.path)).canonicalFile
                if (listOf(context.cacheDir, context.filesDir).none {
                        path.path.startsWith(it.canonicalPath + File.separator)
                    }
                ) {
                    throw StoreFailure(StorageError.PermissionDenied)
                }
                ParcelFileDescriptor.open(path, ParcelFileDescriptor.MODE_READ_ONLY)
            }
            else -> throw StoreFailure(StorageError.PermissionDenied)
        }
    }

    companion object {
        fun keepAccess(
            context: Context,
            uri: Uri,
        ) {
            if (uri.scheme == "content") {
                try {
                    context.contentResolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
                } catch (_: SecurityException) {
                    // Some providers grant only a current-process read.
                }
            }
        }
    }
}

/** Create private store directories without losing the filesystem error. */
internal fun ensureStoreDirectory(folder: File) {
    if (folder.isDirectory) return
    val parent = requireNotNull(folder.parentFile)
    ensureStoreDirectory(parent)
    try {
        Os.mkdir(folder.path, 448)
    } catch (failure: android.system.ErrnoException) {
        if (failure.errno != OsConstants.EEXIST || !folder.isDirectory) throw failure
    }
    syncStoreDirectory(parent)
}

internal fun syncStoreDirectory(folder: File) {
    val fd = Os.open(folder.path, OsConstants.O_RDONLY, 0)
    try {
        Os.fsync(fd)
    } finally {
        Os.close(fd)
    }
}

private fun java.io.InputStream.skipUpTo(offset: Long): Long {
    var left = offset
    while (left > 0) {
        val n = skip(left)
        if (n == 0L) {
            if (read() < 0) break
            left--
        } else {
            left -= n
        }
    }
    return offset - left
}
