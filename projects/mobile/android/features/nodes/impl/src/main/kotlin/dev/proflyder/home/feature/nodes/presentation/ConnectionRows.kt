package dev.proflyder.home.feature.nodes.presentation

import dev.proflyder.home.core.designsystem.Tone
import dev.proflyder.home.feature.nodes.connector.AccessSession
import dev.proflyder.home.feature.nodes.connector.SessionLink
import dev.proflyder.home.feature.nodes.impl.R
import dev.proflyder.home.feature.nodes.model.NodeApp
import dev.proflyder.home.feature.vpn.VpnHoldState

internal class ConnectionRows(private val texts: NodeTexts) {
    fun of(state: NodeUiState, app: NodeApp): List<Row> {
        val unusable = state.phoneApp.noteText()
        if (unusable != null) return listOf(NodeRow.Note("phone-app", texts.text(unusable, texts.app(app.id)), Tone.WARNING))
        val session = state.session ?: return listOf(NodeRow.Note("connecting", texts.text(R.string.nodes_connecting)))
        return vpnRows(state.hold) + sessionRows(session) + address(session) + launch(state, app)
    }

    private fun vpnRows(hold: VpnHoldState): List<Row> = when (hold) {
        VpnHoldState.COVERED -> emptyList()
        VpnHoldState.RELEASED, VpnHoldState.STARTING -> listOf(NodeRow.Note("vpn", texts.text(R.string.nodes_vpn_starting)))
        VpnHoldState.SWITCHED_OFF -> vpnProblem(R.string.nodes_vpn_off, restart())
        VpnHoldState.UNAVAILABLE -> vpnProblem(R.string.nodes_vpn_unavailable, restart())
        VpnHoldState.PERMISSION_NEEDED -> vpnProblem(R.string.nodes_vpn_permission, openVpn())
        VpnHoldState.OTHER_VPN -> vpnProblem(R.string.nodes_vpn_other, openVpn())
    }

    private fun vpnProblem(text: Int, action: Row): List<Row> =
        listOf(NodeRow.Note("vpn", texts.text(text), Tone.WARNING), action)

    private fun restart(): Row =
        NodeRow.Button("restart", texts.text(R.string.nodes_connect_again), ButtonKind.SIDE, NodeIntent.RestartConnector)

    private fun openVpn(): Row =
        NodeRow.Button("open-vpn", texts.text(R.string.nodes_open_vpn), ButtonKind.SIDE, NodeIntent.OpenVpn)

    private fun sessionRows(session: AccessSession): List<Row> {
        if (session.link == SessionLink.ADDRESS_TAKEN) return addressTaken(session)
        val problem = session.problem?.let { NodeRow.Note("stream", texts.problem(it), Tone.ERROR) }
        val stranger = NodeRow.Note("stranger", texts.text(R.string.nodes_stranger), Tone.WARNING).takeIf { session.hasStranger }
        return listOfNotNull(problem, stranger)
    }

    private fun addressTaken(session: AccessSession): List<Row> = listOf(
        NodeRow.Note("taken", texts.text(R.string.nodes_address_taken, session.address), Tone.ERROR),
        NodeRow.Button("retry", texts.text(R.string.nodes_connect_again), ButtonKind.SIDE, NodeIntent.RestartConnector),
    )

    private fun address(session: AccessSession): Row = NodeRow.Entry(
        key = "address",
        title = session.address,
        subtitle = texts.text(R.string.nodes_address_hint),
        intent = NodeIntent.CopyAddress,
    )

    private fun launch(state: NodeUiState, app: NodeApp): Row = NodeRow.Button(
        key = "launch",
        text = texts.text(R.string.nodes_launch, texts.app(app.id)),
        kind = ButtonKind.MAIN,
        intent = NodeIntent.LaunchApp,
        isEnabled = state.canOpenApp,
    )
}
