package `in`.drhost.wireferry.ui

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
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import `in`.drhost.wireferry.Perms

/**
 * One screen, one Allow: the system's own dialogs, then done whatever was
 * answered.
 * The devices screen says later what is still missing.
 */
@Composable
fun FirstStart(resumed: Int, onDone: () -> Unit) {
    val c = LocalContext.current
    val missing = remember(resumed) { Perms.missing(c) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        onDone()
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
                onClick = { ask.launch(missing.map { Perms.runtime(it) }.toTypedArray()) },
                modifier = Modifier.fillMaxWidth(),
            ) { Text("Allow") }
            TextButton(onClick = onDone, modifier = Modifier.fillMaxWidth()) { Text("Not now") }
        }
    }
}
