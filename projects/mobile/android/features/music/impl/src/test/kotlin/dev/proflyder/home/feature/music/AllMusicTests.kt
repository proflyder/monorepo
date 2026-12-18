package dev.proflyder.home.feature.music

import dev.proflyder.home.feature.music.data.PlayerOptimismTest
import dev.proflyder.home.feature.music.data.PollingMusicPlayerTest
import dev.proflyder.home.feature.music.media.StationMediaControlsThreadTest
import dev.proflyder.home.feature.music.presentation.MiniPlayerStateTest
import dev.proflyder.home.feature.music.presentation.MusicScreenshotTest
import dev.proflyder.home.feature.music.presentation.MusicUiMappingTest
import org.junit.runner.RunWith
import org.junit.runners.Suite

@RunWith(Suite::class)
@Suite.SuiteClasses(
    PlayerOptimismTest::class,
    PollingMusicPlayerTest::class,
    MusicUiMappingTest::class,
    MiniPlayerStateTest::class,
    MusicScreenshotTest::class,
    StationMediaControlsThreadTest::class,
)
class AllMusicTests
