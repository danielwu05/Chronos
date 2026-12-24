package io.github.danielwu05.chronos

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** A tela de bloqueio/respiro (camada 31) fica acima da tela de travamento (17-20): tem de sumir. */
class LockScreenGateTest {
    private var inUse = true
    private var pending: (() -> Unit)? = null
    private var delay = 0L
    private val log = mutableListOf<String>()

    private val gate = LockScreenGate(
        isScreenInUse = { inUse },
        setOverlayVisible = { log.add(if (it) "show" else "hide") },
        goHome = { log.add("home") },
        onLocked = { log.add("locked") },
        onUnlocked = { log.add("unlocked") },
        schedule = { ms, block ->
            delay = ms
            pending = block
        },
        cancelScheduled = { pending = null }
    )

    private fun set(value: Boolean) {
        inUse = value
        gate.check()
    }

    private fun poll() {
        val block = pending
        pending = null
        block?.invoke()
    }

    @Test
    fun overlayHidesWhenTheScreenGoesOffAndReturnsOnUnlock() {
        gate.onOverlayShown()
        set(false)
        assertFalse(gate.screenInUse)
        // Tela acesa, mas ainda no PIN: continua escondida.
        gate.check()
        set(true)
        assertEquals(listOf("hide", "locked", "show", "unlocked"), log)
    }

    /** Sem PIN não há USER_PRESENT útil, e o travamento pode vir depois de a tela acender. */
    @Test
    fun missedBroadcastsAreCaughtByPollingWithinHalfASecond() {
        gate.onOverlayShown()
        assertNotNull(pending)
        assertTrue(delay in 1L..500L)
        inUse = false
        poll()
        assertEquals(listOf("hide", "locked"), log)
        assertNotNull(pending)
        inUse = true
        poll()
        assertEquals(listOf("hide", "locked", "show", "unlocked"), log)
    }

    @Test
    fun repeatedAndFastLockCyclesNeverDuplicateNorGetStuck() {
        gate.onOverlayShown()
        repeat(5) {
            set(false)
            gate.check()
            set(true)
            gate.check()
        }
        assertEquals(List(5) { listOf("hide", "locked", "show", "unlocked") }.flatten(), log)
    }

    @Test
    fun blockThatStartsWhileLockedStaysHiddenAndGoesHomeOnlyAfterUnlock() {
        set(false)
        gate.requestGoHome()
        gate.requestGoHome()
        gate.onOverlayShown()
        assertFalse(gate.screenInUse)
        assertEquals(listOf("locked"), log)
        set(true)
        assertEquals(listOf("locked", "show", "home", "unlocked"), log)
    }

    /** Serviço reiniciado com o aparelho travado: a primeira tela já nasce escondida. */
    @Test
    fun firstCheckHappensBeforeShowing() {
        inUse = false
        gate.requestGoHome()
        assertFalse(gate.screenInUse)
        assertFalse(log.contains("home"))
    }

    @Test
    fun blockThatEndedWhileLockedDoesNotComeBack() {
        gate.onOverlayShown()
        set(false)
        gate.requestGoHome()
        gate.onOverlayHidden()
        set(true)
        assertEquals(listOf("hide", "locked", "unlocked"), log)
    }

    @Test
    fun unlockedGoesHomeAtOnceAndPollingStopsWithoutOverlay() {
        gate.requestGoHome()
        assertEquals(listOf("home"), log)
        gate.onOverlayShown()
        gate.onOverlayHidden()
        assertNull(pending)
        // Travado, segue conferindo para avisar o destravamento mesmo sem tela de bloqueio.
        set(false)
        assertNotNull(pending)
        gate.stop()
        assertNull(pending)
    }
}
