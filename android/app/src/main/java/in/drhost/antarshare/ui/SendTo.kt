package `in`.drhost.antarshare.ui

import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import `in`.drhost.antarshare.Lan
import `in`.drhost.antarshare.R
import `in`.drhost.antarshare.Sharing
import `in`.drhost.antarshare.UriPaths
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.antarshare_android.DeviceView

/** Where to send what another app shared (docs/android.md#screens). */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SendTo(share: Sharing.Share) {
    val c = LocalContext.current
    val state by Lan.state.collectAsState()
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    val cancel = { Sharing.pending.value = null }

    fun pick(device: DeviceView) {
        val why = device.cannotSend
        if (why != null) {
            Toast.makeText(c, why, Toast.LENGTH_LONG).show()
            return
        }
        val text = share.text
        if (text != null) {
            Sharing.setDraft(device.uuid, text)
            Sharing.pending.value = null
            Lan.openChat(c, device.uuid)
            return
        }
        busy = true
        scope.launch {
            // Copying what has no path can take a while.
            val paths = withContext(Dispatchers.IO) { share.uris.map { UriPaths.file(c, it) } }
            val found = paths.filterNotNull()
            if (found.size < paths.size) {
                Toast.makeText(c, "Some files couldn't be read", Toast.LENGTH_LONG).show()
            }
            if (found.isNotEmpty()) act(c) { sendFiles(device.uuid, found) }
            busy = false
            Sharing.pending.value = null
            Lan.openChat(c, device.uuid)
        }
    }

    BackHandler(enabled = !busy) { cancel() }
    Scaffold(
        topBar = {
            TopAppBar(
                navigationIcon = {
                    IconButton(onClick = cancel, enabled = !busy) {
                        Icon(painterResource(R.drawable.ic_close), contentDescription = "Cancel")
                    }
                },
                title = {
                    Column {
                        Text("Send to")
                        Text(
                            share.label,
                            style = MaterialTheme.typography.bodySmall,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                },
            )
        },
    ) { padding ->
        Box(Modifier.fillMaxSize().padding(padding)) {
            // Those it can go to first, each group in the list's order.
            val devices = state.devices.sortedBy { it.cannotSend != null }
            if (devices.isEmpty()) {
                Text(
                    "Looking for devices on your Wi-Fi…",
                    modifier = Modifier.padding(24.dp),
                    style = MaterialTheme.typography.bodyLarge,
                )
            }
            LazyColumn(Modifier.fillMaxSize()) {
                items(devices, key = { it.uuid }) { device ->
                    val why = device.cannotSend
                    ListItem(
                        modifier = Modifier
                            .clickable(enabled = !busy) { pick(device) }
                            .alpha(if (why == null) 1f else 0.5f),
                        headlineContent = { Text(device.name, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                        supportingContent = {
                            Text(why ?: if (device.inContacts) "Contact" else "Online", maxLines = 1)
                        },
                        leadingContent = { Avatar(device) },
                    )
                    HorizontalDivider()
                }
            }
            if (busy) CircularProgressIndicator(Modifier.align(Alignment.Center))
        }
    }
}
