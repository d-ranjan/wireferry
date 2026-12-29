package `in`.drhost.wireferry

import android.content.Context
import android.media.MediaScannerConnection
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.util.Log
import android.widget.Toast
import java.io.File
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import uniffi.wireferry_android.Arrival
import uniffi.wireferry_android.ContactRequestView
import uniffi.wireferry_android.ConversationView
import uniffi.wireferry_android.DeviceView
import uniffi.wireferry_android.Engine
import uniffi.wireferry_android.HomeView
import uniffi.wireferry_android.Listener
import uniffi.wireferry_android.PairingView
import uniffi.wireferry_android.Paths

/**
 * The Rust engine, once per process, and what the screens show of it. The
 * views are read again whenever the engine says something changed; the
 * bridge already merges bursts of changes (docs/android.md#threads-and-repaints).
 */
object Lan {
    data class State(
        val home: HomeView? = null,
        val devices: List<DeviceView> = emptyList(),
        val requests: List<ContactRequestView> = emptyList(),
        /** The device whose chat is on screen, and that chat. */
        val open: String? = null,
        val conversation: ConversationView? = null,
        /** Key confirmations going on, or just failed. */
        val pairings: List<PairingView> = emptyList(),
    )

    private val _state = MutableStateFlow(State())
    val state: StateFlow<State> = _state

    @Volatile
    var engine: Engine? = null
        private set

    /** Activities on screen: notifications only while there are none. */
    @Volatile
    var visible = 0

    @Volatile
    private var open: String? = null

    private lateinit var app: Context
    private val main = Handler(Looper.getMainLooper())

    @Synchronized
    fun start(context: Context): Engine {
        engine?.let { return it }
        app = context.applicationContext
        val files = app.filesDir
        @Suppress("DEPRECATION") // a plain path is what the engine takes
        val downloads = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
        val paths = Paths(
            data = files.absolutePath,
            logs = File(files, "logs").absolutePath,
            downloads = downloads.absolutePath,
        )
        val e = uniffi.wireferry_android.start(paths, deviceName(app), listener, PickedUris(app), ReceivedFiles(app), DeviceKey())
        engine = e
        open?.let { e.openConversation(it) }
        refresh()
        Thread { UriPaths.clean(app) }.start()
        return e
    }

    /** The phone's name as the person set it, or its model. */
    private fun deviceName(c: Context): String =
        Settings.Global.getString(c.contentResolver, Settings.Global.DEVICE_NAME)
            ?.takeIf { it.isNotBlank() }
            ?: Build.MODEL

    /** Shows a device's chat; its notification goes, and what is unread gets its divider. */
    fun openChat(c: Context, uuid: String) {
        open = uuid
        engine?.openConversation(uuid)
        Notify.cancel(c, uuid)
        refresh()
    }

    fun closeChat() {
        open = null
        engine?.closeConversation()
        refresh()
    }

    /** From any thread; one at a time, so an older read never replaces a newer one. */
    @Synchronized
    fun refresh() {
        val e = engine
        if (e == null) {
            _state.value = _state.value.copy(open = open)
            return
        }
        val uuid = open
        // What arrives while the chat is on screen is read at once.
        if (uuid != null && visible > 0) e.markSeen(uuid)
        _state.value = State(
            e.home(), e.devices(), e.contactRequests(),
            open = uuid,
            conversation = uuid?.let { e.conversation(it) },
            pairings = e.pairings(),
        )
        val toasts = e.takeToasts()
        if (toasts.isNotEmpty()) {
            main.post { Toast.makeText(app, toasts.joinToString("\n"), Toast.LENGTH_LONG).show() }
        }
    }

    /** Called from the bridge's own thread, never the engine's. */
    private val listener = object : Listener {
        override fun changed() = guard {
            refresh()
            WireFerryService.update()
        }

        override fun arrived(arrival: Arrival) = guard {
            if (visible == 0) {
                Notify.arrival(app, arrival)
                return@guard
            }
            when (arrival) {
                // As on the PC, with the app in front: a sound for new messages and files.
                is Arrival.Message, is Arrival.Transfer -> {
                    if (engine?.settings()?.sound == true) Sound.play(app)
                }
                // As on the PC: the asking device's chat opens under its number.
                is Arrival.Pairing -> main.post { openChat(app, arrival.uuid) }
                is Arrival.Confirmed -> main.post {
                    Toast.makeText(app, "${arrival.name} is confirmed", Toast.LENGTH_SHORT).show()
                }
                else -> {}
            }
        }

        override fun placed(paths: List<String>) = guard {
            // So the gallery and other apps see received files, and forget deleted ones.
            MediaScannerConnection.scanFile(app, paths.toTypedArray(), null, null)
        }
    }

    /** An exception must not cross back into Rust. */
    private inline fun guard(f: () -> Unit) {
        try {
            f()
        } catch (e: Exception) {
            Log.e("WireFerry", "listener failed", e)
        }
    }
}
