package dev.proflyder.home.feature.scenarios

import dev.proflyder.home.feature.scenarios.presentation.VolumeFormScreenshotTest
import org.junit.runner.RunWith
import org.junit.runners.Suite

@RunWith(Suite::class)
@Suite.SuiteClasses(
    ScenarioUseCasesTest::class,
    ScenarioEditorViewModelTest::class,
    ScenarioEditorDraftCodecTest::class,
    ScenariosViewModelTest::class,
    ScenarioActionLabelTest::class,
    VolumeFormScreenshotTest::class,
)
class AllScenarioImplTests
