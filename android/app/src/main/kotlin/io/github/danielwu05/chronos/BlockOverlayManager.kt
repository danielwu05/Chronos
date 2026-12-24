package io.github.danielwu05.chronos

import android.accessibilityservice.AccessibilityService
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.graphics.PixelFormat
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.util.TypedValue
import android.view.Gravity
import android.view.KeyEvent
import android.view.View
import android.view.WindowManager
import android.view.accessibility.AccessibilityNodeInfo
import android.view.accessibility.AccessibilityWindowInfo
import android.widget.Button
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import java.util.concurrent.atomic.AtomicLong

object BlockOverlayManager {
    const val SITE_DISMISS_COOLDOWN_MS = 5000L
    const val EXTRA_OPEN_FOCUSED_BROWSER_SERVICE = "open_focused_browser_service"
    const val EXTRA_OPEN_FOCUSED_BROWSER_REQUEST_ID = "open_focused_browser_request_id"

    private val mainHandler = Handler(Looper.getMainLooper())
    private val focusedBrowserRequestSeq = AtomicLong(1L)
    private val addressNavigator = BrowserAddressNavigator()

    @Volatile
    var isShowing: Boolean = false
        private set

    @Volatile
    var currentPackageName: String? = null
        private set

    @Volatile
    var isCurrentSite: Boolean = false
        private set

    @Volatile
    var currentSiteHost: String? = null
        private set

    @Volatile
    var lastDismissedSiteHost: String? = null
        private set

    @Volatile
    var lastDismissedSiteUptimeMs: Long = 0L
        private set

    @Volatile
    private var currentDismissGlobalAction: Int = AccessibilityService.GLOBAL_ACTION_HOME

    @Volatile
    private var onUserDismissListener: ((String?) -> Unit)? = null

    fun setOnUserDismissListener(listener: ((String?) -> Unit)?) {
        onUserDismissListener = listener
    }

    @Volatile
    var currentActionServiceId: String? = null
        private set

    /** Set while the accessibility service is connected. */
    private var lockGate: LockScreenGate? = null

    fun attachLockGate(service: AccessibilityService, onLocked: () -> Unit, onUnlocked: () -> Unit) {
        lockGate?.stop()
        var poll: Runnable? = null
        lockGate = LockScreenGate(
            isScreenInUse = { ChronosAccessibilityService.isScreenInUse(service) },
            setOverlayVisible = { overlayView?.visibility = if (it) View.VISIBLE else View.GONE },
            goHome = {
                try {
                    service.performGlobalAction(AccessibilityService.GLOBAL_ACTION_HOME)
                } catch (_: Throwable) {
                }
            },
            onLocked = onLocked,
            onUnlocked = onUnlocked,
            schedule = { delayMs, block ->
                poll = Runnable { block() }.also { mainHandler.postDelayed(it, delayMs) }
            },
            cancelScheduled = { poll?.let { mainHandler.removeCallbacks(it) } }
        )
        checkScreenLock()
    }

    fun detachLockGate() {
        lockGate?.stop()
        lockGate = null
    }

    fun checkScreenLock() {
        lockGate?.check()
    }

    /** After an unlock the site still in front is blocked again without waiting. */
    fun clearSiteDismissCooldown() {
        lastDismissedSiteHost = null
        lastDismissedSiteUptimeMs = 0L
    }

    private var overlayView: View? = null
    private var activeWindowManager: WindowManager? = null
    private var badgeView: TextView? = null
    private var titleView: TextView? = null
    private var reasonView: TextView? = null
    private var unlockView: TextView? = null
    private var homeButtonView: Button? = null
    private var dismissButtonView: Button? = null

    fun show(
        service: AccessibilityService,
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
        val action = {
            showOnMainThread(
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
        return if (Looper.myLooper() == Looper.getMainLooper()) {
            action()
        } else {
            mainHandler.post { action() }
            true
        }
    }

    fun hide(): Boolean {
        val action = { hideOnMainThread() }
        return if (Looper.myLooper() == Looper.getMainLooper()) {
            action()
        } else {
            mainHandler.post { action() }
            true
        }
    }

    private fun showOnMainThread(
        service: AccessibilityService,
        groupName: String,
        reason: String,
        timeUntilUnlock: String,
        badgeText: String,
        buttonText: String,
        packageName: String?,
        goHome: Boolean,
        isSite: Boolean,
        actionServiceId: String? = null,
        dismissButtonText: String? = null
    ): Boolean {
        val nowMs = SystemClock.uptimeMillis()
        if (ChronosSelfGuard.isOwnPackage(packageName, service.packageName)) {
            return false
        }
        val activeHost = ChronosAccessibilityService.currentBrowserHost ?: packageName
        if (isSite && ChronosSelfGuard.isChronosLocalHost(activeHost)) {
            return false
        }
        if (isSite && ChronosAccessibilityService.currentBrowserHost == null) {
            return false
        }
        if (isSite && lastDismissedSiteUptimeMs > 0L && (nowMs - lastDismissedSiteUptimeMs < SITE_DISMISS_COOLDOWN_MS)) {
            val lastHost = lastDismissedSiteHost
            if (activeHost == null || lastHost == null || activeHost.equals(lastHost, ignoreCase = true)) {
                return false
            }
        }

        val behavior = BlockOverlayActionPolicy.resolve(isSite = isSite, goHome = goHome)
        currentDismissGlobalAction = behavior.dismissGlobalAction
        if (behavior.goHomeOnShow) {
            lockGate?.requestGoHome()
        } else {
            lockGate?.check()
        }

        val resolvedGroup = groupName.trim().ifEmpty { packageName?.trim().orEmpty().ifEmpty { "Chronos" } }
        val resolvedReason = reason.trim()
        val resolvedUnlock = timeUntilUnlock.trim()
        val resolvedBadge = badgeText.trim().ifEmpty { "CHRONOS" }
        val resolvedButton = buttonText.trim().ifEmpty { "OK" }
        val resolvedActionServiceId = actionServiceId?.trim()?.takeIf { it.isNotEmpty() }
        val resolvedDismissButton = dismissButtonText?.trim()?.takeIf { it.isNotEmpty() }
            ?: AndroidProtectionStateStore.getFilterGuardDismissButton(service)

        currentPackageName = packageName?.trim()?.takeIf { it.isNotEmpty() }
        isCurrentSite = isSite
        currentSiteHost = if (isSite) activeHost else null
        currentActionServiceId = resolvedActionServiceId

        val existing = overlayView
        if (existing != null && existing.isAttachedToWindow) {
            updateViews(
                groupName = resolvedGroup,
                reason = resolvedReason,
                timeUntilUnlock = resolvedUnlock,
                badgeText = resolvedBadge,
                buttonText = resolvedButton,
                hasActionService = resolvedActionServiceId != null,
                dismissButtonText = resolvedDismissButton
            )
            isShowing = true
            lockGate?.onOverlayShown()
            PillOverlayManager.refresh(service)
            return true
        }

        if (existing != null) {
            hideOnMainThread()
            currentPackageName = packageName?.trim()?.takeIf { it.isNotEmpty() }
            isCurrentSite = isSite
            currentSiteHost = if (isSite) activeHost else null
            currentActionServiceId = resolvedActionServiceId
        }

        return try {
            val wm = service.getSystemService(Context.WINDOW_SERVICE) as? WindowManager
                ?: return false
            val view = buildOverlayView(
                service = service,
                groupName = resolvedGroup,
                reason = resolvedReason,
                timeUntilUnlock = resolvedUnlock,
                badgeText = resolvedBadge,
                buttonText = resolvedButton,
                hasActionService = resolvedActionServiceId != null,
                dismissButtonText = resolvedDismissButton
            )
            val params = WindowManager.LayoutParams(
                WindowManager.LayoutParams.MATCH_PARENT,
                WindowManager.LayoutParams.MATCH_PARENT,
                WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
                BlockOverlayActionPolicy.WINDOW_FLAGS,
                PixelFormat.TRANSLUCENT
            ).apply {
                gravity = Gravity.CENTER
            }
            if (lockGate?.screenInUse == false) view.visibility = View.GONE
            wm.addView(view, params)
            overlayView = view
            activeWindowManager = wm
            isShowing = true
            lockGate?.onOverlayShown()
            PillOverlayManager.refresh(service)
            true
        } catch (_: Throwable) {
            overlayView = null
            activeWindowManager = null
            badgeView = null
            titleView = null
            reasonView = null
            unlockView = null
            homeButtonView = null
            dismissButtonView = null
            currentActionServiceId = null
            isShowing = false
            false
        }
    }

    private fun hideOnMainThread(): Boolean {
        val view = overlayView
        val wm = activeWindowManager
        overlayView = null
        activeWindowManager = null
        badgeView = null
        titleView = null
        reasonView = null
        unlockView = null
        homeButtonView = null
        dismissButtonView = null
        currentPackageName = null
        currentActionServiceId = null
        isShowing = false
        lockGate?.onOverlayHidden()
        isCurrentSite = false
        currentSiteHost = null
        ChronosAccessibilityService.instance?.let {
            it.onExternalOverlayHidden()
            PillOverlayManager.refresh(it)
        }

        if (view != null && wm != null) {
            try {
                if (view.isAttachedToWindow) {
                    wm.removeViewImmediate(view)
                } else {
                    wm.removeView(view)
                }
            } catch (_: Throwable) {
            }
        }
        return true
    }

    fun exitBrowserSite(service: AccessibilityService, browserPkgHint: String?) {
        val browserPkg = browserPkgHint?.takeIf { BrowserUrlExtractor.isBrowserPackage(it) }
            ?: ChronosAccessibilityService.currentForegroundPackage?.takeIf { BrowserUrlExtractor.isBrowserPackage(it) }
            ?: browserPkgHint

        var navigated = false
        if (!browserPkg.isNullOrEmpty() && BrowserUrlExtractor.isBrowserPackage(browserPkg)) {
            val root = resolveBrowserRoot(service, browserPkg)
            if (root != null && !BrowserUrlExtractor.isNonPageBrowserScreen(root, browserPkg)) {
                val candidates = addressNavigator.findAddressBarCandidates(
                    AccessibilityNavNode(root),
                    browserPkg,
                    preferEditable = true
                )
                navigated = addressNavigator.tryFillAndSubmitSync(
                    browserPkg = browserPkg,
                    candidateNodes = candidates,
                    url = "about:blank",
                    sdkInt = Build.VERSION.SDK_INT,
                    requireImeEnter = false
                )
            }
        }
        if (!navigated) {
            try {
                service.performGlobalAction(AccessibilityService.GLOBAL_ACTION_BACK)
            } catch (_: Throwable) {
            }
        }
    }

    private fun handleDismiss(service: AccessibilityService) {
        val dismissedPkg = currentPackageName
        val wasSite = isCurrentSite
        val siteHost = currentSiteHost ?: ChronosAccessibilityService.currentBrowserHost

        hideOnMainThread()

        if (wasSite) {
            lastDismissedSiteHost = siteHost
            lastDismissedSiteUptimeMs = SystemClock.uptimeMillis()
            (service as? ChronosAccessibilityService)?.onOverlayUserDismissed(siteHost)
            exitBrowserSite(service, dismissedPkg)
        } else {
            try {
                service.performGlobalAction(currentDismissGlobalAction)
            } catch (_: Throwable) {
            }
        }

        onUserDismissListener?.invoke(dismissedPkg)
    }

    private fun openFocusedBrowser(service: AccessibilityService, serviceId: String) {
        hideOnMainThread()
        (service as? ChronosAccessibilityService)?.onOverlayOpenedFocusedBrowser()
        val requestId = focusedBrowserRequestSeq.getAndIncrement()
        ChronosPlatformChannel.onOpenFocusedBrowserIntent(serviceId, requestId = requestId)
        try {
            val intent = Intent(service, MainActivity::class.java).apply {
                addFlags(
                    Intent.FLAG_ACTIVITY_NEW_TASK or
                        Intent.FLAG_ACTIVITY_SINGLE_TOP or
                        Intent.FLAG_ACTIVITY_CLEAR_TOP
                )
                putExtra(EXTRA_OPEN_FOCUSED_BROWSER_SERVICE, serviceId)
                putExtra(EXTRA_OPEN_FOCUSED_BROWSER_REQUEST_ID, requestId)
            }
            service.startActivity(intent)
        } catch (_: Throwable) {
        }
    }

    private fun resolveBrowserRoot(service: AccessibilityService, pkg: String): AccessibilityNodeInfo? {
        val activeRoot = try {
            service.rootInActiveWindow
        } catch (_: Throwable) {
            null
        }
        val activePkg = activeRoot?.packageName?.toString()?.trim()
        if (activeRoot != null && activePkg == pkg) {
            return activeRoot
        }

        val windowList = try {
            service.windows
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
                } else if ((win.isActive || win.isFocused) && !wPkg.isNullOrEmpty() && wPkg != service.packageName) {
                    anotherAppWindowActive = true
                }
            }
            if (!anotherAppWindowActive && matchingFallbackRoot != null) {
                return matchingFallbackRoot
            }
        }

        return null
    }

    /**
     * BLOCK-PAGE: leva a aba atual do navegador para [url] (página /blocked do servidor local),
     * pela barra de endereços. Em navegadores com barra de exibição não-editável (ex.: Firefox Fenix),
     * toca na barra para abrir o modo de edição e então digita + envia Enter.
     * Sem `ACTION_IME_ENTER` (Android < 11) devolve false e quem chamou cai na tela de bloqueio.
     */
    fun navigateBrowserTo(
        service: AccessibilityService,
        browserPkg: String,
        url: String,
        onResult: (Boolean) -> Unit
    ) {
        val deliver = { ok: Boolean ->
            val finishOnMain = {
                if (ok && isShowing && isCurrentSite) {
                    hideOnMainThread()
                }
                (service as? ChronosAccessibilityService)?.onDirectNavigateCompleted(ok)
                onResult(ok)
            }
            if (Looper.myLooper() == Looper.getMainLooper()) {
                finishOnMain()
            } else {
                mainHandler.post { finishOnMain() }
            }
            Unit
        }
        // Never type or tap on the lock screen: the caller falls back to the (hidden) block window.
        if (!ChronosAccessibilityService.isScreenInUse(service)) {
            deliver(false)
            return
        }
        val a11yService = service as? ChronosAccessibilityService
        if (a11yService != null &&
            a11yService.shouldSuppressDuplicateFilterGuardNavigation(browserPkg, url)
        ) {
            deliver(false)
            return
        }
        addressNavigator.navigate(
            browserPkg = browserPkg,
            url = url,
            sdkInt = Build.VERSION.SDK_INT,
            env = AccessibilityNavEnvironment(service),
            onResult = deliver
        )
    }

    private class AccessibilityNavNode(
        val raw: AccessibilityNodeInfo
    ) : BrowserAddressNavigator.NavNode {
        override val viewIdResourceName: String?
            get() = raw.viewIdResourceName
        override val className: String?
            get() = raw.className?.toString()
        override val text: String?
            get() = raw.text?.toString()
        override val contentDescription: String?
            get() = raw.contentDescription?.toString()
        override val isEditable: Boolean
            get() = raw.isEditable
        override val isFocused: Boolean
            get() = raw.isFocused
        override val isClickable: Boolean
            get() = raw.isClickable
        override val isPassword: Boolean
            get() = raw.isPassword
        override val isVisibleToUser: Boolean
            get() = raw.isVisibleToUser
        override val childCount: Int
            get() = raw.childCount

        override fun childAt(index: Int): BrowserAddressNavigator.NavNode? =
            raw.getChild(index)?.let(::AccessibilityNavNode)

        override fun parent(): BrowserAddressNavigator.NavNode? =
            raw.parent?.let(::AccessibilityNavNode)

        override fun findByViewId(viewId: String): List<BrowserAddressNavigator.NavNode> =
            raw.findAccessibilityNodeInfosByViewId(viewId)?.map(::AccessibilityNavNode).orEmpty()

        override fun performClick(): Boolean =
            raw.performAction(AccessibilityNodeInfo.ACTION_CLICK)

        override fun performFocus(): Boolean =
            raw.performAction(AccessibilityNodeInfo.ACTION_FOCUS)

        override fun performSetText(text: String): Boolean {
            val args = Bundle().apply {
                putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text)
            }
            return raw.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, args)
        }

        override fun performImeEnter(): Boolean {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return false
            return raw.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_IME_ENTER.id)
        }

        override fun refresh(): Boolean = raw.refresh()

        override fun boundsCenter(): Pair<Int, Int>? {
            val r = android.graphics.Rect()
            raw.getBoundsInScreen(r)
            if (r.isEmpty) return null
            return r.centerX() to r.centerY()
        }

        override fun equals(other: Any?): Boolean =
            other is AccessibilityNavNode && raw == other.raw

        override fun hashCode(): Int = raw.hashCode()
    }

    private class AccessibilityNavEnvironment(
        private val service: AccessibilityService
    ) : BrowserAddressNavigator.NavEnvironment {
        override fun resolveRoot(browserPkg: String): BrowserAddressNavigator.NavNode? =
            resolveBrowserRoot(service, browserPkg)?.let(::AccessibilityNavNode)

        override fun isNonPageScreen(
            root: BrowserAddressNavigator.NavNode,
            browserPkg: String
        ): Boolean {
            val rawRoot = (root as? AccessibilityNavNode)?.raw ?: return false
            return BrowserUrlExtractor.isNonPageBrowserScreen(rawRoot, browserPkg)
        }

        override fun scheduleDelayed(delayMs: Long, block: () -> Unit) {
            mainHandler.postDelayed(block, delayMs)
        }

        override fun log(message: String) {
            Log.d("ChronosA11y", message)
        }

        /**
         * FX-1 r2: toque real via dispatchGesture. Não toca se um aviso do Chronos estiver por cima
         * (o toque cairia nele, não no navegador).
         */
        override fun tapAt(x: Int, y: Int): Boolean {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.N) return false
            if (isShowing) return false
            val path = android.graphics.Path().apply { moveTo(x.toFloat(), y.toFloat()) }
            val gesture = android.accessibilityservice.GestureDescription.Builder()
                .addStroke(android.accessibilityservice.GestureDescription.StrokeDescription(path, 0L, 50L))
                .build()
            return try {
                service.dispatchGesture(gesture, null, null)
            } catch (_: Throwable) {
                false
            }
        }
    }

    private fun updateViews(
        groupName: String,
        reason: String,
        timeUntilUnlock: String,
        badgeText: String,
        buttonText: String,
        hasActionService: Boolean,
        dismissButtonText: String
    ) {
        badgeView?.text = badgeText
        titleView?.text = groupName
        reasonView?.apply {
            if (reason.isEmpty()) {
                visibility = View.GONE
            } else {
                text = reason
                visibility = View.VISIBLE
            }
        }
        val unlock = unlockView
        if (unlock != null) {
            if (timeUntilUnlock.isEmpty()) {
                unlock.visibility = View.GONE
            } else {
                unlock.text = timeUntilUnlock
                unlock.visibility = View.VISIBLE
            }
        }
        homeButtonView?.text = buttonText
        dismissButtonView?.apply {
            text = dismissButtonText
            visibility = if (hasActionService) View.VISIBLE else View.GONE
        }
    }

    private fun buildOverlayView(
        service: AccessibilityService,
        groupName: String,
        reason: String,
        timeUntilUnlock: String,
        badgeText: String,
        buttonText: String,
        hasActionService: Boolean,
        dismissButtonText: String
    ): View {
        fun dp(value: Int): Int = TypedValue.applyDimension(
            TypedValue.COMPLEX_UNIT_DIP,
            value.toFloat(),
            service.resources.displayMetrics
        ).toInt()

        val root = object : FrameLayout(service) {
            override fun dispatchKeyEvent(event: KeyEvent): Boolean {
                if (event.keyCode == KeyEvent.KEYCODE_BACK && event.action == KeyEvent.ACTION_UP) {
                    handleDismiss(service)
                    return true
                }
                return super.dispatchKeyEvent(event)
            }
        }.apply {
            setBackgroundColor(Color.parseColor("#F50B0F17"))
            isFocusable = true
            isFocusableInTouchMode = true
            requestFocus()
            setPadding(dp(24), dp(32), dp(24), dp(32))
        }

        val card = LinearLayout(service).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER_HORIZONTAL
            setPadding(dp(24), dp(28), dp(24), dp(24))
            background = GradientDrawable().apply {
                setColor(Color.parseColor("#161B26"))
                cornerRadius = dp(20).toFloat()
                setStroke(dp(1), Color.parseColor("#2A3244"))
            }
        }

        val badge = TextView(service).apply {
            text = badgeText
            setTextColor(Color.parseColor("#FCA5A5"))
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
            typeface = Typeface.create(Typeface.DEFAULT, Typeface.BOLD)
            letterSpacing = 0.08f
            setPadding(dp(12), dp(6), dp(12), dp(6))
            background = GradientDrawable().apply {
                setColor(Color.parseColor("#33EF4444"))
                cornerRadius = dp(999).toFloat()
            }
        }
        badgeView = badge

        val title = TextView(service).apply {
            text = groupName
            setTextColor(Color.parseColor("#F8FAFC"))
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 22f)
            typeface = Typeface.create(Typeface.DEFAULT, Typeface.BOLD)
            gravity = Gravity.CENTER
        }
        titleView = title

        val reasonText = TextView(service).apply {
            text = reason
            setTextColor(Color.parseColor("#CBD5E1"))
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
            gravity = Gravity.CENTER
            setLineSpacing(0f, 1.25f)
            visibility = if (reason.isEmpty()) View.GONE else View.VISIBLE
        }
        reasonView = reasonText

        val unlockText = TextView(service).apply {
            text = timeUntilUnlock
            setTextColor(Color.parseColor("#93C5FD"))
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            typeface = Typeface.create(Typeface.DEFAULT, Typeface.BOLD)
            gravity = Gravity.CENTER
            setPadding(dp(14), dp(10), dp(14), dp(10))
            background = GradientDrawable().apply {
                setColor(Color.parseColor("#1E293B"))
                cornerRadius = dp(12).toFloat()
                setStroke(dp(1), Color.parseColor("#334155"))
            }
            visibility = if (timeUntilUnlock.isEmpty()) View.GONE else View.VISIBLE
        }
        unlockView = unlockText

        val homeButton = Button(service).apply {
            text = buttonText
            isAllCaps = false
            setTextColor(Color.WHITE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
            typeface = Typeface.create(Typeface.DEFAULT, Typeface.BOLD)
            setPadding(dp(20), dp(12), dp(20), dp(12))
            background = GradientDrawable().apply {
                setColor(Color.parseColor("#4F46E5"))
                cornerRadius = dp(12).toFloat()
            }
            setOnClickListener {
                val actionSvc = currentActionServiceId
                if (actionSvc != null) {
                    openFocusedBrowser(service, actionSvc)
                } else {
                    handleDismiss(service)
                }
            }
        }
        homeButtonView = homeButton

        val dismissButton = Button(service).apply {
            text = dismissButtonText
            isAllCaps = false
            setTextColor(Color.parseColor("#CBD5E1"))
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            setPadding(dp(20), dp(10), dp(20), dp(10))
            background = GradientDrawable().apply {
                setColor(Color.parseColor("#1E293B"))
                cornerRadius = dp(12).toFloat()
                setStroke(dp(1), Color.parseColor("#334155"))
            }
            visibility = if (hasActionService) View.VISIBLE else View.GONE
            setOnClickListener {
                handleDismiss(service)
            }
        }
        dismissButtonView = dismissButton

        card.addView(
            badge,
            LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            ).apply { bottomMargin = dp(16) }
        )
        card.addView(
            title,
            LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            ).apply { bottomMargin = dp(10) }
        )
        card.addView(
            reasonText,
            LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            ).apply { bottomMargin = dp(18) }
        )
        card.addView(
            unlockText,
            LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            ).apply { bottomMargin = dp(20) }
        )
        card.addView(
            homeButton,
            LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            )
        )
        card.addView(
            dismissButton,
            LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            ).apply { topMargin = dp(10) }
        )

        root.addView(
            card,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
                Gravity.CENTER
            )
        )
        return root
    }
}
