package io.github.danielwu05.chronos

import java.net.URLEncoder

/**
 * Pure JVM-testable Android package/host -> service mapping and foreground guard
 * decision for FILTER-GUARD (synced with Rust `filter_guard`).
 */
object FilterGuardPolicy {

    data class GuardMatch(
        val serviceId: String,
        val displayName: String,
        val packageName: String
    )

    data class BrowserGuardMatch(
        val serviceId: String,
        val displayName: String,
        val packageName: String,
        val host: String
    )

    private val EXCLUDED_PACKAGES: Set<String> = setOf(
        "com.google.android.apps.youtube.music",
        "com.google.android.apps.youtube.kids"
    )

    private val EXCLUDED_DOMAINS: Set<String> = setOf(
        "music.youtube.com",
        "kids.youtube.com",
        "youtubekids.com"
    )

    private val SERVICE_DOMAINS: List<Pair<String, String>> = listOf(
        "youtube.com" to "youtube",
        "youtu.be" to "youtube",
        "youtube-nocookie.com" to "youtube",
        "instagram.com" to "instagram",
        "instagr.am" to "instagram",
        "tiktok.com" to "tiktok",
        "linkedin.com" to "linkedin",
        "lnkd.in" to "linkedin",
        "x.com" to "x",
        "twitter.com" to "x",
        "reddit.com" to "reddit",
        "redd.it" to "reddit"
    )

    private val PACKAGE_TO_SERVICE: Map<String, String> = mapOf(
        "com.google.android.youtube" to "youtube",
        "com.google.android.youtube.tv" to "youtube",
        "com.instagram.android" to "instagram",
        "com.instagram.lite" to "instagram",
        "com.zhiliaoapp.musically" to "tiktok",
        "com.ss.android.ugc.trill" to "tiktok",
        "com.zhiliaoapp.musically.go" to "tiktok",
        "com.ss.android.ugc.trill.go" to "tiktok",
        "com.linkedin.android" to "linkedin",
        "com.linkedin.android.lite" to "linkedin",
        "com.twitter.android" to "x",
        "com.twitter.android.lite" to "x",
        "com.reddit.frontpage" to "reddit"
    )

    fun serviceForPackage(packageName: String?): String? {
        val norm = packageName?.trim()?.lowercase() ?: return null
        if (norm.isEmpty() || EXCLUDED_PACKAGES.contains(norm)) return null
        return PACKAGE_TO_SERVICE[norm]
    }

    fun hostMatchesDomain(host: String, domain: String): Boolean {
        return host == domain || host.endsWith(".$domain")
    }

    fun serviceForHost(rawHostOrUrl: String?): String? {
        val host = BrowserUrlExtractor.extractHostFromAddressBarText(rawHostOrUrl) ?: return null
        if (EXCLUDED_DOMAINS.any { hostMatchesDomain(host, it) }) return null
        return SERVICE_DOMAINS.firstOrNull { (domain, _) -> hostMatchesDomain(host, domain) }?.second
    }

    fun primaryHostForService(serviceId: String): String = when (serviceId.trim().lowercase()) {
        "youtube" -> "youtube.com"
        "instagram" -> "instagram.com"
        "tiktok" -> "tiktok.com"
        "linkedin" -> "linkedin.com"
        "x", "twitter" -> "x.com"
        "reddit" -> "reddit.com"
        else -> serviceId.trim().lowercase()
    }

    fun displayNameForService(serviceId: String): String = when (serviceId.trim().lowercase()) {
        "youtube" -> "YouTube"
        "instagram" -> "Instagram"
        "tiktok" -> "TikTok"
        "linkedin" -> "LinkedIn"
        "x", "twitter" -> "X"
        "reddit" -> "Reddit"
        else -> serviceId
    }

    fun evaluateForegroundPackage(
        packageName: String?,
        activeGuardedServices: Set<String>
    ): GuardMatch? {
        if (activeGuardedServices.isEmpty()) return null
        val pkg = packageName?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        val serviceId = serviceForPackage(pkg) ?: return null
        val active = activeGuardedServices.any { it.trim().lowercase() == serviceId }
        if (!active) return null
        return GuardMatch(
            serviceId = serviceId,
            displayName = displayNameForService(serviceId),
            packageName = pkg
        )
    }

    fun evaluateBrowserSite(
        packageName: String?,
        siteHostOrUrl: String?,
        activeGuardedServices: Set<String>,
        connectedExtensionBrowsers: Set<String> = emptySet()
    ): BrowserGuardMatch? {
        if (activeGuardedServices.isEmpty()) return null
        val pkg = packageName?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        if (!BrowserUrlExtractor.isBrowserPackage(pkg)) return null
        val host = BrowserUrlExtractor.extractHostFromAddressBarText(siteHostOrUrl) ?: return null
        val serviceId = serviceForHost(host) ?: return null
        val active = activeGuardedServices.any { it.trim().lowercase() == serviceId }
        if (!active) return null

        // On Android only Firefox-family browsers support the Chronos extension;
        // Chromium/Chrome browsers have no extension support and must always be guarded.
        if (BrowserUrlExtractor.isFirefoxFamilyPackage(pkg)) {
            val firefoxConnected = connectedExtensionBrowsers.any {
                it.trim().equals("firefox", ignoreCase = true)
            }
            if (firefoxConnected) return null
        }

        return BrowserGuardMatch(
            serviceId = serviceId,
            displayName = displayNameForService(serviceId),
            packageName = pkg,
            host = host
        )
    }

    fun blockedUrlForGuard(
        serviceId: String,
        host: String,
        apiPort: Int = 4545
    ): String {
        val cleanService = serviceId.trim().lowercase()
        val cleanHost = BrowserUrlExtractor.extractHostFromAddressBarText(host)
            ?: primaryHostForService(cleanService)
        val displayName = displayNameForService(cleanService)
        return "http://127.0.0.1:$apiPort/blocked" +
            "?entity=filter_guard" +
            "&service=${URLEncoder.encode(cleanService, "UTF-8")}" +
            "&site=${URLEncoder.encode(cleanHost, "UTF-8")}" +
            "&name=${URLEncoder.encode(displayName, "UTF-8")}" +
            "&reason=filter_unsupported" +
            "&url=${URLEncoder.encode("https://$cleanHost", "UTF-8")}" +
            "&via=nav"
    }
}
