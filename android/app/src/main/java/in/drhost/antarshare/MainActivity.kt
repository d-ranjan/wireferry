package `in`.drhost.antarshare

import android.content.Context
import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.edit
import `in`.drhost.antarshare.ui.Chat
import `in`.drhost.antarshare.ui.Devices
import `in`.drhost.antarshare.ui.FirstStart
import `in`.drhost.antarshare.ui.PairingDialog
import `in`.drhost.antarshare.ui.SendTo
import `in`.drhost.antarshare.ui.Settings
import androidx.compose.runtime.saveable.rememberSaveable
import `in`.drhost.antarshare.ui.shownPairing
import `in`.drhost.antarshare.ui.theme.AntarShareTheme
import kotlinx.coroutines.delay

class MainActivity : ComponentActivity() {
    /** Bumped on every return to the app: permissions may have changed meanwhile. */
    private val resumed = mutableIntStateOf(0)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        // Not again when the activity is recreated (rotation): the chat is already open.
        if (savedInstanceState == null) openFrom(intent)
        setContent {
            AntarShareTheme {
                Root(resumed.intValue)
            }
        }
    }

    /** A notification was tapped while the app was open. */
    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        openFrom(intent)
    }

    /** A notification's chat, or what another app shared. */
    private fun openFrom(intent: Intent?) {
        if (intent == null) return
        intent.getStringExtra(EXTRA_DEVICE)?.let { Lan.openChat(this, it) }
        Sharing.from(this, intent)?.let { Sharing.pending.value = it }
    }

    override fun onStart() {
        super.onStart()
        Lan.visible++
        // Marks the open chat read again, now it shows.
        Lan.refresh()
    }

    override fun onStop() {
        Lan.visible--
        super.onStop()
    }

    override fun onResume() {
        super.onResume()
        resumed.intValue++
    }

    companion object {
        const val EXTRA_DEVICE = "device"
    }
}

@Composable
private fun Root(resumed: Int) {
    val c = LocalContext.current
    val prefs = remember { c.getSharedPreferences("app", Context.MODE_PRIVATE) }
    var asked by remember { mutableStateOf(prefs.getBoolean(ASKED, false)) }
    if (!asked) {
        FirstStart(resumed) {
            prefs.edit { putBoolean(ASKED, true) }
            asked = true
        }
        return
    }
    // Running while the app is open; see AntarShareService.
    LaunchedEffect(Unit) { AntarShareService.start(c) }
    val state by Lan.state.collectAsState()
    // Progress, and devices going offline, aren't announced as changes: read
    // again on a timer while the app shows (like the PC's window, app/src/ui/mod.rs).
    val running = (state.home?.runningTransfers ?: 0u) > 0u
    LaunchedEffect(running) {
        while (true) {
            delay(if (running) 500 else 1000)
            Lan.refresh()
        }
    }
    val open = state.open
    var settings by rememberSaveable { mutableStateOf(false) }
    val share by Sharing.pending.collectAsState()
    val sharing = share
    if (sharing != null) {
        SendTo(sharing)
    } else if (settings && open == null) {
        Settings(onClose = { settings = false })
    } else if (open == null) {
        Devices(resumed, onOpen = { Lan.openChat(c, it) }, onSettings = { settings = true })
    } else {
        BackHandler { Lan.closeChat() }
        Chat(open, onBack = { Lan.closeChat() })
    }
    // Over any screen, like the PC's dialog.
    shownPairing(state.pairings, open)?.let { PairingDialog(it) }
}

private const val ASKED = "first_start_done"
