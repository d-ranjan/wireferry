package `in`.drhost.wireferry.ui

import androidx.compose.ui.unit.Dp
import androidx.compose.ui.draw.clip
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.Image
import androidx.compose.ui.unit.sp
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.BasicTextField
import `in`.drhost.wireferry.WireFerryService
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.TextField
import androidx.compose.material3.TextButton
import androidx.compose.material3.AlertDialog
import `in`.drhost.wireferry.R
import androidx.compose.ui.res.painterResource
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import android.content.Context
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Badge
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import `in`.drhost.wireferry.Lan
import `in`.drhost.wireferry.Need
import `in`.drhost.wireferry.Perms
import kotlinx.coroutines.delay
import uniffi.wireferry_android.ActionException
import uniffi.wireferry_android.ContactRequestView
import uniffi.wireferry_android.DeviceView
import uniffi.wireferry_android.HomeView
import uniffi.wireferry_android.StatusView
import uniffi.wireferry_android.ItemView
import uniffi.wireferry_android.TransferStatus
import uniffi.wireferry_android.Version

/** The device list: this phone, warnings, being found, requests, devices. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Devices(resumed: Int, onOpen: (String) -> Unit, onSettings: () -> Unit) {
    val c = LocalContext.current
    val state by Lan.state.collectAsState()
    val home = state.home
    val missing = remember(resumed) { Perms.missing(c) }
    // "Search devices", above the list as on the PC.
    var filter by rememberSaveable { mutableStateOf("") }
    var quitting by remember { mutableStateOf(false) }
    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        AppLogo(34.dp)
                        if (home != null) {
                            Spacer(Modifier.width(12.dp))
                            Column {
                                Text(home.name, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                OwnStatus(home)
                            }
                        }
                    }
                },
                actions = {
                    IconButton(onClick = onSettings) {
                        Icon(painterResource(R.drawable.ic_settings), contentDescription = "Settings")
                    }
                    IconButton(onClick = { quitting = true }) {
                        Icon(painterResource(R.drawable.ic_power), contentDescription = "Quit WireFerry")
                    }
                },
            )
        },
    ) { padding ->
        val words = filter.trim().lowercase()
        val shown = if (words.isEmpty()) state.devices else state.devices.filter { it.name.lowercase().contains(words) }
        Column(Modifier.fillMaxSize().padding(padding)) {
        ListSearch(filter, "Search devices") { filter = it }
        FasterTip(ready = home?.runningTransfers == 0u && state.devices.any { it.online })
        LazyColumn(Modifier.fillMaxSize()) {
            if (words.isEmpty()) {
                items(missing) { need -> MissingBanner(need) }
                items(home?.warnings ?: emptyList()) { warning -> Banner(warning, error = true) }
                if (home != null && home.onlyContacts) {
                    item { Findable(home.findableSeconds != null) }
                }
                items(state.requests.filter { it.incoming }) { r -> RequestCard(r) }
            }
            if (state.devices.isEmpty()) {
                item { NoDevices() }
            } else if (shown.isEmpty()) {
                item {
                    Text(
                        "No matching devices",
                        modifier = Modifier.padding(24.dp),
                        style = MaterialTheme.typography.bodyLarge,
                    )
                }
            }
            // Contacts first, then everyone else, as on the PC.
            val (mine, others) = shown.partition { it.inContacts }
            val othersTitle = if (mine.isEmpty()) "On the network" else "Others on the network"
            for ((title, group) in listOf("Contacts" to mine, othersTitle to others)) {
                if (group.isEmpty()) continue
                item(key = "group:$title") { GroupTitle(title, group.count { it.online }) }
                items(group, key = { it.uuid }) { device ->
                    DeviceRow(device, onClick = { onOpen(device.uuid) })
                    RowLine()
                }
            }
        }
        }
    }
    if (quitting) QuitDialog(onClose = { quitting = false })
}

/** Devices show up within seconds; after that, what to do on the other one. */
@Composable
private fun NoDevices() {
    val context = LocalContext.current
    var waited by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        delay(5000)
        waited = true
    }
    Column(Modifier.padding(24.dp)) {
        Text("Looking for devices on your Wi-Fi…", style = MaterialTheme.typography.bodyLarge)
        if (waited) {
            Spacer(Modifier.height(12.dp))
            Text(
                "Open WireFerry on the other phone or computer too, on the same Wi-Fi. If it isn't installed there yet, get it here:",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            TextButton(
                onClick = { openLink(context, "https://wireferry.drhost.in/") },
                contentPadding = PaddingValues(0.dp),
            ) { Text("wireferry.drhost.in") }
        }
    }
}

/** WireFerry's icon: its two layers, cut to the PC icon's rounded square. */
@Composable
internal fun AppLogo(size: Dp) {
    Box(
        Modifier
            .size(size)
            .clip(RoundedCornerShape(size * 0.22f))
            .background(chatColors().accent)
            .semantics { contentDescription = "WireFerry" },
        contentAlignment = Alignment.Center,
    ) {
        Image(
            painterResource(R.drawable.ic_launcher_foreground),
            contentDescription = null,
            modifier = Modifier.requiredSize(size * 1.5f),
        )
    }
}

/** As on the PC: under the name and the text, not under the avatar. */
@Composable
internal fun RowLine() {
    Box(
        Modifier
            .fillMaxWidth()
            .padding(start = 72.dp)
            .height(1.dp)
            .background(chatColors().line)
    )
}

/** A search field in a top bar (the chat's search). */
@Composable
internal fun SearchField(text: String, placeholder: String, onChange: (String) -> Unit) {
    val focus = remember { FocusRequester() }
    TextField(
        value = text,
        onValueChange = onChange,
        placeholder = { Text(placeholder) },
        singleLine = true,
        colors = TextFieldDefaults.colors(
            focusedContainerColor = Color.Transparent,
            unfocusedContainerColor = Color.Transparent,
            focusedIndicatorColor = Color.Transparent,
            unfocusedIndicatorColor = Color.Transparent,
        ),
        modifier = Modifier.fillMaxWidth().focusRequester(focus),
    )
    LaunchedEffect(Unit) { focus.requestFocus() }
}

/** The PC's search field above the device list: a rounded field with a magnifier, and ✕ to clear. */
@Composable
private fun ListSearch(text: String, placeholder: String, onChange: (String) -> Unit) {
    val colors = chatColors()
    val focus = LocalFocusManager.current
    Row(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp, vertical = 6.dp)
            .height(42.dp)
            .background(colors.field, RoundedCornerShape(21.dp))
            .padding(start = 14.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(painterResource(R.drawable.ic_search), contentDescription = null, tint = colors.sub, modifier = Modifier.size(20.dp))
        Spacer(Modifier.width(12.dp))
        Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
            if (text.isEmpty()) Text(placeholder, color = colors.sub, fontSize = 15.sp)
            BasicTextField(
                value = text,
                onValueChange = onChange,
                singleLine = true,
                textStyle = TextStyle(color = colors.text, fontSize = 15.sp),
                cursorBrush = SolidColor(colors.accent),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(onSearch = { focus.clearFocus() }),
                modifier = Modifier.fillMaxWidth().semantics { contentDescription = placeholder },
            )
        }
        if (text.isNotEmpty()) {
            IconButton(onClick = { onChange(""); focus.clearFocus() }) {
                Icon(painterResource(R.drawable.ic_close), contentDescription = "Clear", tint = colors.sub, modifier = Modifier.size(18.dp))
            }
        }
    }
}

/** Always asked, as on the PC; says which transfers would stop. */
@Composable
private fun QuitDialog(onClose: () -> Unit) {
    val c = LocalContext.current
    val text = remember { Lan.engine?.quitText() ?: "" }
    AlertDialog(
        onDismissRequest = onClose,
        title = { Text("Quit WireFerry?") },
        text = { Text(text) },
        confirmButton = {
            TextButton(onClick = { onClose(); WireFerryService.quit(c) }) { Text("Quit") }
        },
        dismissButton = { TextButton(onClick = onClose) { Text("Cancel") } },
    )
}

@Composable
private fun GroupTitle(title: String, online: Int) {
    Text(
        "$title · $online online".uppercase(),
        modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 16.dp, bottom = 4.dp),
        style = MaterialTheme.typography.labelMedium,
        color = MaterialTheme.colorScheme.primary,
    )
}

@Composable
private fun DeviceRow(d: DeviceView, onClick: () -> Unit) {
    val c = LocalContext.current
    val waiting = (d.last as? ItemView.Transfer)?.v1
        ?.takeIf { it.incoming && it.status == TransferStatus.Waiting }
    ListItem(
        modifier = Modifier.clickable(onClick = onClick),
        headlineContent = { Text(d.name, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        supportingContent = {
            Column {
                Text(subtitle(d), maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (waiting != null) {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedButton(onClick = { act(c) { decide(waiting.id, false) } }) { Text("Decline") }
                        Button(onClick = { act(c) { decide(waiting.id, true) } }) { Text("Accept") }
                    }
                }
            }
        },
        leadingContent = { Avatar(d) },
        trailingContent = {
            Column(horizontalAlignment = Alignment.End) {
                d.lastTime?.let { Text(it, style = MaterialTheme.typography.labelSmall) }
                if (d.unread > 0u) {
                    Badge { Text(if (d.unread > 999u) "999+" else d.unread.toString()) }
                }
            }
        },
    )
}

/** As the PC's device list says it (`contact_subtitle` in app/src/ui/refresh.rs). */
private fun subtitle(d: DeviceView): String {
    if (d.online) {
        when (d.version) {
            Version.OLDER -> return "Has an older WireFerry"
            Version.NEWER -> return "Has a newer WireFerry"
            Version.SAME -> {}
        }
    }
    return when (val last = d.last) {
        null -> if (d.online) "online" else "offline"
        is ItemView.Message -> {
            val m = last.v1
            if (m.deleted) "This message was deleted" else m.text.lineSequence().firstOrNull().orEmpty()
        }
        is ItemView.Transfer -> {
            val t = last.v1
            when {
                t.deleted -> "This message was deleted"
                else -> when (t.status) {
                    TransferStatus.Running -> {
                        val pct = if (t.total > 0u) (t.done * 100u / t.total).toInt() else 100
                        "${t.title} · $pct%"
                    }
                    is TransferStatus.Failed -> "${t.title} failed"
                    TransferStatus.Waiting -> if (t.incoming) "${t.title} · wants to send" else t.title
                    else -> t.title
                }
            }
        }
    }
}

@Composable
internal fun Avatar(d: DeviceView) {
    Box {
        Box(
            modifier = Modifier
                .size(44.dp)
                .background(avatarColor(d.uuid), CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            Text(initials(d.name), color = Color.White, style = MaterialTheme.typography.titleMedium)
        }
        if (d.online) {
            Box(
                modifier = Modifier
                    .align(Alignment.BottomEnd)
                    .size(12.dp)
                    .background(MaterialTheme.colorScheme.surface, CircleShape)
                    .padding(2.dp)
                    .background(Color(0xFF2E9D5B), CircleShape)
                    .semantics { contentDescription = "Online" }
            )
        }
    }
}

private fun initials(name: String): String =
    name.split(' ', '-', '_').filter { it.isNotBlank() }.take(2)
        .joinToString("") { it.first().uppercase() }
        .ifEmpty { "?" }

private val avatarColors = listOf(
    0xFF0097A7, 0xFF3FA3E0, 0xFF9B59D0, 0xFFE8890C, 0xFF2E9D5B, 0xFFE5534B, 0xFF4A7FE0, 0xFFB5835A,
).map { Color(it) }

private fun avatarColor(uuid: String) = avatarColors[Math.floorMod(uuid.hashCode(), avatarColors.size)]

@Composable
private fun MissingBanner(need: Need) {
    val c = LocalContext.current
    val text = when (need) {
        Need.NEARBY -> "Allow nearby devices to find your other devices on your Wi-Fi."
        Need.NOTIFICATIONS -> "Allow notifications to hear when something arrives."
    }
    var refusedBefore by rememberSaveable { mutableStateOf(false) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { allowed ->
        // Refused without a word about it before or after: Android didn't ask.
        if (!allowed && !refusedBefore && !Perms.refusedOnce(c, need)) Perms.openAppSettings(c)
    }
    Banner(text, error = need != Need.NOTIFICATIONS) {
        Button(onClick = {
            refusedBefore = Perms.refusedOnce(c, need)
            ask.launch(Perms.runtime(need))
        }) { Text("Allow") }
    }
}

@Composable
private fun Findable(findable: Boolean) {
    if (findable) {
        Banner("Others on your Wi-Fi can find this device for a few minutes.", error = false) {
            OutlinedButton(onClick = { Lan.engine?.stopFindable() }) { Text("Stop") }
        }
    } else {
        Banner("Only your contacts can see this device.", error = false) {
            Button(onClick = { Lan.engine?.letPeopleFind() }) { Text("Let people find me") }
        }
    }
}

@Composable
private fun RequestCard(r: ContactRequestView) {
    val c = LocalContext.current
    Banner("${r.name} wants to add you to contacts", error = false) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(onClick = { act(c) { answerContact(r.uuid, false) } }) { Text("Decline") }
            Button(onClick = { act(c) { answerContact(r.uuid, true) } }) { Text("Accept") }
        }
    }
}

@Composable
internal fun Banner(text: String, error: Boolean, actions: (@Composable () -> Unit)? = null) {
    val colors = if (error) {
        CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.errorContainer)
    } else {
        CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.secondaryContainer)
    }
    Card(colors = colors, modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp)) {
        Column(Modifier.padding(16.dp)) {
            Text(text, style = MaterialTheme.typography.bodyMedium)
            if (actions != null) {
                Spacer(Modifier.height(8.dp))
                actions()
            }
        }
    }
}

/** An action the engine may refuse, with its reason shown as is; `true` when done. */
internal fun act(c: Context, f: uniffi.wireferry_android.Engine.() -> Unit): Boolean {
    val engine = Lan.engine ?: return false
    return try {
        engine.f()
        true
    } catch (e: ActionException.Refused) {
        Toast.makeText(c, e.reason, Toast.LENGTH_LONG).show()
        false
    } catch (e: ActionException.NotFound) {
        // Gone meanwhile: the next refresh shows it.
        false
    }
}

/** The line under this device's name, as on the PC: "Ready to share". */
@Composable
private fun OwnStatus(home: HomeView) {
    val colors = chatColors()
    val (icon, tint) = when (home.status) {
        StatusView.READY -> R.drawable.ic_wifi to colors.accent
        StatusView.NO_NETWORK -> R.drawable.ic_wifi_off to colors.danger
        StatusView.CANT_RECEIVE -> R.drawable.ic_warning to colors.danger
    }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Icon(painterResource(icon), contentDescription = null, tint = tint, modifier = Modifier.size(14.dp))
        Spacer(Modifier.width(5.dp))
        Text(
            home.statusText,
            color = tint,
            style = MaterialTheme.typography.bodySmall,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}
