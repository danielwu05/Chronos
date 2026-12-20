package io.github.danielwu05.chronos

import java.util.Locale
import kotlin.math.roundToInt

data class AndroidPillPalette(
    val text: Int,
    val muted: Int,
    val primary: Int,
    val warning: Int,
    val danger: Int,
    val bg: Int,
    val card: Int,
    val line: Int,
    val radiusMdDp: Float,
    val borderWidthDp: Float
)

/**
 * Color, radius, and border tokens mirrored 1:1 from `rust/src/pill_theme.rs`
 * and `lib/theme/chronos_styles.dart`.
 */
object AndroidPillTheme {
    private data class Row(
        val style: String,
        val dark: Boolean,
        val text: Int,
        val muted: Int,
        val primary: Int,
        val warning: Int,
        val danger: Int,
        val bg: Int,
        val card: Int,
        val line: Int,
        val radiusMd: Float,
        val borderWidth: Float
    )

    private fun rgb(hex: Int): Int = (0xFF shl 24) or (hex and 0x00FFFFFF)

    private val palettes = listOf(
        Row("minimalSlate", false, 0x111827, 0x525866, 0x0F766E, 0xB45309, 0xDC2626, 0xFAFAFB, 0xFFFFFF, 0xE5E7EB, 8f, 1f),
        Row("minimalSlate", true, 0xF3F4F6, 0x9CA3AF, 0x2DD4BF, 0xFBBF24, 0xF87171, 0x0B0C0E, 0x14161B, 0x23262F, 8f, 1f),
        Row("iosClean", false, 0x1C1C1E, 0x5C5C60, 0x0062CC, 0xA85500, 0xC91C17, 0xF2F2F7, 0xFFFFFF, 0xD1D1D6, 16f, 0.8f),
        Row("iosClean", true, 0xFFFFFF, 0xAEAEB2, 0x3898FF, 0xFFB340, 0xFF6961, 0x000000, 0x1C1C1E, 0x38383A, 16f, 0.8f),
        Row("techOps", false, 0x0F172A, 0x475569, 0x0369A1, 0xB45309, 0xBE123C, 0xF0F4F8, 0xFFFFFF, 0xCBD5E1, 4f, 1f),
        Row("techOps", true, 0xF1F5F9, 0x94A3B8, 0x22D3EE, 0xFBBF24, 0xFB7185, 0x080C12, 0x121926, 0x24344D, 4f, 1f),
        Row("warmStudio", false, 0x1C1917, 0x57534E, 0xB45309, 0xA16207, 0xB91C1C, 0xFAF7F2, 0xFFFFFF, 0xE4DDD1, 12f, 1f),
        Row("warmStudio", true, 0xF5F5F4, 0xA8A29E, 0xF59E0B, 0xFBBF24, 0xF87171, 0x151311, 0x211E1A, 0x38322C, 12f, 1f),
        Row("brutalist", false, 0x09090B, 0x3F3F46, 0x09090B, 0xB45309, 0xDC2626, 0xF4F1E8, 0xFFFFFF, 0x09090B, 0f, 2f),
        Row("brutalist", true, 0xFAFAFA, 0xD4D4D8, 0xFDE047, 0xFBBF24, 0xFB7185, 0x09090B, 0x18181B, 0xFACC15, 0f, 2f),
        Row("playful", false, 0x2E1065, 0x5B4B7A, 0x7C3AED, 0xB45309, 0xBE123C, 0xFFF8F3, 0xFFFFFF, 0xE2D4F0, 20f, 1.2f),
        Row("playful", true, 0xFAF5FF, 0xC4B5FD, 0xC4B5FD, 0xFCD34D, 0xFDA4AF, 0x1A1426, 0x28203B, 0x4B3D6B, 20f, 1.2f),
        Row("aurora", false, 0x11183C, 0x4B5580, 0x6D28D9, 0xB45309, 0xBE123C, 0xF3F4FC, 0xFFFFFF, 0xC7CEE8, 12f, 1f),
        Row("aurora", true, 0xF1F5FF, 0xA5B4FC, 0xA78BFA, 0xFBBF24, 0xFB7185, 0x070B1A, 0x121A36, 0x2A386B, 12f, 1f),
        Row("highContrast", false, 0x000000, 0x262626, 0x0033CC, 0x7A3E00, 0x990000, 0xFFFFFF, 0xFFFFFF, 0x000000, 8f, 2f),
        Row("highContrast", true, 0xFFFFFF, 0xE5E5E5, 0x70C4FF, 0xFFD54F, 0xFF8A80, 0x000000, 0x0D0D0D, 0xFFFFFF, 8f, 2f)
    )

    fun resolveDark(themeMode: String?, systemNightMode: Boolean): Boolean {
        return when (themeMode?.trim()?.lowercase(Locale.US)) {
            "light" -> false
            "dark" -> true
            "system" -> systemNightMode
            else -> true
        }
    }

    fun palette(style: String?, dark: Boolean): AndroidPillPalette {
        val cleanStyle = style?.trim().orEmpty()
        val row = palettes.firstOrNull { it.style == cleanStyle && it.dark == dark }
            ?: palettes.first { it.style == "minimalSlate" && it.dark == dark }
        return AndroidPillPalette(
            text = rgb(row.text),
            muted = rgb(row.muted),
            primary = rgb(row.primary),
            warning = rgb(row.warning),
            danger = rgb(row.danger),
            bg = rgb(row.bg),
            card = rgb(row.card),
            line = rgb(row.line),
            radiusMdDp = row.radiusMd,
            borderWidthDp = row.borderWidth
        )
    }

    fun resolve(style: String?, themeMode: String?, systemNightMode: Boolean): AndroidPillPalette {
        return palette(style, resolveDark(themeMode, systemNightMode))
    }

    fun accentColor(palette: AndroidPillPalette, urgency: PillUrgency): Int {
        return when (urgency) {
            PillUrgency.DANGER -> palette.danger
            PillUrgency.WARNING -> palette.warning
            PillUrgency.NORMAL -> palette.primary
        }
    }

    fun withAlpha(color: Int, alphaFraction: Float): Int {
        val alpha = (alphaFraction.coerceIn(0.15f, 1.0f) * 255f).roundToInt().coerceIn(0, 255)
        return ((alpha and 0xFF) shl 24) or (color and 0x00FFFFFF)
    }
}
