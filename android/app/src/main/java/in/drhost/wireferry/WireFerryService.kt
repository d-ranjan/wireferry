package `in`.drhost.wireferry

import android.app.Service
import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.os.Process
import android.util.Log

/**
 * Keeps the engine reachable while the app is open, and after it is closed
 * while a transfer runs (docs/android.md#background-wi-fi-and-the-service).
 * Swiping the app away, or Quit in its notification, ends the process once
 * nothing runs, so the phone leaves the PCs' lists.
 */
class WireFerryService : Service() {
    private var multicast: WifiManager.MulticastLock? = null
    private var wifi: WifiManager.WifiLock? = null
    private var wake: PowerManager.WakeLock? = null
    private var taskRemoved = false
    private var shown: Notify.Running? = null
    /** Progress isn't announced as a change: read again every second while something runs. */
    private val tick = Runnable { updateNow() }

    override fun onCreate() {
        super.onCreate()
        startForeground(
            Notify.SERVICE_ID,
            Notify.service(this, Notify.running(emptyList()) { it }),
            ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE,
        )
        // Without it many phones drop broadcast packets: no discovery.
        multicast = getSystemService(WifiManager::class.java)
            .createMulticastLock("WireFerry:discovery")
            .apply {
                setReferenceCounted(false)
                acquire()
            }
        instance = this
        Lan.start(this)
        updateNow()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_QUIT) quit()
        return START_NOT_STICKY
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        taskRemoved = true
        updateNow()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onDestroy() {
        main.removeCallbacks(tick)
        instance = null
        releaseTransferLocks()
        multicast?.release()
        super.onDestroy()
    }

    private fun updateNow() {
        main.removeCallbacks(tick)
        val transfers = Lan.engine?.running() ?: emptyList()
        val running = transfers.size
        if (running > 0) holdTransferLocks() else releaseTransferLocks()
        val names = Lan.state.value.devices.associate { it.uuid to it.name }
        val r = Notify.running(transfers) { names[it] ?: "another device" }
        if (r != shown) {
            shown = r
            Notify.updateService(this, r)
        }
        if (taskRemoved && running == 0) {
            quit()
            return
        }
        if (running > 0) main.postDelayed(tick, 1000)
    }

    /** So the screen turning off doesn't slow or stop a transfer. */
    private fun holdTransferLocks() {
        if (wake == null) {
            wake = getSystemService(PowerManager::class.java)
                .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "WireFerry:transfer")
                .apply { acquire() }
        }
        if (wifi == null) {
            @Suppress("DEPRECATION") // LOW_LATENCY only works with the screen on
            wifi = getSystemService(WifiManager::class.java)
                .createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "WireFerry:transfer")
                .apply { acquire() }
        }
    }

    private fun releaseTransferLocks() {
        wake?.takeIf { it.isHeld }?.release()
        wake = null
        wifi?.takeIf { it.isHeld }?.release()
        wifi = null
    }

    private fun quit() {
        Lan.engine?.quit()
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
        // The engine can't be restarted in this process; the next start is a new one.
        Process.killProcess(Process.myPid())
    }

    companion object {
        const val ACTION_QUIT = "in.drhost.wireferry.QUIT"
        private const val ACTION_KEEP_ACCESS = "in.drhost.wireferry.KEEP_ACCESS"

        @Volatile
        private var instance: WireFerryService? = null
        private val main = Handler(Looper.getMainLooper())

        fun start(c: Context) {
            c.startForegroundService(Intent(c, WireFerryService::class.java))
        }

        /** Quit in the app: the same as Quit in the notification. */
        fun quit(c: Context) {
            c.startService(Intent(c, WireFerryService::class.java).setAction(ACTION_QUIT))
        }

        /** Lets the service, and so the app without its screen, read these too. */
        fun keepAccess(c: Context, uris: List<Uri>) {
            val clip = ClipData.newRawUri(null, uris.first())
            uris.drop(1).forEach { clip.addItem(ClipData.Item(it)) }
            try {
                c.startService(
                    Intent(c, WireFerryService::class.java)
                        .setAction(ACTION_KEEP_ACCESS)
                        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                        .apply { clipData = clip }
                )
            } catch (e: RuntimeException) {
                // They can still be read while the screen that got them is open.
                Log.w("WireFerry", "couldn't keep access to shared files", e)
            }
        }

        /** After the engine changed: locks, notification, ending. */
        fun update() {
            main.post { instance?.updateNow() }
        }
    }
}
