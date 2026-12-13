package `in`.drhost.antarshare.ui.theme

import android.app.Activity
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalView
import androidx.core.view.WindowCompat
import `in`.drhost.antarshare.Lan
import `in`.drhost.antarshare.ui.ChatColors
import `in`.drhost.antarshare.ui.LocalChatColors
import `in`.drhost.antarshare.ui.chatColors
import uniffi.antarshare_android.AppearanceView

/**
 * Settings → Appearance, as on the PC: System, Light or Dark, and the accent
 * colour. The whole app takes the PC's colours from it.
 */
@Composable
fun AntarShareTheme(content: @Composable () -> Unit) {
    val state by Lan.state.collectAsState()
    val home = state.home
    val dark = isDark(home?.appearance)
    val colors = chatColors(dark, accentColor(home?.accent))

    // Status and navigation bar icons readable on the app's colours, not the phone's.
    val view = LocalView.current
    if (!view.isInEditMode) {
        SideEffect {
            val window = (view.context as Activity).window
            WindowCompat.getInsetsController(window, view).apply {
                isAppearanceLightStatusBars = !dark
                isAppearanceLightNavigationBars = !dark
            }
        }
    }

    CompositionLocalProvider(LocalChatColors provides colors) {
        MaterialTheme(colorScheme = scheme(colors), typography = Typography, content = content)
    }
}

private fun scheme(c: ChatColors) = if (c.dark) {
    darkColorScheme(
        primary = c.accent,
        onPrimary = Color.White,
        primaryContainer = c.outBubble,
        onPrimaryContainer = c.text,
        secondary = c.accent,
        onSecondary = Color.White,
        secondaryContainer = c.outBubble,
        onSecondaryContainer = c.text,
        tertiary = c.accent,
        background = c.side,
        onBackground = c.text,
        surface = c.side,
        onSurface = c.text,
        surfaceVariant = c.field,
        onSurfaceVariant = c.sub,
        surfaceContainerLowest = c.side,
        surfaceContainerLow = c.side,
        surfaceContainer = c.header,
        surfaceContainerHigh = c.header,
        surfaceContainerHighest = c.field,
        outline = c.toggleOff,
        outlineVariant = c.line,
        error = c.danger,
    )
} else {
    lightColorScheme(
        primary = c.accent,
        onPrimary = Color.White,
        primaryContainer = c.outBubble,
        onPrimaryContainer = c.text,
        secondary = c.accent,
        onSecondary = Color.White,
        secondaryContainer = c.outBubble,
        onSecondaryContainer = c.text,
        tertiary = c.accent,
        background = c.side,
        onBackground = c.text,
        surface = c.side,
        onSurface = c.text,
        surfaceVariant = c.field,
        onSurfaceVariant = c.sub,
        surfaceContainerLowest = Color.White,
        surfaceContainerLow = Color.White,
        surfaceContainer = c.header,
        surfaceContainerHigh = Color.White,
        surfaceContainerHighest = c.field,
        outline = c.toggleOff,
        outlineVariant = c.line,
        error = c.danger,
    )
}

/** Settings → Appearance before it is saved: the page shows what it would look like. */
@Composable
fun PreviewTheme(appearance: AppearanceView, accent: UInt, content: @Composable () -> Unit) {
    val colors = chatColors(isDark(appearance), accentColor(accent))
    CompositionLocalProvider(LocalChatColors provides colors) {
        MaterialTheme(colorScheme = scheme(colors), typography = Typography, content = content)
    }
}

@Composable
private fun isDark(appearance: AppearanceView?) = when (appearance) {
    AppearanceView.LIGHT -> false
    AppearanceView.DARK -> true
    else -> isSystemInDarkTheme()
}

/** 0xRRGGBB from the engine; the icon's cyan until it is known. */
fun accentColor(rgb: UInt?) = Color(0xFF000000 or (rgb?.toLong() ?: 0x0097A7L))
