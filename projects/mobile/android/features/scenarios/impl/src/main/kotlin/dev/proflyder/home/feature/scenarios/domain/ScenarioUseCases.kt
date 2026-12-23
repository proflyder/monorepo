package dev.proflyder.home.feature.scenarios.domain

import dev.proflyder.home.core.model.Outcome
import dev.proflyder.home.core.model.Scenario
import dev.proflyder.home.core.model.ScenarioDraft
import dev.proflyder.home.feature.scenarios.ScenarioRepository
import dev.proflyder.home.feature.scenarios.ScenarioValidation
import dev.zacsweers.metro.Inject

@Inject class LoadScenario(
    private val repository: ScenarioRepository,
) {
    suspend operator fun invoke(id: String): Outcome<Scenario> =
        repository[id]?.let { Outcome.Success(it) } ?: repository.load(id)
}

@Inject class SaveScenario(
    private val repository: ScenarioRepository,
) {
    suspend operator fun invoke(
        existing: Scenario?,
        draft: ScenarioDraft,
        idempotencyKey: String,
    ): Outcome<Scenario> {
        ScenarioValidation.validate(draft)?.let { return Outcome.Failure(it) }
        return if (existing == null) repository.create(draft, idempotencyKey) else repository.update(existing, draft)
    }
}
