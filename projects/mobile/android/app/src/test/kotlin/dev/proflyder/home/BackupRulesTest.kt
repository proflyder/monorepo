package dev.proflyder.home

import android.content.pm.ApplicationInfo
import android.content.res.XmlResourceParser
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.xmlpull.v1.XmlPullParser

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class BackupRulesTest {
    private val app = RuntimeEnvironment.getApplication()

    private data class Rule(val section: String, val tag: String, val domain: String, val path: String)

    @Test
    fun theManifestAllowsBackup() {
        val flags = app.applicationInfo.flags
        assertTrue(flags and ApplicationInfo.FLAG_ALLOW_BACKUP != 0)
    }

    @Test
    fun legacyFullBackupIncludesOnlySettingsStores() {
        assertEquals(SETTINGS_RULES, rules(R.xml.backup_rules).map { it.copy(section = "") }.toSet())
    }

    @Test
    fun cloudBackupAndDeviceTransferIncludeOnlySettingsStores() {
        val rules = rules(R.xml.data_extraction_rules)
        listOf(CLOUD, TRANSFER).forEach { section ->
            assertEquals(SETTINGS_RULES, rules.filter { it.section == section }.map { it.copy(section = "") }.toSet())
        }
        assertEquals(setOf(CLOUD, TRANSFER), rules.map { it.section }.toSet())
    }

    @Test
    fun everyRuleUsesAKnownDomainAndARelativePath() {
        (rules(R.xml.backup_rules) + rules(R.xml.data_extraction_rules)).forEach { rule ->
            assertTrue(rule.toString(), rule.domain in DOMAINS)
            assertTrue(rule.toString(), !rule.path.startsWith("/") && ".." !in rule.path)
            assertTrue(rule.toString(), rule.tag == INCLUDE || rule.tag == EXCLUDE)
        }
    }

    private fun rules(id: Int): List<Rule> = app.resources.getXml(id).use(::collect)

    private fun collect(parser: XmlResourceParser): List<Rule> {
        val found = mutableListOf<Rule>()
        var section = ""
        while (parser.next() != XmlPullParser.END_DOCUMENT) {
            if (parser.eventType != XmlPullParser.START_TAG) continue
            when (parser.name) {
                INCLUDE, EXCLUDE -> found += Rule(section, parser.name, attribute(parser, "domain"), attribute(parser, "path"))
                else -> section = parser.name
            }
        }
        return found
    }

    private fun attribute(parser: XmlResourceParser, name: String): String = parser.getAttributeValue(null, name).orEmpty()

    private companion object {
        const val INCLUDE = "include"
        const val EXCLUDE = "exclude"
        const val CLOUD = "cloud-backup"
        const val TRANSFER = "device-transfer"
        val DOMAINS = setOf("root", "file", "database", "sharedpref", "external", "device_root", "device_file", "device_database", "device_sharedpref")
        val SETTINGS_RULES = setOf(
            Rule("", INCLUDE, "file", "datastore/"),
        )
    }
}
