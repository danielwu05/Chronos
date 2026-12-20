package io.github.danielwu05.chronos

import android.Manifest
import android.app.admin.DevicePolicyManager
import android.content.ComponentName
import android.content.Context
import android.content.pm.PackageManager
import android.provider.Settings
import android.util.Log
import androidx.core.content.ContextCompat

/**
 * Abstraction over Android system settings & Accessibility overlay for grayscale
 * so controller logic can be unit-tested on the JVM.
 */
interface GrayscaleGateway {
    fun hasWriteSecureSettings(): Boolean
    fun isDeviceOwnerApp(): Boolean
    fun isAccessibilityActive(): Boolean
    fun readDaltonizerEnabled(): Int?
    fun readDaltonizerMode(): Int?
    fun writeDaltonizer(enabled: Int, mode: Int): Boolean
    fun showOverlay(intensity: Double): Boolean
    fun hideOverlay(): Boolean
    fun readSavedPrevious(): Pair<Int, Int>?
    fun savePrevious(enabled: Int, mode: Int)
    fun clearSavedPrevious()
}

class AndroidGrayscaleGateway(context: Context) : GrayscaleGateway {
    private val appContext = context.applicationContext
    private val prefs = appContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    override fun hasWriteSecureSettings(): Boolean {
        return ContextCompat.checkSelfPermission(
            appContext,
            Manifest.permission.WRITE_SECURE_SETTINGS
        ) == PackageManager.PERMISSION_GRANTED
    }

    override fun isDeviceOwnerApp(): Boolean =
        ChronosDeviceAdminReceiver.isDeviceOwnerApp(appContext)

    override fun isAccessibilityActive(): Boolean =
        ChronosAccessibilityService.isAccessibilityActive(appContext)

    override fun readDaltonizerEnabled(): Int? {
        return try {
            Settings.Secure.getInt(appContext.contentResolver, KEY_DALTONIZER_ENABLED)
        } catch (_: Throwable) {
            null
        }
    }

    override fun readDaltonizerMode(): Int? {
        return try {
            Settings.Secure.getInt(appContext.contentResolver, KEY_DALTONIZER_MODE)
        } catch (_: Throwable) {
            null
        }
    }

    override fun writeDaltonizer(enabled: Int, mode: Int): Boolean {
        val cr = appContext.contentResolver
        try {
            val ok1 = Settings.Secure.putInt(cr, KEY_DALTONIZER_ENABLED, enabled)
            val ok2 = Settings.Secure.putInt(cr, KEY_DALTONIZER_MODE, mode)
            if (ok1 && ok2 &&
                readDaltonizerEnabled() == enabled &&
                readDaltonizerMode() == mode
            ) {
                return true
            }
        } catch (_: Throwable) {
        }

        if (isDeviceOwnerApp()) {
            try {
                val dpm = appContext.getSystemService(Context.DEVICE_POLICY_SERVICE) as? DevicePolicyManager
                val admin: ComponentName = ChronosDeviceAdminReceiver.componentName(appContext)
                if (dpm != null) {
                    dpm.setSecureSetting(admin, KEY_DALTONIZER_ENABLED, enabled.toString())
                    dpm.setSecureSetting(admin, KEY_DALTONIZER_MODE, mode.toString())
                    if (readDaltonizerEnabled() == enabled && readDaltonizerMode() == mode) {
                        return true
                    }
                }
            } catch (t: Throwable) {
                Log.w(TAG, "DevicePolicyManager.setSecureSetting failed for daltonizer", t)
            }
        }
        return false
    }

    override fun showOverlay(intensity: Double): Boolean = GrayscaleOverlayManager.show(intensity)

    override fun hideOverlay(): Boolean = GrayscaleOverlayManager.hide()

    override fun readSavedPrevious(): Pair<Int, Int>? {
        if (!prefs.getBoolean(PREF_HAS_SAVED, false)) return null
        return prefs.getInt(PREF_PREV_ENABLED, 0) to prefs.getInt(PREF_PREV_MODE, -1)
    }

    override fun savePrevious(enabled: Int, mode: Int) {
        prefs.edit()
            .putBoolean(PREF_HAS_SAVED, true)
            .putInt(PREF_PREV_ENABLED, enabled)
            .putInt(PREF_PREV_MODE, mode)
            .apply()
    }

    override fun clearSavedPrevious() {
        prefs.edit()
            .remove(PREF_HAS_SAVED)
            .remove(PREF_PREV_ENABLED)
            .remove(PREF_PREV_MODE)
            .apply()
    }

    companion object {
        private const val TAG = "ChronosGrayscale"
        private const val PREFS_NAME = "chronos_grayscale_prefs"
        private const val PREF_HAS_SAVED = "has_saved_prev"
        private const val PREF_PREV_ENABLED = "prev_daltonizer_enabled"
        private const val PREF_PREV_MODE = "prev_daltonizer_mode"
        const val KEY_DALTONIZER_ENABLED = "accessibility_display_daltonizer_enabled"
        const val KEY_DALTONIZER_MODE = "accessibility_display_daltonizer"
    }
}

/**
 * Applies whole-screen grayscale on Android:
 * - With Device Owner or `WRITE_SECURE_SETTINGS`: toggles `accessibility_display_daltonizer`
 *   to monochromacy (`0`) and restores the previous user setting when cleared.
 * - Otherwise: falls back to a semi-transparent gray Accessibility overlay approximation.
 */
object AndroidGrayscaleController {
    const val DALTONIZER_MONOCHROMACY = 0
    const val MODE_DALTONIZER = "daltonizer"
    const val MODE_OVERLAY = "overlay"
    const val MODE_UNAVAILABLE = "unavailable"
    const val MODE_OFF = "off"

    data class GrayscaleStatus(
        val mode: String,
        val isApproximation: Boolean,
        val hasWriteSecureSettings: Boolean,
        val isDeviceOwner: Boolean,
        val accessibilityActive: Boolean
    ) {
        fun toMap(): Map<String, Any> = mapOf(
            "mode" to mode,
            "isApproximation" to isApproximation,
            "hasWriteSecureSettings" to hasWriteSecureSettings,
            "isDeviceOwner" to isDeviceOwner,
            "accessibilityActive" to accessibilityActive
        )
    }

    fun getStatus(gateway: GrayscaleGateway): GrayscaleStatus {
        val writeSecure = gateway.hasWriteSecureSettings()
        val deviceOwner = gateway.isDeviceOwnerApp()
        val a11y = gateway.isAccessibilityActive()
        val canSystemDaltonizer = writeSecure || deviceOwner
        val mode = when {
            canSystemDaltonizer -> MODE_DALTONIZER
            a11y -> MODE_OVERLAY
            else -> MODE_UNAVAILABLE
        }
        return GrayscaleStatus(
            mode = mode,
            isApproximation = !canSystemDaltonizer,
            hasWriteSecureSettings = writeSecure,
            isDeviceOwner = deviceOwner,
            accessibilityActive = a11y
        )
    }

    fun apply(gateway: GrayscaleGateway, intensity: Double): String {
        val clamped = if (intensity.isNaN()) 0.0 else intensity.coerceIn(0.0, 1.0)
        if (clamped <= 0.001) {
            return clear(gateway)
        }

        val canSystemDaltonizer = gateway.hasWriteSecureSettings() || gateway.isDeviceOwnerApp()
        if (canSystemDaltonizer) {
            if (gateway.readSavedPrevious() == null) {
                val prevEnabled = gateway.readDaltonizerEnabled() ?: 0
                val prevMode = gateway.readDaltonizerMode() ?: -1
                gateway.savePrevious(prevEnabled, prevMode)
            }
            if (gateway.writeDaltonizer(1, DALTONIZER_MONOCHROMACY)) {
                gateway.hideOverlay()
                return MODE_DALTONIZER
            }
        }

        if (gateway.isAccessibilityActive() && gateway.showOverlay(clamped)) {
            return MODE_OVERLAY
        }
        return MODE_UNAVAILABLE
    }

    fun clear(gateway: GrayscaleGateway): String {
        gateway.hideOverlay()
        val saved = gateway.readSavedPrevious()
        if (saved != null) {
            gateway.writeDaltonizer(saved.first, saved.second)
            gateway.clearSavedPrevious()
        }
        return MODE_OFF
    }
}
