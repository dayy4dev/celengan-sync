package id.celengansync.nativeapp

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import java.io.File

object Images {
    private const val MAX_BYTES = 5 * 1024 * 1024

    fun readBytes(context: Context, uri: Uri): ByteArray? = runCatching {
        context.contentResolver.openInputStream(uri)?.use { stream ->
            val bytes = stream.readBytes()
            if (bytes.isEmpty() || bytes.size > MAX_BYTES) null else bytes
        }
    }.getOrNull()

    fun mimeType(context: Context, uri: Uri): String =
        context.contentResolver.getType(uri) ?: "image/jpeg"

    fun displayName(context: Context, uri: Uri): String {
        val fromProvider = runCatching {
            context.contentResolver.query(uri, null, null, null, null)?.use { cursor ->
                val index = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                if (index >= 0 && cursor.moveToFirst()) cursor.getString(index) else null
            }
        }.getOrNull()
        return fromProvider ?: uri.lastPathSegment?.substringAfterLast('/') ?: "photo.jpg"
    }

    fun fileFor(path: String): File = File(path)
}
