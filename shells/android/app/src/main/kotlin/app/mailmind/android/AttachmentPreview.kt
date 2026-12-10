package app.mailmind.android

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import android.graphics.pdf.PdfRenderer
import android.os.ParcelFileDescriptor
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.unit.dp
import java.io.File
import kotlin.math.max
import kotlin.math.roundToInt

internal data class PreviewPage(val bitmap: Bitmap, val index: Int, val count: Int)

internal fun makeAttachmentPreview(
    context: Context,
    payload: ByteArray,
    contentType: String,
    index: Int,
): PreviewPage {
    if (contentType.equals("application/pdf", ignoreCase = true)) {
        val file = File.createTempFile("mailmind-preview-", ".pdf", context.cacheDir)
        try {
            file.writeBytes(payload)
            ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY).use { descriptor ->
                PdfRenderer(descriptor).use { renderer ->
                    val count = renderer.pageCount
                    if (index !in 0 until count) throw MailProblem("That PDF page is unavailable.")
                    renderer.openPage(index).use { page ->
                        val scale = minOf(1f, 1600f / max(page.width, page.height))
                        val width = (page.width * scale).roundToInt().coerceAtLeast(1)
                        val height = (page.height * scale).roundToInt().coerceAtLeast(1)
                        val image = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
                        image.eraseColor(Color.WHITE)
                        page.render(image, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
                        return PreviewPage(image, index, count)
                    }
                }
            }
        } finally {
            file.delete()
        }
    }

    val options = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(payload, 0, payload.size, options)
    var sample = 1
    while (max(options.outWidth, options.outHeight) / sample > 1600) sample *= 2
    options.inJustDecodeBounds = false
    options.inSampleSize = sample
    val bitmap = BitmapFactory.decodeByteArray(payload, 0, payload.size, options)
        ?: throw MailProblem("This attachment can't be previewed.")
    return PreviewPage(bitmap, 0, 1)
}

@Composable
internal fun AttachmentPreview(
    name: String,
    page: PreviewPage,
    busy: Boolean,
    goTo: (Int) -> Unit,
    back: () -> Unit,
) {
    Header(name, back)
    if (page.count > 1) Row(Modifier.padding(horizontal = 12.dp)) {
        TextButton(onClick = { goTo(page.index - 1) }, enabled = page.index > 0 && !busy) { MeadowAction(MeadowGlyph.BACK, "Previous page") }
        Text("${page.index + 1} of ${page.count}", Modifier.padding(12.dp))
        TextButton(onClick = { goTo(page.index + 1) }, enabled = page.index + 1 < page.count && !busy) { MeadowAction(MeadowGlyph.CHEVRON, "Next page") }
    }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(12.dp)) {
        Image(page.bitmap.asImageBitmap(), contentDescription = name, modifier = Modifier.fillMaxWidth())
    }
}
