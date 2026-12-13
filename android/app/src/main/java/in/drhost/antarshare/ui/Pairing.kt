package `in`.drhost.antarshare.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import `in`.drhost.antarshare.Lan
import uniffi.antarshare_android.PairingStep
import uniffi.antarshare_android.PairingView
import uniffi.antarshare_android.Trust

/**
 * Which confirmation to show, as on the PC (App::shown_pairing): the open
 * chat's, otherwise any other still going. A failed one stays until closed.
 */
fun shownPairing(pairings: List<PairingView>, open: String?): PairingView? {
    val showable = pairings.filter { it.step != PairingStep.Confirmed }
    return showable.find { it.uuid == open } ?: showable.firstOrNull()
}

/** Confirming a changed key with a number (docs/android.md#screens), worded as on the PC. */
@Composable
fun PairingDialog(p: PairingView) {
    val c = LocalContext.current
    val name = p.name
    val step = p.step
    // What is typed belongs to one confirmation.
    var typed by remember(p.uuid, p.incoming) { mutableStateOf("") }
    val close = { Lan.engine?.closePairing(p.uuid); Lan.refresh() }
    AlertDialog(
        onDismissRequest = {},
        title = { Text(if (p.incoming) "$name wants to confirm this phone" else "Confirm $name") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                when (step) {
                    PairingStep.Connecting, PairingStep.Checking -> Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                        Text(if (step == PairingStep.Connecting) "Connecting to $name…" else "Checking the number…")
                    }
                    is PairingStep.Showing -> {
                        Text(
                            step.number,
                            modifier = Modifier.fillMaxWidth(),
                            textAlign = TextAlign.Center,
                            style = TextStyle(fontSize = 40.sp, fontWeight = FontWeight.SemiBold, letterSpacing = 2.sp),
                        )
                        Text(
                            "If you know who is asking, tell them this number, for example over the phone. " +
                                "This closes by itself once they have typed it."
                        )
                    }
                    is PairingStep.Typing -> {
                        Text("$name shows a number now. Ask for it, for example over the phone, and type it here.")
                        val focus = remember { FocusRequester() }
                        OutlinedTextField(
                            value = typed,
                            onValueChange = { v ->
                                // Digits and spaces only, checked as soon as all six digits are there.
                                val t = v.filter { it.isDigit() || it == ' ' }.take(7)
                                typed = if (Lan.engine?.submitNumber(p.uuid, t) == true) "" else t
                            },
                            placeholder = {
                                Text(
                                    "000 000",
                                    modifier = Modifier.fillMaxWidth(),
                                    textAlign = TextAlign.Center,
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 24.sp,
                                )
                            },
                            textStyle = TextStyle(textAlign = TextAlign.Center, fontFamily = FontFamily.Monospace, fontSize = 24.sp),
                            singleLine = true,
                            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.NumberPassword),
                            modifier = Modifier.fillMaxWidth().focusRequester(focus),
                        )
                        LaunchedEffect(Unit) { focus.requestFocus() }
                        if (step.wrong) {
                            val left = if (step.triesLeft.toInt() == 1) "1 try left" else "${step.triesLeft} tries left"
                            Text(
                                "That's not the number. $left.",
                                color = MaterialTheme.colorScheme.error,
                                style = MaterialTheme.typography.bodyMedium,
                            )
                        }
                    }
                    is PairingStep.Failed -> Text(step.reason)
                    PairingStep.Confirmed -> {}
                }
            }
        },
        dismissButton = {
            TextButton(onClick = close) {
                Text(
                    when (step) {
                        is PairingStep.Showing -> "Decline"
                        is PairingStep.Failed -> "Close"
                        else -> "Cancel"
                    }
                )
            }
        },
        confirmButton = {
            if (step is PairingStep.Failed) {
                Button(onClick = { act(c) { confirmKey(p.uuid) }; Lan.refresh() }) { Text("Ask again") }
            }
        },
    )
}

/** Above the chat of a device whose key changed, as on the PC. */
@Composable
fun ChangedKeyBanner(uuid: String, name: String, trust: Trust) {
    if (trust != Trust.CHANGED) return
    val c = LocalContext.current
    Banner(
        text = "AntarShare couldn't confirm this is $name. If it was reset, confirm it again before sending anything.",
        error = true,
    ) {
        Button(onClick = { act(c) { confirmKey(uuid) }; Lan.refresh() }) { Text("Confirm again") }
    }
}
