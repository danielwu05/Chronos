package io.github.danielwu05.chronos

import android.accessibilityservice.AccessibilityService
import android.content.Context
import android.graphics.Color
import android.graphics.PixelFormat
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.Gravity
import android.view.View
import android.view.WindowManager
import kotlin.math.roundToInt

/**
 * Fallback whole-screen grayscale approximation via a non-interactive,
 * semi-transparent neutral-gray [WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY]
 * when Device Owner and `WRITE_SECURE_SETTINGS` are unavailable.
 */
object GrayscaleOverlayManager {
    private const val TAG = "ChronosGrayscale"
    private const val MAX_ALPHA = 135
    private const val MIN_ALPHA = 12
    private val mainHandler = Handler(Looper.getMainLooper())

    @Volatile
    var isShowing: Boolean = false
        private set

    private var overlayView: View? = null
    private var activeWindowManager: WindowManager? = null

    fun show(intensity: Double): Boolean {
        val service = ChronosAccessibilityService.instance ?: return false
        val clamped = if (intensity.isNaN()) 0.0 else intensity.coerceIn(0.0, 1.0)
        if (clamped <= 0.001) {
            return hide()
        }
        val action = { showOnMainThread(service, clamped) }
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

    private fun colorForIntensity(intensity: Double): Int {
        val alpha = (intensity * MAX_ALPHA).roundToInt().coerceIn(MIN_ALPHA, MAX_ALPHA)
        return Color.argb(alpha, 128, 128, 128)
    }

    private fun showOnMainThread(service: AccessibilityService, intensity: Double): Boolean {
        val color = colorForIntensity(intensity)
        val existing = overlayView
        if (existing != null && existing.isAttachedToWindow) {
            existing.setBackgroundColor(color)
            isShowing = true
            return true
        }
        if (existing != null) {
            hideOnMainThread()
        }

        return try {
            val wm = service.getSystemService(Context.WINDOW_SERVICE) as? WindowManager
                ?: return false
            val view = View(service).apply {
                setBackgroundColor(color)
                isClickable = false
                isFocusable = false
            }
            val params = WindowManager.LayoutParams(
                WindowManager.LayoutParams.MATCH_PARENT,
                WindowManager.LayoutParams.MATCH_PARENT,
                WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                    WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE or
                    WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN or
                    WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS,
                PixelFormat.TRANSLUCENT
            ).apply {
                gravity = Gravity.CENTER
            }
            wm.addView(view, params)
            overlayView = view
            activeWindowManager = wm
            isShowing = true
            true
        } catch (t: Throwable) {
            Log.w(TAG, "Failed to show grayscale overlay", t)
            overlayView = null
            activeWindowManager = null
            isShowing = false
            false
        }
    }

    private fun hideOnMainThread(): Boolean {
        val view = overlayView
        val wm = activeWindowManager
        overlayView = null
        activeWindowManager = null
        isShowing = false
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
}
