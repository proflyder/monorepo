package dev.proflyder.home.feature.assistant

import android.net.Uri
import androidx.fragment.app.Fragment
import dev.proflyder.home.core.model.AppModule
import dev.proflyder.home.core.navigation.Destination
import dev.proflyder.home.core.navigation.FeatureEntry
import dev.proflyder.home.core.navigation.RouteCodec
import dev.proflyder.home.core.navigation.RoutePath
import dev.proflyder.home.feature.assistant.impl.R
import dev.proflyder.home.feature.assistant.presentation.AssistantPanelOverviewFragment
import dev.proflyder.home.feature.assistant.presentation.AssistantPanelReportFragment
import dev.proflyder.home.feature.assistant.presentation.AssistantPanelSection
import dev.proflyder.home.feature.assistant.presentation.AssistantPanelSectionFragment
import dev.proflyder.home.feature.assistant.presentation.AssistantPanelToolsetFragment
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesIntoSet
import dev.zacsweers.metro.Inject

internal object AssistantPanelOverviewDestination : Destination {
    override val featureId: String = AssistantPanelRoutes.FEATURE_ID
    override val route: String = AssistantPanelRoutes.OVERVIEW
}

internal data class AssistantPanelSectionDestination(val section: AssistantPanelSection) : Destination {
    override val featureId: String = AssistantPanelRoutes.FEATURE_ID
    override val route: String = "${AssistantPanelRoutes.SECTION_PREFIX}/${section.route}"

    companion object : RouteCodec<AssistantPanelSectionDestination> {
        override fun decode(path: RoutePath): AssistantPanelSectionDestination? =
            AssistantPanelSection.fromRouteOrNull(path.tail(AssistantPanelRoutes.FEATURE_ID, "section"))?.let(::AssistantPanelSectionDestination)
    }
}

internal data class AssistantPanelReportDestination(val id: String) : Destination {
    override val featureId: String = AssistantPanelRoutes.FEATURE_ID
    override val route: String = "${AssistantPanelRoutes.REPORT_PREFIX}/${Uri.encode(id)}"

    companion object : RouteCodec<AssistantPanelReportDestination> {
        override fun decode(path: RoutePath): AssistantPanelReportDestination? =
            path.tail(AssistantPanelRoutes.FEATURE_ID, "report")
                ?.let(Uri::decode)
                ?.takeIf(String::isNotBlank)
                ?.let(::AssistantPanelReportDestination)
    }
}

internal data class AssistantPanelToolsetDestination(val name: String) : Destination {
    override val featureId: String = AssistantPanelRoutes.FEATURE_ID
    override val route: String = "${AssistantPanelRoutes.TOOLSET_PREFIX}/${Uri.encode(name)}"

    companion object : RouteCodec<AssistantPanelToolsetDestination> {
        override fun decode(path: RoutePath): AssistantPanelToolsetDestination? =
            path.tail(AssistantPanelRoutes.FEATURE_ID, "toolset")
                ?.let(Uri::decode)
                ?.takeIf(String::isNotBlank)
                ?.let(::AssistantPanelToolsetDestination)
    }
}

@ContributesIntoSet(AppScope::class)
@Inject
class AssistantPanelFeatureEntry : FeatureEntry {
    override val id: String = AssistantPanelRoutes.FEATURE_ID
    override val order: Int = 22
    override val isTab: Boolean = false
    override val module: AppModule = AppModule.CHAT
    override val ownerOnly: Boolean = true
    override val titleRes: Int = R.string.assistant_panel_title
    override val iconRes: Int = R.drawable.assistant_panel_ic_agent
    override val rootDestination: Destination = AssistantPanelOverviewDestination
    override val routes: List<RouteCodec<*>> = listOf(
        RouteCodec.fixed(AssistantPanelOverviewDestination),
        AssistantPanelSectionDestination,
        AssistantPanelReportDestination,
        AssistantPanelToolsetDestination,
    )

    override fun titleRes(destination: Destination): Int = when (destination) {
        is AssistantPanelSectionDestination -> destination.section.titleRes
        is AssistantPanelReportDestination -> R.string.assistant_panel_report_title
        is AssistantPanelToolsetDestination -> R.string.assistant_panel_toolset_title
        else -> titleRes
    }

    override fun createFragment(destination: Destination): Fragment = when (destination) {
        is AssistantPanelSectionDestination -> AssistantPanelSectionFragment()
        is AssistantPanelReportDestination -> AssistantPanelReportFragment()
        is AssistantPanelToolsetDestination -> AssistantPanelToolsetFragment()
        else -> AssistantPanelOverviewFragment()
    }
}
