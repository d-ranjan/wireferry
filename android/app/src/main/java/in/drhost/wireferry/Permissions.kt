package `in`.drhost.wireferry

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings

/**
 * What the person has to allow: the first start asks for nearby devices, the
 * device list for whatever is still missing (docs/android.md#screens).
 */
enum class Need { NEARBY, NOTIFICATIONS }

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

    /** Whether Android says that the person refused it, but may be asked again. */
    fun refusedOnce(c: Context, need: Need): Boolean =
        activity(c)?.shouldShowRequestPermissionRationale(runtime(need)) ?: false

    /** Once a permission was refused twice, Android only lets the person change it here. */
    fun openAppSettings(c: Context) {
        c.startActivity(
            Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:${c.packageName}"))
        )
    }

    private tailrec fun activity(c: Context): Activity? = when (c) {
        is Activity -> c
        is ContextWrapper -> activity(c.baseContext)
        else -> null
    }

    private fun granted(c: Context, permission: String) =
        c.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED
}
