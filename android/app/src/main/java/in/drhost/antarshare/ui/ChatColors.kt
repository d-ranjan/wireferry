package `in`.drhost.antarshare.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.core.graphics.ColorUtils

/**
 * The PC app's colours (app/src/ui/palette.rs), light or dark, from the
 * accent in Settings → Appearance. The chat and the device list use them
 * directly; the rest of the app through the Material theme made from them
 * (ui/theme/Theme.kt).
 */
data class ChatColors(
    val dark: Boolean,
    val chat: Color,
    val outBubble: Color,
    val inBubble: Color,
    val text: Color,
    val sub: Color,
    /** Date and "unread" labels. */
    val chip: Color,
    /** The card inside a file bubble. */
    val tile: Color,
    val accent: Color,
    /** Accent on the sent bubble (progress, buttons). */
    val outAccent: Color,
    val danger: Color,
    val readTicks: Color,
    /** The line between rows. */
    val line: Color,
    /** The device list's background. */
    val side: Color,
    /** Top bars. */
    val header: Color,
    /** Search and text fields. */
    val field: Color,
    val toggleOff: Color,
)

/** As the PC's `palette(dark, accent)`. */
fun chatColors(dark: Boolean, accent: Color): ChatColors = if (dark) {
    val chat = Color(0xFF0B141A)
    ChatColors(
        dark = true,
        chat = chat,
        outBubble = mix(chat, accent, 0.5f),
        inBubble = Color(0xFF202C33),
        text = Color(0xFFE9EDEF),
        sub = Color(0xFF8696A0),
        chip = Color(0xFF182229),
        tile = Color(0x0EFFFFFF),
        accent = accent,
        // Light enough to stand out on the tinted bubble.
        outAccent = mix(accent, Color.White, 0.45f),
        danger = Color(0xFFF15C6D),
        readTicks = Color(0xFF53BDEB),
        line = Color(0xFF222D34),
        side = Color(0xFF111B21),
        header = Color(0xFF202C33),
        field = Color(0xFF2A3942),
        toggleOff = Color(0xFF3B4A54),
    )
} else {
    ChatColors(
        dark = false,
        chat = Color(0xFFEFEAE2),
        outBubble = lightTint(accent),
        inBubble = Color.White,
        text = Color(0xFF111B21),
        sub = Color(0xFF667781),
        chip = Color.White,
        tile = Color(0x0A000000),
        accent = accent,
        outAccent = accent,
        danger = Color(0xFFEA0038),
        readTicks = Color(0xFF53BDEB),
        line = Color(0xFFE9EDEF),
        side = Color.White,
        header = Color(0xFFF0F2F5),
        field = Color(0xFFF0F2F5),
        toggleOff = Color(0xFFC5CCD3),
    )
}

private fun mix(a: Color, b: Color, t: Float) = Color(ColorUtils.blendARGB(a.toArgb(), b.toArgb(), t))

/** The PC's `light_tint`: the accent's hue at one clear lightness, for sent bubbles. */
private fun lightTint(accent: Color): Color {
    val hsl = FloatArray(3)
    ColorUtils.colorToHSL(accent.toArgb(), hsl)
    return Color(ColorUtils.HSLToColor(floatArrayOf(hsl[0], hsl[1].coerceAtMost(0.75f), 0.87f)))
}

val LocalChatColors = staticCompositionLocalOf { chatColors(false, Color(0xFF0097A7)) }

@Composable
fun chatColors(): ChatColors = LocalChatColors.current
