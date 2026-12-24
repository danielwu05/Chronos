package io.github.danielwu05.chronos

/**
 * Pure-Kotlin state machine governing Accessibility browser URL scanning,
 * trailing-edge throttling, editing-bar preservation, and transient no-bar grace.
 *
 * With the address bar hidden (full screen, scrolled page) the site is the last one read in that
 * browser window: only a new address, another app or another browser replaces it.
 */
class BrowserSiteTracker(
    private val throttleMs: Long = 160L,
    private val noBarClearGraceMs: Long = 600L
) {
    sealed class Decision {
        data class HostUpdated(val host: String?) : Decision()
        data class ScheduleRescan(val delayMs: Long) : Decision()
        data object Unchanged : Decision()
    }

    var currentHost: String? = null
        private set

    private var lastScanUptimeMs: Long = -throttleMs
    private var noBarSinceUptimeMs: Long? = null
    private var hiddenBarSinceUptimeMs: Long? = null
    private var currentBrowserPkg: String? = null

    /** Last address read in each browser window (window ids are never reused by Android). */
    private val hostByWindow = LinkedHashMap<Int, String>()

    fun reset() {
        currentHost = null
        lastScanUptimeMs = -throttleMs
        noBarSinceUptimeMs = null
        hiddenBarSinceUptimeMs = null
        currentBrowserPkg = null
        hostByWindow.clear()
    }

    fun onNonBrowserForeground(): Decision {
        noBarSinceUptimeMs = null
        hiddenBarSinceUptimeMs = null
        currentBrowserPkg = null
        return setHost(null)
    }

    fun onBrowserWindowStateChanged(
        isTransientPopup: Boolean,
        nowUptimeMs: Long,
        outcome: BrowserUrlExtractor.ScanOutcome,
        preserveHostOnNoBar: Boolean = false,
        browserPkg: String = "",
        windowId: Int = 0
    ): Decision {
        lastScanUptimeMs = nowUptimeMs
        if (preserveHostOnNoBar &&
            currentHost != null &&
            outcome is BrowserUrlExtractor.ScanOutcome.NoAddressBarFound
        ) {
            noBarSinceUptimeMs = null
            return Decision.Unchanged
        }
        val leftBrowser = switchBrowser(browserPkg)
        val decision = applyOutcome(
            outcome = outcome,
            nowUptimeMs = nowUptimeMs,
            windowId = windowId,
            allowImmediateClearOnNoBar = !isTransientPopup
        )
        // The new browser has no address yet: the old browser's site must still be dropped.
        return if (leftBrowser && currentHost == null) Decision.HostUpdated(null) else decision
    }

    fun onBrowserContentEvent(
        nowUptimeMs: Long,
        browserPkg: String = "",
        windowId: () -> Int = { 0 },
        scan: () -> BrowserUrlExtractor.ScanOutcome
    ): Decision {
        val elapsed = nowUptimeMs - lastScanUptimeMs
        if (elapsed < throttleMs) {
            return Decision.ScheduleRescan((throttleMs - elapsed).coerceAtLeast(16L))
        }
        lastScanUptimeMs = nowUptimeMs
        return applyScan(scan(), nowUptimeMs, browserPkg, windowId())
    }

    fun onDeferredRescan(
        nowUptimeMs: Long,
        browserPkg: String = "",
        windowId: () -> Int = { 0 },
        scan: () -> BrowserUrlExtractor.ScanOutcome
    ): Decision {
        lastScanUptimeMs = nowUptimeMs
        return applyScan(scan(), nowUptimeMs, browserPkg, windowId())
    }

    private fun applyScan(
        outcome: BrowserUrlExtractor.ScanOutcome,
        nowUptimeMs: Long,
        browserPkg: String,
        windowId: Int
    ): Decision {
        // Unreadable: e.g. a browser that is not the active window in split screen.
        if (outcome is BrowserUrlExtractor.ScanOutcome.Unreadable) return Decision.Unchanged
        val leftBrowser = switchBrowser(browserPkg)
        val decision = applyOutcome(outcome, nowUptimeMs, windowId, allowImmediateClearOnNoBar = false)
        return if (leftBrowser && currentHost == null) Decision.HostUpdated(null) else decision
    }

    /** True when a site of another browser was dropped. */
    private fun switchBrowser(browserPkg: String): Boolean {
        if (currentBrowserPkg == browserPkg) return false
        val dropped = currentBrowserPkg != null && currentHost != null
        currentBrowserPkg = browserPkg
        noBarSinceUptimeMs = null
        hiddenBarSinceUptimeMs = null
        if (dropped) currentHost = null
        return dropped
    }

    private fun applyOutcome(
        outcome: BrowserUrlExtractor.ScanOutcome,
        nowUptimeMs: Long,
        windowId: Int,
        allowImmediateClearOnNoBar: Boolean
    ): Decision {
        if (outcome !is BrowserUrlExtractor.ScanOutcome.PageWithoutAddressBar) {
            hiddenBarSinceUptimeMs = null
        }
        return when (outcome) {
            is BrowserUrlExtractor.ScanOutcome.HostFound -> {
                rememberHost(windowId, outcome.host)
                noBarSinceUptimeMs = null
                setHost(outcome.host)
            }
            BrowserUrlExtractor.ScanOutcome.EditingInProgress -> {
                noBarSinceUptimeMs = null
                Decision.Unchanged
            }
            BrowserUrlExtractor.ScanOutcome.InternalOrEmpty -> {
                hostByWindow.remove(windowId)
                noBarSinceUptimeMs = null
                setHost(null)
            }
            BrowserUrlExtractor.ScanOutcome.NonPageScreen -> {
                noBarSinceUptimeMs = null
                setHost(null)
            }
            BrowserUrlExtractor.ScanOutcome.Unreadable -> Decision.Unchanged
            BrowserUrlExtractor.ScanOutcome.PageWithoutAddressBar -> {
                noBarSinceUptimeMs = null
                val remembered = hostByWindow[windowId]
                if (currentHost != null || remembered == null) {
                    Decision.Unchanged
                } else {
                    // Back from a menu, dialog or another app. The grace lets the bar of a newly
                    // chosen tab show up first.
                    val startedAt = hiddenBarSinceUptimeMs ?: nowUptimeMs
                    hiddenBarSinceUptimeMs = startedAt
                    val remaining = noBarClearGraceMs - (nowUptimeMs - startedAt)
                    if (remaining <= 0L) {
                        hiddenBarSinceUptimeMs = null
                        setHost(remembered)
                    } else {
                        Decision.ScheduleRescan(remaining.coerceAtLeast(50L))
                    }
                }
            }
            BrowserUrlExtractor.ScanOutcome.NoAddressBarFound -> {
                if (currentHost == null) {
                    noBarSinceUptimeMs = null
                    Decision.Unchanged
                } else if (allowImmediateClearOnNoBar) {
                    noBarSinceUptimeMs = null
                    setHost(null)
                } else {
                    val startedAt = noBarSinceUptimeMs
                    if (startedAt == null) {
                        noBarSinceUptimeMs = nowUptimeMs
                        Decision.ScheduleRescan(noBarClearGraceMs)
                    } else if (nowUptimeMs - startedAt >= noBarClearGraceMs) {
                        noBarSinceUptimeMs = null
                        setHost(null)
                    } else {
                        Decision.ScheduleRescan((noBarClearGraceMs - (nowUptimeMs - startedAt)).coerceAtLeast(50L))
                    }
                }
            }
        }
    }

    /** Site of a browser window that is on screen without focus (split screen, floating). */
    fun hostForVisibleWindow(windowId: Int, outcome: BrowserUrlExtractor.ScanOutcome): String? {
        return when (outcome) {
            is BrowserUrlExtractor.ScanOutcome.HostFound -> {
                rememberHost(windowId, outcome.host)
                outcome.host
            }
            BrowserUrlExtractor.ScanOutcome.PageWithoutAddressBar -> hostByWindow[windowId]
            BrowserUrlExtractor.ScanOutcome.InternalOrEmpty -> {
                hostByWindow.remove(windowId)
                null
            }
            else -> null
        }
    }

    private fun rememberHost(windowId: Int, host: String) {
        if (windowId < 0) return
        hostByWindow.remove(windowId)
        hostByWindow[windowId] = host
        if (hostByWindow.size > MAX_REMEMBERED_WINDOWS) {
            hostByWindow.remove(hostByWindow.keys.first())
        }
    }

    private fun setHost(next: String?): Decision {
        if (currentHost == next) return Decision.Unchanged
        currentHost = next
        return Decision.HostUpdated(next)
    }

    private companion object {
        const val MAX_REMEMBERED_WINDOWS = 16
    }
}
