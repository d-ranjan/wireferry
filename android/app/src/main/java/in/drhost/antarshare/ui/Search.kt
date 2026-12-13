package `in`.drhost.antarshare.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import `in`.drhost.antarshare.Lan
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import uniffi.antarshare_android.HitView
import uniffi.antarshare_android.SearchView

/**
 * The PC's search panel: this conversation's messages and files, newest
 * first, with the search words in the accent colour.
 */
@Composable
internal fun SearchResults(uuid: String, name: String, query: String, onPick: (HitView) -> Unit) {
    val colors = chatColors()
    var found by remember(uuid) { mutableStateOf<SearchView?>(null) }
    var searched by remember(uuid) { mutableStateOf("") }
    LaunchedEffect(query) {
        delay(200) // while typing
        found = withContext(Dispatchers.IO) { Lan.engine?.search(uuid, query) }
        searched = query
    }
    val note = when {
        searched.isBlank() -> "Find messages and files in your conversation with $name."
        found?.hits.isNullOrEmpty() -> "No results"
        else -> null
    }
    LazyColumn(Modifier.fillMaxSize().background(colors.inBubble)) {
        if (note != null) {
            item {
                Text(
                    note,
                    color = colors.sub,
                    fontSize = 14.sp,
                    modifier = Modifier.padding(horizontal = 20.dp, vertical = 16.dp),
                )
            }
        }
        val hits = if (searched.isBlank()) emptyList() else found?.hits ?: emptyList()
        items(hits, key = { it.id }) { hit ->
            HitRow(hit, onClick = { onPick(hit) })
            RowLine16()
        }
        if (searched.isNotBlank() && found?.more == true) {
            item {
                Text(
                    "Showing the newest ${hits.size} results.",
                    color = colors.sub,
                    fontSize = 13.sp,
                    modifier = Modifier.padding(horizontal = 20.dp, vertical = 12.dp),
                )
            }
        }
    }
}

@Composable
private fun HitRow(hit: HitView, onClick: () -> Unit) {
    val colors = chatColors()
    val line = remember(hit) {
        buildAnnotatedString {
            append(hit.line)
            for (m in hit.marks) {
                addStyle(
                    SpanStyle(color = colors.accent, fontWeight = FontWeight.Bold),
                    m.start.toInt(),
                    m.end.toInt().coerceAtMost(hit.line.length),
                )
            }
        }
    }
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 20.dp, vertical = 12.dp),
        verticalAlignment = Alignment.Top,
    ) {
        Text(
            line,
            color = colors.text,
            fontSize = 15.sp,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        Spacer(Modifier.width(12.dp))
        Column(horizontalAlignment = Alignment.End) {
            // As on the PC: the time for today, the day otherwise.
            Text(if (hit.`when`.day == "Today") hit.`when`.time else hit.`when`.day, color = colors.sub, fontSize = 12.sp)
        }
    }
}

@Composable
private fun RowLine16() {
    Box(
        Modifier
            .fillMaxWidth()
            .padding(start = 20.dp)
            .height(1.dp)
            .background(chatColors().line)
    )
}
