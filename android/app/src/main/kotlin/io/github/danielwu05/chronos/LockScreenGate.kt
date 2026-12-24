package io.github.danielwu05.chronos

/**
 * Keeps the block/breath window away from the lock screen. Android draws accessibility overlays
 * (layer 30/31) above the keyguard (17-20), so they would cover the PIN and the emergency call.
 *
 * With the screen off or locked the window is only hidden: the block is still in force, so
 * unlocking shows it again without a new attempt, dismissal or cooldown.
 *
 * Broadcasts make it immediate; polling covers the ones Android does not send (no PIN, keyguard
 * that locks after the screen is already on).
 */
class LockScreenGate(
    private val isScreenInUse: () -> Boolean,
    private val setOverlayVisible: (Boolean) -> Unit,
    private val goHome: () -> Unit,
    private val onLocked: () -> Unit,
    private val onUnlocked: () -> Unit,
    private val schedule: (delayMs: Long, block: () -> Unit) -> Unit,
    private val cancelScheduled: () -> Unit
) {
    var screenInUse: Boolean = true
        private set

    private var overlayUp = false
    private var goHomePending = false
    private var polling = false

    fun check() {
        val now = isScreenInUse()
        if (now != screenInUse) {
            screenInUse = now
            if (overlayUp) setOverlayVisible(now)
            if (now) {
                val home = goHomePending && overlayUp
                goHomePending = false
                if (home) goHome()
                onUnlocked()
            } else {
                onLocked()
            }
        }
        updatePolling()
    }

    /** Going home under the keyguard could disturb an emergency call: wait for the unlock. */
    fun requestGoHome() {
        check()
        if (screenInUse) goHome() else goHomePending = true
    }

    fun onOverlayShown() {
        overlayUp = true
        check()
    }

    fun onOverlayHidden() {
        overlayUp = false
        goHomePending = false
        updatePolling()
    }

    fun stop() {
        overlayUp = false
        goHomePending = false
        polling = false
        cancelScheduled()
    }

    private fun updatePolling() {
        val needed = overlayUp || !screenInUse
        if (needed && !polling) {
            polling = true
            schedule(POLL_MS) {
                polling = false
                check()
            }
        } else if (!needed && polling) {
            polling = false
            cancelScheduled()
        }
    }

    private companion object {
        const val POLL_MS = 300L
    }
}
