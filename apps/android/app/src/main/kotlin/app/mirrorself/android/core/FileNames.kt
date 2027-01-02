package app.mirrorself.android.core

/** File names on their way to the home and back; they are data from outside. */
object FileNames {
    private const val PLAIN = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_.!~*'()"
    private const val MAX = 120
    private val DISPOSITION = Regex("filename=\"([^\"]*)\"")

    /** Percent-encoded UTF-8 for `x-file-name`, like JavaScript's encodeURIComponent. */
    fun encode(name: String): String = buildString {
        for (byte in name.ifBlank { "file" }.toByteArray(Charsets.UTF_8)) {
            val c = (byte.toInt() and 0xff)
            if (c < 0x80 && c.toChar() in PLAIN) append(c.toChar()) else append("%%%02X".format(c))
        }
    }

    /** The name to suggest when an original is saved. */
    fun suggested(contentDisposition: String?, fallback: String?): String {
        val named = contentDisposition?.let { DISPOSITION.find(it)?.groupValues?.get(1) }
        return clean(named) ?: clean(fallback) ?: "original"
    }

    private fun clean(name: String?): String? {
        val text = name.orEmpty()
            .map { if (it.isISOControl() || it in "/\\:*?\"<>|" || it in '\u202a'..'\u202e' || it in '\u2066'..'\u2069') '_' else it }
            .joinToString("").trim(' ', '.')
        if (text.length <= MAX) return text.ifEmpty { null }
        val extension = text.substringAfterLast('.', "").takeIf { it.length in 1..8 }?.let { ".$it" }.orEmpty()
        return text.take(MAX - extension.length) + extension
    }
}
