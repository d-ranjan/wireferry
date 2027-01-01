package `in`.drhost.wireferry.ui

import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.unit.sp
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.foundation.text.BasicTextField
import uniffi.wireferry_android.accents
import uniffi.wireferry_android.AppearanceView
import uniffi.wireferry_android.AccentView
import `in`.drhost.wireferry.ui.theme.PreviewTheme
import `in`.drhost.wireferry.Sound
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.graphics.Color
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.draw.clip
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.clickable
import androidx.compose.foundation.background
import androidx.compose.foundation.Image
import android.net.Uri
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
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
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import `in`.drhost.wireferry.Lan
import `in`.drhost.wireferry.R
import `in`.drhost.wireferry.UriPaths
import `in`.drhost.wireferry.WifiLink
import kotlinx.coroutines.delay
import uniffi.wireferry_android.Keep
import uniffi.wireferry_android.SettingsView
import uniffi.wireferry_android.keepLabel
import uniffi.wireferry_android.version

/** The PC's Settings sections, with its icons and one-line descriptions. */
private enum class Page(val title: String, val blurb: String, val icon: Int) {
    General("General", "Your device and where received files go.", R.drawable.ic_tune),
    Receiving("Receiving", "What happens when someone sends you files.", R.drawable.ic_download),
    Privacy("Privacy", "Who sees this device on the network.", R.drawable.ic_visibility_off),
    Network("Network", "How WireFerry finds devices and receives files.", R.drawable.ic_lan),
    Appearance("Appearance", "Choose how WireFerry looks.", R.drawable.ic_palette),
    About("About", "App information.", R.drawable.ic_info),
}

/**
 * The settings that make sense on a phone (docs/android.md#screens), worded
 * as on the PC: a list of sections, each a page edited and then saved with
 * Save, like the PC's Settings.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Settings(onClose: () -> Unit) {
    var page by rememberSaveable { mutableStateOf<String?>(null) }
    val open = page?.let { Page.valueOf(it) }
    if (open != null) {
        if (open == Page.About) AboutPage(onBack = { page = null })
        else SettingsPage(open, onDone = { page = null })
        return
    }
    BackHandler { onClose() }
    Scaffold(
        topBar = {
            TopAppBar(
                navigationIcon = {
                    IconButton(onClick = onClose) {
                        Icon(painterResource(R.drawable.ic_back), contentDescription = "Back")
                    }
                },
                title = { Text("Settings") },
            )
        },
    ) { padding ->
        LazyColumn(Modifier.fillMaxSize().padding(padding)) {
            items(Page.entries) { p ->
                PageRow(p, onClick = { page = p.name })
                RowLine()
            }
        }
    }
}

@Composable
private fun PageRow(p: Page, onClick: () -> Unit) {
    val colors = chatColors()
    Row(
        Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(horizontal = 16.dp, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier.size(40.dp).background(colors.accent.copy(alpha = 0.14f), CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            Icon(painterResource(p.icon), contentDescription = null, tint = colors.accent, modifier = Modifier.size(22.dp))
        }
        Spacer(Modifier.width(16.dp))
        Column(Modifier.weight(1f)) {
            Text(p.title, style = MaterialTheme.typography.titleMedium)
            Text(p.blurb, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Icon(
            painterResource(R.drawable.ic_chevron_right),
            contentDescription = null,
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/** One section's settings; the others keep their values when it is saved. */
@Composable
private fun SettingsPage(page: Page, onDone: () -> Unit) {
    val c = LocalContext.current
    val saved = remember { Lan.engine?.settings() } ?: return
    var draft by remember { mutableStateOf(saved) }
    // Typed as text; only whole numbers in range can be saved.
    var discovery by remember { mutableStateOf(saved.discoveryPort.toString()) }
    var transfer by remember { mutableStateOf(saved.transferPort.toString()) }
    var announce by remember { mutableStateOf(saved.announceSeconds.toString()) }
    var offline by remember { mutableStateOf(saved.offlineSeconds.toString()) }
    var leaving by remember { mutableStateOf(false) }

    val discoveryPort = port(discovery)
    val transferPort = port(transfer)
    val announceSeconds = number(announce, 1..60)
    val offlineSeconds = number(offline, 2..600)
    val edited = draft.copy(
        discoveryPort = discoveryPort ?: draft.discoveryPort,
        transferPort = transferPort ?: draft.transferPort,
        announceSeconds = announceSeconds ?: draft.announceSeconds,
        offlineSeconds = offlineSeconds ?: draft.offlineSeconds,
    )
    val allValid = discoveryPort != null && transferPort != null && announceSeconds != null && offlineSeconds != null
    val valid = allValid && draft.name.isNotBlank()
    val changed = edited != saved || !allValid
    val back = { if (changed) leaving = true else onDone() }

    val pickFolder = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri: Uri? ->
        if (uri == null) return@rememberLauncherForActivityResult
        val path = UriPaths.folderPath(uri)
        if (path == null) {
            Toast.makeText(c, "Choose a folder inside Download or Documents", Toast.LENGTH_LONG).show()
        } else {
            draft = draft.copy(downloadDir = path)
        }
    }

    BackHandler { back() }
    // Appearance shows its choice at once, as on the PC; leaving without saving undoes it.
    val accents = remember { accents() }
    val previewAccent = accents.find { it.label == draft.accent }?.rgb ?: 0x0097A7u
    PreviewTheme(
        if (page == Page.Appearance) draft.appearance else saved.appearance,
        if (page == Page.Appearance) previewAccent else (accents.find { it.label == saved.accent }?.rgb ?: 0x0097A7u),
    ) {
        PageScaffold(
            title = page.title,
            onBack = back,
            save = {
                TextButton(
                    enabled = changed && valid,
                    onClick = {
                        Lan.engine?.saveSettings(edited)
                        Lan.refresh()
                        onDone()
                    },
                ) { Text("Save") }
            },
        ) {
            when (page) {
                Page.General -> {
                    Field("Device name", "The name other devices see.") {
                        CompactField(draft.name, { draft = draft.copy(name = it) }, ok = true, modifier = Modifier.fillMaxWidth())
                    }
                    SideRow("Save files to", friendlyPath(draft.downloadDir)) {
                        OutlinedButton(onClick = { pickFolder.launch(null) }) {
                            Icon(painterResource(R.drawable.ic_folder_open), contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Change…")
                        }
                    }
                    SideRow("Keep history", "Applies from the next start.") {
                        KeepChoice(draft.keepHistory) { draft = draft.copy(keepHistory = it) }
                    }
                }
                Page.Receiving -> {
                    Toggle("Ask before receiving", "Accept or decline each incoming transfer.", draft.askBeforeReceiving) {
                        draft = draft.copy(askBeforeReceiving = it)
                    }
                    Toggle(
                        "Ask for devices not in contacts",
                        "Always ask before receiving files from a device that isn't one of your contacts.",
                        draft.askUnverified,
                    ) { draft = draft.copy(askUnverified = it) }
                    SoundRow(draft.sound) { draft = draft.copy(sound = it) }
                    Toggle("Replace files with the same name", "Otherwise saved as “name (1)”.", draft.overwrite) {
                        draft = draft.copy(overwrite = it)
                    }
                }
                Page.Privacy -> {
                    Section("Who can see this device")
                    Row(
                        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        ModeTile("Everyone", R.drawable.ic_groups, !draft.onlyContacts, Modifier.weight(1f)) {
                            draft = draft.copy(onlyContacts = false)
                        }
                        ModeTile("Only contacts", R.drawable.ic_contacts, draft.onlyContacts, Modifier.weight(1f)) {
                            draft = draft.copy(onlyContacts = true)
                        }
                    }
                    Text(
                        if (!draft.onlyContacts) {
                            "Every device on this network sees this one and can send it messages and files."
                        } else {
                            "Only your contacts see this device. To everyone else it isn't there, and they can't send it " +
                                "anything. You can still add contacts yourself; when someone else needs to add you, press " +
                                "“Let people find me” above the device list."
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                    )
                }
                Page.Network -> {
                    SideRow("Discovery port", "UDP. The same on every device.") {
                        NumberBox(discovery, discoveryPort != null, "From 1024 to 65535", 5, null) { discovery = it }
                    }
                    SideRow("Transfer port", "TCP. Files are received on this port.") {
                        NumberBox(transfer, transferPort != null, "From 1024 to 65535", 5, null) { transfer = it }
                    }
                    SideRow("Announce every", "How often this device says it's here.") {
                        NumberBox(announce, announceSeconds != null, "From 1 to 60", 2, "s") { announce = it }
                    }
                    SideRow("Show offline after", "Silence before a device is marked offline.") {
                        NumberBox(offline, offlineSeconds != null, "From 2 to 600", 3, "s") { offline = it }
                    }
                }
                Page.Appearance -> {
                    AppearancePage(
                        draft.appearance,
                        draft.accent,
                        accents,
                        onMode = { draft = draft.copy(appearance = it) },
                        onAccent = { draft = draft.copy(accent = it) },
                    )
                }
                Page.About -> {}
            }
        }
    }

    if (leaving) {
        AlertDialog(
            onDismissRequest = { leaving = false },
            title = { Text("Leave without saving?") },
            text = { Text("Your changes to the settings are lost.") },
            confirmButton = { TextButton(onClick = { leaving = false; onDone() }) { Text("Leave") } },
            dismissButton = { TextButton(onClick = { leaving = false }) { Text("Keep editing") } },
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun PageScaffold(
    title: String,
    onBack: () -> Unit,
    save: @Composable () -> Unit,
    content: @Composable () -> Unit,
) {
    Scaffold(
        topBar = {
            TopAppBar(
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(painterResource(R.drawable.ic_back), contentDescription = "Back")
                    }
                },
                title = { Text(title) },
                actions = { save() },
            )
        },
    ) { padding ->
        Column(
            Modifier
                .fillMaxSize()
                .padding(padding)
                .imePadding()
                .verticalScroll(rememberScrollState())
                .padding(top = 8.dp, bottom = 24.dp),
        ) { content() }
    }
}

/** The PC's Appearance: System, Light or Dark, then the accent colour. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun AppearancePage(
    mode: AppearanceView,
    accent: String,
    accents: List<AccentView>,
    onMode: (AppearanceView) -> Unit,
    onAccent: (String) -> Unit,
) {
    val colors = chatColors()
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        ModeTile("System", R.drawable.ic_phone_android, mode == AppearanceView.SYSTEM, Modifier.weight(1f)) { onMode(AppearanceView.SYSTEM) }
        ModeTile("Light", R.drawable.ic_light_mode, mode == AppearanceView.LIGHT, Modifier.weight(1f)) { onMode(AppearanceView.LIGHT) }
        ModeTile("Dark", R.drawable.ic_dark_mode, mode == AppearanceView.DARK, Modifier.weight(1f)) { onMode(AppearanceView.DARK) }
    }
    Text(
        "System follows the device's light/dark setting.",
        style = MaterialTheme.typography.bodySmall,
        color = colors.sub,
        modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
    )
    Spacer(Modifier.height(16.dp))
    Text(
        "Accent colour",
        style = MaterialTheme.typography.bodyLarge,
        modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
    )
    FlowRow(
        Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        for (a in accents) {
            val picked = a.label == accent
            val tint = Color(0xFF000000 or a.rgb.toLong())
            Box(
                Modifier
                    .size(44.dp)
                    .selectable(selected = picked, role = Role.RadioButton, onClick = { onAccent(a.label) })
                    .semantics { contentDescription = a.label },
                contentAlignment = Alignment.Center,
            ) {
                if (picked) Box(Modifier.size(40.dp).border(2.dp, tint, CircleShape))
                Box(Modifier.size(if (picked) 30.dp else 28.dp).background(tint, CircleShape))
                if (picked) {
                    Icon(painterResource(R.drawable.ic_check), contentDescription = null, tint = Color.White, modifier = Modifier.size(18.dp))
                }
            }
        }
    }
}

@Composable
private fun ModeTile(label: String, icon: Int, selected: Boolean, modifier: Modifier, onClick: () -> Unit) {
    val colors = chatColors()
    Column(
        modifier
            .clip(RoundedCornerShape(12.dp))
            .border(if (selected) 2.dp else 1.dp, if (selected) colors.accent else colors.line, RoundedCornerShape(12.dp))
            .selectable(selected = selected, role = Role.RadioButton, onClick = onClick)
            .padding(vertical = 14.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Icon(painterResource(icon), contentDescription = null, tint = if (selected) colors.accent else colors.sub)
        Spacer(Modifier.height(6.dp))
        Text(label, style = MaterialTheme.typography.bodyMedium, color = if (selected) colors.accent else colors.text)
    }
}

private const val SOURCE_CODE = "https://github.com/d-ranjan/wireferry"
private const val FEEDBACK = "$SOURCE_CODE/issues"
private const val LICENCES = "$SOURCE_CODE/blob/master/LICENCES.txt"
private const val PRIVACY_POLICY = "https://wireferry.drhost.in/privacy.html"

/** As the PC's About: the app, then the values someone helping might ask for. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun AboutPage(onBack: () -> Unit) {
    val about = remember { Lan.engine?.about() }
    val name = remember { Lan.engine?.settings()?.name ?: "" }
    val context = LocalContext.current
    var wifi by remember { mutableStateOf(WifiLink.read(context)?.text) }
    // Read again: the device may join another network, or the other band.
    LaunchedEffect(Unit) {
        while (true) {
            delay(2000)
            wifi = WifiLink.read(context)?.text
        }
    }
    BackHandler { onBack() }
    Scaffold(
        topBar = {
            TopAppBar(
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(painterResource(R.drawable.ic_back), contentDescription = "Back")
                    }
                },
                title = { Text("About") },
            )
        },
    ) { padding ->
        Column(
            Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Spacer(Modifier.height(24.dp))
            AppLogo(72.dp)
            Spacer(Modifier.height(12.dp))
            Text("WireFerry", style = MaterialTheme.typography.headlineSmall)
            Text(
                "Version ${about?.version ?: version()}",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.height(6.dp))
            Text(
                "Fast file sharing and messaging on your local network",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 24.dp),
            )
            Spacer(Modifier.height(24.dp))
            if (about != null) {
                AboutRow("Protocol", about.protocol)
                AboutRow("This device", name)
                AboutRow("Device ID", about.deviceId)
                wifi?.let { AboutRow("Wi-Fi", it) }
            }
            LinkRow("Send feedback") { openLink(context, FEEDBACK) }
            LinkRow("Source code") { openLink(context, SOURCE_CODE) }
            LinkRow("Licences") { openLink(context, LICENCES) }
            // Google Play wants the policy to be reachable inside the app.
            LinkRow("Privacy policy") { openLink(context, PRIVACY_POLICY) }
            Spacer(Modifier.height(24.dp))
        }
    }
}

@Composable
private fun AboutRow(label: String, value: String) {
    Column(Modifier.fillMaxWidth()) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(label, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.width(110.dp))
            SelectionContainer(Modifier.weight(1f)) {
                Text(value, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
        HorizontalDivider(color = chatColors().line)
    }
}

@Composable
private fun LinkRow(label: String, onClick: () -> Unit) {
    Column(Modifier.fillMaxWidth().clickable(onClick = onClick)) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(label, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f))
            Icon(
                painterResource(R.drawable.ic_open_link),
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        HorizontalDivider(color = chatColors().line)
    }
}

/** A port the engine uses: 1024 to 65535. */
private fun port(text: String): UShort? = text.toIntOrNull()?.takeIf { it in 1024..65535 }?.toUShort()

private fun number(text: String, range: IntRange): UInt? = text.toIntOrNull()?.takeIf { it in range }?.toUInt()

/** "Download/WireFerry" rather than the whole storage path. */
private fun friendlyPath(path: String): String {
    val primary = "/storage/emulated/0/"
    return if (path.startsWith(primary)) path.removePrefix(primary) else path
}

/** A title over a group of choices, as on the PC: like the other titles, at the same height. */
@Composable
private fun Section(title: String) {
    Text(
        title,
        style = MaterialTheme.typography.bodyLarge,
        modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 8.dp),
    )
}

@Composable
private fun Hint(text: String) {
    Text(text, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
private fun Field(title: String, hint: String?, control: @Composable () -> Unit) {
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Text(title, style = MaterialTheme.typography.bodyLarge)
        if (hint != null) Hint(hint)
        control()
    }
}

/** The whole line switches it. */
@Composable
private fun Toggle(title: String, hint: String, on: Boolean, onChange: (Boolean) -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .toggleable(value = on, role = Role.Switch, onValueChange = onChange)
            .padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.bodyLarge)
            Hint(hint)
        }
        Spacer(Modifier.width(16.dp))
        Switch(checked = on, onCheckedChange = null)
    }
}

/** Title and hint on the left, the control on the right, as in the PC's Settings. */
@Composable
private fun SideRow(title: String, hint: String?, control: @Composable () -> Unit) {
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.bodyLarge)
            if (hint != null) Hint(hint)
        }
        Spacer(Modifier.width(12.dp))
        control()
    }
}

/** The PC's drop-down: the value in a field with an arrow. */
@Composable
private fun KeepChoice(current: Keep, onChange: (Keep) -> Unit) {
    val colors = chatColors()
    var open by remember { mutableStateOf(false) }
    Box {
        Row(
            Modifier
                .width(140.dp)
                .height(40.dp)
                .clip(RoundedCornerShape(8.dp))
                .background(colors.field)
                .border(1.dp, colors.line, RoundedCornerShape(8.dp))
                .clickable(role = Role.DropdownList) { open = true }
                .padding(start = 12.dp, end = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(keepLabel(current), style = MaterialTheme.typography.bodyMedium, maxLines = 1, modifier = Modifier.weight(1f))
            Spacer(Modifier.width(8.dp))
            Icon(painterResource(R.drawable.ic_arrow_down), contentDescription = null, tint = colors.sub, modifier = Modifier.size(20.dp))
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            for (k in Keep.entries) {
                DropdownMenuItem(text = { Text(keepLabel(k)) }, onClick = { open = false; onChange(k) })
            }
        }
    }
}

/**
 * The PC's field: 40 dp tall, rounded, the accent line while typing in it,
 * red while what is typed can't be saved. A unit follows the number.
 */
@Composable
private fun CompactField(
    text: String,
    onChange: (String) -> Unit,
    ok: Boolean,
    modifier: Modifier,
    unit: String? = null,
    number: Boolean = false,
) {
    val colors = chatColors()
    var focused by remember { mutableStateOf(false) }
    val edge = when {
        !ok -> colors.danger
        focused -> colors.accent
        else -> colors.line
    }
    BasicTextField(
        value = text,
        onValueChange = onChange,
        singleLine = true,
        textStyle = TextStyle(color = colors.text, fontSize = 15.sp),
        cursorBrush = SolidColor(colors.accent),
        keyboardOptions = if (number) KeyboardOptions(keyboardType = KeyboardType.Number) else KeyboardOptions.Default,
        // The unit is drawn after the number as part of the text, so it can't be pushed out.
        visualTransformation = if (unit == null) VisualTransformation.None else UnitAfter(unit, colors.sub),
        modifier = modifier.onFocusChanged { focused = it.isFocused },
        decorationBox = { inner ->
            Row(
                Modifier
                    .height(40.dp)
                    .clip(RoundedCornerShape(8.dp))
                    .background(colors.field)
                    .border(if (focused || !ok) 2.dp else 1.dp, edge, RoundedCornerShape(8.dp))
                    .padding(horizontal = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(Modifier.weight(1f)) { inner() }
            }
        },
    )
}

/** " s" after what was typed, in `color`; the cursor stays within the typed text. */
private class UnitAfter(private val unit: String, private val color: Color) : VisualTransformation {
    override fun filter(text: AnnotatedString): TransformedText {
        val shown = buildAnnotatedString {
            append(text)
            withStyle(SpanStyle(color = color)) { append(" $unit") }
        }
        val mapping = object : OffsetMapping {
            override fun originalToTransformed(offset: Int) = offset
            override fun transformedToOriginal(offset: Int) = offset.coerceAtMost(text.length)
        }
        return TransformedText(shown, mapping)
    }
}

/** Digits only, with `error` under it while out of range. */
@Composable
private fun NumberBox(text: String, ok: Boolean, error: String, digits: Int, unit: String?, onChange: (String) -> Unit) {
    Column(horizontalAlignment = Alignment.End) {
        CompactField(
            text,
            { v -> onChange(v.filter { it.isDigit() }.take(digits)) },
            ok = ok,
            modifier = Modifier.width(96.dp),
            unit = unit,
            number = true,
        )
        if (!ok) Text(error, color = chatColors().danger, fontSize = 12.sp, modifier = Modifier.padding(top = 4.dp))
    }
}

/** Play a sound, with Test, as on the PC. */
@Composable
private fun SoundRow(on: Boolean, onChange: (Boolean) -> Unit) {
    val c = LocalContext.current
    var test by remember { mutableStateOf<String?>(null) }
    Row(
        Modifier
            .fillMaxWidth()
            .toggleable(value = on, role = Role.Switch, onValueChange = onChange)
            .padding(start = 16.dp, end = 16.dp, top = 10.dp, bottom = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text("Play a sound", style = MaterialTheme.typography.bodyLarge)
            Hint(test ?: "For new messages and incoming files.")
        }
        TextButton(onClick = {
            test = if (Sound.play(c)) null else "No sound could be played. Check the volume."
        }) {
            Icon(painterResource(R.drawable.ic_volume), contentDescription = null, modifier = Modifier.size(18.dp))
            Spacer(Modifier.width(6.dp))
            Text("Test")
        }
        Spacer(Modifier.width(4.dp))
        Switch(checked = on, onCheckedChange = null)
    }
}
