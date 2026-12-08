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
                    MailListScreen(ViewModelProvider(this)[MailListModel::class.java]) { demo = false }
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
                LaunchedEffect(model.ready, model.busy, target) {
                    if (model.ready && !model.busy && target != null) {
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
        primary = Color(0xFFA9C5EC), onPrimary = Color(0xFF142F4D),
        primaryContainer = Color(0xFF344A57), onPrimaryContainer = Color(0xFFE0EDD9),
        surface = Color(0xFF141E30), background = Color(0xFF141E30),
    ) else lightColorScheme(
        primary = Color(0xFF2D4B70), onPrimary = Color.White,
        primaryContainer = Color(0xFFE0EADB), onPrimaryContainer = Color(0xFF304A36),
        surface = Color(0xFFFCF9F2), background = Color(0xFFFCF9F2),
        surfaceVariant = Color(0xFFF0EADB), onSurface = Color(0xFF24221E),
    )
    val palette = if (preferences.highContrast) {
        if (dark) colors.copy(surface = Color.Black, background = Color.Black, onSurface = Color.White, onBackground = Color.White)
        else colors.copy(surface = Color.White, background = Color.White, onSurface = Color.Black, onBackground = Color.Black)
    } else if (preferences.theme == "dusk") {
        colors.copy(surface = Color(0xFF2C2334), background = Color(0xFF2C2334))
    } else {
        colors
    }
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
