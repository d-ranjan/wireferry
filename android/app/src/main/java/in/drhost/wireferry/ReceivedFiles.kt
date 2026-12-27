package `in`.drhost.wireferry

import android.content.ContentProviderOperation
import android.content.ContentUris
import android.content.Context
import android.net.Uri
import android.os.Environment
import android.os.ParcelFileDescriptor
import android.provider.MediaStore
import android.provider.MediaStore.MediaColumns
import android.util.Log
import android.webkit.MimeTypeMap
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import uniffi.wireferry_android.FileRegister
import uniffi.wireferry_android.PickedException

/**
 * Adds received files to Android's list many at a time, which is much faster
 * than creating each by its path (docs/android.md#receiving). Called from the
 * engine's threads.
 */
class ReceivedFiles(private val c: Context) : FileRegister {
    private val writing = ConcurrentHashMap<Int, ParcelFileDescriptor>()

    @Suppress("DEPRECATION") // the engine works with plain paths
    private val storage = Environment.getExternalStorageDirectory()

    override fun register(paths: List<String>): List<String?> = try {
        add(paths)
    } catch (e: Exception) {
        if (paths.size > 50) {
            // Long names can make it more than Android takes at once.
            paths.chunked(paths.size / 2 + 1).flatMap { register(it) }
        } else {
            Log.w(TAG, "couldn't register files", e)
            paths.map { null }
        }
    }

    private fun add(paths: List<String>): List<String?> {
        val operations = paths.map { path ->
            val file = File(path)
            ContentProviderOperation.newInsert(LIST)
                .withValue(MediaColumns.DISPLAY_NAME, file.name)
                .withValue(MediaColumns.RELATIVE_PATH, file.parentFile!!.relativeTo(storage).path + "/")
                .withValue(MediaColumns.MIME_TYPE, mimeType(file))
                // One it refuses doesn't stop the others.
                .withExceptionAllowed(true)
                .build()
        }
        val ids = c.contentResolver.applyBatch(MediaStore.AUTHORITY, ArrayList(operations))
            .map { result -> result.uri?.let(ContentUris::parseId) }
        // Android can have changed a name (a hidden file, one that is taken).
        val names = HashMap<Long, String>()
        val known = ids.filterNotNull()
        if (known.isNotEmpty()) {
            val where = "${MediaColumns._ID} IN (${known.joinToString()})"
            @Suppress("DEPRECATION")
            val columns = arrayOf(MediaColumns._ID, MediaColumns.DATA)
            c.contentResolver.query(LIST, columns, where, null, null)?.use {
                while (it.moveToNext()) names[it.getLong(0)] = it.getString(1)
            }
        }
        val used = HashSet<Long>()
        val uris = ids.mapIndexed { i, id ->
            if (id != null && names[id] == paths[i] && used.add(id)) uri(id).toString() else null
        }
        val wrong = known.filter { it !in used }.distinct()
        if (wrong.isNotEmpty()) {
            c.contentResolver.delete(LIST, "${MediaColumns._ID} IN (${wrong.joinToString()})", null)
        }
        return uris
    }

    override fun create(uri: String): Int = try {
        val file = c.contentResolver.openFileDescriptor(Uri.parse(uri), "w")
            ?: throw PickedException.Failed("it can't be created")
        writing[file.fd] = file
        file.fd
    } catch (e: PickedException) {
        throw e
    } catch (e: Exception) {
        throw PickedException.Failed(e.message ?: e.javaClass.simpleName)
    }

    override fun finish(fd: Int) {
        try {
            writing.remove(fd)?.close()
        } catch (e: Exception) {
            Log.w(TAG, "couldn't close a received file", e)
        }
    }

    /** Only files that don't exist: deleting an entry deletes its file too. */
    override fun forget(paths: List<String>) {
        try {
            for (part in paths.filter { !File(it).exists() }.chunked(100)) {
                @Suppress("DEPRECATION")
                val where = "${MediaColumns.DATA} IN (${part.joinToString { "?" }})"
                c.contentResolver.delete(LIST, where, part.toTypedArray())
            }
        } catch (e: Exception) {
            Log.w(TAG, "couldn't take files out of the list", e)
        }
    }

    private fun uri(id: Long) = ContentUris.withAppendedId(LIST, id)

    private fun mimeType(file: File) =
        MimeTypeMap.getSingleton().getMimeTypeFromExtension(file.extension.lowercase()) ?: "application/octet-stream"

    private companion object {
        const val TAG = "WireFerry"

        /** Takes files of any type, in Download and Documents. */
        val LIST: Uri = MediaStore.Files.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
    }
}
