package io.github.danielwu05.chronos

import java.io.BufferedReader
import java.io.File
import java.util.concurrent.Executors
import java.util.concurrent.Future
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference

/**
 * Abstraction for persisting only the adult domain list file path (never the 76k domains)
 * so [AdultListLoader] can reload it on service restart and be unit-tested on JVM.
 */
interface AdultListPathStore {
    fun getPath(): String?
    fun setPath(path: String?)
}

/**
 * Loads the file-backed adult domain blocklist (~76k entries) on a background thread
 * and atomically swaps the active immutable [Set] reference so concurrent DNS queries
 * never observe a half-loaded set or block on I/O.
 */
class AdultListLoader {

    private val domainsRef = AtomicReference<Set<String>>(emptySet())
    private val generation = AtomicLong(0L)
    private val publishLock = Any()
    private var initializedFromStore = false

    private val executor = Executors.newSingleThreadExecutor { r ->
        Thread(r, "ChronosAdultListLoader").apply { isDaemon = true }
    }

    val currentDomains: Set<String>
        get() = domainsRef.get()

    /**
     * Persists [path] (if [store] is provided) and schedules a background reload,
     * or clears the in-memory set immediately when [path] is null/blank.
     */
    fun updatePath(path: String?, store: AdultListPathStore? = null): Future<*>? {
        val cleanPath = path?.trim()?.takeIf { it.isNotEmpty() }
        store?.setPath(cleanPath)

        if (cleanPath == null) {
            synchronized(publishLock) {
                generation.incrementAndGet()
                initializedFromStore = true
                domainsRef.set(emptySet())
            }
            return null
        }

        val gen = synchronized(publishLock) {
            initializedFromStore = true
            generation.incrementAndGet()
        }
        return executor.submit {
            val loaded = loadFileSafe(cleanPath)
            synchronized(publishLock) {
                if (generation.get() == gen) {
                    domainsRef.set(loaded)
                }
            }
        }
    }

    /**
     * Reloads the persisted list path once after process/service restart if no
     * explicit [updatePath] has been applied yet in this process.
     */
    fun reloadIfNeeded(store: AdultListPathStore): Future<*>? {
        val (savedPath, gen) = synchronized(publishLock) {
            if (initializedFromStore) return null
            initializedFromStore = true
            val p = store.getPath()?.trim()?.takeIf { it.isNotEmpty() } ?: return null
            p to generation.incrementAndGet()
        }
        return executor.submit {
            val loaded = loadFileSafe(savedPath)
            synchronized(publishLock) {
                if (generation.get() == gen) {
                    domainsRef.set(loaded)
                }
            }
        }
    }

    companion object {
        fun loadFileSafe(path: String): Set<String> {
            return try {
                val file = File(path)
                if (!file.isFile || !file.canRead()) {
                    return emptySet()
                }
                file.bufferedReader(Charsets.UTF_8).use { reader ->
                    parseDomainList(reader)
                }
            } catch (_: Throwable) {
                emptySet()
            }
        }

        fun parseDomainList(text: String): Set<String> {
            return text.reader().buffered().use { parseDomainList(it) }
        }

        fun parseDomainList(reader: BufferedReader): Set<String> {
            val out = HashSet<String>(4096)
            while (true) {
                val line = reader.readLine() ?: break
                val dom = extractDomainFromLine(line) ?: continue
                out.add(dom)
            }
            return out
        }

        private fun extractDomainFromLine(line: String): String? {
            val hashIdx = line.indexOf('#')
            val limit = if (hashIdx >= 0) hashIdx else line.length
            var i = 0
            while (i < limit && line[i] <= ' ') i++
            if (i >= limit) return null

            val t1Start = i
            while (i < limit && line[i] > ' ') i++
            val t1End = i

            val firstToken = line.substring(t1Start, t1End)
            val rawDomain = if (firstToken == "0.0.0.0" || firstToken == "127.0.0.1") {
                while (i < limit && line[i] <= ' ') i++
                if (i >= limit) return null
                val t2Start = i
                while (i < limit && line[i] > ' ') i++
                line.substring(t2Start, i)
            } else {
                firstToken
            }

            return normalizeAndValidate(rawDomain)
        }

        private fun normalizeAndValidate(raw: String): String? {
            var host = raw.trim().lowercase()
            if (host.startsWith("https://")) {
                host = host.removePrefix("https://")
            } else if (host.startsWith("http://")) {
                host = host.removePrefix("http://")
            }
            val slash = host.indexOf('/')
            if (slash >= 0) host = host.substring(0, slash)
            val query = host.indexOf('?')
            if (query >= 0) host = host.substring(0, query)
            val colon = host.indexOf(':')
            if (colon >= 0) host = host.substring(0, colon)

            host = host.trimEnd('.')
            while (host.startsWith("www.")) {
                host = host.removePrefix("www.")
            }

            if (host.isEmpty() ||
                !host.contains('.') ||
                host == "localhost" ||
                host == "127.0.0.1" ||
                host.startsWith("0.0.0.0") ||
                host.startsWith('.') ||
                host.endsWith('.') ||
                host.contains("..")
            ) {
                return null
            }

            var hasAlnum = false
            for (idx in 0 until host.length) {
                val c = host[idx]
                val isAlnum = (c in 'a'..'z') || (c in '0'..'9')
                if (isAlnum) {
                    hasAlnum = true
                } else if (c != '-' && c != '_' && c != '.') {
                    return null
                }
            }
            return if (hasAlnum) host else null
        }
    }
}
