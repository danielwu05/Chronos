package io.github.danielwu05.chronos

import android.view.accessibility.AccessibilityNodeInfo

/**
 * Extracts and normalizes website hostnames from Android browser address bars
 * via Accessibility node inspection (known view IDs + text fallback).
 */
object BrowserUrlExtractor {

    /** Pure JVM-testable snapshot of an Accessibility node in a browser tree. */
    data class NodeSnapshot(
        val viewIdResourceName: String? = null,
        val className: String? = null,
        val text: String? = null,
        val contentDescription: String? = null,
        val isEditable: Boolean = false,
        val isFocused: Boolean = false,
        val isPassword: Boolean = false,
        val isVisibleToUser: Boolean = true,
        val boundsBottom: Int = 0,
        val children: List<NodeSnapshot> = emptyList()
    )

    sealed class ScanOutcome {
        data class HostFound(val host: String) : ScanOutcome()
        data object EditingInProgress : ScanOutcome()
        data object InternalOrEmpty : ScanOutcome()
        data object NonPageScreen : ScanOutcome()
        data object NoAddressBarFound : ScanOutcome()
        /** A web page is on screen but the address bar is hidden (full screen, scrolled away). */
        data object PageWithoutAddressBar : ScanOutcome()
        /** The browser window could not be read: says nothing about the page. */
        data object Unreadable : ScanOutcome()
    }

    val KNOWN_BROWSER_PACKAGES: Set<String> = setOf(
        "com.android.chrome",
        "com.chrome.beta",
        "com.chrome.dev",
        "com.chrome.canary",
        "org.chromium.chrome",
        "com.brave.browser",
        "com.microsoft.emmx",
        "com.sec.android.app.sbrowser",
        "com.vivaldi.browser",
        "com.opera.browser",
        "org.mozilla.firefox",
        "org.mozilla.firefox_beta",
        "org.mozilla.fenix",
        "org.mozilla.focus",
        "io.github.forkmaintainers.iceraven",
        "us.spotco.fennec_dos",
        "net.waterfox.android.release"
    )

    private val FIREFOX_FAMILY_PACKAGES: Set<String> = setOf(
        "org.mozilla.firefox",
        "org.mozilla.firefox_beta",
        "org.mozilla.fenix",
        "org.mozilla.focus",
        "io.github.forkmaintainers.iceraven",
        "us.spotco.fennec_dos",
        "net.waterfox.android.release"
    )

    private val ADDRESS_BAR_SUFFIXES: Set<String> = setOf(
        ":id/url_bar",
        ":id/url_bar_title",
        ":id/url_edit_text",
        ":id/location_bar_edit_text",
        ":id/mozac_browser_toolbar_url_view",
        ":id/mozac_browser_toolbar_edit_url_view",
        ":id/mozac_browser_toolbar_origin_view",
        ":id/url_view",
        ":id/display_url",
        ":id/toolbar_url",
        ":id/url_field",
        ":id/omnibox_text"
    )

    private val COMPOSE_ADDRESS_BAR_TAGS: Set<String> = setOf(
        "addressbar_url_box",
        "addressbar_search_box",
        "addressbar_url_input",
        "addressbar_edit_url_box",
        "addressbar_url_field",
        "address_bar_url",
        "address_bar_input",
        "mozac.browser.toolbar.url",
        "mozac.browser.toolbar.edit.url",
        "mozac.browser.toolbar.url.input",
        "browser.toolbar.edit.url"
    )

    private val NON_PAGE_CLASS_MARKERS: List<String> = listOf(
        "popupwindow",
        "popupdecorview",
        "menupopupwindow",
        "listpopupwindow",
        "dropdownlistview",
        "bottomsheetdialog",
        "appmenu",
        "tabswitcher",
        "tabstray",
        "tabtray",
        "tabgrid",
        "tablist",
        "tabmanager",
        "tabsactivity",
        "managetabs",
        "historyactivity",
        "historyfragment",
        "bookmarkactivity",
        "bookmarksactivity",
        "enhancedbookmark",
        "bookmarkmanager",
        "bookmarksfragment",
        "favoritesactivity",
        "downloadsactivity",
        "collectionsactivity",
        "settingsactivity",
        "preferencesactivity"
    )

    private val NON_PAGE_VIEW_ID_MARKERS: List<String> = listOf(
        "tab_list_view",
        "tab_grid_view",
        "tab_list_recycler_view",
        "tab_grid_dialog_recycler_view",
        "tab_switcher_toolbar",
        "tab_switcher_view_holder",
        "tab_switcher_container",
        "gts_container",
        "hub_toolbar",
        "hub_pane_host",
        "tabs_tray",
        "tabstray",
        "tab_tray",
        "tabs_grid",
        "tab_grid",
        "tab_center_view",
        "tab_manager_",
        "multi_tab_",
        "tabs_list",
        "tab_carousel",
        "tabs_pager",
        "incognito_toggle_tabs",
        "brave_tab_switcher",
        "tab_item",
        "tab_card",
        "history_page",
        "history_recycler_view",
        "history_list",
        "history_wrapper",
        "historyfragment",
        "bookmark_page",
        "bookmark_recycler_view",
        "bookmark_list",
        "bookmarks_list",
        "bookmarks_wrapper",
        "bookmarksfragment",
        "favorites_recycler_view",
        "saved_pages_list",
        "app_menu_list",
        "menu_list",
        "main_menu_list",
        "context_menu_list_view",
        "overflow_menu",
        "mozac_browser_menu_recycler",
        "mozac_browser_menu_item",
        "menu_wrapper",
        "edge_menu_recycler_view",
        "menu_grid_view",
        "more_menu_grid",
        "popup_menu_list",
        "sbrowser_menu",
        "opera_menu"
    )

    private val NON_ADDRESS_BAR_ID_EXCLUSIONS: List<String> = listOf(
        "tab_url",
        "tabstray",
        "tabs_tray",
        "tab_tray",
        "tabs_counter",
        "tab_counter",
        "divider",
        "site_info",
        "site.info",
        "bookmark",
        "history",
        "suggestion",
        "find",
        "search_tabs",
        "menu"
    )

    private val ADDRESS_BAR_HINT_PHRASES: List<String> = listOf(
        "search or enter web address",
        "search or enter address",
        "search or type web address",
        "search or type url",
        "pesquisar ou digitar um endereço",
        "pesquisar ou digitar endereço",
        "pesquise ou digite um endereço",
        "pesquisar ou inserir endereço",
        "buscar o introducir dirección",
        "buscar o escribir una dirección",
        "buscar o escribir dirección",
        "rechercher ou saisir une adresse",
        "rechercher ou entrer une adresse",
        "suchen oder adresse eingeben",
        "cerca o inserisci un indirizzo",
        "zoek of voer adres in",
        "wyszukaj lub wpisz adres",
        "поиск или ввод адреса",
        "アドレスを検索または入力",
        "검색어 또는 주소 입력",
        "搜索或输入网址"
    )

    private val CLAUSE_SEPARATOR_REGEX = Regex("""(?:[.,;!?।。]+(?:\s+|$)|:\s+|\s+[—–\-|·•]\s+|[—–|·•]+|\r?\n+)""")

    private val IGNORED_SCHEMES: List<String> = listOf(
        "about:",
        "chrome:",
        "chrome-extension:",
        "edge:",
        "brave:",
        "moz-extension:",
        "file:",
        "data:",
        "javascript:",
        "blob:",
        "intent:",
        "view-source:",
        "content:"
    )

    private val INVISIBLE_FORMAT_CHARS = charArrayOf('\u200B', '\u200C', '\u200D', '\u200E', '\u200F', '\uFEFF')
    private val IPV4_REGEX = Regex("""^\d{1,3}(?:\.\d{1,3}){3}$""")
    private val HOST_REGEX = Regex("""^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]*[a-z0-9])?)+$""")
    private val TLD_ALPHA_REGEX = Regex("""^[a-z]{2,63}$""")
    private val TLD_PUNYCODE_REGEX = Regex("""^xn--[a-z0-9]{2,59}$""")

    fun isBrowserPackage(packageName: String?): Boolean {
        val pkg = packageName?.trim()?.lowercase() ?: return false
        return pkg in KNOWN_BROWSER_PACKAGES
    }

    fun isFirefoxFamilyPackage(packageName: String?): Boolean {
        val pkg = packageName?.trim()?.lowercase() ?: return false
        return pkg in FIREFOX_FAMILY_PACKAGES
    }

    /**
     * Returns candidate Accessibility view IDs for the given browser package,
     * covering Chrome, Custom Tabs, Brave, Edge, Samsung Internet, Opera, Vivaldi,
     * and Firefox (Fenix, Fennec, Focus).
     */
    fun knownViewIdsForPackage(packageName: String): List<String> {
        val pkg = packageName.trim()
        if (pkg.isEmpty()) return emptyList()
        val ids = linkedSetOf<String>()
        when (pkg) {
            "com.sec.android.app.sbrowser" -> {
                ids.add("com.sec.android.app.sbrowser:id/location_bar_edit_text")
                ids.add("com.sec.android.app.sbrowser:id/url_bar")
            }
            "com.opera.browser" -> {
                ids.add("com.opera.browser:id/url_field")
                ids.add("com.opera.browser:id/url_bar")
            }
            in FIREFOX_FAMILY_PACKAGES -> {
                ids.add("ADDRESSBAR_URL_BOX")
                ids.add("ADDRESSBAR_SEARCH_BOX")
                ids.add("ADDRESSBAR_URL_INPUT")
                ids.add("ADDRESSBAR_EDIT_URL_BOX")
                ids.add("ADDRESSBAR_URL_FIELD")
                ids.add("$pkg:id/mozac_browser_toolbar_url_view")
                ids.add("$pkg:id/mozac_browser_toolbar_edit_url_view")
                ids.add("$pkg:id/mozac_browser_toolbar_origin_view")
                ids.add("$pkg:id/url_bar_title")
                ids.add("$pkg:id/url_edit_text")
                ids.add("$pkg:id/url_view")
                ids.add("$pkg:id/display_url")
                ids.add("$pkg:id/toolbar_url")
                ids.add("$pkg:id/url_bar")
                ids.add("ADDRESS_BAR_URL")
                ids.add("ADDRESS_BAR_INPUT")
                ids.add("mozac.browser.toolbar.url")
                ids.add("mozac.browser.toolbar.edit.url")
                ids.add("mozac.browser.toolbar.url.input")
                ids.add("browser.toolbar.edit.url")
            }
            else -> {
                ids.add("$pkg:id/url_bar")
                ids.add("$pkg:id/location_bar_edit_text")
                ids.add("$pkg:id/mozac_browser_toolbar_url_view")
                ids.add("$pkg:id/mozac_browser_toolbar_edit_url_view")
                ids.add("$pkg:id/url_field")
            }
        }
        return ids.toList()
    }

    fun toolbarContainerIdsForPackage(packageName: String): List<String> {
        val pkg = packageName.trim()
        if (pkg.isEmpty()) return emptyList()
        return listOf(
            "$pkg:id/composable_toolbar",
            "$pkg:id/mozac_browser_toolbar",
            "$pkg:id/toolbar"
        )
    }

    /**
     * Extracts and normalizes a bare lowercase hostname (without `www.`) from an
     * address bar string or URL. Returns `null` for internal browser pages,
     * search queries, `localhost`, or IP literals.
     */
    fun extractHostFromAddressBarText(raw: String?): String? {
        val cleaned = raw?.filterNot { it in INVISIBLE_FORMAT_CHARS }?.trim() ?: return null
        if (cleaned.isEmpty() || cleaned.length > 2048) return null
        if (cleaned.any { it.isWhitespace() || it.isISOControl() }) return null

        var candidate = cleaned.lowercase()
        for (scheme in IGNORED_SCHEMES) {
            if (candidate.startsWith(scheme)) return null
        }

        if (candidate.startsWith("https://")) {
            candidate = candidate.substring("https://".length)
        } else if (candidate.startsWith("http://")) {
            candidate = candidate.substring("http://".length)
        } else {
            val colonIdx = candidate.indexOf(':')
            val slashIdx = candidate.indexOf('/')
            if (colonIdx > 0 && (slashIdx == -1 || colonIdx < slashIdx)) {
                val beforeColon = candidate.substring(0, colonIdx)
                val afterColon = candidate.substring(colonIdx + 1)
                val portPart = afterColon.substringBefore('/').substringBefore('?').substringBefore('#')
                val portNum = portPart.toIntOrNull()
                if (!beforeColon.contains('.') || portNum == null || portNum !in 1..65535) {
                    return null
                }
            }
        }

        val authority = candidate
            .substringBefore('/')
            .substringBefore('?')
            .substringBefore('#')
        if (authority.isEmpty()) return null

        val hostPort = authority.substringAfterLast('@')
        if (hostPort.startsWith("[") || hostPort.endsWith("]")) return null

        val colonCount = hostPort.count { it == ':' }
        val hostRaw = when (colonCount) {
            0 -> hostPort
            1 -> {
                val idx = hostPort.indexOf(':')
                val portPart = hostPort.substring(idx + 1)
                val portNum = portPart.toIntOrNull()
                if (portNum == null || portNum !in 1..65535) return null
                hostPort.substring(0, idx)
            }
            else -> return null
        }

        var host = hostRaw.trimEnd('.')
        while (host.startsWith("www.")) {
            host = host.removePrefix("www.")
        }
        if (host.isEmpty() || host == "localhost" || host.endsWith(".localhost") || host.endsWith(".local")) {
            return null
        }
        if (IPV4_REGEX.matches(host)) {
            return null
        }
        if (!HOST_REGEX.matches(host)) {
            return null
        }

        val tld = host.substringAfterLast('.')
        if (!TLD_ALPHA_REGEX.matches(tld) && !TLD_PUNYCODE_REGEX.matches(tld)) {
            return null
        }

        return host
    }

    /**
     * Extracts a hostname from an address bar Accessibility `contentDescription`
     * (such as Fenix Compose `ADDRESSBAR_URL_BOX`: `" example.com. Search or enter address"`),
     * stripping localized prompt phrases and surrounding punctuation while still rejecting
     * internal pages, `localhost`, and IP literals (like `/blocked` on `127.0.0.1`).
     */
    fun extractHostFromAddressBarContentDesc(raw: String?): String? {
        val cleaned = raw?.filterNot { it in INVISIBLE_FORMAT_CHARS }?.trim() ?: return null
        if (cleaned.isEmpty() || cleaned.length > 2048) return null

        extractHostFromAddressBarText(cleaned)?.let { return it }

        val withoutHints = stripAddressBarHints(cleaned)
        if (withoutHints.isEmpty()) return null
        extractHostFromAddressBarText(withoutHints)?.let { return it }
        if (isInternalOrLocalUrlCandidate(withoutHints)) return null

        val segments = withoutHints.split(CLAUSE_SEPARATOR_REGEX)
        for (segment in segments) {
            val candidate = trimCandidatePunctuation(segment)
            if (candidate.isEmpty()) continue
            extractHostFromAddressBarText(candidate)?.let { return it }
            if (isInternalOrLocalUrlCandidate(candidate)) return null
        }

        val firstSegment = segments.firstOrNull()?.let(::trimCandidatePunctuation).orEmpty()
        val firstToken = firstSegment
            .split(Regex("""\s+"""), limit = 2)
            .firstOrNull()
            ?.let(::trimCandidatePunctuation)
            .orEmpty()
        if (firstToken.isNotEmpty()) {
            if (isInternalOrLocalUrlCandidate(firstToken)) return null
            extractHostFromAddressBarText(firstToken)?.let { return it }
        }
        return null
    }

    private fun stripAddressBarHints(cleaned: String): String {
        var result = cleaned
        for (phrase in ADDRESS_BAR_HINT_PHRASES) {
            val idx = result.indexOf(phrase, ignoreCase = true)
            if (idx >= 0) {
                result = (result.substring(0, idx) + " " + result.substring(idx + phrase.length)).trim()
            }
        }
        return trimCandidatePunctuation(result)
    }

    private fun trimCandidatePunctuation(raw: String): String {
        return raw.trim { ch ->
            ch.isWhitespace() ||
                ch == '.' || ch == ',' || ch == ';' || ch == ':' ||
                ch == '!' || ch == '?' || ch == '。' || ch == '、' ||
                ch == '—' || ch == '–' || ch == '-' || ch == '|' ||
                ch == '"' || ch == '\'' || ch == '(' || ch == ')' ||
                ch == '[' || ch == ']'
        }
    }

    private fun isInternalOrLocalUrlCandidate(raw: String?): Boolean {
        val cleaned = raw?.filterNot { it in INVISIBLE_FORMAT_CHARS }?.trim()?.lowercase() ?: return false
        if (cleaned.isEmpty() || cleaned.any { it.isWhitespace() || it.isISOControl() }) return false
        if (IGNORED_SCHEMES.any { cleaned.startsWith(it) }) return true
        if (cleaned.startsWith("http://") || cleaned.startsWith("https://")) {
            return extractHostFromAddressBarText(cleaned) == null
        }
        val authority = cleaned.substringBefore('/').substringBefore('?').substringBefore('#')
        val hostPart = authority.substringAfterLast('@').substringBefore(':').trimEnd('.')
        return hostPart == "localhost" ||
            hostPart.endsWith(".localhost") ||
            hostPart.endsWith(".local") ||
            IPV4_REGEX.matches(hostPart)
    }

    /**
     * Returns true when an address bar text or `contentDescription` already displays
     * Chronos's local `/blocked` page (`127.0.0.1:<port>/blocked...` or `localhost:<port>/blocked...`),
     * ignoring external URLs that merely contain `/blocked` in query/path parameters.
     */
    fun isBlockedPageAddressBarText(raw: String?): Boolean {
        val cleaned = raw?.filterNot { it in INVISIBLE_FORMAT_CHARS }?.trim() ?: return false
        if (cleaned.isEmpty() || cleaned.length > 2048) return false

        fun matchesBlockedLocalUrl(candidateRaw: String): Boolean {
            var candidate = candidateRaw.trim().lowercase()
            if (candidate.isEmpty() || candidate.any { it.isWhitespace() || it.isISOControl() }) {
                return false
            }
            if (candidate.startsWith("http://")) {
                candidate = candidate.substring("http://".length)
            } else if (candidate.startsWith("https://")) {
                candidate = candidate.substring("https://".length)
            }
            val slashIdx = candidate.indexOf('/')
            if (slashIdx <= 0) return false
            val authority = candidate.substring(0, slashIdx)
            val pathAndQuery = candidate.substring(slashIdx)
            if (pathAndQuery != "/blocked" &&
                !pathAndQuery.startsWith("/blocked?") &&
                !pathAndQuery.startsWith("/blocked/") &&
                !pathAndQuery.startsWith("/blocked#")
            ) {
                return false
            }
            val hostPart = authority.substringAfterLast('@').substringBefore(':').trimEnd('.')
            return hostPart == "127.0.0.1" || hostPart == "localhost"
        }

        if (matchesBlockedLocalUrl(cleaned)) return true
        val withoutHints = stripAddressBarHints(cleaned)
        if (matchesBlockedLocalUrl(withoutHints)) return true

        val segments = withoutHints.split(CLAUSE_SEPARATOR_REGEX)
        for (segment in segments) {
            val candidate = trimCandidatePunctuation(segment)
            if (candidate.isNotEmpty() && matchesBlockedLocalUrl(candidate)) {
                return true
            }
        }
        val firstToken = segments.firstOrNull()
            ?.let(::trimCandidatePunctuation)
            ?.split(Regex("""\s+"""), limit = 2)
            ?.firstOrNull()
            ?.let(::trimCandidatePunctuation)
            .orEmpty()
        return firstToken.isNotEmpty() && matchesBlockedLocalUrl(firstToken)
    }

    /**
     * Reads the current browser address bar from [root], ignoring tab-switcher, history,
     * bookmarks, and menu screens.
     */
    fun extractHostFromRoot(
        root: AccessibilityNodeInfo?,
        packageName: String,
        eventClassName: String = ""
    ): String? {
        return when (val outcome = scanRoot(root, packageName, eventClassName)) {
            is ScanOutcome.HostFound -> outcome.host
            else -> null
        }
    }

    fun isNonPageClassName(className: String?): Boolean {
        val cls = className?.trim()?.lowercase() ?: return false
        if (cls.isEmpty()) return false
        return NON_PAGE_CLASS_MARKERS.any { cls.contains(it) }
    }

    fun isNonPageViewId(viewIdResourceName: String?): Boolean {
        val resId = viewIdResourceName?.trim()?.lowercase() ?: return false
        if (resId.isEmpty()) return false
        return NON_PAGE_VIEW_ID_MARKERS.any { resId.contains(it) }
    }

    fun isExcludedAddressBarViewId(viewIdResourceName: String?): Boolean {
        val resId = viewIdResourceName?.trim()?.lowercase() ?: return false
        if (resId.isEmpty()) return false
        return NON_ADDRESS_BAR_ID_EXCLUSIONS.any { resId.contains(it) }
    }

    fun isAddressBarViewId(viewIdResourceName: String?): Boolean {
        val resId = viewIdResourceName?.trim()?.lowercase() ?: return false
        if (resId.isEmpty()) return false
        if (NON_ADDRESS_BAR_ID_EXCLUSIONS.any { resId.contains(it) }) return false
        return ADDRESS_BAR_SUFFIXES.any { resId.endsWith(it) } ||
            resId in COMPOSE_ADDRESS_BAR_TAGS ||
            resId.contains("omnibox") ||
            resId.contains("location_bar") ||
            resId.contains("url_bar") ||
            resId.contains("urlbar") ||
            resId.contains("address_bar") ||
            resId.contains("addressbar") ||
            resId.contains("toolbar_url") ||
            resId.contains("mozac_browser_toolbar_url") ||
            resId.contains("mozac_browser_toolbar_edit_url") ||
            resId.contains("mozac_browser_toolbar_origin")
    }

    fun isToolbarContainerViewId(viewIdResourceName: String?): Boolean {
        val resId = viewIdResourceName?.trim()?.lowercase() ?: return false
        if (resId.isEmpty()) return false
        if (isNonPageViewId(resId)) return false
        return resId.contains("mozac_browser_toolbar") ||
            resId.contains("browser_toolbar") ||
            resId.contains("composable_toolbar") ||
            resId.endsWith(":id/toolbar")
    }

    fun isNonPageBrowserScreen(
        root: AccessibilityNodeInfo?,
        packageName: String,
        eventClassName: String = ""
    ): Boolean {
        if (root == null || !isBrowserPackage(packageName)) return false
        if (isNonPageClassName(eventClassName) || isNonPageClassName(root.className?.toString())) {
            return true
        }
        val queue = ArrayDeque<Pair<AccessibilityNodeInfo, Int>>()
        queue.add(root to 0)
        var visited = 0
        while (queue.isNotEmpty() && visited < MAX_FALLBACK_NODES) {
            val (node, depth) = queue.removeFirst()
            visited++
            val cls = node.className?.toString() ?: ""
            if (depth > 0 && isWebContentContainer(cls)) {
                continue
            }
            if (node.isVisibleToUser &&
                (isNonPageViewId(node.viewIdResourceName) || (depth > 0 && isNonPageClassName(cls)))
            ) {
                return true
            }
            if (depth < MAX_FALLBACK_DEPTH) {
                val count = node.childCount
                for (i in 0 until count) {
                    val child = node.getChild(i) ?: continue
                    queue.add(child to (depth + 1))
                }
            }
        }
        return false
    }

    fun isNonPageSnapshotTree(
        root: NodeSnapshot?,
        packageName: String,
        eventClassName: String = ""
    ): Boolean {
        if (root == null || !isBrowserPackage(packageName)) return false
        if (isNonPageClassName(eventClassName) || isNonPageClassName(root.className)) {
            return true
        }
        val queue = ArrayDeque<Pair<NodeSnapshot, Int>>()
        queue.add(root to 0)
        var visited = 0
        while (queue.isNotEmpty() && visited < MAX_FALLBACK_NODES) {
            val (node, depth) = queue.removeFirst()
            visited++
            val cls = node.className ?: ""
            if (depth > 0 && isWebContentContainer(cls)) {
                continue
            }
            if (node.isVisibleToUser &&
                (isNonPageViewId(node.viewIdResourceName) || (depth > 0 && isNonPageClassName(cls)))
            ) {
                return true
            }
            if (depth < MAX_FALLBACK_DEPTH) {
                for (child in node.children) {
                    queue.add(child to (depth + 1))
                }
            }
        }
        return false
    }

    fun scanRoot(
        root: AccessibilityNodeInfo?,
        packageName: String,
        eventClassName: String = ""
    ): ScanOutcome {
        if (root == null) return ScanOutcome.Unreadable
        if (!isBrowserPackage(packageName)) return ScanOutcome.NoAddressBarFound
        if (isNonPageBrowserScreen(root, packageName, eventClassName)) {
            return ScanOutcome.NonPageScreen
        }

        var sawAddressBar = false
        var sawFocusedEditable = false
        var sawWebPage = false

        // 1. Direct lookup using known browser address-bar view IDs.
        for (viewId in knownViewIdsForPackage(packageName)) {
            val nodes = try {
                root.findAccessibilityNodeInfosByViewId(viewId)
            } catch (_: Throwable) {
                emptyList()
            }
            if (nodes != null) {
                for (node in nodes) {
                    if (!node.isVisibleToUser || node.isPassword) continue
                    sawAddressBar = true
                    if (node.isEditable && node.isFocused) {
                        sawFocusedEditable = true
                        continue
                    }
                    val host = extractHostFromNodeTextOrDesc(node, allowContentDescFallback = true)
                    if (host != null) return ScanOutcome.HostFound(host)
                }
            }
        }

        if (sawFocusedEditable) {
            return ScanOutcome.EditingInProgress
        }

        // 2. Bounded chrome fallback: ONLY address-bar view IDs or nodes inside an explicit
        // browser toolbar container. Never read tab cards, lists/grids, or WebView/GeckoView DOMs.
        val queue = ArrayDeque<Triple<AccessibilityNodeInfo, Int, Boolean>>()
        queue.add(Triple(root, 0, false))
        var visited = 0

        while (queue.isNotEmpty() && visited < MAX_FALLBACK_NODES) {
            val (node, depth, inToolbar) = queue.removeFirst()
            visited++

            val resId = node.viewIdResourceName?.lowercase() ?: ""
            val cls = node.className?.toString() ?: ""
            if (isWebContentContainer(cls) && node.isVisibleToUser) sawWebPage = true
            if (depth > 0 && (isWebContentContainer(cls) || isListOrGridContainer(cls))) {
                continue
            }

            val nextInToolbar = inToolbar || isToolbarContainerViewId(resId)
            val isExcluded = NON_ADDRESS_BAR_ID_EXCLUSIONS.any { resId.contains(it) }
            val matchesAddressBarId = isAddressBarViewId(resId)
            val isToolbarTextNode = nextInToolbar && !isExcluded &&
                (cls.endsWith("EditText") || cls.endsWith("TextView"))

            if (node.isVisibleToUser && !node.isPassword && (matchesAddressBarId || isToolbarTextNode)) {
                sawAddressBar = true
                if (node.isEditable && node.isFocused) {
                    sawFocusedEditable = true
                } else {
                    val host = extractHostFromNodeTextOrDesc(
                        node,
                        allowContentDescFallback = matchesAddressBarId
                    )
                    if (host != null) return ScanOutcome.HostFound(host)
                }
            }

            if (depth < MAX_FALLBACK_DEPTH) {
                val count = node.childCount
                for (i in 0 until count) {
                    val child = node.getChild(i) ?: continue
                    queue.add(Triple(child, depth + 1, nextInToolbar))
                }
            }
        }

        if (sawFocusedEditable) {
            return ScanOutcome.EditingInProgress
        }
        return when {
            sawAddressBar -> ScanOutcome.InternalOrEmpty
            sawWebPage -> ScanOutcome.PageWithoutAddressBar
            else -> ScanOutcome.NoAddressBarFound
        }
    }

    /** Pure-Kotlin mirror of [scanRoot] for deterministic JVM unit tests without Robolectric. */
    fun scanSnapshotTree(
        root: NodeSnapshot?,
        packageName: String,
        eventClassName: String = "",
        screenHeight: Int = 1920
    ): ScanOutcome {
        if (root == null) return ScanOutcome.Unreadable
        if (!isBrowserPackage(packageName)) return ScanOutcome.NoAddressBarFound
        if (isNonPageSnapshotTree(root, packageName, eventClassName)) {
            return ScanOutcome.NonPageScreen
        }

        val knownIds = knownViewIdsForPackage(packageName)
        val allNodes = flattenSnapshot(root)
        var sawAddressBar = false
        var sawFocusedEditable = false
        var sawWebPage = false

        for (viewId in knownIds) {
            for (node in allNodes) {
                if (node.viewIdResourceName != viewId) continue
                if (!node.isVisibleToUser || node.isPassword) continue
                sawAddressBar = true
                if (node.isEditable && node.isFocused) {
                    sawFocusedEditable = true
                    continue
                }
                val host = extractHostFromSnapshot(node, allowContentDescFallback = true)
                if (host != null) return ScanOutcome.HostFound(host)
            }
        }

        if (sawFocusedEditable) {
            return ScanOutcome.EditingInProgress
        }

        val queue = ArrayDeque<Triple<NodeSnapshot, Int, Boolean>>()
        queue.add(Triple(root, 0, false))
        var visited = 0

        while (queue.isNotEmpty() && visited < MAX_FALLBACK_NODES) {
            val (node, depth, inToolbar) = queue.removeFirst()
            visited++
            val resId = node.viewIdResourceName?.lowercase() ?: ""
            val cls = node.className ?: ""
            if (isWebContentContainer(cls) && node.isVisibleToUser) sawWebPage = true
            if (depth > 0 && (isWebContentContainer(cls) || isListOrGridContainer(cls))) {
                continue
            }

            val nextInToolbar = inToolbar || isToolbarContainerViewId(resId)
            val isExcluded = NON_ADDRESS_BAR_ID_EXCLUSIONS.any { resId.contains(it) }
            val matchesAddressBarId = isAddressBarViewId(resId)
            val isToolbarTextNode = nextInToolbar && !isExcluded &&
                (cls.endsWith("EditText") || cls.endsWith("TextView"))

            if (node.isVisibleToUser && !node.isPassword && (matchesAddressBarId || isToolbarTextNode)) {
                sawAddressBar = true
                if (node.isEditable && node.isFocused) {
                    sawFocusedEditable = true
                } else {
                    val host = extractHostFromSnapshot(node, allowContentDescFallback = matchesAddressBarId)
                    if (host != null) return ScanOutcome.HostFound(host)
                }
            }

            if (depth < MAX_FALLBACK_DEPTH) {
                for (child in node.children) {
                    queue.add(Triple(child, depth + 1, nextInToolbar))
                }
            }
        }

        if (sawFocusedEditable) {
            return ScanOutcome.EditingInProgress
        }
        return when {
            sawAddressBar -> ScanOutcome.InternalOrEmpty
            sawWebPage -> ScanOutcome.PageWithoutAddressBar
            else -> ScanOutcome.NoAddressBarFound
        }
    }

    private fun flattenSnapshot(root: NodeSnapshot): List<NodeSnapshot> {
        val out = ArrayList<NodeSnapshot>(32)
        val queue = ArrayDeque<NodeSnapshot>()
        queue.add(root)
        while (queue.isNotEmpty() && out.size < MAX_FALLBACK_NODES * 2) {
            val n = queue.removeFirst()
            out.add(n)
            for (c in n.children) {
                queue.add(c)
            }
        }
        return out
    }

    private fun isWebContentContainer(className: String): Boolean {
        return className == "android.webkit.WebView" ||
            className.endsWith(".WebView") ||
            className.contains("GeckoView", ignoreCase = true)
    }

    fun isListOrGridContainer(className: String): Boolean {
        return className.endsWith("RecyclerView") ||
            className.endsWith("ListView") ||
            className.endsWith("GridView")
    }

    private fun extractHostFromNodeTextOrDesc(
        node: AccessibilityNodeInfo,
        allowContentDescFallback: Boolean
    ): String? {
        val text = node.text?.toString()
        val fromText = extractHostFromAddressBarText(text)
        if (fromText != null) return fromText
        if (isInternalOrLocalUrlCandidate(text)) return null
        if (allowContentDescFallback) {
            val desc = node.contentDescription?.toString()
            return extractHostFromAddressBarContentDesc(desc)
        }
        return null
    }

    private fun extractHostFromSnapshot(
        node: NodeSnapshot,
        allowContentDescFallback: Boolean
    ): String? {
        val fromText = extractHostFromAddressBarText(node.text)
        if (fromText != null) return fromText
        if (isInternalOrLocalUrlCandidate(node.text)) return null
        if (allowContentDescFallback) {
            return extractHostFromAddressBarContentDesc(node.contentDescription)
        }
        return null
    }

    private const val MAX_FALLBACK_NODES = 250
    private const val MAX_FALLBACK_DEPTH = 18
}
