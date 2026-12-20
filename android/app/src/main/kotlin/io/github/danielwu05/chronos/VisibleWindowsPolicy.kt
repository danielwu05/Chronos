package io.github.danielwu05.chronos

/**
 * VISIBLE-COUNT (EC-U6, decisão do usuário 16/12): apps/sites em janela de app VISÍVEL na tela
 * (tela dividida, janela flutuante, PiP) gastam a cota mesmo sem foco. A janela em foco segue o
 * caminho normal (bloqueio, respiro); estas só gastam cota. Mesma regra 2x → o Rust conta 1x.
 */
object VisibleWindowsPolicy {
    /** Tipo `AccessibilityWindowInfo.TYPE_APPLICATION`. */
    const val TYPE_APPLICATION = 1

    data class WindowSnap(
        val type: Int,
        val packageName: String?,
        val isFocusedOrActive: Boolean,
        val host: String? = null,
    )

    data class VisibleApp(val packageName: String, val host: String?)

    fun visibleUnfocusedApps(
        windows: List<WindowSnap>,
        ownPackage: String,
        screenInteractive: Boolean,
        isIgnoredPackage: (String) -> Boolean = { false },
    ): List<VisibleApp> {
        if (!screenInteractive) return emptyList()
        val focusedPkgs = windows
            .filter { it.type == TYPE_APPLICATION && it.isFocusedOrActive }
            .mapNotNull { it.packageName?.trim()?.takeIf(String::isNotEmpty) }
            .toSet()
        val out = LinkedHashSet<VisibleApp>()
        for (w in windows) {
            if (w.type != TYPE_APPLICATION || w.isFocusedOrActive) continue
            val pkg = w.packageName?.trim()?.takeIf(String::isNotEmpty) ?: continue
            if (ChronosSelfGuard.isOwnPackage(pkg, ownPackage) || isIgnoredPackage(pkg)) continue
            val host = w.host?.trim()?.lowercase()?.takeIf(String::isNotEmpty)
            // 2ª janela do app em foco sem site novo: o foco já conta.
            if (pkg in focusedPkgs && host == null) continue
            out.add(VisibleApp(pkg, host))
        }
        return out.toList()
    }
}
