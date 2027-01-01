package `in`.drhost.wireferry.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.dp
import `in`.drhost.wireferry.R
import `in`.drhost.wireferry.WifiLink
import kotlinx.coroutines.delay

/** Seen, or closed, since the app was started; not kept after that. */
private var seen by mutableStateOf(false)

/**
 * Suggests 5 GHz before files are sent: above the device list once another
 * device is online, while this one is on 2.4 GHz. Not during a transfer, which
 * switching would interrupt. Goes by itself, and comes once per start of the
 * app (docs/android.md#screens).
 */
@Composable
fun FasterTip(ready: Boolean) {
    val c = LocalContext.current
    val slow = remember(ready) { WifiLink.couldBeFaster(c) }
    val show = !seen && slow && ready
    LaunchedEffect(show) {
        if (show) {
            delay(SHOWN_MS)
            seen = true
        }
    }
    AnimatedVisibility(show) {
        // 433 Mbps against 72 Mbps: what one antenna gets on ordinary Wi-Fi (802.11ac, 802.11n).
        TipCard("Files go up to 6 times faster on 5 GHz. Switch your Wi-Fi or hotspot if you can.") { seen = true }
    }
}

/** One line of advice, with its cross on the right. */
@Composable
private fun TipCard(text: String, onClose: () -> Unit) {
    Card(
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.secondaryContainer),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp),
    ) {
        Row(
            Modifier.padding(start = 16.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(painterResource(R.drawable.ic_info), contentDescription = null, modifier = Modifier.size(22.dp))
            Spacer(Modifier.width(12.dp))
            Text(text, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f))
            IconButton(onClick = onClose) {
                Icon(painterResource(R.drawable.ic_close), contentDescription = "Close")
            }
        }
    }
}

private const val SHOWN_MS = 15_000L
