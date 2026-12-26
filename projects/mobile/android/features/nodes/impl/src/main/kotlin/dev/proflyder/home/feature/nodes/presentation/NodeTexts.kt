package dev.proflyder.home.feature.nodes.presentation

import agenthub.proto.channel.v1.DenyCode
import agenthub.proto.channel.v1.Role
import android.content.Context
import android.text.format.DateFormat
import android.text.format.DateUtils
import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.feature.nodes.connector.T3_APP_ID
import dev.proflyder.home.feature.nodes.impl.R
import dev.proflyder.home.feature.nodes.model.ClockTrouble
import dev.proflyder.home.feature.nodes.model.NodeGrant
import dev.proflyder.home.feature.nodes.model.NodeProblem
import java.util.Date
import kotlin.time.Duration
import kotlin.time.Duration.Companion.days
import kotlin.time.Duration.Companion.hours
import kotlin.time.Duration.Companion.minutes

internal class NodeTexts(val context: Context) {
    fun app(appId: String): String = if (appId == T3_APP_ID) text(R.string.nodes_app_t3) else appId

    fun role(role: Role): String = text(
        when (role) {
            Role.ROLE_OWNER -> R.string.nodes_role_owner
            Role.ROLE_VIEWER -> R.string.nodes_role_viewer
            Role.ROLE_ASSISTANT -> R.string.nodes_role_assistant
            else -> R.string.nodes_role_unknown
        },
    )

    fun duration(span: Duration): String {
        val rounded = maxOf(span, 1.minutes)
        return when {
            rounded >= 2.days -> text(R.string.nodes_days, rounded.inWholeDays)
            rounded < 1.hours -> text(R.string.nodes_minutes, rounded.inWholeMinutes)
            rounded.inWholeMinutes % MINUTES_IN_HOUR == 0L -> text(R.string.nodes_hours, rounded.inWholeHours)
            else -> text(R.string.nodes_hours_minutes, rounded.inWholeHours, rounded.inWholeMinutes % MINUTES_IN_HOUR)
        }
    }

    fun exactDuration(span: Duration): String = span.toComponents { days, hours, minutes, seconds, _ ->
        listOf(
            R.string.nodes_days to days,
            R.string.nodes_hours to hours,
            R.string.nodes_minutes to minutes,
            R.string.nodes_seconds to seconds,
        ).filter { (_, count) -> count.toLong() > 0 }.joinToString(" ") { (unit, count) -> text(unit, count) }
    }

    fun moment(millis: Long, nowMillis: Long): String {
        val time = DateFormat.getTimeFormat(context).format(Date(millis))
        if (nowMillis - millis in 0 until DateUtils.DAY_IN_MILLIS) return time
        return text(R.string.nodes_date_time, DateFormat.getMediumDateFormat(context).format(Date(millis)), time)
    }

    fun clock(trouble: ClockTrouble): String = when (trouble) {
        ClockTrouble.NodeBootClock -> text(R.string.nodes_clock_boot)
        ClockTrouble.NodeDate -> text(R.string.nodes_clock_date)
        is ClockTrouble.Difference -> text(R.string.nodes_clock_difference, duration(trouble.span))
    }

    fun term(grants: List<NodeGrant>, nowNanos: Long): String? {
        if (grants.any { it.isUntilRevoked }) return text(R.string.nodes_until_revoked)
        return grants.maxOfOrNull { it.left(nowNanos) }?.let(::duration)
    }

    fun problem(problem: NodeProblem): String = text(
        when (problem) {
            is NodeProblem.Refused -> refusal(problem.code)
            is NodeProblem.Broken -> failure(problem.reason)
        },
    )

    fun text(id: Int, vararg values: Any): String = context.getString(id, *values)

    fun refusal(code: DenyCode): Int = REFUSALS[code] ?: R.string.nodes_refused_other

    private fun failure(reason: HubFailure): Int = when (reason) {
        HubFailure.UNREACHABLE, HubFailure.TIMED_OUT, HubFailure.CLOSED -> R.string.nodes_problem_offline
        HubFailure.NODE_OFFLINE -> R.string.nodes_problem_node_offline
        HubFailure.NODE_KEY_MISMATCH -> R.string.nodes_problem_other_key
        HubFailure.HANDSHAKE -> R.string.nodes_problem_handshake
        HubFailure.PROTOCOL -> R.string.nodes_problem_protocol
        HubFailure.INTERNAL -> R.string.nodes_problem_internal
    }

    private companion object {
        const val MINUTES_IN_HOUR = 60

        val REFUSALS = mapOf(
            DenyCode.DENY_CODE_VERSION_UNSUPPORTED to R.string.nodes_refused_version,
            DenyCode.DENY_CODE_REQUEST_UNSUPPORTED to R.string.nodes_refused_version,
            DenyCode.DENY_CODE_NOT_ENROLLED to R.string.nodes_refused_not_enrolled,
            DenyCode.DENY_CODE_ENROLMENT_REFUSED to R.string.nodes_refused_enrolment,
            DenyCode.DENY_CODE_LOCKED to R.string.nodes_refused_locked,
            DenyCode.DENY_CODE_NO_GRANT to R.string.nodes_refused_no_grant,
            DenyCode.DENY_CODE_ROLE_FORBIDDEN to R.string.nodes_refused_role,
            DenyCode.DENY_CODE_APP_UNKNOWN to R.string.nodes_refused_app_unknown,
            DenyCode.DENY_CODE_APP_UNAVAILABLE to R.string.nodes_refused_app_down,
            DenyCode.DENY_CODE_CLIENT_UNKNOWN to R.string.nodes_refused_client_unknown,
            DenyCode.DENY_CODE_DURATION_NOT_ALLOWED to R.string.nodes_refused_duration,
            DenyCode.DENY_CODE_CHALLENGE_INVALID to R.string.nodes_refused_challenge,
            DenyCode.DENY_CODE_SIGNATURE_INVALID to R.string.nodes_refused_signature,
            DenyCode.DENY_CODE_RATE_LIMITED to R.string.nodes_refused_rate,
            DenyCode.DENY_CODE_LIMIT_REACHED to R.string.nodes_refused_limit,
            DenyCode.DENY_CODE_AUDIT_UNAVAILABLE to R.string.nodes_refused_audit,
        )
    }
}
