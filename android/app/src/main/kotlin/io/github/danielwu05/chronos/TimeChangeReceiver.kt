package io.github.danielwu05.chronos

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log

class TimeChangeReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent?) {
        val action = intent?.action ?: return
        Log.i("ChronosTz", "TimeChangeReceiver.onReceive action=$action kotlinTz=${java.util.TimeZone.getDefault().id}")
        if (action == Intent.ACTION_TIME_CHANGED ||
            action == Intent.ACTION_TIMEZONE_CHANGED
        ) {
            ChronosPlatformChannel.notifyTimeChanged(context, action)
        }
    }
}
