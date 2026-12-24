package io.github.danielwu05.chronos

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class FilterGuardOverlayCoordinatorTest {

    private class FakeOverlayHost : FilterGuardOverlayCoordinator.Host {
        var currentPackage: String? = "org.mozilla.firefox"
        var currentSiteHost: String? = "m.youtube.com"
        var nextNavigationResults: ArrayDeque<Boolean> = ArrayDeque()
        var pendingNavigationCallbacks: MutableList<(Boolean) -> Unit> = mutableListOf()
        var deferNavigationResult: Boolean = false

        var navAttempts: Int = 0
            private set
        var showCount: Int = 0
            private set
        var hideCount: Int = 0
            private set
        var exitSiteCount: Int = 0
            private set
        val navigatedUrls = mutableListOf<String>()
        val exitedPackages = mutableListOf<String>()
        var overlayAttached: Boolean = false
            private set

        override fun navigateBrowserTo(
            browserPkg: String,
            url: String,
            onResult: (Boolean) -> Unit
        ) {
            navAttempts++
            navigatedUrls.add("$browserPkg|$url")
            if (deferNavigationResult) {
                pendingNavigationCallbacks.add(onResult)
                return
            }
            val result = if (nextNavigationResults.isEmpty()) false else nextNavigationResults.removeFirst()
            onResult(result)
        }

        override fun showSiteOverlay(
            browserPkg: String,
            siteHost: String,
            serviceId: String,
            displayName: String
        ): Boolean {
            showCount++
            overlayAttached = true
            return true
        }

        override fun hideSiteOverlay() {
            hideCount++
            overlayAttached = false
        }

        override fun exitSiteOnDismiss(browserPkg: String) {
            exitSiteCount++
            exitedPackages.add(browserPkg)
        }

        override fun isSameSiteStillActive(browserPkg: String, siteHost: String): Boolean {
            return currentPackage == browserPkg && currentSiteHost == siteHost
        }

        fun flushPendingNavigation(result: Boolean) {
            val callbacks = pendingNavigationCallbacks.toList()
            pendingNavigationCallbacks.clear()
            for (cb in callbacks) {
                cb(result)
            }
        }
    }

    @Test
    fun failedNavigationShowsOverlayOnceAndKeepsItVisible() {
        var nowMs = 1_000L
        val host = FakeOverlayHost().apply {
            nextNavigationResults.add(false)
        }
        val coordinator = FilterGuardOverlayCoordinator(
            host = host,
            nowMsProvider = { nowMs }
        )

        coordinator.onGuardedBrowserSite(
            browserPkg = "org.mozilla.firefox",
            siteHost = "m.youtube.com",
            serviceId = "youtube",
            displayName = "YouTube",
            blockedUrl = "http://127.0.0.1:5545/blocked?entity=filter_guard&site=m.youtube.com"
        )

        assertEquals(1, host.navAttempts)
        assertEquals(1, host.showCount)
        assertEquals(0, host.hideCount)
        assertTrue(coordinator.isOverlayShowing)
        assertTrue(host.overlayAttached)
        assertEquals("m.youtube.com", coordinator.showingSiteHost)
    }

    @Test
    fun tenConsecutiveRechecksAfterFailureDoNotRetryNavOrHideOrRecreateOverlay() {
        var nowMs = 1_000L
        val host = FakeOverlayHost().apply {
            repeat(15) { nextNavigationResults.add(false) }
        }
        val coordinator = FilterGuardOverlayCoordinator(
            host = host,
            nowMsProvider = { nowMs }
        )

        val blockedUrl = "http://127.0.0.1:5545/blocked?entity=filter_guard&site=m.youtube.com"
        coordinator.onGuardedBrowserSite(
            browserPkg = "org.mozilla.firefox",
            siteHost = "m.youtube.com",
            serviceId = "youtube",
            displayName = "YouTube",
            blockedUrl = blockedUrl
        )

        repeat(10) {
            nowMs += 1_000L
            coordinator.onGuardedBrowserSite(
                browserPkg = "org.mozilla.firefox",
                siteHost = "m.youtube.com",
                serviceId = "youtube",
                displayName = "YouTube",
                blockedUrl = blockedUrl
            )
        }

        assertEquals("Must attempt navigateBrowserTo at most 1x per host change", 1, host.navAttempts)
        assertEquals("Overlay must be shown exactly once without recreation", 1, host.showCount)
        assertEquals("Overlay must never be hidden/flickered on repeated checks", 0, host.hideCount)
        assertTrue(coordinator.isOverlayShowing)
        assertTrue(host.overlayAttached)
    }

    @Test
    fun overlayRemainsVisibleAfter15SecondsWhileGuardedHostStaysInForeground() {
        var nowMs = 1_000L
        val host = FakeOverlayHost().apply {
            nextNavigationResults.add(false)
        }
        val coordinator = FilterGuardOverlayCoordinator(
            host = host,
            nowMsProvider = { nowMs }
        )
        val blockedUrl = "http://127.0.0.1:5545/blocked?entity=filter_guard&site=m.youtube.com"

        coordinator.onGuardedBrowserSite(
            browserPkg = "org.mozilla.firefox",
            siteHost = "m.youtube.com",
            serviceId = "youtube",
            displayName = "YouTube",
            blockedUrl = blockedUrl
        )

        // Simulate 20 seconds passing with ticks / rechecks every 1s
        repeat(20) {
            nowMs += 1_000L
            coordinator.onGuardedBrowserSite(
                browserPkg = "org.mozilla.firefox",
                siteHost = "m.youtube.com",
                serviceId = "youtube",
                displayName = "YouTube",
                blockedUrl = blockedUrl
            )
        }

        assertTrue(nowMs >= 21_000L)
        assertTrue("Overlay must still be visible after >15s on guarded host", coordinator.isOverlayShowing)
        assertTrue(host.overlayAttached)
        assertEquals(1, host.navAttempts)
        assertEquals(1, host.showCount)
        assertEquals(0, host.hideCount)
    }

    @Test
    fun switchingHostOrAppHidesOverlayAndResetsAttemptState() {
        var nowMs = 1_000L
        val host = FakeOverlayHost().apply {
            nextNavigationResults.add(false)
            nextNavigationResults.add(false)
            nextNavigationResults.add(false)
        }
        val coordinator = FilterGuardOverlayCoordinator(
            host = host,
            nowMsProvider = { nowMs }
        )
        val ytUrl = "http://127.0.0.1:5545/blocked?entity=filter_guard&site=m.youtube.com"

        coordinator.onGuardedBrowserSite(
            browserPkg = "org.mozilla.firefox",
            siteHost = "m.youtube.com",
            serviceId = "youtube",
            displayName = "YouTube",
            blockedUrl = ytUrl
        )
        assertTrue(coordinator.isOverlayShowing)
        assertEquals(0, host.hideCount)

        // Switch to an allowed host -> hides overlay
        host.currentSiteHost = "wikipedia.org"
        coordinator.onUnguardedBrowserSite("org.mozilla.firefox", "wikipedia.org")
        assertFalse(coordinator.isOverlayShowing)
        assertFalse(host.overlayAttached)
        assertEquals(1, host.hideCount)

        // Return to m.youtube.com -> 1 fresh navigation attempt -> fails -> shows overlay again
        host.currentSiteHost = "m.youtube.com"
        coordinator.onGuardedBrowserSite(
            browserPkg = "org.mozilla.firefox",
            siteHost = "m.youtube.com",
            serviceId = "youtube",
            displayName = "YouTube",
            blockedUrl = ytUrl
        )
        assertEquals(2, host.navAttempts)
        assertEquals(2, host.showCount)
        assertTrue(coordinator.isOverlayShowing)

        // Switch to another app -> hides overlay
        host.currentPackage = "com.whatsapp"
        host.currentSiteHost = null
        coordinator.onForegroundAppChanged("com.whatsapp")
        assertFalse(coordinator.isOverlayShowing)
        assertFalse(host.overlayAttached)
        assertEquals(2, host.hideCount)

        // Return to Firefox on m.youtube.com -> 1 fresh attempt
        host.currentPackage = "org.mozilla.firefox"
        host.currentSiteHost = "m.youtube.com"
        coordinator.onGuardedBrowserSite(
            browserPkg = "org.mozilla.firefox",
            siteHost = "m.youtube.com",
            serviceId = "youtube",
            displayName = "YouTube",
            blockedUrl = ytUrl
        )
        assertEquals(3, host.navAttempts)
        assertEquals(3, host.showCount)
    }

    @Test
    fun userDismissHidesOverlayExitsSiteAndRespectsCooldown() {
        var nowMs = 1_000L
        val host = FakeOverlayHost().apply {
            nextNavigationResults.add(false)
            nextNavigationResults.add(false)
        }
        val coordinator = FilterGuardOverlayCoordinator(
            host = host,
            nowMsProvider = { nowMs }
        )
        val ytUrl = "http://127.0.0.1:5545/blocked?entity=filter_guard&site=m.youtube.com"

        coordinator.onGuardedBrowserSite(
            browserPkg = "org.mozilla.firefox",
            siteHost = "m.youtube.com",
            serviceId = "youtube",
            displayName = "YouTube",
            blockedUrl = ytUrl
        )
        assertTrue(coordinator.isOverlayShowing)

        nowMs += 500L
        val dismissedPkg = coordinator.onUserDismiss()
        assertEquals("org.mozilla.firefox", dismissedPkg)
        assertFalse(coordinator.isOverlayShowing)
        assertFalse(host.overlayAttached)
        assertEquals(1, host.hideCount)
        assertEquals(1, host.exitSiteCount)
        assertEquals(listOf("org.mozilla.firefox"), host.exitedPackages)

        // During 5s cooldown, site events must not immediately re-navigate or re-show
        nowMs += 1_000L
        coordinator.onGuardedBrowserSite(
            browserPkg = "org.mozilla.firefox",
            siteHost = "m.youtube.com",
            serviceId = "youtube",
            displayName = "YouTube",
            blockedUrl = ytUrl
        )
        assertEquals(1, host.navAttempts)
        assertEquals(1, host.showCount)
        assertFalse(coordinator.isOverlayShowing)

        // After cooldown expires, revisiting m.youtube.com attempts once again
        nowMs += 5_000L
        coordinator.onGuardedBrowserSite(
            browserPkg = "org.mozilla.firefox",
            siteHost = "m.youtube.com",
            serviceId = "youtube",
            displayName = "YouTube",
            blockedUrl = ytUrl
        )
        assertEquals(2, host.navAttempts)
        assertEquals(2, host.showCount)
        assertTrue(coordinator.isOverlayShowing)
    }

    @Test
    fun successfulNavigationHidesExistingOverlayRegressionAndCoalescesInFlight() {
        var nowMs = 1_000L
        val host = FakeOverlayHost().apply {
            nextNavigationResults.add(false)
            nextNavigationResults.add(true)
        }
        val coordinator = FilterGuardOverlayCoordinator(
            host = host,
            nowMsProvider = { nowMs }
        )

        // 1. First host fails -> overlay showing
        coordinator.onGuardedBrowserSite(
            browserPkg = "org.mozilla.firefox",
            siteHost = "m.youtube.com",
            serviceId = "youtube",
            displayName = "YouTube",
            blockedUrl = "http://127.0.0.1:5545/blocked?entity=filter_guard&site=m.youtube.com"
        )
        assertTrue(coordinator.isOverlayShowing)
        assertEquals(1, host.showCount)
        assertEquals(0, host.hideCount)

        // 2. Failed direct navigation must NOT hide an active overlay
        coordinator.onDirectNavigateCompleted(succeeded = false)
        assertTrue(coordinator.isOverlayShowing)
        assertTrue(host.overlayAttached)
        assertEquals(0, host.hideCount)

        // 3. Successful direct navigation hides the existing site overlay
        coordinator.onDirectNavigateCompleted(succeeded = true)
        assertFalse(coordinator.isOverlayShowing)
        assertFalse(host.overlayAttached)
        assertEquals(1, host.hideCount)

        // 4. Navigation that succeeds on a guarded host keeps overlay hidden
        host.currentSiteHost = "instagram.com"
        coordinator.onGuardedBrowserSite(
            browserPkg = "org.mozilla.firefox",
            siteHost = "instagram.com",
            serviceId = "instagram",
            displayName = "Instagram",
            blockedUrl = "http://127.0.0.1:5545/blocked?entity=filter_guard&site=instagram.com"
        )
        assertFalse(coordinator.isOverlayShowing)
        assertNull(coordinator.showingSiteHost)
        assertEquals(1, host.showCount)
    }

    @Test
    fun shouldSuppressDuplicateFilterGuardNavigationOnlyAfterFailureForSameHost() {
        var nowMs = 1_000L
        val host = FakeOverlayHost().apply {
            nextNavigationResults.add(false)
        }
        val coordinator = FilterGuardOverlayCoordinator(
            host = host,
            nowMsProvider = { nowMs }
        )
        val ytUrl = "http://127.0.0.1:5545/blocked?entity=filter_guard&site=m.youtube.com"

        assertFalse(coordinator.shouldSuppressDuplicateFilterGuardNavigation("org.mozilla.firefox", "m.youtube.com", ytUrl))

        coordinator.onGuardedBrowserSite(
            browserPkg = "org.mozilla.firefox",
            siteHost = "m.youtube.com",
            serviceId = "youtube",
            displayName = "YouTube",
            blockedUrl = ytUrl
        )

        assertTrue(
            coordinator.shouldSuppressDuplicateFilterGuardNavigation(
                browserPkg = "org.mozilla.firefox",
                siteHost = "m.youtube.com",
                url = "http://127.0.0.1:5545/blocked?entity=filter_guard&reason=filter_unsupported&site=m.youtube.com"
            )
        )
        assertFalse(
            "Different host must not be suppressed",
            coordinator.shouldSuppressDuplicateFilterGuardNavigation(
                browserPkg = "org.mozilla.firefox",
                siteHost = "example.com",
                url = "http://127.0.0.1:5545/blocked?entity=rule_1&site=example.com"
            )
        )
    }

    @Test
    fun unlockClearsTheDismissCooldownSoTheSiteIsBlockedAgainAtOnce() {
        val nowMs = 1_000L
        val host = FakeOverlayHost()
        val coordinator = FilterGuardOverlayCoordinator(host = host, nowMsProvider = { nowMs })
        fun visit() = coordinator.onGuardedBrowserSite(
            browserPkg = "org.mozilla.firefox",
            siteHost = "m.youtube.com",
            serviceId = "youtube",
            displayName = "YouTube",
            blockedUrl = "http://127.0.0.1:5545/blocked?entity=filter_guard&site=m.youtube.com"
        )
        visit()
        coordinator.onUserDismiss()
        visit()
        assertEquals(1, host.showCount)
        coordinator.clearDismissCooldown()
        visit()
        assertEquals(2, host.showCount)
    }
}
