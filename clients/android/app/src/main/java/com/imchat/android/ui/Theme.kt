package com.imchat.android.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.sp

data class AppPalette(
    val bg: Color,
    val card: Color,
    val cardAlt: Color,
    val text: Color,
    val sub: Color,
    val muted: Color,
    val line: Color,
    val primary: Color,
    val primarySoft: Color,
    val green: Color,
    val greenSoft: Color,
    val amber: Color,
    val amberSoft: Color,
    val red: Color,
    val redSoft: Color,
    val purple: Color,
    val purpleSoft: Color,
    val bubbleMe: Color,
    val bubbleMeSoft: Color,
    val bubbleOther: Color,
    val darkBg: Color,
    val darkCard: Color,
)

val LightPalette = AppPalette(
    bg = Color(0xFFF3F6FC),
    card = Color(0xFFFFFFFF),
    cardAlt = Color(0xFFF8FAFE),
    text = Color(0xFF172033),
    sub = Color(0xFF5F6B7D),
    muted = Color(0xFF9AA6B8),
    line = Color(0xFFE7ECF5),
    primary = Color(0xFF2F6BFF),
    primarySoft = Color(0xFFEAF1FF),
    green = Color(0xFF18A96B),
    greenSoft = Color(0xFFE8F8F0),
    amber = Color(0xFFE8911A),
    amberSoft = Color(0xFFFFF4E3),
    red = Color(0xFFE5484D),
    redSoft = Color(0xFFFDECEC),
    purple = Color(0xFF7C5CFC),
    purpleSoft = Color(0xFFF0ECFF),
    bubbleMe = Color(0xFF2F6BFF),
    bubbleMeSoft = Color(0xFFE8F1FF),
    bubbleOther = Color(0xFFFFFFFF),
    darkBg = Color(0xFF0E1420),
    darkCard = Color(0xFF172033),
)

val DarkPalette = AppPalette(
    bg = Color(0xFF0E1420),
    card = Color(0xFF172033),
    cardAlt = Color(0xFF1D2940),
    text = Color(0xFFEAF0FF),
    sub = Color(0xFFA7B4C9),
    muted = Color(0xFF6F7D93),
    line = Color(0xFF24324A),
    primary = Color(0xFF5B8CFF),
    primarySoft = Color(0xFF1E3159),
    green = Color(0xFF2ED18B),
    greenSoft = Color(0xFF123528),
    amber = Color(0xFFF0A93A),
    amberSoft = Color(0xFF3A2B12),
    red = Color(0xFFFF6B70),
    redSoft = Color(0xFF3A1A1D),
    purple = Color(0xFF9A80FF),
    purpleSoft = Color(0xFF2A2350),
    bubbleMe = Color(0xFF3F6FE8),
    bubbleMeSoft = Color(0xFF2A3B5C),
    bubbleOther = Color(0xFF1D2940),
    darkBg = Color(0xFF0B1019),
    darkCard = Color(0xFF131B2B),
)

val LocalPalette = staticCompositionLocalOf { LightPalette }

@Composable
fun ImChatTheme(themeMode: String, fontScale: Float = 1f, content: @Composable () -> Unit) {
    val dark = when (themeMode) {
        "dark" -> true
        "light" -> false
        else -> isSystemInDarkTheme()
    }
    val palette = if (dark) DarkPalette else LightPalette
    val colorScheme = if (dark) {
        darkColorScheme(
            primary = palette.primary,
            background = palette.bg,
            surface = palette.card,
            onBackground = palette.text,
            onSurface = palette.text,
        )
    } else {
        lightColorScheme(
            primary = palette.primary,
            background = palette.bg,
            surface = palette.card,
            onBackground = palette.text,
            onSurface = palette.text,
        )
    }
    val typography = Typography(
        bodyLarge = TextStyle(fontSize = 15.sp, color = palette.text),
        bodyMedium = TextStyle(fontSize = 14.sp, color = palette.text),
        bodySmall = TextStyle(fontSize = 12.sp, color = palette.sub),
        titleMedium = TextStyle(fontSize = 16.sp, fontWeight = FontWeight.SemiBold, color = palette.text),
        titleLarge = TextStyle(fontSize = 20.sp, fontWeight = FontWeight.Bold, color = palette.text),
    )
    val density = LocalDensity.current
    CompositionLocalProvider(
        LocalPalette provides palette,
        LocalDensity provides Density(density.density, density.fontScale * fontScale),
    ) {
        MaterialTheme(colorScheme = colorScheme, typography = typography, content = content)
    }
}
