package io.github.danielwu05.chronos

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AndroidGrayscaleControllerTest {

    private class FakeGrayscaleGateway(
        var writeSecure: Boolean = false,
        var deviceOwner: Boolean = false,
        var a11yActive: Boolean = false,
        var daltonizerEnabled: Int? = 0,
        var daltonizerMode: Int? = -1,
        var allowDaltonizerWrite: Boolean = true,
        var overlayShownIntensity: Double? = null
    ) : GrayscaleGateway {
        var savedPrev: Pair<Int, Int>? = null
        var hideCount: Int = 0
        var writeCalls: Int = 0

        override fun hasWriteSecureSettings(): Boolean = writeSecure
        override fun isDeviceOwnerApp(): Boolean = deviceOwner
        override fun isAccessibilityActive(): Boolean = a11yActive
        override fun readDaltonizerEnabled(): Int? = daltonizerEnabled
        override fun readDaltonizerMode(): Int? = daltonizerMode

        override fun writeDaltonizer(enabled: Int, mode: Int): Boolean {
            writeCalls++
            if (!allowDaltonizerWrite) return false
            daltonizerEnabled = enabled
            daltonizerMode = mode
            return true
        }

        override fun showOverlay(intensity: Double): Boolean {
            if (!a11yActive) return false
            overlayShownIntensity = intensity
            return true
        }

        override fun hideOverlay(): Boolean {
            hideCount++
            overlayShownIntensity = null
            return true
        }

        override fun readSavedPrevious(): Pair<Int, Int>? = savedPrev
        override fun savePrevious(enabled: Int, mode: Int) {
            savedPrev = enabled to mode
        }

        override fun clearSavedPrevious() {
            savedPrev = null
        }
    }

    @Test
    fun statusReflectsDaltonizerVsOverlayApproximationVsUnavailable() {
        val gwWriteSecure = FakeGrayscaleGateway(writeSecure = true, a11yActive = true)
        val s1 = AndroidGrayscaleController.getStatus(gwWriteSecure)
        assertEquals(AndroidGrayscaleController.MODE_DALTONIZER, s1.mode)
        assertFalse(s1.isApproximation)

        val gwOwner = FakeGrayscaleGateway(deviceOwner = true, a11yActive = false)
        val s2 = AndroidGrayscaleController.getStatus(gwOwner)
        assertEquals(AndroidGrayscaleController.MODE_DALTONIZER, s2.mode)
        assertFalse(s2.isApproximation)

        val gwA11yOnly = FakeGrayscaleGateway(a11yActive = true)
        val s3 = AndroidGrayscaleController.getStatus(gwA11yOnly)
        assertEquals(AndroidGrayscaleController.MODE_OVERLAY, s3.mode)
        assertTrue(s3.isApproximation)

        val gwNone = FakeGrayscaleGateway()
        val s4 = AndroidGrayscaleController.getStatus(gwNone)
        assertEquals(AndroidGrayscaleController.MODE_UNAVAILABLE, s4.mode)
        assertTrue(s4.isApproximation)
    }

    @Test
    fun applyWithWriteSecureSettingsUsesDaltonizerAndRestoresPreviousOnClear() {
        val gw = FakeGrayscaleGateway(
            writeSecure = true,
            a11yActive = true,
            daltonizerEnabled = 0,
            daltonizerMode = 12
        )

        val mode = AndroidGrayscaleController.apply(gw, 0.75)
        assertEquals(AndroidGrayscaleController.MODE_DALTONIZER, mode)
        assertEquals(1, gw.daltonizerEnabled)
        assertEquals(AndroidGrayscaleController.DALTONIZER_MONOCHROMACY, gw.daltonizerMode)
        assertEquals(0 to 12, gw.savedPrev)
        assertEquals(null, gw.overlayShownIntensity)

        // Second apply must not overwrite saved previous setting with Chronos's own (1, 0).
        AndroidGrayscaleController.apply(gw, 1.0)
        assertEquals(0 to 12, gw.savedPrev)

        // Clear restores user's previous setting.
        val clearResult = AndroidGrayscaleController.clear(gw)
        assertEquals(AndroidGrayscaleController.MODE_OFF, clearResult)
        assertEquals(0, gw.daltonizerEnabled)
        assertEquals(12, gw.daltonizerMode)
        assertEquals(null, gw.savedPrev)
    }

    @Test
    fun applyWithoutSystemPermissionFallsBackToAccessibilityGrayOverlay() {
        val gw = FakeGrayscaleGateway(
            writeSecure = false,
            deviceOwner = false,
            a11yActive = true
        )

        val mode = AndroidGrayscaleController.apply(gw, 0.5)
        assertEquals(AndroidGrayscaleController.MODE_OVERLAY, mode)
        assertEquals(0.5, gw.overlayShownIntensity!!, 0.0001)
        assertEquals(0, gw.writeCalls)

        // Setting intensity to 0.0 clears the overlay.
        val clearMode = AndroidGrayscaleController.apply(gw, 0.0)
        assertEquals(AndroidGrayscaleController.MODE_OFF, clearMode)
        assertEquals(null, gw.overlayShownIntensity)
        assertTrue(gw.hideCount >= 1)
    }

    @Test
    fun deviceOwnerFallsBackToOverlayIfSecureSettingRejectedByRom() {
        val gw = FakeGrayscaleGateway(
            deviceOwner = true,
            a11yActive = true,
            allowDaltonizerWrite = false
        )

        val mode = AndroidGrayscaleController.apply(gw, 1.0)
        assertEquals(AndroidGrayscaleController.MODE_OVERLAY, mode)
        assertEquals(1.0, gw.overlayShownIntensity!!, 0.0001)
    }
}
