package io.github.danielwu05.chronos

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class AndroidPillPolicyTest {

    @Test
    fun formatRemainingFormatsMinutesAndHours() {
        assertEquals("00:00", AndroidPillPolicy.formatRemaining(-5))
        assertEquals("00:00", AndroidPillPolicy.formatRemaining(0))
        assertEquals("00:45", AndroidPillPolicy.formatRemaining(45))
        assertEquals("05:00", AndroidPillPolicy.formatRemaining(300))
        assertEquals("59:59", AndroidPillPolicy.formatRemaining(3599))
        assertEquals("1:00:00", AndroidPillPolicy.formatRemaining(3600))
        assertEquals("1:05:09", AndroidPillPolicy.formatRemaining(3909))
    }

    @Test
    fun formatDisplayTextPrefersNoticeAndHandlesBlockedOrZeroQuota() {
        assertEquals(
            "YouTube · 80%",
            AndroidPillPolicy.formatDisplayText(
                remainingSeconds = 600,
                dailyQuotaSeconds = 3600,
                isBlocked = false,
                noticeText = "YouTube · 80%"
            )
        )
        assertEquals(
            "00:00",
            AndroidPillPolicy.formatDisplayText(
                remainingSeconds = 600,
                dailyQuotaSeconds = 3600,
                isBlocked = true,
                noticeText = null
            )
        )
        assertEquals(
            "--:--",
            AndroidPillPolicy.formatDisplayText(
                remainingSeconds = 0,
                dailyQuotaSeconds = 0,
                isBlocked = false,
                noticeText = null
            )
        )
        assertEquals(
            "23:41",
            AndroidPillPolicy.formatDisplayText(
                remainingSeconds = 23 * 60 + 41,
                dailyQuotaSeconds = 3600,
                isBlocked = false,
                noticeText = null
            )
        )
    }

    @Test
    fun formatQuotaNoticeFormatsPercentAndMinutesAndTruncatesLongNames() {
        assertEquals(
            "YouTube · 80%",
            AndroidPillPolicy.formatQuotaNotice("YouTube", "percent", 80)
        )
        assertEquals(
            "Focus · 5m",
            AndroidPillPolicy.formatQuotaNotice("Focus", "minutes", 5)
        )
        val longNotice = AndroidPillPolicy.formatQuotaNotice("VeryLongGroupNameHere", "percent", 95)
        assertTrue(longNotice.contains("… · 95%"))
    }

    @Test
    fun urgencyMatchesDesktopThresholds() {
        assertEquals(PillUrgency.NORMAL, AndroidPillPolicy.urgencyFor(600, isBlocked = false, dailyQuotaSeconds = 3600))
        assertEquals(PillUrgency.WARNING, AndroidPillPolicy.urgencyFor(599, isBlocked = false, dailyQuotaSeconds = 3600))
        assertEquals(PillUrgency.WARNING, AndroidPillPolicy.urgencyFor(120, isBlocked = false, dailyQuotaSeconds = 3600))
        assertEquals(PillUrgency.DANGER, AndroidPillPolicy.urgencyFor(119, isBlocked = false, dailyQuotaSeconds = 3600))
        assertEquals(PillUrgency.DANGER, AndroidPillPolicy.urgencyFor(0, isBlocked = false, dailyQuotaSeconds = 3600))
        assertEquals(PillUrgency.DANGER, AndroidPillPolicy.urgencyFor(1800, isBlocked = true, dailyQuotaSeconds = 3600))
        assertEquals(PillUrgency.NORMAL, AndroidPillPolicy.urgencyFor(0, isBlocked = false, dailyQuotaSeconds = 0))

        assertEquals(PillUrgency.DANGER, AndroidPillPolicy.urgencyForNoticeLevel("danger"))
        assertEquals(PillUrgency.WARNING, AndroidPillPolicy.urgencyForNoticeLevel("warning"))
        assertEquals(PillUrgency.NORMAL, AndroidPillPolicy.urgencyForNoticeLevel("info"))
    }

    @Test
    fun visibilityHidesWhenDisabledNoRuleOverlayOpenOrAppInForeground() {
        val base = PillVisibilityInput(
            enabled = true,
            accessibilityActive = true,
            hasActiveRule = true,
            blockOverlayShowing = false,
            hideWhenAppOpen = false,
            appInForeground = false,
            hideToEye = true,
            shrunkToEye = false,
            currentActivityKey = "app:com.instagram.android",
            dismissedActivityKey = null
        )

        assertEquals(PillDisplayMode.COMPACT, AndroidPillPolicy.resolveVisibility(base))
        assertEquals(PillDisplayMode.HIDDEN, AndroidPillPolicy.resolveVisibility(base.copy(enabled = false)))
        assertEquals(PillDisplayMode.HIDDEN, AndroidPillPolicy.resolveVisibility(base.copy(accessibilityActive = false)))
        assertEquals(PillDisplayMode.HIDDEN, AndroidPillPolicy.resolveVisibility(base.copy(hasActiveRule = false)))
        assertEquals(PillDisplayMode.HIDDEN, AndroidPillPolicy.resolveVisibility(base.copy(blockOverlayShowing = true)))
        assertEquals(PillDisplayMode.HIDDEN, AndroidPillPolicy.resolveVisibility(base.copy(currentActivityKey = "")))
    }

    @Test
    fun visibilityRespectsHideWhenAppOpenAndDismissalUntilNextRule() {
        val base = PillVisibilityInput(
            enabled = true,
            accessibilityActive = true,
            hasActiveRule = true,
            blockOverlayShowing = false,
            hideWhenAppOpen = false,
            appInForeground = true,
            hideToEye = true,
            shrunkToEye = false,
            currentActivityKey = "app:com.instagram.android",
            dismissedActivityKey = null
        )

        // When hideWhenAppOpen is false, appInForeground does not hide a ruled foreground state
        assertEquals(PillDisplayMode.COMPACT, AndroidPillPolicy.resolveVisibility(base))

        // When hideWhenAppOpen is true, appInForeground hides the pill
        assertEquals(
            PillDisplayMode.HIDDEN,
            AndroidPillPolicy.resolveVisibility(base.copy(hideWhenAppOpen = true, appInForeground = true))
        )
        assertEquals(
            PillDisplayMode.COMPACT,
            AndroidPillPolicy.resolveVisibility(base.copy(hideWhenAppOpen = true, appInForeground = false))
        )

        // Dismissed for the current app stays hidden, then reappears on the next app/site with a rule
        assertEquals(
            PillDisplayMode.HIDDEN,
            AndroidPillPolicy.resolveVisibility(
                base.copy(
                    appInForeground = false,
                    dismissedActivityKey = "app:com.instagram.android"
                )
            )
        )
        assertEquals(
            PillDisplayMode.COMPACT,
            AndroidPillPolicy.resolveVisibility(
                base.copy(
                    appInForeground = false,
                    currentActivityKey = "site:youtube.com",
                    dismissedActivityKey = "app:com.instagram.android"
                )
            )
        )
    }

    @Test
    fun visibilitySupportsEyeModeOnlyWhenHideToEyeEnabled() {
        val base = PillVisibilityInput(
            enabled = true,
            accessibilityActive = true,
            hasActiveRule = true,
            blockOverlayShowing = false,
            hideWhenAppOpen = false,
            appInForeground = false,
            hideToEye = true,
            shrunkToEye = true,
            currentActivityKey = "app:com.android.chrome",
            dismissedActivityKey = null
        )

        assertEquals(PillDisplayMode.EYE, AndroidPillPolicy.resolveVisibility(base))
        assertEquals(PillDisplayMode.COMPACT, AndroidPillPolicy.resolveVisibility(base.copy(hideToEye = false)))
    }

    @Test
    fun iconResolutionSupportsCanonicalLegacyAndFallbacks() {
        assertEquals(PillIconKind.GAME, AndroidPillPolicy.resolveIconKind("sports_esports", "GROUP"))
        assertEquals(PillIconKind.FILM, AndroidPillPolicy.resolveIconKind("movie", "GROUP"))
        assertEquals(PillIconKind.GRADUATION, AndroidPillPolicy.resolveIconKind("graduationCap", "APP"))
        assertEquals(PillIconKind.GLOBE, AndroidPillPolicy.resolveIconKind(null, "SITE"))
        assertEquals(PillIconKind.STACK, AndroidPillPolicy.resolveIconKind(null, "GROUP"))
        assertEquals(PillIconKind.SEARCH, AndroidPillPolicy.resolveIconKind(null, "KEYWORD"))
        assertEquals(PillIconKind.GAME, AndroidPillPolicy.resolveIconKind(null, "APP"))
        assertEquals(PillIconKind.PROHIBIT, AndroidPillPolicy.resolveIconKind("graduationCap", "GROUP", isBlocked = true))
    }

    @Test
    fun positionClampAndDefaultStayWithinScreenBounds() {
        val (dx, dy) = AndroidPillPolicy.defaultPosition(
            viewWidth = 200,
            viewHeight = 80,
            screenWidth = 1080,
            screenHeight = 2400,
            marginPx = 32,
            topInsetPx = 80,
            bottomInsetPx = 120
        )
        assertEquals(1080 - 200 - 32, dx)
        assertEquals(2400 - 80 - 120, dy)

        val (cx, cy) = AndroidPillPolicy.clampPosition(
            x = -100,
            y = 5000,
            viewWidth = 200,
            viewHeight = 80,
            screenWidth = 1080,
            screenHeight = 2400,
            marginPx = 32,
            topInsetPx = 80,
            bottomInsetPx = 120
        )
        assertEquals(32, cx)
        assertEquals(2400 - 80 - 120, cy)
    }

    @Test
    fun themePalettesFollowStyleAndBrightness() {
        val slateLight = AndroidPillTheme.resolve("minimalSlate", "light", systemNightMode = true)
        val slateDark = AndroidPillTheme.resolve("minimalSlate", "dark", systemNightMode = false)
        assertNotEquals(slateLight.bg, slateDark.bg)
        assertEquals(0xFFFAFAFB.toInt(), slateLight.bg)
        assertEquals(0xFF0B0C0E.toInt(), slateDark.bg)

        val sysLight = AndroidPillTheme.resolve("aurora", "system", systemNightMode = false)
        val sysDark = AndroidPillTheme.resolve("aurora", "system", systemNightMode = true)
        assertEquals(0xFFF3F4FC.toInt(), sysLight.bg)
        assertEquals(0xFF070B1A.toInt(), sysDark.bg)

        val brutalist = AndroidPillTheme.resolve("brutalist", "dark", systemNightMode = false)
        assertEquals(0f, brutalist.radiusMdDp, 0.01f)
    }

    @Test
    fun accessibilityPackageFilterIgnoresOwnOverlayEventsWithoutHidingMainActivity() {
        val ownPkg = "io.github.danielwu05.chronos"

        // Regression test: TYPE_WINDOW_STATE_CHANGED from the pill TYPE_ACCESSIBILITY_OVERLAY
        // arrives as android.widget.LinearLayout (winType=4) while MainActivity is paused.
        assertTrue(
            AndroidPillPolicy.shouldIgnoreAccessibilityPackage(
                eventPackage = ownPkg,
                ownPackage = ownPkg,
                eventClassName = "android.widget.LinearLayout",
                windowType = AndroidPillPolicy.ACCESSIBILITY_OVERLAY_WINDOW_TYPE,
                mainActivityInForeground = false,
                blockOverlayShowing = false
            )
        )

        // Same overlay event when event.source is null (windowType=null) while MainActivity is paused.
        assertTrue(
            AndroidPillPolicy.shouldIgnoreAccessibilityPackage(
                eventPackage = ownPkg,
                ownPackage = ownPkg,
                eventClassName = "android.widget.LinearLayout",
                windowType = null,
                mainActivityInForeground = false,
                blockOverlayShowing = false
            )
        )

        // PillOverlayContainerView class is always ignored, even if MainActivity is transitioning.
        assertTrue(
            AndroidPillPolicy.shouldIgnoreAccessibilityPackage(
                eventPackage = ownPkg,
                ownPackage = ownPkg,
                eventClassName = "$ownPkg.PillOverlayContainerView",
                windowType = null,
                mainActivityInForeground = true,
                blockOverlayShowing = false
            )
        )

        // Accessibility overlay window type is always ignored even if MainActivity is in foreground.
        assertTrue(
            AndroidPillPolicy.shouldIgnoreAccessibilityPackage(
                eventPackage = ownPkg,
                ownPackage = ownPkg,
                eventClassName = "android.view.View",
                windowType = AndroidPillPolicy.ACCESSIBILITY_OVERLAY_WINDOW_TYPE,
                mainActivityInForeground = true,
                blockOverlayShowing = false
            )
        )

        // Tapping the pill opens MainActivity: MainActivity window must NOT be ignored even
        // if the event arrives right before onResume updates mainActivityInForeground.
        assertFalse(
            AndroidPillPolicy.shouldIgnoreAccessibilityPackage(
                eventPackage = ownPkg,
                ownPackage = ownPkg,
                eventClassName = "$ownPkg.MainActivity",
                windowType = 1,
                mainActivityInForeground = false,
                blockOverlayShowing = false
            )
        )

        // Once MainActivity is resumed, normal Chronos windows are not ignored.
        assertFalse(
            AndroidPillPolicy.shouldIgnoreAccessibilityPackage(
                eventPackage = ownPkg,
                ownPackage = ownPkg,
                eventClassName = "android.widget.FrameLayout",
                windowType = 1,
                mainActivityInForeground = true,
                blockOverlayShowing = false
            )
        )

        // Ruled third-party apps are never ignored by this filter.
        assertFalse(
            AndroidPillPolicy.shouldIgnoreAccessibilityPackage(
                eventPackage = "com.google.android.deskclock",
                ownPackage = ownPkg,
                eventClassName = "com.android.deskclock.DeskClock",
                windowType = 1,
                mainActivityInForeground = false,
                blockOverlayShowing = false
            )
        )
    }
}
