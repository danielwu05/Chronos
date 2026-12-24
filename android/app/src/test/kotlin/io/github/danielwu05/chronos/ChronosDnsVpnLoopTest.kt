package io.github.danielwu05.chronos

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayOutputStream
import java.util.concurrent.BlockingQueue
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executor
import java.util.concurrent.Executors
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger

class ChronosDnsVpnLoopTest {

    private class FakePacketSource : VpnPacketSource {
        private sealed class Event {
            data class Packet(val bytes: ByteArray) : Event()
            object TransientError : Event()
            data class FatalError(val errno: Int) : Event()
            object WakeUp : Event()
        }

        private val queue: BlockingQueue<Event> = LinkedBlockingQueue()
        val readCount = AtomicInteger(0)
        val pollCount = AtomicInteger(0)
        @Volatile
        var closed = false

        fun enqueuePacket(bytes: ByteArray) {
            queue.put(Event.Packet(bytes))
        }

        fun enqueueTransientError() {
            queue.put(Event.TransientError)
        }

        fun enqueueFatalError(errno: Int = 9) {
            queue.put(Event.FatalError(errno))
        }

        override fun poll(timeoutMs: Int): ReadPollStatus {
            pollCount.incrementAndGet()
            val next = queue.peek()
            if (next == null) {
                val waited = queue.poll(timeoutMs.toLong(), TimeUnit.MILLISECONDS)
                    ?: return ReadPollStatus.TIMEOUT
                // Put back at head? Instead, take directly in poll by holding pending event.
                pendingEvent = waited
            } else {
                pendingEvent = queue.poll()
            }
            return when (pendingEvent) {
                is Event.Packet -> ReadPollStatus.READY
                Event.TransientError -> {
                    pendingEvent = null
                    ReadPollStatus.TRANSIENT_ERROR
                }
                is Event.FatalError -> ReadPollStatus.READY
                Event.WakeUp -> {
                    pendingEvent = null
                    ReadPollStatus.TIMEOUT
                }
                null -> ReadPollStatus.TIMEOUT
            }
        }

        @Volatile
        private var pendingEvent: Event? = null

        override fun read(buffer: ByteArray): ReadResult {
            readCount.incrementAndGet()
            val ev = pendingEvent ?: queue.poll()
            pendingEvent = null
            return when (ev) {
                is Event.Packet -> {
                    val len = minOf(ev.bytes.size, buffer.size)
                    System.arraycopy(ev.bytes, 0, buffer, 0, len)
                    ReadResult.Data(len)
                }
                Event.TransientError -> ReadResult.TransientError
                is Event.FatalError -> ReadResult.FatalError(ev.errno)
                Event.WakeUp -> ReadResult.Empty
                null -> ReadResult.Empty
            }
        }

        override fun wakeUp() {
            queue.offer(Event.WakeUp)
        }

        override fun close() {
            closed = true
            wakeUp()
        }
    }

    private fun buildDnsQueryPayload(txId: Int, domain: String): ByteArray {
        val out = ByteArrayOutputStream()
        out.write((txId ushr 8) and 0xFF)
        out.write(txId and 0xFF)
        out.write(0x01); out.write(0x00) // RD=1
        out.write(0x00); out.write(0x01) // QDCOUNT=1
        out.write(0x00); out.write(0x00)
        out.write(0x00); out.write(0x00)
        out.write(0x00); out.write(0x00)
        for (label in domain.split('.')) {
            val b = label.toByteArray(Charsets.US_ASCII)
            out.write(b.size)
            out.write(b)
        }
        out.write(0)
        out.write(0x00); out.write(0x01) // A
        out.write(0x00); out.write(0x01) // IN
        return out.toByteArray()
    }

    private fun buildIpv4Packet(
        proto: Int,
        srcPort: Int,
        dstPort: Int,
        payload: ByteArray,
    ): ByteArray {
        val ipHeaderLen = 20
        val udpLen = 8 + payload.size
        val totalLen = ipHeaderLen + udpLen
        val pkt = ByteArray(totalLen)
        pkt[0] = 0x45.toByte() // IPv4, IHL=5
        pkt[2] = ((totalLen ushr 8) and 0xFF).toByte()
        pkt[3] = (totalLen and 0xFF).toByte()
        pkt[8] = 64
        pkt[9] = proto.toByte()
        pkt[12] = 10; pkt[13] = 215.toByte(); pkt[14] = 173.toByte(); pkt[15] = 1
        pkt[16] = 10; pkt[17] = 215.toByte(); pkt[18] = 173.toByte(); pkt[19] = 2
        pkt[20] = ((srcPort ushr 8) and 0xFF).toByte()
        pkt[21] = (srcPort and 0xFF).toByte()
        pkt[22] = ((dstPort ushr 8) and 0xFF).toByte()
        pkt[23] = (dstPort and 0xFF).toByte()
        pkt[24] = ((udpLen ushr 8) and 0xFF).toByte()
        pkt[25] = (udpLen and 0xFF).toByte()
        System.arraycopy(payload, 0, pkt, 28, payload.size)
        return pkt
    }

    private fun buildUdpDnsIpv4Packet(txId: Int, domain: String): ByteArray =
        buildIpv4Packet(17, 12345, 53, buildDnsQueryPayload(txId, domain))

    @Test
    fun oneSecondWithoutPacketsDoesAtMostTenReads() {
        val source = FakePacketSource()
        val active = AtomicBoolean(true)
        val executor = Executor { it.run() }

        val thread = Thread {
            DnsVpnPacketLoop.run(
                source = source,
                isActive = { active.get() },
                executor = executor,
                onPacket = {},
                onUnexpectedStop = {},
            )
        }
        thread.start()
        Thread.sleep(1000)
        active.set(false)
        source.wakeUp()
        thread.join(2000)

        val reads = source.readCount.get()
        assertTrue("Expected <= 10 reads in 1s idle, got $reads", reads <= 10)
    }

    @Test
    fun packetArrivingAfterSilenceIsHandledUnder100Ms() {
        val source = FakePacketSource()
        val active = AtomicBoolean(true)
        val executor = Executors.newSingleThreadExecutor()
        val handledLatch = CountDownLatch(1)
        val handledAt = AtomicInteger(0)

        val thread = Thread {
            DnsVpnPacketLoop.run(
                source = source,
                isActive = { active.get() },
                executor = executor,
                onPacket = {
                    handledAt.set((System.nanoTime() / 1_000_000L).toInt())
                    handledLatch.countDown()
                },
                onUnexpectedStop = {},
            )
        }
        thread.start()
        Thread.sleep(250) // Enter idle poll wait

        val sentMs = System.nanoTime() / 1_000_000L
        source.enqueuePacket(buildUdpDnsIpv4Packet(0x1234, "example.com"))
        assertTrue("Packet was not handled within 100ms", handledLatch.await(100, TimeUnit.MILLISECONDS))
        val elapsedMs = (System.nanoTime() / 1_000_000L) - sentMs
        assertTrue("Expected handling in < 100ms, took ${elapsedMs}ms", elapsedMs < 100)

        active.set(false)
        source.wakeUp()
        thread.join(2000)
        executor.shutdownNow()
    }

    @Test
    fun burstOf500PacketsProcessesAll() {
        val source = FakePacketSource()
        val active = AtomicBoolean(true)
        val executor = Executors.newFixedThreadPool(4)
        val count = 500
        val latch = CountDownLatch(count)

        for (i in 0 until count) {
            source.enqueuePacket(buildUdpDnsIpv4Packet(i, "site$i.example.com"))
        }

        val thread = Thread {
            DnsVpnPacketLoop.run(
                source = source,
                isActive = { active.get() },
                executor = executor,
                onPacket = { latch.countDown() },
                onUnexpectedStop = {},
            )
        }
        thread.start()

        assertTrue("Not all 500 packets processed in time", latch.await(5, TimeUnit.SECONDS))
        active.set(false)
        source.wakeUp()
        thread.join(2000)
        executor.shutdownNow()
    }

    @Test
    fun stopDuringWaitTerminatesThreadInUnderTwoSeconds() {
        val source = FakePacketSource()
        val active = AtomicBoolean(true)
        val executor = Executor { it.run() }

        val thread = Thread {
            DnsVpnPacketLoop.run(
                source = source,
                isActive = { active.get() },
                executor = executor,
                onPacket = {},
                onUnexpectedStop = {},
            )
        }
        thread.start()
        Thread.sleep(150)

        val stopStart = System.nanoTime()
        active.set(false)
        source.wakeUp()
        thread.join(2000)
        val stopMs = (System.nanoTime() - stopStart) / 1_000_000L

        assertTrue("Thread did not terminate", !thread.isAlive)
        assertTrue("Stop took ${stopMs}ms (>= 2000ms)", stopMs < 2000)
    }

    @Test
    fun stopAndRestartTenTimesLeavesOnlyOneThread() {
        var currentThread: Thread? = null
        var currentSource: FakePacketSource? = null
        val active = AtomicBoolean(false)

        fun startLoop(name: String) {
            active.set(false)
            currentSource?.wakeUp()
            currentThread?.join(1500)

            val source = FakePacketSource()
            currentSource = source
            active.set(true)
            val t = Thread({
                DnsVpnPacketLoop.run(
                    source = source,
                    isActive = { active.get() },
                    executor = Executor { it.run() },
                    onPacket = {},
                    onUnexpectedStop = {},
                )
            }, name)
            t.isDaemon = true
            currentThread = t
            t.start()
        }

        val prefix = "ChronosDnsVpnLoop-Test-"
        for (i in 1..10) {
            startLoop("$prefix$i")
            Thread.sleep(20)
        }

        val alive = Thread.getAllStackTraces().keys.count { it.isAlive && it.name.startsWith(prefix) }
        assertEquals("Expected exactly 1 alive loop thread after 10 restarts", 1, alive)

        active.set(false)
        currentSource?.wakeUp()
        currentThread?.join(1500)
    }

    @Test
    fun transientErrorsEintrAndEagainContinueLoop() {
        val source = FakePacketSource()
        val active = AtomicBoolean(true)
        val handledLatch = CountDownLatch(1)
        val unexpectedStops = AtomicInteger(0)

        source.enqueueTransientError()
        source.enqueueTransientError()
        source.enqueuePacket(buildUdpDnsIpv4Packet(0x55AA, "after-eintr.com"))

        val thread = Thread {
            DnsVpnPacketLoop.run(
                source = source,
                isActive = { active.get() },
                executor = Executor { it.run() },
                onPacket = { handledLatch.countDown() },
                onUnexpectedStop = { unexpectedStops.incrementAndGet() },
            )
        }
        thread.start()

        assertTrue("Loop exited on EINTR/EAGAIN instead of continuing", handledLatch.await(1, TimeUnit.SECONDS))
        assertEquals(0, unexpectedStops.get())

        active.set(false)
        source.wakeUp()
        thread.join(2000)
    }

    @Test
    fun fatalEbadfStopsLoopAndNotifiesService() {
        val source = FakePacketSource()
        val active = AtomicBoolean(true)
        val notifyLatch = CountDownLatch(1)
        val unexpectedStops = AtomicInteger(0)

        source.enqueueFatalError(9) // EBADF

        val thread = Thread {
            DnsVpnPacketLoop.run(
                source = source,
                isActive = { active.get() },
                executor = Executor { it.run() },
                onPacket = {},
                onUnexpectedStop = {
                    unexpectedStops.incrementAndGet()
                    active.set(false)
                    notifyLatch.countDown()
                },
            )
        }
        thread.start()

        assertTrue("Service was not notified on EBADF", notifyLatch.await(2, TimeUnit.SECONDS))
        thread.join(2000)
        assertTrue(!thread.isAlive)
        assertEquals(1, unexpectedStops.get())
    }

    @Test
    fun invalidIpv6AndTcpPacketsAreIgnoredWithoutStoppingLoop() {
        val source = FakePacketSource()
        val active = AtomicBoolean(true)
        val handled = CopyOnWriteArrayList<Int>()
        val validLatch = CountDownLatch(1)

        // 1. Invalid short packet
        source.enqueuePacket(byteArrayOf(1, 2, 3))
        // 2. IPv6 packet (version nibble = 6)
        val ipv6 = ByteArray(60)
        ipv6[0] = 0x60.toByte()
        source.enqueuePacket(ipv6)
        // 3. IPv4 TCP packet (proto = 6)
        val tcp = buildIpv4Packet(6, 12345, 53, buildDnsQueryPayload(0x1111, "tcp.example.com"))
        source.enqueuePacket(tcp)
        // 4. Valid UDP IPv4 DNS packet
        source.enqueuePacket(buildUdpDnsIpv4Packet(0x7788, "valid.example.com"))

        val thread = Thread {
            DnsVpnPacketLoop.run(
                source = source,
                isActive = { active.get() },
                executor = Executor { it.run() },
                onPacket = { pkt ->
                    val txId = ((pkt.payload[0].toInt() and 0xFF) shl 8) or (pkt.payload[1].toInt() and 0xFF)
                    handled.add(txId)
                    validLatch.countDown()
                },
                onUnexpectedStop = {},
            )
        }
        thread.start()

        assertTrue("Valid packet after invalid/IPv6/TCP was not handled", validLatch.await(2, TimeUnit.SECONDS))
        assertEquals(listOf(0x7788), handled.toList())

        active.set(false)
        source.wakeUp()
        thread.join(2000)
    }
}
