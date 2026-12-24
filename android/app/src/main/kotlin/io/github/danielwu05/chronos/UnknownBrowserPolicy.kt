package io.github.danielwu05.chronos

import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import java.util.concurrent.ConcurrentHashMap

/**
 * Detects unsupported Android browser packages using PackageManager intent queries
 * (`ACTION_VIEW` https://example.com + `CATEGORY_BROWSABLE` AND `CATEGORY_APP_BROWSER`)
 * plus a fixed list of known browsers without URL extraction, with per-package
 * version-aware caching.
 */
class UnknownBrowserDetector(
    private val gateway: PackageGateway,
    private val ownPackageName: String
) {
    interface PackageGateway {
        fun queryBrowsableHttpViewPackages(): Set<String>
        fun queryAppBrowserCategoryPackages(): Set<String>
        fun getPackageVersionCode(packageName: String): Long?
    }

    private data class CacheEntry(
        val isUnknownBrowser: Boolean,
        val versionCode: Long
    )

    private val cache = ConcurrentHashMap<String, CacheEntry>()

    fun isUnknownBrowser(packageName: String?): Boolean {
        val realPkg = packageName?.trim()?.takeIf { it.isNotEmpty() } ?: return false
        val pkg = realPkg.lowercase()
        if (pkg == ownPackageName.trim().lowercase()) return false
        if (BrowserUrlExtractor.isBrowserPackage(pkg)) return false

        // PackageManager is case-sensitive (UC Browser is `com.UCMobile.intl`).
        val versionCode = gateway.getPackageVersionCode(realPkg) ?: gateway.getPackageVersionCode(pkg)
        if (versionCode == null) {
            cache.remove(pkg)
            return false
        }

        val cached = cache[pkg]
        if (cached != null && cached.versionCode == versionCode) {
            return cached.isUnknownBrowser
        }

        val detected = if (pkg in UNSUPPORTED_KNOWN_BROWSER_PACKAGES) {
            true
        } else {
            val viewHttp = gateway.queryBrowsableHttpViewPackages()
            val appBrowser = gateway.queryAppBrowserCategoryPackages()
            pkg in viewHttp && pkg in appBrowser
        }

        cache[pkg] = CacheEntry(isUnknownBrowser = detected, versionCode = versionCode)
        return detected
    }

    fun invalidatePackage(packageName: String?) {
        val pkg = packageName?.trim()?.lowercase()?.takeIf { it.isNotEmpty() } ?: return
        cache.remove(pkg)
    }

    fun clearCache() {
        cache.clear()
    }

    companion object {
        val UNSUPPORTED_KNOWN_BROWSER_PACKAGES: Set<String> = setOf(
            "com.duckduckgo.mobile.android",
            "com.kiwibrowser.browser",
            "com.opera.gx",
            "com.opera.mini.native",
            "com.opera.touch",
            "org.torproject.torbrowser",
            "org.torproject.torbrowser_alpha",
            "org.cromite.cromite",
            "com.yandex.browser",
            "com.yandex.browser.lite",
            "org.bromite.bromite",
            "us.spotco.mulch",
            "mark.via.gp",
            "com.mycompany.app.soulbrowser",
            "com.alohamobile.browser",
            "com.cloudmosa.puffinfree",
            "com.ucmobile.intl",
            "mobi.mgeek.tunnybrowser",
            "com.transsion.phoenix",
            "com.mi.globalbrowser",
            "com.android.browser",
            "com.stoutner.privacybrowser.standard",
            "com.stoutner.privacybrowser.free",
            "de.baumann.browser",
            "acr.browser.lightning",
            "jp.hazuki.yuzubrowser",
            "com.qwant.liberty",
            "com.ecosia.android",
            "org.gnu.icecat",
            "com.brave.browser_beta",
            "com.brave.browser_nightly",
            "com.microsoft.emmx.beta",
            "com.microsoft.emmx.dev",
            "com.microsoft.emmx.canary",
            "com.vivaldi.browser.snapshot",
            "com.opera.browser.beta"
        )
    }
}

class AndroidBrowserPackageGateway(
    private val context: Context
) : UnknownBrowserDetector.PackageGateway {

    override fun queryBrowsableHttpViewPackages(): Set<String> {
        val intent = Intent(Intent.ACTION_VIEW, Uri.parse("https://example.com")).apply {
            addCategory(Intent.CATEGORY_BROWSABLE)
        }
        return queryPackages(intent)
    }

    override fun queryAppBrowserCategoryPackages(): Set<String> {
        val intent = Intent(Intent.ACTION_MAIN).apply {
            addCategory(Intent.CATEGORY_APP_BROWSER)
        }
        return queryPackages(intent)
    }

    override fun getPackageVersionCode(packageName: String): Long? {
        val pm = context.packageManager
        return try {
            val info = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                pm.getPackageInfo(packageName, PackageManager.PackageInfoFlags.of(0))
            } else {
                @Suppress("DEPRECATION")
                pm.getPackageInfo(packageName, 0)
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                info.longVersionCode
            } else {
                @Suppress("DEPRECATION")
                info.versionCode.toLong()
            }
        } catch (_: Throwable) {
            null
        }
    }

    private fun queryPackages(intent: Intent): Set<String> {
        val pm = context.packageManager
        val resolved = try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                pm.queryIntentActivities(
                    intent,
                    PackageManager.ResolveInfoFlags.of(PackageManager.MATCH_ALL.toLong())
                )
            } else {
                @Suppress("DEPRECATION")
                pm.queryIntentActivities(intent, PackageManager.MATCH_ALL)
            }
        } catch (_: Throwable) {
            emptyList()
        }
        val out = mutableSetOf<String>()
        for (info in resolved) {
            val pkg = info.activityInfo?.packageName?.trim()?.lowercase()
            if (!pkg.isNullOrEmpty()) {
                out.add(pkg)
            }
        }
        return out
    }
}

object UnknownBrowserPolicy {
    const val ACTION_SERVICE_ID = "unsupported_browser"
    const val DEFAULT_REASON =
        "Navegador sem suporte. Use Chrome, Firefox, Edge, Brave ou o Navegador focado."

    fun shouldBlockUnknownBrowser(
        packageName: String?,
        antiCheatActive: Boolean,
        parentalModeActive: Boolean,
        allowedPackages: Set<String>,
        ownPackageName: String,
        detector: UnknownBrowserDetector
    ): Boolean {
        if (!antiCheatActive && !parentalModeActive) return false
        val realPkg = packageName?.trim()?.takeIf { it.isNotEmpty() } ?: return false
        val pkg = realPkg.lowercase()
        if (pkg == ownPackageName.trim().lowercase()) return false
        if (BrowserUrlExtractor.isBrowserPackage(pkg)) return false
        if (allowedPackages.any { it.trim().lowercase() == pkg }) return false
        return detector.isUnknownBrowser(realPkg)
    }
}
