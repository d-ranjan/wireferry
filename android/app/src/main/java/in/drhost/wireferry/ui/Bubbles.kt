package `in`.drhost.wireferry.ui

import kotlinx.coroutines.delay
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.widget.Toast
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import `in`.drhost.wireferry.Files
import `in`.drhost.wireferry.Lan
import `in`.drhost.wireferry.R
import uniffi.wireferry_android.ConversationView
import uniffi.wireferry_android.DeliveryView
import uniffi.wireferry_android.FileKind
import uniffi.wireferry_android.ItemView
import uniffi.wireferry_android.MessageView
import uniffi.wireferry_android.TransferStatus
import uniffi.wireferry_android.TransferView

// The conversation drawn like the PC's (ui/bubbles.slint), which is drawn
// like WhatsApp's.

/** One row of the timeline, oldest first. */
private sealed class Line {
    data class Day(val label: String) : Line()
    data class Unread(val count: UInt) : Line()
    /** `tail`: the first bubble of a run gets one, and more space above. */
    data class Item(val item: ItemView, val tail: Boolean) : Line()
}

private fun ItemView.id() = when (this) {
    is ItemView.Message -> v1.id
    is ItemView.Transfer -> v1.id
}

private fun ItemView.ms() = when (this) {
    is ItemView.Message -> v1.`when`.ms
    is ItemView.Transfer -> v1.`when`.ms
}

private fun ItemView.day() = when (this) {
    is ItemView.Message -> v1.`when`.day
    is ItemView.Transfer -> v1.`when`.day
}

private fun ItemView.incoming() = when (this) {
    is ItemView.Message -> v1.incoming
    is ItemView.Transfer -> v1.incoming
}

/** Day labels, the unread divider, and which bubbles start a run (as on the PC). */
private fun lines(conversation: ConversationView): List<Line> = buildList {
    var day: String? = null
    var side: Boolean? = null
    var unreadPlaced = false
    for (item in conversation.items) {
        var newRun = side != item.incoming()
        if (item.day() != day) {
            day = item.day()
            add(Line.Day(item.day()))
            newRun = true
        }
        val from = conversation.unreadFromMs
        if (!unreadPlaced && from != null && conversation.unreadCount > 0u && item.ms() >= from) {
            add(Line.Unread(conversation.unreadCount))
            unreadPlaced = true
            newRun = true
        }
        add(Line.Item(item, newRun))
        side = item.incoming()
    }
}

/** How wide things are on this screen. */
private data class Sizes(val side: Dp, val bubble: Dp, val card: Dp)

@Composable
internal fun Timeline(
    conversation: ConversationView,
    name: String,
    canSend: Boolean,
    modifier: Modifier,
    onEdit: (MessageView) -> Unit,
    onDelete: (Deleting) -> Unit,
    jump: String?,
    onJumped: () -> Unit,
) {
    val colors = chatColors()
    val lines = remember(conversation) { lines(conversation).asReversed() }
    val list = rememberLazyListState()
    // A new last item: show it if it is one this phone sent, or if the newest
    // ones are on screen anyway; someone reading further up stays there.
    val newest = conversation.items.lastOrNull()
    LaunchedEffect(newest?.id()) {
        if (newest != null && (!newest.incoming() || list.firstVisibleItemIndex <= 1)) {
            list.animateScrollToItem(0)
        }
    }
    // A search result: brought into view once it is loaded, then marked for a moment.
    var marked by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(jump, lines) {
        val id = jump ?: return@LaunchedEffect
        val at = lines.indexOfFirst { it is Line.Item && it.item.id() == id }
        if (at < 0) return@LaunchedEffect
        onJumped()
        // +1 for the space at the end; the item a little above the bottom.
        list.scrollToItem(at + 1, scrollOffset = -list.layoutInfo.viewportSize.height / 3)
        marked = id
        delay(1600)
        marked = null
    }
    BoxWithConstraints(modifier.background(colors.chat)) {
        val sizes = Sizes(
            side = (maxWidth * 0.05f).coerceIn(18.dp, 60.dp),
            bubble = (maxWidth * 0.8f).coerceIn(200.dp, 560.dp),
            card = (maxWidth * 0.75f).coerceIn(260.dp, 380.dp),
        )
        // Newest at the bottom, and the list starts there.
        LazyColumn(state = list, reverseLayout = true, modifier = Modifier.fillMaxWidth()) {
            item(key = "end") { Spacer(Modifier.height(8.dp)) }
            items(lines, key = { l ->
                when (l) {
                    is Line.Day -> "day:${l.label}"
                    is Line.Unread -> "unread"
                    is Line.Item -> l.item.id()
                }
            }) { l ->
                when (l) {
                    is Line.Day -> Box(
                        Modifier.fillMaxWidth().padding(top = 6.dp, bottom = 4.dp),
                        contentAlignment = Alignment.Center,
                    ) { Chip(l.label) }
                    is Line.Unread -> Box(
                        Modifier
                            .fillMaxWidth()
                            .padding(top = 8.dp)
                            .height(30.dp)
                            .background(colors.chip.copy(alpha = 0.45f)),
                        contentAlignment = Alignment.Center,
                    ) {
                        Chip(if (l.count == 1u) "1 unread message" else "${l.count} unread messages")
                    }
                    is Line.Item -> Box(
                        if (marked == l.item.id()) Modifier.background(colors.accent.copy(alpha = 0.18f)) else Modifier
                    ) {
                        when (val item = l.item) {
                            is ItemView.Message -> MessageBubble(item.v1, l.tail, sizes, canSend, onEdit, onDelete)
                            is ItemView.Transfer -> TransferBubble(item.v1, l.tail, sizes, name, canSend, onDelete)
                        }
                    }
                }
            }
            if (conversation.more) {
                item(key = "earlier") {
                    Box(Modifier.fillMaxWidth().padding(vertical = 8.dp), contentAlignment = Alignment.Center) {
                        Chip("Show earlier messages", onClick = { Lan.engine?.showEarlier(conversation.uuid) })
                    }
                }
            }
            if (conversation.items.isEmpty()) {
                item(key = "hello") {
                    Column(
                        Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 40.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        Text("Say hello to $name", color = colors.text, fontSize = 17.sp, fontWeight = FontWeight.Medium)
                        Spacer(Modifier.height(6.dp))
                        Text(
                            "Type a message below, or send files and folders.",
                            color = colors.sub,
                            fontSize = 14.sp,
                            textAlign = TextAlign.Center,
                        )
                    }
                }
            }
        }
    }
}

/** A soft shadow 1 dp lower, as on the PC. */
private val Shadow = Color(0x24000000)

/** WhatsApp's 8 dp corners; with a tail, the corner on its side is square. */
private fun Modifier.bubble(fill: Color, out: Boolean, tail: Boolean) = drawBehind {
    val r = CornerRadius(8.dp.toPx())
    fun body(dy: Float) = Path().apply {
        addRoundRect(
            RoundRect(
                Rect(0f, dy, size.width, size.height + dy),
                topLeft = if (tail && !out) CornerRadius.Zero else r,
                topRight = if (tail && out) CornerRadius.Zero else r,
                bottomRight = r,
                bottomLeft = r,
            )
        )
    }
    drawPath(body(1.dp.toPx()), Shadow)
    drawPath(body(0f), fill)
    if (tail) {
        val w = 8.dp.toPx()
        val h = 12.dp.toPx()
        drawPath(
            Path().apply {
                if (out) {
                    moveTo(size.width, 0f); lineTo(size.width + w, 0f); lineTo(size.width, h)
                } else {
                    moveTo(0f, 0f); lineTo(-w, 0f); lineTo(0f, h)
                }
                close()
            },
            fill,
        )
    }
}

/** A long-press menu entry. */
private data class Action(val label: String, val run: () -> Unit)

/** Its side of the conversation, the bubble, and its long-press menu. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun Bubble(
    out: Boolean,
    tail: Boolean,
    sizes: Sizes,
    actions: List<Action>,
    width: Dp? = null,
    onClick: (() -> Unit)? = null,
    content: @Composable () -> Unit,
) {
    val colors = chatColors()
    var menu by remember { mutableStateOf(false) }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = sizes.side, end = sizes.side, top = if (tail) 10.dp else 2.dp),
        horizontalArrangement = if (out) Arrangement.End else Arrangement.Start,
    ) {
        Box {
            Box(
                modifier = Modifier
                    .then(if (width != null) Modifier.width(width) else Modifier.widthIn(max = sizes.bubble))
                    .bubble(if (out) colors.outBubble else colors.inBubble, out, tail)
                    .clip(RoundedCornerShape(8.dp))
                    .combinedClickable(
                        onClick = { onClick?.invoke() },
                        onLongClick = { if (actions.isNotEmpty()) menu = true },
                    ),
            ) { content() }
            DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                for (a in actions) {
                    DropdownMenuItem(text = { Text(a.label) }, onClick = { menu = false; a.run() })
                }
            }
        }
    }
}

/** A centred label: the day, the unread count, Show earlier. */
@Composable
private fun Chip(text: String, onClick: (() -> Unit)? = null) {
    val colors = chatColors()
    Box(
        Modifier
            .drawBehind {
                val r = CornerRadius(8.dp.toPx())
                drawRoundRect(Color(0x14000000), topLeft = androidx.compose.ui.geometry.Offset(0f, 1.dp.toPx()), size = size, cornerRadius = r)
                drawRoundRect(colors.chip, size = size, cornerRadius = r)
            }
            .clip(RoundedCornerShape(8.dp))
            .then(if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier)
            .padding(start = 12.dp, end = 12.dp, top = 5.dp, bottom = 6.dp),
    ) {
        Text(text, fontSize = 13.sp, color = if (onClick != null) colors.accent else colors.sub)
    }
}

/** Time, "edited" and the tick, at the bottom right of a bubble. */
@Composable
private fun Meta(time: String, edited: Boolean = false, tick: Int? = null, tickColor: Color = Color.Unspecified) {
    val colors = chatColors()
    Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(3.dp)) {
        if (edited) Text("edited", fontSize = 11.sp, color = colors.sub)
        Text(time, fontSize = 11.sp, color = colors.sub)
        if (tick != null) {
            Icon(painterResource(tick), contentDescription = null, modifier = Modifier.size(15.dp), tint = tickColor)
        }
    }
}

@Composable
private fun MessageBubble(
    m: MessageView,
    tail: Boolean,
    sizes: Sizes,
    canSend: Boolean,
    onEdit: (MessageView) -> Unit,
    onDelete: (Deleting) -> Unit,
) {
    val c = LocalContext.current
    val colors = chatColors()
    val out = !m.incoming
    if (m.deleted) {
        // What is left of a message this phone sent can go; a received one stays.
        val actions = if (out) listOf(Action("Delete for me") { Lan.engine?.removePlaceholder(m.id); Lan.refresh() }) else emptyList()
        Bubble(out, tail, sizes, actions) { Deleted(m.`when`.time) }
        return
    }
    val delivery = m.delivery
    // As on the PC: Delete for me unless it is on its way right now; one this
    // phone sent that arrived can also be edited, or deleted on both sides.
    val onBoth = out && delivery == DeliveryView.Delivered
    val actions = buildList {
        if (onBoth) add(Action("Edit") { onEdit(m) })
        add(Action("Copy") { copy(c, m.text) })
        if (!(out && delivery == DeliveryView.Sending)) {
            add(Action("Delete for me") { onDelete(Deleting(m.id, everyone = false, message = true)) })
        }
        if (onBoth) add(Action("Delete for everyone") { onDelete(Deleting(m.id, everyone = true, message = true)) })
    }
    val (tick, tickColor) = when {
        !out -> null to Color.Unspecified
        delivery == DeliveryView.Sending -> R.drawable.ic_clock to colors.sub
        delivery == DeliveryView.Delivered -> R.drawable.ic_checks to colors.readTicks
        else -> R.drawable.ic_warning to colors.danger
    }
    val failed = (delivery as? DeliveryView.Failed)?.takeIf { out }
    val text = withLinks(c, m, if (out) colors.outAccent else colors.accent)
    Bubble(out, tail, sizes, actions) {
        Column(Modifier.padding(start = 9.dp, end = 8.dp, top = 6.dp, bottom = 7.dp)) {
            if (failed == null) {
                Row(verticalAlignment = Alignment.Bottom) {
                    Text(text, fontSize = 15.sp, color = colors.text, modifier = Modifier.weight(1f, fill = false))
                    Spacer(Modifier.width(8.dp))
                    Meta(m.`when`.time, m.edited, tick, tickColor)
                }
            } else {
                // An undelivered message shows its time on the "Not delivered" row.
                Text(text, fontSize = 15.sp, color = colors.text)
                Row(
                    modifier = Modifier.padding(top = 2.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Icon(
                        painterResource(R.drawable.ic_warning),
                        contentDescription = null,
                        modifier = Modifier.size(14.dp),
                        tint = colors.danger,
                    )
                    // The reason, which the PC shows on hover.
                    Text(
                        "Not delivered",
                        fontSize = 13.sp,
                        color = colors.danger,
                        modifier = Modifier.clickable {
                            Toast.makeText(c, failed.reason, Toast.LENGTH_LONG).show()
                        },
                    )
                    if (canSend) {
                        Text(
                            "Retry",
                            fontSize = 13.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = colors.outAccent,
                            modifier = Modifier
                                .clickable { act(c) { retry(m.id) } }
                                .padding(horizontal = 6.dp, vertical = 2.dp),
                        )
                    }
                    Spacer(Modifier.width(16.dp))
                    Meta(m.`when`.time, m.edited, tick, tickColor)
                }
            }
        }
    }
}

@Composable
private fun Deleted(time: String) {
    val colors = chatColors()
    Row(
        modifier = Modifier.padding(start = 9.dp, end = 8.dp, top = 6.dp, bottom = 7.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Icon(painterResource(R.drawable.ic_prohibit), contentDescription = null, modifier = Modifier.size(15.dp), tint = colors.sub)
        Text("This message was deleted", fontSize = 14.sp, fontStyle = FontStyle.Italic, color = colors.sub)
        Spacer(Modifier.width(2.dp))
        Meta(time)
    }
}

/** Like a WhatsApp document message, as on the PC. */
@Composable
private fun TransferBubble(
    t: TransferView,
    tail: Boolean,
    sizes: Sizes,
    name: String,
    canSend: Boolean,
    onDelete: (Deleting) -> Unit,
) {
    val c = LocalContext.current
    val colors = chatColors()
    val out = !t.incoming
    if (t.deleted) {
        val actions = if (out) listOf(Action("Delete for me") { Lan.engine?.removePlaceholder(t.id); Lan.refresh() }) else emptyList()
        Bubble(out, tail, sizes, actions) { Deleted(t.`when`.time) }
        return
    }
    val status = t.status
    val done = status == TransferStatus.Done
    val finished = done || status is TransferStatus.Failed ||
        status == TransferStatus.Cancelled || status == TransferStatus.Declined
    val busy = status == TransferStatus.Preparing || status == TransferStatus.Connecting ||
        status == TransferStatus.Running
    val tint = if (out) colors.outAccent else colors.accent
    val actions = buildList {
        if (finished) {
            add(Action("Delete for me") {
                onDelete(Deleting(t.id, everyone = false, message = false, receivedFile = t.incoming && done))
            })
        }
        if (out && done) add(Action("Delete for everyone") { onDelete(Deleting(t.id, everyone = true, message = false)) })
    }
    val (note, noteColor) = when (status) {
        TransferStatus.Waiting -> (if (t.incoming) "$name wants to send you this" else "") to colors.text
        is TransferStatus.Failed -> status.reason to colors.danger
        TransferStatus.Cancelled -> "Cancelled" to colors.sub
        TransferStatus.Declined -> "Declined" to colors.sub
        else -> "" to colors.sub
    }
    val (tick, tickColor) = when {
        !out -> null to Color.Unspecified
        status == TransferStatus.Preparing || status == TransferStatus.Connecting || status == TransferStatus.Waiting ->
            R.drawable.ic_clock to colors.sub
        status == TransferStatus.Running -> R.drawable.ic_check to colors.sub
        done -> R.drawable.ic_checks to colors.readTicks
        else -> R.drawable.ic_warning to colors.danger
    }
    val buttons: List<Pair<String, () -> Unit>> = when {
        status == TransferStatus.Waiting && t.incoming -> listOf(
            "Decline" to { act(c) { decide(t.id, false) }; Unit },
            "Accept" to { act(c) { decide(t.id, true) }; Unit },
        )
        status is TransferStatus.Failed && out && canSend -> listOf("Retry" to { act(c) { retry(t.id) }; Unit })
        status == TransferStatus.Cancelled && out && canSend -> listOf("Send again" to { act(c) { retry(t.id) }; Unit })
        else -> emptyList()
    }
    val location = t.location
    Bubble(
        out = out,
        tail = tail,
        sizes = sizes,
        actions = actions,
        width = sizes.card + 8.dp,
        // A finished received file opens (or shows in its folder).
        onClick = if (t.incoming && done && location != null) {
            { Files.open(c, location, t.opensSafely) }
        } else null,
    ) {
        Column(Modifier.padding(4.dp)) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(colors.tile, RoundedCornerShape(6.dp))
                    .padding(horizontal = 10.dp, vertical = 9.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Box(Modifier.size(42.dp), contentAlignment = Alignment.Center) {
                    if (busy) {
                        ProgressRing(t, tint)
                    } else {
                        Icon(
                            painterResource(if (t.fileType == FileKind.FOLDER) R.drawable.ic_folder else R.drawable.ic_file),
                            contentDescription = null,
                            modifier = Modifier.size(36.dp),
                            tint = Color(0xFF000000 or t.fileColor.toLong()),
                        )
                    }
                }
                Column(verticalArrangement = Arrangement.spacedBy(1.dp)) {
                    Text(t.title, fontSize = 15.sp, color = colors.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(t.detail, fontSize = 13.sp, color = colors.sub, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
            Row(
                modifier = Modifier.fillMaxWidth().height(22.dp).padding(horizontal = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(
                    note,
                    fontSize = 13.sp,
                    color = noteColor,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                Meta(t.`when`.time, tick = tick, tickColor = tickColor)
            }
            if (buttons.isNotEmpty()) {
                Box(Modifier.fillMaxWidth().height(1.dp).background(colors.text.copy(alpha = 0.12f)))
                Row(Modifier.fillMaxWidth().height(40.dp)) {
                    buttons.forEachIndexed { i, (label, run) ->
                        if (i > 0) {
                            Box(
                                Modifier
                                    .padding(vertical = 9.dp)
                                    .width(1.dp)
                                    .fillMaxHeight()
                                    .background(colors.text.copy(alpha = 0.12f))
                            )
                        }
                        Box(
                            Modifier
                                .weight(1f)
                                .fillMaxHeight()
                                .clip(RoundedCornerShape(6.dp))
                                .clickable(onClick = run),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(label, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = tint)
                        }
                    }
                }
            }
        }
    }
}

/** A running transfer's progress with a cancel cross inside; going round before it starts. */
@Composable
private fun ProgressRing(t: TransferView, tint: Color) {
    val colors = chatColors()
    Box(
        Modifier
            .size(42.dp)
            .clip(RoundedCornerShape(21.dp))
            .clickable { Lan.engine?.cancel(t.id) }
            .semantics { contentDescription = "Cancel" },
        contentAlignment = Alignment.Center,
    ) {
        if (t.status == TransferStatus.Running && t.total > 0u) {
            CircularProgressIndicator(
                progress = { (t.done.toDouble() / t.total.toDouble()).toFloat() },
                modifier = Modifier.size(36.dp),
                color = tint,
                trackColor = colors.sub.copy(alpha = 0.35f),
                strokeWidth = 2.5.dp,
            )
        } else {
            CircularProgressIndicator(
                modifier = Modifier.size(36.dp),
                color = tint,
                trackColor = colors.sub.copy(alpha = 0.35f),
                strokeWidth = 2.5.dp,
            )
        }
        Icon(painterResource(R.drawable.ic_close), contentDescription = null, modifier = Modifier.size(16.dp), tint = colors.sub)
    }
}

/** The message, its web addresses opening in the browser when tapped. */
private fun withLinks(c: Context, m: MessageView, color: Color): AnnotatedString = buildAnnotatedString {
    append(m.text)
    val style = TextLinkStyles(SpanStyle(color = color, textDecoration = TextDecoration.Underline))
    for (l in m.links) {
        addLink(
            LinkAnnotation.Url(l.url, style) { openLink(c, l.url) },
            l.span.start.toInt(),
            l.span.end.toInt(),
        )
    }
}

internal fun openLink(c: Context, url: String) {
    try {
        c.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
    } catch (_: ActivityNotFoundException) {
        Toast.makeText(c, "No app to open this link", Toast.LENGTH_LONG).show()
    }
}

private fun copy(c: Context, text: String) {
    c.getSystemService(ClipboardManager::class.java)
        .setPrimaryClip(ClipData.newPlainText("Message", text))
}
