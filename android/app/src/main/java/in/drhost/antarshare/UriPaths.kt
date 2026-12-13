package `in`.drhost.antarshare

import android.content.ContentUris
import android.content.Context
import android.net.Uri
import android.os.Environment
import android.provider.DocumentsContract
import android.provider.MediaStore
import android.provider.OpenableColumns
import java.io.File
import java.util.UUID

/**
 * The engine takes paths; pickers give content URIs. With All files access
 * most of them map straight to a path; anything else is copied into the
 * cache first (docs/android.md#choosing-what-to-send).
 */
object UriPaths {
    private const val STORAGE = "com.android.externalstorage.documents"
    private const val DOWNLOADS = "com.android.providers.downloads.documents"
    private const val MEDIA = "com.android.providers.media.documents"

    /** Copies older than this are deleted at startup (as long as a failed transfer is kept). */
    private const val KEEP_COPIES_MS = 7L * 24 * 60 * 60 * 1000

    /** A readable path for a picked file, or `null` when it can't be read at all. Slow: not on the main thread. */
    fun file(c: Context, uri: Uri): String? =
        direct(c, uri)?.takeIf { File(it).canRead() } ?: copy(c, uri)

    /** A picked folder's path; only folders on the phone's storage have one. */
    fun folder(uri: Uri): String? {
        if (uri.authority != STORAGE) return null
        return storagePath(DocumentsContract.getTreeDocumentId(uri))
            ?.takeIf { File(it).isDirectory }
    }

    private fun direct(c: Context, uri: Uri): String? = when {
        uri.scheme == "file" -> uri.path
        DocumentsContract.isDocumentUri(c, uri) -> {
            val id = DocumentsContract.getDocumentId(uri)
            when (uri.authority) {
                STORAGE -> storagePath(id)
                DOWNLOADS -> when {
                    id.startsWith("raw:") -> id.removePrefix("raw:")
                    id.startsWith("msf:") -> mediaPath(c, id.removePrefix("msf:"))
                    else -> null
                }
                MEDIA -> mediaPath(c, id.substringAfter(':'))
                else -> null
            }
        }
        uri.authority == MediaStore.AUTHORITY -> dataColumn(c, uri)
        else -> null
    }

    /** "primary:Download/x.pdf" or "1A2B-3C4D:x.pdf". */
    private fun storagePath(id: String): String? {
        val volume = id.substringBefore(':', "")
        val rest = id.substringAfter(':', "")
        if (volume.isEmpty()) return null
        val root = if (volume == "primary") {
            Environment.getExternalStorageDirectory().absolutePath
        } else {
            "/storage/$volume"
        }
        return if (rest.isEmpty()) root else "$root/$rest"
    }

    private fun mediaPath(c: Context, id: String): String? {
        val n = id.toLongOrNull() ?: return null
        return dataColumn(c, ContentUris.withAppendedId(MediaStore.Files.getContentUri("external"), n))
    }

    @Suppress("DEPRECATION") // DATA is readable with All files access
    private fun dataColumn(c: Context, uri: Uri): String? = try {
        c.contentResolver.query(uri, arrayOf(MediaStore.MediaColumns.DATA), null, null, null)?.use {
            if (it.moveToFirst()) it.getString(0) else null
        }
    } catch (e: Exception) {
        null
    }

    private fun copy(c: Context, uri: Uri): String? {
        return try {
            val name = displayName(c, uri) ?: "file"
            val dir = File(outgoing(c), UUID.randomUUID().toString()).apply { mkdirs() }
            val dest = File(dir, name.replace('/', '_'))
            c.contentResolver.openInputStream(uri)?.use { input ->
                dest.outputStream().use { input.copyTo(it) }
            } ?: return null
            dest.absolutePath
        } catch (e: Exception) {
            null
        }
    }

    private fun displayName(c: Context, uri: Uri): String? =
        c.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
            if (it.moveToFirst()) it.getString(0) else null
        }

    private fun outgoing(c: Context) = File(c.cacheDir, "outgoing")

    /** At startup: copies old enough that their transfer can't be retried any more. */
    fun cleanCopies(c: Context) {
        val now = System.currentTimeMillis()
        outgoing(c).listFiles()
            ?.filter { now - it.lastModified() > KEEP_COPIES_MS }
            ?.forEach { it.deleteRecursively() }
    }
}
