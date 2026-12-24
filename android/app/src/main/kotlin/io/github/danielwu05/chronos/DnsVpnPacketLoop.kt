package io.github.danielwu05.chronos

import java.util.concurrent.Executor

internal enum class ReadPollStatus {
    READY,
    TIMEOUT,
    TRANSIENT_ERROR,
    FATAL_ERROR,
}

internal sealed class ReadResult {
    data class Data(val length: Int) : ReadResult()
    object Empty : ReadResult()
    object Eof : ReadResult()
    object TransientError : ReadResult()
    data class FatalError(val errno: Int? = null, val cause: Throwable? = null) : ReadResult()
}

internal interface VpnPacketSource : AutoCloseable {
    fun poll(timeoutMs: Int): ReadPollStatus
    fun read(buffer: ByteArray): ReadResult
    fun wakeUp() {}
    override fun close() {}
}

internal object DnsVpnPacketLoop {
    const val MAX_PACKET_SIZE = 4096
    const val POLL_TIMEOUT_MS = 500

    fun run(
        source: VpnPacketSource,
        isActive: () -> Boolean,
        executor: Executor,
        onPacket: (DnsPacketFilter.UdpIpv4Packet) -> Unit,
        onUnexpectedStop: () -> Unit,
    ) {
        val buffer = ByteArray(MAX_PACKET_SIZE)
        var unexpectedExit = false

        while (isActive() && !Thread.currentThread().isInterrupted) {
            val pollStatus = try {
                source.poll(POLL_TIMEOUT_MS)
            } catch (_: Throwable) {
                if (isActive()) unexpectedExit = true
                break
            }

            when (pollStatus) {
                ReadPollStatus.TIMEOUT, ReadPollStatus.TRANSIENT_ERROR -> continue
                ReadPollStatus.FATAL_ERROR -> {
                    if (isActive()) unexpectedExit = true
                    break
                }
                ReadPollStatus.READY -> Unit
            }

            if (!isActive() || Thread.currentThread().isInterrupted) break

            val res = try {
                source.read(buffer)
            } catch (_: Throwable) {
                if (isActive()) unexpectedExit = true
                break
            }

            when (res) {
                is ReadResult.Data -> {
                    val udpPacket = DnsPacketFilter.parseUdpIpv4Packet(buffer, res.length) ?: continue
                    try {
                        executor.execute {
                            onPacket(udpPacket)
                        }
                    } catch (_: Throwable) {
                        if (!isActive()) break
                    }
                }
                ReadResult.Empty, ReadResult.TransientError -> continue
                ReadResult.Eof, is ReadResult.FatalError -> {
                    if (isActive()) unexpectedExit = true
                    break
                }
            }
        }

        if (unexpectedExit && isActive()) {
            onUnexpectedStop()
        }
    }
}
