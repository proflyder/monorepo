package dev.proflyder.home.feature.nodes.presentation

import dev.proflyder.home.core.designsystem.Tone
import dev.proflyder.home.feature.nodes.connector.AccessSession
import dev.proflyder.home.feature.nodes.connector.RelayRoute
import dev.proflyder.home.feature.nodes.connector.SessionLink
import dev.proflyder.home.feature.nodes.impl.R
import dev.proflyder.home.feature.nodes.model.NodeApp

internal class ConnectionRows(private val texts: NodeTexts) {
    fun of(state: NodeUiState, app: NodeApp): List<Row> {
        val unusable = state.phoneApp.noteText()
        if (unusable != null) return listOf(NodeRow.Note("phone-app", texts.text(unusable, texts.app(app.id)), Tone.WARNING))
        val session = state.session ?: return listOf(NodeRow.Note("connecting", texts.text(R.string.nodes_connecting)))
        return sessionRows(session, state.route) + address(session) + launch(state, app)
    }

    fun routeRows(route: RelayRoute): List<Row> = when (route) {
        RelayRoute.OPEN -> emptyList()
        RelayRoute.VPN_STARTING -> listOf(NodeRow.Note("route", texts.text(R.string.nodes_route_vpn_starting)))
        RelayRoute.VPN_OFF -> listOf(noRoute(R.string.nodes_route_vpn_off), openVpn())
        RelayRoute.NO_NETWORK -> listOf(noRoute(R.string.nodes_route_no_network))
    }

    private fun noRoute(text: Int): Row = NodeRow.Note("route", texts.text(text), Tone.WARNING)

    private fun openVpn(): Row =
        NodeRow.Button("open-vpn", texts.text(R.string.nodes_open_vpn), ButtonKind.SIDE, NodeIntent.OpenVpn)

    private fun sessionRows(session: AccessSession, route: RelayRoute): List<Row> {
        if (session.link == SessionLink.ADDRESS_TAKEN) return addressTaken(session)
        val problem = session.problem?.takeIf { route == RelayRoute.OPEN }?.let { NodeRow.Note("stream", texts.problem(it), Tone.ERROR) }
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
