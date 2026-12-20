package io.github.danielwu05.chronos

/**
 * Pure-Kotlin state machine governing Accessibility browser URL scanning,
 * trailing-edge throttling, editing-bar preservation, and transient no-bar grace.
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

    fun reset() {
        currentHost = null
        lastScanUptimeMs = -throttleMs
        noBarSinceUptimeMs = null
    }

    fun onNonBrowserForeground(): Decision {
        noBarSinceUptimeMs = null
        return setHost(null)
    }

    fun onBrowserWindowStateChanged(
        isTransientPopup: Boolean,
        nowUptimeMs: Long,
        outcome: BrowserUrlExtractor.ScanOutcome,
        preserveHostOnNoBar: Boolean = false
    ): Decision {
        lastScanUptimeMs = nowUptimeMs
        if (preserveHostOnNoBar &&
            currentHost != null &&
            outcome is BrowserUrlExtractor.ScanOutcome.NoAddressBarFound
        ) {
            noBarSinceUptimeMs = null
            return Decision.Unchanged
        }
        return applyOutcome(
            outcome = outcome,
            nowUptimeMs = nowUptimeMs,
            allowImmediateClearOnNoBar = !isTransientPopup
        )
    }

    fun onBrowserContentEvent(
        nowUptimeMs: Long,
        scan: () -> BrowserUrlExtractor.ScanOutcome
    ): Decision {
        val elapsed = nowUptimeMs - lastScanUptimeMs
        if (elapsed < throttleMs) {
            return Decision.ScheduleRescan((throttleMs - elapsed).coerceAtLeast(16L))
        }
        lastScanUptimeMs = nowUptimeMs
        return applyOutcome(
            outcome = scan(),
            nowUptimeMs = nowUptimeMs,
            allowImmediateClearOnNoBar = false
        )
    }

    fun onDeferredRescan(
        nowUptimeMs: Long,
        scan: () -> BrowserUrlExtractor.ScanOutcome
    ): Decision {
        lastScanUptimeMs = nowUptimeMs
        return applyOutcome(
            outcome = scan(),
            nowUptimeMs = nowUptimeMs,
            allowImmediateClearOnNoBar = false
        )
    }

    private fun applyOutcome(
        outcome: BrowserUrlExtractor.ScanOutcome,
        nowUptimeMs: Long,
        allowImmediateClearOnNoBar: Boolean
    ): Decision {
        return when (outcome) {
            is BrowserUrlExtractor.ScanOutcome.HostFound -> {
                noBarSinceUptimeMs = null
                setHost(outcome.host)
            }
            BrowserUrlExtractor.ScanOutcome.EditingInProgress -> {
                noBarSinceUptimeMs = null
                Decision.Unchanged
            }
            BrowserUrlExtractor.ScanOutcome.InternalOrEmpty,
            BrowserUrlExtractor.ScanOutcome.NonPageScreen -> {
                noBarSinceUptimeMs = null
                setHost(null)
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

    private fun setHost(next: String?): Decision {
        if (currentHost == next) return Decision.Unchanged
        currentHost = next
        return Decision.HostUpdated(next)
    }
}
