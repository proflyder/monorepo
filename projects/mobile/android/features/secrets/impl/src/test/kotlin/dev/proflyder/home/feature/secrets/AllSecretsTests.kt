package dev.proflyder.home.feature.secrets

import org.junit.runner.RunWith
import org.junit.runners.Suite

@RunWith(Suite::class)
@Suite.SuiteClasses(
    SecretProblemTest::class,
    AndroidDeviceSignerTest::class,
    BiometricPromptsTest::class,
    StagingAliasStateTest::class,
    SecretsCatalogViewModelTest::class,
    SecretPathViewModelTest::class,
    SecretsDeviceViewModelTest::class,
    RemoteSecretsRepositoryTest::class,
    SecretsScreenSecureTest::class,
    SecretsScreenshotTest::class,
    SecretValueTextTest::class,
)
class AllSecretsTests
