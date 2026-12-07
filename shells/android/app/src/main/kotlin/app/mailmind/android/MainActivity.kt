package app.mailmind.android

import android.content.pm.ApplicationInfo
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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.ViewModelProvider

/** The real mailbox and the separately stored, fictional scrolling demo. */
class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val debug = applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0
        val showDemo = debug && intent.getBooleanExtra("demo", false)
        setContent {
            MailMindTheme {
                var demo by rememberSaveable { mutableStateOf(showDemo) }
                if (demo) {
                    BackHandler { demo = false }
                    MailListScreen(ViewModelProvider(this)[MailListModel::class.java]) { demo = false }
                } else {
                    MailScreens(ViewModelProvider(this)[MailModel::class.java]) { demo = true }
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
