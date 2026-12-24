package io.github.danielwu05.chronos

import android.content.Context
import android.content.Intent
import android.net.ConnectivityManager
import android.net.VpnService
import android.os.Build
import android.os.ParcelFileDescriptor
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import android.system.StructPollfd
import java.io.FileDescriptor
import java.io.FileOutputStream
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.Inet4Address
import java.net.InetAddress
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Local DNS-only VpnService that intercepts only queries directed to its virtual DNS
 * endpoint (`10.215.173.2/32`). Blocked domains receive an immediate NXDOMAIN response
 * without touching any non-DNS traffic; all other queries are forwarded to the system's
 * active upstream DNS resolvers over protected UDP sockets.
 */
class ChronosDnsVpnService : VpnService() {

    private var tunInterface: ParcelFileDescriptor? = null
    private var packetSource: VpnPacketSource? = null
    private var readerThread: Thread? = null
    private var queryExecutor: ExecutorService? = null
    private val writeLock = Any()

    @Volatile
    private var active = false

    override fun onCreate() {
        super.onCreate()
        loadPersistedDomains(applicationContext)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            stopVpn()
            stopSelf()
            return START_NOT_STICKY
        }
        startVpn()
        return START_STICKY
    }

    override fun onRevoke() {
        stopVpn()
        stopSelf()
        super.onRevoke()
    }

    override fun onDestroy() {
        stopVpn()
        super.onDestroy()
    }

    @Synchronized
    private fun startVpn() {
        if (active && tunInterface != null) {
            isRunning = true
            return
        }
        stopVpn()

        val builder = Builder()
            .setSession("Chronos DNS Filter")
            .addAddress(VPN_LOCAL_IP, 32)
            .addDnsServer(VPN_DNS_IP)
            .addRoute(VPN_DNS_IP, 32)
            .setMtu(1500)

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            builder.setMetered(false)
        }

        try {
            builder.addDisallowedApplication(packageName)
        } catch (_: Throwable) {
        }

        val pfd = try {
            builder.establish()
        } catch (_: Throwable) {
            null
        }
        if (pfd == null) {
            isRunning = false
            stopSelf()
            return
        }

        tunInterface = pfd
        val source = OsTunPacketSource(pfd.fileDescriptor)
        packetSource = source
        active = true
        isRunning = true

        val executor = Executors.newFixedThreadPool(8)
        queryExecutor = executor

        val thread = Thread({
            runPacketLoop(pfd, source, executor)
        }, "ChronosDnsVpnLoop")
        thread.isDaemon = true
        readerThread = thread
        thread.start()
    }

    @Synchronized
    private fun stopVpn() {
        active = false
        isRunning = false
        val sourceToClose = packetSource
        packetSource = null
        try {
            sourceToClose?.wakeUp()
        } catch (_: Throwable) {
        }
        try {
            tunInterface?.close()
        } catch (_: Throwable) {
        }
        tunInterface = null
        val threadToJoin = readerThread
        readerThread = null
        try {
            threadToJoin?.interrupt()
        } catch (_: Throwable) {
        }
        if (threadToJoin != null && threadToJoin !== Thread.currentThread()) {
            try {
                threadToJoin.join(1500)
            } catch (_: Throwable) {
            }
        }
        try {
            sourceToClose?.close()
        } catch (_: Throwable) {
        }
        try {
            queryExecutor?.shutdownNow()
        } catch (_: Throwable) {
        }
        queryExecutor = null
    }

    private fun runPacketLoop(
        pfd: ParcelFileDescriptor,
        source: VpnPacketSource,
        executor: ExecutorService,
    ) {
        val output = FileOutputStream(pfd.fileDescriptor)
        try {
            DnsVpnPacketLoop.run(
                source = source,
                isActive = { active },
                executor = executor,
                onPacket = { udpPacket ->
                    handleDnsQuery(udpPacket, output)
                },
                onUnexpectedStop = {
                    if (active) {
                        stopVpn()
                        stopSelf()
                    }
                },
            )
        } finally {
            try {
                source.close()
            } catch (_: Throwable) {
            }
        }
    }

    private class OsTunPacketSource(
        private val tunFd: FileDescriptor,
    ) : VpnPacketSource {
        private val wakeReadFd: FileDescriptor?
        private val wakeWriteFd: FileDescriptor?
        private val closed = AtomicBoolean(false)

        init {
            val pipe = try {
                Os.pipe()
            } catch (_: Throwable) {
                null
            }
            wakeReadFd = pipe?.getOrNull(0)
            wakeWriteFd = pipe?.getOrNull(1)
        }

        override fun poll(timeoutMs: Int): ReadPollStatus {
            if (closed.get()) return ReadPollStatus.FATAL_ERROR
            val pollFds = if (wakeReadFd != null) {
                arrayOf(
                    StructPollfd().apply {
                        fd = tunFd
                        events = OsConstants.POLLIN.toShort()
                    },
                    StructPollfd().apply {
                        fd = wakeReadFd
                        events = OsConstants.POLLIN.toShort()
                    },
                )
            } else {
                arrayOf(
                    StructPollfd().apply {
                        fd = tunFd
                        events = OsConstants.POLLIN.toShort()
                    },
                )
            }

            val readyCount = try {
                Os.poll(pollFds, timeoutMs)
            } catch (e: ErrnoException) {
                return if (e.errno == OsConstants.EINTR || e.errno == OsConstants.EAGAIN) {
                    ReadPollStatus.TRANSIENT_ERROR
                } else {
                    ReadPollStatus.FATAL_ERROR
                }
            } catch (_: Throwable) {
                return ReadPollStatus.FATAL_ERROR
            }

            if (readyCount == 0) return ReadPollStatus.TIMEOUT

            if (pollFds.size > 1 && (pollFds[1].revents.toInt() and OsConstants.POLLIN) != 0) {
                return ReadPollStatus.TIMEOUT
            }

            val revents = pollFds[0].revents.toInt()
            if ((revents and OsConstants.POLLNVAL) != 0) {
                return ReadPollStatus.FATAL_ERROR
            }
            if ((revents and OsConstants.POLLIN) != 0) {
                return ReadPollStatus.READY
            }
            if ((revents and (OsConstants.POLLERR or OsConstants.POLLHUP)) != 0) {
                return ReadPollStatus.FATAL_ERROR
            }
            return ReadPollStatus.TIMEOUT
        }

        override fun read(buffer: ByteArray): ReadResult {
            if (closed.get()) return ReadResult.FatalError(OsConstants.EBADF)
            return try {
                val n = Os.read(tunFd, buffer, 0, buffer.size)
                when {
                    n > 0 -> ReadResult.Data(n)
                    n == 0 -> ReadResult.Empty
                    else -> ReadResult.Eof
                }
            } catch (e: ErrnoException) {
                if (e.errno == OsConstants.EINTR || e.errno == OsConstants.EAGAIN) {
                    ReadResult.TransientError
                } else {
                    ReadResult.FatalError(e.errno, e)
                }
            } catch (t: Throwable) {
                ReadResult.FatalError(null, t)
            }
        }

        override fun wakeUp() {
            val fd = wakeWriteFd ?: return
            if (closed.get()) return
            try {
                Os.write(fd, byteArrayOf(1), 0, 1)
            } catch (_: Throwable) {
            }
        }

        override fun close() {
            if (!closed.compareAndSet(false, true)) return
            wakeReadFd?.let {
                try {
                    Os.close(it)
                } catch (_: Throwable) {
                }
            }
            wakeWriteFd?.let {
                try {
                    Os.close(it)
                } catch (_: Throwable) {
                }
            }
        }
    }

    private fun handleDnsQuery(request: DnsPacketFilter.UdpIpv4Packet, output: FileOutputStream) {
        if (!active) return
        val responseDns = when (
            val decision = DnsPacketFilter.filterDnsQuery(
                packet = request.payload,
                length = request.payload.size,
                blockedDomains = blockedDomains,
                mode = DnsPacketFilter.BlockResponseMode.NXDOMAIN,
                allowedDomains = allowedDomains,
                blockDohDomains = true,
                listDomains = adultListLoader.currentDomains
            )
        ) {
            is DnsPacketFilter.DnsDecision.Blocked -> decision.responsePacket
            is DnsPacketFilter.DnsDecision.Allowed -> forwardUpstreamDns(request.payload) ?: return
            DnsPacketFilter.DnsDecision.Ignored -> return
        }

        val ipResponse = DnsPacketFilter.buildUdpIpv4Response(request, responseDns)
        synchronized(writeLock) {
            if (!active) return
            try {
                output.write(ipResponse)
            } catch (_: Throwable) {
            }
        }
    }

    private fun forwardUpstreamDns(queryPayload: ByteArray): ByteArray? {
        val upstreams = resolveUpstreamDnsServers()
        val respBuf = ByteArray(MAX_DNS_RESPONSE_SIZE)

        for (server in upstreams) {
            if (!active) return null
            var socket: DatagramSocket? = null
            try {
                socket = DatagramSocket()
                if (!protect(socket)) {
                    continue
                }
                socket.soTimeout = UPSTREAM_TIMEOUT_MS
                val reqPacket = DatagramPacket(queryPayload, queryPayload.size, server, 53)
                socket.send(reqPacket)

                val respPacket = DatagramPacket(respBuf, respBuf.size)
                socket.receive(respPacket)
                if (respPacket.length > 0) {
                    return respBuf.copyOfRange(0, respPacket.length)
                }
            } catch (_: Throwable) {
                // Try next upstream DNS resolver.
            } finally {
                try {
                    socket?.close()
                } catch (_: Throwable) {
                }
            }
        }
        return null
    }

    private fun resolveUpstreamDnsServers(): List<InetAddress> {
        val out = mutableListOf<InetAddress>()
        for (server in upstreamServers) {
            try {
                val addr = InetAddress.getByName(server)
                if (addr is Inet4Address && !addr.isLoopbackAddress) {
                    out.add(addr)
                }
            } catch (_: Throwable) {
            }
        }
        if (out.isNotEmpty()) {
            return out
        }

        try {
            val cm = getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
            val network = cm?.activeNetwork
            val linkProps = if (network != null) cm.getLinkProperties(network) else null
            val dnsList = linkProps?.dnsServers.orEmpty()
            for (addr in dnsList) {
                if (addr is Inet4Address && !addr.isLoopbackAddress) {
                    val hostAddr = addr.hostAddress
                    if (hostAddr != VPN_DNS_IP && hostAddr != VPN_LOCAL_IP) {
                        out.add(addr)
                    }
                }
            }
        } catch (_: Throwable) {
        }

        if (out.isEmpty()) {
            for (fallback in FALLBACK_UPSTREAMS) {
                try {
                    out.add(InetAddress.getByName(fallback))
                } catch (_: Throwable) {
                }
            }
        }
        return out
    }

    companion object {
        const val ACTION_START = "io.github.danielwu05.chronos.action.START_DNS_VPN"
        const val ACTION_STOP = "io.github.danielwu05.chronos.action.STOP_DNS_VPN"

        private const val VPN_LOCAL_IP = "10.215.173.1"
        private const val VPN_DNS_IP = "10.215.173.2"
        private const val PREFS_NAME = "chronos_dns_vpn"
        private const val KEY_BLOCKED_DOMAINS = "blocked_domains"
        private const val KEY_ALLOWED_DOMAINS = "allowed_domains"
        private const val KEY_UPSTREAM_SERVERS = "upstream_servers"
        private const val KEY_ADULT_LIST_PATH = "adult_list_path"
        private const val MAX_PACKET_SIZE = 4096
        private const val MAX_DNS_RESPONSE_SIZE = 4096
        private const val UPSTREAM_TIMEOUT_MS = 2000
        private val FALLBACK_UPSTREAMS = listOf("1.1.1.1", "8.8.8.8")

        @Volatile
        var isRunning: Boolean = false
            private set

        @Volatile
        var blockedDomains: Set<String> = emptySet()
            private set

        @Volatile
        var allowedDomains: Set<String> = emptySet()
            private set

        @Volatile
        var upstreamServers: List<String> = emptyList()
            private set

        private val adultListLoader = AdultListLoader()

        val adultListDomains: Set<String>
            get() = adultListLoader.currentDomains

        private class PrefsAdultListPathStore(context: Context) : AdultListPathStore {
            private val appContext = context.applicationContext

            override fun getPath(): String? {
                return try {
                    val prefs = appContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                    prefs.getString(KEY_ADULT_LIST_PATH, null)
                } catch (_: Throwable) {
                    null
                }
            }

            override fun setPath(path: String?) {
                try {
                    val prefs = appContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                    val editor = prefs.edit()
                    if (path == null) {
                        editor.remove(KEY_ADULT_LIST_PATH)
                    } else {
                        editor.putString(KEY_ADULT_LIST_PATH, path)
                    }
                    editor.apply()
                } catch (_: Throwable) {
                }
            }
        }

        fun updateAdultListPath(context: Context, path: String?) {
            adultListLoader.updatePath(path, PrefsAdultListPathStore(context))
        }

        fun updateBlockedDomains(context: Context, domains: Collection<String>) {
            val normalized = domains
                .map { DnsPacketFilter.normalizeDomain(it) }
                .filter { it.isNotEmpty() }
                .toSet()
            blockedDomains = normalized
            try {
                val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                prefs.edit().putStringSet(KEY_BLOCKED_DOMAINS, normalized).apply()
            } catch (_: Throwable) {
            }
        }

        fun updateAllowedDomains(context: Context, domains: Collection<String>) {
            val normalized = domains
                .map { DnsPacketFilter.normalizeDomain(it) }
                .filter { it.isNotEmpty() }
                .toSet()
            allowedDomains = normalized
            try {
                val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                prefs.edit().putStringSet(KEY_ALLOWED_DOMAINS, normalized).apply()
            } catch (_: Throwable) {
            }
        }

        fun updateUpstreamServers(context: Context, servers: Collection<String>) {
            val cleaned = servers.map { it.trim() }.filter { it.isNotEmpty() }
            upstreamServers = cleaned
            try {
                val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                prefs.edit().putStringSet(KEY_UPSTREAM_SERVERS, cleaned.toSet()).apply()
            } catch (_: Throwable) {
            }
        }

        fun loadPersistedDomains(context: Context): Set<String> {
            try {
                val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                if (allowedDomains.isEmpty()) {
                    allowedDomains = prefs.getStringSet(KEY_ALLOWED_DOMAINS, emptySet())
                        .orEmpty()
                        .map { DnsPacketFilter.normalizeDomain(it) }
                        .filter { it.isNotEmpty() }
                        .toSet()
                }
                if (upstreamServers.isEmpty()) {
                    upstreamServers = prefs.getStringSet(KEY_UPSTREAM_SERVERS, emptySet())
                        .orEmpty()
                        .map { it.trim() }
                        .filter { it.isNotEmpty() }
                }
            } catch (_: Throwable) {
            }

            try {
                adultListLoader.reloadIfNeeded(PrefsAdultListPathStore(context))
            } catch (_: Throwable) {
            }

            val current = blockedDomains
            if (current.isNotEmpty()) return current
            return try {
                val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                val loaded = prefs.getStringSet(KEY_BLOCKED_DOMAINS, emptySet())
                    .orEmpty()
                    .map { DnsPacketFilter.normalizeDomain(it) }
                    .filter { it.isNotEmpty() }
                    .toSet()
                blockedDomains = loaded
                loaded
            } catch (_: Throwable) {
                emptySet()
            }
        }

        fun start(context: Context) {
            loadPersistedDomains(context)
            val intent = Intent(context, ChronosDnsVpnService::class.java).apply {
                action = ACTION_START
            }
            context.startService(intent)
        }

        fun stop(context: Context) {
            val intent = Intent(context, ChronosDnsVpnService::class.java).apply {
                action = ACTION_STOP
            }
            try {
                context.startService(intent)
            } catch (_: Throwable) {
                context.stopService(Intent(context, ChronosDnsVpnService::class.java))
            }
        }
    }
}
