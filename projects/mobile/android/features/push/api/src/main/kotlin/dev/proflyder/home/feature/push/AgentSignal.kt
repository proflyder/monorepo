package dev.proflyder.home.feature.push

enum class AgentSignalKind(val wire: String) {
    FINISHED("finished"),
    FAILED("failed"),
    NEEDS_APPROVAL("needs_approval"),
    NEEDS_ANSWER("needs_answer"),
    RESOLVED("resolved"),
    ;

    companion object {
        fun parse(raw: String?): AgentSignalKind? = entries.firstOrNull { it.wire == raw }
    }
}

data class AgentSignal(
    val kind: AgentSignalKind,
    val nodeId: String,
    val ref: String,
    val occurredAtMillis: Long,
)

fun interface AgentSignalReceiver {
    fun received(signal: AgentSignal)
}
