package io.github.danielwu05.chronos

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class BrowserUrlExtractorTest {

    @Test
    fun extractsAndNormalizesHostsFromFullAndSchemelessUrls() {
        assertEquals(
            "youtube.com",
            BrowserUrlExtractor.extractHostFromAddressBarText("https://www.youtube.com/watch?v=dQw4w9WgXcQ")
        )
        assertEquals(
            "m.youtube.com",
            BrowserUrlExtractor.extractHostFromAddressBarText("http://m.youtube.com/shorts/abc123")
        )
        assertEquals(
            "reddit.com",
            BrowserUrlExtractor.extractHostFromAddressBarText("www.reddit.com/r/rust/")
        )
        assertEquals(
            "old.reddit.com",
            BrowserUrlExtractor.extractHostFromAddressBarText("old.reddit.com/top?t=day")
        )
        assertEquals(
            "x.com",
            BrowserUrlExtractor.extractHostFromAddressBarText("  HTTPS://WWW.X.COM./home  ")
        )
        assertEquals(
            "instagram.com",
            BrowserUrlExtractor.extractHostFromAddressBarText("instagram.com:443/reels#top")
        )
        assertEquals(
            "youtube.com",
            BrowserUrlExtractor.extractHostFromAddressBarText("\u200Ehttps://www.youtube.com/")
        )
    }

    @Test
    fun rejectsInternalPagesSearchQueriesLocalhostAndIps() {
        assertNull(BrowserUrlExtractor.extractHostFromAddressBarText(null))
        assertNull(BrowserUrlExtractor.extractHostFromAddressBarText("   "))
        assertNull(BrowserUrlExtractor.extractHostFromAddressBarText("about:blank"))
        assertNull(BrowserUrlExtractor.extractHostFromAddressBarText("chrome://settings/privacy"))
        assertNull(BrowserUrlExtractor.extractHostFromAddressBarText("edge://newtab"))
        assertNull(BrowserUrlExtractor.extractHostFromAddressBarText("brave://rewards"))
        assertNull(BrowserUrlExtractor.extractHostFromAddressBarText("moz-extension://uuid/popup.html"))
        assertNull(BrowserUrlExtractor.extractHostFromAddressBarText("file:///sdcard/Download/test.html"))
        assertNull(BrowserUrlExtractor.extractHostFromAddressBarText("Search or type web address"))
        assertNull(BrowserUrlExtractor.extractHostFromAddressBarText("youtube"))
        assertNull(BrowserUrlExtractor.extractHostFromAddressBarText("v2.1"))
        assertNull(BrowserUrlExtractor.extractHostFromAddressBarText("http://127.0.0.1:4545/blocked"))
        assertNull(BrowserUrlExtractor.extractHostFromAddressBarText("192.168.1.1"))
        assertNull(BrowserUrlExtractor.extractHostFromAddressBarText("localhost:3000"))
    }

    @Test
    fun knowsAddressBarViewIdsForSupportedBrowsers() {
        assertTrue(BrowserUrlExtractor.isBrowserPackage("com.android.chrome"))
        assertTrue(BrowserUrlExtractor.isBrowserPackage("org.mozilla.firefox"))
        assertTrue(BrowserUrlExtractor.isBrowserPackage("com.sec.android.app.sbrowser"))
        assertTrue(BrowserUrlExtractor.isBrowserPackage("com.microsoft.emmx"))
        assertTrue(BrowserUrlExtractor.isBrowserPackage("com.brave.browser"))
        assertFalse(BrowserUrlExtractor.isBrowserPackage("com.whatsapp"))

        assertTrue(
            BrowserUrlExtractor.knownViewIdsForPackage("com.android.chrome")
                .contains("com.android.chrome:id/url_bar")
        )
        val firefoxIds = BrowserUrlExtractor.knownViewIdsForPackage("org.mozilla.firefox")
        assertTrue(firefoxIds.contains("org.mozilla.firefox:id/mozac_browser_toolbar_url_view"))
        assertTrue(firefoxIds.contains("org.mozilla.firefox:id/mozac_browser_toolbar_edit_url_view"))
        assertTrue(firefoxIds.contains("org.mozilla.firefox:id/url_bar_title"))
        assertTrue(
            BrowserUrlExtractor.knownViewIdsForPackage("com.sec.android.app.sbrowser")
                .contains("com.sec.android.app.sbrowser:id/location_bar_edit_text")
        )
        assertTrue(
            BrowserUrlExtractor.knownViewIdsForPackage("com.microsoft.emmx")
                .contains("com.microsoft.emmx:id/url_bar")
        )
        assertTrue(
            BrowserUrlExtractor.knownViewIdsForPackage("com.brave.browser")
                .contains("com.brave.browser:id/url_bar")
        )
    }

    @Test
    fun scanSnapshotTreeHandlesEditingBarInternalPageTabSwitcherAndWebViewSkip() {
        val editingChrome = BrowserUrlExtractor.NodeSnapshot(
            className = "android.widget.FrameLayout",
            children = listOf(
                BrowserUrlExtractor.NodeSnapshot(
                    viewIdResourceName = "com.android.chrome:id/url_bar",
                    className = "android.widget.EditText",
                    text = "reddit",
                    isEditable = true,
                    isFocused = true
                )
            )
        )
        assertEquals(
            BrowserUrlExtractor.ScanOutcome.EditingInProgress,
            BrowserUrlExtractor.scanSnapshotTree(editingChrome, "com.android.chrome")
        )

        val editingFirefox = BrowserUrlExtractor.NodeSnapshot(
            className = "android.widget.FrameLayout",
            children = listOf(
                BrowserUrlExtractor.NodeSnapshot(
                    viewIdResourceName = "org.mozilla.firefox:id/mozac_browser_toolbar_edit_url_view",
                    className = "android.widget.EditText",
                    text = "youtube.",
                    isEditable = true,
                    isFocused = true
                )
            )
        )
        assertEquals(
            BrowserUrlExtractor.ScanOutcome.EditingInProgress,
            BrowserUrlExtractor.scanSnapshotTree(editingFirefox, "org.mozilla.firefox")
        )

        val firefoxCommitted = BrowserUrlExtractor.NodeSnapshot(
            className = "android.widget.FrameLayout",
            children = listOf(
                BrowserUrlExtractor.NodeSnapshot(
                    viewIdResourceName = "org.mozilla.firefox:id/mozac_browser_toolbar_url_view",
                    className = "android.widget.TextView",
                    text = "https://m.youtube.com/watch?v=123",
                    isEditable = false,
                    isFocused = false
                )
            )
        )
        assertEquals(
            BrowserUrlExtractor.ScanOutcome.HostFound("m.youtube.com"),
            BrowserUrlExtractor.scanSnapshotTree(firefoxCommitted, "org.mozilla.firefox")
        )

        val chromeNewTab = BrowserUrlExtractor.NodeSnapshot(
            className = "android.widget.FrameLayout",
            children = listOf(
                BrowserUrlExtractor.NodeSnapshot(
                    viewIdResourceName = "com.android.chrome:id/url_bar",
                    className = "android.widget.EditText",
                    text = "Search or type web address",
                    isEditable = true,
                    isFocused = false
                )
            )
        )
        assertEquals(
            BrowserUrlExtractor.ScanOutcome.InternalOrEmpty,
            BrowserUrlExtractor.scanSnapshotTree(chromeNewTab, "com.android.chrome")
        )

        // Large WebView subtree before toolbar must not starve fallback address bar discovery.
        val domSpam = List(150) {
            BrowserUrlExtractor.NodeSnapshot(
                className = "android.widget.TextView",
                text = "unrelated dom node $it"
            )
        }
        val chromeWithLargeWebView = BrowserUrlExtractor.NodeSnapshot(
            className = "android.widget.FrameLayout",
            children = listOf(
                BrowserUrlExtractor.NodeSnapshot(
                    className = "android.webkit.WebView",
                    children = domSpam
                ),
                BrowserUrlExtractor.NodeSnapshot(
                    viewIdResourceName = "com.android.chrome:id/custom_omnibox_bar",
                    className = "android.widget.TextView",
                    text = "https://instagram.com/reels"
                )
            )
        )
        assertEquals(
            BrowserUrlExtractor.ScanOutcome.HostFound("instagram.com"),
            BrowserUrlExtractor.scanSnapshotTree(chromeWithLargeWebView, "com.android.chrome")
        )
    }

    @Test
    fun fxA1RecognizesFenixAddressBarsIncludingBottomToolbarAndErrorPage() {
        val fenixIds = BrowserUrlExtractor.knownViewIdsForPackage("org.mozilla.firefox")
        assertTrue(fenixIds.contains("org.mozilla.firefox:id/mozac_browser_toolbar_url_view"))
        assertTrue(fenixIds.contains("org.mozilla.firefox:id/mozac_browser_toolbar_origin_view"))
        assertTrue(fenixIds.contains("ADDRESS_BAR_URL"))

        // Fenix showing "Address Not Found" error page in GeckoView while bottom toolbar retains URL.
        val fenixErrorPage = BrowserUrlExtractor.NodeSnapshot(
            className = "android.widget.FrameLayout",
            children = listOf(
                BrowserUrlExtractor.NodeSnapshot(
                    className = "org.mozilla.geckoview.GeckoView",
                    children = listOf(
                        BrowserUrlExtractor.NodeSnapshot(
                            className = "android.widget.TextView",
                            text = "Address Not Found"
                        )
                    )
                ),
                BrowserUrlExtractor.NodeSnapshot(
                    viewIdResourceName = "org.mozilla.firefox:id/mozac_browser_toolbar",
                    className = "android.view.ViewGroup",
                    boundsBottom = 1880,
                    children = listOf(
                        BrowserUrlExtractor.NodeSnapshot(
                            viewIdResourceName = "org.mozilla.firefox:id/mozac_browser_toolbar_url_view",
                            className = "android.widget.TextView",
                            text = "example.com",
                            boundsBottom = 1860
                        )
                    )
                )
            )
        )
        assertEquals(
            BrowserUrlExtractor.ScanOutcome.HostFound("example.com"),
            BrowserUrlExtractor.scanSnapshotTree(fenixErrorPage, "org.mozilla.firefox")
        )

        // Fenix url_bar_title / Compose toolbar container without explicit child id.
        val fenixComposeToolbar = BrowserUrlExtractor.NodeSnapshot(
            className = "android.widget.FrameLayout",
            children = listOf(
                BrowserUrlExtractor.NodeSnapshot(
                    viewIdResourceName = "org.mozilla.firefox:id/mozac_browser_toolbar",
                    className = "androidx.compose.ui.platform.ComposeView",
                    boundsBottom = 1880,
                    children = listOf(
                        BrowserUrlExtractor.NodeSnapshot(
                            className = "android.widget.TextView",
                            text = "https://reddit.com/r/kotlin",
                            boundsBottom = 1860
                        )
                    )
                )
            )
        )
        assertEquals(
            BrowserUrlExtractor.ScanOutcome.HostFound("reddit.com"),
            BrowserUrlExtractor.scanSnapshotTree(fenixComposeToolbar, "org.mozilla.firefox")
        )
    }

    @Test
    fun aTabsIgnoresTabSwitcherHistoryBookmarksAndMenusAcrossAllSupportedBrowsers() {
        val tabSwitcherCases = listOf(
            "com.android.chrome" to "com.android.chrome:id/tab_list_recycler_view",
            "org.mozilla.firefox" to "org.mozilla.firefox:id/tabs_tray",
            "com.microsoft.emmx" to "com.microsoft.emmx:id/tab_grid_recycler_view",
            "com.brave.browser" to "com.brave.browser:id/gts_container",
            "com.sec.android.app.sbrowser" to "com.sec.android.app.sbrowser:id/tab_manager_recycler_view",
            "com.opera.browser" to "com.opera.browser:id/tab_grid"
        )

        for ((pkg, tabContainerId) in tabSwitcherCases) {
            val tabGridWithBlockedHost = BrowserUrlExtractor.NodeSnapshot(
                className = "android.widget.FrameLayout",
                children = listOf(
                    // Hidden/underlying address bar must also be ignored while tab switcher is open.
                    BrowserUrlExtractor.NodeSnapshot(
                        viewIdResourceName = BrowserUrlExtractor.knownViewIdsForPackage(pkg).first(),
                        className = "android.widget.TextView",
                        text = "https://example.com/",
                        isVisibleToUser = true
                    ),
                    BrowserUrlExtractor.NodeSnapshot(
                        viewIdResourceName = tabContainerId,
                        className = "androidx.recyclerview.widget.RecyclerView",
                        children = listOf(
                            BrowserUrlExtractor.NodeSnapshot(
                                viewIdResourceName = "$pkg:id/tab_url",
                                className = "android.widget.TextView",
                                text = "example.com",
                                boundsBottom = 220
                            )
                        )
                    )
                )
            )
            assertEquals(
                "Expected NonPageScreen for $pkg ($tabContainerId)",
                BrowserUrlExtractor.ScanOutcome.NonPageScreen,
                BrowserUrlExtractor.scanSnapshotTree(tabGridWithBlockedHost, pkg)
            )
        }

        // Even without explicit tab-switcher id, tab cards & top TextViews & Search-Tabs EditText must never yield a host.
        val genericTabCardsAndSearch = BrowserUrlExtractor.NodeSnapshot(
            className = "android.widget.FrameLayout",
            children = listOf(
                BrowserUrlExtractor.NodeSnapshot(
                    viewIdResourceName = "com.android.chrome:id/search_tabs",
                    className = "android.widget.EditText",
                    text = "example.com",
                    isEditable = true,
                    isFocused = false
                ),
                BrowserUrlExtractor.NodeSnapshot(
                    viewIdResourceName = "com.android.chrome:id/tab_url",
                    className = "android.widget.TextView",
                    text = "reddit.com",
                    boundsBottom = 180
                ),
                BrowserUrlExtractor.NodeSnapshot(
                    className = "android.widget.TextView",
                    text = "youtube.com",
                    boundsBottom = 220
                )
            )
        )
        assertEquals(
            BrowserUrlExtractor.ScanOutcome.NoAddressBarFound,
            BrowserUrlExtractor.scanSnapshotTree(genericTabCardsAndSearch, "com.android.chrome")
        )

        // Invisible address bar (behind a drawer/switcher) must be ignored.
        val invisibleBar = BrowserUrlExtractor.NodeSnapshot(
            className = "android.widget.FrameLayout",
            children = listOf(
                BrowserUrlExtractor.NodeSnapshot(
                    viewIdResourceName = "com.android.chrome:id/url_bar",
                    className = "android.widget.EditText",
                    text = "https://example.com/",
                    isVisibleToUser = false
                )
            )
        )
        assertEquals(
            BrowserUrlExtractor.ScanOutcome.NoAddressBarFound,
            BrowserUrlExtractor.scanSnapshotTree(invisibleBar, "com.android.chrome")
        )

        // History, bookmarks, and popup menu screens are ignored across browsers.
        val historyTree = BrowserUrlExtractor.NodeSnapshot(
            className = "android.widget.FrameLayout",
            children = listOf(
                BrowserUrlExtractor.NodeSnapshot(
                    viewIdResourceName = "org.mozilla.firefox:id/history_list",
                    className = "androidx.recyclerview.widget.RecyclerView",
                    children = listOf(
                        BrowserUrlExtractor.NodeSnapshot(
                            className = "android.widget.TextView",
                            text = "example.com"
                        )
                    )
                )
            )
        )
        assertEquals(
            BrowserUrlExtractor.ScanOutcome.NonPageScreen,
            BrowserUrlExtractor.scanSnapshotTree(historyTree, "org.mozilla.firefox")
        )

        val bookmarksTree = BrowserUrlExtractor.NodeSnapshot(
            className = "android.widget.FrameLayout",
            children = listOf(
                BrowserUrlExtractor.NodeSnapshot(
                    viewIdResourceName = "com.sec.android.app.sbrowser:id/bookmark_list",
                    className = "androidx.recyclerview.widget.RecyclerView"
                )
            )
        )
        assertEquals(
            BrowserUrlExtractor.ScanOutcome.NonPageScreen,
            BrowserUrlExtractor.scanSnapshotTree(bookmarksTree, "com.sec.android.app.sbrowser")
        )

        val popupMenuTree = BrowserUrlExtractor.NodeSnapshot(
            className = "android.widget.FrameLayout",
            children = listOf(
                BrowserUrlExtractor.NodeSnapshot(
                    viewIdResourceName = "com.android.chrome:id/url_bar",
                    className = "android.widget.EditText",
                    text = "https://example.com/"
                )
            )
        )
        assertEquals(
            BrowserUrlExtractor.ScanOutcome.NonPageScreen,
            BrowserUrlExtractor.scanSnapshotTree(
                popupMenuTree,
                "com.android.chrome",
                eventClassName = "android.widget.PopupWindow"
            )
        )
    }

    @Test
    fun fxA1Round2RecognizesFirefox160ComposableToolbarAndAddressBarUrlBoxContentDesc() {
        val fenixIds = BrowserUrlExtractor.knownViewIdsForPackage("org.mozilla.firefox")
        assertTrue(fenixIds.contains("ADDRESSBAR_URL_BOX"))
        assertTrue(BrowserUrlExtractor.isAddressBarViewId("ADDRESSBAR_URL_BOX"))
        assertTrue(BrowserUrlExtractor.isToolbarContainerViewId("org.mozilla.firefox:id/composable_toolbar"))

        // Non-URL widgets inside composable_toolbar must be excluded so navigation never taps them.
        assertFalse(BrowserUrlExtractor.isAddressBarViewId("ADDRESSBAR_TABS_COUNTER"))
        assertFalse(BrowserUrlExtractor.isAddressBarViewId("ADDRESSBAR_HORIZONTAL_DIVIDER"))
        assertFalse(BrowserUrlExtractor.isAddressBarViewId("browser.toolbar.site.info.secure"))
        assertTrue(BrowserUrlExtractor.isExcludedAddressBarViewId("ADDRESSBAR_TABS_COUNTER"))
        assertTrue(BrowserUrlExtractor.isExcludedAddressBarViewId("ADDRESSBAR_HORIZONTAL_DIVIDER"))

        // Exact uiautomator tree captured on Firefox 160.0.1 (API 35).
        fun buildFirefox160Tree(urlBoxContentDesc: String?, urlBoxText: String? = null): BrowserUrlExtractor.NodeSnapshot {
            return BrowserUrlExtractor.NodeSnapshot(
                className = "android.widget.FrameLayout",
                children = listOf(
                    BrowserUrlExtractor.NodeSnapshot(
                        className = "org.mozilla.geckoview.GeckoView",
                        children = listOf(
                            BrowserUrlExtractor.NodeSnapshot(
                                className = "android.widget.TextView",
                                text = "Example Domain"
                            )
                        )
                    ),
                    BrowserUrlExtractor.NodeSnapshot(
                        viewIdResourceName = "org.mozilla.firefox:id/composable_toolbar",
                        className = "android.view.ViewGroup",
                        children = listOf(
                            BrowserUrlExtractor.NodeSnapshot(
                                viewIdResourceName = "browser.toolbar.site.info.secure",
                                className = "android.widget.Button",
                                contentDescription = "Site information"
                            ),
                            BrowserUrlExtractor.NodeSnapshot(
                                viewIdResourceName = "ADDRESSBAR_URL_BOX",
                                className = "android.view.View",
                                text = urlBoxText,
                                contentDescription = urlBoxContentDesc,
                                isEditable = false,
                                isFocused = false
                            ),
                            BrowserUrlExtractor.NodeSnapshot(
                                viewIdResourceName = "ADDRESSBAR_TABS_COUNTER",
                                className = "android.view.View",
                                contentDescription = "1 tab"
                            ),
                            BrowserUrlExtractor.NodeSnapshot(
                                viewIdResourceName = "ADDRESSBAR_HORIZONTAL_DIVIDER",
                                className = "android.view.View"
                            )
                        )
                    )
                )
            )
        }

        // Exact string from uiautomator: leading space + host + ". Search or enter address".
        assertEquals(
            BrowserUrlExtractor.ScanOutcome.HostFound("example.com"),
            BrowserUrlExtractor.scanSnapshotTree(
                buildFirefox160Tree(" example.com. Search or enter address"),
                "org.mozilla.firefox"
            )
        )

        // Full URL + localized variants / punctuation in content-desc.
        assertEquals(
            "m.youtube.com",
            BrowserUrlExtractor.extractHostFromAddressBarContentDesc(
                " https://m.youtube.com/watch?v=123. Pesquisar ou digitar endereço"
            )
        )
        assertEquals(
            "reddit.com",
            BrowserUrlExtractor.extractHostFromAddressBarContentDesc(
                " www.reddit.com/r/kotlin. Buscar o introducir dirección"
            )
        )
        assertEquals(
            "instagram.com",
            BrowserUrlExtractor.extractHostFromAddressBarContentDesc(
                " instagram.com. Rechercher ou saisir une adresse"
            )
        )
        assertEquals(
            "x.com",
            BrowserUrlExtractor.extractHostFromAddressBarContentDesc(
                " x.com. Suchen oder Adresse eingeben"
            )
        )
        assertEquals(
            "example.com",
            BrowserUrlExtractor.extractHostFromAddressBarContentDesc(
                " example.com。アドレスを検索または入力"
            )
        )
        assertEquals(
            "example.com",
            BrowserUrlExtractor.extractHostFromAddressBarContentDesc(
                " example.com. Unseen localized hint text"
            )
        )

        // Empty / New Tab / internal / /blocked page on 127.0.0.1 must never yield a blocked host.
        assertEquals(
            BrowserUrlExtractor.ScanOutcome.InternalOrEmpty,
            BrowserUrlExtractor.scanSnapshotTree(
                buildFirefox160Tree("Search or enter address"),
                "org.mozilla.firefox"
            )
        )
        assertEquals(
            BrowserUrlExtractor.ScanOutcome.InternalOrEmpty,
            BrowserUrlExtractor.scanSnapshotTree(
                buildFirefox160Tree("Pesquisar ou digitar endereço"),
                "org.mozilla.firefox"
            )
        )
        assertEquals(
            BrowserUrlExtractor.ScanOutcome.InternalOrEmpty,
            BrowserUrlExtractor.scanSnapshotTree(
                buildFirefox160Tree(" about:blank. Search or enter address"),
                "org.mozilla.firefox"
            )
        )
        assertEquals(
            BrowserUrlExtractor.ScanOutcome.InternalOrEmpty,
            BrowserUrlExtractor.scanSnapshotTree(
                buildFirefox160Tree(
                    " http://127.0.0.1:4545/blocked?entity=rule1&site=example.com&via=nav. Search or enter address"
                ),
                "org.mozilla.firefox"
            )
        )
        assertEquals(
            BrowserUrlExtractor.ScanOutcome.InternalOrEmpty,
            BrowserUrlExtractor.scanSnapshotTree(
                buildFirefox160Tree(" 127.0.0.1:4545. Search or enter address"),
                "org.mozilla.firefox"
            )
        )
    }
}
