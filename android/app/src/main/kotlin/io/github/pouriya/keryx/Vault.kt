// The keystore protects the tokens and SQLite snapshot slots. The address and device record let
// Android reopen each account's worker or finish its interrupted cleanup after device end.

package io.github.pouriya.keryx

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import kotlinx.serialization.Serializable
import java.io.File
import java.net.URI
import java.net.URLEncoder
import java.security.KeyStore
import java.util.Locale
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

@Serializable
internal data class SavedAccount(
    val address: String,
    val account: String,
    val username: String,
    val device: String,
    val cleanup: Boolean = false,
) {
    val hostname: String get() = serverHostname(address)
    val key: Pair<String, String> get() = hostname to account
}

internal fun serverHostname(address: String): String = requireNotNull(URI(address).host).lowercase(Locale.ROOT)

class Vault(
    context: Context,
) {
    private val root = File(context.filesDir, "accounts")
    private val plain = File(context.filesDir, "plain")

    private val key: SecretKey by lazy {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getEntry(ALIAS, null) as? KeyStore.SecretKeyEntry)?.secretKey
            ?: KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").run {
                init(
                    KeyGenParameterSpec
                        .Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                        .setKeySize(256)
                        .build(),
                )
                generateKey()
            }
    }

    /** The server address and the last account id: not secret, so kept as plain text. */
    fun note(name: String): String? = File(plain, name).takeIf { it.exists() }?.readText()

    fun setNote(
        name: String,
        value: String,
    ) {
        ensureStoreDirectory(plain)
        write(File(plain, name), value.toByteArray())
    }

    internal fun signedIn(): List<SavedAccount> =
        root.listFiles().orEmpty().flatMap { host ->
            host.listFiles().orEmpty().mapNotNull { account ->
                File(account, "account").takeIf(File::isFile)?.let { file ->
                    runCatching { wire.decodeFromString<SavedAccount>(file.readText()) }.getOrNull()
                }
            }
        }

    internal fun remember(account: SavedAccount) {
        val folder = folder(account.address, account.account)
        ensureStoreDirectory(folder)
        write(File(folder, "account"), wire.encodeToString(SavedAccount.serializer(), account).toByteArray())
    }

    /** This account's folder: the snapshot, the token and the archive, apart per server. */
    fun accountDir(
        server: String,
        account: String,
    ): File = folder(server, account)

    fun get(
        server: String,
        account: String,
        name: String,
    ): ByteArray? {
        val file = File(folder(server, account), name)
        if (!file.exists()) {
            return null
        }
        return try {
            open(file.readBytes())
        } catch (_: java.security.GeneralSecurityException) {
            null
        }
    }

    internal fun open(sealed: ByteArray): ByteArray {
        require(sealed.size >= 28)
        val cipher = Cipher.getInstance(CIPHER)
        cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, sealed, 0, 12))
        return cipher.doFinal(sealed, 12, sealed.size - 12)
    }

    internal fun seal(bytes: ByteArray): ByteArray {
        val cipher = Cipher.getInstance(CIPHER)
        cipher.init(Cipher.ENCRYPT_MODE, key)
        return cipher.iv + cipher.doFinal(bytes)
    }

    /** One write that lands whole or not at all: a sealed copy beside it, then a rename. */
    fun put(
        server: String,
        account: String,
        name: String,
        bytes: ByteArray,
    ) {
        val folder = folder(server, account)
        ensureStoreDirectory(folder)
        write(File(folder, name), seal(bytes))
    }

    fun remove(
        server: String,
        account: String,
        name: String,
    ) {
        val dir = folder(server, account)
        try {
            Os.remove(File(dir, name).path)
        } catch (failure: ErrnoException) {
            if (failure.errno == OsConstants.ENOENT) return
            throw failure
        }
        syncStoreDirectory(dir)
    }

    private fun folder(
        server: String,
        account: String?,
    ): File {
        val byServer = File(root, URLEncoder.encode(serverHostname(server), "UTF-8"))
        return if (account == null) byServer else File(byServer, account)
    }

    private fun write(
        file: File,
        bytes: ByteArray,
    ) {
        val next = File(file.parentFile, file.name + ".next")
        next.outputStream().use { stream ->
            stream.write(bytes)
            stream.fd.sync()
        }
        Os.rename(next.path, file.path)
        syncStoreDirectory(requireNotNull(file.parentFile))
    }

    private companion object {
        const val ALIAS = "keryx"
        const val CIPHER = "AES/GCM/NoPadding"
    }
}
