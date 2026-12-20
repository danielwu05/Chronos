package io.github.danielwu05.chronos

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class FocusedBrowserLaunchQueueTest {

    @Test
    fun alertRequestIsConsumedOnceAndHistoryRelaunchIsIgnored() {
        val queue = FocusedBrowserLaunchQueue()

        // Alert requests opening YouTube.
        val queued = queue.enqueueFromIntent(
            serviceId = "YouTube",
            launchedFromHistory = false,
            requestId = 1L
        )
        assertEquals("youtube", queued)
        assertEquals("youtube", queue.consumePending())

        // Consumed once: subsequent check (e.g. reopen from launcher icon) returns null.
        assertNull(queue.consumePending())

        // Android relaunching the task from Recents with the stale base Intent must be ignored.
        val fromHistory = queue.enqueueFromIntent(
            serviceId = "youtube",
            launchedFromHistory = true,
            requestId = 1L
        )
        assertNull(fromHistory)
        assertNull(queue.consumePending())
    }

    @Test
    fun duplicateDeliveryOfSameRequestIdDoesNotReopenAfterConsume() {
        val queue = FocusedBrowserLaunchQueue()

        assertEquals("youtube", queue.enqueueFromIntent("youtube", launchedFromHistory = false, requestId = 42L))
        assertEquals("youtube", queue.consumePending())

        // MainActivity.onNewIntent delivering the exact same requestId after Flutter already consumed it.
        assertNull(queue.enqueueFromIntent("youtube", launchedFromHistory = false, requestId = 42L))
        assertNull(queue.consumePending())
    }

    @Test
    fun twoConsecutiveAlertsForDifferentServicesOpenTheLastOne() {
        val queue = FocusedBrowserLaunchQueue()

        assertEquals("youtube", queue.enqueueFromIntent("youtube", launchedFromHistory = false, requestId = 10L))
        assertEquals("instagram", queue.enqueueFromIntent("instagram", launchedFromHistory = false, requestId = 11L))

        assertEquals("instagram", queue.consumePending())
        assertNull(queue.consumePending())
    }
}
