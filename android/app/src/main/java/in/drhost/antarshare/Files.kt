package `in`.drhost.antarshare

import android.content.Context
import android.content.Intent
import android.os.Environment
import android.provider.DocumentsContract
import android.webkit.MimeTypeMap
import android.widget.Toast
import androidx.core.content.FileProvider
import java.io.File

/** Opening what was received (docs/android.md#opening-received-files). */
object Files {
    /** A file another app can open safely; anything else is shown in its folder. */
    fun open(c: Context, path: String, opensSafely: Boolean) {
        val f = File(path)
        when {
            f.isDirectory -> showFolder(c, f)
            f.isFile && opensSafely -> view(c, f)
            f.isFile -> showFolder(c, f.parentFile ?: f)
            else -> toast(c, "It isn't there any more")
        }
    }

    private fun view(c: Context, f: File) {
        val type = MimeTypeMap.getSingleton()
            .getMimeTypeFromExtension(f.extension.lowercase())
            ?: "*/*"
        try {
            val uri = FileProvider.getUriForFile(c, "${c.packageName}.files", f)
            c.startActivity(
                Intent(Intent.ACTION_VIEW)
                    .setDataAndType(uri, type)
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
            )
        } catch (e: Exception) {
            // No app for this type, or a memory card FileProvider doesn't cover.
            showFolder(c, f.parentFile ?: f)
        }
    }

    /** The system Files app at that folder, where it can; otherwise where it is. */
    /** In the phone's Files app; made first if it isn't there yet. */
    fun openFolder(c: Context, path: String) {
        val dir = File(path)
        dir.mkdirs()
        showFolder(c, dir)
    }

    private fun showFolder(c: Context, dir: File) {
        val root = Environment.getExternalStorageDirectory().absolutePath
        val rel = dir.absolutePath.removePrefix(root).trimStart('/')
        try {
            val uri = DocumentsContract.buildDocumentUri(
                "com.android.externalstorage.documents", "primary:$rel"
            )
            c.startActivity(
                Intent(Intent.ACTION_VIEW)
                    .setDataAndType(uri, DocumentsContract.Document.MIME_TYPE_DIR)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            )
        } catch (e: Exception) {
            toast(c, "Saved in $rel")
        }
    }

    private fun toast(c: Context, text: String) = Toast.makeText(c, text, Toast.LENGTH_LONG).show()
}
