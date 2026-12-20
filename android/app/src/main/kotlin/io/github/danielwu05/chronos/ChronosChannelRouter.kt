package io.github.danielwu05.chronos

/**
 * Tracks the currently attached FlutterEngine/BinaryMessenger session so platform
 * events (`events`, `site_events`, `system_events`) always route to the active
 * engine and never emit to a detached FlutterJNI after Activity/engine recreation.
 */
class ChronosChannelRouter {

    class Session internal constructor(
        internal val token: Any,
        private val onDetachCallback: (() -> Unit)?
    ) {
        @Volatile
        var isDetached: Boolean = false
            private set

        @Volatile
        private var appSink: ((String) -> Unit)? = null

        @Volatile
        private var siteSink: ((String?) -> Unit)? = null

        @Volatile
        private var systemSink: ((Map<String, Any?>) -> Unit)? = null

        fun bindAppSink(sink: ((String) -> Unit)?) {
            if (isDetached) return
            appSink = sink
        }

        fun bindSiteSink(sink: ((String?) -> Unit)?) {
            if (isDetached) return
            siteSink = sink
        }

        fun bindSystemSink(sink: ((Map<String, Any?>) -> Unit)?) {
            if (isDetached) return
            systemSink = sink
        }

        fun hasAppSink(): Boolean = !isDetached && appSink != null

        fun hasSiteSink(): Boolean = !isDetached && siteSink != null

        fun hasSystemSink(): Boolean = !isDetached && systemSink != null

        fun emitApp(pkg: String): Boolean {
            if (isDetached) return false
            val sink = appSink ?: return false
            return try {
                sink(pkg)
                true
            } catch (_: Throwable) {
                false
            }
        }

        fun emitSite(host: String?): Boolean {
            if (isDetached) return false
            val sink = siteSink ?: return false
            return try {
                sink(host)
                true
            } catch (_: Throwable) {
                false
            }
        }

        fun emitSystem(payload: Map<String, Any?>): Boolean {
            if (isDetached) return false
            val sink = systemSink ?: return false
            return try {
                sink(payload)
                true
            } catch (_: Throwable) {
                false
            }
        }

        internal fun detach() {
            if (isDetached) return
            isDetached = true
            appSink = null
            siteSink = null
            systemSink = null
            try {
                onDetachCallback?.invoke()
            } catch (_: Throwable) {
            }
        }
    }

    private val lock = Any()

    @Volatile
    private var activeSession: Session? = null

    fun attach(token: Any, onDetach: (() -> Unit)? = null): Session {
        val previous: Session?
        val next: Session
        synchronized(lock) {
            previous = activeSession
            next = Session(token = token, onDetachCallback = onDetach)
            activeSession = next
        }
        previous?.detach()
        return next
    }

    fun detach(token: Any) {
        val toDetach: Session? = synchronized(lock) {
            val current = activeSession
            if (current != null && current.token === token) {
                activeSession = null
                current
            } else {
                null
            }
        }
        toDetach?.detach()
    }

    fun hasActiveSession(): Boolean {
        val cur = activeSession
        return cur != null && !cur.isDetached
    }

    fun hasActiveSystemSink(): Boolean {
        val cur = activeSession
        return cur != null && cur.hasSystemSink()
    }

    fun emitForegroundApp(pkg: String): Boolean {
        val cur = activeSession ?: return false
        return cur.emitApp(pkg)
    }

    fun emitBrowserHost(host: String?): Boolean {
        val cur = activeSession ?: return false
        return cur.emitSite(host)
    }

    fun emitSystemEvent(payload: Map<String, Any?>): Boolean {
        val cur = activeSession ?: return false
        return cur.emitSystem(payload)
    }
}
