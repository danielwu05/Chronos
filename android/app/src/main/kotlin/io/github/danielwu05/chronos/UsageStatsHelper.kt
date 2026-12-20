package io.github.danielwu05.chronos

import android.app.AppOpsManager
import android.app.usage.UsageEvents
import android.app.usage.UsageStatsManager
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.os.Process
import java.time.LocalDate
import java.time.ZoneId

object UsageStatsHelper {
    fun hasUsageStatsPermission(context: Context): Boolean {
        val appOps = context.getSystemService(Context.APP_OPS_SERVICE) as? AppOpsManager
            ?: return false
        val mode = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            appOps.unsafeCheckOpNoThrow(
                AppOpsManager.OPSTR_GET_USAGE_STATS,
                Process.myUid(),
                context.packageName
            )
        } else {
            @Suppress("DEPRECATION")
            appOps.checkOpNoThrow(
                AppOpsManager.OPSTR_GET_USAGE_STATS,
                Process.myUid(),
                context.packageName
            )
        }
        return if (mode == AppOpsManager.MODE_DEFAULT) {
            context.checkCallingOrSelfPermission(android.Manifest.permission.PACKAGE_USAGE_STATS) ==
                PackageManager.PERMISSION_GRANTED
        } else {
            mode == AppOpsManager.MODE_ALLOWED
        }
    }

    fun getForegroundApp(context: Context): String? {
        if (!hasUsageStatsPermission(context)) return null
        val usageStatsManager =
            context.getSystemService(Context.USAGE_STATS_SERVICE) as? UsageStatsManager
                ?: return null

        val now = System.currentTimeMillis()
        val windowStart = now - 15 * 60 * 1000L
        val events = usageStatsManager.queryEvents(windowStart, now)
        val event = UsageEvents.Event()
        var latestPackage: String? = null
        var latestTimestamp = 0L

        while (events.hasNextEvent()) {
            events.getNextEvent(event)
            if (event.eventType == UsageEvents.Event.ACTIVITY_RESUMED &&
                event.timeStamp >= latestTimestamp &&
                !event.packageName.isNullOrEmpty()
            ) {
                latestTimestamp = event.timeStamp
                latestPackage = event.packageName
            }
        }

        if (latestPackage != null) {
            return latestPackage
        }

        // Fallback to aggregated queryUsageStats over the last hour if no recent events exist.
        val stats = usageStatsManager.queryUsageStats(
            UsageStatsManager.INTERVAL_DAILY,
            now - 60 * 60 * 1000L,
            now
        ) ?: return null

        return stats
            .filter { it.totalTimeInForeground > 0 && !it.packageName.isNullOrEmpty() }
            .maxByOrNull { it.lastTimeUsed }
            ?.packageName
    }

    fun getDailyUsageByPackage(context: Context): Map<String, Long> {
        if (!hasUsageStatsPermission(context)) return emptyMap()
        val usageStatsManager =
            context.getSystemService(Context.USAGE_STATS_SERVICE) as? UsageStatsManager
                ?: return emptyMap()

        val zone = ZoneId.systemDefault()
        val startOfDayMillis = LocalDate.now(zone)
            .atStartOfDay(zone)
            .toInstant()
            .toEpochMilli()
        val nowMillis = System.currentTimeMillis()

        val aggregated = usageStatsManager.queryAndAggregateUsageStats(startOfDayMillis, nowMillis)
        val result = mutableMapOf<String, Long>()
        for ((pkg, stats) in aggregated) {
            val fgMs = stats.totalTimeInForeground
            if (pkg.isNotEmpty() && fgMs > 0L) {
                result[pkg] = fgMs
            }
        }
        return result
    }
}
