package dev.proflyder.home.feature.nodes.enrol

import android.content.Intent
import android.net.Uri
import dev.proflyder.home.feature.nodes.ContractFixtures
import dev.proflyder.home.feature.nodes.NodesRoutes
import kotlin.random.Random
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class InviteTest {
    private val inbox = InviteInbox()
    private val links = InviteLinkSource(inbox)

    @Test
    fun theContractInviteIsReadAlsoWhenThePasteHasLineBreaks() {
        val text = ContractFixtures.enrolment("invite")
        val invite = checkNotNull(Invite.parse(" ${text.take(40)}\n${text.drop(40)} "))

        assertEquals(ContractFixtures.nodeId, invite.node.id)
        assertEquals(ContractFixtures.enrolment("relay_address"), invite.relay)
        assertArrayEquals(ByteArray(16) { 0x42 }, invite.secret)
    }

    @Test
    fun everyRejectedInviteOfTheContractIsRefused() =
        ContractFixtures.rejectedInvites.forEach { assertNull(it, Invite.parse(it)) }

    @Test
    fun noDamagedInviteIsAcceptedAsTheSameMachineWithAnotherKey() {
        val text = ContractFixtures.enrolment("invite")
        val random = Random(7)
        repeat(500) {
            val position = random.nextInt(text.length)
            val damaged = text.replaceRange(position, position + 1, SYMBOLS[random.nextInt(SYMBOLS.length)].toString())
            Invite.parse(damaged)?.let { assertEquals(it.node.id, agenthub.protocol.KeyIds.fromDigest(pinOf(it))) }
        }
        repeat(500) { Invite.parse("agenthub1:" + randomText(random)) }
    }

    @Test
    fun aLinkFillsTheInboxAndLeavesNoSecretInTheIntent() {
        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(ContractFixtures.enrolment("invite")))

        assertEquals(NodesRoutes.ENROL, links.take(intent))
        assertEquals(ContractFixtures.enrolment("invite"), inbox.invite.value)
        assertNull(intent.data)
    }

    @Test
    fun otherAndOversizedLinksAreIgnored() {
        assertNull(links.take(Intent()))
        assertNull(links.take(Intent(Intent.ACTION_VIEW, Uri.parse("https://example.test/x"))))
        assertNull(links.take(Intent(Intent.ACTION_VIEW, Uri.parse("agenthub1:" + "A".repeat(2_000)))))
        assertNull(inbox.invite.value)
    }

    private fun pinOf(invite: Invite): ByteArray = checkNotNull(dev.proflyder.home.feature.nodes.model.Hex.decode(invite.keySha256))

    private fun randomText(random: Random): String =
        (0 until random.nextInt(120)).map { SYMBOLS[random.nextInt(SYMBOLS.length)] }.joinToString("")

    private companion object {
        const val SYMBOLS = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_="
    }
}
