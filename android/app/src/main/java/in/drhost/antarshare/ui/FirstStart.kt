package `in`.drhost.antarshare.ui

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import `in`.drhost.antarshare.Need
import `in`.drhost.antarshare.Perms

/**
 * One screen, one Allow: All files access first (a settings page), then
 * the system's own dialogs for the rest, then done whatever was answered.
 * The devices screen says later what is still missing.
 */
@Composable
fun FirstStart(resumed: Int, onDone: () -> Unit) {
    val c = LocalContext.current
    val missing = remember(resumed) { Perms.missing(c) }
    // Set while the All files access page is open.
    var inSettings by remember { mutableStateOf(false) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        onDone()
    }
    val askTheRest = {
        val runtime = Perms.missing(c).mapNotNull { Perms.runtime(it) }
        if (runtime.isEmpty()) onDone() else ask.launch(runtime.toTypedArray())
    }
    LaunchedEffect(resumed) {
        if (inSettings) {
            inSettings = false
            askTheRest()
        }
    }
    LaunchedEffect(missing) {
        if (missing.isEmpty()) onDone()
    }
    if (missing.isEmpty()) return
    Scaffold { padding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(padding)
                .padding(32.dp),
            verticalArrangement = Arrangement.Center,
        ) {
            Text("To get started, allow", style = MaterialTheme.typography.headlineSmall)
            for (need in missing) {
                Spacer(Modifier.height(20.dp))
                Text(need.title, style = MaterialTheme.typography.titleMedium)
                Text(need.why, style = MaterialTheme.typography.bodyMedium)
            }
            Spacer(Modifier.height(32.dp))
            Button(
                onClick = {
                    if (Need.FILES in missing) {
                        inSettings = true
                        Perms.openAllFilesSettings(c)
                    } else {
                        askTheRest()
                    }
                },
                modifier = Modifier.fillMaxWidth(),
            ) { Text("Allow") }
            TextButton(onClick = onDone, modifier = Modifier.fillMaxWidth()) { Text("Not now") }
        }
    }
}
