package io.github.danielwu05.chronos

import android.app.PendingIntent
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.graphics.drawable.Icon
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Bloco "Chronos foco" do painel rápido. Toda a lógica de foco fica no Rust (via Dart);
 * aqui só decidimos o que o toque faz ([QuickTilePolicy]) e desenhamos o estado.
 */
class PomodoroTileService : TileService() {
    private val handler = Handler(Looper.getMainLooper())
    private val ticker = object : Runnable {
        override fun run() {
            refreshTile()
            handler.postDelayed(this, 1000L)
        }
    }

    override fun onStartListening() {
        super.onStartListening()
        handler.removeCallbacks(ticker)
        handler.post(ticker)
    }

    override fun onStopListening() {
        handler.removeCallbacks(ticker)
        super.onStopListening()
    }

    override fun onClick() {
        super.onClick()
        val ctx = applicationContext
        val phase = QuickTileStore.read(ctx).phase
        val pending = QuickTilePolicy.pendingActionFor(phase)
        when (
            QuickTilePolicy.onTap(
                phase = phase,
                antiCheatActive = AndroidProtectionStateStore.isAntiCheatActive(ctx),
                dartEngineAlive = ChronosPlatformChannel.isDartReachable()
            )
        ) {
            TileTapAction.START -> callDart("tile:start", pending)
            TileTapAction.STOP -> callDart("tile:stop", pending)
            TileTapAction.OPEN_APP -> openApp(pending)
        }
    }

    private fun callDart(method: String, pendingAction: String) {
        val finished = AtomicBoolean(false)
        val timeout = Runnable {
            if (finished.compareAndSet(false, true)) openApp(pendingAction)
        }
        handler.postDelayed(timeout, DART_TIMEOUT_MS)
        val sent = ChronosPlatformChannel.invokeTileMethod(method) { result ->
            if (!finished.compareAndSet(false, true)) return@invokeTileMethod
            handler.removeCallbacks(timeout)
            when {
                result == null -> openApp(pendingAction)
                result.error == "anti_cheat" -> {
                    QuickTileStore.save(applicationContext, result.phase, result.remainingSeconds)
                    openApp(QuickTilePolicy.ACTION_STOP)
                }
                else -> QuickTileStore.save(applicationContext, result.phase, result.remainingSeconds)
            }
            refreshTile()
        }
        if (!sent && finished.compareAndSet(false, true)) {
            handler.removeCallbacks(timeout)
            openApp(pendingAction)
        }
    }

    private fun openApp(pendingAction: String) {
        ChronosPlatformChannel.setPendingTileAction(pendingAction)
        val intent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP or
                Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startActivityAndCollapse(
                PendingIntent.getActivity(
                    this,
                    0,
                    intent,
                    PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
                )
            )
        } else {
            @Suppress("DEPRECATION")
            startActivityAndCollapse(intent)
        }
    }

    private fun refreshTile() {
        val tile = qsTile ?: return
        val snap = QuickTileStore.read(applicationContext)
        val active = QuickTilePolicy.isActive(snap.phase)
        tile.state = if (active) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
        tile.label = getString(R.string.tile_label)
        tile.icon = Icon.createWithResource(this, R.drawable.ic_tile_chronos)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            tile.subtitle = QuickTilePolicy.subtitle(
                phase = snap.phase,
                remainingSeconds = snap.remainingSeconds(System.currentTimeMillis()),
                sdkInt = Build.VERSION.SDK_INT
            )
        }
        tile.updateTile()
    }

    companion object {
        private const val DART_TIMEOUT_MS = 3000L

        /** Pede ao sistema para reabrir o bloco (se visível) com o estado novo. */
        fun requestRefresh(context: Context) {
            try {
                requestListeningState(
                    context.applicationContext,
                    ComponentName(context.applicationContext, PomodoroTileService::class.java)
                )
            } catch (_: Throwable) {
            }
        }
    }
}
