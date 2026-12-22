package app.mailmind.android

import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.runtime.rememberCoroutineScope
import kotlinx.coroutines.launch
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp

internal class MailCommand(val label: String, val icon: MeadowGlyph, val enabled: Boolean = true, val run: () -> Unit)

@Composable
internal fun CommandGrid(commands: List<MailCommand>, compact: Boolean = false) {
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val columns = if (maxWidth >= 540.dp) 4 else if (compact) 3 else 2
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            for (group in commands.chunked(columns)) {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    for (command in group) {
                        Surface(onClick = command.run, enabled = command.enabled,
                            modifier = Modifier.weight(1f).alpha(if (command.enabled) 1f else .5f),
                            shape = MaterialTheme.shapes.large, color = MaterialTheme.colorScheme.surfaceContainerHigh) {
                            Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                MeadowIcon(command.icon, color = MaterialTheme.colorScheme.primary)
                                Text(command.label, style = MaterialTheme.typography.labelLarge)
                            }
                        }
                    }
                    repeat(columns - group.size) { Spacer(Modifier.weight(1f)) }
                }
            }
        }
    }
}

@Composable
internal fun DestinationRow(label: String, icon: MeadowGlyph, detail: String? = null, enabled: Boolean = true, click: () -> Unit) {
    Surface(onClick = click, enabled = enabled, shape = MaterialTheme.shapes.medium, color = MaterialTheme.colorScheme.surfaceContainer) {
        Row(Modifier.fillMaxWidth().heightIn(min = 60.dp).padding(horizontal = 16.dp, vertical = 9.dp),
            horizontalArrangement = Arrangement.spacedBy(14.dp), verticalAlignment = Alignment.CenterVertically) {
            Surface(shape = MaterialTheme.shapes.medium, color = MaterialTheme.colorScheme.secondaryContainer) {
                MeadowIcon(icon, Modifier.padding(9.dp).size(20.dp))
            }
            Column(Modifier.weight(1f)) {
                Text(label, style = MaterialTheme.typography.titleSmall)
                if (detail != null) Text(detail, style = MaterialTheme.typography.bodySmall)
            }
            MeadowIcon(MeadowGlyph.CHEVRON, Modifier.size(16.dp))
        }
    }
}

@Composable
internal fun GroupLabel(label: String) {
    Text(label, Modifier.padding(top = 12.dp, bottom = 4.dp), color = MaterialTheme.colorScheme.primary,
        style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.Bold)
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun Dashboard(title: String, back: (() -> Unit)? = null, first: @Composable ColumnScope.() -> Unit, second: @Composable ColumnScope.() -> Unit) {
    val scroll = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    Column(Modifier.fillMaxSize().nestedScroll(scroll.nestedScrollConnection)) {
        LargeTopAppBar(title = { Text(title) }, navigationIcon = {
            if (back != null) IconButton(onClick = back, modifier = Modifier.semantics { contentDescription = "Back" }) { MeadowIcon(MeadowGlyph.BACK) }
        }, windowInsets = WindowInsets(0), scrollBehavior = scroll)
        BoxWithConstraints(Modifier.fillMaxWidth()) {
            val wide = maxWidth >= 600.dp
            Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(start = 16.dp, end = 16.dp, bottom = 24.dp)) {
                if (wide) Row(horizontalArrangement = Arrangement.spacedBy(24.dp)) {
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp), content = first)
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp), content = second)
                } else {
                    Column(verticalArrangement = Arrangement.spacedBy(4.dp), content = first)
                    Column(verticalArrangement = Arrangement.spacedBy(4.dp), content = second)
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun MessageActionPanel(subject: String, dismiss: () -> Unit, commands: @Composable ColumnScope.() -> Unit) {
    val panel: @Composable () -> Unit = {
        Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text("Message actions", style = MaterialTheme.typography.headlineSmall)
                    Text(subject, style = MaterialTheme.typography.bodyMedium, maxLines = 1,
                        overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
                }
                IconButton(onClick = dismiss, modifier = Modifier.semantics { contentDescription = "Close" }) {
                    MeadowIcon(MeadowGlyph.CLOSE)
                }
            }
            Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()).padding(bottom = 20.dp), content = commands)
        }
    }
    if (androidx.compose.ui.platform.LocalConfiguration.current.screenWidthDp >= 600) {
        Dialog(onDismissRequest = dismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
            Surface(modifier = Modifier.widthIn(max = 780.dp).fillMaxWidth(.9f).fillMaxHeight(.82f),
                shape = MaterialTheme.shapes.extraLarge, tonalElevation = 4.dp) {
                Box(Modifier.padding(top = 20.dp)) { panel() }
            }
        }
    } else {
        ModalBottomSheet(onDismissRequest = dismiss, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) { panel() }
    }
}

@Composable
internal fun ActionPages(organize: List<MailCommand>, followUp: List<MailCommand>) {
    BoxWithConstraints(Modifier.fillMaxWidth().padding(top = 12.dp)) {
        if (maxWidth >= 540.dp) {
            Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                Column(Modifier.weight(1f)) { GroupLabel("Organize"); CommandGrid(organize) }
                Column(Modifier.weight(1f)) { GroupLabel("Follow up"); CommandGrid(followUp) }
            }
        } else {
            val pager = rememberPagerState { 2 }
            val scope = rememberCoroutineScope()
            Column {
                PrimaryTabRow(selectedTabIndex = pager.currentPage) {
                    listOf("Organize", "Follow up").forEachIndexed { index, label ->
                        Tab(selected = pager.currentPage == index, onClick = { scope.launch { pager.animateScrollToPage(index) } },
                            text = { Text(label) })
                    }
                }
                HorizontalPager(pager, modifier = Modifier.padding(top = 12.dp), verticalAlignment = Alignment.Top) { page ->
                    CommandGrid(if (page == 0) organize else followUp, compact = true)
                }
            }
        }
    }
}

@Composable
internal fun AccountIdentity(account: MailAccount, theme: String, open: () -> Unit) {
    val provider = when (account.kind) {
        "gentlemail" -> "GentleMail"
        "gmail" -> "Gmail"
        "proton" -> "Proton Mail"
        else -> "IMAP"
    }
    MeadowIllustration(theme) {
        Row(Modifier.fillMaxWidth().clickable(role = Role.Button, onClick = open)
            .background(Brush.horizontalGradient(listOf(Color(0xF017292C), Color(0xDB17292C), Color(0x7517292C))))
            .heightIn(min = 100.dp).padding(16.dp), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Column(Modifier.weight(1f)) {
                Text(if (account.disabled) "$provider · Disabled" else provider, color = Color.White,
                    style = MaterialTheme.typography.labelLarge)
                Text(account.alias.ifBlank { account.email }, color = Color.White, style = MaterialTheme.typography.titleLarge)
                if (account.alias.isNotBlank()) Text(account.email, color = Color.White, style = MaterialTheme.typography.bodyMedium)
            }
            MeadowIcon(MeadowGlyph.CHEVRON, color = Color.White)
        }
    }
}
