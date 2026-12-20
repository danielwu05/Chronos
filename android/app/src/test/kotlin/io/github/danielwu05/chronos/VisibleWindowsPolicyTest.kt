package io.github.danielwu05.chronos

import io.github.danielwu05.chronos.VisibleWindowsPolicy.TYPE_APPLICATION
import io.github.danielwu05.chronos.VisibleWindowsPolicy.VisibleApp
import io.github.danielwu05.chronos.VisibleWindowsPolicy.WindowSnap
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class VisibleWindowsPolicyTest {
    private val own = "io.github.danielwu05.chronos"

    private fun vis(ws: List<WindowSnap>, interactive: Boolean = true, ignored: Set<String> = emptySet()) =
        VisibleWindowsPolicy.visibleUnfocusedApps(ws, own, interactive) { it in ignored }

    // Gabarito 15 / EC-U6: tela dividida Chrome (example.org) + Chronos em foco → Chrome conta.
    @Test
    fun splitScreenChromeVisibleWhileChronosFocused() {
        val r = vis(
            listOf(
                WindowSnap(TYPE_APPLICATION, own, isFocusedOrActive = true),
                WindowSnap(TYPE_APPLICATION, "com.android.chrome", false, "example.org"),
            )
        )
        assertEquals(listOf(VisibleApp("com.android.chrome", "example.org")), r)
    }

    // Tela dividida com 2 apps de regras diferentes: o do foco fica fora (já conta pelo foco).
    @Test
    fun splitScreenTwoAppsOnlyUnfocusedReturned() {
        val r = vis(
            listOf(
                WindowSnap(TYPE_APPLICATION, "com.instagram.android", true),
                WindowSnap(TYPE_APPLICATION, "com.google.android.youtube", false),
            )
        )
        assertEquals(listOf(VisibleApp("com.google.android.youtube", null)), r)
    }

    // Mesmo app em 2 janelas → 1 vez só.
    @Test
    fun sameAppTwoWindowsDeduplicated() {
        val r = vis(
            listOf(
                WindowSnap(TYPE_APPLICATION, "org.app", false),
                WindowSnap(TYPE_APPLICATION, "org.app", false),
                WindowSnap(TYPE_APPLICATION, "com.android.chrome", false, "a.com"),
                WindowSnap(TYPE_APPLICATION, "com.android.chrome", false, "b.com"),
            )
        )
        assertEquals(
            listOf(
                VisibleApp("org.app", null),
                VisibleApp("com.android.chrome", "a.com"),
                VisibleApp("com.android.chrome", "b.com"),
            ),
            r
        )
    }

    // Janela do app em foco também em outra janela não-foco: o pacote do foco nunca entra (sem host).
    @Test
    fun focusedPackageSecondWindowWithoutNewHostSkipped() {
        val r = vis(
            listOf(
                WindowSnap(TYPE_APPLICATION, "org.app", true),
                WindowSnap(TYPE_APPLICATION, "org.app", false),
            )
        )
        assertTrue(r.isEmpty())
    }

    // Teclado, barra do sistema, sobreposições (tipos ≠ APPLICATION) e o próprio Chronos não contam.
    @Test
    fun nonApplicationOwnAndIgnoredExcluded() {
        val r = vis(
            listOf(
                WindowSnap(2 /* INPUT_METHOD */, "com.google.android.inputmethod.latin", false),
                WindowSnap(3 /* SYSTEM */, "com.android.systemui", false),
                WindowSnap(TYPE_APPLICATION, own, false),
                WindowSnap(TYPE_APPLICATION, "com.android.launcher3", false),
                WindowSnap(TYPE_APPLICATION, null, false),
                WindowSnap(TYPE_APPLICATION, "  ", false),
            ),
            ignored = setOf("com.android.launcher3")
        )
        assertTrue(r.isEmpty())
    }

    // Tela apagada/bloqueada → nada conta.
    @Test
    fun screenOffCountsNothing() {
        val r = vis(listOf(WindowSnap(TYPE_APPLICATION, "org.app", false)), interactive = false)
        assertTrue(r.isEmpty())
    }

    @Test
    fun noWindowsNoApps() {
        assertTrue(vis(emptyList()).isEmpty())
    }
}
