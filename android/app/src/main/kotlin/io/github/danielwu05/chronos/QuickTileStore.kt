package io.github.danielwu05.chronos

import android.content.Context

/** Último estado do Pomodoro empurrado pelo Dart; o bloco lê daqui (funciona sem motor Dart). */
object QuickTileStore {
    private const val PREFS_NAME = "chronos_quick_tile"
    private const val KEY_PHASE = "phase"
    private const val KEY_ENDS_AT_MS = "ends_at_ms"

    data class Snapshot(val phase: String, val endsAtMs: Long) {
        fun remainingSeconds(nowMs: Long): Long = maxOf(0L, (endsAtMs - nowMs + 999L) / 1000L)
    }

    private fun prefs(context: Context) =
        context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    fun save(context: Context, phase: String, remainingSeconds: Long, nowMs: Long = System.currentTimeMillis()) {
        val active = QuickTilePolicy.isActive(phase)
        prefs(context).edit()
            .putString(KEY_PHASE, if (active) phase else QuickTilePolicy.PHASE_OFF)
            .putLong(KEY_ENDS_AT_MS, if (active) nowMs + remainingSeconds * 1000L else 0L)
            .apply()
    }

    fun read(context: Context): Snapshot {
        val sp = prefs(context)
        return Snapshot(
            phase = sp.getString(KEY_PHASE, QuickTilePolicy.PHASE_OFF) ?: QuickTilePolicy.PHASE_OFF,
            endsAtMs = sp.getLong(KEY_ENDS_AT_MS, 0L)
        )
    }
}
