package io.github.danielwu05.chronos

import android.app.AlarmManager
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.SystemClock
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import io.flutter.FlutterInjector
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.embedding.engine.dart.DartExecutor
import io.flutter.plugins.GeneratedPluginRegistrant

class ChronosForegroundService : Service() {
    private var headlessEngine: FlutterEngine? = null
    private var timeChangeReceiver: TimeChangeReceiver? = null
    private val mainHandler = Handler(Looper.getMainLooper())
    private val foregroundStart = ForegroundStartRetry(
        schedule = { delayMs, block -> mainHandler.postDelayed(block, delayMs) },
        cancelScheduled = { mainHandler.removeCallbacksAndMessages(null) },
        attempt = ::startInForeground
    )

    override fun onCreate() {
        super.onCreate()
        activeInstance = this
        explicitlyStopped = false
        isRunning = true
        registerTimeChangeReceiver()
        ensureNotificationChannel()
        foregroundStart.start()
        ensureHeadlessEngine()
        syncWatchdogJob()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        activeInstance = this
        explicitlyStopped = false
        isRunning = true
        ensureNotificationChannel()
        foregroundStart.start()
        ensureHeadlessEngine()
        syncWatchdogJob()
        return START_STICKY
    }

    private fun syncWatchdogJob() {
        if (AndroidProtectionStateStore.isAntiCheatActive(this) ||
            ChronosPlatformChannel.isAutostartEnabled(this)
        ) {
            ChronosWatchdogJobService.schedule(this)
        }
    }

    private fun scheduleRestartAlarm() {
        if (explicitlyStopped) return
        val shouldRestart = AndroidProtectionStateStore.isAntiCheatActive(this) ||
            ChronosPlatformChannel.isAutostartEnabled(this)
        if (!shouldRestart) return
        try {
            val am = getSystemService(Context.ALARM_SERVICE) as? AlarmManager ?: return
            val restartIntent = Intent(applicationContext, ChronosForegroundService::class.java)
            val pi = PendingIntent.getForegroundService(
                applicationContext,
                RESTART_ALARM_REQUEST_CODE,
                restartIntent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
            )
            am.setAndAllowWhileIdle(
                AlarmManager.ELAPSED_REALTIME_WAKEUP,
                SystemClock.elapsedRealtime() + 1500L,
                pi
            )
        } catch (_: Throwable) {
        }
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        scheduleRestartAlarm()
        super.onTaskRemoved(rootIntent)
    }

    fun destroyHeadlessEngine() {
        val engine = headlessEngine
        headlessEngine = null
        if (engine != null) {
            try {
                ChronosPlatformChannel.unregister(engine.dartExecutor.binaryMessenger)
            } catch (_: Throwable) {
            }
            try {
                engine.destroy()
            } catch (_: Throwable) {
            }
        }
    }

    private fun ensureNotificationChannel() {
        val manager = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        val desc = AndroidProtectionStateStore.getForegroundNotifChannelDesc(this)
        val existing = manager.getNotificationChannel(CHANNEL_ID)
        if (existing == null) {
            val channel = NotificationChannel(
                CHANNEL_ID,
                CHANNEL_NAME,
                NotificationManager.IMPORTANCE_LOW
            ).apply {
                description = desc
                setShowBadge(false)
            }
            manager.createNotificationChannel(channel)
        } else if (existing.description != desc) {
            existing.description = desc
            manager.createNotificationChannel(existing)
        }
    }

    private fun buildForegroundNotification(): android.app.Notification {
        val launchIntent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        val pendingIntent = PendingIntent.getActivity(
            this,
            0,
            launchIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )

        val title = AndroidProtectionStateStore.getForegroundNotifTitle(this)
        val body = AndroidProtectionStateStore.getForegroundNotifBody(this)

        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle(title)
            .setContentText(body)
            .setSmallIcon(applicationInfo.icon)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setContentIntent(pendingIntent)
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .build()
    }

    private fun startInForeground() {
        val notification = buildForegroundNotification()

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(
                NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
            )
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    private fun ensureHeadlessEngine() {
        if (headlessEngine != null || MainActivity.isEngineActive) return
        try {
            val loader = FlutterInjector.instance().flutterLoader()
            if (!loader.initialized()) {
                loader.startInitialization(applicationContext)
                loader.ensureInitializationComplete(applicationContext, null)
            }
            val engine = FlutterEngine(applicationContext)
            GeneratedPluginRegistrant.registerWith(engine)
            ChronosPlatformChannel.register(applicationContext, engine.dartExecutor.binaryMessenger)
            engine.dartExecutor.executeDartEntrypoint(
                DartExecutor.DartEntrypoint.createDefault()
            )
            headlessEngine = engine
        } catch (_: Throwable) {
            // Keep foreground service alive even if headless Dart entrypoint cannot boot yet.
        }
    }

    private fun registerTimeChangeReceiver() {
        if (timeChangeReceiver != null) return
        val receiver = TimeChangeReceiver()
        val filter = IntentFilter().apply {
            addAction(Intent.ACTION_TIME_CHANGED)
            addAction(Intent.ACTION_TIMEZONE_CHANGED)
        }
        try {
            ContextCompat.registerReceiver(this, receiver, filter, ContextCompat.RECEIVER_EXPORTED)
            timeChangeReceiver = receiver
        } catch (_: Throwable) {
        }
    }

    override fun onDestroy() {
        foregroundStart.cancel()
        isRunning = false
        if (activeInstance === this) {
            activeInstance = null
        }
        try {
            timeChangeReceiver?.let { unregisterReceiver(it) }
        } catch (_: Throwable) {
        }
        timeChangeReceiver = null
        destroyHeadlessEngine()
        if (!explicitlyStopped && AndroidProtectionStateStore.isAntiCheatActive(this)) {
            scheduleRestartAlarm()
        }
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    companion object {
        const val CHANNEL_ID = "chronos_foreground_service"
        const val CHANNEL_NAME = "Chronos Background Service"
        const val NOTIFICATION_ID = 1001
        private const val RESTART_ALARM_REQUEST_CODE = 7002

        @Volatile
        var isRunning: Boolean = false
            private set

        @Volatile
        private var explicitlyStopped: Boolean = false

        @Volatile
        private var activeInstance: ChronosForegroundService? = null

        fun onMainEngineAttached() {
            activeInstance?.destroyHeadlessEngine()
        }

        fun start(context: Context) {
            explicitlyStopped = false
            val intent = Intent(context, ChronosForegroundService::class.java)
            context.startForegroundService(intent)
        }

        fun ensureHeadlessIfRunning(context: Context) {
            if (MainActivity.isEngineActive) return
            val inst = activeInstance
            if (inst != null) {
                inst.ensureHeadlessEngine()
            } else if (isRunning) {
                try {
                    start(context)
                } catch (_: Throwable) {
                }
            }
        }

        fun stop(context: Context) {
            explicitlyStopped = true
            ChronosWatchdogJobService.cancel(context)
            val intent = Intent(context, ChronosForegroundService::class.java)
            context.stopService(intent)
        }

        fun refreshNotificationIfRunning(context: Context) {
            if (!isRunning) return
            try {
                val appCtx = context.applicationContext
                val manager = appCtx.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
                val desc = AndroidProtectionStateStore.getForegroundNotifChannelDesc(appCtx)
                manager.getNotificationChannel(CHANNEL_ID)?.let { ch ->
                    if (ch.description != desc) {
                        ch.description = desc
                        manager.createNotificationChannel(ch)
                    }
                }
                val launchIntent = Intent(appCtx, MainActivity::class.java).apply {
                    flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
                }
                val pendingIntent = PendingIntent.getActivity(
                    appCtx,
                    0,
                    launchIntent,
                    PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
                )
                val notification = NotificationCompat.Builder(appCtx, CHANNEL_ID)
                    .setContentTitle(AndroidProtectionStateStore.getForegroundNotifTitle(appCtx))
                    .setContentText(AndroidProtectionStateStore.getForegroundNotifBody(appCtx))
                    .setSmallIcon(appCtx.applicationInfo.icon)
                    .setOngoing(true)
                    .setOnlyAlertOnce(true)
                    .setContentIntent(pendingIntent)
                    .setCategory(NotificationCompat.CATEGORY_SERVICE)
                    .build()
                manager.notify(NOTIFICATION_ID, notification)
            } catch (_: Throwable) {
            }
        }
    }
}
