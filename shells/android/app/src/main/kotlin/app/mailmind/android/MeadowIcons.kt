package app.mailmind.android

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.unit.dp
import app.mailmind.core.FilingVerb

// Line drawings shared in shape and weight with the Meadow icon sprite in web/index.html.
internal enum class MeadowGlyph(val outline: String) {
    SPARK("M12 2l2.6 7.4L22 12l-7.4 2.6L12 22l-2.6-7.4L2 12l7.4-2.6z"),
    PRINT("M7 8V3h10v5 M7 17H3V9h18v8h-4 M7 14h10v7H7z M17 11h1"),
    CLOSE("M6 6l12 12 M18 6 6 18"),
    ARCHIVE("M3 4h18v5H3z M5 9v11h14V9 M10 13h4"),
    BLOCK("M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0 M6 6l12 12"),
    CHEVRON("M9 5l7 7-7 7"),
    BACK("M20 12H4 M11 5l-7 7 7 7"),
    FOLDER("M3 7V5h6l3 3h9v11H3z"),
    CHECK("M4 12l5 5L20 6"),
    TRASH("M3 6h18 M9 6V3h6v3 M6 6l1 15h10l1-15 M10 10v7 M14 10v7"),
    SETTINGS("M3 6h8m5 0h5 M3 17h3m5 0h10 M11 3h5v6h-5z M6 14h5v6H6z"),
    REFRESH("M20 10a8 8 0 1 0-1 7 M20 4v6h-6"),
    DOCUMENT("M5 3h9l5 5v13H5z M14 3v6h5 M8 13h8 M8 17h6"),
    EYE("M2 12q10-15 20 0-10 15-20 0z M15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0"),
    INBOX("M3.5 13.5h4.6l1.6 2.5h4.6l1.6-2.5h4.6 M6.2 5h11.6l2.7 8.5V18a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2v-4.5z"),
    PEN("M4 20h4L19.2 8.8a2.8 2.8 0 0 0-4-4L4 16z M13.5 6.5l4 4"),
    SEARCH("M17.5 11a6.5 6.5 0 1 1-13 0 6.5 6.5 0 1 1 13 0 M20 20l-4.2-4.2"),
    ACCOUNTS("M16 8a4 4 0 1 1-8 0 4 4 0 1 1 8 0 M4 20a8 8 0 0 1 16 0"),
    REPLY("M9.5 6.5 4 12l5.5 5.5 M4 12h10a6 6 0 0 1 6 6v1"),
    MORE("M5 12h.2 M12 12h.2 M19 12h.2"),
    CLIP("M20 11.3l-8.1 8.1a5 5 0 0 1-7.1-7.1l8.4-8.4a3.3 3.3 0 0 1 4.7 4.7l-8.4 8.4a1.7 1.7 0 0 1-2.4-2.4l7.7-7.7"),
    SEND("M20.5 3.5 10 14 M20.5 3.5 14 20.5l-4-6.5-6.5-4z"),
    CLOCK("M20.5 12a8.5 8.5 0 1 1-17 0 8.5 8.5 0 1 1 17 0 M12 7.5V12l3 2"),
    MAIL("M5 5.5h14a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-9a2 2 0 0 1 2-2z M3.5 7l8.5 6 8.5-6"),
    STAR("M12 3.8l2.5 5.2 5.7.8-4.1 4 1 5.6L12 16.7l-5.1 2.7 1-5.6-4.1-4 5.7-.8z"),
}

@Composable
internal fun MeadowIcon(glyph: MeadowGlyph, modifier: Modifier = Modifier.size(20.dp), color: Color = LocalContentColor.current, filled: Boolean = false) {
    val path = remember(glyph) { PathParser().parsePathString(glyph.outline).toPath() }
    Canvas(modifier) {
        scale(size.width / 24f, size.height / 24f, Offset.Zero) {
            if (filled) drawPath(path, color)
            drawPath(path, color, style = Stroke(
                width = if (glyph == MeadowGlyph.MORE) 2.6f else 1.75f,
                cap = StrokeCap.Round,
                join = StrokeJoin.Round,
            ))
        }
    }
}

@Composable
internal fun MeadowAction(glyph: MeadowGlyph, label: String) {
    Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
        MeadowIcon(glyph, Modifier.size(17.dp))
        Text(label)
    }
}

internal val FilingVerb.glyph: MeadowGlyph
    get() = when (this) {
        FilingVerb.ARCHIVE -> MeadowGlyph.ARCHIVE
        FilingVerb.TRASH -> MeadowGlyph.TRASH
        FilingVerb.JUNK -> MeadowGlyph.BLOCK
    }
