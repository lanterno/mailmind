package app.mailmind.android

import android.app.Activity
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.net.MailTo
import android.net.ParseException
import android.os.Bundle
import androidx.activity.compose.BackHandler
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.ui.graphics.Color
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.core.view.WindowCompat
import androidx.lifecycle.ViewModelProvider

/** The real mailbox and the separately stored, fictional scrolling demo. */
class MainActivity : ComponentActivity() {
    private var composeLink by mutableStateOf<MailTo?>(null)
    private var notificationTarget by mutableStateOf<NotificationTarget?>(null)
    private var mailbox: MailModel? = null

    override fun onStart() {
        super.onStart()
        mailbox?.setForeground(true)
    }

    override fun onStop() {
        mailbox?.setForeground(false)
        super.onStop()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        readComposeLink(intent)
        notificationTarget = NotificationTarget.from(intent)
    }

    private fun readComposeLink(intent: Intent) {
        val link = intent.dataString ?: return
        if (intent.action != Intent.ACTION_SENDTO || !MailTo.isMailTo(link)) return
        composeLink = try {
            MailTo.parse(link)
        } catch (_: ParseException) {
            null
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        readComposeLink(intent)
        notificationTarget = NotificationTarget.from(intent)
        val debug = applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0
        val showDemo = debug && intent.getBooleanExtra("demo", false)
        setContent {
            var demo by rememberSaveable { mutableStateOf(showDemo) }
            val target = notificationTarget
            LaunchedEffect(target) { if (target != null) demo = false }
            if (demo) {
                MailMindTheme(MailPreferences()) {
                    BackHandler { demo = false }
                    MailListScreen(ViewModelProvider(this)[DemoModel::class.java].list) { demo = false }
                }
            } else {
                val model = ViewModelProvider(this)[MailModel::class.java]
                mailbox = model
                val link = composeLink
                LaunchedEffect(model.ready, model.accounts, model.composition, link) {
                    if (link != null && model.ready && model.composition == null && model.composeLink(link)) {
                        composeLink = null
                        setIntent(Intent(Intent.ACTION_MAIN))
                    }
                }
                // It opens once what is being written is put away, never beneath it.
                LaunchedEffect(model.ready, model.composition == null, target) {
                    if (model.ready && model.composition == null && target != null) {
                        notificationTarget = null
                        setIntent(Intent(Intent.ACTION_MAIN))
                        model.readNotification(target)
                    }
                }
                MailMindTheme(model.preferences) { MailScreens(model) { demo = true } }
            }
        }
    }
}

/** Meadow colors follow the selected appearance and system contrast preferences. */
@OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun MailMindTheme(preferences: MailPreferences, content: @Composable () -> Unit) {
    val systemDark = isSystemInDarkTheme()
    val dark = when (preferences.theme) {
        "night", "dusk" -> true
        "day" -> false
        else -> systemDark
    }
    val colors = if (dark) darkColorScheme(
        primary = Color(0xFFF0CB8B), onPrimary = Color(0xFF35270F),
        primaryContainer = Color(0xFF4E3D24), onPrimaryContainer = Color(0xFFFFE6B9),
        secondaryContainer = Color(0xFF303F48), onSecondaryContainer = Color(0xFFDFEDF0),
        tertiary = Color(0xFFE7BA78), tertiaryContainer = Color(0xFF4F3C26), onTertiaryContainer = Color(0xFFFFE6BA),
        background = Color(0xFF121A26), surface = Color(0xFF121A26),
        surfaceContainerLow = Color(0xFF1A2533), surfaceContainer = Color(0xFF202C3A),
        surfaceContainerHigh = Color(0xFF293646), surfaceVariant = Color(0xFF303D4A),
        onSurface = Color(0xFFF4EDDC), onSurfaceVariant = Color(0xFFC9C0AF),
        outline = Color(0xFF918777), outlineVariant = Color(0xFF414B54),
    ) else lightColorScheme(
        primary = Color(0xFF344C3B), onPrimary = Color.White,
        primaryContainer = Color(0xFFDFEBDA), onPrimaryContainer = Color(0xFF253E2D),
        secondaryContainer = Color(0xFFE5EBE0), onSecondaryContainer = Color(0xFF303E35),
        tertiary = Color(0xFF80561F), tertiaryContainer = Color(0xFFF4E4C4), onTertiaryContainer = Color(0xFF5C3C16),
        surface = Color(0xFFF9F5EC), background = Color(0xFFF9F5EC),
        surfaceContainerLow = Color(0xFFFFFDF7), surfaceContainer = Color(0xFFF1EADF),
        surfaceContainerHigh = Color(0xFFF9EDD4), surfaceVariant = Color(0xFFF0EADB),
        onSurface = Color(0xFF272620), onSurfaceVariant = Color(0xFF59574D),
        outline = Color(0xFF817765), outlineVariant = Color(0xFFDDD2C0),
    )
    val meadow = if (preferences.theme == "dusk") colors.copy(
        surface = Color(0xFF241E26), background = Color(0xFF241E26),
        surfaceContainerLow = Color(0xFF302732), surfaceContainer = Color(0xFF382D38),
        surfaceContainerHigh = Color(0xFF44343D), outlineVariant = Color(0xFF564551),
    ) else colors
    val palette = if (preferences.highContrast) {
        val surface = if (dark) Color.Black else Color.White
        val ink = if (dark) Color.White else Color.Black
        meadow.copy(
            surface = surface, background = surface, onSurface = ink, onBackground = ink,
            surfaceContainerLow = surface, surfaceContainer = surface, surfaceContainerHigh = surface,
            onSurfaceVariant = ink, outline = ink, outlineVariant = ink,
        )
    } else meadow
    val view = LocalView.current
    val activity = LocalContext.current as? Activity
    SideEffect {
        if (activity != null) {
            val insets = WindowCompat.getInsetsController(activity.window, view)
            insets.isAppearanceLightStatusBars = !dark
            insets.isAppearanceLightNavigationBars = !dark
        }
    }
    androidx.compose.material3.MaterialExpressiveTheme(colorScheme = palette, content = content)
}
