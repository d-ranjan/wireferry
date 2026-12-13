package `in`.drhost.antarshare

import android.content.Context
import android.media.AudioAttributes
import android.media.RingtoneManager

/** Settings → Play a sound: the phone's notification sound. */
object Sound {
    /** False if the phone has none to play. */
    fun play(c: Context): Boolean {
        val uri = RingtoneManager.getDefaultUri(RingtoneManager.TYPE_NOTIFICATION) ?: return false
        val tone = RingtoneManager.getRingtone(c, uri) ?: return false
        tone.audioAttributes = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_NOTIFICATION_COMMUNICATION_INSTANT)
            .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
            .build()
        tone.play()
        return true
    }
}
