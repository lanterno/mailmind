package app.mailmind.android

import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import android.print.PrintManager
import android.webkit.CookieManager
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import java.io.ByteArrayInputStream

internal data class FormattedDocument(val html: String, val title: String, val allowsImages: Boolean)

@Composable
internal fun FormattedMail(
    document: FormattedDocument,
    back: () -> Unit,
    inline: Boolean = false,
    actions: @Composable RowScope.() -> Unit = {},
) {
    val context = LocalContext.current
    var link by remember { mutableStateOf<Uri?>(null) }
    var noHandler by remember { mutableStateOf(false) }
    var find by remember { mutableStateOf(false) }
    var term by rememberSaveable { mutableStateOf("") }
    val view = remember(context, document) {
        WebView(context).apply {
            settings.javaScriptEnabled = false
            settings.allowFileAccess = false
            settings.allowContentAccess = false
            settings.useWideViewPort = true
            settings.loadWithOverviewMode = true
            settings.blockNetworkLoads = !document.allowsImages
            settings.mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
            CookieManager.getInstance().setAcceptThirdPartyCookies(this, false)
            webViewClient = object : WebViewClient() {
                override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                    val url = request.url
                    if (request.isForMainFrame && request.hasGesture() && url.scheme in EXTERNAL_SCHEMES) {
                        link = url
                    }
                    return true
                }

                override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? {
                    val url = request.url
                    val imageRequest = document.allowsImages && !request.isForMainFrame &&
                        url.scheme == "https" && url.userInfo == null
                    if (url.scheme == "data" || imageRequest) return null
                    return WebResourceResponse("text/plain", "utf-8", ByteArrayInputStream(byteArrayOf()))
                }
            }
            loadDataWithBaseURL(null, withContentPolicy(document), "text/html", "utf-8", null)
        }
    }

    DisposableEffect(view) { onDispose { view.destroy() } }
    if (!inline) {
    Header(document.title, back)
    Row(Modifier.padding(horizontal = 12.dp)) {
        TextButton(onClick = {
            find = !find
            if (!find) view.clearMatches()
        }) { MeadowAction(MeadowGlyph.SEARCH, "Find") }
        TextButton(onClick = {
            context.getSystemService(PrintManager::class.java)
                ?.print("MailMind message", view.createPrintDocumentAdapter("MailMind message"), null)
        }) { MeadowAction(MeadowGlyph.PRINT, "Print") }
    }
    Row(Modifier.padding(horizontal = 12.dp), content = actions)
    if (find) Row(Modifier.padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            MailField(term, {
                term = it
                if (it.isBlank()) view.clearMatches() else view.findAllAsync(it)
            }, "Find text")
        }
        TextButton(onClick = { view.findNext(true) }, enabled = term.isNotBlank()) { MeadowAction(MeadowGlyph.CHEVRON, "Next") }
    }
    }
    AndroidView(factory = { view }, modifier = if (inline) Modifier.fillMaxWidth() else Modifier.fillMaxSize())

    link?.let { url ->
        AlertDialog(
            onDismissRequest = { link = null },
            title = { Text("Open link?") },
            text = { Text(url.toString()) },
            confirmButton = {
                TextButton(onClick = {
                    val action = if (url.scheme == "mailto") Intent.ACTION_SENDTO else Intent.ACTION_VIEW
                    try {
                        context.startActivity(Intent(action, url))
                    } catch (_: ActivityNotFoundException) {
                        noHandler = true
                    }
                    link = null
                }) { MeadowAction(MeadowGlyph.CHEVRON, "Open") }
            },
            dismissButton = { TextButton(onClick = { link = null }) { MeadowAction(MeadowGlyph.CLOSE, "Cancel") } },
        )
    }
    if (noHandler) AlertDialog(
        onDismissRequest = { noHandler = false },
        title = { Text("This link couldn’t open") },
        confirmButton = { TextButton(onClick = { noHandler = false }) { MeadowAction(MeadowGlyph.CLOSE, "Close") } },
    )
}

private val EXTERNAL_SCHEMES = setOf("https", "http", "mailto")

private fun withContentPolicy(document: FormattedDocument): String {
    // The host's CSP header is not retained by WebView's loadDataWithBaseURL.
    val images = if (document.allowsImages) "data: https:" else "data:"
    val meta = """<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src $images; style-src 'unsafe-inline'; font-src data:; base-uri 'none'; form-action 'none'">"""
    return if ("<head>" in document.html) {
        document.html.replaceFirst("<head>", "<head>$meta")
    } else {
        "<!doctype html><html><head>$meta</head><body>${document.html}</body></html>"
    }
}
