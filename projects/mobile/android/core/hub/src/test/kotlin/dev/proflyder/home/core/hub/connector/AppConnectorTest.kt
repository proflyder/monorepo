package dev.proflyder.home.core.hub.connector

import agenthub.proto.channel.v1.DenyCode
import dev.proflyder.home.core.hub.AppStream
import dev.proflyder.home.core.hub.HubFailure
import dev.proflyder.home.core.hub.HubResult
import java.io.InputStream
import java.io.OutputStream
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds
import kotlin.time.measureTime
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class AppConnectorTest {
    private class Events : ConnectorEvents {
        val listening = CompletableDeferred<Unit>()
        val log = CopyOnWriteArrayList<String>()

        override fun onListening() {
            listening.complete(Unit)
        }

        override fun onRefused(reason: RefusedConnection) {
            log += reason.name
        }

        override fun onOpened(remainingSeconds: Int) {
            log += "opened $remainingSeconds"
        }

        override fun onDenied(code: DenyCode) {
            log += code.name
        }

        override fun onUnreachable(reason: HubFailure) {
            log += reason.name
        }
    }

    private class SocketStream(private val socket: Socket) : AppStream {
        override val input: InputStream = socket.getInputStream()
        override val output: OutputStream = socket.getOutputStream()
        override val remainingSeconds = 60

        override fun abort() = socket.close()

        override fun close() = socket.close()
    }

    private val loopback = InetAddress.getByName("127.0.0.1")
    private val events = Events()
    private val dials = AtomicInteger()
    private val hasAccess = AtomicBoolean(true)
    private val dialling = Any()
    private val paths = MutableStateFlow(RelayPath.DIRECT)
    private val policy = ConnectorPolicy(maxConnections = 2, redialPause = 20.milliseconds, holdLimit = 400.milliseconds)
    private val address = InetSocketAddress(loopback, ServerSocket(0, 1, loopback).use { it.localPort })
    private val echo = ServerSocket(0, 8, loopback)

    @Test
    fun bytesOfTheExpectedAppReachTheNodeAndBack() = connected { client ->
        client.getOutputStream().write("ping".toByteArray())

        assertEquals("ping", String(client.getInputStream().readNBytes(4)))
        assertEquals(listOf("opened 60"), events.log)
    }

    @Test
    fun aConnectionOfAnotherAppIsResetBeforeAnythingIsReadOrDialled() = connected(owner = { _, _ -> ConnectionOwner.OTHER_APP }) { client ->
        assertEnded(client)
        assertEquals(listOf("NOT_THE_APP"), events.log)
        assertEquals(0, dials.get())
    }

    @Test
    fun withoutAccessTheAddressStaysBoundAndEveryConnectionIsReset() = runBlocking {
        hasAccess.set(false)
        connected { assertRefusedOnABoundAddress(it) }
    }

    private fun assertRefusedOnABoundAddress(client: Socket) {
        assertEnded(client)
        assertThrows(java.net.BindException::class.java) { ServerSocket().use { it.bind(address) } }
        assertEquals(listOf("NO_ACCESS"), events.log)
        assertEquals(0, dials.get())
    }

    @Test
    fun theEndOfAccessEndsLiveConnectionsAndANewAccessServesAgain() = runBlocking {
        val connector = connector({ _, _ -> ConnectionOwner.EXPECTED_APP }, ::opened)
        launch(Dispatchers.IO) { runCatching { while (true) echoTo(echo.accept()) } }
        val running = launch(Dispatchers.IO) { connector.run() }
        withTimeout(10.seconds) { events.listening.await() }
        echo.use {
            dialled().use { client -> assertEndsWithAccess(connector, client) }
            hasAccess.set(true)
            dialled().use(::ping)
        }
        running.cancelAndJoin()
    }

    private fun assertEndsWithAccess(connector: AppConnector, client: Socket) {
        ping(client)
        hasAccess.set(false)
        connector.endConnections()
        assertEnded(client)
    }

    @Test
    fun aFailingOwnerLookupIsARefusal() = connected(owner = { _, _ -> error("lookup") }) { client ->
        assertEnded(client)
        assertEquals(listOf("NOT_THE_APP"), events.log)
    }

    @Test
    fun theOwnerCheckGetsTheClientAndTheListenerAddress() {
        val seen = CopyOnWriteArrayList<InetSocketAddress>()
        val owner = OwnerCheck { client, listener -> seen.addAll(listOf(client, listener)).let { ConnectionOwner.EXPECTED_APP } }
        connected(owner) { client ->
            client.getOutputStream().write(1)
            client.getInputStream().read()

            assertEquals(listOf(client.localSocketAddress, client.remoteSocketAddress), seen)
        }
    }

    @Test
    fun aShortOutageIsHiddenFromTheApp() = connected(open = { failTwiceThenOpen() }) { client ->
        ping(client)
        assertEquals(3, dials.get())
    }

    @Test
    fun aLongOutageEndsAtTheHoldLimit() = connected(open = { failed(HubFailure.UNREACHABLE) }) { client ->
        assertHeldBeforeTheEnd(client)
        assertTrue(dials.get() > 3)
        assertEquals(listOf("UNREACHABLE"), events.log)
    }

    private fun assertHeldBeforeTheEnd(client: Socket) {
        val held = measureTime { assertEnded(client) }
        assertTrue(held.toString(), held > 200.milliseconds)
    }

    @Test
    fun aHeldConnectionIsServedAsSoonAsThePathIsBack() {
        val isBack = AtomicBoolean(false)
        connected(open = { if (isBack.get()) opened() else failed(HubFailure.UNREACHABLE) }) { client ->
            assertServedAfter(client, heldDials = 3) { isBack.set(true) }
            assertEquals(listOf("opened 60"), events.log)
        }
    }

    private suspend fun assertServedAfter(client: Socket, heldDials: Int, change: () -> Unit) {
        client.getOutputStream().write(7)
        eventually { dials.get() >= heldDials }
        change()
        assertEquals(7, client.getInputStream().read())
    }

    @Test
    fun aDialThatHangsIsReplacedWhenThePathChanges() =
        connected(open = { if (paths.value == RelayPath.TUNNEL) opened() else awaitCancellation() }) { client ->
            assertServedAfter(client, heldDials = 1) { paths.value = RelayPath.TUNNEL }
            assertEquals(2, dials.get())
        }

    @Test
    fun aChangedPathEndsLiveStreamsAndTheListenerServesTheNextTry() = connected { first ->
        assertEndsWithThePath(first)
        dialled().use(::ping)
        assertEquals(listOf("opened 60", "opened 60"), events.log)
    }

    private fun assertEndsWithThePath(client: Socket) {
        ping(client)
        paths.value = RelayPath.TUNNEL
        assertEnded(client)
    }

    @Test
    fun aConnectionWithoutAKnownOwnerIsServed() = connected(owner = { _, _ -> ConnectionOwner.UNKNOWN }) { client ->
        ping(client)
        assertEquals(listOf("opened 60"), events.log)
    }

    @Test
    fun withoutAccessAConnectionIsResetBeforeTheOwnerIsAsked() {
        hasAccess.set(false)
        val asked = AtomicInteger()
        connected(owner = { _, _ -> ConnectionOwner.EXPECTED_APP.also { asked.incrementAndGet() } }) { client ->
            assertEnded(client)
            assertEquals(listOf("NO_ACCESS"), events.log)
        }

        assertEquals(0, asked.get())
        assertEquals(0, dials.get())
    }

    @Test
    fun aWrongNodeKeyAndADenialAreNotRetried() {
        connected(open = { failed(HubFailure.NODE_KEY_MISMATCH) }) { client -> assertEnded(client) }
        assertEquals(1, dials.get())
        assertEquals(listOf("NODE_KEY_MISMATCH"), events.log)
    }

    @Test
    fun aDenialClosesTheConnectionAndIsReported() = connected(open = { denied() }) { client ->
        assertEnded(client)
        assertEquals(1, dials.get())
        assertEquals(listOf("DENY_CODE_NO_GRANT"), events.log)
    }

    @Test
    fun connectionsAboveTheLimitAreResetAndAFreedPlaceIsUsedAgain() = connected { first ->
        ping(first)
        dialled().use(::assertNoPlaceBeside)
        eventually { dialled().use { runCatching { ping(it) }.isSuccess } }
    }

    private fun assertNoPlaceBeside(second: Socket) {
        ping(second)
        dialled().use(::assertEnded)
        assertEquals("TOO_MANY", events.log.last())
    }

    @Test
    fun stoppingTheConnectorClosesLiveConnectionsAndThePort() = runBlocking {
        val running = launch(Dispatchers.IO) { connector({ _, _ -> ConnectionOwner.EXPECTED_APP }, ::opened).run() }
        withTimeout(10.seconds) { events.listening.await() }
        val live = dialled()
        eventually { events.log.isNotEmpty() }
        running.cancelAndJoin()

        live.use(::assertEnded)
        ServerSocket().use { it.bind(address) }
    }

    @Test
    fun aTakenPortIsAnErrorAndNeverAnotherPort() = runBlocking {
        ServerSocket().use { rogue ->
            rogue.bind(address)

            assertEquals(ConnectorEnd.ADDRESS_TAKEN, connector({ _, _ -> ConnectionOwner.EXPECTED_APP }, ::opened).run())
        }
        assertTrue(!events.listening.isCompleted)
    }

    @Test
    fun onlyLoopbackIsAccepted() {
        assertThrows(IllegalArgumentException::class.java) {
            AppConnector(InetSocketAddress("192.0.2.1", 1), { _, _ -> ConnectionOwner.EXPECTED_APP }, events, Dispatchers.IO) { denied() }
        }
    }

    private fun connected(
        owner: OwnerCheck = OwnerCheck { _, _ -> ConnectionOwner.EXPECTED_APP },
        open: suspend () -> HubResult<AppStream> = ::opened,
        check: suspend CoroutineScope.(Socket) -> Unit,
    ) = runBlocking {
        launch(Dispatchers.IO) { runCatching { while (true) echoTo(echo.accept()) } }
        val running = launch(Dispatchers.IO) { connector(owner, open).run() }
        echo.use { checkWhileListening(check) }
        running.cancelAndJoin()
    }

    private suspend fun CoroutineScope.checkWhileListening(check: suspend CoroutineScope.(Socket) -> Unit) {
        withTimeout(10.seconds) { events.listening.await() }
        dialled().use { check(it) }
    }

    private fun connector(owner: OwnerCheck, open: suspend () -> HubResult<AppStream>) =
        AppConnector(address, owner, events, Dispatchers.IO, policy, paths, ::hasAccessAfterDialling) {
            dials.incrementAndGet()
            open()
        }

    private fun opened(): HubResult<AppStream> = HubResult.Success(SocketStream(Socket(loopback, echo.localPort)))

    private fun failTwiceThenOpen() = if (dials.get() < 3) failed(HubFailure.TIMED_OUT) else opened()

    private fun failed(reason: HubFailure): HubResult<AppStream> = HubResult.Failed(reason)

    private fun denied(): HubResult<AppStream> = HubResult.Denied(DenyCode.DENY_CODE_NO_GRANT, 0)

    private fun echoTo(socket: Socket) {
        Thread { runCatching { socket.use { it.getInputStream().transferTo(it.getOutputStream()) } } }
            .apply { isDaemon = true }
            .start()
    }

    private fun dialled() = synchronized(dialling) { Socket(address.address, address.port) }.apply { soTimeout = 5_000 }

    private fun hasAccessAfterDialling(): Boolean = synchronized(dialling) { hasAccess.get() }

    private fun ping(client: Socket) {
        client.getOutputStream().write(7)
        assertEquals(7, client.getInputStream().read())
    }

    private fun assertEnded(client: Socket) {
        val read = runCatching { client.getInputStream().read() }
        assertTrue(read.toString(), read.getOrDefault(-1) == -1 && read.exceptionOrNull() !is java.net.SocketTimeoutException)
    }

    private suspend fun eventually(check: () -> Boolean) = withTimeout(5.seconds) {
        while (!check()) delay(20)
    }
}
