package io.github.danielwu05.chronos

/**
 * Pure DNS wire-format parser, domain matcher, and blocked-response builder,
 * plus pure IPv4/UDP packet framing helpers for [ChronosDnsVpnService].
 *
 * Contains no Android framework dependencies so it can be unit-tested directly on JVM.
 */
object DnsPacketFilter {

    enum class BlockResponseMode {
        NXDOMAIN,
        ZERO_IP
    }

    data class DnsQuestion(
        val transactionId: Int,
        val flags: Int,
        val qname: String,
        val qtype: Int,
        val qclass: Int,
        val questionEndOffset: Int
    )

    sealed class DnsDecision {
        data class Blocked(val responsePacket: ByteArray, val qname: String) : DnsDecision()
        data class Allowed(val qname: String) : DnsDecision()
        object Ignored : DnsDecision()
    }

    data class UdpIpv4Packet(
        val srcIp: ByteArray,
        val dstIp: ByteArray,
        val srcPort: Int,
        val dstPort: Int,
        val payload: ByteArray
    )

    private const val DNS_HEADER_LEN = 12
    private const val DNS_TYPE_A = 1
    private const val DNS_TYPE_AAAA = 28
    private const val DNS_CLASS_IN = 1
    private const val IPV4_PROTO_UDP = 17
    private const val DNS_PORT = 53

    /**
     * Mozilla's DoH canary domain (`use-application-dns.net` -> NXDOMAIN disables automatic DoH
     * in Firefox) plus known DoH resolver hostnames so browsers fall back to the Chronos DNS VPN.
     */
    val DOH_BYPASS_DOMAINS: Set<String> = setOf(
        "use-application-dns.net",
        "mozilla.cloudflare-dns.com",
        "firefox.dns.nextdns.io",
        "dns.google",
        "dns.google.com",
        "cloudflare-dns.com",
        "one.one.one.one",
        "1dot1dot1dot1.cloudflare-dns.com",
        "dns.quad9.net",
        "dns9.quad9.net",
        "dns10.quad9.net",
        "dns11.quad9.net",
        "dns.adguard.com",
        "dns.adguard-dns.com",
        "doh.opendns.com",
        "doh.cleanbrowsing.org",
        "doh.mullvad.net",
        "dns.mullvad.net",
        "doh.dns.sb",
        "dns.nextdns.io"
    )

    fun normalizeDomain(raw: String): String {
        var host = raw.trim().lowercase().trimEnd('.')
        while (host.startsWith("www.")) {
            host = host.removePrefix("www.")
        }
        return host
    }

    fun isDomainBlocked(
        qname: String,
        blockedDomains: Set<String>,
        allowedDomains: Set<String> = emptySet(),
        blockDohDomains: Boolean = false,
        listDomains: Set<String> = emptySet()
    ): Boolean {
        val host = normalizeDomain(qname)
        if (host.isEmpty()) return false
        for (rawAllowed in allowedDomains) {
            val a = normalizeDomain(rawAllowed)
            if (a.isEmpty()) continue
            if (host == a || host.endsWith(".$a")) {
                return false
            }
        }
        if (blockDohDomains) {
            for (dohDomain in DOH_BYPASS_DOMAINS) {
                if (host == dohDomain || host.endsWith(".$dohDomain")) {
                    return true
                }
            }
        }
        if (blockedDomains.isNotEmpty()) {
            for (rawBlocked in blockedDomains) {
                val d = normalizeDomain(rawBlocked)
                if (d.isEmpty()) continue
                if (host == d || host.endsWith(".$d")) {
                    return true
                }
            }
        }
        if (listDomains.isNotEmpty() && host != "localhost" && host != "127.0.0.1") {
            var current = host
            while (true) {
                if (listDomains.contains(current)) {
                    return true
                }
                val dot = current.indexOf('.')
                if (dot == -1) break
                val rest = current.substring(dot + 1)
                if (!rest.contains('.')) break
                current = rest
            }
        }
        return false
    }

    /**
     * Parses the DNS header and first question from a standard DNS query packet.
     * Returns `null` if the packet is malformed, is already a response (`QR=1`),
     * or does not contain a valid uncompressed question.
     */
    fun parseQuestion(packet: ByteArray, length: Int = packet.size): DnsQuestion? {
        if (length < DNS_HEADER_LEN + 5 || length > packet.size) return null

        val transactionId = readU16(packet, 0)
        val flags = readU16(packet, 2)
        val isResponse = (flags and 0x8000) != 0
        val opcode = (flags ushr 11) and 0x0F
        val qdCount = readU16(packet, 4)
        if (isResponse || opcode != 0 || qdCount < 1) return null

        var offset = DNS_HEADER_LEN
        val labels = ArrayList<String>(4)
        while (offset < length) {
            val labelLen = packet[offset].toInt() and 0xFF
            offset += 1
            if (labelLen == 0) {
                break
            }
            if ((labelLen and 0xC0) != 0 || labelLen > 63) {
                return null
            }
            if (offset + labelLen > length) {
                return null
            }
            val label = String(packet, offset, labelLen, Charsets.US_ASCII).lowercase()
            labels.add(label)
            offset += labelLen
        }

        if (labels.isEmpty() || offset + 4 > length) return null
        val qname = labels.joinToString(".")
        val qtype = readU16(packet, offset)
        val qclass = readU16(packet, offset + 2)
        val questionEndOffset = offset + 4

        return DnsQuestion(
            transactionId = transactionId,
            flags = flags,
            qname = qname,
            qtype = qtype,
            qclass = qclass,
            questionEndOffset = questionEndOffset
        )
    }

    /**
     * Pure DNS filter: given a raw DNS query packet and a set of blocked domains,
     * decides whether to answer immediately (`Blocked` with NXDOMAIN or 0.0.0.0/::)
     * or forward upstream (`Allowed`), or ignore malformed/non-query packets (`Ignored`).
     */
    fun filterDnsQuery(
        packet: ByteArray,
        length: Int = packet.size,
        blockedDomains: Set<String>,
        mode: BlockResponseMode = BlockResponseMode.NXDOMAIN,
        allowedDomains: Set<String> = emptySet(),
        blockDohDomains: Boolean = false,
        listDomains: Set<String> = emptySet()
    ): DnsDecision {
        val question = parseQuestion(packet, length) ?: return DnsDecision.Ignored
        if (!isDomainBlocked(question.qname, blockedDomains, allowedDomains, blockDohDomains, listDomains)) {
            return DnsDecision.Allowed(question.qname)
        }
        val response = buildBlockedResponse(packet, question, mode)
        return DnsDecision.Blocked(responsePacket = response, qname = question.qname)
    }

    fun buildBlockedResponse(
        queryPacket: ByteArray,
        question: DnsQuestion,
        mode: BlockResponseMode = BlockResponseMode.NXDOMAIN
    ): ByteArray {
        val rdBit = question.flags and 0x0100
        val qEnd = question.questionEndOffset

        if (mode == BlockResponseMode.ZERO_IP &&
            question.qclass == DNS_CLASS_IN &&
            (question.qtype == DNS_TYPE_A || question.qtype == DNS_TYPE_AAAA)
        ) {
            val rdataLen = if (question.qtype == DNS_TYPE_A) 4 else 16
            val out = ByteArray(qEnd + 12 + rdataLen)
            System.arraycopy(queryPacket, 0, out, 0, qEnd)
            // QR=1, OPCODE=0, AA=0, TC=0, RD=copied, RA=1, Z=0, RCODE=0 (NOERROR)
            writeU16(out, 2, 0x8080 or rdBit)
            writeU16(out, 4, 1) // QDCOUNT
            writeU16(out, 6, 1) // ANCOUNT
            writeU16(out, 8, 0) // NSCOUNT
            writeU16(out, 10, 0) // ARCOUNT

            // Answer RR pointing to QNAME at offset 12 (0xC00C)
            var p = qEnd
            writeU16(out, p, 0xC00C); p += 2
            writeU16(out, p, question.qtype); p += 2
            writeU16(out, p, DNS_CLASS_IN); p += 2
            writeU32(out, p, 60); p += 4 // TTL = 60s
            writeU16(out, p, rdataLen) // remaining bytes are already 0 (0.0.0.0 or ::)
            return out
        }

        // NXDOMAIN (RCODE = 3): works uniformly for A, AAAA, HTTPS/SVCB, TXT, etc.
        val out = ByteArray(qEnd)
        System.arraycopy(queryPacket, 0, out, 0, qEnd)
        writeU16(out, 2, 0x8083 or rdBit)
        writeU16(out, 4, 1) // QDCOUNT
        writeU16(out, 6, 0) // ANCOUNT
        writeU16(out, 8, 0) // NSCOUNT
        writeU16(out, 10, 0) // ARCOUNT
        return out
    }

    /**
     * Parses an IPv4 UDP packet destined to port 53 (DNS). Returns `null` for any
     * non-IPv4, non-UDP, non-port-53, or truncated packet.
     */
    fun parseUdpIpv4Packet(packet: ByteArray, length: Int = packet.size): UdpIpv4Packet? {
        if (length < 28 || length > packet.size) return null
        val version = (packet[0].toInt() ushr 4) and 0x0F
        if (version != 4) return null

        val ihl = (packet[0].toInt() and 0x0F) * 4
        if (ihl < 20 || ihl + 8 > length) return null

        val protocol = packet[9].toInt() and 0xFF
        if (protocol != IPV4_PROTO_UDP) return null

        val ipTotalLen = readU16(packet, 2)
        if (ipTotalLen < ihl + 8 || ipTotalLen > length) return null

        val srcPort = readU16(packet, ihl)
        val dstPort = readU16(packet, ihl + 2)
        if (dstPort != DNS_PORT) return null

        val udpLen = readU16(packet, ihl + 4)
        if (udpLen < 8 || ihl + udpLen > ipTotalLen) return null

        val srcIp = packet.copyOfRange(12, 16)
        val dstIp = packet.copyOfRange(16, 20)
        val payload = packet.copyOfRange(ihl + 8, ihl + udpLen)

        return UdpIpv4Packet(
            srcIp = srcIp,
            dstIp = dstIp,
            srcPort = srcPort,
            dstPort = dstPort,
            payload = payload
        )
    }

    /**
     * Wraps [dnsResponse] in an IPv4 + UDP response packet swapping source and destination
     * addresses and ports from [request], with valid IPv4 and UDP checksums.
     */
    fun buildUdpIpv4Response(request: UdpIpv4Packet, dnsResponse: ByteArray): ByteArray {
        val ipHeaderLen = 20
        val udpHeaderLen = 8
        val udpLen = udpHeaderLen + dnsResponse.size
        val totalLen = ipHeaderLen + udpLen
        val out = ByteArray(totalLen)

        // IPv4 Header
        out[0] = 0x45.toByte() // Version 4, IHL 5 (20 bytes)
        out[1] = 0x00
        writeU16(out, 2, totalLen)
        writeU16(out, 4, 0) // Identification
        writeU16(out, 6, 0x4000) // Don't Fragment
        out[8] = 64.toByte() // TTL
        out[9] = IPV4_PROTO_UDP.toByte()
        writeU16(out, 10, 0) // Checksum placeholder
        System.arraycopy(request.dstIp, 0, out, 12, 4)
        System.arraycopy(request.srcIp, 0, out, 16, 4)
        writeU16(out, 10, computeChecksum(out, 0, ipHeaderLen))

        // UDP Header
        writeU16(out, ipHeaderLen, request.dstPort)
        writeU16(out, ipHeaderLen + 2, request.srcPort)
        writeU16(out, ipHeaderLen + 4, udpLen)
        writeU16(out, ipHeaderLen + 6, 0) // Checksum placeholder
        System.arraycopy(dnsResponse, 0, out, ipHeaderLen + udpHeaderLen, dnsResponse.size)

        val udpChecksum = computeUdpChecksum(
            srcIp = request.dstIp,
            dstIp = request.srcIp,
            udpSegment = out,
            udpOffset = ipHeaderLen,
            udpLen = udpLen
        )
        writeU16(out, ipHeaderLen + 6, udpChecksum)

        return out
    }

    private fun computeChecksum(data: ByteArray, offset: Int, length: Int): Int {
        var sum = 0L
        var i = offset
        val end = offset + length
        while (i + 1 < end) {
            sum += readU16(data, i)
            i += 2
        }
        if (i < end) {
            sum += (data[i].toInt() and 0xFF) shl 8
        }
        while ((sum ushr 16) != 0L) {
            sum = (sum and 0xFFFF) + (sum ushr 16)
        }
        return (sum.inv() and 0xFFFF).toInt()
    }

    private fun computeUdpChecksum(
        srcIp: ByteArray,
        dstIp: ByteArray,
        udpSegment: ByteArray,
        udpOffset: Int,
        udpLen: Int
    ): Int {
        var sum = 0L
        sum += readU16(srcIp, 0) + readU16(srcIp, 2)
        sum += readU16(dstIp, 0) + readU16(dstIp, 2)
        sum += IPV4_PROTO_UDP
        sum += udpLen

        var i = udpOffset
        val end = udpOffset + udpLen
        while (i + 1 < end) {
            sum += readU16(udpSegment, i)
            i += 2
        }
        if (i < end) {
            sum += (udpSegment[i].toInt() and 0xFF) shl 8
        }
        while ((sum ushr 16) != 0L) {
            sum = (sum and 0xFFFF) + (sum ushr 16)
        }
        val result = (sum.inv() and 0xFFFF).toInt()
        return if (result == 0) 0xFFFF else result
    }

    private fun readU16(buf: ByteArray, offset: Int): Int {
        return ((buf[offset].toInt() and 0xFF) shl 8) or (buf[offset + 1].toInt() and 0xFF)
    }

    private fun writeU16(buf: ByteArray, offset: Int, value: Int) {
        buf[offset] = ((value ushr 8) and 0xFF).toByte()
        buf[offset + 1] = (value and 0xFF).toByte()
    }

    private fun writeU32(buf: ByteArray, offset: Int, value: Int) {
        buf[offset] = ((value ushr 24) and 0xFF).toByte()
        buf[offset + 1] = ((value ushr 16) and 0xFF).toByte()
        buf[offset + 2] = ((value ushr 8) and 0xFF).toByte()
        buf[offset + 3] = (value and 0xFF).toByte()
    }
}
