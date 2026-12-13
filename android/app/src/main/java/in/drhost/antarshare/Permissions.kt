package `in`.drhost.antarshare

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.Settings

/** What the first start asks for, all on one screen (docs/android.md#screens). */
enum class Need(val title: String, val why: String) {
    FILES("All files access", "To save received files to Download and send any file."),
    NEARBY("Nearby devices", "To find the computers on your Wi-Fi."),
    NOTIFICATIONS("Notifications", "To tell you when something arrives."),
}

object Perms {
    fun has(c: Context, need: Need): Boolean = when (need) {
        Need.FILES -> Environment.isExternalStorageManager()
        // Neither exists before Android 13: nothing to ask for there.
        Need.NEARBY -> Build.VERSION.SDK_INT < 33 || granted(c, Manifest.permission.NEARBY_WIFI_DEVICES)
        Need.NOTIFICATIONS -> Build.VERSION.SDK_INT < 33 || granted(c, Manifest.permission.POST_NOTIFICATIONS)
    }

    fun missing(c: Context): List<Need> = Need.entries.filter { !has(c, it) }

    /** The runtime permission behind it; `null` for All files access, a settings screen. */
    fun runtime(need: Need): String? = when (need) {
        Need.FILES -> null
        Need.NEARBY -> Manifest.permission.NEARBY_WIFI_DEVICES
        Need.NOTIFICATIONS -> Manifest.permission.POST_NOTIFICATIONS
    }

    fun openAllFilesSettings(c: Context) {
        c.startActivity(
            Intent(
                Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                Uri.parse("package:${c.packageName}"),
            )
        )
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
