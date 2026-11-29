package dev.proflyder.home.feature.assistant.presentation

import androidx.annotation.StringRes
import dev.proflyder.home.feature.assistant.AssistantPanelPart
import dev.proflyder.home.feature.assistant.impl.R

internal enum class AssistantPanelSection(
    val route: String,
    val panel: AssistantPanelPart,
    @param:StringRes val titleRes: Int,
    @param:StringRes val subtitleRes: Int,
) {
    AGENTS("agents", AssistantPanelPart.AGENTS, R.string.assistant_panel_agents_title, R.string.assistant_panel_agents_subtitle),
    REPORTS("reports", AssistantPanelPart.REPORTS, R.string.assistant_panel_reports_title, R.string.assistant_panel_reports_subtitle),
    VOICE("voice", AssistantPanelPart.VOICE, R.string.assistant_panel_voice_title, R.string.assistant_panel_voice_subtitle),
    TOOLSETS("toolsets", AssistantPanelPart.TOOLSETS, R.string.assistant_panel_toolsets_title, R.string.assistant_panel_toolsets_subtitle),
    SKILLS("skills", AssistantPanelPart.SKILLS, R.string.assistant_panel_skills_title, R.string.assistant_panel_skills_subtitle),
    ;

    companion object {
        fun fromRouteOrNull(route: String?): AssistantPanelSection? = entries.firstOrNull { it.route == route }
    }
}
