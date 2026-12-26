package dev.proflyder.home.feature.nodes.enrol

import dev.proflyder.home.core.presentation.LatestLauncher
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.withTimeoutOrNull

internal sealed interface EnrolStage {
    data object Idle : EnrolStage

    data class Running(val number: Int, val knownName: String? = null, val code: String? = null) : EnrolStage

    data class Ended(val outcome: EnrolOutcome) : EnrolStage
}

@SingleIn(AppScope::class)
@Inject
internal class EnrolmentRun(private val enroller: Enroller, scope: CoroutineScope) {
    private val launcher = LatestLauncher(scope)
    private val mutable = MutableStateFlow<EnrolStage>(EnrolStage.Idle)
    private var started = 0

    val stage: StateFlow<EnrolStage> = mutable.asStateFlow()

    fun start(invite: Invite) {
        started += 1
        val number = started
        mutable.value = EnrolStage.Running(number)
        launcher.launch { follow(invite, number) }
    }

    fun cancel() {
        launcher.cancel()
        mutable.update { stage -> if (stage is EnrolStage.Running) EnrolStage.Idle else stage }
    }

    fun take(ended: EnrolStage.Ended): Boolean = mutable.compareAndSet(ended, EnrolStage.Idle)

    private suspend fun follow(invite: Invite, number: Int) {
        val known = enroller.known(invite.node.id)?.name
        change(number) { copy(knownName = known) }
        val outcome = withTimeoutOrNull(INVITE_LIFETIME) {
            enroller.enrol(invite) { code -> change(number) { copy(code = code) } }
        }
        change(number) { EnrolStage.Ended(outcome ?: EnrolOutcome.Expired) }
    }

    private fun change(number: Int, change: EnrolStage.Running.() -> EnrolStage) = mutable.update { stage ->
        if (stage is EnrolStage.Running && stage.number == number) stage.change() else stage
    }
}
