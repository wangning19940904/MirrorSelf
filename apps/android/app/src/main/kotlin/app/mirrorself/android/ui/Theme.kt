package app.mirrorself.android.ui

import android.text.format.DateFormat
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import app.mirrorself.android.core.Format
import java.time.ZoneId

/** The colours of the web console (`console.css`) that Material has no role for. */
@Immutable
class Palette(
    val muted: Color,
    val faint: Color,
    val line: Color,
    val good: Color,
    val warn: Color,
    val warnSoft: Color,
    val bad: Color,
    val badSoft: Color,
    val sleep: Color,
    val workout: Color,
    val meeting: Color,
    val transaction: Color,
    val notable: Color,
    val item: Color,
    val checkup: Color,
    val chartLine: Color,
    val chartBase: Color,
    val chartGrid: Color,
)

// `faint` is a step darker (lighter at night) than in the console, where it is
// below the contrast that small text on a phone needs.
private val LightPalette = Palette(
    muted = Color(0xFF5D6673), faint = Color(0xFF6B7482), line = Color(0xFFE3E6EB),
    good = Color(0xFF1A7A50), warn = Color(0xFF9A5B00), warnSoft = Color(0xFFFFF3DF), bad = Color(0xFFC23B3B), badSoft = Color(0xFFFDE9E9),
    sleep = Color(0xFF6C5CE7), workout = Color(0xFF1F8A5B), meeting = Color(0xFF2F6FDE), transaction = Color(0xFFB26A00),
    notable = Color(0xFFC23B3B), item = Color(0xFF00838F), checkup = Color(0xFF8E44AD),
    chartLine = Color(0xFF2F6FDE), chartBase = Color(0xFF8A93A0), chartGrid = Color(0xFFECEEF2),
)
private val DarkPalette = Palette(
    muted = Color(0xFFA3ACB8), faint = Color(0xFF8E97A4), line = Color(0xFF2A3038),
    good = Color(0xFF4CC38A), warn = Color(0xFFE2A23B), warnSoft = Color(0xFF33270F), bad = Color(0xFFF07272), badSoft = Color(0xFF3A1C1C),
    sleep = Color(0xFFA29BFE), workout = Color(0xFF4CC38A), meeting = Color(0xFF6EA0FF), transaction = Color(0xFFE2A23B),
    notable = Color(0xFFF07272), item = Color(0xFF4DD0E1), checkup = Color(0xFFC39BD3),
    chartLine = Color(0xFF6EA0FF), chartBase = Color(0xFF7B8490), chartGrid = Color(0xFF252A31),
)

private val LightColors = lightColorScheme(
    primary = Color(0xFF2F6FDE), onPrimary = Color.White,
    primaryContainer = Color(0xFFE6EEFC), onPrimaryContainer = Color(0xFF1E4FA8),
    secondary = Color(0xFF5D6673), onSecondary = Color.White,
    secondaryContainer = Color(0xFFE6EEFC), onSecondaryContainer = Color(0xFF1E4FA8),
    tertiary = Color(0xFF6C5CE7), onTertiary = Color.White,
    background = Color(0xFFF6F7F9), onBackground = Color(0xFF1B1F24),
    surface = Color(0xFFF6F7F9), onSurface = Color(0xFF1B1F24),
    surfaceVariant = Color(0xFFECEEF2), onSurfaceVariant = Color(0xFF5D6673),
    surfaceTint = Color(0xFF2F6FDE),
    surfaceContainerLowest = Color.White, surfaceContainerLow = Color.White, surfaceContainer = Color.White,
    surfaceContainerHigh = Color(0xFFF1F3F6), surfaceContainerHighest = Color(0xFFECEEF2),
    outline = Color(0xFF8A93A0), outlineVariant = Color(0xFFE3E6EB),
    error = Color(0xFFC23B3B), onError = Color.White, errorContainer = Color(0xFFFDE9E9), onErrorContainer = Color(0xFF7E2020),
)
private val DarkColors = darkColorScheme(
    primary = Color(0xFF6EA0FF), onPrimary = Color(0xFF0B1B38),
    primaryContainer = Color(0xFF1D2A42), onPrimaryContainer = Color(0xFFA9C6FF),
    secondary = Color(0xFFA3ACB8), onSecondary = Color(0xFF191D22),
    secondaryContainer = Color(0xFF1D2A42), onSecondaryContainer = Color(0xFFA9C6FF),
    tertiary = Color(0xFFA29BFE), onTertiary = Color(0xFF1C1640),
    background = Color(0xFF111418), onBackground = Color(0xFFE7EAEE),
    surface = Color(0xFF111418), onSurface = Color(0xFFE7EAEE),
    surfaceVariant = Color(0xFF252A31), onSurfaceVariant = Color(0xFFA3ACB8),
    surfaceTint = Color(0xFF6EA0FF),
    surfaceContainerLowest = Color(0xFF0D1013), surfaceContainerLow = Color(0xFF191D22), surfaceContainer = Color(0xFF191D22),
    surfaceContainerHigh = Color(0xFF20252B), surfaceContainerHighest = Color(0xFF252A31),
    outline = Color(0xFF7B8490), outlineVariant = Color(0xFF2A3038),
    error = Color(0xFFF07272), onError = Color(0xFF3A1010), errorContainer = Color(0xFF3A1C1C), onErrorContainer = Color(0xFFF9B4B4),
)

val LocalPalette = staticCompositionLocalOf { LightPalette }
val LocalFormat = staticCompositionLocalOf<Format> { error("outside MirrorSelfTheme") }

@Composable
fun MirrorSelfTheme(dark: Boolean = isSystemInDarkTheme(), content: @Composable () -> Unit) {
    val configuration = LocalConfiguration.current
    val context = LocalContext.current
    val format = remember(configuration) {
        val locale = configuration.locales[0]
        Format(locale, ZoneId.systemDefault(), { DateFormat.getBestDateTimePattern(locale, it) }, DateFormat.is24HourFormat(context))
    }
    CompositionLocalProvider(
        LocalPalette provides if (dark) DarkPalette else LightPalette,
        LocalFormat provides format,
    ) {
        MaterialTheme(
            colorScheme = if (dark) DarkColors else LightColors,
            shapes = Shapes(medium = RoundedCornerShape(10.dp), large = RoundedCornerShape(14.dp)),
            content = content,
        )
    }
}
