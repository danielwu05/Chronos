package io.github.danielwu05.chronos

/**
 * Android 12+ may refuse `startForeground` when the system restarts the service in background
 * (`ForegroundServiceStartNotAllowedException`). The service keeps running and tries again, with
 * growing delays, until Android allows it (e.g. the user opens Chronos).
 */
class ForegroundStartRetry(
    private val schedule: (delayMs: Long, block: () -> Unit) -> Unit,
    private val cancelScheduled: () -> Unit,
    private val attempt: () -> Unit
) {
    private var delayMs = FIRST_DELAY_MS

    /** True when the service is in foreground; false when refused and a new attempt is scheduled. */
    fun start(): Boolean {
        cancelScheduled()
        return try {
            attempt()
            delayMs = FIRST_DELAY_MS
            true
        } catch (_: RuntimeException) {
            schedule(delayMs) { start() }
            delayMs = (delayMs * 2).coerceAtMost(MAX_DELAY_MS)
            false
        }
    }

    fun cancel() = cancelScheduled()

    private companion object {
        const val FIRST_DELAY_MS = 5_000L
        const val MAX_DELAY_MS = 60_000L
    }
}
