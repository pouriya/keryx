package io.github.pouriya.keryx

import android.database.DatabaseUtils
import android.database.sqlite.SQLiteAccessPermException
import android.database.sqlite.SQLiteCantOpenDatabaseException
import android.database.sqlite.SQLiteDatabaseCorruptException
import android.database.sqlite.SQLiteDatabaseLockedException
import android.database.sqlite.SQLiteFullException
import android.database.sqlite.SQLiteReadOnlyDatabaseException
import android.database.sqlite.SQLiteTableLockedException
import android.system.ErrnoException
import android.system.OsConstants
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import java.io.FileNotFoundException
import java.io.IOException
import java.security.GeneralSecurityException
import java.util.Base64

@Serializable
enum class StorageError {
    @SerialName("full")
    Full,

    @SerialName("permission_denied")
    PermissionDenied,

    @SerialName("busy")
    Busy,

    @SerialName("corrupt")
    Corrupt,

    @SerialName("conflicting_id")
    ConflictingId,

    @SerialName("source_missing")
    SourceMissing,

    @SerialName("source_changed")
    SourceChanged,

    @SerialName("io")
    Io,
}

internal class StoreFailure(val error: StorageError) : IOException()

internal fun Exception.storageError(): StorageError =
    when (this) {
        is StoreFailure -> error
        is SQLiteFullException -> StorageError.Full
        is SecurityException, is SQLiteAccessPermException, is SQLiteReadOnlyDatabaseException -> StorageError.PermissionDenied
        is SQLiteDatabaseLockedException, is SQLiteTableLockedException -> StorageError.Busy
        is SQLiteDatabaseCorruptException, is SQLiteCantOpenDatabaseException,
        is GeneralSecurityException, is IllegalArgumentException,
        -> StorageError.Corrupt
        is FileNotFoundException -> (cause as? ErrnoException)?.storageError() ?: StorageError.SourceMissing
        is ErrnoException ->
            when (errno) {
                OsConstants.ENOSPC, OsConstants.EDQUOT -> StorageError.Full
                OsConstants.EACCES, OsConstants.EPERM, OsConstants.EROFS -> StorageError.PermissionDenied
                OsConstants.EBUSY, OsConstants.EAGAIN -> StorageError.Busy
                OsConstants.ENOENT -> StorageError.SourceMissing
                else -> StorageError.Io
            }
        else -> (cause as? ErrnoException)?.storageError() ?: StorageError.Io
    }

@Serializable
data class StoredRecord(
    val id: String,
    val order: Long,
    val sealed: String,
    val priority: String? = null,
    val chat: String? = null,
    val completed: Boolean = false,
)

@Serializable
data class ArchiveProblem(val chat: String, val seq: Long, val problem: String?)

@Serializable
data class StoredRows(
    val message_list: List<MessageFrame> = emptyList(),
    val call_list: List<CallRow> = emptyList(),
    val chat_event_list: List<ChatEvent> = emptyList(),
    val message_problem_list: List<ArchiveProblem> = emptyList(),
)

@Serializable
data class SnapshotWrite(val slot: Int, val bytes: String)

@Serializable
data class RulesSeen(val chat: String, val topic: String?)

@Serializable
data class PreviewScope(val chat: String, val through_seq: Long, val topic_list: List<String>)

@Serializable
data class EventTransaction(
    val inbox_insert: StoredRecord? = null,
    val inbox_update: List<StoredRecord> = emptyList(),
    val inbox_complete: List<String> = emptyList(),
    val outbox_insert: StoredRecord? = null,
    val outbox_update: List<StoredRecord> = emptyList(),
    val download_update: List<StoredRecord> = emptyList(),
    val download_remove: List<String> = emptyList(),
    val archive: StoredRows? = null,
    val snapshot: SnapshotWrite? = null,
    val rules_seen: List<RulesSeen> = emptyList(),
)

@Serializable
sealed interface EventStoreRequest {
    @Serializable
    @SerialName("load")
    data object Load : EventStoreRequest

    @Serializable
    @SerialName("read_outbox")
    data class ReadOutbox(val id: String) : EventStoreRequest

    @Serializable
    @SerialName("commit")
    data class Commit(val transaction: EventTransaction) : EventStoreRequest

    @Serializable
    @SerialName("read_rows")
    data class ReadRows(val chat: String, val before_seq: Long?, val limit: Int) : EventStoreRequest

    @Serializable
    @SerialName("scan_rows")
    data class ScanRows(val before: ScanAt?, val limit: Int) : EventStoreRequest

    @Serializable
    @SerialName("read_attachment")
    data class ReadAttachment(val chat: String, val seq: Long) : EventStoreRequest

    @Serializable
    @SerialName("read_previews")
    data class ReadPreviews(val chat_list: List<PreviewScope>) : EventStoreRequest

    @Serializable
    @SerialName("clear")
    data object Clear : EventStoreRequest
}

@Serializable
sealed interface EventStoreResult {
    @Serializable
    @SerialName("loaded")
    data class Loaded(
        val first: String?,
        val second: String?,
        val last_order: Long,
        val inbox: List<StoredRecord>,
        val outbox: List<StoredRecord>,
        val downloads: List<StoredRecord>,
        val rules_seen: List<RulesSeen>,
    ) : EventStoreResult

    @Serializable
    @SerialName("committed")
    data object Committed : EventStoreResult

    @Serializable
    @SerialName("duplicate")
    data class Duplicate(val existing: StoredRecord) : EventStoreResult

    @Serializable
    @SerialName("duplicate_outbox")
    data class DuplicateOutbox(val existing: StoredRecord) : EventStoreResult

    @Serializable
    @SerialName("outbox")
    data class Outbox(val record: StoredRecord?) : EventStoreResult

    @Serializable
    @SerialName("archive")
    data class Rows(val rows: StoredRows) : EventStoreResult

    @Serializable
    @SerialName("previews")
    data class Previews(val rows: StoredRows) : EventStoreResult

    @Serializable
    @SerialName("scanned")
    data class Scanned(val message_list: List<MessageFrame>, val total: Long) : EventStoreResult

    @Serializable
    @SerialName("cleared")
    data object Cleared : EventStoreResult

    @Serializable
    @SerialName("failed")
    data class Failed(val error: StorageError) : EventStoreResult
}

/** Accessed by its account worker, which serializes every request and archive access. */
internal class EventStore(private val archive: Archive, private val vault: Vault) {
    private val db get() = archive.db

    init {
        db.execSQL("PRAGMA synchronous = FULL")
        // This assignment returns its new value, so Android requires the query API.
        check(DatabaseUtils.longForQuery(db, "PRAGMA secure_delete = ON", null) == 1L)
        db.execSQL(
            "CREATE TABLE IF NOT EXISTS queue (queue TEXT NOT NULL, id TEXT NOT NULL, ord INTEGER NOT NULL, " +
                "priority TEXT, chat TEXT, completed INTEGER NOT NULL, sealed BLOB NOT NULL, PRIMARY KEY(queue, id))",
        )
        db.execSQL("CREATE TABLE IF NOT EXISTS queue_order (only_row INTEGER PRIMARY KEY CHECK(only_row = 1), ord INTEGER NOT NULL)")
        db.execSQL("CREATE TABLE IF NOT EXISTS snapshot (slot INTEGER PRIMARY KEY, sealed BLOB NOT NULL)")
        db.execSQL("CREATE TABLE IF NOT EXISTS rules_seen (chat TEXT NOT NULL, topic TEXT NOT NULL, PRIMARY KEY(chat, topic))")
        db.execSQL(
            "CREATE TABLE IF NOT EXISTS message_problem (chat TEXT NOT NULL, seq INTEGER NOT NULL, problem TEXT NOT NULL, " +
                "PRIMARY KEY(chat, seq))",
        )
    }

    fun run(request: EventStoreRequest): EventStoreResult =
        try {
            when (request) {
                EventStoreRequest.Load -> load()
                is EventStoreRequest.ReadOutbox -> EventStoreResult.Outbox(record("outbox", request.id))
                is EventStoreRequest.Commit -> commit(request.transaction)
                is EventStoreRequest.ReadRows -> {
                    val (messages, calls, events) = archive.read(request.chat, request.before_seq, request.limit)
                    EventStoreResult.Rows(StoredRows(messages, calls, events, problems(request.chat, messages)))
                }
                is EventStoreRequest.ScanRows -> EventStoreResult.Scanned(archive.scan(request.before, request.limit), archive.count())
                is EventStoreRequest.ReadAttachment -> {
                    val messages = archive.attachmentRows(request.chat, request.seq)
                    EventStoreResult.Rows(StoredRows(message_list = messages, message_problem_list = problems(request.chat, messages)))
                }
                is EventStoreRequest.ReadPreviews -> previews(request.chat_list)
                EventStoreRequest.Clear -> clear()
            }
        } catch (failure: Exception) {
            EventStoreResult.Failed(failure.storageError())
        }

    fun snapshot(slot: Int): ByteArray? = blob("snapshot", "slot = ?", arrayOf(slot.toString()))?.let(vault::open)

    fun saveSnapshot(
        slot: Int,
        bytes: ByteArray,
    ) {
        require(slot in 0..1)
        val sealed = vault.seal(bytes)
        db.execSQL("INSERT OR REPLACE INTO snapshot(slot, sealed) VALUES (?, ?)", arrayOf(slot, sealed))
    }

    private fun load(): EventStoreResult.Loaded =
        EventStoreResult.Loaded(
            snapshot(0)?.let(::encode),
            snapshot(1)?.let(::encode),
            DatabaseUtils.longForQuery(db, "SELECT coalesce(max(ord), 0) FROM queue_order", null),
            records("inbox"),
            records("outbox"),
            records("download"),
            db.rawQuery("SELECT chat, topic FROM rules_seen", null).use { cursor ->
                buildList {
                    while (cursor.moveToNext()) {
                        add(RulesSeen(cursor.getString(0), cursor.getString(1).ifEmpty { null }))
                    }
                }
            },
        )

    private fun previews(chats: List<PreviewScope>): EventStoreResult.Previews {
        val messages = ArrayList<MessageFrame>()
        val calls = ArrayList<CallRow>()
        val failures = ArrayList<ArchiveProblem>()
        for (scope in chats) {
            val (rows, end) = archive.preview(scope)
            messages.addAll(rows)
            if (end != null) calls.add(end)
            failures.addAll(problems(scope.chat, rows))
        }
        return EventStoreResult.Previews(StoredRows(messages, calls, message_problem_list = failures))
    }

    private fun records(queue: String): List<StoredRecord> =
        db.rawQuery("SELECT id FROM queue WHERE queue = ? AND completed = 0 ORDER BY ord", arrayOf(queue)).use { cursor ->
            buildList {
                while (cursor.moveToNext()) add(requireNotNull(record(queue, cursor.getString(0))))
            }
        }

    private fun record(
        queue: String,
        id: String,
    ): StoredRecord? {
        val args = arrayOf(queue, id)
        return db.rawQuery("SELECT ord, priority, chat, completed FROM queue WHERE queue = ? AND id = ?", args).use { cursor ->
            if (!cursor.moveToFirst()) return@use null
            StoredRecord(
                id,
                cursor.getLong(0),
                encode(requireNotNull(blob("queue", "queue = ? AND id = ?", args))),
                cursor.getString(1),
                cursor.getString(2),
                cursor.getInt(3) != 0,
            )
        }
    }

    // Android's CursorWindow cannot return a large snapshot or a whole large inbox batch in one row.
    private fun blob(
        table: String,
        where: String,
        args: Array<String>,
    ): ByteArray? {
        val count =
            db.rawQuery("SELECT length(sealed) FROM $table WHERE $where", args).use {
                if (it.moveToFirst()) it.getInt(0) else return null
            }
        val bytes = ByteArray(count)
        val block = 256 * 1024
        for (offset in 0 until count step block) {
            db.rawQuery(
                "SELECT substr(sealed, ?, ?) FROM $table WHERE $where",
                arrayOf((offset + 1).toString(), block.toString(), *args),
            ).use {
                if (!it.moveToFirst()) throw StoreFailure(StorageError.Corrupt)
                val part = it.getBlob(0)
                if (part.size != minOf(block, count - offset)) throw StoreFailure(StorageError.Corrupt)
                part.copyInto(bytes, offset)
            }
        }
        return bytes
    }

    private fun commit(changes: EventTransaction): EventStoreResult =
        transaction {
            changes.inbox_insert?.let { next ->
                record("inbox", next.id)?.let { return@transaction EventStoreResult.Duplicate(it) }
                put("inbox", next)
            }
            changes.outbox_insert?.let { next ->
                record("outbox", next.id)?.let { return@transaction EventStoreResult.DuplicateOutbox(it) }
                put("outbox", next)
            }
            changes.inbox_update.forEach { put("inbox", it) }
            changes.inbox_complete.forEach { remove("inbox", it) }
            changes.outbox_update.forEach { put("outbox", it) }
            changes.download_update.forEach { put("download", it) }
            changes.download_remove.forEach { remove("download", it) }
            changes.archive?.let(::saveRows)
            changes.snapshot?.let { saveSnapshot(it.slot, Base64.getDecoder().decode(it.bytes)) }
            for (marker in changes.rules_seen) {
                db.execSQL("INSERT OR IGNORE INTO rules_seen(chat, topic) VALUES (?, ?)", arrayOf(marker.chat, marker.topic.orEmpty()))
            }
            EventStoreResult.Committed
        }

    private fun put(
        queue: String,
        record: StoredRecord,
    ) {
        require(record.order > 0)
        db.execSQL(
            "INSERT OR REPLACE INTO queue(queue, id, ord, priority, chat, completed, sealed) VALUES (?, ?, ?, ?, ?, ?, ?)",
            arrayOf(
                queue,
                record.id,
                record.order,
                record.priority,
                record.chat,
                if (record.completed) 1 else 0,
                Base64.getDecoder().decode(record.sealed),
            ),
        )
        db.execSQL(
            "INSERT INTO queue_order(only_row, ord) VALUES (1, ?) " +
                "ON CONFLICT(only_row) DO UPDATE SET ord = max(ord, excluded.ord)",
            arrayOf(record.order),
        )
    }

    private fun remove(
        queue: String,
        id: String,
    ) {
        db.delete("queue", "queue = ? AND id = ?", arrayOf(queue, id))
    }

    private fun saveRows(rows: StoredRows) {
        archive.save(rows.message_list, rows.call_list, rows.chat_event_list)
        rows.message_list.filter { it.kind == null }.forEach {
            db.delete("message_problem", "chat = ? AND seq = ?", arrayOf(it.chat, it.seq.toString()))
        }
        rows.message_problem_list.forEach {
            if (it.problem == null) {
                db.delete("message_problem", "chat = ? AND seq = ?", arrayOf(it.chat, it.seq.toString()))
            } else {
                db.execSQL(
                    "INSERT OR REPLACE INTO message_problem(chat, seq, problem) VALUES (?, ?, ?)",
                    arrayOf(it.chat, it.seq, it.problem),
                )
            }
        }
    }

    private fun problems(
        chat: String,
        rows: List<MessageFrame>,
    ): List<ArchiveProblem> {
        if (rows.isEmpty()) return emptyList()
        return db.rawQuery(
            "SELECT message_problem.seq, problem FROM message_problem JOIN message USING(chat, seq) " +
                "WHERE chat = ? AND seq BETWEEN ? AND ? AND message.kind IS NOT NULL ORDER BY seq",
            arrayOf(chat, rows.first().seq.toString(), rows.last().seq.toString()),
        ).use { cursor ->
            val sequences = rows.mapTo(HashSet()) { it.seq }
            buildList {
                while (cursor.moveToNext()) {
                    val seq = cursor.getLong(0)
                    if (seq in sequences) add(ArchiveProblem(chat, seq, cursor.getString(1)))
                }
            }
        }
    }

    private fun clear(): EventStoreResult =
        transaction {
            val tables =
                listOf(
                    "queue", "queue_order", "snapshot", "message", "message_problem", "call_row",
                    "chat_event", "seen", "own_device", "topics_on", "mention", "rules_seen",
                )
            for (table in tables) {
                db.delete(table, null, null)
            }
            EventStoreResult.Cleared
        }

    private fun transaction(write: () -> EventStoreResult): EventStoreResult {
        db.beginTransaction()
        try {
            val result = write()
            if (result !is EventStoreResult.Duplicate && result !is EventStoreResult.DuplicateOutbox) db.setTransactionSuccessful()
            return result
        } finally {
            db.endTransaction()
        }
    }

    private fun encode(bytes: ByteArray): String = Base64.getEncoder().encodeToString(bytes)
}

internal fun storageLabel(error: StorageError): Int =
    when (error) {
        StorageError.Full -> R.string.queue_storage_full
        StorageError.PermissionDenied -> R.string.queue_permission_denied
        StorageError.Busy -> R.string.queue_storage_busy
        StorageError.Corrupt -> R.string.queue_corrupt_storage
        StorageError.ConflictingId -> R.string.queue_conflicting_id
        StorageError.SourceMissing -> R.string.queue_source_missing
        StorageError.SourceChanged -> R.string.queue_source_changed
        StorageError.Io -> R.string.queue_storage_io
    }
