package io.github.danielwu05.chronos

import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context

/**
 * Periodic watchdog job that restarts [ChronosForegroundService] if the process
 * was killed by memory pressure or swiped from Recents while Anti-Burla or
 * autostart is enabled. Note that Android `am force-stop` places the package in
 * `FLAG_STOPPED` and cancels all scheduled jobs until the user reopens Chronos.
 */
class ChronosWatchdogJobService : JobService() {

    override fun onStartJob(params: JobParameters?): Boolean {
        val appCtx = applicationContext
        val shouldRun = AndroidProtectionStateStore.isAntiCheatActive(appCtx) ||
            ChronosPlatformChannel.isAutostartEnabled(appCtx)
        if (shouldRun && !ChronosForegroundService.isRunning) {
            try {
                ChronosForegroundService.start(appCtx)
            } catch (_: Throwable) {
            }
        }
        return false
    }

    override fun onStopJob(params: JobParameters?): Boolean = false

    companion object {
        private const val JOB_ID = 7001
        private const val PERIOD_MS = 15L * 60L * 1000L

        fun schedule(context: Context) {
            try {
                val appCtx = context.applicationContext
                val scheduler = appCtx.getSystemService(Context.JOB_SCHEDULER_SERVICE) as? JobScheduler
                    ?: return
                val existing = scheduler.getPendingJob(JOB_ID)
                if (existing != null) return
                val info = JobInfo.Builder(
                    JOB_ID,
                    ComponentName(appCtx, ChronosWatchdogJobService::class.java)
                )
                    .setPeriodic(PERIOD_MS)
                    .setPersisted(true)
                    .build()
                scheduler.schedule(info)
            } catch (_: Throwable) {
            }
        }

        fun cancel(context: Context) {
            try {
                val scheduler = context.applicationContext.getSystemService(Context.JOB_SCHEDULER_SERVICE)
                    as? JobScheduler ?: return
                scheduler.cancel(JOB_ID)
            } catch (_: Throwable) {
            }
        }
    }
}
