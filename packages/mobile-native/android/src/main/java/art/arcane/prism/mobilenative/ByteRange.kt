package art.arcane.prism.mobilenative

/** Result of parsing an HTTP `Range` header against a plaintext resource of known size. */
sealed class ByteRange {
    /** Inclusive `[start, end]`; `partial` is false when no Range header was supplied. */
    data class Satisfiable(val start: Long, val end: Long, val partial: Boolean) : ByteRange()
    object Empty : ByteRange()
    object NotSatisfiable : ByteRange()

    companion object {
        /** RFC 9110 single-range parser matching the desktop and iOS loopback decryptors. */
        fun parse(header: String?, totalSize: Long): ByteRange {
            if (totalSize == 0L) return Empty
            val raw = header?.trim().orEmpty()
            if (raw.isEmpty()) return Satisfiable(0, totalSize - 1, false)
            if (!raw.lowercase().startsWith("bytes=")) return NotSatisfiable
            val first = raw.substring("bytes=".length).split(",").first().trim()
            val dash = first.indexOf('-')
            if (dash < 0) return NotSatisfiable
            val startStr = first.substring(0, dash)
            val endStr = first.substring(dash + 1)
            val start: Long
            val end: Long
            if (startStr.isEmpty()) {
                val suffix = endStr.toLongOrNull() ?: return NotSatisfiable
                if (suffix <= 0) return NotSatisfiable
                start = if (totalSize > suffix) totalSize - suffix else 0
                end = totalSize - 1
            } else {
                start = startStr.toLongOrNull()?.takeIf { it >= 0 } ?: return NotSatisfiable
                end = if (endStr.isEmpty()) totalSize - 1 else {
                    val e = endStr.toLongOrNull()?.takeIf { it >= 0 } ?: return NotSatisfiable
                    minOf(e, totalSize - 1)
                }
            }
            if (start > end || start >= totalSize) return NotSatisfiable
            return Satisfiable(start, end, true)
        }
    }
}
