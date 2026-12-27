package `in`.drhost.wireferry

import android.content.Context
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import android.system.Os
import java.io.FileNotFoundException
import uniffi.wireferry_android.Picked
import uniffi.wireferry_android.PickedException
import uniffi.wireferry_android.PickedReader

/**
 * Reads picked files and folders for the engine while it sends them
 * (docs/android.md#choosing-what-to-send). Called from the engine's threads.
 */
class PickedUris(private val c: Context) : PickedReader {
    override fun describe(uri: String): Picked = orPickedException {
        val u = Uri.parse(uri)
        val name = UriPaths.displayName(c, u) ?: u.lastPathSegment ?: "file"
        if (isFolder(u)) {
            Picked(uri, name, true, 0u, null)
        } else {
            // From the file itself: some apps give no size, or an old one.
            openFile(u).use { file ->
                val stat = Os.fstat(file.fileDescriptor)
                Picked(uri, name, false, stat.st_size.toULong(), stat.st_mtime * 1000)
            }
        }
    }

    override fun list(uri: String): List<Picked> = orPickedException {
        val folder = Uri.parse(uri)
        val children = DocumentsContract.buildChildDocumentsUriUsingTree(folder, DocumentsContract.getDocumentId(folder))
        val columns = arrayOf(
            Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE,
            Document.COLUMN_SIZE, Document.COLUMN_LAST_MODIFIED,
        )
        val cursor = c.contentResolver.query(children, columns, null, null, null)
            ?: throw PickedException.Failed("the folder can't be opened")
        cursor.use {
            // Some apps list a folder in parts. A part looks complete, so it isn't sent.
            if (it.extras?.getBoolean(DocumentsContract.EXTRA_LOADING) == true) {
                throw PickedException.Failed("the folder is still loading")
            }
            val found = mutableListOf<Picked>()
            while (it.moveToNext()) {
                val child = DocumentsContract.buildDocumentUriUsingTree(folder, it.getString(0)).toString()
                val dir = it.getString(2) == Document.MIME_TYPE_DIR
                found += if (dir || (!it.isNull(3) && folder.authority == STORAGE)) {
                    Picked(
                        uri = child,
                        name = it.getString(1) ?: "file",
                        dir = dir,
                        size = if (dir) 0u else it.getLong(3).toULong(),
                        modifiedMs = if (it.isNull(4)) null else it.getLong(4),
                    )
                } else {
                    describe(child)
                }
            }
            found
        }
    }

    override fun open(uri: String): Int = orPickedException { openFile(Uri.parse(uri)).detachFd() }

    private fun openFile(uri: Uri): ParcelFileDescriptor =
        c.contentResolver.openFileDescriptor(uri, "r") ?: throw PickedException.Failed("it can't be opened")

    private fun isFolder(uri: Uri) =
        DocumentsContract.isDocumentUri(c, uri) && c.contentResolver.getType(uri) == Document.MIME_TYPE_DIR

    private inline fun <T> orPickedException(f: () -> T): T = try {
        f()
    } catch (e: PickedException) {
        throw e
    } catch (e: SecurityException) {
        throw PickedException.Gone()
    } catch (e: FileNotFoundException) {
        throw PickedException.Gone()
    } catch (e: Exception) {
        throw PickedException.Failed(e.message ?: e.javaClass.simpleName)
    }

    private companion object {
        /** The phone's own storage: what it lists is read from the files at that moment. */
        const val STORAGE = "com.android.externalstorage.documents"
    }
}
