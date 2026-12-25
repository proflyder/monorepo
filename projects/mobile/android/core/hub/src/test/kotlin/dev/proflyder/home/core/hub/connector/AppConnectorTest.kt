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
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.delay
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
    private val policy = ConnectorPolicy(maxConnections = 2, redialDelays = listOf(10.milliseconds, 20.milliseconds))
    private val address = InetSocketAddress(loopback, ServerSocket(0, 1, loopback).use { it.localPort })
    private val echo = ServerSocket(0, 8, loopback)

    @Test
    fun bytesOfTheExpectedAppReachTheNodeAndBack() = connected { client ->
        client.getOutputStream().write("ping".toByteArray())

        assertEquals("ping", String(client.getInputStream().readNBytes(4)))
        assertEquals(listOf("opened 60"), events.log)
    }

    @Test
    fun aConnectionOfAnotherAppIsResetBeforeAnythingIsReadOrDialled() = connected(owner = { _, _ -> false }) { client ->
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
        val connector = connector({ _, _ -> true }, ::opened)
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
        val owner = OwnerCheck { client, listener -> seen.addAll(listOf(client, listener)) }
        connected(owner) { client ->
            client.getOutputStream().write(1)
            client.getInputStream().read()

            assertEquals(listOf(client.localSocketAddress, client.remoteSocketAddress), seen)
        }
    }

    @Test
    fun aShortOutageIsHiddenFromTheApp() = connected(open = { failTwiceThenOpen() }) { client ->
        client.getOutputStream().write("ping".toByteArray())

        assertEquals("ping", String(client.getInputStream().readNBytes(4)))
        assertEquals(3, dials.get())
    }

    @Test
    fun aLongOutageEndsAfterTheLastRedial() = connected(open = { failed(HubFailure.UNREACHABLE) }) { client ->
        assertEnded(client)
        assertEquals(3, dials.get())
        assertEquals(listOf("UNREACHABLE"), events.log)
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
        val running = launch(Dispatchers.IO) { connector({ _, _ -> true }, ::opened).run() }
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

            assertEquals(ConnectorEnd.ADDRESS_TAKEN, connector({ _, _ -> true }, ::opened).run())
        }
        assertTrue(!events.listening.isCompleted)
    }

    @Test
    fun onlyLoopbackIsAccepted() {
        assertThrows(IllegalArgumentException::class.java) {
            AppConnector(InetSocketAddress("192.0.2.1", 1), { _, _ -> true }, events, Dispatchers.IO) { denied() }
        }
    }

    private fun connected(
        owner: OwnerCheck = OwnerCheck { _, _ -> true },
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
        AppConnector(address, owner, events, Dispatchers.IO, policy, ::hasAccessAfterDialling) {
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
