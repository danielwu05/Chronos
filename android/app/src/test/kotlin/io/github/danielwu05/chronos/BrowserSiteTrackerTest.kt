package io.github.danielwu05.chronos

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class BrowserSiteTrackerTest {

    @Test
    fun trailingThrottleSchedulesDeferredRescanInsteadOfDroppingFinalUrl() {
        val tracker = BrowserSiteTracker(throttleMs = 160L, noBarClearGraceMs = 600L)

        // Event 1 at t=1000 sees previous tab/page host.
        val d1 = tracker.onBrowserContentEvent(1000L) {
            BrowserUrlExtractor.ScanOutcome.HostFound("google.com")
        }
        assertEquals(BrowserSiteTracker.Decision.HostUpdated("google.com"), d1)
        assertEquals("google.com", tracker.currentHost)

        // Event 2 at t=1040 (inside 160ms throttle) must schedule a deferred rescan, not drop.
        val d2 = tracker.onBrowserContentEvent(1040L) {
            BrowserUrlExtractor.ScanOutcome.HostFound("youtube.com")
        }
        assertTrue(d2 is BrowserSiteTracker.Decision.ScheduleRescan)
        assertEquals(120L, (d2 as BrowserSiteTracker.Decision.ScheduleRescan).delayMs)

        // Deferred rescan runs at t=1160 and captures the new host.
        val d3 = tracker.onDeferredRescan(1160L) {
            BrowserUrlExtractor.ScanOutcome.HostFound("youtube.com")
        }
        assertEquals(BrowserSiteTracker.Decision.HostUpdated("youtube.com"), d3)
        assertEquals("youtube.com", tracker.currentHost)
    }

    @Test
    fun editingAddressBarPreservesHostUntilNavigationCommits() {
        val tracker = BrowserSiteTracker(throttleMs = 160L, noBarClearGraceMs = 600L)

        assertEquals(
            BrowserSiteTracker.Decision.HostUpdated("youtube.com"),
            tracker.onBrowserWindowStateChanged(
                isTransientPopup = false,
                nowUptimeMs = 1000L,
                outcome = BrowserUrlExtractor.ScanOutcome.HostFound("youtube.com")
            )
        )

        // Transient popup while bar is focused must not clear host.
        assertEquals(
            BrowserSiteTracker.Decision.Unchanged,
            tracker.onBrowserWindowStateChanged(
                isTransientPopup = true,
                nowUptimeMs = 1200L,
                outcome = BrowserUrlExtractor.ScanOutcome.EditingInProgress
            )
        )
        assertEquals("youtube.com", tracker.currentHost)

        // User edits URL bar -> stays on youtube.com while typing partial text.
        assertEquals(
            BrowserSiteTracker.Decision.Unchanged,
            tracker.onBrowserContentEvent(1400L) {
                BrowserUrlExtractor.ScanOutcome.EditingInProgress
            }
        )
        assertEquals("youtube.com", tracker.currentHost)

        // User presses Enter and bar unfocuses with reddit.com -> updates immediately.
        assertEquals(
            BrowserSiteTracker.Decision.HostUpdated("reddit.com"),
            tracker.onBrowserContentEvent(1700L) {
                BrowserUrlExtractor.ScanOutcome.HostFound("reddit.com")
            }
        )
        assertEquals("reddit.com", tracker.currentHost)
    }

    @Test
    fun tabSwitchAndLinkOpenedPagesUpdateHostAndRespectNoBarGrace() {
        val tracker = BrowserSiteTracker(throttleMs = 160L, noBarClearGraceMs = 600L)

        // Link opened from external app -> Custom Tab opens without toolbar ready yet.
        assertEquals(
            BrowserSiteTracker.Decision.Unchanged,
            tracker.onBrowserWindowStateChanged(
                isTransientPopup = false,
                nowUptimeMs = 500L,
                outcome = BrowserUrlExtractor.ScanOutcome.NoAddressBarFound
            )
        )
        assertNull(tracker.currentHost)

        // Content event arrives 60ms later -> deferred rescan reads instagram.com.
        val scheduled = tracker.onBrowserContentEvent(560L) {
            BrowserUrlExtractor.ScanOutcome.HostFound("instagram.com")
        }
        assertTrue(scheduled is BrowserSiteTracker.Decision.ScheduleRescan)

        assertEquals(
            BrowserSiteTracker.Decision.HostUpdated("instagram.com"),
            tracker.onDeferredRescan(660L) {
                BrowserUrlExtractor.ScanOutcome.HostFound("instagram.com")
            }
        )

        // User opens tab switcher (NoAddressBarFound): does not flicker immediately during brief transition.
        val graceScheduled = tracker.onBrowserContentEvent(1000L) {
            BrowserUrlExtractor.ScanOutcome.NoAddressBarFound
        }
        assertTrue(graceScheduled is BrowserSiteTracker.Decision.ScheduleRescan)
        assertEquals("instagram.com", tracker.currentHost)

        // If user stays in tab switcher past 600ms grace, host clears to null.
        val cleared = tracker.onDeferredRescan(1650L) {
            BrowserUrlExtractor.ScanOutcome.NoAddressBarFound
        }
        assertEquals(BrowserSiteTracker.Decision.HostUpdated(null), cleared)
        assertNull(tracker.currentHost)

        // Switching to another tab updates immediately to the new site.
        assertEquals(
            BrowserSiteTracker.Decision.HostUpdated("x.com"),
            tracker.onBrowserContentEvent(1900L) {
                BrowserUrlExtractor.ScanOutcome.HostFound("x.com")
            }
        )

        // A-TABS: entering tab switcher / history / bookmarks / menu clears host immediately (no grace).
        assertEquals(
            BrowserSiteTracker.Decision.HostUpdated(null),
            tracker.onBrowserContentEvent(2100L) {
                BrowserUrlExtractor.ScanOutcome.NonPageScreen
            }
        )
        assertNull(tracker.currentHost)
    }

    @Test
    fun preserveHostOnNoBarPreventsClearingGuardedSiteWhileOverlayIsShowing() {
        val tracker = BrowserSiteTracker(throttleMs = 160L, noBarClearGraceMs = 600L)

        assertEquals(
            BrowserSiteTracker.Decision.HostUpdated("m.youtube.com"),
            tracker.onBrowserWindowStateChanged(
                isTransientPopup = false,
                nowUptimeMs = 1000L,
                outcome = BrowserUrlExtractor.ScanOutcome.HostFound("m.youtube.com")
            )
        )

        // While site overlay is showing, NoAddressBarFound from window state must keep m.youtube.com
        assertEquals(
            BrowserSiteTracker.Decision.Unchanged,
            tracker.onBrowserWindowStateChanged(
                isTransientPopup = false,
                nowUptimeMs = 16_000L,
                outcome = BrowserUrlExtractor.ScanOutcome.NoAddressBarFound,
                preserveHostOnNoBar = true
            )
        )
        assertEquals("m.youtube.com", tracker.currentHost)

        // Navigating to /blocked (InternalOrEmpty) still clears host
        assertEquals(
            BrowserSiteTracker.Decision.HostUpdated(null),
            tracker.onBrowserWindowStateChanged(
                isTransientPopup = false,
                nowUptimeMs = 17_000L,
                outcome = BrowserUrlExtractor.ScanOutcome.InternalOrEmpty,
                preserveHostOnNoBar = true
            )
        )
        assertNull(tracker.currentHost)
    }
}
