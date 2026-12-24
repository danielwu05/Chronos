package io.github.danielwu05.chronos

import io.github.danielwu05.chronos.BrowserSiteTracker.Decision
import io.github.danielwu05.chronos.BrowserUrlExtractor.NodeSnapshot
import io.github.danielwu05.chronos.BrowserUrlExtractor.ScanOutcome
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Vídeo em tela cheia / barra de endereço escondida: o site continua sendo o último lido. */
class BrowserHiddenAddressBarTest {

    private val chrome = "com.android.chrome"
    private val firefox = "org.mozilla.firefox"
    private val tab = 7
    private val tracker = BrowserSiteTracker(throttleMs = 160L, noBarClearGraceMs = 600L)

    private fun scan(now: Long, outcome: ScanOutcome, pkg: String = chrome, window: Int = tab) =
        tracker.onDeferredRescan(now, browserPkg = pkg, windowId = { window }) { outcome }

    private fun windowEvent(now: Long, outcome: ScanOutcome, pkg: String = chrome, window: Int = tab) =
        tracker.onBrowserWindowStateChanged(
            isTransientPopup = false,
            nowUptimeMs = now,
            outcome = outcome,
            browserPkg = pkg,
            windowId = window
        )

    private fun openSite(host: String = "youtube.com") {
        scan(1_000L, ScanOutcome.HostFound(host))
        assertEquals(host, tracker.currentHost)
    }

    private fun web(visible: Boolean = true, cls: String = "android.webkit.WebView") = NodeSnapshot(
        className = cls,
        isVisibleToUser = visible,
        children = listOf(NodeSnapshot(className = "android.widget.TextView", text = "reddit.com"))
    )

    private fun tree(vararg children: NodeSnapshot) =
        NodeSnapshot(className = "android.widget.FrameLayout", children = children.toList())

    @Test
    fun scanTellsHiddenBarOverAPageFromAScreenWithoutPage() {
        assertEquals(ScanOutcome.PageWithoutAddressBar, BrowserUrlExtractor.scanSnapshotTree(tree(web()), chrome))
        assertEquals(
            ScanOutcome.PageWithoutAddressBar,
            BrowserUrlExtractor.scanSnapshotTree(tree(web(cls = "org.mozilla.geckoview.GeckoView")), firefox)
        )
        val hiddenBar = NodeSnapshot(
            viewIdResourceName = "$chrome:id/url_bar",
            className = "android.widget.EditText",
            text = "youtube.com",
            isVisibleToUser = false
        )
        assertEquals(
            ScanOutcome.PageWithoutAddressBar,
            BrowserUrlExtractor.scanSnapshotTree(tree(hiddenBar, web()), chrome)
        )
        // Nova aba nativa / página coberta: não há página na tela.
        assertEquals(ScanOutcome.NoAddressBarFound, BrowserUrlExtractor.scanSnapshotTree(tree(), chrome))
        assertEquals(
            ScanOutcome.NoAddressBarFound,
            BrowserUrlExtractor.scanSnapshotTree(tree(web(visible = false)), chrome)
        )
        assertEquals(ScanOutcome.Unreadable, BrowserUrlExtractor.scanSnapshotTree(null, chrome))
        assertEquals(ScanOutcome.Unreadable, BrowserUrlExtractor.scanRoot(null, chrome))
        // Com a barra na tela nada muda, mesmo com a página visível.
        assertEquals(
            ScanOutcome.HostFound("youtube.com"),
            BrowserUrlExtractor.scanSnapshotTree(tree(hiddenBar.copy(isVisibleToUser = true), web()), chrome)
        )
        assertEquals(
            ScanOutcome.InternalOrEmpty,
            BrowserUrlExtractor.scanSnapshotTree(tree(hiddenBar.copy(isVisibleToUser = true, text = ""), web()), chrome)
        )
    }

    @Test
    fun fullScreenVideoKeepsTheSiteForAsLongAsItLasts() {
        openSite()
        assertEquals(Decision.Unchanged, scan(2_000L, ScanOutcome.PageWithoutAddressBar))
        assertEquals(Decision.Unchanged, scan(2_700L, ScanOutcome.PageWithoutAddressBar))
        assertEquals(Decision.Unchanged, windowEvent(3_000L, ScanOutcome.PageWithoutAddressBar))
        assertEquals(Decision.Unchanged, scan(3_600_000L, ScanOutcome.PageWithoutAddressBar))
        assertEquals("youtube.com", tracker.currentHost)
    }

    @Test
    fun leavingFullScreenOnAnotherSiteOrInternalPageSwitchesAtOnce() {
        openSite()
        scan(2_000L, ScanOutcome.PageWithoutAddressBar)
        assertEquals(Decision.HostUpdated("reddit.com"), scan(9_000L, ScanOutcome.HostFound("reddit.com")))
        scan(10_000L, ScanOutcome.PageWithoutAddressBar)
        assertEquals("reddit.com", tracker.currentHost)
        assertEquals(Decision.HostUpdated(null), scan(11_000L, ScanOutcome.InternalOrEmpty))
        // Página interna rolada (barra some): não ressuscita o site anterior.
        scan(12_000L, ScanOutcome.PageWithoutAddressBar)
        scan(20_000L, ScanOutcome.PageWithoutAddressBar)
        assertNull(tracker.currentHost)
    }

    @Test
    fun newTabWithoutAddressDoesNotInheritTheSite() {
        openSite()
        assertTrue(scan(2_000L, ScanOutcome.NoAddressBarFound) is Decision.ScheduleRescan)
        assertEquals(Decision.HostUpdated(null), scan(2_600L, ScanOutcome.NoAddressBarFound))
        scan(9_000L, ScanOutcome.NoAddressBarFound)
        assertNull(tracker.currentHost)
    }

    @Test
    fun tabSwitcherThenAnotherTabNeverFlashesTheOldSite() {
        openSite()
        assertEquals(Decision.HostUpdated(null), scan(2_000L, ScanOutcome.NonPageScreen))
        // A página da outra aba aparece antes da barra dela.
        assertTrue(scan(2_500L, ScanOutcome.PageWithoutAddressBar) is Decision.ScheduleRescan)
        assertNull(tracker.currentHost)
        assertEquals(Decision.HostUpdated("x.com"), scan(2_800L, ScanOutcome.HostFound("x.com")))
    }

    /** Burla: abrir um menu/diálogo por cima do vídeo em tela cheia não pode apagar o site de vez. */
    @Test
    fun menuOrDialogOverFullScreenDoesNotLoseTheSite() {
        for (cover in listOf(ScanOutcome.NonPageScreen, ScanOutcome.NoAddressBarFound)) {
            tracker.reset()
            openSite()
            scan(2_000L, cover)
            scan(2_700L, cover)
            assertNull(tracker.currentHost)
            assertTrue(scan(5_000L, ScanOutcome.PageWithoutAddressBar) is Decision.ScheduleRescan)
            assertEquals(Decision.HostUpdated("youtube.com"), scan(5_600L, ScanOutcome.PageWithoutAddressBar))
        }
    }

    @Test
    fun anotherAppClearsAndReturningToTheSameWindowRestores() {
        openSite()
        assertEquals(Decision.HostUpdated(null), tracker.onNonBrowserForeground())
        assertNull(tracker.currentHost)
        windowEvent(8_000L, ScanOutcome.PageWithoutAddressBar)
        assertNull(tracker.currentHost)
        assertEquals(Decision.HostUpdated("youtube.com"), scan(8_600L, ScanOutcome.PageWithoutAddressBar))
    }

    /** Navegador fechado e reaberto, ou app web instalado (mesmo pacote, sem barra): janela nova. */
    @Test
    fun anotherWindowOfTheSameBrowserDoesNotInheritAfterLeaving() {
        openSite()
        tracker.onNonBrowserForeground()
        windowEvent(8_000L, ScanOutcome.PageWithoutAddressBar, window = 99)
        scan(8_700L, ScanOutcome.PageWithoutAddressBar, window = 99)
        scan(60_000L, ScanOutcome.PageWithoutAddressBar, window = 99)
        assertNull(tracker.currentHost)
    }

    @Test
    fun anotherBrowserNeverInheritsTheSite() {
        for (outcome in listOf(
            ScanOutcome.PageWithoutAddressBar,
            ScanOutcome.EditingInProgress,
            ScanOutcome.NoAddressBarFound,
            ScanOutcome.Unreadable
        )) {
            tracker.reset()
            openSite()
            assertEquals(
                outcome.toString(),
                Decision.HostUpdated(null),
                windowEvent(3_000L, outcome, pkg = firefox, window = 20)
            )
        }
    }

    @Test
    fun unreadableWindowKeepsTheSite() {
        openSite()
        scan(2_000L, ScanOutcome.Unreadable)
        scan(2_700L, ScanOutcome.Unreadable)
        assertEquals("youtube.com", tracker.currentHost)
        // Tela dividida: evento de outro navegador, ilegível por não ser a janela ativa.
        scan(3_000L, ScanOutcome.Unreadable, pkg = firefox, window = -1)
        assertEquals("youtube.com", tracker.currentHost)
    }

    /** Tela dividida: o navegador sem foco e sem barra segue contando o site da janela dele. */
    @Test
    fun splitScreenBrowserWithoutFocusKeepsItsSite() {
        openSite()
        tracker.onNonBrowserForeground()
        assertEquals("youtube.com", tracker.hostForVisibleWindow(tab, ScanOutcome.PageWithoutAddressBar))
        assertNull(tracker.hostForVisibleWindow(99, ScanOutcome.PageWithoutAddressBar))
        assertNull(tracker.hostForVisibleWindow(-1, ScanOutcome.PageWithoutAddressBar))
        assertEquals("x.com", tracker.hostForVisibleWindow(tab, ScanOutcome.HostFound("x.com")))
        assertEquals("x.com", tracker.hostForVisibleWindow(tab, ScanOutcome.PageWithoutAddressBar))
        assertNull(tracker.hostForVisibleWindow(tab, ScanOutcome.InternalOrEmpty))
        assertNull(tracker.hostForVisibleWindow(tab, ScanOutcome.PageWithoutAddressBar))
    }

    /** O bloqueio em tela cheia depende de o site continuar "ativo" quando a navegação falha. */
    @Test
    fun blockOverlayKeepsTheSiteInFullScreen() {
        openSite()
        assertEquals(
            Decision.Unchanged,
            tracker.onBrowserWindowStateChanged(
                isTransientPopup = false,
                nowUptimeMs = 5_000L,
                outcome = ScanOutcome.PageWithoutAddressBar,
                preserveHostOnNoBar = true,
                browserPkg = chrome,
                windowId = tab
            )
        )
        assertEquals("youtube.com", tracker.currentHost)
    }
}
