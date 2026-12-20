package io.github.danielwu05.chronos

import android.content.Intent
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import java.lang.ref.WeakReference

class MainActivity : FlutterActivity() {
    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        activeEngine = flutterEngine
        currentActivityRef = WeakReference(this)
        ChronosForegroundService.onMainEngineAttached()
        ChronosPlatformChannel.register(applicationContext, flutterEngine.dartExecutor.binaryMessenger)
        handleFocusedBrowserIntent(intent)
        try {
            ChronosForegroundService.start(applicationContext)
        } catch (_: Throwable) {
        }
    }

    override fun cleanUpFlutterEngine(flutterEngine: FlutterEngine) {
        ChronosPlatformChannel.unregister(flutterEngine.dartExecutor.binaryMessenger)
        if (activeEngine === flutterEngine) {
            activeEngine = null
        }
        super.cleanUpFlutterEngine(flutterEngine)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleFocusedBrowserIntent(intent)
    }

    private fun handleFocusedBrowserIntent(intent: Intent?) {
        if (intent == null) return
        val serviceId = intent.getStringExtra(BlockOverlayManager.EXTRA_OPEN_FOCUSED_BROWSER_SERVICE)
        val requestId = if (intent.hasExtra(BlockOverlayManager.EXTRA_OPEN_FOCUSED_BROWSER_REQUEST_ID)) {
            intent.getLongExtra(BlockOverlayManager.EXTRA_OPEN_FOCUSED_BROWSER_REQUEST_ID, -1L)
                .takeIf { it >= 0L }
        } else {
            null
        }
        val launchedFromHistory = (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0
        if (!serviceId.isNullOrBlank()) {
            intent.removeExtra(BlockOverlayManager.EXTRA_OPEN_FOCUSED_BROWSER_SERVICE)
            intent.removeExtra(BlockOverlayManager.EXTRA_OPEN_FOCUSED_BROWSER_REQUEST_ID)
            ChronosPlatformChannel.onOpenFocusedBrowserIntent(
                serviceId = serviceId,
                launchedFromHistory = launchedFromHistory,
                requestId = requestId
            )
        }
    }

    override fun onResume() {
        super.onResume()
        currentActivityRef = WeakReference(this)
        PillOverlayManager.setAppInForeground(applicationContext, true)
    }

    override fun onPause() {
        PillOverlayManager.setAppInForeground(applicationContext, false)
        super.onPause()
    }

    override fun onTopResumedActivityChanged(isTopResumedActivity: Boolean) {
        super.onTopResumedActivityChanged(isTopResumedActivity)
        PillOverlayManager.setAppInForeground(applicationContext, isTopResumedActivity)
    }

    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        ChronosPlatformChannel.handleActivityResult(applicationContext, requestCode, resultCode, data)
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        ChronosPlatformChannel.handleRequestPermissionsResult(this, requestCode, grantResults)
    }

    override fun onDestroy() {
        if (currentActivityRef?.get() === this) {
            currentActivityRef = null
            PillOverlayManager.setAppInForeground(applicationContext, false)
        }
        val engineToDetach = flutterEngine
        if (engineToDetach != null) {
            ChronosPlatformChannel.unregister(engineToDetach.dartExecutor.binaryMessenger)
            if (activeEngine === engineToDetach) {
                activeEngine = null
            }
        }
        super.onDestroy()
        ChronosForegroundService.ensureHeadlessIfRunning(applicationContext)
    }

    companion object {
        @Volatile
        private var activeEngine: FlutterEngine? = null

        val isEngineActive: Boolean
            get() = activeEngine != null

        @Volatile
        private var currentActivityRef: WeakReference<MainActivity>? = null

        fun currentActivity(): MainActivity? = currentActivityRef?.get()
    }
}
