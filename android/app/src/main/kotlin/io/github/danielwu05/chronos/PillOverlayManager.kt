package io.github.danielwu05.chronos

import android.accessibilityservice.AccessibilityService
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.graphics.PixelFormat
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.text.TextUtils
import android.util.DisplayMetrics
import android.util.Log
import android.util.TypedValue
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.view.WindowManager
import android.widget.LinearLayout
import android.widget.TextView
import kotlin.math.hypot
import kotlin.math.roundToInt

class PillOverlayContainerView(context: Context) : LinearLayout(context) {
    override fun getAccessibilityClassName(): CharSequence =
        PillOverlayContainerView::class.java.name
}

object PillOverlayManager {
    private const val TAG = "ChronosPill"
    private const val LONG_PRESS_DISMISS_MS = 550L
    private val mainHandler = Handler(Looper.getMainLooper())

    private data class RuleState(
        val activityKey: String,
        val entityId: String,
        val displayName: String,
        val iconName: String?,
        val targetType: String,
        val remainingSeconds: Long,
        val dailyQuotaSeconds: Long,
        val isBlocked: Boolean
    )

    private data class QuotaNoticeState(
        val text: String,
        val level: String,
        val expiresAtUptimeMs: Long
    )

    @Volatile
    var isShowing: Boolean = false
        private set

    @Volatile
    var currentMode: PillDisplayMode = PillDisplayMode.HIDDEN
        private set

    @Volatile
    var isAppInForeground: Boolean = false
        private set

    private var configLoaded = false
    private var enabled = true
    private var alpha = 0.94f
    private var scale = 1.0f
    private var hideToEye = true
    private var hideWhenAppOpen = false
    private var uiStyle = ""
    private var themeMode = "dark"
    private var appInForeground = false

    private var activeRule: RuleState? = null
    private var shrunkToEye = false
    private var dismissedActivityKey: String? = null
    private var quotaNotice: QuotaNoticeState? = null
    private var lastNoticeSeq: Long = 0L

    private var overlayView: PillOverlayContainerView? = null
    private var activeWindowManager: WindowManager? = null
    private var windowParams: WindowManager.LayoutParams? = null
    private var ruleIconView: PillGlyphView? = null
    private var timeTextView: TextView? = null
    private var hideIconView: PillGlyphView? = null
    private var eyeIconView: PillGlyphView? = null
    private var builtScale: Float = -1f
    private var builtMode: PillDisplayMode = PillDisplayMode.HIDDEN

    private val noticeExpiryRunnable = Runnable {
        quotaNotice = null
        ChronosAccessibilityService.instance?.let { refreshOnMainThread(it) }
    }

    private fun ensureConfigLoaded(context: Context) {
        if (configLoaded) return
        val appCtx = context.applicationContext
        enabled = AndroidProtectionStateStore.isPillEnabled(appCtx)
        alpha = AndroidProtectionStateStore.getPillAlpha(appCtx)
        scale = AndroidProtectionStateStore.getPillScale(appCtx)
        hideToEye = AndroidProtectionStateStore.isPillHideToEye(appCtx)
        hideWhenAppOpen = AndroidProtectionStateStore.isPillHideWhenAppOpen(appCtx)
        uiStyle = AndroidProtectionStateStore.getPillUiStyle(appCtx)
        themeMode = AndroidProtectionStateStore.getPillThemeMode(appCtx)
        configLoaded = true
    }

    fun syncConfig(
        context: Context,
        enabled: Boolean,
        alpha: Float,
        scale: Float,
        hideToEye: Boolean,
        hideWhenAppOpen: Boolean? = null,
        uiStyle: String,
        themeMode: String
    ) {
        val appCtx = context.applicationContext
        AndroidProtectionStateStore.savePillConfig(
            context = appCtx,
            enabled = enabled,
            alpha = alpha,
            scale = scale,
            hideToEye = hideToEye,
            hideWhenAppOpen = hideWhenAppOpen,
            uiStyle = uiStyle,
            themeMode = themeMode
        )
        runOnMain {
            this.configLoaded = true
            this.enabled = enabled
            this.alpha = alpha.coerceIn(0.15f, 1.0f)
            this.scale = scale.coerceIn(0.70f, 1.60f)
            this.hideToEye = hideToEye
            if (hideWhenAppOpen != null) {
                this.hideWhenAppOpen = hideWhenAppOpen
            }
            this.uiStyle = uiStyle
            this.themeMode = themeMode
            if (!hideToEye) {
                this.shrunkToEye = false
            }
            if (!enabled) {
                this.shrunkToEye = false
                this.dismissedActivityKey = null
            }
            refreshOnMainThread(appCtx)
        }
    }

    fun setHideWhenAppOpen(context: Context, hide: Boolean) {
        val appCtx = context.applicationContext
        AndroidProtectionStateStore.setPillHideWhenAppOpen(appCtx, hide)
        runOnMain {
            ensureConfigLoaded(appCtx)
            hideWhenAppOpen = hide
            refreshOnMainThread(appCtx)
        }
    }

    fun setAppInForeground(context: Context, inForeground: Boolean) {
        val appCtx = context.applicationContext
        isAppInForeground = inForeground
        runOnMain {
            ensureConfigLoaded(appCtx)
            if (appInForeground != inForeground) {
                appInForeground = inForeground
                Log.d(TAG, "setAppInForeground=$inForeground hideWhenAppOpen=$hideWhenAppOpen")
                refreshOnMainThread(appCtx, reason = "appInForeground=$inForeground")
            }
        }
    }

    fun updateState(
        context: Context,
        active: Boolean,
        activityKey: String?,
        entityId: String?,
        displayName: String?,
        iconName: String?,
        targetType: String?,
        remainingSeconds: Long,
        dailyQuotaSeconds: Long,
        isBlocked: Boolean
    ) {
        val appCtx = context.applicationContext
        runOnMain {
            ensureConfigLoaded(appCtx)
            val cleanKey = activityKey?.trim()?.takeIf { it.isNotEmpty() }
            if (!active || cleanKey == null) {
                Log.d(TAG, "updateState CLEAR active=$active key=$activityKey (was=${activeRule?.activityKey})")
                activeRule = null
                refreshOnMainThread(appCtx, reason = "updateState_inactive")
                return@runOnMain
            }

            val prevKey = activeRule?.activityKey
            if (prevKey != cleanKey) {
                // Reappear automatically on the next app/site with a rule.
                if (dismissedActivityKey != null && dismissedActivityKey != cleanKey) {
                    dismissedActivityKey = null
                }
            }

            activeRule = RuleState(
                activityKey = cleanKey,
                entityId = entityId?.trim().orEmpty(),
                displayName = displayName?.trim().orEmpty(),
                iconName = iconName?.trim()?.takeIf { it.isNotEmpty() },
                targetType = targetType?.trim().orEmpty().ifEmpty { "APP" },
                remainingSeconds = remainingSeconds.coerceAtLeast(0L),
                dailyQuotaSeconds = dailyQuotaSeconds.coerceAtLeast(0L),
                isBlocked = isBlocked
            )
            refreshOnMainThread(appCtx, reason = "updateState($cleanKey,rem=$remainingSeconds)")
        }
    }

    fun showQuotaNotice(
        context: Context,
        displayName: String,
        kind: String,
        value: Long,
        level: String,
        seq: Long = 0L
    ) {
        val appCtx = context.applicationContext
        runOnMain {
            ensureConfigLoaded(appCtx)
            if (seq > 0L && seq <= lastNoticeSeq) {
                return@runOnMain
            }
            if (seq > 0L) {
                lastNoticeSeq = seq
            }
            val text = AndroidPillPolicy.formatQuotaNotice(displayName, kind, value)
            val expiresAt = SystemClock.uptimeMillis() + AndroidPillPolicy.QUOTA_NOTICE_DURATION_MS
            quotaNotice = QuotaNoticeState(text = text, level = level, expiresAtUptimeMs = expiresAt)
            mainHandler.removeCallbacks(noticeExpiryRunnable)
            mainHandler.postDelayed(noticeExpiryRunnable, AndroidPillPolicy.QUOTA_NOTICE_DURATION_MS)
            refreshOnMainThread(appCtx)
        }
    }

    fun resetPosition(context: Context) {
        val appCtx = context.applicationContext
        AndroidProtectionStateStore.clearPillPosition(appCtx)
        runOnMain {
            ensureConfigLoaded(appCtx)
            val view = overlayView
            val wm = activeWindowManager
            val params = windowParams
            if (view != null && wm != null && params != null && view.isAttachedToWindow) {
                val bounds = readScreenBounds(appCtx, wm)
                view.measure(View.MeasureSpec.UNSPECIFIED, View.MeasureSpec.UNSPECIFIED)
                val vw = view.measuredWidth.coerceAtLeast(1)
                val vh = view.measuredHeight.coerceAtLeast(1)
                val (nx, ny) = AndroidPillPolicy.defaultPosition(
                    viewWidth = vw,
                    viewHeight = vh,
                    screenWidth = bounds.width,
                    screenHeight = bounds.height,
                    marginPx = dp(appCtx, 16f),
                    topInsetPx = bounds.topInset,
                    bottomInsetPx = bounds.bottomInset
                )
                params.x = nx
                params.y = ny
                try {
                    wm.updateViewLayout(view, params)
                } catch (_: Throwable) {
                }
            }
        }
    }

    fun refresh(context: Context) {
        val appCtx = context.applicationContext
        runOnMain {
            ensureConfigLoaded(appCtx)
            refreshOnMainThread(appCtx)
        }
    }

    fun hide() {
        runOnMain {
            hideOnMainThread()
        }
    }

    private fun runOnMain(block: () -> Unit) {
        if (Looper.myLooper() == Looper.getMainLooper()) {
            block()
        } else {
            mainHandler.post(block)
        }
    }

    private fun refreshOnMainThread(context: Context, reason: String = "refresh") {
        val service = ChronosAccessibilityService.instance
        val rule = activeRule
        val nowMs = SystemClock.uptimeMillis()
        val activeNotice = quotaNotice?.takeIf { it.expiresAtUptimeMs > nowMs }
        if (quotaNotice != null && activeNotice == null) {
            quotaNotice = null
        }

        val a11yActive = service != null && ChronosAccessibilityService.isServiceConnected
        val blockShowing = BlockOverlayManager.isShowing
        val prevMode = currentMode
        val mode = AndroidPillPolicy.resolveVisibility(
            PillVisibilityInput(
                enabled = enabled,
                accessibilityActive = a11yActive,
                hasActiveRule = rule != null,
                blockOverlayShowing = blockShowing,
                hideWhenAppOpen = hideWhenAppOpen,
                appInForeground = appInForeground,
                hideToEye = hideToEye,
                shrunkToEye = shrunkToEye,
                currentActivityKey = rule?.activityKey,
                dismissedActivityKey = dismissedActivityKey
            )
        )
        currentMode = mode

        if (mode == PillDisplayMode.HIDDEN || service == null || rule == null) {
            val hideReason = when {
                !enabled -> "disabled"
                !a11yActive -> "a11y_inactive"
                blockShowing -> "block_overlay_showing"
                rule == null -> "no_active_rule"
                hideWhenAppOpen && appInForeground -> "hide_when_app_open"
                dismissedActivityKey == rule.activityKey -> "dismissed_by_user"
                else -> "hidden_policy"
            }
            if (isShowing || prevMode != PillDisplayMode.HIDDEN || reason == "updateState_inactive") {
                Log.d(TAG, "HIDE pill trigger=$reason cause=$hideReason prevMode=$prevMode")
            }
            hideOnMainThread(hideReason)
            return
        }

        val systemNight = (context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
            Configuration.UI_MODE_NIGHT_YES
        val palette = AndroidPillTheme.resolve(uiStyle, themeMode, systemNight)

        val needsRebuild = overlayView == null ||
            overlayView?.isAttachedToWindow != true ||
            builtMode != mode ||
            kotlin.math.abs(builtScale - scale) > 0.01f

        if (needsRebuild) {
            Log.d(TAG, "SHOW pill trigger=$reason mode=$mode key=${rule.activityKey} rem=${rule.remainingSeconds}")
            hideOverlayViewOnly()
            if (!createOverlayView(service, mode, palette, rule, activeNotice)) {
                currentMode = PillDisplayMode.HIDDEN
                isShowing = false
                return
            }
        } else {
            bindOverlayContent(service, mode, palette, rule, activeNotice)
            updateWindowPosition(service, anchorToSavedOrDefault = true)
        }
        isShowing = true
    }

    private fun createOverlayView(
        service: AccessibilityService,
        mode: PillDisplayMode,
        palette: AndroidPillPalette,
        rule: RuleState,
        notice: QuotaNoticeState?
    ): Boolean {
        return try {
            val wm = service.getSystemService(Context.WINDOW_SERVICE) as? WindowManager
                ?: return false
            val container = buildContainerView(service, mode)
            overlayView = container
            activeWindowManager = wm
            builtMode = mode
            builtScale = scale

            bindOverlayContent(service, mode, palette, rule, notice)

            container.measure(View.MeasureSpec.UNSPECIFIED, View.MeasureSpec.UNSPECIFIED)
            val vw = container.measuredWidth.coerceAtLeast(dp(service, 34f))
            val vh = container.measuredHeight.coerceAtLeast(dp(service, 34f))
            val bounds = readScreenBounds(service, wm)
            val saved = AndroidProtectionStateStore.getPillPosition(service)
            val (px, py) = if (saved != null) {
                AndroidPillPolicy.clampPosition(
                    x = saved.first,
                    y = saved.second,
                    viewWidth = vw,
                    viewHeight = vh,
                    screenWidth = bounds.width,
                    screenHeight = bounds.height,
                    marginPx = dp(service, 8f),
                    topInsetPx = bounds.topInset,
                    bottomInsetPx = bounds.bottomInset
                )
            } else {
                AndroidPillPolicy.defaultPosition(
                    viewWidth = vw,
                    viewHeight = vh,
                    screenWidth = bounds.width,
                    screenHeight = bounds.height,
                    marginPx = dp(service, 16f),
                    topInsetPx = bounds.topInset,
                    bottomInsetPx = bounds.bottomInset
                )
            }

            val params = WindowManager.LayoutParams(
                WindowManager.LayoutParams.WRAP_CONTENT,
                WindowManager.LayoutParams.WRAP_CONTENT,
                WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                    WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL or
                    WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
                PixelFormat.TRANSLUCENT
            ).apply {
                gravity = Gravity.TOP or Gravity.START
                x = px
                y = py
            }
            windowParams = params
            attachTouchBehavior(service, container, wm, params, mode)
            wm.addView(container, params)
            true
        } catch (t: Throwable) {
            Log.w(TAG, "Failed to show Android pill overlay", t)
            hideOnMainThread()
            false
        }
    }

    private fun buildContainerView(
        context: Context,
        mode: PillDisplayMode
    ): PillOverlayContainerView {
        val s = scale.coerceIn(0.70f, 1.60f)
        val container = PillOverlayContainerView(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            isClickable = true
            isFocusable = false
            elevation = dp(context, 6f).toFloat()
        }

        if (mode == PillDisplayMode.EYE) {
            val sizePx = dp(context, 36f * s)
            val eye = PillGlyphView(context).apply {
                this.mode = PillGlyphView.Mode.EYE_OPEN
            }
            val pad = dp(context, 9f * s)
            container.setPadding(pad, pad, pad, pad)
            container.addView(eye, LinearLayout.LayoutParams(sizePx - pad * 2, sizePx - pad * 2))
            eyeIconView = eye
            ruleIconView = null
            timeTextView = null
            hideIconView = null
        } else {
            val hPad = dp(context, 10f * s)
            val vPad = dp(context, 6f * s)
            container.setPadding(hPad, vPad, dp(context, 6f * s), vPad)

            val iconSize = dp(context, 17f * s)
            val ruleIcon = PillGlyphView(context).apply {
                this.mode = PillGlyphView.Mode.RULE_ICON
            }
            container.addView(
                ruleIcon,
                LinearLayout.LayoutParams(iconSize, iconSize).apply {
                    marginEnd = dp(context, 7f * s)
                }
            )

            val text = TextView(context).apply {
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 13.5f * s)
                typeface = Typeface.create(Typeface.MONOSPACE, Typeface.BOLD)
                fontFeatureSettings = "tnum"
                maxLines = 1
                ellipsize = TextUtils.TruncateAt.END
                maxWidth = dp(context, 190f * s)
            }
            container.addView(
                text,
                LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.WRAP_CONTENT,
                    LinearLayout.LayoutParams.WRAP_CONTENT
                ).apply {
                    marginEnd = dp(context, 6f * s)
                }
            )

            val hideSize = dp(context, 24f * s)
            val hidePad = dp(context, 4f * s)
            val hideIcon = PillGlyphView(context).apply {
                this.mode = PillGlyphView.Mode.EYE_HIDE
                setPadding(hidePad, hidePad, hidePad, hidePad)
            }
            container.addView(hideIcon, LinearLayout.LayoutParams(hideSize, hideSize))

            ruleIconView = ruleIcon
            timeTextView = text
            hideIconView = hideIcon
            eyeIconView = null
        }
        return container
    }

    private fun bindOverlayContent(
        context: Context,
        mode: PillDisplayMode,
        palette: AndroidPillPalette,
        rule: RuleState,
        notice: QuotaNoticeState?
    ) {
        val container = overlayView ?: return
        val urgency = if (notice != null) {
            AndroidPillPolicy.urgencyForNoticeLevel(notice.level)
        } else {
            AndroidPillPolicy.urgencyFor(
                remainingSeconds = rule.remainingSeconds,
                isBlocked = rule.isBlocked,
                dailyQuotaSeconds = rule.dailyQuotaSeconds
            )
        }
        val accent = AndroidPillTheme.accentColor(palette, urgency)
        val borderColor = if (notice != null) accent else palette.line
        val borderPx = dp(context, palette.borderWidthDp.coerceAtLeast(1f)).coerceAtLeast(1)

        val bgColor = AndroidPillTheme.withAlpha(palette.bg, alpha)
        val cornerPx = if (palette.radiusMdDp <= 0f) {
            0f
        } else if (mode == PillDisplayMode.EYE) {
            dp(context, 999f).toFloat()
        } else {
            dp(context, (palette.radiusMdDp * scale).coerceAtLeast(14f)).toFloat()
        }
        val bgDrawable = GradientDrawable().apply {
            setColor(bgColor)
            setStroke(borderPx, borderColor)
            cornerRadius = cornerPx
        }
        container.background = bgDrawable

        if (mode == PillDisplayMode.EYE) {
            eyeIconView?.glyphColor = if (notice != null) accent else palette.text
            return
        }

        ruleIconView?.apply {
            iconKind = AndroidPillPolicy.resolveIconKind(
                iconName = rule.iconName,
                targetType = rule.targetType,
                isBlocked = rule.isBlocked
            )
            glyphColor = accent
        }
        timeTextView?.apply {
            text = AndroidPillPolicy.formatDisplayText(
                remainingSeconds = rule.remainingSeconds,
                dailyQuotaSeconds = rule.dailyQuotaSeconds,
                isBlocked = rule.isBlocked,
                noticeText = notice?.text
            )
            setTextColor(if (notice != null) accent else palette.text)
        }
        hideIconView?.apply {
            this.mode = PillGlyphView.Mode.EYE_HIDE
            glyphColor = palette.muted
        }
    }

    private fun updateWindowPosition(context: Context, anchorToSavedOrDefault: Boolean) {
        val view = overlayView ?: return
        val wm = activeWindowManager ?: return
        val params = windowParams ?: return
        if (!view.isAttachedToWindow) return

        view.measure(View.MeasureSpec.UNSPECIFIED, View.MeasureSpec.UNSPECIFIED)
        val vw = view.measuredWidth.coerceAtLeast(1)
        val vh = view.measuredHeight.coerceAtLeast(1)
        val bounds = readScreenBounds(context, wm)

        val (nx, ny) = if (anchorToSavedOrDefault && AndroidProtectionStateStore.getPillPosition(context) == null) {
            AndroidPillPolicy.defaultPosition(
                viewWidth = vw,
                viewHeight = vh,
                screenWidth = bounds.width,
                screenHeight = bounds.height,
                marginPx = dp(context, 16f),
                topInsetPx = bounds.topInset,
                bottomInsetPx = bounds.bottomInset
            )
        } else {
            AndroidPillPolicy.clampPosition(
                x = params.x,
                y = params.y,
                viewWidth = vw,
                viewHeight = vh,
                screenWidth = bounds.width,
                screenHeight = bounds.height,
                marginPx = dp(context, 8f),
                topInsetPx = bounds.topInset,
                bottomInsetPx = bounds.bottomInset
            )
        }
        if (params.x != nx || params.y != ny) {
            params.x = nx
            params.y = ny
            try {
                wm.updateViewLayout(view, params)
            } catch (_: Throwable) {
            }
        }
    }

    private fun attachTouchBehavior(
        service: AccessibilityService,
        container: PillOverlayContainerView,
        wm: WindowManager,
        params: WindowManager.LayoutParams,
        mode: PillDisplayMode
    ) {
        val touchSlop = ViewConfiguration.get(service).scaledTouchSlop.toFloat()
        var downRawX = 0f
        var downRawY = 0f
        var startWinX = 0
        var startWinY = 0
        var isDragging = false
        var downInHideBtn = false
        var longPressed = false

        val longPressRunnable = Runnable {
            if (!isDragging && mode == PillDisplayMode.EYE) {
                longPressed = true
                shrunkToEye = false
                dismissedActivityKey = activeRule?.activityKey
                refreshOnMainThread(service)
            }
        }

        container.setOnTouchListener { view, event ->
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    downRawX = event.rawX
                    downRawY = event.rawY
                    startWinX = params.x
                    startWinY = params.y
                    isDragging = false
                    longPressed = false
                    val hideBtn = hideIconView
                    downInHideBtn = mode == PillDisplayMode.COMPACT &&
                        hideBtn != null &&
                        event.x >= (hideBtn.left - dp(service, 4f)).toFloat()
                    if (mode == PillDisplayMode.EYE) {
                        mainHandler.removeCallbacks(longPressRunnable)
                        mainHandler.postDelayed(longPressRunnable, LONG_PRESS_DISMISS_MS)
                    }
                    true
                }

                MotionEvent.ACTION_MOVE -> {
                    val dx = event.rawX - downRawX
                    val dy = event.rawY - downRawY
                    if (!isDragging && hypot(dx.toDouble(), dy.toDouble()) > touchSlop) {
                        isDragging = true
                        mainHandler.removeCallbacks(longPressRunnable)
                    }
                    if (isDragging) {
                        val bounds = readScreenBounds(service, wm)
                        val vw = view.width.coerceAtLeast(1)
                        val vh = view.height.coerceAtLeast(1)
                        val (cx, cy) = AndroidPillPolicy.clampPosition(
                            x = (startWinX + dx).roundToInt(),
                            y = (startWinY + dy).roundToInt(),
                            viewWidth = vw,
                            viewHeight = vh,
                            screenWidth = bounds.width,
                            screenHeight = bounds.height,
                            marginPx = dp(service, 8f),
                            topInsetPx = bounds.topInset,
                            bottomInsetPx = bounds.bottomInset
                        )
                        params.x = cx
                        params.y = cy
                        try {
                            wm.updateViewLayout(view, params)
                        } catch (_: Throwable) {
                        }
                    }
                    true
                }

                MotionEvent.ACTION_UP -> {
                    mainHandler.removeCallbacks(longPressRunnable)
                    if (isDragging) {
                        AndroidProtectionStateStore.savePillPosition(service, params.x, params.y)
                    } else if (!longPressed) {
                        if (mode == PillDisplayMode.EYE) {
                            shrunkToEye = false
                            refreshOnMainThread(service)
                        } else if (downInHideBtn) {
                            if (hideToEye) {
                                shrunkToEye = true
                            } else {
                                dismissedActivityKey = activeRule?.activityKey
                            }
                            refreshOnMainThread(service)
                        } else {
                            openChronosApp(service)
                        }
                    }
                    true
                }

                MotionEvent.ACTION_CANCEL -> {
                    mainHandler.removeCallbacks(longPressRunnable)
                    true
                }

                else -> false
            }
        }
    }

    private fun openChronosApp(context: Context) {
        try {
            val intent = Intent(context, MainActivity::class.java).apply {
                addFlags(
                    Intent.FLAG_ACTIVITY_NEW_TASK or
                        Intent.FLAG_ACTIVITY_SINGLE_TOP or
                        Intent.FLAG_ACTIVITY_CLEAR_TOP
                )
            }
            context.startActivity(intent)
        } catch (t: Throwable) {
            Log.w(TAG, "Failed to open Chronos from pill tap", t)
        }
    }

    private fun hideOnMainThread(reason: String = "unknown") {
        if (isShowing || overlayView != null) {
            Log.d(TAG, "hideOnMainThread reason=$reason")
        }
        currentMode = PillDisplayMode.HIDDEN
        isShowing = false
        hideOverlayViewOnly()
    }

    private fun hideOverlayViewOnly() {
        val view = overlayView
        val wm = activeWindowManager
        overlayView = null
        activeWindowManager = null
        windowParams = null
        ruleIconView = null
        timeTextView = null
        hideIconView = null
        eyeIconView = null
        builtMode = PillDisplayMode.HIDDEN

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
    }

    private data class ScreenBounds(
        val width: Int,
        val height: Int,
        val topInset: Int,
        val bottomInset: Int
    )

    private fun readScreenBounds(context: Context, wm: WindowManager): ScreenBounds {
        val topDefault = dp(context, 32f)
        val bottomDefault = dp(context, 56f)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val metrics = wm.currentWindowMetrics
            val b = metrics.bounds
            val insets = metrics.windowInsets.getInsetsIgnoringVisibility(
                android.view.WindowInsets.Type.systemBars()
            )
            return ScreenBounds(
                width = b.width(),
                height = b.height(),
                topInset = insets.top.coerceAtLeast(topDefault),
                bottomInset = (insets.bottom + dp(context, 16f)).coerceAtLeast(bottomDefault)
            )
        }
        val dm = DisplayMetrics()
        @Suppress("DEPRECATION")
        wm.defaultDisplay?.getRealMetrics(dm)
        return ScreenBounds(
            width = if (dm.widthPixels > 0) dm.widthPixels else context.resources.displayMetrics.widthPixels,
            height = if (dm.heightPixels > 0) dm.heightPixels else context.resources.displayMetrics.heightPixels,
            topInset = topDefault,
            bottomInset = bottomDefault
        )
    }

    private fun dp(context: Context, value: Float): Int {
        return TypedValue.applyDimension(
            TypedValue.COMPLEX_UNIT_DIP,
            value,
            context.resources.displayMetrics
        ).roundToInt()
    }
}
