package app.mailmind.android

import android.app.Activity
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.net.MailTo
import android.net.ParseException
import android.os.Build
import android.os.Bundle
import androidx.activity.compose.BackHandler
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.graphics.Color
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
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

/** Material 3 in the system's light or dark, in the wallpaper's colours where Android offers them (12 and up). */
@Composable
private fun MailMindTheme(preferences: MailPreferences, content: @Composable () -> Unit) {
    val systemDark = isSystemInDarkTheme()
    val dark = when (preferences.theme) {
        "night", "dusk" -> true
        "day" -> false
        else -> systemDark
    }
    val colors = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
        val context = LocalContext.current
        if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
    } else {
        if (dark) darkColorScheme() else lightColorScheme()
    }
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
    MaterialTheme(colorScheme = palette, content = content)
}
