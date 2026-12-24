package io.github.danielwu05.chronos

/**
 * Pure JVM-testable coordinator for FILTER-GUARD browser site overlays and
 * single-attempt-per-host navigation to `/blocked` (FG-8).
 *
 * Prevents retry loops on `navigateBrowserTo`, avoids hiding/recreating the
 * native overlay across repeated failed attempts, keeps the overlay visible
 * while the guarded host remains in foreground, and hides on host/app switch,
 * user dismiss, or successful navigation.
 */
class FilterGuardOverlayCoordinator(
    private val host: Host,
    private val dismissCooldownMs: Long = BlockOverlayManager.SITE_DISMISS_COOLDOWN_MS,
    private val nowMsProvider: () -> Long = { System.currentTimeMillis() }
) {
    interface Host {
        fun navigateBrowserTo(
            browserPkg: String,
            url: String,
            onResult: (Boolean) -> Unit
        )

        fun showSiteOverlay(
            browserPkg: String,
            siteHost: String,
            serviceId: String,
            displayName: String
        ): Boolean

        fun hideSiteOverlay()

        fun exitSiteOnDismiss(browserPkg: String)

        fun isSameSiteStillActive(browserPkg: String, siteHost: String): Boolean
    }

    var isOverlayShowing: Boolean = false
        private set

    var showingPackage: String? = null
        private set

    var showingSiteHost: String? = null
        private set

    var showingServiceId: String? = null
        private set

    private var attemptedPkg: String? = null
    private var attemptedHost: String? = null
    private var navInFlight: Boolean = false
    private var navFailed: Boolean = false
    private var navSucceeded: Boolean = false

    private var lastDismissedHost: String? = null
    private var lastDismissedAtMs: Long = 0L

    fun onGuardedBrowserSite(
        browserPkg: String,
        siteHost: String,
        serviceId: String,
        displayName: String,
        blockedUrl: String
    ) {
        val pkg = browserPkg.trim()
        val cleanHost = siteHost.trim().lowercase()
        val cleanService = serviceId.trim()
        if (pkg.isEmpty() || cleanHost.isEmpty()) return

        if (isDismissCooldownActive(cleanHost)) {
            return
        }

        if (isOverlayShowing && (showingPackage != pkg || showingSiteHost != cleanHost)) {
            hideInternal()
        }

        if (attemptedPkg == pkg && attemptedHost == cleanHost) {
            if (navInFlight || navSucceeded) {
                return
            }
            if (navFailed) {
                if (!isOverlayShowing && host.isSameSiteStillActive(pkg, cleanHost)) {
                    showInternal(pkg, cleanHost, cleanService, displayName)
                }
                return
            }
        }

        attemptedPkg = pkg
        attemptedHost = cleanHost
        navInFlight = true
        navFailed = false
        navSucceeded = false

        host.navigateBrowserTo(pkg, blockedUrl) { ok ->
            if (attemptedPkg != pkg || attemptedHost != cleanHost) {
                return@navigateBrowserTo
            }
            navInFlight = false
            if (ok) {
                navSucceeded = true
                navFailed = false
                if (isOverlayShowing) {
                    hideInternal()
                }
            } else {
                navFailed = true
                navSucceeded = false
                if (!isDismissCooldownActive(cleanHost) && host.isSameSiteStillActive(pkg, cleanHost)) {
                    if (!isOverlayShowing ||
                        showingPackage != pkg ||
                        showingSiteHost != cleanHost ||
                        showingServiceId != cleanService
                    ) {
                        showInternal(pkg, cleanHost, cleanService, displayName)
                    }
                }
            }
        }
    }

    fun onUnguardedBrowserSite(browserPkg: String, siteHost: String?) {
        val pkg = browserPkg.trim()
        val cleanHost = siteHost?.trim()?.lowercase()?.takeIf { it.isNotEmpty() }
        if (attemptedPkg != pkg || attemptedHost != cleanHost) {
            clearAttemptState()
        }
        if (isOverlayShowing && (showingPackage != pkg || showingSiteHost != cleanHost)) {
            hideInternal()
        }
    }

    fun onForegroundAppChanged(packageName: String?) {
        val pkg = packageName?.trim()?.takeIf { it.isNotEmpty() }
        if (attemptedPkg != null && attemptedPkg != pkg) {
            clearAttemptState()
        }
        if (isOverlayShowing && showingPackage != pkg) {
            hideInternal()
        }
    }

    fun onUserDismiss(): String? {
        val dismissedPkg = showingPackage ?: attemptedPkg
        val dismissedHost = showingSiteHost ?: attemptedHost
        recordDismissCooldown(dismissedHost)
        clearAttemptState()
        if (isOverlayShowing) {
            hideInternal()
        }
        if (!dismissedPkg.isNullOrEmpty()) {
            host.exitSiteOnDismiss(dismissedPkg)
        }
        return dismissedPkg
    }

    fun onOpenFocusedBrowser() {
        clearAttemptState()
        if (isOverlayShowing) {
            hideInternal()
        }
    }

    fun onDirectNavigateCompleted(succeeded: Boolean) {
        if (succeeded && isOverlayShowing) {
            hideInternal()
        }
    }

    fun shouldSuppressDuplicateFilterGuardNavigation(
        browserPkg: String,
        siteHost: String?,
        url: String
    ): Boolean {
        val pkg = browserPkg.trim()
        val cleanHost = siteHost?.trim()?.lowercase()?.takeIf { it.isNotEmpty() } ?: return false
        if (!isFilterGuardBlockedUrl(url)) return false
        return attemptedPkg == pkg && attemptedHost == cleanHost && navFailed
    }

    fun isDismissCooldownActive(siteHost: String?): Boolean {
        if (lastDismissedAtMs <= 0L) return false
        val elapsed = nowMsProvider() - lastDismissedAtMs
        if (elapsed < 0L || elapsed >= dismissCooldownMs) return false
        val cleanHost = siteHost?.trim()?.lowercase()?.takeIf { it.isNotEmpty() }
        val lastHost = lastDismissedHost
        return cleanHost == null || lastHost == null || cleanHost == lastHost
    }

    fun recordExternalDismiss(siteHost: String?) {
        recordDismissCooldown(siteHost ?: showingSiteHost ?: attemptedHost)
        clearAttemptState()
        clearShowingState()
    }

    fun clearDismissCooldown() {
        lastDismissedHost = null
        lastDismissedAtMs = 0L
    }

    fun syncExternalHide() {
        clearShowingState()
    }

    fun reset() {
        clearAttemptState()
        clearShowingState()
        lastDismissedHost = null
        lastDismissedAtMs = 0L
    }

    private fun showInternal(
        pkg: String,
        cleanHost: String,
        serviceId: String,
        displayName: String
    ) {
        val shown = host.showSiteOverlay(pkg, cleanHost, serviceId, displayName)
        if (shown) {
            isOverlayShowing = true
            showingPackage = pkg
            showingSiteHost = cleanHost
            showingServiceId = serviceId
        }
    }

    private fun hideInternal() {
        clearShowingState()
        host.hideSiteOverlay()
    }

    private fun clearShowingState() {
        isOverlayShowing = false
        showingPackage = null
        showingSiteHost = null
        showingServiceId = null
    }

    private fun clearAttemptState() {
        attemptedPkg = null
        attemptedHost = null
        navInFlight = false
        navFailed = false
        navSucceeded = false
    }

    private fun recordDismissCooldown(siteHost: String?) {
        val cleanHost = siteHost?.trim()?.lowercase()?.takeIf { it.isNotEmpty() }
        if (cleanHost != null) {
            lastDismissedHost = cleanHost
            lastDismissedAtMs = nowMsProvider()
        }
    }

    private fun isFilterGuardBlockedUrl(url: String): Boolean {
        val lower = url.lowercase()
        return lower.contains("/blocked") && lower.contains("entity=filter_guard")
    }
}
