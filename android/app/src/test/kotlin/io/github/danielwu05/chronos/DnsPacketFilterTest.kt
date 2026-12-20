package io.github.danielwu05.chronos

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayOutputStream

class DnsPacketFilterTest {

    private fun buildDnsQuery(
        txId: Int,
        domain: String,
        qtype: Int = 1,
        qclass: Int = 1,
        rd: Boolean = true
    ): ByteArray {
        val out = ByteArrayOutputStream()
        out.write((txId ushr 8) and 0xFF)
        out.write(txId and 0xFF)
        val flags = if (rd) 0x0100 else 0x0000
        out.write((flags ushr 8) and 0xFF)
        out.write(flags and 0xFF)
        // QDCOUNT = 1, ANCOUNT = 0, NSCOUNT = 0, ARCOUNT = 0
        out.write(0); out.write(1)
        out.write(0); out.write(0)
        out.write(0); out.write(0)
        out.write(0); out.write(0)

        for (label in domain.split('.')) {
            val bytes = label.toByteArray(Charsets.US_ASCII)
            out.write(bytes.size)
            out.write(bytes)
        }
        out.write(0)
        out.write((qtype ushr 8) and 0xFF); out.write(qtype and 0xFF)
        out.write((qclass ushr 8) and 0xFF); out.write(qclass and 0xFF)
        return out.toByteArray()
    }

    private fun readU16(bytes: ByteArray, offset: Int): Int =
        ((bytes[offset].toInt() and 0xFF) shl 8) or (bytes[offset + 1].toInt() and 0xFF)

    @Test
    fun blockedDomainAndSubdomainReturnNxdomainWithPreservedTransactionId() {
        val query = buildDnsQuery(txId = 0x42AF, domain = "m.YouTube.com", qtype = 1)
        val decision = DnsPacketFilter.filterDnsQuery(
            packet = query,
            blockedDomains = setOf("youtube.com", "reddit.com"),
            mode = DnsPacketFilter.BlockResponseMode.NXDOMAIN
        )

        assertTrue(decision is DnsPacketFilter.DnsDecision.Blocked)
        val blocked = decision as DnsPacketFilter.DnsDecision.Blocked
        assertEquals("m.youtube.com", blocked.qname)

        val resp = blocked.responsePacket
        assertEquals(0x42AF, readU16(resp, 0))
        val flags = readU16(resp, 2)
        assertTrue((flags and 0x8000) != 0) // QR = 1
        assertTrue((flags and 0x0100) != 0) // RD copied
        assertTrue((flags and 0x0080) != 0) // RA = 1
        assertEquals(3, flags and 0x000F) // RCODE = NXDOMAIN (3)
        assertEquals(1, readU16(resp, 4)) // QDCOUNT = 1
        assertEquals(0, readU16(resp, 6)) // ANCOUNT = 0
    }

    @Test
    fun zeroIpModeReturnsZeroAddressForAAndAaaaQueries() {
        val queryA = buildDnsQuery(txId = 0x1122, domain = "www.reddit.com", qtype = 1)
        val resA = DnsPacketFilter.filterDnsQuery(
            packet = queryA,
            blockedDomains = setOf("reddit.com"),
            mode = DnsPacketFilter.BlockResponseMode.ZERO_IP
        ) as DnsPacketFilter.DnsDecision.Blocked
        val respA = resA.responsePacket
        assertEquals(0, readU16(respA, 2) and 0x000F) // NOERROR
        assertEquals(1, readU16(respA, 6)) // ANCOUNT = 1
        assertArrayEquals(
            byteArrayOf(0, 0, 0, 0),
            respA.copyOfRange(respA.size - 4, respA.size)
        )

        val queryAaaa = buildDnsQuery(txId = 0x3344, domain = "reddit.com", qtype = 28)
        val resAaaa = DnsPacketFilter.filterDnsQuery(
            packet = queryAaaa,
            blockedDomains = setOf("reddit.com"),
            mode = DnsPacketFilter.BlockResponseMode.ZERO_IP
        ) as DnsPacketFilter.DnsDecision.Blocked
        val respAaaa = resAaaa.responsePacket
        assertEquals(1, readU16(respAaaa, 6))
        assertArrayEquals(
            ByteArray(16),
            respAaaa.copyOfRange(respAaaa.size - 16, respAaaa.size)
        )
    }

    @Test
    fun allowedDomainIsForwardedWithoutFalseSuffixCollision() {
        val query = buildDnsQuery(txId = 0x7788, domain = "notyoutube.com")
        val decision = DnsPacketFilter.filterDnsQuery(
            packet = query,
            blockedDomains = setOf("youtube.com")
        )
        assertTrue(decision is DnsPacketFilter.DnsDecision.Allowed)
        assertEquals("notyoutube.com", (decision as DnsPacketFilter.DnsDecision.Allowed).qname)
    }

    @Test
    fun malformedOrResponsePacketsAreIgnored() {
        assertEquals(
            DnsPacketFilter.DnsDecision.Ignored,
            DnsPacketFilter.filterDnsQuery(ByteArray(5), blockedDomains = setOf("youtube.com"))
        )

        val responseLike = buildDnsQuery(txId = 0x0102, domain = "youtube.com")
        responseLike[2] = (responseLike[2].toInt() or 0x80).toByte() // QR = 1
        assertEquals(
            DnsPacketFilter.DnsDecision.Ignored,
            DnsPacketFilter.filterDnsQuery(responseLike, blockedDomains = setOf("youtube.com"))
        )
    }

    @Test
    fun ipv4UdpPacketParsingAndResponseFramingSwapEndpoints() {
        val dnsQuery = buildDnsQuery(txId = 0x99AA, domain = "youtube.com")
        val req = DnsPacketFilter.UdpIpv4Packet(
            srcIp = byteArrayOf(10, 215.toByte(), 173.toByte(), 1),
            dstIp = byteArrayOf(10, 215.toByte(), 173.toByte(), 2),
            srcPort = 51234,
            dstPort = 53,
            payload = dnsQuery
        )
        // Build an incoming query packet with src=10.215.173.1:51234 -> dst=10.215.173.2:53
        val incoming = DnsPacketFilter.buildUdpIpv4Response(
            DnsPacketFilter.UdpIpv4Packet(
                srcIp = req.dstIp,
                dstIp = req.srcIp,
                srcPort = req.dstPort,
                dstPort = req.srcPort,
                payload = ByteArray(0)
            ),
            dnsQuery
        )

        val parsed = DnsPacketFilter.parseUdpIpv4Packet(incoming, incoming.size)
        assertNotNull(parsed)
        assertArrayEquals(req.srcIp, parsed!!.srcIp)
        assertArrayEquals(req.dstIp, parsed.dstIp)
        assertEquals(51234, parsed.srcPort)
        assertEquals(53, parsed.dstPort)
        assertArrayEquals(dnsQuery, parsed.payload)

        val blocked = DnsPacketFilter.filterDnsQuery(
            parsed.payload,
            blockedDomains = setOf("youtube.com")
        ) as DnsPacketFilter.DnsDecision.Blocked
        val responseIpPacket = DnsPacketFilter.buildUdpIpv4Response(parsed, blocked.responsePacket)
        assertEquals(0x45, responseIpPacket[0].toInt() and 0xFF)
        assertEquals(17, responseIpPacket[9].toInt() and 0xFF)
        assertArrayEquals(req.dstIp, responseIpPacket.copyOfRange(12, 16))
        assertArrayEquals(req.srcIp, responseIpPacket.copyOfRange(16, 20))
        assertEquals(53, readU16(responseIpPacket, 20))
        assertEquals(51234, readU16(responseIpPacket, 22))

        // Non-port-53 UDP packet must be ignored
        responseIpPacket[22] = 0
        responseIpPacket[23] = 80
        assertNull(DnsPacketFilter.parseUdpIpv4Packet(responseIpPacket, responseIpPacket.size))
    }

    @Test
    fun adultDomainIsBlockedByDefaultWhenInBlockedSet() {
        val query = buildDnsQuery(txId = 0x9911, domain = "pornhub.com", qtype = 1)
        val decision = DnsPacketFilter.filterDnsQuery(
            packet = query,
            blockedDomains = setOf("pornhub.com", "xvideos.com"),
            mode = DnsPacketFilter.BlockResponseMode.NXDOMAIN
        )
        assertTrue(decision is DnsPacketFilter.DnsDecision.Blocked)
        assertEquals("pornhub.com", (decision as DnsPacketFilter.DnsDecision.Blocked).qname)
    }

    @Test
    fun adultDomainInAllowlistReturnsAllowedDecision() {
        val query = buildDnsQuery(txId = 0x9922, domain = "pornhub.com", qtype = 1)
        val decision = DnsPacketFilter.filterDnsQuery(
            packet = query,
            blockedDomains = setOf("pornhub.com", "xvideos.com"),
            allowedDomains = setOf("pornhub.com")
        )
        assertTrue(decision is DnsPacketFilter.DnsDecision.Allowed)
        assertEquals("pornhub.com", (decision as DnsPacketFilter.DnsDecision.Allowed).qname)
    }

    @Test
    fun subdomainOfAllowlistExceptionIsAllowed() {
        val query = buildDnsQuery(txId = 0x9933, domain = "cdn.pornhub.com", qtype = 1)
        val decision = DnsPacketFilter.filterDnsQuery(
            packet = query,
            blockedDomains = setOf("pornhub.com", "xvideos.com"),
            allowedDomains = setOf("pornhub.com")
        )
        assertTrue(decision is DnsPacketFilter.DnsDecision.Allowed)
        assertEquals("cdn.pornhub.com", (decision as DnsPacketFilter.DnsDecision.Allowed).qname)
    }

    @Test
    fun firefoxDohCanaryAndKnownDohResolversReturnNxdomainWhenDohBlockingEnabled() {
        val canaryQueries = listOf(
            buildDnsQuery(txId = 0xA001, domain = "use-application-dns.net", qtype = 1),
            buildDnsQuery(txId = 0xA002, domain = "use-application-dns.net", qtype = 28),
            buildDnsQuery(txId = 0xA003, domain = "use-application-dns.net", qtype = 65)
        )
        for (query in canaryQueries) {
            val decision = DnsPacketFilter.filterDnsQuery(
                packet = query,
                blockedDomains = emptySet(),
                mode = DnsPacketFilter.BlockResponseMode.NXDOMAIN,
                blockDohDomains = true
            )
            assertTrue(decision is DnsPacketFilter.DnsDecision.Blocked)
            val resp = (decision as DnsPacketFilter.DnsDecision.Blocked).responsePacket
            assertEquals(3, readU16(resp, 2) and 0x000F) // RCODE = NXDOMAIN
        }

        for (dohHost in listOf(
            "mozilla.cloudflare-dns.com",
            "firefox.dns.nextdns.io",
            "dns.google",
            "cloudflare-dns.com",
            "dns.quad9.net"
        )) {
            val query = buildDnsQuery(txId = 0xB001, domain = dohHost, qtype = 1)
            val decision = DnsPacketFilter.filterDnsQuery(
                packet = query,
                blockedDomains = setOf("example.com"),
                mode = DnsPacketFilter.BlockResponseMode.NXDOMAIN,
                blockDohDomains = true
            )
            assertTrue("Expected NXDOMAIN for $dohHost", decision is DnsPacketFilter.DnsDecision.Blocked)
            val resp = (decision as DnsPacketFilter.DnsDecision.Blocked).responsePacket
            assertEquals(3, readU16(resp, 2) and 0x000F)
        }

        // Normal domain remains allowed when DoH blocking is active.
        val normalQuery = buildDnsQuery(txId = 0xC001, domain = "wikipedia.org", qtype = 1)
        val normalDecision = DnsPacketFilter.filterDnsQuery(
            packet = normalQuery,
            blockedDomains = setOf("example.com"),
            blockDohDomains = true
        )
        assertTrue(normalDecision is DnsPacketFilter.DnsDecision.Allowed)

        // Default (blockDohDomains = false) preserves existing pure-filter behavior.
        val canaryDefault = DnsPacketFilter.filterDnsQuery(
            packet = buildDnsQuery(txId = 0xD001, domain = "use-application-dns.net"),
            blockedDomains = setOf("example.com")
        )
        assertTrue(canaryDefault is DnsPacketFilter.DnsDecision.Allowed)
    }

    @Test
    fun listDomainsBlocksNonSeedDomainAndSubdomains() {
        val listOnly = setOf("some-adult-site.example")
        for (host in listOf(
            "some-adult-site.example",
            "m.some-adult-site.example",
            "www.some-adult-site.example",
            "a.b.some-adult-site.example"
        )) {
            val query = buildDnsQuery(txId = 0xE001, domain = host, qtype = 1)
            val decision = DnsPacketFilter.filterDnsQuery(
                packet = query,
                blockedDomains = emptySet(),
                listDomains = listOnly,
                mode = DnsPacketFilter.BlockResponseMode.NXDOMAIN
            )
            assertTrue("Expected NXDOMAIN for $host", decision is DnsPacketFilter.DnsDecision.Blocked)
            val resp = (decision as DnsPacketFilter.DnsDecision.Blocked).responsePacket
            assertEquals(3, readU16(resp, 2) and 0x000F)
        }
    }

    @Test
    fun listDomainsRespectsAllowedDomainsAndSubdomains() {
        val listOnly = setOf("some-adult-site.example")
        val allowedRoot = setOf("some-adult-site.example")

        for (host in listOf("some-adult-site.example", "cdn.some-adult-site.example")) {
            val query = buildDnsQuery(txId = 0xE002, domain = host)
            val decision = DnsPacketFilter.filterDnsQuery(
                packet = query,
                blockedDomains = emptySet(),
                listDomains = listOnly,
                allowedDomains = allowedRoot
            )
            assertTrue("Expected Allowed for $host", decision is DnsPacketFilter.DnsDecision.Allowed)
        }

        val allowedSub = setOf("safe.some-adult-site.example")
        for (host in listOf("safe.some-adult-site.example", "api.safe.some-adult-site.example")) {
            val decision = DnsPacketFilter.filterDnsQuery(
                packet = buildDnsQuery(txId = 0xE003, domain = host),
                blockedDomains = emptySet(),
                listDomains = listOnly,
                allowedDomains = allowedSub
            )
            assertTrue("Expected Allowed for $host", decision is DnsPacketFilter.DnsDecision.Allowed)
        }

        val siblingBlocked = DnsPacketFilter.filterDnsQuery(
            packet = buildDnsQuery(txId = 0xE004, domain = "other.some-adult-site.example"),
            blockedDomains = emptySet(),
            listDomains = listOnly,
            allowedDomains = allowedSub
        )
        assertTrue(siblingBlocked is DnsPacketFilter.DnsDecision.Blocked)
    }

    @Test
    fun listDomainsDoesNotFalseMatchSimilarHost() {
        val listOnly = setOf("dom.com")
        for (host in listOf("notdom.com", "fakedom.com", "dom.com.other.org")) {
            val decision = DnsPacketFilter.filterDnsQuery(
                packet = buildDnsQuery(txId = 0xE005, domain = host),
                blockedDomains = emptySet(),
                listDomains = listOnly
            )
            assertTrue("Expected Allowed for $host", decision is DnsPacketFilter.DnsDecision.Allowed)
        }
    }

    @Test
    fun listDomainsMatchesUppercaseAndTrailingDot() {
        val listOnly = setOf("dom.com")
        assertTrue(
            DnsPacketFilter.isDomainBlocked(
                qname = "DOM.COM.",
                blockedDomains = emptySet(),
                listDomains = listOnly
            )
        )
        assertTrue(
            DnsPacketFilter.isDomainBlocked(
                qname = "M.DOM.COM.",
                blockedDomains = emptySet(),
                listDomains = listOnly
            )
        )
    }
}
