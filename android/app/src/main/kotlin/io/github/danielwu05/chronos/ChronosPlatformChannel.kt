package io.github.danielwu05.chronos

import android.Manifest
import android.app.Activity
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ComponentName
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.drawable.Drawable
import android.net.Uri
import android.net.VpnService
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.provider.Settings
import android.util.Log
import androidx.core.app.ActivityCompat
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.EventChannel
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference

class ChronosPlatformChannel private constructor(
    private val context: Context,
    private val messenger: BinaryMessenger
) : MethodChannel.MethodCallHandler,
    EventChannel.StreamHandler {

    private val mainHandler = Handler(Looper.getMainLooper())
    private val installedAppsManager by lazy {
        InstalledAppsManager(AndroidInstalledAppsGateway(context))
    }
    private val methodChannel = MethodChannel(messenger, CHANNEL_NAME)
    private val tileChannel = MethodChannel(messenger, TILE_CHANNEL_NAME)
    private val eventChannel = EventChannel(messenger, EVENT_CHANNEL_NAME)
    private val siteEventChannel = EventChannel(messenger, SITE_EVENT_CHANNEL_NAME)
    private val systemEventChannel = EventChannel(messenger, SYSTEM_EVENT_CHANNEL_NAME)

    private var eventSink: EventChannel.EventSink? = null
    private var siteEventSink: EventChannel.EventSink? = null
    private var systemEventSink: EventChannel.EventSink? = null
    private var lastEmittedApp: String? = null
    private var lastEmittedSite: String? = null
    private var hasEmittedSiteOnce: Boolean = false

    private val session: ChronosChannelRouter.Session = channelRouter.attach(messenger) {
        detachInternal()
    }

    val systemStreamHandler = object : EventChannel.StreamHandler {
        override fun onListen(arguments: Any?, events: EventChannel.EventSink?) {
            if (session.isDetached || events == null) return
            systemEventSink = events
            session.bindSystemSink { payload ->
                if (!session.isDetached) {
                    events.success(payload)
                }
            }
        }

        override fun onCancel(arguments: Any?) {
            session.bindSystemSink(null)
            systemEventSink = null
        }
    }

    private val accessibilityListener: (String) -> Unit = { pkg ->
        if (!session.isDetached && pkg.isNotEmpty() && pkg != lastEmittedApp) {
            if (session.emitApp(pkg)) {
                lastEmittedApp = pkg
            }
        }
    }

    private val browserHostListener: (String?) -> Unit = { host ->
        if (!session.isDetached && (!hasEmittedSiteOnce || host != lastEmittedSite)) {
            if (session.emitSite(host)) {
                hasEmittedSiteOnce = true
                lastEmittedSite = host
            }
        }
    }

    val siteStreamHandler = object : EventChannel.StreamHandler {
        override fun onListen(arguments: Any?, events: EventChannel.EventSink?) {
            if (session.isDetached || events == null) return
            siteEventSink = events
            session.bindSiteSink { host ->
                if (!session.isDetached) {
                    events.success(host)
                }
            }
            ChronosAccessibilityService.addBrowserHostListener(browserHostListener)
            val initialSite = getForegroundSite()
            if (session.emitSite(initialSite)) {
                hasEmittedSiteOnce = true
                lastEmittedSite = initialSite
            }
        }

        override fun onCancel(arguments: Any?) {
            ChronosAccessibilityService.removeBrowserHostListener(browserHostListener)
            session.bindSiteSink(null)
            siteEventSink = null
            hasEmittedSiteOnce = false
        }
    }

    private val pollRunnable = object : Runnable {
        override fun run() {
            if (session.isDetached) return
            val sink = eventSink ?: return
            if (!ChronosAccessibilityService.isAccessibilityActive(context)) {
                val current = UsageStatsHelper.getForegroundApp(context)
                if (current != lastEmittedApp) {
                    if (current != null) {
                        if (session.emitApp(current)) {
                            lastEmittedApp = current
                        }
                    } else {
                        lastEmittedApp = null
                        try {
                            if (!session.isDetached) {
                                sink.success(null)
                            }
                        } catch (_: Throwable) {
                        }
                    }
                }
            }
            if (!session.isDetached) {
                mainHandler.postDelayed(this, POLL_INTERVAL_MS)
            }
        }
    }

    init {
        methodChannel.setMethodCallHandler(this)
        eventChannel.setStreamHandler(this)
        siteEventChannel.setStreamHandler(siteStreamHandler)
        systemEventChannel.setStreamHandler(systemStreamHandler)
    }

    private fun detachInternal() {
        ChronosAccessibilityService.removeForegroundAppListener(accessibilityListener)
        ChronosAccessibilityService.removeBrowserHostListener(browserHostListener)
        mainHandler.removeCallbacks(pollRunnable)
        eventSink = null
        siteEventSink = null
        systemEventSink = null
        hasEmittedSiteOnce = false
        try {
            methodChannel.setMethodCallHandler(null)
        } catch (_: Throwable) {
        }
        try {
            eventChannel.setStreamHandler(null)
        } catch (_: Throwable) {
        }
        try {
            siteEventChannel.setStreamHandler(null)
        } catch (_: Throwable) {
        }
        try {
            systemEventChannel.setStreamHandler(null)
        } catch (_: Throwable) {
        }
    }

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "getForegroundApp" -> {
                result.success(getForegroundApp())
            }
            "getForegroundSite" -> {
                result.success(getForegroundSite())
            }
            "getVisibleApps" -> {
                val apps = if (ChronosAccessibilityService.isAccessibilityActive(context)) {
                    ChronosAccessibilityService.instance?.snapshotVisibleApps().orEmpty()
                } else {
                    emptyList()
                }
                result.success(apps.map { mapOf("package" to it.packageName, "host" to it.host) })
            }
            "isScreenInUse" -> {
                result.success(ChronosAccessibilityService.isScreenInUse(context))
            }
            "startDnsVpn" -> {
                startDnsVpn(result)
            }
            "stopDnsVpn" -> {
                ChronosDnsVpnService.stop(context)
                result.success(true)
            }
            "isDnsVpnRunning" -> {
                result.success(ChronosDnsVpnService.isRunning)
            }
            "setDnsBlockedDomains" -> {
                val rawDomains = call.argument<List<*>>("domains").orEmpty()
                val domains = rawDomains.mapNotNull { it?.toString() }
                ChronosDnsVpnService.updateBlockedDomains(context, domains)
                result.success(true)
            }
            "setDnsAllowedDomains" -> {
                val rawDomains = call.argument<List<*>>("domains").orEmpty()
                val domains = rawDomains.mapNotNull { it?.toString() }
                ChronosDnsVpnService.updateAllowedDomains(context, domains)
                result.success(true)
            }
            "setDnsUpstreamServers" -> {
                val rawServers = call.argument<List<*>>("servers").orEmpty()
                val servers = rawServers.mapNotNull { it?.toString() }
                ChronosDnsVpnService.updateUpstreamServers(context, servers)
                result.success(true)
            }
            "setDnsAdultListPath" -> {
                val path = call.argument<String>("path")
                ChronosDnsVpnService.updateAdultListPath(context, path)
                result.success(true)
            }
            "getDailyUsage", "getUsageStats", "getTodayUsageByPackage" -> {
                result.success(UsageStatsHelper.getDailyUsageByPackage(context))
            }
            "getDeviceName" -> {
                result.success(resolveAndroidDeviceName(context))
            }
            "getPermissionsStatus", "getPermissionStatus" -> {
                result.success(getPermissionsStatus())
            }
            "isAccessibilityEnabled" -> {
                result.success(ChronosAccessibilityService.isAccessibilityActive(context))
            }
            "openPermissionScreen" -> {
                val permission = call.argument<String>("permission") ?: "usageStats"
                when (permission) {
                    "deviceAdmin", "device_admin" -> requestDeviceAdmin(result)
                    "vpn" -> requestVpnConsent(result)
                    "notifications", "notification" -> requestNotificationsPermissionOrSettings(result)
                    else -> result.success(openPermissionScreen(permission))
                }
            }
            "openUsageAccessSettings", "openUsageStatsSettings" -> {
                result.success(openPermissionScreen("usageStats"))
            }
            "openAccessibilitySettings" -> {
                result.success(openPermissionScreen("accessibility"))
            }
            "showBlockScreen" -> {
                val groupName = call.argument<String>("groupName") ?: ""
                val reason = call.argument<String>("reason") ?: ""
                val timeUntilUnlock = call.argument<String>("timeUntilUnlock") ?: ""
                val badgeText = call.argument<String>("badgeText") ?: ""
                val buttonText = call.argument<String>("buttonText") ?: ""
                val packageName = call.argument<String>("packageName")
                val goHome = call.argument<Boolean>("goHome") ?: true
                val isSite = call.argument<Boolean>("isSite") ?: false
                val actionServiceId = call.argument<String>("actionServiceId")
                val dismissButtonText = call.argument<String>("dismissButtonText")
                result.success(
                    ChronosAccessibilityService.showBlockScreen(
                        groupName = groupName,
                        reason = reason,
                        timeUntilUnlock = timeUntilUnlock,
                        badgeText = badgeText,
                        buttonText = buttonText,
                        packageName = packageName,
                        goHome = goHome,
                        isSite = isSite,
                        actionServiceId = actionServiceId,
                        dismissButtonText = dismissButtonText
                    )
                )
            }
            "hideBlockScreen" -> {
                result.success(ChronosAccessibilityService.hideBlockScreen())
            }
            "navigateBrowserTo" -> {
                val pkg = call.argument<String>("packageName") ?: ""
                val url = call.argument<String>("url") ?: ""
                if (pkg.isEmpty() || url.isEmpty()) {
                    result.success(false)
                } else {
                    ChronosAccessibilityService.navigateBrowserTo(pkg, url) { ok ->
                        result.success(ok)
                    }
                }
            }
            "sendNotification" -> {
                val title = call.argument<String>("title") ?: "Chronos"
                val body = call.argument<String>("body") ?: ""
                val urgency = call.argument<String>("urgency") ?: "normal"
                val expireTimeMs = (call.argument<Number>("expireTimeMs")?.toLong()) ?: 5000L
                val tag = call.argument<String>("tag")
                result.success(sendNotification(title, body, urgency, expireTimeMs, tag))
            }
            "isDoNotDisturbOn" -> {
                result.success(isDoNotDisturbOn())
            }
            "openUrl" -> {
                val url = call.argument<String>("url") ?: ""
                result.success(openUrl(url))
            }
            "installApk" -> {
                result.success(installApk(call.argument<String>("path") ?: ""))
            }
            "openFile" -> {
                val path = call.argument<String>("path") ?: ""
                result.success(openFile(path))
            }
            "detectInstalledBrowsers" -> {
                result.success(detectInstalledBrowsers())
            }
            "getInstalledApps" -> {
                val includeIcons = call.argument<Boolean>("includeIcons") ?: false
                installedAppsExecutor.execute {
                    try {
                        val apps = installedAppsManager.getInstalledApps(includeIcons)
                        mainHandler.post { result.success(apps) }
                        if (!includeIcons) {
                            val pkgs = apps.mapNotNull { it["packageName"] as? String }
                            installedAppsManager.prefetchIcons(pkgs)
                        }
                    } catch (t: Throwable) {
                        Log.e(TAG, "getInstalledApps failed", t)
                        mainHandler.post {
                            result.error(
                                "GET_INSTALLED_APPS_FAILED",
                                t.message ?: "Failed to get installed apps",
                                null
                            )
                        }
                    }
                }
            }
            "getAppIcon" -> {
                val packageName = call.argument<String>("packageName") ?: ""
                val sizePx = call.argument<Int>("sizePx") ?: InstalledAppsManager.DEFAULT_ICON_PX
                installedAppsExecutor.execute {
                    try {
                        val iconBytes = installedAppsManager.getAppIcon(packageName, sizePx)
                        mainHandler.post { result.success(iconBytes) }
                    } catch (t: Throwable) {
                        Log.w(TAG, "getAppIcon failed for $packageName", t)
                        mainHandler.post {
                            result.error(
                                "GET_APP_ICON_FAILED",
                                t.message ?: "Failed to get app icon",
                                null
                            )
                        }
                    }
                }
            }
            "getGrayscaleStatus" -> {
                result.success(
                    AndroidGrayscaleController.getStatus(AndroidGrayscaleGateway(context)).toMap()
                )
            }
            "setSystemGrayscale" -> {
                val intensity = call.argument<Number>("intensity")?.toDouble() ?: 0.0
                result.success(
                    AndroidGrayscaleController.apply(AndroidGrayscaleGateway(context), intensity)
                )
            }
            "clearSystemGrayscale" -> {
                AndroidGrayscaleController.clear(AndroidGrayscaleGateway(context))
                result.success(true)
            }
            "isAutostartEnabled" -> {
                result.success(isAutostartEnabled(context))
            }
            "enableAutostart" -> {
                result.success(setAutostartEnabled(context, true))
            }
            "disableAutostart" -> {
                result.success(setAutostartEnabled(context, false))
            }
            "setAutostartEnabled" -> {
                val enabled = call.argument<Boolean>("enabled") ?: true
                result.success(setAutostartEnabled(context, enabled))
            }
            "startForegroundService" -> {
                result.success(
                    try {
                        ChronosForegroundService.start(context)
                        true
                    } catch (_: Throwable) {
                        false
                    }
                )
            }
            "stopForegroundService" -> {
                result.success(
                    try {
                        ChronosForegroundService.stop(context)
                        true
                    } catch (_: Throwable) {
                        false
                    }
                )
            }
            "getOrCreateLocalApiToken" -> {
                result.success(AndroidProtectionStateStore.getOrCreateLocalApiToken(context))
            }
            "getLocalApiToken" -> {
                result.success(AndroidProtectionStateStore.getLocalApiToken(context))
            }
            "isDeviceAdminActive" -> {
                result.success(ChronosDeviceAdminReceiver.isDeviceAdminActive(context))
            }
            "requestDeviceAdmin" -> {
                requestDeviceAdmin(result)
            }
            "deactivateDeviceAdmin" -> {
                result.success(ChronosDeviceAdminReceiver.deactivateDeviceAdmin(context))
            }
            "isDeviceOwnerApp" -> {
                result.success(ChronosDeviceAdminReceiver.isDeviceOwnerApp(context))
            }
            "syncParentalDeviceOwnerPolicies" -> {
                val active = call.argument<Boolean>("active") ?: false
                val guardianAuthorized = call.argument<Boolean>("guardianAuthorized") ?: false
                result.success(
                    ChronosDeviceAdminReceiver.syncParentalDeviceOwnerPolicies(
                        context = context,
                        parentalActive = active,
                        guardianAuthorized = guardianAuthorized
                    )
                )
            }
            "setParentalModeActive" -> {
                val active = call.argument<Boolean>("active") ?: false
                AndroidProtectionStateStore.setParentalModeActive(context, active)
                result.success(true)
            }
            "setAntiCheatProtectionState" -> {
                val active = call.argument<Boolean>("antiCheatActive") ?: false
                AndroidProtectionStateStore.setProtectionState(
                    context = context,
                    antiCheatActive = active,
                    blockTitle = call.argument<String>("blockTitle"),
                    blockReason = call.argument<String>("blockReason"),
                    blockBadge = call.argument<String>("blockBadge"),
                    blockButton = call.argument<String>("blockButton"),
                    a11yNotifTitle = call.argument<String>("a11yNotifTitle"),
                    a11yNotifBody = call.argument<String>("a11yNotifBody")
                )
                if (!active) {
                    hideAccessibilityDisabledNotification(context)
                }
                result.success(true)
            }
            "getProtectionStateOutsideDb" -> {
                val ab = AndroidProtectionStateStore.isAntiCheatActive(context)
                val parental = AndroidProtectionStateStore.isParentalModeActive(context)
                val state = when {
                    ab -> "ab:0"
                    parental -> "parental"
                    else -> "none"
                }
                result.success(state)
            }
            "showAccessibilityDisabledNotification" -> {
                val title = call.argument<String>("title")
                val body = call.argument<String>("body")
                result.success(showAccessibilityDisabledNotification(context, title, body))
            }
            "hideAccessibilityDisabledNotification" -> {
                hideAccessibilityDisabledNotification(context)
                result.success(true)
            }
            "isAccessibilityReturnPenaltyPending" -> {
                result.success(AndroidProtectionStateStore.isAccessibilityReturnPenaltyPending(context))
            }
            "setAccessibilityReturnPenaltyPending" -> {
                val pending = call.argument<Boolean>("pending") ?: false
                AndroidProtectionStateStore.setAccessibilityReturnPenaltyPending(context, pending)
                if (!pending) {
                    AndroidProtectionStateStore.setAccessibilityDisableLogged(context, false)
                }
                result.success(true)
            }
            "consumePendingTamperEvents" -> {
                result.success(AndroidProtectionStateStore.consumePendingTamperEvents(context))
            }
            "consumePendingTimeChanged" -> {
                val pending = AndroidProtectionStateStore.hasPendingTimeChanged(context)
                if (pending) {
                    AndroidProtectionStateStore.setPendingTimeChanged(context, false)
                }
                result.success(pending)
            }
            "getMonotonicClockInfo" -> {
                result.success(
                    buildMonotonicClockInfoPayload(
                        elapsedRealtimeMs = SystemClock.elapsedRealtime(),
                        wallNowSecs = System.currentTimeMillis() / 1000L,
                        bootCount = readBootCount(context)
                    )
                )
            }
            "copyToClipboard" -> {
                val text = call.argument<String>("text") ?: ""
                result.success(copyToClipboard(text))
            }
            "getExportDirectory" -> {
                result.success(getExportDirectoryPath(context))
            }
            "shareOrSaveExport" -> {
                val filePath = call.argument<String>("path") ?: ""
                val mimeType = call.argument<String>("mimeType") ?: "*/*"
                val title = call.argument<String>("title") ?: "Chronos"
                result.success(shareOrSaveExport(context, filePath, mimeType, title))
            }
            "getAppLabel" -> {
                val pkg = call.argument<String>("packageName") ?: ""
                result.success(getAppLabel(pkg))
            }
            "syncForegroundNotificationTexts" -> {
                val title = call.argument<String>("title")
                val body = call.argument<String>("body")
                val channelDesc = call.argument<String>("channelDescription")
                AndroidProtectionStateStore.setForegroundNotificationTexts(
                    context = context,
                    title = title,
                    body = body,
                    channelDescription = channelDesc
                )
                ChronosForegroundService.refreshNotificationIfRunning(context)
                result.success(true)
            }
            "pickBackupFile" -> {
                pickBackupFile(result)
            }
            "syncPillConfig" -> {
                val enabled = call.argument<Boolean>("enabled") ?: true
                val alpha = (call.argument<Number>("alpha")?.toFloat()) ?: 0.94f
                val scale = (call.argument<Number>("scale")?.toFloat()) ?: 1.0f
                val hideToEye = call.argument<Boolean>("hideToEye") ?: true
                val hideWhenAppOpen = call.argument<Boolean>("hideWhenAppOpen")
                val uiStyle = call.argument<String>("uiStyle") ?: ""
                val themeMode = call.argument<String>("themeMode") ?: "dark"
                PillOverlayManager.syncConfig(
                    context = context,
                    enabled = enabled,
                    alpha = alpha,
                    scale = scale,
                    hideToEye = hideToEye,
                    hideWhenAppOpen = hideWhenAppOpen,
                    uiStyle = uiStyle,
                    themeMode = themeMode
                )
                result.success(true)
            }
            "updatePillState" -> {
                val active = call.argument<Boolean>("active") ?: false
                val activityKey = call.argument<String>("activityKey")
                val entityId = call.argument<String>("entityId")
                val displayName = call.argument<String>("displayName")
                val iconName = call.argument<String>("iconName")
                val targetType = call.argument<String>("targetType")
                val remainingSeconds = call.argument<Number>("remainingSeconds")?.toLong() ?: 0L
                val dailyQuotaSeconds = call.argument<Number>("dailyQuotaSeconds")?.toLong() ?: 0L
                val isBlocked = call.argument<Boolean>("isBlocked") ?: false
                PillOverlayManager.updateState(
                    context = context,
                    active = active,
                    activityKey = activityKey,
                    entityId = entityId,
                    displayName = displayName,
                    iconName = iconName,
                    targetType = targetType,
                    remainingSeconds = remainingSeconds,
                    dailyQuotaSeconds = dailyQuotaSeconds,
                    isBlocked = isBlocked
                )
                result.success(true)
            }
            "showPillQuotaNotice" -> {
                val displayName = call.argument<String>("displayName") ?: ""
                val kind = call.argument<String>("kind") ?: "percent"
                val value = call.argument<Number>("value")?.toLong() ?: 0L
                val level = call.argument<String>("level") ?: "info"
                val seq = call.argument<Number>("seq")?.toLong() ?: 0L
                PillOverlayManager.showQuotaNotice(
                    context = context,
                    displayName = displayName,
                    kind = kind,
                    value = value,
                    level = level,
                    seq = seq
                )
                result.success(true)
            }
            "hidePillOverlay" -> {
                PillOverlayManager.updateState(
                    context = context,
                    active = false,
                    activityKey = null,
                    entityId = null,
                    displayName = null,
                    iconName = null,
                    targetType = null,
                    remainingSeconds = 0L,
                    dailyQuotaSeconds = 0L,
                    isBlocked = false
                )
                result.success(true)
            }
            "getPillHideWhenAppOpen" -> {
                result.success(AndroidProtectionStateStore.isPillHideWhenAppOpen(context))
            }
            "setPillHideWhenAppOpen" -> {
                val hide = call.argument<Boolean>("enabled") ?: false
                PillOverlayManager.setHideWhenAppOpen(context, hide)
                result.success(true)
            }
            "resetPillPosition" -> {
                PillOverlayManager.resetPosition(context)
                result.success(true)
            }
            "syncFilterGuardState" -> {
                val activeServices = call.argument<List<String>>("activeServices") ?: emptyList()
                val connectedBrowsers = call.argument<List<String>>("connectedExtensionBrowsers")
                val apiPort = call.argument<Number>("apiPort")?.toInt()
                val badgeText = call.argument<String>("badgeText")
                val openButtonText = call.argument<String>("openButtonText")
                val dismissButtonText = call.argument<String>("dismissButtonText")
                val reasonTemplate = call.argument<String>("reasonTemplate")
                val allowedPackages = call.argument<List<String>>("allowedPackages")
                val unsupportedBrowserReason = call.argument<String>("unsupportedBrowserReason")
                AndroidProtectionStateStore.setFilterGuardState(
                    context = context,
                    activeServices = activeServices,
                    badgeText = badgeText,
                    openButtonText = openButtonText,
                    dismissButtonText = dismissButtonText,
                    reasonTemplate = reasonTemplate,
                    connectedExtensionBrowsers = connectedBrowsers,
                    apiPort = apiPort,
                    allowedPackages = allowedPackages,
                    unsupportedBrowserReason = unsupportedBrowserReason
                )
                ChronosAccessibilityService.instance?.recheckFilterGuard()
                result.success(true)
            }
            "isUnknownBrowserPackage" -> {
                val pkg = call.argument<String>("packageName")
                result.success(ChronosAccessibilityService.isUnknownBrowserPackage(context, pkg))
            }
            "consumePendingFocusedBrowserService" -> {
                result.success(focusedBrowserQueue.consumePending())
            }
            "updatePomodoroTile" -> {
                val phase = call.argument<String>("phase") ?: QuickTilePolicy.PHASE_OFF
                val remaining = call.argument<Number>("remainingSeconds")?.toLong() ?: 0L
                QuickTileStore.save(context, phase, remaining)
                PomodoroTileService.requestRefresh(context)
                result.success(true)
            }
            "consumePendingTileAction" -> {
                result.success(pendingTileAction.getAndSet(null))
            }
            else -> result.notImplemented()
        }
    }

    override fun onListen(arguments: Any?, events: EventChannel.EventSink?) {
        if (session.isDetached || events == null) return
        eventSink = events
        session.bindAppSink { pkg ->
            if (!session.isDetached) {
                events.success(pkg)
            }
        }
        ChronosAccessibilityService.addForegroundAppListener(accessibilityListener)
        val initialApp = getForegroundApp()
        lastEmittedApp = initialApp
        try {
            if (!session.isDetached) {
                events.success(initialApp)
            }
        } catch (_: Throwable) {
        }
        mainHandler.removeCallbacks(pollRunnable)
        mainHandler.postDelayed(pollRunnable, POLL_INTERVAL_MS)
    }

    override fun onCancel(arguments: Any?) {
        ChronosAccessibilityService.removeForegroundAppListener(accessibilityListener)
        mainHandler.removeCallbacks(pollRunnable)
        session.bindAppSink(null)
        eventSink = null
    }

    private fun getForegroundApp(): String? {
        if (ChronosAccessibilityService.isAccessibilityActive(context)) {
            val fromAccessibility = ChronosAccessibilityService.currentForegroundPackage
            if (!fromAccessibility.isNullOrEmpty()) {
                return fromAccessibility
            }
        }
        return UsageStatsHelper.getForegroundApp(context)
    }

    private fun getForegroundSite(): String? {
        if (!ChronosAccessibilityService.isAccessibilityActive(context)) {
            return null
        }
        return ChronosAccessibilityService.currentBrowserHost
    }

    private fun startDnsVpn(result: MethodChannel.Result) {
        val prepareIntent = try {
            VpnService.prepare(context)
        } catch (_: Throwable) {
            result.success(false)
            return
        }
        if (prepareIntent == null) {
            try {
                ChronosDnsVpnService.start(context)
                result.success(true)
            } catch (_: Throwable) {
                result.success(false)
            }
            return
        }

        val activity = MainActivity.currentActivity()
        if (activity == null) {
            result.success(false)
            return
        }
        pendingVpnResult?.let { previous ->
            try {
                previous.success(false)
            } catch (_: Throwable) {
            }
        }
        pendingVpnResult = result
        try {
            @Suppress("DEPRECATION")
            activity.startActivityForResult(prepareIntent, REQUEST_CODE_VPN)
        } catch (_: Throwable) {
            pendingVpnResult = null
            result.success(false)
        }
    }

    private fun getPermissionsStatus(): Map<String, Boolean> {
        val usageStats = UsageStatsHelper.hasUsageStatsPermission(context)
        val notificationsEnabled = NotificationManagerCompat.from(context).areNotificationsEnabled() &&
            (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
                ContextCompat.checkSelfPermission(
                    context,
                    Manifest.permission.POST_NOTIFICATIONS
                ) == PackageManager.PERMISSION_GRANTED)
        val overlay = Settings.canDrawOverlays(context)
        val powerManager = context.getSystemService(Context.POWER_SERVICE) as? PowerManager
        val batteryIgnored = powerManager?.isIgnoringBatteryOptimizations(context.packageName) ?: false
        val accessibility = ChronosAccessibilityService.isAccessibilityActive(context)
        val vpn = try {
            VpnService.prepare(context) == null
        } catch (_: Throwable) {
            false
        }
        val deviceAdmin = ChronosDeviceAdminReceiver.isDeviceAdminActive(context)
        val deviceOwner = ChronosDeviceAdminReceiver.isDeviceOwnerApp(context)
        val writeSecureSettings = ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.WRITE_SECURE_SETTINGS
        ) == PackageManager.PERMISSION_GRANTED

        return mapOf(
            "usageStats" to usageStats,
            "notifications" to notificationsEnabled,
            "overlay" to overlay,
            "batteryOptimizationIgnored" to batteryIgnored,
            "accessibility" to accessibility,
            "vpn" to vpn,
            "deviceAdmin" to deviceAdmin,
            "deviceOwner" to deviceOwner,
            "writeSecureSettings" to writeSecureSettings
        )
    }

    private fun requestVpnConsent(result: MethodChannel.Result) {
        val prepareIntent = try {
            VpnService.prepare(context)
        } catch (_: Throwable) {
            null
        }
        if (prepareIntent == null) {
            result.success(openPermissionScreen("vpn_settings"))
            return
        }
        val activity = MainActivity.currentActivity()
        if (activity != null) {
            pendingVpnConsentResult?.let { prev ->
                try {
                    prev.success(false)
                } catch (_: Throwable) {
                }
            }
            pendingVpnConsentResult = result
            try {
                @Suppress("DEPRECATION")
                activity.startActivityForResult(prepareIntent, REQUEST_CODE_VPN_CONSENT)
                return
            } catch (_: Throwable) {
                pendingVpnConsentResult = null
            }
        }
        try {
            prepareIntent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            context.startActivity(prepareIntent)
            result.success(true)
        } catch (_: Throwable) {
            result.success(openPermissionScreen("vpn_settings"))
        }
    }

    private fun requestNotificationsPermissionOrSettings(result: MethodChannel.Result) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            val granted = ContextCompat.checkSelfPermission(
                context,
                Manifest.permission.POST_NOTIFICATIONS
            ) == PackageManager.PERMISSION_GRANTED
            val activity = MainActivity.currentActivity()
            if (!granted && activity != null) {
                pendingNotificationPermissionResult?.let { prev ->
                    try {
                        prev.success(false)
                    } catch (_: Throwable) {
                    }
                }
                pendingNotificationPermissionResult = result
                try {
                    ActivityCompat.requestPermissions(
                        activity,
                        arrayOf(Manifest.permission.POST_NOTIFICATIONS),
                        REQUEST_CODE_NOTIFICATIONS
                    )
                    return
                } catch (_: Throwable) {
                    pendingNotificationPermissionResult = null
                }
            }
        }
        result.success(openPermissionScreen("notifications"))
    }

    private fun requestDeviceAdmin(result: MethodChannel.Result) {
        if (ChronosDeviceAdminReceiver.isDeviceAdminActive(context)) {
            result.success(true)
            return
        }
        val intent = ChronosDeviceAdminReceiver.createAddAdminIntent(context)
        val activity = MainActivity.currentActivity()
        if (activity != null) {
            pendingDeviceAdminResult?.let { prev ->
                try {
                    prev.success(false)
                } catch (_: Throwable) {
                }
            }
            pendingDeviceAdminResult = result
            try {
                @Suppress("DEPRECATION")
                activity.startActivityForResult(intent, REQUEST_CODE_DEVICE_ADMIN)
                return
            } catch (_: Throwable) {
                pendingDeviceAdminResult = null
            }
        }
        try {
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            context.startActivity(intent)
            result.success(true)
        } catch (_: Throwable) {
            result.success(false)
        }
    }

    private fun copyToClipboard(text: String): Boolean {
        if (text.isEmpty()) return false
        return try {
            val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                ?: return false
            clipboard.setPrimaryClip(ClipData.newPlainText("Chronos", text))
            true
        } catch (_: Throwable) {
            false
        }
    }

    private fun openPermissionScreen(permission: String): Boolean {
        val pkgUri = Uri.fromParts("package", context.packageName, null)
        val candidates = when (permission) {
            "usageStats", "usage_access", "usage" -> listOf(
                Intent(Settings.ACTION_USAGE_ACCESS_SETTINGS, pkgUri),
                Intent(Settings.ACTION_USAGE_ACCESS_SETTINGS)
            )
            "accessibility" -> {
                val componentName = ComponentName(
                    context,
                    ChronosAccessibilityService::class.java
                ).flattenToString()
                val args = Bundle().apply {
                    putString(":settings:fragment_args_key", componentName)
                }
                listOf(
                    Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS).apply {
                        putExtra(":settings:fragment_args_key", componentName)
                        putExtra(":settings:show_fragment_args", args)
                    },
                    Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)
                )
            }
            "overlay" -> listOf(
                Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, pkgUri),
                Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION)
            )
            "notifications", "notification" -> listOf(
                Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).apply {
                    putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)
                },
                Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, pkgUri)
            )
            "batteryOptimization", "batteryOptimizationIgnored", "battery" -> listOf(
                Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, pkgUri),
                Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS)
            )
            "deviceAdmin", "device_admin" -> listOf(
                ChronosDeviceAdminReceiver.createAddAdminIntent(context)
            )
            "vpn", "vpn_settings" -> listOf(
                Intent(Settings.ACTION_VPN_SETTINGS),
                Intent(Settings.ACTION_WIRELESS_SETTINGS)
            )
            else -> listOf(
                Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, pkgUri)
            )
        }

        for (intent in candidates) {
            try {
                intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                context.startActivity(intent)
                return true
            } catch (_: Throwable) {
            }
        }
        return false
    }

    private fun sendNotification(
        title: String,
        body: String,
        urgency: String,
        expireTimeMs: Long,
        tag: String? = null
    ): Boolean {
        return try {
            if (!canPostNotifications(context)) {
                Log.w(TAG, "sendNotification skipped: notifications disabled or POST_NOTIFICATIONS missing")
                return false
            }
            val manager =
                context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
            ensureNotificationChannels(manager)

            val normUrgency = urgency.lowercase()
            val channelId = when (normUrgency) {
                "critical" -> ALERT_CRITICAL_CHANNEL_ID
                "low" -> ALERT_LOW_CHANNEL_ID
                else -> ALERT_CHANNEL_ID
            }
            val priority = when (normUrgency) {
                "critical" -> NotificationCompat.PRIORITY_HIGH
                "low" -> NotificationCompat.PRIORITY_LOW
                else -> NotificationCompat.PRIORITY_DEFAULT
            }

            val launchIntent = Intent(context, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            }
            val cleanTag = tag?.trim()?.takeIf { it.isNotEmpty() }
            val notifId = if (cleanTag != null) {
                BlockOverlayActionPolicy.stableNotificationId(cleanTag)
            } else {
                notificationIdCounter.incrementAndGet()
            }
            val contentIntent = PendingIntent.getActivity(
                context,
                notifId,
                launchIntent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
            )

            val builder = NotificationCompat.Builder(context, channelId)
                .setSmallIcon(context.applicationInfo.icon)
                .setContentTitle(title)
                .setContentText(body)
                .setStyle(NotificationCompat.BigTextStyle().bigText(body))
                .setPriority(priority)
                .setAutoCancel(true)
                .setContentIntent(contentIntent)

            // Keep alerts visible in the Android shade unless caller explicitly asks for a long timeout (> 15s).
            if (expireTimeMs > 15_000L) {
                builder.setTimeoutAfter(expireTimeMs)
            }

            manager.notify(notifId, builder.build())
            true
        } catch (t: Throwable) {
            Log.w(TAG, "sendNotification failed", t)
            false
        }
    }

    private fun isDoNotDisturbOn(): Boolean {
        val manager =
            context.getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager
                ?: return false
        val filter = manager.currentInterruptionFilter
        return filter != NotificationManager.INTERRUPTION_FILTER_ALL &&
            filter != NotificationManager.INTERRUPTION_FILTER_UNKNOWN
    }

    private fun openUrl(url: String): Boolean {
        val trimmed = url.trim()
        if (trimmed.isEmpty()) return false
        return try {
            val intent = Intent(Intent.ACTION_VIEW, Uri.parse(trimmed)).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            context.startActivity(intent)
            true
        } catch (_: Throwable) {
            false
        }
    }

    /**
     * Opens the system installer with an update already checked by the app. Android asks for the confirmation (and, the
     * first time, for the permission to install) and refuses an APK signed with another key.
     */
    private fun installApk(path: String): Boolean {
        return try {
            val apk = File(path).canonicalFile
            if (!apk.isFile || apk.extension != "apk" || !apk.startsWith(context.cacheDir.canonicalFile)) return false
            val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", apk)
            context.startActivity(
                Intent(Intent.ACTION_VIEW).apply {
                    setDataAndType(uri, "application/vnd.android.package-archive")
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_GRANT_READ_URI_PERMISSION)
                }
            )
            true
        } catch (e: Throwable) {
            Log.w(TAG, "installApk failed", e)
            false
        }
    }

    private fun openFile(path: String): Boolean {
        val trimmed = path.trim()
        if (trimmed.isEmpty()) return false
        return try {
            val uri = if (trimmed.startsWith("content://") || trimmed.startsWith("file://")) {
                Uri.parse(trimmed)
            } else {
                Uri.fromFile(File(trimmed))
            }
            val intent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, "*/*")
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            context.startActivity(intent)
            true
        } catch (_: Throwable) {
            false
        }
    }

    private fun getAppLabel(packageName: String): String? {
        val pkg = packageName.trim()
        if (pkg.isEmpty()) return null
        return try {
            val pm = context.packageManager
            val info = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                pm.getApplicationInfo(pkg, PackageManager.ApplicationInfoFlags.of(0))
            } else {
                @Suppress("DEPRECATION")
                pm.getApplicationInfo(pkg, 0)
            }
            pm.getApplicationLabel(info).toString().trim().takeIf { it.isNotEmpty() }
        } catch (_: Throwable) {
            null
        }
    }

    private fun pickBackupFile(result: MethodChannel.Result) {
        val activity = MainActivity.currentActivity()
        if (activity == null) {
            result.success(null)
            return
        }
        pendingPickBackupResult?.let { prev ->
            try {
                prev.success(null)
            } catch (_: Throwable) {
            }
        }
        pendingPickBackupResult = result
        try {
            val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = "*/*"
                putExtra(
                    Intent.EXTRA_MIME_TYPES,
                    arrayOf("application/json", "text/plain", "application/octet-stream")
                )
            }
            @Suppress("DEPRECATION")
            activity.startActivityForResult(intent, REQUEST_CODE_PICK_BACKUP_FILE)
        } catch (_: Throwable) {
            pendingPickBackupResult = null
            result.success(null)
        }
    }

    private fun detectInstalledBrowsers(): List<Map<String, Any>> {
        val pm = context.packageManager
        val detected = mutableListOf<Map<String, Any>>()
        for (spec in KNOWN_BROWSERS) {
            if (isPackageInstalled(pm, spec.packageName)) {
                detected.add(
                    mapOf(
                        "id" to spec.id,
                        "name" to spec.name,
                        "family" to spec.family,
                        "packageName" to spec.packageName,
                        "executable" to spec.packageName,
                        "configDir" to "",
                        "isConfigured" to true
                    )
                )
            }
        }
        return detected
    }

    private fun isPackageInstalled(pm: PackageManager, packageName: String): Boolean {
        return try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                pm.getPackageInfo(packageName, PackageManager.PackageInfoFlags.of(0))
            } else {
                @Suppress("DEPRECATION")
                pm.getPackageInfo(packageName, 0)
            }
            true
        } catch (_: PackageManager.NameNotFoundException) {
            false
        } catch (_: Throwable) {
            false
        }
    }

    private data class BrowserSpec(
        val id: String,
        val name: String,
        val family: String,
        val packageName: String
    )

    companion object {
        const val CHANNEL_NAME = "chronos/platform"
        const val TILE_CHANNEL_NAME = "chronos/tile"
        const val EVENT_CHANNEL_NAME = "chronos/platform/events"
        const val SITE_EVENT_CHANNEL_NAME = "chronos/platform/site_events"
        const val SYSTEM_EVENT_CHANNEL_NAME = "chronos/platform/system_events"
        const val REQUEST_CODE_VPN = 4503
        const val REQUEST_CODE_DEVICE_ADMIN = 4504
        const val REQUEST_CODE_VPN_CONSENT = 4505
        const val REQUEST_CODE_NOTIFICATIONS = 4506
        const val REQUEST_CODE_PICK_BACKUP_FILE = 4507
        private const val TAG = "ChronosChannel"
        private const val INSTALLED_APP_ICON_PX = 48
        private const val ALERT_CHANNEL_ID = "chronos_alerts"
        private const val ALERT_CRITICAL_CHANNEL_ID = "chronos_alerts_critical"
        private const val ALERT_LOW_CHANNEL_ID = "chronos_alerts_low"
        private const val ANTI_CHEAT_CHANNEL_ID = "chronos_anti_cheat_alerts"
        private const val ACCESSIBILITY_DISABLED_NOTIFICATION_ID = 1002
        private const val PREFS_NAME = "chronos_platform_prefs"
        private const val KEY_AUTOSTART_ENABLED = "autostart_enabled"
        private const val POLL_INTERVAL_MS = 2000L
        private val notificationIdCounter = AtomicInteger(2000)
        private val installedAppsExecutor = Executors.newSingleThreadExecutor()
        private val mainCompanionHandler = Handler(Looper.getMainLooper())
        private val channelRouter = ChronosChannelRouter()
        @Volatile
        private var activeChannel: ChronosPlatformChannel? = null
        @Volatile
        private var pendingVpnResult: MethodChannel.Result? = null
        @Volatile
        private var pendingDeviceAdminResult: MethodChannel.Result? = null
        @Volatile
        private var pendingVpnConsentResult: MethodChannel.Result? = null
        @Volatile
        private var pendingNotificationPermissionResult: MethodChannel.Result? = null
        @Volatile
        private var pendingPickBackupResult: MethodChannel.Result? = null
        private val focusedBrowserQueue = FocusedBrowserLaunchQueue()
        private val pendingTileAction = AtomicReference<String?>(null)

        /** True when a Dart engine (app aberto ou motor headless) está ligado ao canal. */
        fun isDartReachable(): Boolean {
            val ch = activeChannel ?: return false
            return !ch.session.isDetached
        }

        /**
         * Chama `tile:start` / `tile:stop` no Dart. [onResult] recebe a resposta, ou null em erro
         * (ex.: handler ainda não registrado). Devolve false se não há motor para chamar.
         */
        fun invokeTileMethod(method: String, onResult: (TileDartResult?) -> Unit): Boolean {
            val ch = activeChannel ?: return false
            if (ch.session.isDetached) return false
            return try {
                ch.tileChannel.invokeMethod(method, null, object : MethodChannel.Result {
                    override fun success(result: Any?) = onResult(TileDartResult.fromMap(result))
                    override fun error(code: String, message: String?, details: Any?) = onResult(null)
                    override fun notImplemented() = onResult(null)
                })
                true
            } catch (_: Throwable) {
                false
            }
        }

        /** Guarda a ação do bloco para o Dart executar ao abrir e avisa um Dart já aberto. */
        fun setPendingTileAction(action: String) {
            pendingTileAction.set(action)
            dispatchSystemEvent(mapOf("type" to "tile_action"))
        }

        private val KNOWN_BROWSERS = listOf(
            BrowserSpec("chrome", "Google Chrome", "chromium", "com.android.chrome"),
            BrowserSpec("chrome-beta", "Google Chrome Beta", "chromium", "com.chrome.beta"),
            BrowserSpec("chrome-dev", "Google Chrome Dev", "chromium", "com.chrome.dev"),
            BrowserSpec("chrome-canary", "Google Chrome Canary", "chromium", "com.chrome.canary"),
            BrowserSpec("chromium", "Chromium", "chromium", "org.chromium.chrome"),
            BrowserSpec("brave", "Brave Browser", "chromium", "com.brave.browser"),
            BrowserSpec("edge", "Microsoft Edge", "chromium", "com.microsoft.emmx"),
            BrowserSpec("samsung", "Samsung Internet", "chromium", "com.sec.android.app.sbrowser"),
            BrowserSpec("vivaldi", "Vivaldi", "chromium", "com.vivaldi.browser"),
            BrowserSpec("opera", "Opera", "chromium", "com.opera.browser"),
            BrowserSpec("firefox", "Firefox", "firefox", "org.mozilla.firefox"),
            BrowserSpec("firefox-beta", "Firefox Beta", "firefox", "org.mozilla.firefox_beta"),
            BrowserSpec("fenix", "Firefox Nightly", "firefox", "org.mozilla.fenix"),
            BrowserSpec("firefox-focus", "Firefox Focus", "firefox", "org.mozilla.focus"),
            BrowserSpec("iceraven", "Iceraven", "firefox", "io.github.forkmaintainers.iceraven"),
            BrowserSpec("mull", "Mull", "firefox", "us.spotco.fennec_dos"),
            BrowserSpec("waterfox", "Waterfox", "firefox", "net.waterfox.android.release")
        )

        fun register(context: Context, messenger: BinaryMessenger): ChronosPlatformChannel {
            val handler = ChronosPlatformChannel(context.applicationContext, messenger)
            activeChannel = handler
            return handler
        }

        fun unregister(messenger: BinaryMessenger?) {
            if (messenger == null) return
            channelRouter.detach(messenger)
            val current = activeChannel
            if (current != null && current.messenger === messenger) {
                activeChannel = null
            }
        }

        fun getExportDirectoryPath(context: Context): String {
            val appCtx = context.applicationContext
            val externalDocs = try {
                appCtx.getExternalFilesDir(Environment.DIRECTORY_DOCUMENTS)
            } catch (_: Throwable) {
                null
            }
            val dir = externalDocs ?: File(appCtx.filesDir, "Documents")
            try {
                if (!dir.exists()) {
                    dir.mkdirs()
                }
            } catch (_: Throwable) {
            }
            return dir.absolutePath
        }

        fun shareOrSaveExport(context: Context, filePath: String, mimeType: String, title: String): String? {
            val sourceFile = File(filePath)
            if (!sourceFile.exists() || !sourceFile.isFile) return null

            var savedDestination: String? = null

            // 1. Save copy to public Downloads/Chronos/ via MediaStore on Android 10+ (Q+) or Environment
            try {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    val resolver = context.contentResolver
                    val values = ContentValues().apply {
                        put(MediaStore.MediaColumns.DISPLAY_NAME, sourceFile.name)
                        put(MediaStore.MediaColumns.MIME_TYPE, mimeType)
                        put(MediaStore.MediaColumns.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/Chronos")
                    }
                    val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
                    if (uri != null) {
                        resolver.openOutputStream(uri)?.use { out ->
                            sourceFile.inputStream().use { input ->
                                input.copyTo(out)
                            }
                        }
                        savedDestination = "Download/Chronos/${sourceFile.name}"
                    }
                } else {
                    val dlDir = File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), "Chronos")
                    if (!dlDir.exists()) dlDir.mkdirs()
                    val destFile = File(dlDir, sourceFile.name)
                    sourceFile.copyTo(destFile, overwrite = true)
                    savedDestination = destFile.absolutePath
                }
            } catch (e: Throwable) {
                Log.w(TAG, "saveToDownloads error: $e")
            }

            // 2. Open Android share sheet via FileProvider
            try {
                val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", sourceFile)
                val shareIntent = Intent(Intent.ACTION_SEND).apply {
                    type = mimeType
                    putExtra(Intent.EXTRA_STREAM, uri)
                    putExtra(Intent.EXTRA_SUBJECT, title)
                    addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                val chooser = Intent.createChooser(shareIntent, title).apply {
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                context.startActivity(chooser)
            } catch (e: Throwable) {
                Log.w(TAG, "shareFile error: $e")
            }

            return savedDestination ?: sourceFile.absolutePath
        }

        private fun copyPickedUriToCache(context: Context, uri: Uri): String? {
            return try {
                val resolver = context.contentResolver
                var fileName = "picked-chronos-backup.json"
                resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                    if (c.moveToFirst()) {
                        val idx = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                        if (idx >= 0) {
                            c.getString(idx)?.trim()?.takeIf { it.isNotEmpty() }?.let { raw ->
                                fileName = raw.replace(Regex("[^A-Za-z0-9._-]"), "_")
                            }
                        }
                    }
                }
                val dst = File(context.cacheDir, fileName)
                resolver.openInputStream(uri)?.use { input ->
                    dst.outputStream().use { output ->
                        input.copyTo(output)
                    }
                } ?: return null
                dst.absolutePath
            } catch (_: Throwable) {
                null
            }
        }

        fun handleActivityResult(
            context: Context,
            requestCode: Int,
            resultCode: Int,
            data: Intent? = null
        ) {
            if (requestCode == REQUEST_CODE_PICK_BACKUP_FILE) {
                val pending = pendingPickBackupResult ?: return
                pendingPickBackupResult = null
                val uri = if (resultCode == Activity.RESULT_OK) data?.data else null
                if (uri == null) {
                    pending.success(null)
                    return
                }
                installedAppsExecutor.execute {
                    val path = copyPickedUriToCache(context.applicationContext, uri)
                    mainCompanionHandler.post { pending.success(path) }
                }
                return
            }
            if (requestCode == REQUEST_CODE_DEVICE_ADMIN) {
                val pending = pendingDeviceAdminResult ?: return
                pendingDeviceAdminResult = null
                val active = ChronosDeviceAdminReceiver.isDeviceAdminActive(context.applicationContext)
                pending.success(active || resultCode == Activity.RESULT_OK)
                return
            }
            if (requestCode == REQUEST_CODE_VPN_CONSENT) {
                val pending = pendingVpnConsentResult ?: return
                pendingVpnConsentResult = null
                val granted = resultCode == Activity.RESULT_OK ||
                    (try { VpnService.prepare(context.applicationContext) == null } catch (_: Throwable) { false })
                pending.success(granted)
                return
            }
            if (requestCode != REQUEST_CODE_VPN) return
            val pending = pendingVpnResult ?: return
            pendingVpnResult = null
            if (resultCode == Activity.RESULT_OK) {
                try {
                    ChronosDnsVpnService.start(context.applicationContext)
                    pending.success(true)
                } catch (_: Throwable) {
                    pending.success(false)
                }
            } else {
                pending.success(false)
            }
        }

        fun handleRequestPermissionsResult(
            activity: Activity,
            requestCode: Int,
            grantResults: IntArray
        ) {
            if (requestCode != REQUEST_CODE_NOTIFICATIONS) return
            val pending = pendingNotificationPermissionResult ?: return
            pendingNotificationPermissionResult = null
            val granted = grantResults.isNotEmpty() && grantResults[0] == PackageManager.PERMISSION_GRANTED
            if (granted) {
                pending.success(true)
                return
            }
            val showRationale = ActivityCompat.shouldShowRequestPermissionRationale(
                activity,
                Manifest.permission.POST_NOTIFICATIONS
            )
            if (!showRationale) {
                try {
                    val intent = Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).apply {
                        putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName)
                        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    }
                    activity.startActivity(intent)
                    pending.success(true)
                    return
                } catch (_: Throwable) {
                }
            }
            pending.success(false)
        }

        fun readBootCount(context: Context): Long {
            return try {
                Settings.Global.getInt(context.contentResolver, Settings.Global.BOOT_COUNT, -1).toLong()
            } catch (_: Throwable) {
                -1L
            }
        }

        private fun dispatchSystemEvent(payload: Map<String, Any?>): Boolean {
            if (!channelRouter.hasActiveSystemSink()) return false
            mainCompanionHandler.post {
                channelRouter.emitSystemEvent(payload)
            }
            return true
        }

        fun reportNativeTamperEvent(
            context: Context,
            kind: String,
            detail: String,
            applyPenaltyIfConfigured: Boolean
        ) {
            val payload = mapOf<String, Any?>(
                "type" to "tamper",
                "kind" to kind,
                "detail" to detail,
                "applyPenaltyIfConfigured" to applyPenaltyIfConfigured,
                "atUtc" to (System.currentTimeMillis() / 1000L)
            )
            if (!dispatchSystemEvent(payload)) {
                AndroidProtectionStateStore.queueTamperEvent(
                    context = context,
                    kind = kind,
                    detail = detail,
                    applyPenaltyIfConfigured = applyPenaltyIfConfigured
                )
            }
        }

        fun buildMonotonicClockInfoPayload(
            elapsedRealtimeMs: Long,
            wallNowSecs: Long,
            bootCount: Long,
            timeZoneId: String = java.util.TimeZone.getDefault().id
        ): Map<String, Any?> {
            return mapOf(
                "elapsedRealtimeMs" to elapsedRealtimeMs,
                "wallNowSecs" to wallNowSecs,
                "bootCount" to bootCount,
                "timeZoneId" to timeZoneId
            )
        }

        fun buildTimeChangedPayload(
            action: String,
            elapsedRealtimeMs: Long,
            wallNowSecs: Long,
            bootCount: Long,
            timeZoneId: String = java.util.TimeZone.getDefault().id
        ): Map<String, Any?> {
            return mapOf<String, Any?>(
                "type" to "time_changed",
                "action" to action,
                "elapsedRealtimeMs" to elapsedRealtimeMs,
                "wallNowSecs" to wallNowSecs,
                "bootCount" to bootCount,
                "timeZoneId" to timeZoneId
            )
        }

        fun notifyTimeChanged(context: Context, action: String) {
            val appCtx = context.applicationContext
            val tzId = java.util.TimeZone.getDefault().id
            val hasSink = channelRouter.hasActiveSystemSink()
            Log.i("ChronosTz", "ChronosPlatformChannel.notifyTimeChanged action=$action kotlinTz=$tzId hasSink=$hasSink")
            val payload = buildTimeChangedPayload(
                action = action,
                elapsedRealtimeMs = SystemClock.elapsedRealtime(),
                wallNowSecs = System.currentTimeMillis() / 1000L,
                bootCount = readBootCount(appCtx),
                timeZoneId = tzId
            )
            if (!dispatchSystemEvent(payload)) {
                AndroidProtectionStateStore.setPendingTimeChanged(appCtx, true)
                try {
                    if (isAutostartEnabled(appCtx)) {
                        ChronosForegroundService.start(appCtx)
                    }
                } catch (_: Throwable) {
                }
            }
        }

        fun notifyAccessibilityStateChanged(context: Context, enabled: Boolean) {
            dispatchSystemEvent(
                mapOf(
                    "type" to "accessibility_changed",
                    "enabled" to enabled
                )
            )
        }

        fun notifyScreenLockChanged(locked: Boolean) {
            dispatchSystemEvent(mapOf("type" to if (locked) "screen_locked" else "screen_unlocked"))
        }

        fun notifyBlockOverlayDismissed(packageName: String?) {
            dispatchSystemEvent(
                mapOf(
                    "type" to "overlay_dismissed",
                    "packageName" to packageName
                )
            )
        }

        fun onOpenFocusedBrowserIntent(
            serviceId: String?,
            launchedFromHistory: Boolean = false,
            requestId: Long? = null
        ) {
            val clean = focusedBrowserQueue.enqueueFromIntent(
                serviceId = serviceId,
                launchedFromHistory = launchedFromHistory,
                requestId = requestId
            ) ?: return
            dispatchSystemEvent(
                mapOf(
                    "type" to "open_focused_browser",
                    "serviceId" to clean
                )
            )
        }

        fun canPostNotifications(context: Context): Boolean {
            val appCtx = context.applicationContext
            if (!NotificationManagerCompat.from(appCtx).areNotificationsEnabled()) {
                return false
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                val granted = ContextCompat.checkSelfPermission(
                    appCtx,
                    Manifest.permission.POST_NOTIFICATIONS
                ) == PackageManager.PERMISSION_GRANTED
                if (!granted) return false
            }
            return true
        }

        fun ensureNotificationChannels(manager: NotificationManager) {
            if (manager.getNotificationChannel(ALERT_CHANNEL_ID) == null) {
                manager.createNotificationChannel(
                    NotificationChannel(
                        ALERT_CHANNEL_ID,
                        "Chronos Alerts",
                        NotificationManager.IMPORTANCE_DEFAULT
                    ).apply {
                        description = "Avisos de cota, Pomodoro e foco do Chronos"
                    }
                )
            }
            if (manager.getNotificationChannel(ALERT_CRITICAL_CHANNEL_ID) == null) {
                manager.createNotificationChannel(
                    NotificationChannel(
                        ALERT_CRITICAL_CHANNEL_ID,
                        "Chronos Critical Alerts",
                        NotificationManager.IMPORTANCE_HIGH
                    ).apply {
                        description = "Alertas críticos de fim de cota e Anti-Burla"
                    }
                )
            }
            if (manager.getNotificationChannel(ALERT_LOW_CHANNEL_ID) == null) {
                manager.createNotificationChannel(
                    NotificationChannel(
                        ALERT_LOW_CHANNEL_ID,
                        "Chronos Monitoring",
                        NotificationManager.IMPORTANCE_LOW
                    ).apply {
                        description = "Avisos silenciosos de monitoramento de aplicativos"
                        setShowBadge(false)
                    }
                )
            }
            if (manager.getNotificationChannel(ANTI_CHEAT_CHANNEL_ID) == null) {
                manager.createNotificationChannel(
                    NotificationChannel(
                        ANTI_CHEAT_CHANNEL_ID,
                        "Chronos Anti-Burla",
                        NotificationManager.IMPORTANCE_HIGH
                    ).apply {
                        description = "Alertas persistentes quando a proteção do Chronos é desativada"
                    }
                )
            }
        }

        fun showAccessibilityDisabledNotification(
            context: Context,
            titleOverride: String? = null,
            bodyOverride: String? = null
        ): Boolean {
            return try {
                val appCtx = context.applicationContext
                if (!canPostNotifications(appCtx)) {
                    return false
                }
                val manager =
                    appCtx.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
                ensureNotificationChannels(manager)

                val componentName = ComponentName(
                    appCtx,
                    ChronosAccessibilityService::class.java
                ).flattenToString()
                val args = Bundle().apply {
                    putString(":settings:fragment_args_key", componentName)
                }
                val openSettingsIntent = Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS).apply {
                    putExtra(":settings:fragment_args_key", componentName)
                    putExtra(":settings:show_fragment_args", args)
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                val pendingIntent = PendingIntent.getActivity(
                    appCtx,
                    ACCESSIBILITY_DISABLED_NOTIFICATION_ID,
                    openSettingsIntent,
                    PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
                )

                val title = titleOverride?.takeIf { it.isNotBlank() }
                    ?: AndroidProtectionStateStore.getA11yDisabledNotifTitle(appCtx)
                val body = bodyOverride?.takeIf { it.isNotBlank() }
                    ?: AndroidProtectionStateStore.getA11yDisabledNotifBody(appCtx)

                val notification = NotificationCompat.Builder(appCtx, ANTI_CHEAT_CHANNEL_ID)
                    .setSmallIcon(appCtx.applicationInfo.icon)
                    .setContentTitle(title)
                    .setContentText(body)
                    .setStyle(NotificationCompat.BigTextStyle().bigText(body))
                    .setPriority(NotificationCompat.PRIORITY_HIGH)
                    .setCategory(NotificationCompat.CATEGORY_ERROR)
                    .setOngoing(true)
                    .setAutoCancel(false)
                    .setOnlyAlertOnce(true)
                    .setContentIntent(pendingIntent)
                    .build()

                manager.notify(ACCESSIBILITY_DISABLED_NOTIFICATION_ID, notification)
                true
            } catch (_: Throwable) {
                false
            }
        }

        fun hideAccessibilityDisabledNotification(context: Context) {
            try {
                val manager = context.applicationContext.getSystemService(Context.NOTIFICATION_SERVICE)
                    as? NotificationManager
                manager?.cancel(ACCESSIBILITY_DISABLED_NOTIFICATION_ID)
            } catch (_: Throwable) {
            }
        }

        fun resolveAndroidDeviceName(context: Context): String {
            fun valid(raw: String?): String? {
                val trimmed = raw?.trim().orEmpty()
                if (trimmed.isEmpty()) return null
                val lower = trimmed.lowercase()
                if (lower == "localhost" || lower == "localhost.localdomain" || lower == "unknown") {
                    return null
                }
                return trimmed
            }
            valid(
                try {
                    Settings.Global.getString(context.contentResolver, Settings.Global.DEVICE_NAME)
                } catch (_: Throwable) {
                    null
                }
            )?.let { return it }
            valid(
                try {
                    Settings.Secure.getString(context.contentResolver, "bluetooth_name")
                } catch (_: Throwable) {
                    null
                }
            )?.let { return it }
            val mfg = Build.MANUFACTURER?.trim().orEmpty()
            val model = Build.MODEL?.trim().orEmpty()
            val combined = when {
                model.isEmpty() -> mfg
                mfg.isEmpty() || model.lowercase().startsWith(mfg.lowercase()) -> model
                else -> "$mfg $model"
            }
            return valid(combined) ?: "Android"
        }

        fun isAutostartEnabled(context: Context): Boolean {
            val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            return prefs.getBoolean(KEY_AUTOSTART_ENABLED, true)
        }

        fun setAutostartEnabled(context: Context, enabled: Boolean): Boolean {
            return try {
                val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                prefs.edit().putBoolean(KEY_AUTOSTART_ENABLED, enabled).apply()
                val receiver = ComponentName(context, BootCompletedReceiver::class.java)
                val newState = if (enabled) {
                    PackageManager.COMPONENT_ENABLED_STATE_ENABLED
                } else {
                    PackageManager.COMPONENT_ENABLED_STATE_DISABLED
                }
                context.packageManager.setComponentEnabledSetting(
                    receiver,
                    newState,
                    PackageManager.DONT_KILL_APP
                )
                true
            } catch (_: Throwable) {
                false
            }
        }
    }
}
