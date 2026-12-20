package io.github.danielwu05.chronos

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ChronosChannelSessionTest {

    @Test
    fun recreatingActivitySwitchesMessengersAndNeverSendsToDetachedEngine() {
        val router = ChronosChannelRouter()

        val engine1Apps = mutableListOf<String>()
        val engine1Sites = mutableListOf<String?>()
        val engine1System = mutableListOf<Map<String, Any?>>()
        var engine1DetachedCalls = 0

        val engine1 = Any()
        val session1 = router.attach(
            token = engine1,
            onDetach = { engine1DetachedCalls++ }
        )
        session1.bindAppSink { engine1Apps.add(it) }
        session1.bindSiteSink { engine1Sites.add(it) }
        session1.bindSystemSink { engine1System.add(it) }

        assertTrue(router.emitForegroundApp("com.android.chrome"))
        assertTrue(router.emitBrowserHost("m.youtube.com"))
        assertTrue(router.emitSystemEvent(mapOf("type" to "accessibility_changed", "enabled" to true)))

        assertEquals(listOf("com.android.chrome"), engine1Apps)
        assertEquals(listOf("m.youtube.com"), engine1Sites)
        assertEquals(1, engine1System.size)

        // Activity / FlutterEngine is recreated: engine2 attaches BEFORE engine1 finishes onDestroy.
        val engine2Apps = mutableListOf<String>()
        val engine2Sites = mutableListOf<String?>()
        val engine2System = mutableListOf<Map<String, Any?>>()

        val engine2 = Any()
        val session2 = router.attach(token = engine2)
        session2.bindAppSink { engine2Apps.add(it) }
        session2.bindSiteSink { engine2Sites.add(it) }
        session2.bindSystemSink { engine2System.add(it) }

        assertEquals(1, engine1DetachedCalls)
        assertTrue(session1.isDetached)
        assertFalse(session2.isDetached)

        // Stale unregister from engine1.onDestroy must NOT detach engine2!
        router.detach(engine1)
        assertFalse(session2.isDetached)
        assertTrue(router.hasActiveSession())

        // Subsequent events go ONLY to engine2; engine1 receives nothing (no FlutterJNI detached call).
        assertTrue(router.emitForegroundApp("org.mozilla.firefox"))
        assertTrue(router.emitBrowserHost("instagram.com"))
        assertTrue(router.emitSystemEvent(mapOf("type" to "time_changed")))

        assertEquals(listOf("com.android.chrome"), engine1Apps)
        assertEquals(listOf("m.youtube.com"), engine1Sites)
        assertEquals(1, engine1System.size)

        assertEquals(listOf("org.mozilla.firefox"), engine2Apps)
        assertEquals(listOf("instagram.com"), engine2Sites)
        assertEquals(1, engine2System.size)

        // Even if a previously posted callback tries to emit through session1 directly, it is ignored.
        session1.emitApp("com.evil.late")
        session1.emitSite("late.youtube.com")
        session1.emitSystem(mapOf("type" to "late"))
        assertEquals(listOf("com.android.chrome"), engine1Apps)
        assertEquals(listOf("m.youtube.com"), engine1Sites)
        assertEquals(1, engine1System.size)

        // Detaching engine2 leaves no active session -> system events report false so native queues them.
        router.detach(engine2)
        assertFalse(router.hasActiveSession())
        assertFalse(router.emitSystemEvent(mapOf("type" to "tamper")))
        assertEquals(1, engine2System.size)
    }
}
