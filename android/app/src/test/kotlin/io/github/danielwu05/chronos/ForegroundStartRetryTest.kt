package io.github.danielwu05.chronos

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Android 12+: startForeground no reinício em segundo plano pode lançar IllegalStateException. */
class ForegroundStartRetryTest {
    private var attempts = 0
    private var allowed = false
    private var pending: (() -> Unit)? = null
    private val delays = mutableListOf<Long>()

    private val retry = ForegroundStartRetry(
        schedule = { delay, block ->
            delays.add(delay)
            pending = block
        },
        cancelScheduled = { pending = null },
        attempt = {
            attempts++
            // ForegroundServiceStartNotAllowedException extends IllegalStateException
            if (!allowed) throw IllegalStateException("startForeground not allowed")
        }
    )

    private fun fire() {
        val block = pending
        pending = null
        block?.invoke()
    }

    @Test
    fun refusedStartDoesNotCrashAndKeepsRetryingUntilAllowed() {
        assertFalse(retry.start())
        repeat(20) {
            assertTrue("retry $it scheduled", pending != null)
            fire()
        }
        assertEquals(21, attempts)
        assertTrue(delays.zipWithNext().all { (a, b) -> b >= a })
        assertTrue(delays.all { it in 1_000L..60_000L })
        allowed = true
        fire()
        assertEquals(22, attempts)
        assertEquals(null, pending)
    }

    @Test
    fun allowedStartSchedulesNothingAndResetsTheDelay() {
        retry.start()
        val first = delays.single()
        fire()
        allowed = true
        assertTrue(retry.start())
        assertEquals(null, pending)
        allowed = false
        retry.start()
        assertEquals(first, delays.last())
    }

    @Test
    fun repeatedStartsKeepOnlyOnePendingRetryAndCancelStopsIt() {
        retry.start()
        retry.start()
        val before = attempts
        fire()
        assertEquals(before + 1, attempts)
        retry.cancel()
        assertEquals(null, pending)
    }

    @Test
    fun otherRefusalsAreAlsoHandled() {
        val denied = ForegroundStartRetry({ _, block -> pending = block }, {}, { throw SecurityException("type") })
        assertFalse(denied.start())
        assertTrue(pending != null)
    }
}
