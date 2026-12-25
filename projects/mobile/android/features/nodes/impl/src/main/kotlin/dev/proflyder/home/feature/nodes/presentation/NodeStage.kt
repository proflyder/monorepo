package dev.proflyder.home.feature.nodes.presentation

import dev.proflyder.home.core.designsystem.Tone
import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.feature.nodes.access.NodeSnapshot
import dev.proflyder.home.feature.nodes.impl.R
import dev.proflyder.home.feature.nodes.model.NodeProblem

internal data class StageText(val text: String, val tone: Tone)

internal class NodeStage(private val texts: NodeTexts) {
    fun of(node: NodeSnapshot, nowNanos: Long, nowMillis: Long): StageText {
        val problem = node.live.problem
        val longest = node.ownGrants(nowNanos).maxByOrNull { it.deadlineNanos }
        return when {
            problem != null -> broken(node, problem, nowMillis)
            node.live.reading == null -> StageText(texts.text(R.string.nodes_stage_checking), Tone.NEUTRAL)
            node.live.reading.isLocked -> StageText(texts.text(R.string.nodes_stage_locked), Tone.WARNING)
            longest != null -> StageText(texts.text(R.string.nodes_stage_open, texts.duration(longest.left(nowNanos))), Tone.SUCCESS)
            else -> StageText(texts.text(R.string.nodes_stage_closed), Tone.NEUTRAL)
        }
    }

    private fun broken(node: NodeSnapshot, problem: NodeProblem, nowMillis: Long): StageText {
        val seenAt = node.record.seenAtMillis
        val isOffline = problem is NodeProblem.Broken && problem.reason in OFFLINE
        if (!isOffline || seenAt == 0L) return StageText(texts.problem(problem), Tone.ERROR)
        return StageText(texts.text(R.string.nodes_stage_offline, texts.moment(seenAt, nowMillis)), Tone.ERROR)
    }

    private companion object {
        val OFFLINE = setOf(HubFailure.UNREACHABLE, HubFailure.TIMED_OUT, HubFailure.CLOSED)
    }
}
