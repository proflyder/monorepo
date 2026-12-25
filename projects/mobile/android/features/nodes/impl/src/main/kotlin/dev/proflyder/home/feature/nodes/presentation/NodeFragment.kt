package dev.proflyder.home.feature.nodes.presentation

import agenthub.proto.channel.v1.GrantAction
import agenthub.proto.channel.v1.GrantStatement
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.os.CancellationSignal
import androidx.annotation.RequiresApi
import dev.proflyder.home.core.designsystem.list.addFullWidthRows
import dev.proflyder.home.core.devicekey.BiometricSigning
import dev.proflyder.home.core.devicekey.DeviceSignatureFailure
import dev.proflyder.home.core.devicekey.DeviceSignatureResult
import dev.proflyder.home.core.devicekey.KeyAuthentication
import dev.proflyder.home.core.devicekey.PlatformBiometricLauncher
import dev.proflyder.home.core.devicekey.PromptText
import dev.proflyder.home.core.devicekey.SigningRequest
import dev.proflyder.home.core.presentation.PillSegmentsBinder
import dev.proflyder.home.core.presentation.ScreenFragment
import dev.proflyder.home.core.presentation.bindPills
import dev.proflyder.home.core.presentation.screenViewModel
import dev.proflyder.home.core.ui.setVisible
import dev.proflyder.home.core.ui.setupPullToRefresh
import dev.proflyder.home.feature.nodes.impl.R
import dev.proflyder.home.feature.nodes.impl.databinding.FragmentNodeBinding
import dev.proflyder.home.feature.nodes.model.NodeClient
import kotlin.time.Duration.Companion.seconds

private val CANCEL = dev.proflyder.home.core.designsystem.R.string.ds_action_cancel

internal class NodeFragment :
    ScreenFragment<FragmentNodeBinding, NodeUiState, NodeIntent, NodeEvent>(FragmentNodeBinding.Companion::inflate) {
    override val viewModel: NodeViewModel by screenViewModel()

    private val adapter = NodeRowsAdapter(::dispatch)
    private val texts by lazy { NodeTexts(requireContext()) }
    private val rows by lazy { NodeScreenRows(texts) }
    private val signing by lazy { if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) BiometricSigning() else null }
    private lateinit var tabs: PillSegmentsBinder<NodeTab>

    override fun onViewReady(binding: FragmentNodeBinding, savedInstanceState: Bundle?) {
        binding.nodeList.adapter = adapter
        binding.nodeList.addFullWidthRows()
        binding.nodeRefresh.setupPullToRefresh(binding.nodeList) { dispatch(NodeIntent.Refresh) }
        binding.nodeTabs.setLabels(tabLabels())
        tabs = bindPills(binding.nodeTabs, NodeTab.entries, NodeIntent::ShowTab)
    }

    override fun render(state: NodeUiState) = with(binding) {
        nodeName.text = state.node?.name
        nodeTabs.setVisible(state.node?.record?.isOwner == true)
        tabs.render(state.tab)
        nodeRefresh.isRefreshing = state.isPulled
        adapter.submitList(rows.of(state))
    }

    override fun onBindingDestroyed() {
        binding.nodeList.adapter = null
        cancelPrompt()
        dispatch(NodeIntent.Signed(DeviceSignatureResult.Cancelled))
    }

    override fun onEvent(event: NodeEvent) {
        when (event) {
            is NodeEvent.Sign -> sign(event.prompt)
            NodeEvent.DismissPrompt -> cancelPrompt()
            is NodeEvent.Failure -> showError(texts.problem(event.problem))
            is NodeEvent.Message -> showError(event.text)
            is NodeEvent.OpenRoute -> navigate(event.route)
            is NodeEvent.Launch -> launchApp(event.intent)
            is NodeEvent.Copy -> copy(event.address)
            NodeEvent.ConfirmStop -> confirmStop()
            NodeEvent.ConfirmForget -> confirmForget()
            is NodeEvent.ConfirmRevoke -> confirmRevoke(event.client)
        }
    }

    private fun tabLabels(): List<String> =
        listOf(R.string.nodes_access, R.string.nodes_clients, R.string.nodes_history).map(::getString)

    private fun sign(prompt: SignaturePrompt) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.P) return unsupported()
        signing?.start(requestOf(prompt)) { dispatch(NodeIntent.Signed(it)) }
    }

    private fun unsupported() =
        dispatch(NodeIntent.Signed(DeviceSignatureResult.Failed(DeviceSignatureFailure.UNSUPPORTED)))

    @RequiresApi(Build.VERSION_CODES.P)
    private fun requestOf(prompt: SignaturePrompt) = SigningRequest(
        launcher = PlatformBiometricLauncher(requireContext(), promptText(prompt), KeyAuthentication.BIOMETRIC),
        signature = prompt.signature,
        payload = prompt.payload,
        cancellation = CancellationSignal(),
        executor = requireContext().mainExecutor,
    )

    private fun promptText(prompt: SignaturePrompt) = PromptText(
        title = getString(promptTitle(prompt.statement.action)),
        subtitle = prompt.nodeName,
        cancel = getString(CANCEL),
        description = promptDescription(prompt.statement),
    )

    private fun promptDescription(statement: GrantStatement): String {
        val target = statement.targetClientId.takeIf { it != statement.clientId }?.let(::clientName)
        val app = statement.appId.ifEmpty { null }?.let(texts::app)
        val duration = statement.durationS.takeIf { it > 0 }?.let { texts.duration(it.seconds) }
        return listOfNotNull(
            target?.let { getString(R.string.nodes_prompt_client, it) },
            app?.let { getString(R.string.nodes_prompt_app, it) },
            getString(R.string.nodes_prompt_role, texts.role(statement.role)),
            duration?.let { getString(R.string.nodes_prompt_duration, it) },
        ).joinToString("\n")
    }

    private fun clientName(clientId: String): String =
        viewModel.state.value.clients.items.firstOrNull { it.id == clientId }?.name ?: clientId

    private fun promptTitle(action: GrantAction): Int = when (action) {
        GrantAction.GRANT_ACTION_RENEW -> R.string.nodes_renew_access
        GrantAction.GRANT_ACTION_CLOSE -> R.string.nodes_close_access
        GrantAction.GRANT_ACTION_REVOKE_CLIENT -> R.string.nodes_revoke
        else -> R.string.nodes_open_access
    }

    private fun cancelPrompt() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) signing?.cancel()
    }

    private fun launchApp(intent: Intent) {
        runCatching { startActivity(intent) }.onFailure { showError(R.string.nodes_launch_failed) }
    }

    private fun copy(address: String) {
        val clipboard = requireContext().getSystemService(ClipboardManager::class.java) ?: return
        clipboard.setPrimaryClip(ClipData.newPlainText(getString(R.string.nodes_title), address))
        showMessage(R.string.nodes_address_copied)
    }

    private fun confirmStop() =
        confirm(R.string.nodes_stop_node_question, R.string.nodes_stop_yes, CANCEL) { dispatch(NodeIntent.Stop) }

    private fun confirmForget() =
        confirm(R.string.nodes_forget_question, R.string.nodes_forget_yes, CANCEL) { dispatch(NodeIntent.Forget) }

    private fun confirmRevoke(client: NodeClient) =
        confirm(getString(R.string.nodes_revoke_question, client.name), R.string.nodes_revoke, CANCEL) {
            dispatch(NodeIntent.Revoke(client.id))
        }
}

internal class NodeScreenRows(texts: NodeTexts) {
    private val access = AccessRows(texts)
    private val clients = ClientRows(texts)
    private val history = HistoryRows(texts)

    fun of(state: NodeUiState): List<NodeRow<NodeIntent>> = when (state.tab) {
        NodeTab.ACCESS -> access.of(state)
        NodeTab.CLIENTS -> clients.of(state)
        NodeTab.HISTORY -> history.of(state)
    }
}
