package io.github.danielwu05.chronos

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.AccessibilityServiceInfo
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.Settings
import android.util.Log
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityManager
import android.view.accessibility.AccessibilityNodeInfo
import android.view.accessibility.AccessibilityWindowInfo
import android.view.inputmethod.InputMethodManager
import java.util.concurrent.CopyOnWriteArraySet

class ChronosAccessibilityService : AccessibilityService() {

    private val siteTracker = BrowserSiteTracker(
        throttleMs = BROWSER_SCAN_THROTTLE_MS,
        noBarClearGraceMs = NO_BAR_CLEAR_GRACE_MS
    )
    private var pendingBrowserScanRunnable: Runnable? = null
    private var lastProtectedScanUptimeMs: Long = 0L
    private var lastTamperKind: String? = null
    private var lastTamperReportUptimeMs: Long = 0L

    private val unknownBrowserDetector by lazy {
        UnknownBrowserDetector(
            gateway = AndroidBrowserPackageGateway(this),
            ownPackageName = packageName
        )
    }

    private var packageChangeReceiver: BroadcastReceiver? = null
    private var screenLockReceiver: BroadcastReceiver? = null

    private val filterGuardCoordinator by lazy {
        FilterGuardOverlayCoordinator(
            host = object : FilterGuardOverlayCoordinator.Host {
                override fun navigateBrowserTo(
                    browserPkg: String,
                    url: String,
                    onResult: (Boolean) -> Unit
                ) {
                    BlockOverlayManager.navigateBrowserTo(
                        service = this@ChronosAccessibilityService,
                        browserPkg = browserPkg,
                        url = url,
                        onResult = onResult
                    )
                }

                override fun showSiteOverlay(
                    browserPkg: String,
                    siteHost: String,
                    serviceId: String,
                    displayName: String
                ): Boolean {
                    Log.d(TAG, "filterGuardBrowserFallback pkg=$browserPkg host=$siteHost")
                    return BlockOverlayManager.show(
                        service = this@ChronosAccessibilityService,
                        groupName = displayName,
                        reason = AndroidProtectionStateStore.formatFilterGuardReason(
                            this@ChronosAccessibilityService,
                            displayName
                        ),
                        timeUntilUnlock = "",
                        badgeText = AndroidProtectionStateStore.getFilterGuardBadge(
                            this@ChronosAccessibilityService
                        ),
                        buttonText = AndroidProtectionStateStore.getFilterGuardOpenButton(
                            this@ChronosAccessibilityService
                        ),
                        packageName = browserPkg,
                        goHome = false,
                        isSite = true,
                        actionServiceId = serviceId,
                        dismissButtonText = AndroidProtectionStateStore.getFilterGuardDismissButton(
                            this@ChronosAccessibilityService
                        )
                    )
                }

                override fun hideSiteOverlay() {
                    if (BlockOverlayManager.isShowing &&
                        BlockOverlayManager.isCurrentSite &&
                        BlockOverlayManager.currentActionServiceId != null
                    ) {
                        BlockOverlayManager.hide()
                    }
                }

                override fun exitSiteOnDismiss(browserPkg: String) {
                    BlockOverlayManager.exitBrowserSite(this@ChronosAccessibilityService, browserPkg)
                }

                override fun isSameSiteStillActive(browserPkg: String, siteHost: String): Boolean {
                    return isServiceConnected &&
                        currentForegroundPackage == browserPkg &&
                        currentBrowserHost?.equals(siteHost, ignoreCase = true) == true
                }
            },
            nowMsProvider = { SystemClock.uptimeMillis() }
        )
    }

    override fun onServiceConnected() {
        super.onServiceConnected()
        instance = this
        isServiceConnected = true
        registerPackageChangeReceiver()
        registerScreenLockReceiver()
        BlockOverlayManager.attachLockGate(
            service = this,
            onLocked = { ChronosPlatformChannel.notifyScreenLockChanged(locked = true) },
            onUnlocked = ::onScreenUnlocked
        )
        BlockOverlayManager.setOnUserDismissListener { dismissedPkg ->
            ChronosPlatformChannel.notifyBlockOverlayDismissed(dismissedPkg)
        }
        ChronosPlatformChannel.hideAccessibilityDisabledNotification(this)
        ChronosPlatformChannel.notifyAccessibilityStateChanged(this, enabled = true)
        PillOverlayManager.refresh(this)
        if (!ChronosForegroundService.isRunning &&
            (AndroidProtectionStateStore.isAntiCheatActive(this) ||
                ChronosPlatformChannel.isAutostartEnabled(this))
        ) {
            try {
                ChronosForegroundService.start(this)
            } catch (_: Throwable) {
            }
        }
        inspectActiveWindow()
    }

    /** What is in front when no window event told us: service just connected, or unlocked after that. */
    private fun inspectActiveWindow() {
        val root = rootInActiveWindow
        val initialPkg = root?.packageName?.toString()?.trim()
        val initialWinType = if (initialPkg == packageName) {
            try { root.window?.type } catch (_: Throwable) { null }
        } else {
            null
        }
        Log.d(TAG, "inspectActiveWindow initialPkg=$initialPkg winType=$initialWinType")
        if (!initialPkg.isNullOrEmpty() && !shouldIgnorePackage(initialPkg, "", initialWinType)) {
            if (inspectProtectedScreen(initialPkg, "", null)) {
                return
            }
            if (inspectFilterGuardPackage(initialPkg)) {
                return
            }
            if (inspectUnknownBrowserPackage(initialPkg)) {
                return
            }
            updateForegroundPackage(initialPkg)
            if (BrowserUrlExtractor.isBrowserPackage(initialPkg)) {
                val outcome = BrowserUrlExtractor.scanRoot(root, initialPkg)
                applySiteDecision(
                    initialPkg,
                    siteTracker.onBrowserWindowStateChanged(
                        isTransientPopup = false,
                        nowUptimeMs = SystemClock.uptimeMillis(),
                        outcome = outcome,
                        browserPkg = initialPkg,
                        windowId = root.windowId
                    )
                )
            }
        }
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        if (event == null) return
        when (event.eventType) {
            AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED -> {
                val pkg = event.packageName?.toString()?.trim() ?: return
                if (pkg.isEmpty()) return
                val cls = event.className?.toString()?.trim() ?: ""
                val winType = if (pkg == packageName) {
                    try { event.source?.window?.type } catch (_: Throwable) { null }
                } else {
                    null
                }
                val ignored = shouldIgnorePackage(pkg, cls, winType)
                Log.d(
                    "ChronosPill",
                    "A11Y_WIN_STATE pkg=$pkg cls=$cls winType=$winType ignored=$ignored appInFg=${PillOverlayManager.isAppInForeground} prevFg=$currentForegroundPackage"
                )

                if (ignored) {
                    return
                }

                if (inspectProtectedScreen(pkg, cls, event)) {
                    cancelPendingBrowserScan()
                    filterGuardCoordinator.onForegroundAppChanged(pkg)
                    applySiteDecision(pkg, siteTracker.onNonBrowserForeground())
                    return
                }

                if (inspectFilterGuardPackage(pkg)) {
                    cancelPendingBrowserScan()
                    filterGuardCoordinator.onForegroundAppChanged(pkg)
                    applySiteDecision(pkg, siteTracker.onNonBrowserForeground())
                    return
                }

                if (inspectUnknownBrowserPackage(pkg)) {
                    cancelPendingBrowserScan()
                    filterGuardCoordinator.onForegroundAppChanged(pkg)
                    applySiteDecision(pkg, siteTracker.onNonBrowserForeground())
                    return
                }

                updateForegroundPackage(pkg)
                filterGuardCoordinator.onForegroundAppChanged(pkg)
                if (!BrowserUrlExtractor.isBrowserPackage(pkg)) {
                    cancelPendingBrowserScan()
                    applySiteDecision(pkg, siteTracker.onNonBrowserForeground())
                    return
                }
                val isTransientPopup = cls.contains("Dialog", ignoreCase = true) ||
                    cls.contains("Popup", ignoreCase = true) ||
                    cls.contains("BottomSheet", ignoreCase = true)
                val root = resolveRootForPackage(pkg, event.source)
                val outcome = BrowserUrlExtractor.scanRoot(root, pkg, cls)
                val nowMs = SystemClock.uptimeMillis()
                val preserveHostOnNoBar = BlockOverlayManager.isShowing &&
                    BlockOverlayManager.isCurrentSite &&
                    BlockOverlayManager.currentPackageName == pkg
                Log.d(TAG, "WINDOW_STATE pkg=$pkg cls=$cls transient=$isTransientPopup outcome=$outcome")
                val decision = siteTracker.onBrowserWindowStateChanged(
                    isTransientPopup = isTransientPopup,
                    nowUptimeMs = nowMs,
                    outcome = outcome,
                    preserveHostOnNoBar = preserveHostOnNoBar,
                    browserPkg = pkg,
                    windowId = root?.windowId ?: -1
                )
                applySiteDecision(pkg, decision)
                // Custom Tabs / newly opened links often render the address bar shortly after WINDOW_STATE_CHANGED.
                if (!preserveHostOnNoBar && outcome !is BrowserUrlExtractor.ScanOutcome.HostFound) {
                    scheduleDeferredBrowserScan(pkg, POST_STATE_RESCAN_DELAY_MS)
                }
            }

            AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED,
            AccessibilityEvent.TYPE_VIEW_TEXT_CHANGED,
            AccessibilityEvent.TYPE_VIEW_FOCUSED,
            AccessibilityEvent.TYPE_WINDOWS_CHANGED -> {
                if (BlockOverlayManager.isShowing) return
                val eventPkg = event.packageName?.toString()?.trim()?.takeIf { it.isNotEmpty() }
                val pkg = eventPkg ?: currentForegroundPackage ?: return
                val cls = event.className?.toString()?.trim() ?: ""
                val winType = if (pkg == packageName) {
                    try { event.source?.window?.type } catch (_: Throwable) { null }
                } else {
                    null
                }
                if (shouldIgnorePackage(pkg, cls, winType)) {
                    return
                }

                val nowMs = SystemClock.uptimeMillis()
                if (event.eventType == AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED &&
                    AndroidProtectionStateStore.isAntiCheatActive(this) &&
                    ProtectedScreenDetector.isCandidatePackage(pkg, packageName)
                ) {
                    if (nowMs - lastProtectedScanUptimeMs >= PROTECTED_SCAN_THROTTLE_MS) {
                        lastProtectedScanUptimeMs = nowMs
                        val cls = event.className?.toString()?.trim() ?: ""
                        if (inspectProtectedScreen(pkg, cls, event)) {
                            cancelPendingBrowserScan()
                            applySiteDecision(pkg, siteTracker.onNonBrowserForeground())
                            return
                        }
                    }
                    return
                }

                val activeBrowserPkg = when {
                    BrowserUrlExtractor.isBrowserPackage(pkg) -> pkg
                    BrowserUrlExtractor.isBrowserPackage(currentForegroundPackage) -> currentForegroundPackage!!
                    else -> return
                }

                var windowId = -1
                val decision = siteTracker.onBrowserContentEvent(nowMs, activeBrowserPkg, { windowId }) {
                    val root = resolveRootForPackage(activeBrowserPkg, event.source)
                    windowId = root?.windowId ?: -1
                    BrowserUrlExtractor.scanRoot(root, activeBrowserPkg)
                }
                applySiteDecision(activeBrowserPkg, decision)
            }
        }
    }

    private fun applySiteDecision(pkg: String, decision: BrowserSiteTracker.Decision) {
        when (decision) {
            is BrowserSiteTracker.Decision.HostUpdated -> {
                cancelPendingBrowserScan()
                Log.d(TAG, "hostUpdated pkg=$pkg host=${decision.host}")
                updateBrowserHost(decision.host)
                val host = decision.host
                if (host != null) {
                    if (!inspectFilterGuardBrowserSite(pkg, host)) {
                        filterGuardCoordinator.onUnguardedBrowserSite(pkg, host)
                    }
                } else {
                    filterGuardCoordinator.onUnguardedBrowserSite(pkg, null)
                }
            }
            is BrowserSiteTracker.Decision.ScheduleRescan -> {
                scheduleDeferredBrowserScan(pkg, decision.delayMs)
            }
            BrowserSiteTracker.Decision.Unchanged -> Unit
        }
    }

    private fun scheduleDeferredBrowserScan(pkg: String, delayMs: Long) {
        cancelPendingBrowserScan()
        val runnable = Runnable {
            pendingBrowserScanRunnable = null
            if (!isServiceConnected || BlockOverlayManager.isShowing) return@Runnable
            val fg = currentForegroundPackage
            if (fg != null && fg != pkg && !BrowserUrlExtractor.isBrowserPackage(fg)) {
                return@Runnable
            }
            val root = resolveRootForPackage(pkg, null) ?: return@Runnable
            val nowMs = SystemClock.uptimeMillis()
            val decision = siteTracker.onDeferredRescan(nowMs, pkg, { root.windowId }) {
                BrowserUrlExtractor.scanRoot(root, pkg)
            }
            Log.d(TAG, "deferredRescan pkg=$pkg decision=$decision")
            applySiteDecision(pkg, decision)
        }
        pendingBrowserScanRunnable = runnable
        mainHandler.postDelayed(runnable, delayMs)
    }

    private fun cancelPendingBrowserScan() {
        pendingBrowserScanRunnable?.let { mainHandler.removeCallbacks(it) }
        pendingBrowserScanRunnable = null
    }

    private fun resolveRootForPackage(
        pkg: String,
        eventSource: AccessibilityNodeInfo?
    ): AccessibilityNodeInfo? {
        val activeRoot = try {
            rootInActiveWindow
        } catch (_: Throwable) {
            null
        }
        if (activeRoot != null && activeRoot.packageName?.toString()?.trim() == pkg) {
            return activeRoot
        }

        val sourceRoot = try {
            eventSource?.window?.root
        } catch (_: Throwable) {
            null
        }
        if (sourceRoot != null && sourceRoot.packageName?.toString()?.trim() == pkg) {
            return sourceRoot
        }

        val windowList = try {
            windows
        } catch (_: Throwable) {
            null
        }
        if (windowList != null) {
            var anotherAppWindowActive = false
            var matchingFallbackRoot: AccessibilityNodeInfo? = null
            for (win in windowList) {
                if (win.type != AccessibilityWindowInfo.TYPE_APPLICATION) continue
                val wRoot = try {
                    win.root
                } catch (_: Throwable) {
                    null
                } ?: continue
                val wPkg = wRoot.packageName?.toString()?.trim()
                if (wPkg == pkg) {
                    if (win.isActive || win.isFocused) {
                        return wRoot
                    }
                    if (matchingFallbackRoot == null) {
                        matchingFallbackRoot = wRoot
                    }
                } else if ((win.isActive || win.isFocused) && !wPkg.isNullOrEmpty() && wPkg != packageName) {
                    anotherAppWindowActive = true
                }
            }
            if (!anotherAppWindowActive && matchingFallbackRoot != null) {
                return matchingFallbackRoot
            }
        }

        return null
    }

    private fun inspectFilterGuardPackage(pkg: String): Boolean {
        if (ChronosSelfGuard.isOwnPackage(pkg, packageName)) return false
        val active = AndroidProtectionStateStore.getActiveFilterGuardServices(this)
        if (active.isEmpty()) return false
        val match = FilterGuardPolicy.evaluateForegroundPackage(pkg, active) ?: return false
        BlockOverlayManager.show(
            service = this,
            groupName = match.displayName,
            reason = AndroidProtectionStateStore.formatFilterGuardReason(this, match.displayName),
            timeUntilUnlock = "",
            badgeText = AndroidProtectionStateStore.getFilterGuardBadge(this),
            buttonText = AndroidProtectionStateStore.getFilterGuardOpenButton(this),
            packageName = match.packageName,
            goHome = true,
            isSite = false,
            actionServiceId = match.serviceId,
            dismissButtonText = AndroidProtectionStateStore.getFilterGuardDismissButton(this)
        )
        return true
    }

    private fun inspectUnknownBrowserPackage(pkg: String): Boolean {
        if (ChronosSelfGuard.isOwnPackage(pkg, packageName)) return false
        val shouldBlock = UnknownBrowserPolicy.shouldBlockUnknownBrowser(
            packageName = pkg,
            antiCheatActive = AndroidProtectionStateStore.isAntiCheatActive(this),
            parentalModeActive = AndroidProtectionStateStore.isParentalModeActive(this),
            allowedPackages = AndroidProtectionStateStore.getAllowedPackages(this),
            ownPackageName = packageName,
            detector = unknownBrowserDetector
        )
        if (!shouldBlock) return false
        val label = resolveAppLabel(pkg)
        BlockOverlayManager.show(
            service = this,
            groupName = label,
            reason = AndroidProtectionStateStore.getUnsupportedBrowserReason(this),
            timeUntilUnlock = "",
            badgeText = AndroidProtectionStateStore.getFilterGuardBadge(this),
            buttonText = AndroidProtectionStateStore.getFilterGuardOpenButton(this),
            packageName = pkg,
            goHome = true,
            isSite = false,
            actionServiceId = UnknownBrowserPolicy.ACTION_SERVICE_ID,
            dismissButtonText = AndroidProtectionStateStore.getFilterGuardDismissButton(this)
        )
        return true
    }

    private fun resolveAppLabel(pkg: String): String {
        return try {
            val pm = packageManager
            val appInfo = pm.getApplicationInfo(pkg, 0)
            pm.getApplicationLabel(appInfo).toString().trim().takeIf { it.isNotEmpty() } ?: pkg
        } catch (_: Throwable) {
            pkg
        }
    }

    private fun inspectFilterGuardBrowserSite(pkg: String, host: String): Boolean {
        if (ChronosSelfGuard.isChronosLocalHost(host)) return false
        val active = AndroidProtectionStateStore.getActiveFilterGuardServices(this)
        if (active.isEmpty()) return false
        val connectedBrowsers = AndroidProtectionStateStore.getConnectedExtensionBrowsers(this)
        val match = FilterGuardPolicy.evaluateBrowserSite(
            packageName = pkg,
            siteHostOrUrl = host,
            activeGuardedServices = active,
            connectedExtensionBrowsers = connectedBrowsers
        ) ?: return false

        val apiPort = AndroidProtectionStateStore.getFilterGuardApiPort(this)
        val blockedUrl = FilterGuardPolicy.blockedUrlForGuard(
            serviceId = match.serviceId,
            host = match.host,
            apiPort = apiPort
        )
        Log.d(TAG, "filterGuardBrowserRedirect pkg=$pkg host=${match.host} service=${match.serviceId}")
        filterGuardCoordinator.onGuardedBrowserSite(
            browserPkg = pkg,
            siteHost = match.host,
            serviceId = match.serviceId,
            displayName = match.displayName,
            blockedUrl = blockedUrl
        )
        return true
    }

    fun recheckFilterGuard() {
        mainHandler.post {
            if (!isServiceConnected) return@post
            val pkg = currentForegroundPackage ?: return@post
            if (!BrowserUrlExtractor.isBrowserPackage(pkg)) {
                filterGuardCoordinator.onForegroundAppChanged(pkg)
                if (!inspectFilterGuardPackage(pkg)) {
                    inspectUnknownBrowserPackage(pkg)
                }
            } else {
                val host = currentBrowserHost
                if (host == null || !inspectFilterGuardBrowserSite(pkg, host)) {
                    filterGuardCoordinator.onUnguardedBrowserSite(pkg, host)
                }
            }
        }
    }

    fun shouldSuppressDuplicateFilterGuardNavigation(browserPkg: String, url: String): Boolean {
        return filterGuardCoordinator.shouldSuppressDuplicateFilterGuardNavigation(
            browserPkg = browserPkg,
            siteHost = currentBrowserHost,
            url = url
        )
    }

    fun onDirectNavigateCompleted(succeeded: Boolean) {
        filterGuardCoordinator.onDirectNavigateCompleted(succeeded)
    }

    fun onOverlayUserDismissed(siteHost: String?) {
        filterGuardCoordinator.recordExternalDismiss(siteHost)
    }

    fun onOverlayOpenedFocusedBrowser() {
        filterGuardCoordinator.onOpenFocusedBrowser()
    }

    fun onExternalOverlayHidden() {
        filterGuardCoordinator.syncExternalHide()
    }

    private fun inspectProtectedScreen(
        pkg: String,
        cls: String,
        event: AccessibilityEvent?
    ): Boolean {
        if (!AndroidProtectionStateStore.isAntiCheatActive(this)) return false
        if (!ProtectedScreenDetector.isCandidatePackage(pkg, packageName)) return false

        val eventTexts = mutableListOf<String>()
        if (event != null) {
            for (t in event.text) {
                val s = t?.toString()?.trim()
                if (!s.isNullOrEmpty()) eventTexts.add(s)
            }
            val desc = event.contentDescription?.toString()?.trim()
            if (!desc.isNullOrEmpty()) eventTexts.add(desc)
        }

        val activeRoot = try {
            rootInActiveWindow
        } catch (_: Throwable) {
            null
        }
        val root = if (ProtectedScreenDetector.isCandidatePackage(
                activeRoot?.packageName?.toString(),
                packageName
            )
        ) {
            activeRoot
        } else {
            resolveRootForPackage(pkg, event?.source)
        }
        val nodeTexts = collectNodeTexts(root)
        val snapshot = ProtectedScreenDetector.WindowSnapshot(
            packageName = pkg,
            className = cls,
            eventTexts = eventTexts,
            nodeTexts = nodeTexts,
            nodesPackageName = root?.packageName?.toString(),
            chronosPackageName = packageName,
            chronosAppLabel = "Chronos"
        )
        val match = ProtectedScreenDetector.detect(
            snapshot = snapshot,
            state = ProtectedScreenDetector.ProtectionState(
                antiCheatActive = true,
                chronosVpnActive = ChronosDnsVpnService.isRunning,
                deviceAdminActive = ChronosDeviceAdminReceiver.isDeviceAdminActive(this)
            )
        ) ?: return false

        BlockOverlayManager.show(
            service = this,
            groupName = AndroidProtectionStateStore.getBlockTitle(this),
            reason = AndroidProtectionStateStore.getBlockReason(this),
            timeUntilUnlock = "",
            badgeText = AndroidProtectionStateStore.getBlockBadge(this),
            buttonText = AndroidProtectionStateStore.getBlockButton(this),
            packageName = pkg,
            goHome = true
        )

        val nowMs = SystemClock.uptimeMillis()
        if (lastTamperKind != match.kind || nowMs - lastTamperReportUptimeMs >= TAMPER_DEBOUNCE_MS) {
            lastTamperKind = match.kind
            lastTamperReportUptimeMs = nowMs
            ChronosPlatformChannel.reportNativeTamperEvent(
                context = this,
                kind = match.kind,
                detail = match.reasonDetail,
                applyPenaltyIfConfigured = true
            )
        }
        return true
    }

    private fun collectNodeTexts(root: AccessibilityNodeInfo?): List<String> {
        if (root == null) return emptyList()
        val out = ArrayList<String>(32)
        val queue = ArrayDeque<Pair<AccessibilityNodeInfo, Int>>()
        queue.add(root to 0)
        var visited = 0
        while (queue.isNotEmpty() && visited < MAX_PROTECTED_SCAN_NODES) {
            val (node, depth) = queue.removeFirst()
            visited++
            val txt = node.text?.toString()?.trim()
            if (!txt.isNullOrEmpty()) out.add(txt)
            val desc = node.contentDescription?.toString()?.trim()
            if (!desc.isNullOrEmpty() && desc != txt) out.add(desc)
            if (depth < MAX_PROTECTED_SCAN_DEPTH) {
                val count = node.childCount
                for (i in 0 until count) {
                    val child = node.getChild(i) ?: continue
                    queue.add(child to (depth + 1))
                }
            }
        }
        return out
    }

    override fun onInterrupt() {
        // No-op: monitoring continues once accessibility feedback resumes.
    }

    override fun onUnbind(intent: Intent?): Boolean {
        val wasConnected = isServiceConnected
        Log.d(TAG, "onUnbind wasConnected=$wasConnected")
        cleanup()
        if (wasConnected) {
            handlePotentialAccessibilityDisable()
        }
        return super.onUnbind(intent)
    }

    override fun onDestroy() {
        val wasConnected = isServiceConnected
        Log.d(TAG, "onDestroy wasConnected=$wasConnected")
        cleanup()
        if (wasConnected) {
            handlePotentialAccessibilityDisable()
        }
        super.onDestroy()
    }

    private fun handlePotentialAccessibilityDisable() {
        if (isAccessibilityActive(this)) return
        if (!AndroidProtectionStateStore.isAntiCheatActive(this)) return

        AndroidProtectionStateStore.setAccessibilityReturnPenaltyPending(this, true)
        ChronosPlatformChannel.showAccessibilityDisabledNotification(this)
        if (!AndroidProtectionStateStore.isAccessibilityDisableLogged(this)) {
            AndroidProtectionStateStore.setAccessibilityDisableLogged(this, true)
            ChronosPlatformChannel.reportNativeTamperEvent(
                context = this,
                kind = "accessibility_disabled",
                detail = "Acessibilidade do Chronos desligada com Anti-Burla ativo",
                applyPenaltyIfConfigured = false
            )
        }
        ChronosPlatformChannel.notifyAccessibilityStateChanged(this, enabled = false)
    }

    private fun registerPackageChangeReceiver() {
        if (packageChangeReceiver != null) return
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(context: Context?, intent: Intent?) {
                val pkg = intent?.data?.schemeSpecificPart
                unknownBrowserDetector.invalidatePackage(pkg)
            }
        }
        val filter = IntentFilter().apply {
            addAction(Intent.ACTION_PACKAGE_ADDED)
            addAction(Intent.ACTION_PACKAGE_REPLACED)
            addAction(Intent.ACTION_PACKAGE_REMOVED)
            addDataScheme("package")
        }
        try {
            registerReceiver(receiver, filter)
            packageChangeReceiver = receiver
        } catch (_: Throwable) {
        }
    }

    private fun registerScreenLockReceiver() {
        if (screenLockReceiver != null) return
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(context: Context?, intent: Intent?) {
                BlockOverlayManager.checkScreenLock()
            }
        }
        val filter = IntentFilter().apply {
            addAction(Intent.ACTION_SCREEN_OFF)
            addAction(Intent.ACTION_SCREEN_ON)
            addAction(Intent.ACTION_USER_PRESENT)
        }
        try {
            registerReceiver(receiver, filter)
            screenLockReceiver = receiver
        } catch (_: Throwable) {
        }
    }

    private fun unregisterScreenLockReceiver() {
        val receiver = screenLockReceiver ?: return
        screenLockReceiver = null
        try {
            unregisterReceiver(receiver)
        } catch (_: Throwable) {
        }
    }

    /** Whatever is in front is blocked again at once: locking is not a way around the block. */
    private fun onScreenUnlocked() {
        BlockOverlayManager.clearSiteDismissCooldown()
        filterGuardCoordinator.clearDismissCooldown()
        if (!BlockOverlayManager.isShowing) {
            if (currentForegroundPackage == null) inspectActiveWindow() else recheckFilterGuard()
        }
        ChronosPlatformChannel.notifyScreenLockChanged(locked = false)
    }

    private fun unregisterPackageChangeReceiver() {
        val receiver = packageChangeReceiver ?: return
        packageChangeReceiver = null
        try {
            unregisterReceiver(receiver)
        } catch (_: Throwable) {
        }
    }

    private fun cleanup() {
        unregisterPackageChangeReceiver()
        unregisterScreenLockReceiver()
        cancelPendingBrowserScan()
        siteTracker.reset()
        filterGuardCoordinator.reset()
        BlockOverlayManager.hide()
        BlockOverlayManager.detachLockGate()
        GrayscaleOverlayManager.hide()
        PillOverlayManager.hide()
        isServiceConnected = false
        instance = null
        currentForegroundPackage = null
        updateBrowserHost(null)
    }

    /**
     * VISIBLE-COUNT: apps (e o site, se for navegador) em janelas de app visíveis que NÃO são a do
     * foco — tela dividida, janela flutuante, PiP. Vazio com a tela apagada/bloqueada.
     */
    fun snapshotVisibleApps(): List<VisibleWindowsPolicy.VisibleApp> {
        val list = try {
            windows
        } catch (_: Throwable) {
            null
        } ?: return emptyList()
        val appWins = list.filter { it.type == AccessibilityWindowInfo.TYPE_APPLICATION }
        if (appWins.size < 2 && appWins.all { it.isActive || it.isFocused }) return emptyList()
        val interactive = isScreenInUse(this)
        val snaps = appWins.map { w ->
            val focused = w.isActive || w.isFocused
            val root = try {
                w.root
            } catch (_: Throwable) {
                null
            }
            val pkg = root?.packageName?.toString()?.trim()
            val host = if (!focused && pkg != null && BrowserUrlExtractor.isBrowserPackage(pkg)) {
                val outcome = try {
                    BrowserUrlExtractor.scanRoot(root, pkg)
                } catch (_: Throwable) {
                    null
                }
                outcome?.let { siteTracker.hostForVisibleWindow(w.id, it) }
            } else {
                null
            }
            VisibleWindowsPolicy.WindowSnap(
                type = VisibleWindowsPolicy.TYPE_APPLICATION,
                packageName = pkg,
                isFocusedOrActive = focused,
                host = host,
            )
        }
        return VisibleWindowsPolicy.visibleUnfocusedApps(snaps, packageName, interactive) {
            isInputMethodPackage(it)
        }
    }

    private fun shouldIgnorePackage(pkg: String, cls: String, windowType: Int? = null): Boolean {
        val resolvedOwnPkg = if (ChronosSelfGuard.isOwnPackage(pkg, packageName)) pkg else packageName
        if (AndroidPillPolicy.shouldIgnoreAccessibilityPackage(
                eventPackage = pkg,
                ownPackage = resolvedOwnPkg,
                eventClassName = cls,
                windowType = windowType,
                mainActivityInForeground = PillOverlayManager.isAppInForeground,
                blockOverlayShowing = BlockOverlayManager.isShowing
            )
        ) {
            return true
        }
        if (isInputMethodPackage(pkg)) {
            return true
        }
        return false
    }

    private fun isInputMethodPackage(pkg: String): Boolean {
        return try {
            val imm = getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager
                ?: return false
            imm.enabledInputMethodList.any { it.packageName == pkg }
        } catch (_: Throwable) {
            false
        }
    }

    companion object {
        private const val TAG = "ChronosA11y"
        private const val BROWSER_SCAN_THROTTLE_MS = 160L
        private const val NO_BAR_CLEAR_GRACE_MS = 600L
        private const val POST_STATE_RESCAN_DELAY_MS = 180L
        private const val PROTECTED_SCAN_THROTTLE_MS = 120L
        private const val TAMPER_DEBOUNCE_MS = 2500L
        private const val MAX_PROTECTED_SCAN_NODES = 100
        private const val MAX_PROTECTED_SCAN_DEPTH = 10
        private val mainHandler = Handler(Looper.getMainLooper())
        private val listeners = CopyOnWriteArraySet<(String) -> Unit>()
        private val browserHostListeners = CopyOnWriteArraySet<(String?) -> Unit>()

        @Volatile
        var instance: ChronosAccessibilityService? = null
            private set

        @Volatile
        var isServiceConnected: Boolean = false
            private set

        @Volatile
        var currentForegroundPackage: String? = null
            private set

        @Volatile
        var currentBrowserHost: String? = null
            private set

        /** False with the screen off or on the lock screen: nothing is being used. */
        fun isScreenInUse(context: Context): Boolean {
            val pm = context.getSystemService(Context.POWER_SERVICE) as? android.os.PowerManager
            val km = context.getSystemService(Context.KEYGUARD_SERVICE) as? android.app.KeyguardManager
            return (pm?.isInteractive ?: true) && !(km?.isKeyguardLocked ?: false)
        }

        fun addForegroundAppListener(listener: (String) -> Unit) {
            listeners.add(listener)
        }

        fun removeForegroundAppListener(listener: (String) -> Unit) {
            listeners.remove(listener)
        }

        fun addBrowserHostListener(listener: (String?) -> Unit) {
            browserHostListeners.add(listener)
        }

        fun removeBrowserHostListener(listener: (String?) -> Unit) {
            browserHostListeners.remove(listener)
        }

        private fun updateForegroundPackage(pkg: String) {
            if (currentForegroundPackage != pkg) {
                Log.d("ChronosPill", "A11Y_FG_CHANGE $currentForegroundPackage -> $pkg")
            }
            currentForegroundPackage = pkg
            mainHandler.post {
                for (listener in listeners) {
                    try {
                        listener(pkg)
                    } catch (_: Throwable) {
                    }
                }
            }
        }

        private fun updateBrowserHost(host: String?) {
            if (currentBrowserHost == host) return
            currentBrowserHost = host
            mainHandler.post {
                for (listener in browserHostListeners) {
                    try {
                        listener(host)
                    } catch (_: Throwable) {
                    }
                }
            }
        }

        fun isAccessibilityActive(context: Context): Boolean {
            if (isServiceConnected && instance != null) {
                return true
            }

            val expectedComponent = ComponentName(context, ChronosAccessibilityService::class.java)
            val expectedFull = expectedComponent.flattenToString()
            val expectedShort = expectedComponent.flattenToShortString()

            try {
                val am = context.getSystemService(Context.ACCESSIBILITY_SERVICE) as? AccessibilityManager
                if (am != null) {
                    val enabled = am.getEnabledAccessibilityServiceList(
                        AccessibilityServiceInfo.FEEDBACK_ALL_MASK
                    )
                    for (info in enabled) {
                        val si = info.resolveInfo?.serviceInfo ?: continue
                        if (si.packageName == context.packageName &&
                            si.name == ChronosAccessibilityService::class.java.name
                        ) {
                            return true
                        }
                    }
                }
            } catch (_: Throwable) {
            }

            return try {
                val accessibilityEnabled = Settings.Secure.getInt(
                    context.contentResolver,
                    Settings.Secure.ACCESSIBILITY_ENABLED,
                    0
                ) == 1
                if (!accessibilityEnabled) return false
                val enabledServices = Settings.Secure.getString(
                    context.contentResolver,
                    Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES
                ) ?: return false
                enabledServices.split(':').any { entry ->
                    val trimmed = entry.trim()
                    trimmed.equals(expectedFull, ignoreCase = true) ||
                        trimmed.equals(expectedShort, ignoreCase = true)
                }
            } catch (_: Throwable) {
                false
            }
        }

        fun showBlockScreen(
            groupName: String,
            reason: String,
            timeUntilUnlock: String,
            badgeText: String,
            buttonText: String,
            packageName: String?,
            goHome: Boolean,
            isSite: Boolean = false,
            actionServiceId: String? = null,
            dismissButtonText: String? = null
        ): Boolean {
            val service = instance ?: return false
            return BlockOverlayManager.show(
                service = service,
                groupName = groupName,
                reason = reason,
                timeUntilUnlock = timeUntilUnlock,
                badgeText = badgeText,
                buttonText = buttonText,
                packageName = packageName,
                goHome = goHome,
                isSite = isSite,
                actionServiceId = actionServiceId,
                dismissButtonText = dismissButtonText
            )
        }

        fun hideBlockScreen(): Boolean {
            return BlockOverlayManager.hide()
        }

        fun isUnknownBrowserPackage(context: Context, packageName: String?): Boolean {
            val detector = instance?.unknownBrowserDetector ?: UnknownBrowserDetector(
                gateway = AndroidBrowserPackageGateway(context),
                ownPackageName = context.packageName
            )
            return detector.isUnknownBrowser(packageName)
        }

        /** BLOCK-PAGE: aba do navegador vai para a página /blocked (sem abrir o Chronos). */
        fun navigateBrowserTo(packageName: String, url: String, onResult: (Boolean) -> Unit) {
            val service = instance
            if (service == null) {
                onResult(false)
                return
            }
            BlockOverlayManager.navigateBrowserTo(service, packageName, url, onResult)
        }
    }
}
