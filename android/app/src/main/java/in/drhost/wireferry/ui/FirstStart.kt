package `in`.drhost.wireferry.ui

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import `in`.drhost.wireferry.Need
import `in`.drhost.wireferry.Perms
import `in`.drhost.wireferry.R

/**
 * What the app is, and the one thing it can't do without: finding devices.
 * Then done, whatever was answered: the device list asks for what is missing.
 */
@Composable
fun FirstStart(resumed: Int, onDone: () -> Unit) {
    val c = LocalContext.current
    val allowed = remember(resumed) { Perms.has(c, Need.NEARBY) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        onDone()
    }
    LaunchedEffect(allowed) {
        if (allowed) onDone()
    }
    if (allowed) return
    // A phone held sideways.
    val short = LocalConfiguration.current.screenHeightDp < 480
    Scaffold { padding ->
        Column(Modifier.fillMaxSize().padding(padding).padding(horizontal = 32.dp, vertical = 16.dp)) {
            Column(
                Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState()),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Spacer(Modifier.height(if (short) 0.dp else 56.dp))
                AppLogo(if (short) 48.dp else 88.dp)
                Spacer(Modifier.height(if (short) 8.dp else 20.dp))
                Text("WireFerry", style = MaterialTheme.typography.headlineMedium)
                Spacer(Modifier.height(if (short) 0.dp else 8.dp))
                Text(
                    "Messages and files between your devices, over your own Wi-Fi.",
                    style = MaterialTheme.typography.bodyLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                )
            }
            Row(Modifier.padding(vertical = if (short) 12.dp else 24.dp), verticalAlignment = Alignment.CenterVertically) {
                Icon(
                    painterResource(R.drawable.ic_wifi),
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(28.dp),
                )
                Spacer(Modifier.width(16.dp))
                Column {
                    Text("Allow nearby devices", style = MaterialTheme.typography.titleMedium)
                    Text("To find your other devices on your Wi-Fi.", style = MaterialTheme.typography.bodyMedium)
                }
            }
            Button(
                onClick = { ask.launch(Perms.runtime(Need.NEARBY)) },
                modifier = Modifier.fillMaxWidth(),
            ) { Text("Allow") }
            TextButton(onClick = onDone, modifier = Modifier.fillMaxWidth()) { Text("Not now") }
        }
    }
}
