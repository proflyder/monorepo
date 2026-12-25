package dev.proflyder.home.feature.system.presentation

import org.robolectric.RuntimeEnvironment
import dev.proflyder.home.core.model.HealthLevel
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.navigation.Route
import dev.proflyder.home.feature.assistant.AssistantPanelRoutes
import dev.proflyder.home.feature.nodes.NodesRoutes
import dev.proflyder.home.feature.secrets.SecretsRoutes
import dev.proflyder.home.feature.system.SystemHealthDestination
import dev.proflyder.home.feature.system.SystemFixtures
import dev.proflyder.home.feature.system.SystemState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "en")
class SystemRowsTest {
    private val rows = SystemRows(RuntimeEnvironment.getApplication())

    private val loaded = SystemState(loading = false, snapshot = SystemFixtures.snapshot)

    @Test
    fun aFailedLoadKeepsTheLinksToOtherScreens() {
        val links = SystemLinks(access = true, secrets = true, assistant = true)
        val starting = rows.overview(SystemState(), links)
        assertEquals(listOf("access", "secrets", "assistant"), starting.map { it.key })
        val failed = rows.overview(SystemState(loading = false, error = RemoteFailure.Timeout), links)
        assertEquals(listOf("health", "access", "secrets", "assistant"), failed.map { it.key })
        assertEquals("Could not load this section", (failed.first() as SystemRow.Link).subtitle)
    }

    @Test
    fun aSectionThatDidNotLoadLeavesTheOthers() {
        val partial = SystemFixtures.snapshot.copy(cluster = null)
        val cards = rows.health(partial).filterIsInstance<SystemRow.Card>()
        assertEquals("Could not load this section", cards.single { it.section == SystemSection.CLUSTER }.lines)
        assertTrue(cards.single { it.section == SystemSection.GUESTS }.lines.startsWith("Running 3 of 4"))
        assertEquals(emptyList<SystemRow>(), rows.detail(SystemSection.CLUSTER, partial))
    }

    @Test
    fun onlyTheOwnerSeesTheAccessEntryAfterTheCards() {
        val withoutAccess = rows.overview(loaded)
        assertTrue(withoutAccess.none { it.key == "access" })

        val withAccess = rows.overview(loaded, SystemLinks(access = true))
        val link = withAccess.last() as SystemRow.Link
        assertEquals("access", link.key)
        assertEquals("Access", link.title)
        assertEquals("Application tokens and their modules", link.subtitle)

        val withSecrets = rows.overview(loaded, SystemLinks(access = true, secrets = true))
        val secrets = withSecrets.last() as SystemRow.Link
        assertEquals("secrets", secrets.key)
        assertEquals("Secrets", secrets.title)
        assertEquals(Route.Link(SecretsRoutes.CATALOG), secrets.route)

        val withAssistant = rows.overview(loaded, SystemLinks(assistant = true))
        val assistant = withAssistant.last() as SystemRow.Link
        assertEquals("Assistant", assistant.title)
        assertEquals(Route.Link(AssistantPanelRoutes.OVERVIEW), assistant.route)

        assertTrue(withAssistant.none { it.key == "machines" })
        val machines = rows.overview(loaded, SystemLinks(machines = true)).last() as SystemRow.Link
        assertEquals("Machines", machines.title)
        assertEquals(Route.Link(NodesRoutes.MACHINES), machines.route)
    }

    @Test
    fun overviewIsOneHealthEntryWithTheSummary() {
        val overview = rows.overview(loaded, SystemLinks(access = true, secrets = true))
        assertEquals(listOf("health", "access", "secrets"), overview.map { it.key })
        val health = overview.first() as SystemRow.Link
        assertEquals("System health", health.title)
        assertEquals("Problems detected · 2 active alerts", health.subtitle)
        assertEquals(HealthLevel.CRITICAL, health.level)
        assertEquals(Route.Screen(SystemHealthDestination), health.route)
    }

    @Test
    fun healthPutsTheTrafficLightAndAlertsBeforeTheCards() {
        val overview = rows.health(SystemFixtures.snapshot)
        assertEquals(
            listOf("status", "alert:0:KubePodCrashLooping", "alert:1:PinsStale", "card:host", "card:guests", "card:cluster", "card:devices"),
            overview.map { it.key },
        )
        val status = overview.first() as SystemRow.Status
        assertEquals(HealthLevel.CRITICAL, status.level)
        assertEquals("Problems detected", status.title)
        assertTrue(status.subtitle.startsWith("2 active alerts · updated "))
        val host = overview[3] as SystemRow.Card
        assertEquals("CPU 23% · RAM 63% · Disk 60%\n61 °C · up 17\u00A0d\u00A06\u00A0h", host.lines)
        val guests = overview[4] as SystemRow.Card
        assertEquals("Running 3 of 4\nStopped: vpn", guests.lines)
        assertEquals(HealthLevel.CRITICAL, guests.level)
        val cluster = overview[5] as SystemRow.Card
        assertEquals("Pods: 3 · problems: 1\ncurrency-bot-6c · CrashLoopBackOff", cluster.lines)
        val devices = overview[6] as SystemRow.Card
        assertEquals("Speaker v0.5.1020 · 32 ms\n1 phone", devices.lines)
    }

    @Test
    fun missingSourcesSayNoDataInsteadOfZeroes() {
        val overview = rows.health(SystemFixtures.empty)
        val status = overview.first() as SystemRow.Status
        assertEquals("No data", status.title)
        assertTrue(status.subtitle.startsWith("Alerts unavailable"))
        val lines = overview.filterIsInstance<SystemRow.Card>().map { it.lines }
        assertTrue(lines[0].startsWith("No data"))
        assertTrue(lines[1].startsWith("No data"))
        assertTrue(lines[2].startsWith("No data"))
        assertEquals("No data from the speaker\nPhone registry unavailable", lines[3])
        assertTrue(rows.detail(SystemSection.CLUSTER, SystemFixtures.empty).single() is SystemRow.Note)
    }

    @Test
    fun clusterDetailGroupsPodsUnderNamespacesProblemsFirst() {
        val detail = rows.detail(SystemSection.CLUSTER, SystemFixtures.snapshot)
        assertEquals(
            listOf("ns:currency-bot", "pod:currency-bot/currency-bot-6c", "ns:home-assistant", "pod:home-assistant/scheduler-7d9", "pod:home-assistant/mcp-gateway-5f"),
            detail.map { it.key },
        )
        val crashing = detail[1] as SystemRow.Item
        assertEquals("CrashLoopBackOff · ready 0/1 · restarts 9 · 4m CPU · 21 MB · age 1\u00A0d\u00A00\u00A0h", crashing.subtitle)
    }

    @Test
    fun guestAndHostDetailsCarryMetricsAndLevels() {
        val detail = rows.detail(SystemSection.GUESTS, SystemFixtures.snapshot)
        val guests = detail.takeWhile { it is SystemRow.Item }.map { it as SystemRow.Item }
        val targets = detail.dropWhile { it is SystemRow.Item }
        assertEquals(SystemRow.Group("targets", HealthLevel.CRITICAL, "Monitoring targets"), targets.first())
        assertEquals(listOf("station", "pve-node"), targets.drop(1).map { (it as SystemRow.Item).title })
        assertEquals("0 of 1 up", (targets[1] as SystemRow.Item).subtitle)
        assertEquals("102 · vpn (CT)", guests.first().title)
        assertEquals("Stopped · starts on boot", guests.first().subtitle)
        assertEquals(HealthLevel.CRITICAL, guests.first().level)
        assertTrue(guests[1].subtitle.startsWith("Running · CPU 12% · RAM 2.1 GB / 4.0 GB (53%)"))
        val host = rows.detail(SystemSection.HOST, SystemFixtures.snapshot).map { it as SystemRow.Item }
        assertEquals(listOf("pve", "CPU", "Memory", "Disk", "Temperature", "Uptime"), host.map { it.title })
        assertEquals("10 GB / 16 GB (63%)", host[2].subtitle)
    }

    @Test
    fun levelsFollowTheThresholds() {
        assertEquals(HealthLevel.OK, ratioLevel(0.89))
        assertEquals(HealthLevel.WARNING, ratioLevel(0.9))
        assertEquals(HealthLevel.WARNING, tempLevel(75.0))
        assertEquals(HealthLevel.CRITICAL, tempLevel(85.0))
        assertEquals(SystemSection.CLUSTER, SystemSection.fromRouteOrNull("cluster"))
        assertEquals(null, SystemSection.fromRouteOrNull("bogus"))
    }
}
