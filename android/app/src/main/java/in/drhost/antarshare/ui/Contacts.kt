package `in`.drhost.antarshare.ui

import android.widget.Toast
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import `in`.drhost.antarshare.Lan
import uniffi.antarshare_android.DeviceView

// Contacts, worded as on the PC (ui/chat.slint, ui/dialogs.slint).

/** Neither a contact nor asked yet. */
val DeviceView.canAdd get() = !inContacts && request == null

/** A contact request with this device, above its chat. */
@Composable
fun ContactBanner(device: DeviceView) {
    val r = device.request ?: return
    val c = LocalContext.current
    if (r.incoming) {
        Banner("${device.name} wants to add you to contacts", error = false) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedButton(onClick = { act(c) { answerContact(device.uuid, false) }; Lan.refresh() }) {
                    Text("Decline")
                }
                Button(onClick = { act(c) { answerContact(device.uuid, true) }; Lan.refresh() }) {
                    Text("Accept")
                }
            }
        }
    } else {
        Banner("Waiting for ${device.name} to accept", error = false) {
            OutlinedButton(onClick = { act(c) { withdrawContact(device.uuid) }; Lan.refresh() }) {
                Text("Cancel")
            }
        }
    }
}

/** The other device isn't told. */
@Composable
fun RemoveContactDialog(device: DeviceView, onClose: () -> Unit) {
    val c = LocalContext.current
    AlertDialog(
        onDismissRequest = onClose,
        title = { Text("Remove ${device.name} from contacts?") },
        text = { Text("${device.name} isn't told. You can add each other again later.") },
        confirmButton = {
            TextButton(onClick = {
                onClose()
                Lan.engine?.removeContact(device.uuid)
                Lan.refresh()
                Toast.makeText(c, "${device.name} was removed from contacts", Toast.LENGTH_SHORT).show()
            }) { Text("Remove") }
        },
        dismissButton = { TextButton(onClick = onClose) { Text("Cancel") } },
    )
}
