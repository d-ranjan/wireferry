package `in`.drhost.wireferry

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings

/** What the first start asks for, all on one screen (docs/android.md#screens). */
enum class Need(val title: String, val why: String) {
    NEARBY("Nearby devices", "To find the computers on your Wi-Fi."),
    NOTIFICATIONS("Notifications", "To tell you when something arrives."),
}

object Perms {
    fun has(c: Context, need: Need): Boolean = when (need) {
        // Neither exists before Android 13: nothing to ask for there.
        Need.NEARBY -> Build.VERSION.SDK_INT < 33 || granted(c, Manifest.permission.NEARBY_WIFI_DEVICES)
        Need.NOTIFICATIONS -> Build.VERSION.SDK_INT < 33 || granted(c, Manifest.permission.POST_NOTIFICATIONS)
    }

    fun missing(c: Context): List<Need> = Need.entries.filter { !has(c, it) }

    /** The runtime permission behind it. */
    fun runtime(need: Need): String = when (need) {
        Need.NEARBY -> Manifest.permission.NEARBY_WIFI_DEVICES
        Need.NOTIFICATIONS -> Manifest.permission.POST_NOTIFICATIONS
    }

    /** Once a permission was refused, Android only lets the person change it here. */
    fun openAppSettings(c: Context) {
        c.startActivity(
            Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:${c.packageName}"))
        )
    }

    private fun granted(c: Context, permission: String) =
        c.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED
}
