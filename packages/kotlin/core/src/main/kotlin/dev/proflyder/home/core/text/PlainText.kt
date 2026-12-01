package dev.proflyder.home.core.text

object PlainText {
    private val fence = Regex("^(```|~~~).*")
    private val rule = Regex("^[-*_=\\s]{3,}$")
    private val blockMarker = Regex("^(#{1,6}\\s+|>\\s*|[-*+•]\\s+(\\[[ xX]]\\s+)?|\\d+[.)]\\s+)")
    private val link = Regex("!?\\[([^\\]]*)]\\([^)]*\\)")
    private val strike = Regex("~~")
    private val starsAndTicks = Regex("[*`]")
    private val edgeUnderscore = Regex("(?<![\\p{L}\\p{N}])_+|_+(?![\\p{L}\\p{N}])")
    private val spaces = Regex("\\s+")

    fun firstLine(text: String): String = plainLines(text).firstOrNull().orEmpty()

    fun lines(text: String): String = plainLines(text).joinToString("\n")

    private fun plainLines(text: String): Sequence<String> =
        text.lineSequence()
            .map(String::trim)
            .filterNot(::isDecoration)
            .map(::plainLine)
            .filter(String::isNotEmpty)

    private fun isDecoration(line: String): Boolean = fence.matches(line) || rule.matches(line)

    private fun plainLine(line: String): String {
        val body = stripMarkers(line)
        val labelled = link.replace(body) { it.groupValues[1] }
        val bare = edgeUnderscore.replace(starsAndTicks.replace(strike.replace(labelled, ""), ""), "")
        return spaces.replace(bare, " ").trim()
    }

    private tailrec fun stripMarkers(line: String): String {
        val next = blockMarker.replaceFirst(line, "")
        return if (next == line) line else stripMarkers(next)
    }
}
