package app.mailmind.android

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Checkbox
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.mailmind.core.MessageRow

private val Ivory = Color(0xFFFFF3DC)
private val Brass = Color(0xFFE5BC79)

/** The cottage and hills are rendered from the shared Meadow scene in web/src/lib/ui/Scene.tsx. */
@Composable
internal fun MeadowHeading(title: String, theme: String, welcome: Boolean = false) {
    MeadowIllustration(theme, Modifier.padding(horizontal = 16.dp, vertical = 6.dp)) {
        Column(
            Modifier.fillMaxWidth()
                .background(Brush.horizontalGradient(listOf(Color(0xF5111F27), Color(0x9E172729), Color.Transparent)))
                .heightIn(min = if (welcome) 208.dp else 108.dp)
                .padding(horizontal = 20.dp, vertical = 14.dp),
            verticalArrangement = Arrangement.Bottom,
        ) {
            if (welcome) {
                Surface(
                    modifier = Modifier.padding(bottom = 10.dp), shape = CircleShape,
                    color = Color(0xB52B342D), border = BorderStroke(1.dp, Brass),
                ) {
                    MeadowIcon(MeadowGlyph.MAIL, Modifier.padding(9.dp).size(20.dp), Ivory)
                }
            } else {
                Text("MailMind", color = Brass, style = MaterialTheme.typography.labelLarge, letterSpacing = 1.sp)
            }
            Text(title, Modifier.semantics { heading() }, color = Ivory,
                fontFamily = FontFamily.Serif, style = MaterialTheme.typography.headlineLarge)
        }
    }
}

@Composable
internal fun MeadowIllustration(theme: String, modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    val art = when (theme) {
        "day" -> R.drawable.meadow_day
        "dusk" -> R.drawable.meadow_dusk
        "night" -> R.drawable.meadow_night
        else -> if (isSystemInDarkTheme()) R.drawable.meadow_night else R.drawable.meadow_day
    }
    val zoom = remember { Animatable(1.05f) }
    LaunchedEffect(Unit) { zoom.animateTo(1f, tween(850)) }
    Box(modifier.fillMaxWidth().clip(RoundedCornerShape(24.dp))) {
        Image(
            painterResource(art), null,
            Modifier.matchParentSize().graphicsLayer { scaleX = zoom.value; scaleY = zoom.value },
            contentScale = ContentScale.Crop, alignment = Alignment.CenterEnd,
        )
        content()
    }
}

@Composable
internal fun MeadowEmpty(theme: String, glyph: MeadowGlyph, message: String) {
    MeadowIllustration(theme, Modifier.padding(vertical = 8.dp)) {
        Box(Modifier.fillMaxWidth().heightIn(min = 132.dp).padding(16.dp), contentAlignment = Alignment.BottomStart) {
            Surface(shape = MaterialTheme.shapes.large, color = MaterialTheme.colorScheme.surface) {
                Row(Modifier.padding(horizontal = 16.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    MeadowIcon(glyph)
                    Text(message, style = MaterialTheme.typography.titleSmall)
                }
            }
        }
    }
}

@Composable
internal fun SenderSeal(sender: String, unread: Boolean) {
    val colors = MaterialTheme.colorScheme
    val seal = if (unread) colors.tertiaryContainer else colors.secondaryContainer
    val ink = if (unread) colors.onTertiaryContainer else colors.onSecondaryContainer
    Surface(shape = CircleShape, color = seal, contentColor = ink, border = BorderStroke(1.dp, ink.copy(alpha = .26f))) {
        Box(Modifier.size(42.dp), contentAlignment = Alignment.Center) {
            val initials = sender.trim().split(Regex("\\s+"), limit = 3).take(2)
                .mapNotNull { it.firstOrNull() }.joinToString("").uppercase()
            Text(initials, fontFamily = FontFamily.Serif, style = MaterialTheme.typography.titleMedium)
        }
    }
}


@Composable
internal fun MailboxMessageCard(
    row: MessageRow,
    who: Who,
    saysWhy: Boolean, // its words on when say why it is in the list, and take a line of their own
    selecting: Boolean,
    checked: Boolean,
    verticalPadding: Dp,
    modifier: Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val shape = RoundedCornerShape(20.dp)
    Surface(
        shape = shape,
        color = when {
            checked -> colors.secondaryContainer
            row.unread -> colors.surfaceContainerHigh
            else -> colors.surfaceContainerLow
        },
        contentColor = if (checked) colors.onSecondaryContainer else colors.onSurface,
        border = BorderStroke(
            1.dp, if (row.unread || checked) colors.tertiary.copy(alpha = .55f) else colors.outlineVariant,
        ),
    ) {
        Row(
            Modifier.fillMaxWidth().clip(shape).then(modifier).padding(horizontal = 12.dp, vertical = verticalPadding),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (selecting) {
                Checkbox(checked, onCheckedChange = null, modifier = Modifier.padding(end = 12.dp))
            } else {
                SenderSeal(who.initials, unread = row.unread)
                Spacer(Modifier.width(10.dp))
            }
            Column(Modifier.weight(1f)) {
                Row(
                    Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    if (row.unread) Surface(Modifier.size(6.dp), shape = CircleShape, color = colors.tertiary) {}
                    Text(
                        who.words, Modifier.weight(1f), style = MaterialTheme.typography.labelLarge,
                        fontWeight = if (row.unread) FontWeight.Bold else FontWeight.Medium,
                        maxLines = 1, overflow = TextOverflow.Ellipsis,
                    )
                    if (row.flagged) MeadowIcon(MeadowGlyph.STAR, Modifier.size(14.dp), colors.tertiary)
                    if (row.count > 1u) Text("${row.count}", style = MaterialTheme.typography.labelSmall)
                    if (!saysWhy) Text(row.`when`, style = MaterialTheme.typography.labelSmall)
                }
                if (saysWhy) Text(row.`when`, style = MaterialTheme.typography.labelSmall)
                Text(
                    row.title, style = MaterialTheme.typography.titleSmall,
                    fontWeight = if (row.unread) FontWeight.Bold else FontWeight.Medium,
                )
                if (row.snippet.isNotBlank()) Text(
                    row.snippet, style = MaterialTheme.typography.bodySmall, maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

/** Where a card is still to come from the core. */
@Composable
internal fun MailboxCardPlaceholder() {
    Surface(
        Modifier.fillMaxWidth().height(92.dp), shape = RoundedCornerShape(20.dp),
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
    ) {}
}
