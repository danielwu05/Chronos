package io.github.danielwu05.chronos

/**
 * Pure-Kotlin state machine for browser address-bar discovery and navigation
 * to `/blocked`, decoupled from Android framework singletons for JVM unit tests
 * with simulated Chrome and Firefox 160 Accessibility trees.
 */
class BrowserAddressNavigator {

    interface NavNode {
        val viewIdResourceName: String?
        val className: String?
        val text: String?
        val contentDescription: String?
        val isEditable: Boolean
        val isFocused: Boolean
        val isClickable: Boolean
        val isPassword: Boolean
        val isVisibleToUser: Boolean
        val childCount: Int

        fun childAt(index: Int): NavNode?
        fun parent(): NavNode?
        fun findByViewId(viewId: String): List<NavNode>
        fun performClick(): Boolean
        fun performFocus(): Boolean
        fun performSetText(text: String): Boolean
        fun performImeEnter(): Boolean
        fun refresh(): Boolean
        /** FX-1 r2: centro do nó na tela (para o gesto de toque); null se desconhecido. */
        fun boundsCenter(): Pair<Int, Int>? = null
    }

    interface NavEnvironment {
        fun resolveRoot(browserPkg: String): NavNode?
        fun isNonPageScreen(root: NavNode, browserPkg: String): Boolean
        fun scheduleDelayed(delayMs: Long, block: () -> Unit)
        fun log(message: String)
        /** FX-1 r2: toque real (gesto de acessibilidade) na tela; false se indisponível. */
        fun tapAt(x: Int, y: Int): Boolean = false
    }

    private class InFlightSession(
        val key: String,
        val callbacks: MutableList<(Boolean) -> Unit>
    )

    private var activeSession: InFlightSession? = null

    fun navigate(
        browserPkg: String,
        url: String,
        sdkInt: Int,
        env: NavEnvironment,
        onResult: (Boolean) -> Unit
    ) {
        if (!BrowserUrlExtractor.isBrowserPackage(browserPkg) || sdkInt < ANDROID_R_SDK_INT) {
            env.log("navigateBrowserTo pkg=$browserPkg step=precheck ok=false")
            onResult(false)
            return
        }

        val requestKey = buildRequestKey(browserPkg, url)
        val session: InFlightSession
        synchronized(this) {
            val current = activeSession
            if (current != null && current.key == requestKey) {
                current.callbacks.add(onResult)
                env.log("navigateBrowserTo pkg=$browserPkg step=coalesce ok=true")
                return
            }
            session = InFlightSession(requestKey, mutableListOf(onResult))
            activeSession = session
        }

        fun finish(ok: Boolean) {
            val callbacks: List<(Boolean) -> Unit>
            synchronized(this) {
                if (activeSession === session) {
                    activeSession = null
                }
                callbacks = session.callbacks.toList()
                session.callbacks.clear()
            }
            env.log("navigateBrowserTo pkg=$browserPkg step=done ok=$ok")
            for (cb in callbacks) {
                cb(ok)
            }
        }

        val root = env.resolveRoot(browserPkg)
        if (root == null) {
            env.log("navigateBrowserTo pkg=$browserPkg step=resolve_root ok=false")
            finish(false)
            return
        }
        if (env.isNonPageScreen(root, browserPkg)) {
            env.log("navigateBrowserTo pkg=$browserPkg step=non_page ok=false")
            finish(false)
            return
        }

        if (BrowserUrlExtractor.isBlockedPageAddressBarText(url) &&
            isRootAlreadyOnBlockedPage(root, browserPkg)
        ) {
            env.log("navigateBrowserTo pkg=$browserPkg step=already_blocked ok=true")
            finish(true)
            return
        }

        val editableDirect = findAddressBarCandidates(root, browserPkg, preferEditable = true)
        if (editableDirect.isNotEmpty()) {
            env.log("navigateBrowserTo pkg=$browserPkg step=find_editable_direct ok=true")
            submitEditableCandidates(
                browserPkg = browserPkg,
                candidateNodes = editableDirect,
                url = url,
                sdkInt = sdkInt,
                env = env,
                onResult = ::finish
            )
            return
        }

        val displayCandidates = findAddressBarCandidates(root, browserPkg, preferEditable = false)
        env.log("navigateBrowserTo pkg=$browserPkg step=find_display ok=${displayCandidates.isNotEmpty()}")
        var clicked = displayCandidates.any { clickToEnterEditMode(it) }
        env.log("navigateBrowserTo pkg=$browserPkg step=click_display ok=$clicked")
        if (!clicked) {
            // FX-1 r2: Firefox 160 (Compose) trata o toque por pointerInput: sem ACTION_CLICK em
            // nenhum nó. Reserva: gesto de toque real no centro da barra de endereço.
            clicked = tapToEnterEditMode(displayCandidates, env)
            env.log("navigateBrowserTo pkg=$browserPkg step=tap_display ok=$clicked")
        }
        if (!clicked) {
            finish(false)
            return
        }

        pollEditableBarAndSubmit(
            browserPkg = browserPkg,
            url = url,
            sdkInt = sdkInt,
            env = env,
            attemptsRemaining = MAX_POLL_ATTEMPTS,
            onResult = ::finish
        )
    }

    private fun pollEditableBarAndSubmit(
        browserPkg: String,
        url: String,
        sdkInt: Int,
        env: NavEnvironment,
        attemptsRemaining: Int,
        onResult: (Boolean) -> Unit
    ) {
        env.scheduleDelayed(POLL_INTERVAL_MS) {
            val root = env.resolveRoot(browserPkg)
            if (root == null) {
                env.log("navigateBrowserTo pkg=$browserPkg step=poll_root ok=false")
                if (attemptsRemaining > 1) {
                    pollEditableBarAndSubmit(browserPkg, url, sdkInt, env, attemptsRemaining - 1, onResult)
                } else {
                    onResult(false)
                }
                return@scheduleDelayed
            }

            if (BrowserUrlExtractor.isBlockedPageAddressBarText(url) &&
                isRootAlreadyOnBlockedPage(root, browserPkg)
            ) {
                env.log("navigateBrowserTo pkg=$browserPkg step=already_blocked ok=true")
                onResult(true)
                return@scheduleDelayed
            }

            val editCandidates = findAddressBarCandidates(root, browserPkg, preferEditable = true)
            if (editCandidates.isEmpty() && env.isNonPageScreen(root, browserPkg)) {
                env.log("navigateBrowserTo pkg=$browserPkg step=non_page ok=false")
                onResult(false)
                return@scheduleDelayed
            }

            if (editCandidates.isNotEmpty()) {
                env.log("navigateBrowserTo pkg=$browserPkg step=find_editable ok=true")
                submitEditableCandidates(
                    browserPkg = browserPkg,
                    candidateNodes = editCandidates,
                    url = url,
                    sdkInt = sdkInt,
                    env = env,
                    onResult = { submitted ->
                        if (submitted) {
                            onResult(true)
                        } else if (attemptsRemaining > 1) {
                            pollEditableBarAndSubmit(browserPkg, url, sdkInt, env, attemptsRemaining - 1, onResult)
                        } else {
                            onResult(false)
                        }
                    }
                )
                return@scheduleDelayed
            }

            if (attemptsRemaining == RECLICK_AT_ATTEMPT) {
                val reclickCandidates = findAddressBarCandidates(root, browserPkg, preferEditable = false)
                var reclicked = reclickCandidates.any { clickToEnterEditMode(it) }
                if (!reclicked) {
                    reclicked = tapToEnterEditMode(reclickCandidates, env)
                }
                env.log("navigateBrowserTo pkg=$browserPkg step=reclick_display ok=$reclicked")
            }

            if (attemptsRemaining > 1) {
                pollEditableBarAndSubmit(browserPkg, url, sdkInt, env, attemptsRemaining - 1, onResult)
            } else {
                env.log("navigateBrowserTo pkg=$browserPkg step=find_editable ok=false")
                onResult(false)
            }
        }
    }

    private fun submitEditableCandidates(
        browserPkg: String,
        candidateNodes: List<NavNode>,
        url: String,
        sdkInt: Int,
        env: NavEnvironment,
        onResult: (Boolean) -> Unit
    ) {
        if (!BrowserUrlExtractor.isFirefoxFamilyPackage(browserPkg)) {
            val ok = tryFillAndSubmitSync(browserPkg, candidateNodes, url, sdkInt, requireImeEnter = true, env = env)
            onResult(ok)
            return
        }

        // Firefox Fenix (Compose & InlineAutocompleteEditText): focus/click if unfocused, set text,
        // wait briefly for Compose recomposition, then dispatch ACTION_IME_ENTER.
        var setNode: NavNode? = null
        for (node in candidateNodes) {
            if (!node.isVisibleToUser || node.isPassword) continue
            try {
                if (!node.isFocused) {
                    node.performClick()
                }
                node.performFocus()
                val textSet = node.performSetText(url)
                env.log("navigateBrowserTo pkg=$browserPkg step=set_text ok=$textSet")
                if (textSet) {
                    setNode = node
                    break
                }
            } catch (_: Throwable) {
            }
        }
        val targetNode = setNode
        if (targetNode == null) {
            onResult(false)
            return
        }

        env.scheduleDelayed(FIREFOX_IME_ENTER_DELAY_MS) {
            if (sdkInt < ANDROID_R_SDK_INT) {
                onResult(false)
                return@scheduleDelayed
            }
            if (tryImeEnterWithRefresh(browserPkg, targetNode, env)) {
                env.log("navigateBrowserTo pkg=$browserPkg step=ime_enter ok=true")
                onResult(true)
                return@scheduleDelayed
            }

            // One short extra settle frame in case Compose TextField attached OnImeAction slightly later.
            env.scheduleDelayed(FIREFOX_IME_ENTER_DELAY_MS) {
                val retryOk = tryImeEnterWithRefresh(browserPkg, targetNode, env)
                env.log("navigateBrowserTo pkg=$browserPkg step=ime_enter ok=$retryOk")
                onResult(retryOk)
            }
        }
    }

    private fun tryImeEnterWithRefresh(
        browserPkg: String,
        targetNode: NavNode,
        env: NavEnvironment
    ): Boolean {
        var entered = false
        try {
            targetNode.refresh()
            if (!targetNode.isFocused) {
                targetNode.performFocus()
            }
            entered = targetNode.performImeEnter()
        } catch (_: Throwable) {
        }
        if (entered) return true

        val refreshedRoot = env.resolveRoot(browserPkg) ?: return false
        val refreshed = findAddressBarCandidates(refreshedRoot, browserPkg, preferEditable = true)
        for (candidate in refreshed) {
            if (!candidate.isVisibleToUser || candidate.isPassword) continue
            val ok = try {
                if (!candidate.isFocused) {
                    candidate.performFocus()
                }
                candidate.performImeEnter()
            } catch (_: Throwable) {
                false
            }
            if (ok) return true
        }
        return false
    }

    fun tryFillAndSubmitSync(
        browserPkg: String,
        candidateNodes: List<NavNode>,
        url: String,
        sdkInt: Int,
        requireImeEnter: Boolean,
        env: NavEnvironment? = null
    ): Boolean {
        for (node in candidateNodes) {
            if (!node.isVisibleToUser || node.isPassword) continue
            try {
                node.performFocus()
                val textSet = node.performSetText(url)
                env?.log("navigateBrowserTo pkg=$browserPkg step=set_text ok=$textSet")
                if (textSet) {
                    val entered = if (sdkInt >= ANDROID_R_SDK_INT) node.performImeEnter() else false
                    env?.log("navigateBrowserTo pkg=$browserPkg step=ime_enter ok=$entered")
                    if (requireImeEnter && !entered) continue
                    return true
                }
            } catch (_: Throwable) {
            }
        }
        return false
    }

    fun findAddressBarCandidates(
        root: NavNode,
        browserPkg: String,
        preferEditable: Boolean
    ): List<NavNode> {
        val knownIds = BrowserUrlExtractor.knownViewIdsForPackage(browserPkg)
        val knownNodes = mutableListOf<NavNode>()
        for (viewId in knownIds) {
            val nodes = try {
                root.findByViewId(viewId)
            } catch (_: Throwable) {
                emptyList()
            }
            for (n in nodes) {
                if (n.isVisibleToUser && !n.isPassword) {
                    knownNodes.add(n)
                }
            }
        }

        if (preferEditable) {
            val directEditable = knownNodes.filter { isEditableCandidate(it) }
            if (directEditable.isNotEmpty()) {
                return directEditable.distinct().sortedByDescending { it.isFocused }
            }
            val nestedEditable = mutableListOf<NavNode>()
            for (known in knownNodes) {
                collectEditableDescendants(known, nestedEditable)
            }
            if (nestedEditable.isNotEmpty()) {
                return nestedEditable.distinct().sortedByDescending { it.isFocused }
            }
        } else if (knownNodes.isNotEmpty()) {
            return knownNodes.distinct()
        }

        // Direct lookup inside toolbar containers bypasses large Compose suggestion lists above a bottom toolbar.
        val toolbarCandidates = mutableListOf<NavNode>()
        for (containerId in BrowserUrlExtractor.toolbarContainerIdsForPackage(browserPkg)) {
            val containers = try {
                root.findByViewId(containerId)
            } catch (_: Throwable) {
                emptyList()
            }
            for (container in containers) {
                scanTreeForAddressBar(
                    startNode = container,
                    preferEditable = preferEditable,
                    startInToolbar = true,
                    maxVisited = TOOLBAR_SCAN_LIMIT,
                    maxDepth = TOOLBAR_SCAN_DEPTH,
                    addressBarOut = toolbarCandidates,
                    fallbackEditOut = toolbarCandidates
                )
            }
        }
        if (toolbarCandidates.isNotEmpty()) {
            val distinct = toolbarCandidates.distinct()
            return if (preferEditable) distinct.sortedByDescending { it.isFocused } else distinct
        }

        val addressBarNodes = mutableListOf<NavNode>()
        val fallbackEditNodes = mutableListOf<NavNode>()
        scanTreeForAddressBar(
            startNode = root,
            preferEditable = preferEditable,
            startInToolbar = false,
            maxVisited = ROOT_BFS_LIMIT,
            maxDepth = ROOT_BFS_DEPTH,
            addressBarOut = addressBarNodes,
            fallbackEditOut = fallbackEditNodes
        )
        return if (preferEditable) {
            val chosen = if (addressBarNodes.isNotEmpty()) addressBarNodes else fallbackEditNodes
            chosen.distinct().sortedByDescending { it.isFocused }
        } else {
            addressBarNodes.distinct()
        }
    }

    private fun isRootAlreadyOnBlockedPage(root: NavNode, browserPkg: String): Boolean {
        val displayNodes = findAddressBarCandidates(root, browserPkg, preferEditable = false)
        val editNodes = findAddressBarCandidates(root, browserPkg, preferEditable = true)
        for (node in displayNodes + editNodes) {
            if (BrowserUrlExtractor.isBlockedPageAddressBarText(node.text) ||
                BrowserUrlExtractor.isBlockedPageAddressBarText(node.contentDescription)
            ) {
                return true
            }
        }
        return false
    }

    private fun collectEditableDescendants(start: NavNode, out: MutableList<NavNode>) {
        val queue = ArrayDeque<Pair<NavNode, Int>>()
        queue.add(start to 0)
        var visited = 0
        while (queue.isNotEmpty() && visited < 40) {
            val (node, depth) = queue.removeFirst()
            visited++
            if (depth > 0 && node.isVisibleToUser && !node.isPassword) {
                val resId = node.viewIdResourceName?.lowercase().orEmpty()
                if (!BrowserUrlExtractor.isExcludedAddressBarViewId(resId) && isEditableCandidate(node)) {
                    out.add(node)
                }
            }
            if (depth < 5) {
                for (i in 0 until node.childCount) {
                    node.childAt(i)?.let { queue.add(it to depth + 1) }
                }
            }
        }
    }

    private fun scanTreeForAddressBar(
        startNode: NavNode,
        preferEditable: Boolean,
        startInToolbar: Boolean,
        maxVisited: Int,
        maxDepth: Int,
        addressBarOut: MutableList<NavNode>,
        fallbackEditOut: MutableList<NavNode>
    ) {
        val queue = ArrayDeque<Triple<NavNode, Int, Boolean>>()
        queue.add(Triple(startNode, 0, startInToolbar))
        var visited = 0
        while (queue.isNotEmpty() && visited < maxVisited) {
            val (node, depth, inToolbar) = queue.removeFirst()
            visited++
            val resId = node.viewIdResourceName?.lowercase().orEmpty()
            val cls = node.className.orEmpty()
            if (depth > 0 && (cls.endsWith("WebView") || cls.contains("GeckoView", ignoreCase = true) || BrowserUrlExtractor.isListOrGridContainer(cls))) {
                continue
            }
            val nextInToolbar = inToolbar || BrowserUrlExtractor.isToolbarContainerViewId(resId)
            val isExcluded = BrowserUrlExtractor.isExcludedAddressBarViewId(resId)
            val isAddressBar = BrowserUrlExtractor.isAddressBarViewId(resId) ||
                (nextInToolbar && !isExcluded && (cls.endsWith("EditText") || cls.endsWith("TextView") || node.isEditable))
            if (node.isVisibleToUser && !node.isPassword) {
                if (preferEditable) {
                    if (isEditableCandidate(node) && !isExcluded) {
                        if (isAddressBar) {
                            addressBarOut.add(node)
                        } else {
                            fallbackEditOut.add(node)
                        }
                    }
                } else if (isAddressBar) {
                    addressBarOut.add(node)
                }
            }
            if (depth < maxDepth) {
                for (i in 0 until node.childCount) {
                    node.childAt(i)?.let { queue.add(Triple(it, depth + 1, nextInToolbar)) }
                }
            }
        }
    }

    private fun isEditableCandidate(node: NavNode): Boolean {
        val cls = node.className.orEmpty()
        return node.isEditable || cls.endsWith("EditText")
    }

    /** FX-1 r2: um único toque real no centro do primeiro candidato visível com posição conhecida. */
    private fun tapToEnterEditMode(candidates: List<NavNode>, env: NavEnvironment): Boolean {
        val target = candidates.firstOrNull { it.isVisibleToUser && it.boundsCenter() != null } ?: return false
        val (x, y) = target.boundsCenter() ?: return false
        return try {
            env.tapAt(x, y)
        } catch (_: Throwable) {
            false
        }
    }

    private fun clickToEnterEditMode(node: NavNode): Boolean {
        if (node.isClickable) {
            val ok = try {
                node.performClick()
            } catch (_: Throwable) {
                false
            }
            if (ok) return true
        }

        // Check clickable visible descendants (Compose wrappers may place Modifier.clickable inside testTag).
        val queue = ArrayDeque<Pair<NavNode, Int>>()
        queue.add(node to 0)
        var visited = 0
        while (queue.isNotEmpty() && visited < 24) {
            val (cur, depth) = queue.removeFirst()
            visited++
            if (depth > 0 && cur.isVisibleToUser && cur.isClickable) {
                val ok = try {
                    cur.performClick()
                } catch (_: Throwable) {
                    false
                }
                if (ok) return true
            }
            if (depth < 4) {
                for (i in 0 until cur.childCount) {
                    cur.childAt(i)?.let { queue.add(it to depth + 1) }
                }
            }
        }

        val directOk = try {
            node.performClick()
        } catch (_: Throwable) {
            false
        }
        if (directOk) return true

        // XML Fenix places clickable mozac_browser_toolbar_origin_view above non-clickable url_view.
        var parent: NavNode? = try {
            node.parent()
        } catch (_: Throwable) {
            null
        }
        for (step in 1..3) {
            if (parent == null) break
            if (parent.isClickable) {
                val ok = try {
                    parent.performClick()
                } catch (_: Throwable) {
                    false
                }
                if (ok) return true
            }
            parent = try {
                parent.parent()
            } catch (_: Throwable) {
                null
            }
        }
        return false
    }

    private fun buildRequestKey(browserPkg: String, url: String): String {
        if (BrowserUrlExtractor.isBlockedPageAddressBarText(url)) {
            val siteMatch = Regex("""(?:[?&])site=([^&#]+)""", RegexOption.IGNORE_CASE).find(url)
            val siteVal = siteMatch?.groupValues?.getOrNull(1)?.lowercase()
            if (!siteVal.isNullOrEmpty()) {
                return "$browserPkg|/blocked|$siteVal"
            }
        }
        return "$browserPkg|$url"
    }

    companion object {
        private const val ANDROID_R_SDK_INT = 30
        private const val MAX_POLL_ATTEMPTS = 12
        private const val RECLICK_AT_ATTEMPT = 8
        private const val POLL_INTERVAL_MS = 75L
        private const val FIREFOX_IME_ENTER_DELAY_MS = 80L
        private const val TOOLBAR_SCAN_LIMIT = 120
        private const val TOOLBAR_SCAN_DEPTH = 10
        private const val ROOT_BFS_LIMIT = 600
        private const val ROOT_BFS_DEPTH = 24

        fun shouldFallbackToNativeOverlay(
            navigated: Boolean,
            isServiceConnected: Boolean,
            currentForegroundPackage: String?,
            targetPackage: String,
            currentBrowserHost: String?,
            targetHost: String
        ): Boolean {
            return !navigated &&
                isServiceConnected &&
                currentForegroundPackage == targetPackage &&
                currentBrowserHost == targetHost
        }
    }
}
