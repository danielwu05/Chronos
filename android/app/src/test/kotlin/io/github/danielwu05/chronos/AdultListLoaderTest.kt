package io.github.danielwu05.chronos

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.nio.file.Files
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference

class AdultListLoaderTest {

    private class FakeAdultListPathStore(initialPath: String? = null) : AdultListPathStore {
        @Volatile
        private var storedPath: String? = initialPath

        override fun getPath(): String? = storedPath

        override fun setPath(path: String?) {
            storedPath = path
        }
    }

    @Test
    fun parseDomainListHandlesHostsPlainCommentsBlankLocalhostAndBinaryGarbage() {
        val input = buildString {
            appendLine("# comment line")
            appendLine("   ")
            appendLine("0.0.0.0 badsite.com")
            appendLine("127.0.0.1 other-bad.net # inline comment")
            appendLine("plain-adult.org")
            appendLine("0.0.0.0 www.strip-www.example")
            appendLine("0.0.0.0 UPPER.EXAMPLE")
            appendLine("0.0.0.0 localhost")
            appendLine("127.0.0.1 localhost")
            appendLine("0.0.0.0")
            appendLine("0.0.0.0 0.0.0.0")
            appendLine("\u0000\uFFFD\u0007.\u0001\uFFFD")
            appendLine("invalid_no_dot")
        }

        val parsed = AdultListLoader.parseDomainList(input)
        assertEquals(
            setOf(
                "badsite.com",
                "other-bad.net",
                "plain-adult.org",
                "strip-www.example",
                "upper.example"
            ),
            parsed
        )
    }

    @Test
    fun missingEmptyAndCorruptFilesProduceEmptySetWithoutExceptionWhileSeedsStillBlock() {
        val tempDir = Files.createTempDirectory("chronos_adult_loader_missing").toFile()
        try {
            val loader = AdultListLoader()
            val seeds = setOf("pornhub.com")

            // 1. Missing file
            val missing = File(tempDir, "does_not_exist.txt")
            loader.updatePath(missing.absolutePath)?.get(5, TimeUnit.SECONDS)
            assertTrue(loader.currentDomains.isEmpty())
            assertTrue(
                DnsPacketFilter.isDomainBlocked(
                    qname = "pornhub.com",
                    blockedDomains = seeds,
                    listDomains = loader.currentDomains
                )
            )

            // 2. Empty file
            val emptyFile = File(tempDir, "empty.txt")
            emptyFile.writeText("")
            loader.updatePath(emptyFile.absolutePath)?.get(5, TimeUnit.SECONDS)
            assertTrue(loader.currentDomains.isEmpty())
            assertTrue(
                DnsPacketFilter.isDomainBlocked(
                    qname = "www.pornhub.com",
                    blockedDomains = seeds,
                    listDomains = loader.currentDomains
                )
            )

            // 3. Binary corrupt file
            val corruptFile = File(tempDir, "corrupt.txt")
            corruptFile.writeBytes(byteArrayOf(0xFF.toByte(), 0x00, 0xFE.toByte(), 0x2E, 0x01, 0x0A, 0x23, 0x0A))
            loader.updatePath(corruptFile.absolutePath)?.get(5, TimeUnit.SECONDS)
            assertTrue(loader.currentDomains.isEmpty())
            assertTrue(
                DnsPacketFilter.isDomainBlocked(
                    qname = "pornhub.com",
                    blockedDomains = seeds,
                    listDomains = loader.currentDomains
                )
            )
        } finally {
            tempDir.deleteRecursively()
        }
    }

    @Test
    fun performanceLoads80kDomainsUnder3sAnd10kQueriesUnder1s() {
        val tempDir = Files.createTempDirectory("chronos_adult_loader_perf").toFile()
        try {
            val listFile = File(tempDir, "adult_domains.txt")
            listFile.bufferedWriter().use { w ->
                for (i in 0 until 80_000) {
                    w.write("0.0.0.0 adult-site-$i.example\n")
                }
            }

            val loader = AdultListLoader()
            val loadStartNs = System.nanoTime()
            loader.updatePath(listFile.absolutePath)?.get(10, TimeUnit.SECONDS)
            val loadElapsedMs = (System.nanoTime() - loadStartNs) / 1_000_000L

            val snapshot = loader.currentDomains
            assertEquals(80_000, snapshot.size)
            assertTrue("Expected load < 3000ms, got ${loadElapsedMs}ms", loadElapsedMs < 3000L)

            val queries = Array(10_000) { idx ->
                when (idx % 4) {
                    0 -> "adult-site-${(idx * 7) % 80_000}.example"
                    1 -> "m.adult-site-${(idx * 13) % 80_000}.example"
                    2 -> "a.b.adult-site-${(idx * 17) % 80_000}.example"
                    else -> "safe-domain-$idx.org"
                }
            }

            var blockedCount = 0
            val queryStartNs = System.nanoTime()
            for (q in queries) {
                if (DnsPacketFilter.isDomainBlocked(qname = q, blockedDomains = emptySet(), listDomains = snapshot)) {
                    blockedCount++
                }
            }
            val queryElapsedMs = (System.nanoTime() - queryStartNs) / 1_000_000L

            assertEquals(7500, blockedCount)
            assertTrue("Expected 10k queries < 1000ms, got ${queryElapsedMs}ms", queryElapsedMs < 1000L)
        } finally {
            tempDir.deleteRecursively()
        }
    }

    @Test
    fun concurrentQueriesNeverSeeHalfReloadedSet() {
        val tempDir = Files.createTempDirectory("chronos_adult_loader_conc").toFile()
        try {
            val fileA = File(tempDir, "list_a.txt")
            fileA.writeText((0 until 500).joinToString("\n") { "0.0.0.0 set-a-$it.example" })
            val fileB = File(tempDir, "list_b.txt")
            fileB.writeText((0 until 500).joinToString("\n") { "0.0.0.0 set-b-$it.example" })

            val loader = AdultListLoader()
            loader.updatePath(fileA.absolutePath)?.get(5, TimeUnit.SECONDS)

            val failure = AtomicReference<Throwable?>(null)
            val stopLatch = CountDownLatch(1)
            val readers = (0 until 4).map {
                Thread {
                    try {
                        while (stopLatch.count > 0 && failure.get() == null) {
                            val snap = loader.currentDomains
                            val hasAFirst = DnsPacketFilter.isDomainBlocked("set-a-0.example", emptySet(), listDomains = snap)
                            val hasALast = DnsPacketFilter.isDomainBlocked("set-a-499.example", emptySet(), listDomains = snap)
                            val hasBFirst = DnsPacketFilter.isDomainBlocked("set-b-0.example", emptySet(), listDomains = snap)
                            val hasBLast = DnsPacketFilter.isDomainBlocked("set-b-499.example", emptySet(), listDomains = snap)

                            val pureA = hasAFirst && hasALast && !hasBFirst && !hasBLast
                            val pureB = !hasAFirst && !hasALast && hasBFirst && hasBLast
                            if (!pureA && !pureB) {
                                failure.compareAndSet(
                                    null,
                                    AssertionError("Observed partial/mixed set: A=($hasAFirst,$hasALast) B=($hasBFirst,$hasBLast) size=${snap.size}")
                                )
                            }
                        }
                    } catch (t: Throwable) {
                        failure.compareAndSet(null, t)
                    }
                }.apply { start() }
            }

            for (round in 0 until 20) {
                val target = if (round % 2 == 0) fileB else fileA
                loader.updatePath(target.absolutePath)?.get(5, TimeUnit.SECONDS)
            }

            stopLatch.countDown()
            readers.forEach { it.join(5000) }
            assertNull("Unexpected failure during concurrent reload: ${failure.get()}", failure.get())
        } finally {
            tempDir.deleteRecursively()
        }
    }

    @Test
    fun nullPathClearsDomainsAndPersistedPathReloadsAfterSimulatedRestart() {
        val tempDir = Files.createTempDirectory("chronos_adult_loader_restart").toFile()
        try {
            val file = File(tempDir, "adult_domains.txt")
            file.writeText("0.0.0.0 persisted-adult.example\n")
            val store = FakeAdultListPathStore()

            // First service lifecycle
            val loader1 = AdultListLoader()
            loader1.updatePath(file.absolutePath, store)?.get(5, TimeUnit.SECONDS)
            assertEquals(file.absolutePath, store.getPath())
            assertTrue(loader1.currentDomains.contains("persisted-adult.example"))

            // Simulated service restart (fresh in-memory AdultListLoader reading persisted path)
            val loader2 = AdultListLoader()
            assertTrue(loader2.currentDomains.isEmpty())
            loader2.reloadIfNeeded(store)?.get(5, TimeUnit.SECONDS)
            assertTrue(loader2.currentDomains.contains("persisted-adult.example"))

            // Passing null clears both in-memory domains and stored path
            loader2.updatePath(null, store)
            assertNull(store.getPath())
            assertFalse(loader2.currentDomains.contains("persisted-adult.example"))
            assertTrue(loader2.currentDomains.isEmpty())
        } finally {
            tempDir.deleteRecursively()
        }
    }
}
