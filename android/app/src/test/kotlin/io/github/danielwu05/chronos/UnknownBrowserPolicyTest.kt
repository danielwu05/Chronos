package io.github.danielwu05.chronos

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class UnknownBrowserPolicyTest {

    private class FakePackageGateway : UnknownBrowserDetector.PackageGateway {
        var browsableHttpPackages: MutableSet<String> = mutableSetOf()
        var appBrowserCategoryPackages: MutableSet<String> = mutableSetOf()
        var versionCodes: MutableMap<String, Long> = mutableMapOf()
        var queryCount: Int = 0

        override fun queryBrowsableHttpViewPackages(): Set<String> {
            queryCount++
            return browsableHttpPackages.toSet()
        }

        override fun queryAppBrowserCategoryPackages(): Set<String> {
            return appBrowserCategoryPackages.toSet()
        }

        override fun getPackageVersionCode(packageName: String): Long? {
            return versionCodes[packageName]
        }
    }

    private fun newDetector(gateway: FakePackageGateway): UnknownBrowserDetector {
        return UnknownBrowserDetector(
            gateway = gateway,
            ownPackageName = "io.github.danielwu05.chronos"
        )
    }

    @Test
    fun `unknown package with CATEGORY_APP_BROWSER and ACTION_VIEW http blocks when anti-cheat is on`() {
        val gateway = FakePackageGateway().apply {
            browsableHttpPackages.add("com.example.unknownbrowser")
            appBrowserCategoryPackages.add("com.example.unknownbrowser")
            versionCodes["com.example.unknownbrowser"] = 10L
        }
        val detector = newDetector(gateway)

        val blocked = UnknownBrowserPolicy.shouldBlockUnknownBrowser(
            packageName = "com.example.unknownbrowser",
            antiCheatActive = true,
            parentalModeActive = false,
            allowedPackages = emptySet(),
            ownPackageName = "io.github.danielwu05.chronos",
            detector = detector
        )
        assertTrue(blocked)
    }

    @Test
    fun `unknown browser does not block when anti-cheat and parental mode are off`() {
        val gateway = FakePackageGateway().apply {
            browsableHttpPackages.add("com.example.unknownbrowser")
            appBrowserCategoryPackages.add("com.example.unknownbrowser")
            versionCodes["com.example.unknownbrowser"] = 10L
        }
        val detector = newDetector(gateway)

        val blocked = UnknownBrowserPolicy.shouldBlockUnknownBrowser(
            packageName = "com.example.unknownbrowser",
            antiCheatActive = false,
            parentalModeActive = false,
            allowedPackages = emptySet(),
            ownPackageName = "io.github.danielwu05.chronos",
            detector = detector
        )
        assertFalse(blocked)
    }

    @Test
    fun `unknown browser blocks when parental mode is active even if anti-cheat is off`() {
        val gateway = FakePackageGateway().apply {
            browsableHttpPackages.add("com.example.unknownbrowser")
            appBrowserCategoryPackages.add("com.example.unknownbrowser")
            versionCodes["com.example.unknownbrowser"] = 10L
        }
        val detector = newDetector(gateway)

        val blocked = UnknownBrowserPolicy.shouldBlockUnknownBrowser(
            packageName = "com.example.unknownbrowser",
            antiCheatActive = false,
            parentalModeActive = true,
            allowedPackages = emptySet(),
            ownPackageName = "io.github.danielwu05.chronos",
            detector = detector
        )
        assertTrue(blocked)
    }

    @Test
    fun `supported browser chrome is never blocked as unknown browser`() {
        val gateway = FakePackageGateway().apply {
            browsableHttpPackages.add("com.android.chrome")
            appBrowserCategoryPackages.add("com.android.chrome")
            versionCodes["com.android.chrome"] = 100L
        }
        val detector = newDetector(gateway)

        val blocked = UnknownBrowserPolicy.shouldBlockUnknownBrowser(
            packageName = "com.android.chrome",
            antiCheatActive = true,
            parentalModeActive = true,
            allowedPackages = emptySet(),
            ownPackageName = "io.github.danielwu05.chronos",
            detector = detector
        )
        assertFalse(blocked)
    }

    @Test
    fun `youtube opening only own domain without APP_BROWSER is not blocked`() {
        val gateway = FakePackageGateway().apply {
            // YouTube does not handle https://example.com and does not declare CATEGORY_APP_BROWSER
            versionCodes["com.google.android.youtube"] = 50L
        }
        val detector = newDetector(gateway)

        val blocked = UnknownBrowserPolicy.shouldBlockUnknownBrowser(
            packageName = "com.google.android.youtube",
            antiCheatActive = true,
            parentalModeActive = false,
            allowedPackages = emptySet(),
            ownPackageName = "io.github.danielwu05.chronos",
            detector = detector
        )
        assertFalse(blocked)
    }

    @Test
    fun `user allowlisted unknown browser wins and is not blocked`() {
        val gateway = FakePackageGateway().apply {
            browsableHttpPackages.add("com.duckduckgo.mobile.android")
            appBrowserCategoryPackages.add("com.duckduckgo.mobile.android")
            versionCodes["com.duckduckgo.mobile.android"] = 20L
        }
        val detector = newDetector(gateway)

        val blocked = UnknownBrowserPolicy.shouldBlockUnknownBrowser(
            packageName = "com.duckduckgo.mobile.android",
            antiCheatActive = true,
            parentalModeActive = false,
            allowedPackages = setOf("com.duckduckgo.mobile.android"),
            ownPackageName = "io.github.danielwu05.chronos",
            detector = detector
        )
        assertFalse(blocked)
    }

    @Test
    fun `own Chronos package and focused browser are never blocked`() {
        val gateway = FakePackageGateway().apply {
            browsableHttpPackages.add("io.github.danielwu05.chronos")
            appBrowserCategoryPackages.add("io.github.danielwu05.chronos")
            versionCodes["io.github.danielwu05.chronos"] = 1L
        }
        val detector = newDetector(gateway)

        val blocked = UnknownBrowserPolicy.shouldBlockUnknownBrowser(
            packageName = "io.github.danielwu05.chronos",
            antiCheatActive = true,
            parentalModeActive = true,
            allowedPackages = emptySet(),
            ownPackageName = "io.github.danielwu05.chronos",
            detector = detector
        )
        assertFalse(blocked)
    }

    @Test
    fun `uninstalled package invalidates stale cache and updated package re-evaluates`() {
        val pkg = "com.example.tempbrowser"
        val gateway = FakePackageGateway().apply {
            browsableHttpPackages.add(pkg)
            appBrowserCategoryPackages.add(pkg)
            versionCodes[pkg] = 1L
        }
        val detector = newDetector(gateway)

        // First call populates cache
        assertTrue(detector.isUnknownBrowser(pkg))
        assertEquals(1, gateway.queryCount)

        // Second call hits cache without re-querying
        assertTrue(detector.isUnknownBrowser(pkg))
        assertEquals(1, gateway.queryCount)

        // Uninstall package -> cache must be invalidated and return false
        gateway.versionCodes.remove(pkg)
        gateway.browsableHttpPackages.remove(pkg)
        gateway.appBrowserCategoryPackages.remove(pkg)
        assertFalse(detector.isUnknownBrowser(pkg))

        // Reinstall with new version without APP_BROWSER -> re-evaluated as false
        gateway.versionCodes[pkg] = 2L
        assertFalse(detector.isUnknownBrowser(pkg))
        assertEquals(2, gateway.queryCount)
    }

    @Test
    fun `regular app with internal WebView is not blocked`() {
        val gateway = FakePackageGateway().apply {
            // Regular app might not handle generic https://example.com or lacks CATEGORY_APP_BROWSER
            browsableHttpPackages.add("com.example.newswebview")
            versionCodes["com.example.newswebview"] = 5L
        }
        val detector = newDetector(gateway)

        val blocked = UnknownBrowserPolicy.shouldBlockUnknownBrowser(
            packageName = "com.example.newswebview",
            antiCheatActive = true,
            parentalModeActive = false,
            allowedPackages = emptySet(),
            ownPackageName = "io.github.danielwu05.chronos",
            detector = detector
        )
        assertFalse(blocked)
    }

    @Test
    fun `fixed unsupported browser list blocks even without dynamic APP_BROWSER intent`() {
        val gateway = FakePackageGateway().apply {
            versionCodes["com.kiwibrowser.browser"] = 33L
        }
        val detector = newDetector(gateway)

        val blocked = UnknownBrowserPolicy.shouldBlockUnknownBrowser(
            packageName = "com.kiwibrowser.browser",
            antiCheatActive = true,
            parentalModeActive = false,
            allowedPackages = emptySet(),
            ownPackageName = "io.github.danielwu05.chronos",
            detector = detector
        )
        assertTrue(blocked)
    }

    @Test
    fun `known browsers without CATEGORY_APP_BROWSER are detected via fixed list`() {
        val packagesWithoutAppBrowserCategory = listOf(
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
        val gateway = FakePackageGateway().apply {
            for (pkg in packagesWithoutAppBrowserCategory) {
                browsableHttpPackages.add(pkg)
                // Intentionally NOT in appBrowserCategoryPackages
                versionCodes[pkg] = 1L
            }
        }
        val detector = newDetector(gateway)

        for (pkg in packagesWithoutAppBrowserCategory) {
            assertTrue("Expected $pkg to be detected as unknown browser", detector.isUnknownBrowser(pkg))
        }
    }

    @Test
    fun `fixed unsupported browser list has empty intersection with supported KNOWN_BROWSER_PACKAGES`() {
        val overlap = UnknownBrowserDetector.UNSUPPORTED_KNOWN_BROWSER_PACKAGES
            .intersect(BrowserUrlExtractor.KNOWN_BROWSER_PACKAGES)
        assertEquals(emptySet<String>(), overlap)
    }

    @Test
    fun `fixed list edge cases normalize casing and whitespace, respect uninstalled, version change, and own package`() {
        val pkg = "com.stoutner.privacybrowser.standard"
        val gateway = FakePackageGateway().apply {
            versionCodes[pkg] = 10L
            versionCodes["io.github.danielwu05.chronos"] = 1L
        }
        val detector = newDetector(gateway)

        // Uppercase + surrounding spaces -> normalized and detected
        assertTrue(detector.isUnknownBrowser("  COM.STOUTNER.PRIVACYBROWSER.STANDARD  "))

        // Own Chronos package -> never detected as unknown browser
        assertFalse(detector.isUnknownBrowser("io.github.danielwu05.chronos"))

        // Uninstalled package (versionCode == null) -> false and invalidates cache
        gateway.versionCodes.remove(pkg)
        assertFalse(detector.isUnknownBrowser(pkg))

        // Reinstalled with a new version -> re-evaluates to true
        gateway.versionCodes[pkg] = 11L
        assertTrue(detector.isUnknownBrowser(pkg))
    }

    @Test
    fun `regular link handler with viewHttp but outside fixed list and without APP_BROWSER is not blocked`() {
        val pkg = "com.example.linkhandler"
        val gateway = FakePackageGateway().apply {
            browsableHttpPackages.add(pkg)
            // Not in appBrowserCategoryPackages and not in UNSUPPORTED_KNOWN_BROWSER_PACKAGES
            versionCodes[pkg] = 4L
        }
        val detector = newDetector(gateway)

        assertFalse(detector.isUnknownBrowser(pkg))
        assertFalse(
            UnknownBrowserPolicy.shouldBlockUnknownBrowser(
                packageName = pkg,
                antiCheatActive = true,
                parentalModeActive = true,
                allowedPackages = emptySet(),
                ownPackageName = "io.github.danielwu05.chronos",
                detector = detector
            )
        )
    }

    /** O PackageManager diferencia maiúsculas: o UC Browser real é `com.UCMobile.intl`. */
    @Test
    fun `browser whose real package has uppercase letters is blocked`() {
        val gateway = FakePackageGateway().apply {
            versionCodes["com.UCMobile.intl"] = 5L
            versionCodes["com.Example.Browser"] = 5L
            // O gateway real devolve os nomes em minúsculas.
            browsableHttpPackages.add("com.example.browser")
            appBrowserCategoryPackages.add("com.example.browser")
        }
        val detector = newDetector(gateway)
        for (pkg in listOf("com.UCMobile.intl", "com.Example.Browser")) {
            assertTrue(
                pkg,
                UnknownBrowserPolicy.shouldBlockUnknownBrowser(
                    packageName = pkg,
                    antiCheatActive = true,
                    parentalModeActive = false,
                    allowedPackages = emptySet(),
                    ownPackageName = "io.github.danielwu05.chronos",
                    detector = detector
                )
            )
        }
        // Liberado pelo usuário: segue liberado, sem depender de maiúsculas.
        assertFalse(
            UnknownBrowserPolicy.shouldBlockUnknownBrowser(
                packageName = "com.UCMobile.intl",
                antiCheatActive = true,
                parentalModeActive = false,
                allowedPackages = setOf("com.ucmobile.intl"),
                ownPackageName = "io.github.danielwu05.chronos",
                detector = detector
            )
        )
    }
}
