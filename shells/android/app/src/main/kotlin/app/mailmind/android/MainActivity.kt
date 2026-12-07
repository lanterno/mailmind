package app.mailmind.android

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
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.ViewModelProvider

/** The real mailbox and the separately stored, fictional scrolling demo. */
class MainActivity : ComponentActivity() {
    private var composeLink by mutableStateOf<MailTo?>(null)

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        readComposeLink(intent)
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
        val debug = applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0
        val showDemo = debug && intent.getBooleanExtra("demo", false)
        setContent {
            MailMindTheme {
                var demo by rememberSaveable { mutableStateOf(showDemo) }
                if (demo) {
                    BackHandler { demo = false }
                    MailListScreen(ViewModelProvider(this)[MailListModel::class.java]) { demo = false }
                } else {
                    val model = ViewModelProvider(this)[MailModel::class.java]
                    val link = composeLink
                    LaunchedEffect(model.ready, model.accounts, model.composition, link) {
                        if (link != null && model.ready && model.composition == null && model.composeLink(link)) {
                            composeLink = null
                            setIntent(Intent(Intent.ACTION_MAIN))
                        }
                    }
                    MailScreens(model) { demo = true }
                }
            }
        }
    }
}

/** Material 3 in the system's light or dark, in the wallpaper's colours where Android offers them (12 and up). */
@Composable
private fun MailMindTheme(content: @Composable () -> Unit) {
    val dark = isSystemInDarkTheme()
    val colors = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
        val context = LocalContext.current
        if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
    } else {
        if (dark) darkColorScheme() else lightColorScheme()
    }
    MaterialTheme(colorScheme = colors, content = content)
}
