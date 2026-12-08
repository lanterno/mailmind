package app.mailmind.android

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import app.mailmind.core.DeviceCredentialProblem
import app.mailmind.core.DeviceCredentials
import java.io.File
import java.io.FileOutputStream
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.KeyStore
import java.security.MessageDigest
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** Keeps the database key and account credentials under a non-exportable Android Keystore key. */
internal class AndroidCredentials(context: Context) : DeviceCredentials {
    private val directory = File(context.noBackupFilesDir, "credentials")

    override fun find(item: String): String? = locked {
        val file = entry(item)
        if (!file.exists()) return@locked null

        val bytes = file.readBytes()
        check(bytes.size >= NONCE_BYTES + TAG_BITS / Byte.SIZE_BITS)
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(TAG_BITS, bytes, 0, NONCE_BYTES))
        cipher.updateAAD(file.name.toByteArray(Charsets.UTF_8))
        val secret = cipher.doFinal(bytes, NONCE_BYTES, bytes.size - NONCE_BYTES)
        try {
            secret.toString(Charsets.UTF_8)
        } finally {
            secret.fill(0)
        }
    }

    override fun put(item: String, secret: String) = locked {
        write(entry(item), secret)
    }

    override fun putNew(item: String, secret: String) = locked {
        val file = entry(item)
        if (!file.exists()) write(file, secret)
    }

    override fun delete(item: String): Boolean = locked {
        Files.deleteIfExists(entry(item).toPath())
    }

    private fun write(file: File, secret: String) {
        check(directory.isDirectory || directory.mkdir())

        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, key())
        cipher.updateAAD(file.name.toByteArray(Charsets.UTF_8))
        check(cipher.iv.size == NONCE_BYTES)
        val cleartext = secret.toByteArray(Charsets.UTF_8)
        val encrypted = try {
            cipher.iv + cipher.doFinal(cleartext)
        } finally {
            cleartext.fill(0)
        }

        val pending = File.createTempFile("pending-", ".tmp", directory)
        try {
            FileOutputStream(pending).use {
                it.write(encrypted)
                it.fd.sync()
            }
            Files.move(pending.toPath(), file.toPath(), StandardCopyOption.ATOMIC_MOVE)
        } finally {
            pending.delete()
        }
    }

    private fun key(): SecretKey {
        val store = KeyStore.getInstance(KEYSTORE).apply { load(null) }
        val existing = store.getKey(KEY_ALIAS, null)
        if (existing != null) return existing as SecretKey

        // Never replace a lost key while ciphertext still depends on it.
        check(directory.list()?.none { it.endsWith(".sealed") } == true)
        val spec = KeyGenParameterSpec.Builder(
            KEY_ALIAS,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
        ).setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build()
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE).run {
            init(spec)
            generateKey()
        }
    }

    private fun entry(item: String): File {
        val digest = MessageDigest.getInstance("SHA-256").digest(item.toByteArray(Charsets.UTF_8))
        val name = Base64.encodeToString(digest, Base64.NO_WRAP or Base64.URL_SAFE)
        return File(directory, "$name.sealed")
    }

    private fun <T> locked(operation: () -> T): T = synchronized(lock) {
        try {
            operation()
        } catch (_: Exception) {
            throw DeviceCredentialProblem.Unavailable()
        }
    }

    private companion object {
        const val KEYSTORE = "AndroidKeyStore"
        const val KEY_ALIAS = "mailmind.device.credentials.v1"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val NONCE_BYTES = 12
        const val TAG_BITS = 128
        val lock = Any()
    }
}
