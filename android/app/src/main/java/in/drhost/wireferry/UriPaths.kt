package `in`.drhost.wireferry

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Environment
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.system.Os
import android.system.OsConstants
import java.io.File
import java.util.UUID
import uniffi.wireferry_android.canSaveIn

/**
 * What was picked, shared or pasted, as the engine takes it for sending: its
 * content URI, read through [PickedUris], or the path of a copy when it
 * can't be read that way (docs/android.md#choosing-what-to-send).
 */
object UriPaths {
    private const val STORAGE = "com.android.externalstorage.documents"

    /** Copies and read access older than this end at startup (as long as a failed transfer is kept). */
    private const val KEEP_MS = 7L * 24 * 60 * 60 * 1000

    /** One per file, `null` for those that can't be read at all. Slow: not on the main thread. */
    fun files(c: Context, uris: List<Uri>): List<String?> {
        keepAccess(c, uris)
        return uris.map { uri ->
            when {
                uri.scheme == "file" -> uri.path?.takeIf { File(it).canRead() }
                DocumentsContract.isTreeUri(uri) -> folder(c, uri)
                readsDirectly(c, uri) -> uri.toString()
                else -> copy(c, uri)
            }
        }
    }

    /** A picked folder; `null` when it can't be read. Slow: not on the main thread. */
    fun folder(c: Context, tree: Uri): String? = try {
        keepAccess(c, listOf(tree))
        // The folder itself, as a document that can be asked about like any other.
        val id = if (DocumentsContract.isDocumentUri(c, tree)) {
            DocumentsContract.getDocumentId(tree)
        } else {
            DocumentsContract.getTreeDocumentId(tree)
        }
        val uri = DocumentsContract.buildDocumentUriUsingTree(tree, id)
        uri.toString().takeIf { c.contentResolver.getType(uri) == DocumentsContract.Document.MIME_TYPE_DIR }
    } catch (e: Exception) {
        null
    }

    /** A picked folder's path, for saving files in it; `null` where Android doesn't let the app save any. */
    fun folderPath(uri: Uri): String? {
        val id = DocumentsContract.getTreeDocumentId(uri)
        // "primary:Download/Trip"
        if (uri.authority != STORAGE || !id.startsWith("primary:")) return null
        val root = Environment.getExternalStorageDirectory().absolutePath
        return "$root/${id.substringAfter(':')}"
            .takeIf { canSaveIn(root, it) && File(it).isDirectory }
    }

    /**
     * So that sending goes on after the app is swiped away, and can be
     * retried. What the pickers give can be kept for good; anything else
     * (shared, pasted) is passed to the service, which outlives the screen.
     */
    private fun keepAccess(c: Context, uris: List<Uri>) {
        val others = uris.filter { it.scheme == "content" }.filterNot { uri ->
            try {
                c.contentResolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
                true
            } catch (e: SecurityException) {
                false
            }
        }
        // An intent has room for some hundreds.
        others.chunked(200).forEach { WireFerryService.keepAccess(c, it) }
    }

    /** A real file, whose size is known and which can be read from anywhere (for resuming). */
    private fun readsDirectly(c: Context, uri: Uri): Boolean = try {
        c.contentResolver.openFileDescriptor(uri, "r")?.use {
            Os.lseek(it.fileDescriptor, 0, OsConstants.SEEK_SET)
            OsConstants.S_ISREG(Os.fstat(it.fileDescriptor).st_mode)
        } ?: false
    } catch (e: Exception) {
        false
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

    fun displayName(c: Context, uri: Uri): String? =
        c.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
            if (it.moveToFirst()) it.getString(0) else null
        }

    private fun outgoing(c: Context) = File(c.cacheDir, "outgoing")

    /** At startup: what belongs to transfers that can't be resumed any more. */
    fun clean(c: Context) {
        val now = System.currentTimeMillis()
        outgoing(c).listFiles()
            ?.filter { now - it.lastModified() > KEEP_MS }
            ?.forEach { it.deleteRecursively() }
        c.contentResolver.persistedUriPermissions
            .filter { now - it.persistedTime > KEEP_MS }
            .forEach {
                try {
                    c.contentResolver.releasePersistableUriPermission(it.uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
                } catch (e: SecurityException) {
                    // Android took it back already.
                }
            }
    }
}
