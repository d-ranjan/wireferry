package `in`.drhost.antarshare.ui

import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.foundation.text.input.clearText
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.content.contentReceiver
import androidx.compose.foundation.content.consume
import androidx.compose.foundation.content.ReceiveContentListener
import android.provider.DocumentsContract
import androidx.compose.runtime.MutableState
import androidx.activity.compose.BackHandler
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.net.Uri
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.Button
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import `in`.drhost.antarshare.Files
import `in`.drhost.antarshare.Lan
import `in`.drhost.antarshare.R
import `in`.drhost.antarshare.Sharing
import `in`.drhost.antarshare.UriPaths
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.antarshare_android.ConversationView
import uniffi.antarshare_android.DeliveryView
import uniffi.antarshare_android.DeviceView
import uniffi.antarshare_android.ItemView
import uniffi.antarshare_android.MessageView
import uniffi.antarshare_android.TransferStatus
import uniffi.antarshare_android.TransferView
import uniffi.antarshare_android.Version

/** One device's conversation (docs/android.md#screens), worded as on the PC. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Chat(uuid: String, onBack: () -> Unit) {
    val c = LocalContext.current
    val state by Lan.state.collectAsState()
    val device = state.devices.find { it.uuid == uuid }
    val name = device?.name ?: ""
    val conversation = state.conversation?.takeIf { it.uuid == uuid }
    val cannotSend = device?.cannotSend ?: if (device == null) "" else null
    var editing by remember(uuid) { mutableStateOf<MessageView?>(null) }
    var deleting by remember { mutableStateOf<Deleting?>(null) }
    var clearing by remember { mutableStateOf(false) }
    var menu by remember { mutableStateOf(false) }
    var removing by remember { mutableStateOf(false) }
    // The composer's text, kept here so it survives a search.
    val draft = rememberSaveable(uuid, saver = TextFieldState.Saver) { TextFieldState(Sharing.takeDraft(uuid) ?: "") }
    var searching by rememberSaveable(uuid) { mutableStateOf(false) }
    var query by rememberSaveable(uuid) { mutableStateOf("") }
    // A search result to show in the conversation.
    var jump by remember(uuid) { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val stopSearch = { searching = false; query = "" }
    BackHandler(enabled = searching) { stopSearch() }

    Scaffold(
        topBar = {
            if (searching) TopAppBar(
                navigationIcon = {
                    IconButton(onClick = stopSearch) {
                        Icon(painterResource(R.drawable.ic_back), contentDescription = "Close search")
                    }
                },
                title = { SearchField(query, "Search") { query = it } },
            ) else TopAppBar(
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(painterResource(R.drawable.ic_back), contentDescription = "Back")
                    }
                },
                title = {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        if (device != null) Avatar(device)
                        Spacer(Modifier.width(12.dp))
                        Column {
                            Text(name, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            if (device != null) {
                                Row {
                                    Text(presence(device), style = MaterialTheme.typography.bodySmall)
                                    if (device.inContacts) {
                                        Text(
                                            "  ·  contact",
                                            style = MaterialTheme.typography.bodySmall,
                                            color = MaterialTheme.colorScheme.primary,
                                        )
                                    }
                                }
                            }
                        }
                    }
                },
                actions = {
                    IconButton(onClick = { searching = true }) {
                        Icon(painterResource(R.drawable.ic_search), contentDescription = "Search")
                    }
                    IconButton(onClick = {
                        Lan.engine?.receivedFolder(uuid)?.let { Files.openFolder(c, it) }
                    }) {
                        Icon(painterResource(R.drawable.ic_folder_open), contentDescription = "Open received files")
                    }
                    Box {
                        IconButton(onClick = { menu = true }) {
                            Icon(painterResource(R.drawable.ic_more), contentDescription = "More")
                        }
                        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                            if (device != null && device.canAdd) {
                                DropdownMenuItem(
                                    text = { Text("Add to contacts") },
                                    onClick = { menu = false; act(c) { askContact(uuid) }; Lan.refresh() },
                                )
                            }
                            if (device != null && device.inContacts) {
                                DropdownMenuItem(
                                    text = { Text("Remove from contacts") },
                                    onClick = { menu = false; removing = true },
                                )
                            }
                            DropdownMenuItem(
                                text = { Text("Clear conversation") },
                                onClick = { menu = false; clearing = true },
                            )
                        }
                    }
                },
            )
        },
        bottomBar = {
            if (!searching) Composer(
                uuid = uuid,
                draft = draft,
                cannotSend = cannotSend,
                editing = editing,
                onEditDone = { editing = null },
            )
        },
    ) { padding ->
        if (searching) {
            Box(Modifier.fillMaxSize().padding(padding)) {
                SearchResults(uuid, name, query, onPick = { hit ->
                    stopSearch()
                    scope.launch {
                        withContext(Dispatchers.IO) { Lan.engine?.loadUntil(uuid, hit.`when`.ms) }
                        jump = hit.id
                    }
                })
            }
        } else Column(Modifier.fillMaxSize().padding(padding)) {
            if (device != null) {
                ChangedKeyBanner(uuid, name, device.trust)
                ContactBanner(device)
            }
            if (conversation == null) {
                Box(Modifier.fillMaxSize())
            } else {
                Timeline(
                    conversation = conversation,
                    name = name,
                    canSend = cannotSend == null,
                    modifier = Modifier.fillMaxWidth().weight(1f),
                    onEdit = { editing = it },
                    onDelete = { deleting = it },
                    jump = jump,
                    onJumped = { jump = null },
                )
            }
        }
    }

    if (removing && device != null) {
        RemoveContactDialog(device, onClose = { removing = false })
    }
    deleting?.let { d ->
        DeleteDialog(d, name, onClose = { deleting = null })
    }
    if (clearing) {
        AlertDialog(
            onDismissRequest = { clearing = false },
            title = { Text("Clear conversation with $name?") },
            text = {
                Text("Messages and the list of transfers are removed. Files you received stay in your download folder.")
            },
            confirmButton = {
                TextButton(onClick = {
                    clearing = false
                    Lan.engine?.clearConversation(uuid)
                    Lan.refresh()
                }) { Text("Clear") }
            },
            dismissButton = { TextButton(onClick = { clearing = false }) { Text("Cancel") } },
        )
    }
}

private fun presence(d: DeviceView): String = when {
    d.online && d.version == Version.OLDER -> "Has an older AntarShare"
    d.online && d.version == Version.NEWER -> "Has a newer AntarShare"
    d.online -> "online"
    else -> "offline"
}

/** What a delete asks about. */
internal data class Deleting(
    val id: String,
    val everyone: Boolean,
    val message: Boolean,
    val receivedFile: Boolean = false,
)

@Composable
internal fun DeleteDialog(d: Deleting, name: String, onClose: () -> Unit) {
    val c = LocalContext.current
    var alsoFile by remember(d) { mutableStateOf(false) }
    val (title, text) = when {
        d.everyone && d.message -> "Delete for everyone?" to "This message is removed for $name too."
        d.everyone -> "Delete for everyone?" to
            "It is removed from this chat and from $name's device for good. Your own file stays."
        d.message -> "Delete for me?" to
            "This message is deleted on this phone only. The chat shows that it was deleted."
        else -> "Delete for me?" to
            "It is deleted from this chat on this phone only. The chat shows that it was deleted."
    }
    AlertDialog(
        onDismissRequest = onClose,
        title = { Text(title) },
        text = {
            Column {
                Text(text)
                if (d.receivedFile) {
                    // The whole line ticks the box, not only the box itself.
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .toggleable(value = alsoFile, role = Role.Checkbox, onValueChange = { alsoFile = it })
                            .padding(vertical = 4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Checkbox(checked = alsoFile, onCheckedChange = null)
                        Text("Also delete the file from this phone")
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = {
                onClose()
                if (d.everyone) {
                    act(c) { deleteForEveryone(d.id) }
                } else {
                    act(c) { deleteForMe(d.id, alsoFile) }
                }
                Lan.refresh()
            }) { Text(if (d.everyone) "Delete for everyone" else "Delete for me") }
        },
        dismissButton = { TextButton(onClick = onClose) { Text("Cancel") } },
    )
}

/** Text, Files, Folder; while editing, the text of the message being changed. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun Composer(
    uuid: String,
    draft: TextFieldState,
    cannotSend: String?,
    editing: MessageView?,
    onEditDone: () -> Unit,
) {
    val c = LocalContext.current
    val scope = rememberCoroutineScope()
    // Text another app shared lands here, to be checked before sending.
    val text = draft.text.toString()
    var editingId by remember(uuid) { mutableStateOf<String?>(null) }
    if (editing != null && editing.id != editingId) {
        editingId = editing.id
        draft.setTextAndPlaceCursorAtEnd(editing.text)
    }
    var attach by remember { mutableStateOf(false) }
    val canSend = cannotSend == null

    fun sendPaths(paths: List<String?>, missing: String) {
        val found = paths.filterNotNull()
        if (found.size < paths.size) Toast.makeText(c, missing, Toast.LENGTH_LONG).show()
        if (found.isNotEmpty()) act(c) { sendFiles(uuid, found) }
    }
    val pickFiles = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris: List<Uri> ->
        if (uris.isEmpty()) return@rememberLauncherForActivityResult
        scope.launch {
            // Copying what has no path can take a while.
            val paths = withContext(Dispatchers.IO) { uris.map { UriPaths.file(c, it) } }
            sendPaths(paths, "Some files couldn't be read")
        }
    }
    val pickFolder = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri: Uri? ->
        if (uri != null) sendPaths(listOf(UriPaths.folder(uri)), "That folder can't be sent")
    }
    // Files pasted into the message box (or put in by the keyboard) are sent at
    // once, as on the PC; pasted text stays in the box.
    val cannotSendNow by rememberUpdatedState(cannotSend)
    val pasted = remember(uuid) {
        ReceiveContentListener { content ->
            val uris = mutableListOf<Uri>()
            val rest = content.consume { item -> item.uri?.let { uris += it; true } ?: false }
            if (uris.isNotEmpty()) {
                val why = cannotSendNow
                if (why != null) {
                    if (why.isNotEmpty()) Toast.makeText(c, why, Toast.LENGTH_LONG).show()
                } else {
                    scope.launch {
                        val paths = withContext(Dispatchers.IO) {
                            uris.map { u ->
                                if (DocumentsContract.isTreeUri(u)) UriPaths.folder(u) else UriPaths.file(c, u)
                            }
                        }
                        sendPaths(paths, "Some files couldn't be read")
                    }
                }
            }
            rest
        }
    }

    Surface(tonalElevation = 2.dp) {
        Column(Modifier.navigationBarsPadding().imePadding()) {
            if (!cannotSend.isNullOrEmpty()) {
                Text(
                    cannotSend,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 6.dp),
                )
            }
            if (editingId != null) {
                HorizontalDivider()
                Row(
                    modifier = Modifier.fillMaxWidth().padding(start = 16.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        "Editing message",
                        style = MaterialTheme.typography.labelLarge,
                        modifier = Modifier.weight(1f),
                    )
                    IconButton(onClick = {
                        editingId = null
                        draft.clearText()
                        onEditDone()
                    }) {
                        Icon(painterResource(R.drawable.ic_close), contentDescription = "Stop editing")
                    }
                }
            }
            Row(
                modifier = Modifier.fillMaxWidth().padding(6.dp),
                verticalAlignment = Alignment.Bottom,
            ) {
                if (editingId == null) {
                    Box {
                        IconButton(onClick = { attach = true }, enabled = canSend) {
                            Icon(painterResource(R.drawable.ic_attach), contentDescription = "Send files")
                        }
                        DropdownMenu(expanded = attach, onDismissRequest = { attach = false }) {
                            DropdownMenuItem(
                                text = { Text("Files") },
                                onClick = { attach = false; pickFiles.launch(arrayOf("*/*")) },
                            )
                            DropdownMenuItem(
                                text = { Text("Folder") },
                                onClick = { attach = false; pickFolder.launch(null) },
                            )
                        }
                    }
                }
                OutlinedTextField(
                    state = draft,
                    placeholder = { Text("Message") },
                    lineLimits = TextFieldLineLimits.MultiLine(minHeightInLines = 1, maxHeightInLines = 5),
                    shape = RoundedCornerShape(24.dp),
                    modifier = Modifier.weight(1f).contentReceiver(pasted),
                )
                IconButton(
                    onClick = {
                        val id = editingId
                        val done = if (id != null) {
                            act(c) { editMessage(id, text) }
                        } else {
                            act(c) { sendText(uuid, text) }
                        }
                        if (done) {
                            draft.clearText()
                            if (id != null) {
                                editingId = null
                                onEditDone()
                            }
                        }
                    },
                    enabled = canSend && text.isNotBlank(),
                ) {
                    Icon(painterResource(R.drawable.ic_send), contentDescription = "Send")
                }
            }
        }
    }
}
