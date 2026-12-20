package io.github.danielwu05.chronos

import android.accessibilityservice.AccessibilityService
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class BlockOverlayActionPolicyTest {

    @Test
    fun siteBlockDoesNotGoHomeAndUsesGlobalActionBack() {
        val behavior = BlockOverlayActionPolicy.resolve(isSite = true, goHome = true)

        assertFalse("Site block must not send user to Home", behavior.goHomeOnShow)
        assertEquals(BlockDismissAction.GO_BACK, behavior.dismissAction)
        assertEquals(AccessibilityService.GLOBAL_ACTION_BACK, behavior.dismissGlobalAction)
    }

    @Test
    fun appBlockGoesHomeOnShowAndDismissWhenGoHomeIsTrue() {
        val behavior = BlockOverlayActionPolicy.resolve(isSite = false, goHome = true)

        assertTrue("App block should send user to Home on show", behavior.goHomeOnShow)
        assertEquals(BlockDismissAction.GO_HOME, behavior.dismissAction)
        assertEquals(AccessibilityService.GLOBAL_ACTION_HOME, behavior.dismissGlobalAction)
    }

    @Test
    fun appBreathRespectsGoHomeFalseOnShowWhileStillReturningHomeOnGiveUp() {
        val behavior = BlockOverlayActionPolicy.resolve(isSite = false, goHome = false)

        assertFalse(behavior.goHomeOnShow)
        assertEquals(BlockDismissAction.GO_HOME, behavior.dismissAction)
        assertEquals(AccessibilityService.GLOBAL_ACTION_HOME, behavior.dismissGlobalAction)
    }

    @Test
    fun stableNotificationIdReusesSameIdPerRuleTag() {
        val first = BlockOverlayActionPolicy.stableNotificationId("monitor:focus_session")
        val second = BlockOverlayActionPolicy.stableNotificationId("monitor:focus_session")
        val otherRule = BlockOverlayActionPolicy.stableNotificationId("monitor:games")

        assertEquals(first, second)
        assertNotEquals(first, otherRule)
        assertTrue("ID must stay above reserved service/a11y IDs (1001, 1002)", first >= 3000)
        assertTrue("ID must stay above reserved service/a11y IDs (1001, 1002)", otherRule >= 3000)
    }
}
