package app.mailmind.android

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.*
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
import androidx.compose.ui.unit.dp

/** The illustrated cottage and hills are rendered from the shared Meadow scene in web/src/lib/ui/Scene.tsx. */
@Composable
internal fun MeadowHeading(title: String, theme: String, welcome: Boolean = false) {
    val art = when (theme) {
        "day" -> R.drawable.meadow_day
        "dusk" -> R.drawable.meadow_dusk
        "night" -> R.drawable.meadow_night
        else -> if (isSystemInDarkTheme()) R.drawable.meadow_night else R.drawable.meadow_day
    }
    val zoom = remember { Animatable(1.05f) }
    LaunchedEffect(Unit) { zoom.animateTo(1f, tween(850)) }
    Box(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp)
        .clip(RoundedCornerShape(26.dp))) {
        Image(painterResource(art), null,
            Modifier.matchParentSize().graphicsLayer { scaleX = zoom.value; scaleY = zoom.value },
            contentScale = ContentScale.Crop, alignment = Alignment.CenterEnd)
        Column(Modifier.fillMaxWidth()
            .background(Brush.horizontalGradient(listOf(Color(0xDB192B31), Color(0x90192B31), Color.Transparent)))
            .heightIn(min = if (welcome) 188.dp else 92.dp)
            .padding(horizontal = 20.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.Bottom) {
            if (!welcome) Text("MailMind", color = Color.White, style = MaterialTheme.typography.labelLarge)
            Text(title, Modifier.semantics { heading() }, color = Color.White,
                fontFamily = FontFamily.Serif, style = MaterialTheme.typography.headlineLarge)
        }
    }
}
