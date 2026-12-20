package io.github.danielwu05.chronos

/**
 * Tracks one-shot requests to open a service in the Focused Browser.
 *
 * Ensures:
 * - Requests are consumed once and never replayed from a stale Recents/history Intent.
 * - Duplicate delivery of the same requestId (e.g. direct dispatch + onNewIntent) after
 *   consumption is ignored.
 * - Consecutive alerts for different services overwrite the pending target with the latest one.
 */
class FocusedBrowserLaunchQueue {
    private val lock = Any()
    private var pendingServiceId: String? = null
    private var lastHandledRequestId: Long? = null

    fun enqueueFromIntent(
        serviceId: String?,
        launchedFromHistory: Boolean,
        requestId: Long? = null
    ): String? {
        if (launchedFromHistory) return null
        val clean = serviceId?.trim()?.lowercase()?.takeIf { it.isNotEmpty() } ?: return null
        synchronized(lock) {
            if (requestId != null && lastHandledRequestId == requestId) {
                return null
            }
            if (requestId != null) {
                lastHandledRequestId = requestId
            }
            pendingServiceId = clean
            return clean
        }
    }

    fun consumePending(): String? {
        synchronized(lock) {
            val pending = pendingServiceId
            pendingServiceId = null
            return pending
        }
    }
}
