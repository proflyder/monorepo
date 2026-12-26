package dev.proflyder.home.feature.nodes.presentation

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.proflyder.home.core.navigation.Route
import dev.proflyder.home.core.presentation.StateViewModel
import dev.proflyder.home.core.ui.ViewModelSource
import dev.proflyder.home.feature.nodes.NodesRoutes
import dev.proflyder.home.feature.nodes.enrol.EnrolOutcome
import dev.proflyder.home.feature.nodes.enrol.EnrolStage
import dev.proflyder.home.feature.nodes.enrol.Enroller
import dev.proflyder.home.feature.nodes.enrol.EnrolmentRun
import dev.proflyder.home.feature.nodes.enrol.Invite
import dev.proflyder.home.feature.nodes.enrol.InviteInbox
import dev.proflyder.home.feature.nodes.identity.PhoneSupport
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ClassKey
import dev.zacsweers.metro.ContributesIntoMap
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.binding
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.onEach

internal sealed interface EnrolError {
    data object InvalidInvite : EnrolError

    data class Ended(val outcome: EnrolOutcome) : EnrolError
}

internal data class EnrolUiState(
    val invite: String = "",
    val support: PhoneSupport = PhoneSupport.READY,
    val isWorking: Boolean = false,
    val code: String? = null,
    val knownName: String? = null,
    val error: EnrolError? = null,
) {
    val canStart: Boolean get() = invite.isNotBlank() && support == PhoneSupport.READY && !isWorking
}

internal sealed interface EnrolIntent {
    data class Edit(val invite: String) : EnrolIntent
    data object Start : EnrolIntent
    data object Cancel : EnrolIntent
}

internal sealed interface EnrolEvent {
    data class OpenRoute(val route: Route) : EnrolEvent
}

@Inject
internal class EnrolViewModel(
    enroller: Enroller,
    private val run: EnrolmentRun,
    inbox: InviteInbox,
) : StateViewModel<EnrolUiState, EnrolIntent, EnrolEvent>(EnrolUiState(support = enroller.support())) {
    init {
        dropOldSuccess()
        run.stage.onEach(::show).launchIn(viewModelScope)
        inbox.invite.filterNotNull().onEach { fill(it, inbox) }.launchIn(viewModelScope)
    }

    override fun handle(intent: EnrolIntent) {
        when (intent) {
            is EnrolIntent.Edit -> edit(intent.invite)
            EnrolIntent.Start -> start()
            EnrolIntent.Cancel -> run.cancel()
        }
    }

    private fun fill(invite: String, inbox: InviteInbox) {
        inbox.clear()
        edit(invite)
    }

    private fun edit(invite: String) {
        if (currentState.isWorking) return
        updateState { copy(invite = invite.trim(), error = null) }
    }

    private fun start() {
        if (!currentState.canStart) return
        val invite = Invite.parse(currentState.invite) ?: return fail(EnrolError.InvalidInvite)
        updateState { copy(error = null) }
        run.start(invite)
    }

    private fun dropOldSuccess() {
        val ended = run.stage.value as? EnrolStage.Ended ?: return
        if (ended.outcome is EnrolOutcome.Done) run.take(ended)
    }

    private fun show(stage: EnrolStage) = when (stage) {
        EnrolStage.Idle -> updateState { copy(isWorking = false, code = null) }
        is EnrolStage.Running -> updateState { copy(isWorking = true, code = stage.code, knownName = stage.knownName) }
        is EnrolStage.Ended -> if (run.take(stage)) finish(stage.outcome) else Unit
    }

    private fun finish(outcome: EnrolOutcome) {
        if (outcome.needsNewInvite) updateState { copy(invite = "") }
        if (outcome !is EnrolOutcome.Done) return fail(EnrolError.Ended(outcome))
        updateState { EnrolUiState(support = support) }
        emit(EnrolEvent.OpenRoute(Route.Back))
        emit(EnrolEvent.OpenRoute(Route.Link(NodesRoutes.node(outcome.nodeId))))
    }

    private fun fail(error: EnrolError) = updateState { copy(isWorking = false, code = null, error = error) }
}

@ContributesIntoMap(AppScope::class, binding = binding<ViewModelSource>())
@ClassKey(EnrolViewModel::class)
@Inject
class EnrolViewModelSource internal constructor(
    private val viewModel: () -> EnrolViewModel,
) : ViewModelSource {
    override fun create(): ViewModel = viewModel()
}
