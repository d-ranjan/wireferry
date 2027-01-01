package `in`.drhost.wireferry

import android.content.Context
import android.net.wifi.WifiManager
import java.util.Locale
import kotlin.math.roundToInt

/**
 * The Wi-Fi this device has joined. Android says nothing about its own
 * hotspot's band, so there is no link then (docs/android.md#screens).
 */
data class WifiLink(val megahertz: Int, val mbps: Int) {
    private val band: String?
        get() = when (megahertz) {
            in 2400..2500 -> "2.4 GHz"
            in 4900..5924 -> "5 GHz"
            in 5925..7125 -> "6 GHz"
            else -> null
        }

    /**
     * "5 GHz, up to 54 MB/s", in the unit transfers show; `null` when Android
     * doesn't know the band. "Up to": a transfer never reaches the link's speed.
     */
    val text: String?
        get() = band?.let { if (mbps > 0) "$it, up to ${megabytes()} MB/s" else it }

    private fun megabytes(): String {
        val speed = mbps / 8.0
        return if (speed < 10) String.format(Locale.ROOT, "%.1f", speed) else speed.roundToInt().toString()
    }

    companion object {
        fun read(c: Context): WifiLink? {
            // Still filled in for the band and speed; only the network's name needs location.
            @Suppress("DEPRECATION")
            val info = c.getSystemService(WifiManager::class.java)?.connectionInfo ?: return null
            if (info.frequency <= 0) return null
            // The current speed falls to almost nothing while nothing is sent.
            val best = info.maxSupportedTxLinkSpeedMbps.takeIf { it > 0 } ?: info.linkSpeed
            return WifiLink(info.frequency, best)
        }

        /** On 2.4 GHz, with a device that could use 5 GHz. */
        fun couldBeFaster(c: Context): Boolean {
            val link = read(c) ?: return false
            return link.megahertz in 2400..2500 && c.getSystemService(WifiManager::class.java).is5GHzBandSupported
        }
    }
}
