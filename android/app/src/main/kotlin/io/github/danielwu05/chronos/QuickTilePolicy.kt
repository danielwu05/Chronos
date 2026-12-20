package io.github.danielwu05.chronos

enum class TileTapAction { START, STOP, OPEN_APP }

/** Resposta do Dart (canal `chronos/tile`) a `tile:start` / `tile:stop`. */
data class TileDartResult(
    val success: Boolean,
    val error: String,
    val phase: String,
    val remainingSeconds: Long
) {
    companion object {
        fun fromMap(raw: Any?): TileDartResult? {
            val map = raw as? Map<*, *> ?: return null
            return TileDartResult(
                success = map["success"] as? Boolean ?: false,
                error = map["error"] as? String ?: "",
                phase = map["phase"] as? String ?: QuickTilePolicy.PHASE_OFF,
                remainingSeconds = (map["remainingSeconds"] as? Number)?.toLong() ?: 0L
            )
        }
    }
}

/** Regras puras do bloco "Chronos foco" (sem dependência de Android, testável na JVM). */
object QuickTilePolicy {
    const val PHASE_OFF = "OFF"
    const val PHASE_FOCUS = "FOCUS"
    const val PHASE_BREAK = "BREAK"
    const val ACTION_START = "start"
    const val ACTION_STOP = "stop"

    fun isActive(phase: String): Boolean = phase == PHASE_FOCUS || phase == PHASE_BREAK

    /**
     * Inativo → iniciar; ativo → parar, salvo se o Anti-Burla proíbe (abre o app, que mostra o
     * aviso de sempre). Sem motor Dart o toque só abre o app e a ação roda ao abrir.
     */
    fun onTap(phase: String, antiCheatActive: Boolean, dartEngineAlive: Boolean): TileTapAction {
        if (!dartEngineAlive) return TileTapAction.OPEN_APP
        if (!isActive(phase)) return TileTapAction.START
        return if (antiCheatActive) TileTapAction.OPEN_APP else TileTapAction.STOP
    }

    /** Ação a executar quando o app abrir por causa do toque. */
    fun pendingActionFor(phase: String): String =
        if (isActive(phase)) ACTION_STOP else ACTION_START

    /** `mm:ss` (foco) ou `Pausa mm:ss`; sem subtítulo abaixo da API 29 ou quando inativo. */
    fun subtitle(phase: String, remainingSeconds: Long, sdkInt: Int): String? {
        if (sdkInt < 29 || !isActive(phase)) return null
        val s = if (remainingSeconds < 0) 0L else remainingSeconds
        val mmss = "%02d:%02d".format(s / 60, s % 60)
        return if (phase == PHASE_BREAK) "Pausa $mmss" else mmss
    }
}
