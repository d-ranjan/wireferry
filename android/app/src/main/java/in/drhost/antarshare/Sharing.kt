package `in`.drhost.antarshare

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import androidx.core.content.IntentCompat
import kotlinx.coroutines.flow.MutableStateFlow

/** What another app shared with AntarShare, until a device is picked for it. */
object Sharing {
    data class Share(
        val uris: List<Uri>,
        /** Shared text without files: it goes into the chosen chat's message box. */
        val text: String?,
        /** For the Send to screen: "photo.jpg", "3 files". */
        val label: String,
    )

    val pending = MutableStateFlow<Share?>(null)

    /** Text for a chat's message box, taken once. */
    @Volatile
    private var draft: Pair<String, String>? = null

    fun setDraft(uuid: String, text: String) {
        draft = uuid to text
    }

    fun takeDraft(uuid: String): String? {
        val d = draft ?: return null
        if (d.first != uuid) return null
        draft = null
        return d.second
    }

    /** `null` when the intent isn't a share, or shares nothing. */
    fun from(c: Context, intent: Intent): Share? {
        val uris = when (intent.action) {
            Intent.ACTION_SEND ->
                listOfNotNull(IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java))
            Intent.ACTION_SEND_MULTIPLE ->
                IntentCompat.getParcelableArrayListExtra(intent, Intent.EXTRA_STREAM, Uri::class.java).orEmpty()
            else -> return null
        }
        if (uris.isNotEmpty()) {
            val label = if (uris.size == 1) name(c, uris[0]) ?: "1 file" else "${uris.size} files"
            return Share(uris, null, label)
        }
        val text = intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()?.takeIf { it.isNotBlank() }
            ?: return null
        return Share(emptyList(), text, text.lineSequence().first().take(80))
    }

    private fun name(c: Context, uri: Uri): String? = try {
        c.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
            if (cursor.moveToFirst()) cursor.getString(0) else null
        } ?: uri.lastPathSegment
    } catch (e: Exception) {
        uri.lastPathSegment
    }
}
