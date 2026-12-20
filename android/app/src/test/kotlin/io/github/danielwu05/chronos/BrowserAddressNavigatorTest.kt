package io.github.danielwu05.chronos

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BrowserAddressNavigatorTest {

    private class FakeNavNode(
        override val viewIdResourceName: String? = null,
        override val className: String? = "android.view.View",
        override var text: String? = null,
        override var contentDescription: String? = null,
        override var isEditable: Boolean = false,
        override var isFocused: Boolean = false,
        override var isClickable: Boolean = false,
        override val isPassword: Boolean = false,
        override val isVisibleToUser: Boolean = true,
        private val initialChildren: List<FakeNavNode> = emptyList(),
        private val onClick: ((FakeNavNode) -> Boolean)? = null,
        private val onFocus: ((FakeNavNode) -> Boolean)? = null,
        private val onSetText: ((FakeNavNode, String) -> Boolean)? = null,
        private val onImeEnter: ((FakeNavNode) -> Boolean)? = null,
        private val actionLog: MutableList<String>? = null,
        private val center: Pair<Int, Int>? = null
    ) : BrowserAddressNavigator.NavNode {
        override fun boundsCenter(): Pair<Int, Int>? = center

        private var parentRef: FakeNavNode? = null
        private val childNodes = initialChildren.toMutableList()

        init {
            for (c in childNodes) {
                c.parentRef = this
            }
        }

        override val childCount: Int
            get() = childNodes.size

        override fun childAt(index: Int): BrowserAddressNavigator.NavNode? =
            childNodes.getOrNull(index)

        override fun parent(): BrowserAddressNavigator.NavNode? = parentRef

        override fun findByViewId(viewId: String): List<BrowserAddressNavigator.NavNode> {
            val out = mutableListOf<BrowserAddressNavigator.NavNode>()
            fun walk(n: FakeNavNode) {
                if (n.viewIdResourceName == viewId) {
                    out.add(n)
                }
                for (c in n.childNodes) {
                    walk(c)
                }
            }
            walk(this)
            return out
        }

        override fun performClick(): Boolean {
            actionLog?.add("click:${label()}")
            return onClick?.invoke(this) ?: isClickable
        }

        override fun performFocus(): Boolean {
            actionLog?.add("focus:${label()}")
            val ok = onFocus?.invoke(this) ?: true
            if (ok) isFocused = true
            return ok
        }

        override fun performSetText(text: String): Boolean {
            actionLog?.add("setText:${label()}:$text")
            val ok = onSetText?.invoke(this, text) ?: isEditable
            if (ok) this.text = text
            return ok
        }

        override fun performImeEnter(): Boolean {
            actionLog?.add("imeEnter:${label()}")
            return onImeEnter?.invoke(this) ?: isEditable
        }

        override fun refresh(): Boolean = true

        private fun label(): String = viewIdResourceName ?: className ?: "node"
    }

    private class FakeNavEnvironment(
        private var rootProvider: (String) -> FakeNavNode?
    ) : BrowserAddressNavigator.NavEnvironment {
        data class ScheduledTask(val runAtMs: Long, val block: () -> Unit)

        val logs = mutableListOf<String>()
        val taps = mutableListOf<Pair<Int, Int>>()
        var onTap: ((Int, Int) -> Boolean)? = null
        private val queue = mutableListOf<ScheduledTask>()

        override fun tapAt(x: Int, y: Int): Boolean {
            taps.add(x to y)
            return onTap?.invoke(x, y) ?: false
        }
        var currentTimeMs: Long = 0L
            private set

        override fun resolveRoot(browserPkg: String): BrowserAddressNavigator.NavNode? =
            rootProvider(browserPkg)

        override fun isNonPageScreen(
            root: BrowserAddressNavigator.NavNode,
            browserPkg: String
        ): Boolean = false

        override fun scheduleDelayed(delayMs: Long, block: () -> Unit) {
            queue.add(ScheduledTask(currentTimeMs + delayMs, block))
        }

        override fun log(message: String) {
            logs.add(message)
        }

        fun drainAll(maxSteps: Int = 50) {
            var steps = 0
            while (queue.isNotEmpty() && steps < maxSteps) {
                queue.sortBy { it.runAtMs }
                val next = queue.removeAt(0)
                if (next.runAtMs > currentTimeMs) {
                    currentTimeMs = next.runAtMs
                }
                next.block()
                steps++
            }
        }

        fun stepNext(): Boolean {
            if (queue.isEmpty()) return false
            queue.sortBy { it.runAtMs }
            val next = queue.removeAt(0)
            if (next.runAtMs > currentTimeMs) {
                currentTimeMs = next.runAtMs
            }
            next.block()
            return true
        }
    }

    @Test
    fun firefox160AddressBarUrlBoxClicksEntersEditModeSetsUrlAndSubmitsEnter() {
        val actions = mutableListOf<String>()
        var inEditMode = false
        var rootNullPollsRemaining = 1 // simulate transient null root right after tap
        val blockedUrl =
            "http://127.0.0.1:5545/blocked?entity=filter_guard&reason=filter_unsupported&site=m.youtube.com"

        fun buildDisplayTree(): FakeNavNode {
            return FakeNavNode(
                className = "android.widget.FrameLayout",
                initialChildren = listOf(
                    FakeNavNode(
                        className = "org.mozilla.geckoview.GeckoView",
                        initialChildren = listOf(
                            FakeNavNode(
                                className = "android.widget.TextView",
                                text = "Address Not Found"
                            )
                        )
                    ),
                    FakeNavNode(
                        viewIdResourceName = "org.mozilla.firefox:id/composable_toolbar",
                        className = "android.view.ViewGroup",
                        initialChildren = listOf(
                            FakeNavNode(
                                viewIdResourceName = "browser.toolbar.site.info.secure",
                                className = "android.widget.Button",
                                contentDescription = "Site information",
                                isClickable = true,
                                actionLog = actions
                            ),
                            FakeNavNode(
                                viewIdResourceName = "ADDRESSBAR_URL_BOX",
                                className = "android.view.View",
                                contentDescription = " m.youtube.com. Search or enter address",
                                isEditable = false,
                                isClickable = true,
                                actionLog = actions,
                                onClick = {
                                    inEditMode = true
                                    true
                                }
                            ),
                            FakeNavNode(
                                viewIdResourceName = "ADDRESSBAR_TABS_COUNTER",
                                className = "android.view.View",
                                contentDescription = "1 tab",
                                isClickable = true,
                                actionLog = actions
                            ),
                            FakeNavNode(
                                viewIdResourceName = "ADDRESSBAR_HORIZONTAL_DIVIDER",
                                className = "android.view.View"
                            )
                        )
                    )
                )
            )
        }

        fun buildEditTree(): FakeNavNode {
            // Include a large Compose AwesomeBar suggestions list before the bottom toolbar
            val suggestions = List(250) { idx ->
                FakeNavNode(
                    className = "android.view.View",
                    text = "suggestion $idx"
                )
            }
            return FakeNavNode(
                className = "android.widget.FrameLayout",
                initialChildren = listOf(
                    FakeNavNode(
                        className = "android.view.View",
                        initialChildren = suggestions
                    ),
                    FakeNavNode(
                        viewIdResourceName = "org.mozilla.firefox:id/composable_toolbar",
                        className = "android.view.ViewGroup",
                        initialChildren = listOf(
                            FakeNavNode(
                                viewIdResourceName = "ADDRESSBAR_URL_BOX",
                                className = "android.view.View",
                                isEditable = false,
                                initialChildren = listOf(
                                    FakeNavNode(
                                        className = "android.widget.EditText",
                                        isEditable = true,
                                        isFocused = false,
                                        isClickable = true,
                                        actionLog = actions
                                    )
                                )
                            )
                        )
                    )
                )
            )
        }

        val env = FakeNavEnvironment {
            if (!inEditMode) {
                buildDisplayTree()
            } else if (rootNullPollsRemaining > 0) {
                rootNullPollsRemaining--
                null
            } else {
                buildEditTree()
            }
        }

        val navigator = BrowserAddressNavigator()
        var result: Boolean? = null
        navigator.navigate(
            browserPkg = "org.mozilla.firefox",
            url = blockedUrl,
            sdkInt = 35,
            env = env
        ) { ok -> result = ok }

        env.drainAll()

        assertEquals(true, result)
        assertEquals("click:ADDRESSBAR_URL_BOX", actions.first())
        val setIdx = actions.indexOfFirst { it.startsWith("setText:") && it.endsWith(":$blockedUrl") }
        val enterIdx = actions.indexOfFirst { it.startsWith("imeEnter:") }
        assertTrue("Expected setText action, got $actions", setIdx > 0)
        assertTrue("Expected imeEnter after setText, got $actions", enterIdx > setIdx)
        assertFalse(
            "Must never click non-URL toolbar items: $actions",
            actions.any { it.contains("site.info") || it.contains("TABS_COUNTER") }
        )
        assertTrue(
            "Expected structured navigation logs, got ${env.logs}",
            env.logs.any { it.startsWith("navigateBrowserTo pkg=org.mozilla.firefox step=") && it.contains("ok=true") }
        )
    }

    @Test
    fun firefoxMozacToolbarUrlViewClicksOriginParentThenSetsTextAndEntersEditView() {
        val actions = mutableListOf<String>()
        var inEditMode = false
        val blockedUrl = "http://127.0.0.1:5545/blocked?entity=rule1&site=example.com&via=nav"

        val env = FakeNavEnvironment {
            if (!inEditMode) {
                FakeNavNode(
                    className = "android.widget.FrameLayout",
                    initialChildren = listOf(
                        FakeNavNode(
                            viewIdResourceName = "org.mozilla.firefox:id/mozac_browser_toolbar",
                            className = "android.view.ViewGroup",
                            initialChildren = listOf(
                                FakeNavNode(
                                    viewIdResourceName = "org.mozilla.firefox:id/mozac_browser_toolbar_origin_view",
                                    className = "android.widget.LinearLayout",
                                    isClickable = true,
                                    actionLog = actions,
                                    onClick = {
                                        inEditMode = true
                                        true
                                    },
                                    initialChildren = listOf(
                                        FakeNavNode(
                                            viewIdResourceName = "org.mozilla.firefox:id/mozac_browser_toolbar_url_view",
                                            className = "android.widget.TextView",
                                            text = "https://example.com",
                                            isEditable = false,
                                            isClickable = false,
                                            actionLog = actions
                                        )
                                    )
                                )
                            )
                        )
                    )
                )
            } else {
                FakeNavNode(
                    className = "android.widget.FrameLayout",
                    initialChildren = listOf(
                        FakeNavNode(
                            viewIdResourceName = "org.mozilla.firefox:id/mozac_browser_toolbar",
                            className = "android.view.ViewGroup",
                            initialChildren = listOf(
                                FakeNavNode(
                                    viewIdResourceName = "org.mozilla.firefox:id/mozac_browser_toolbar_edit_url_view",
                                    className = "android.widget.EditText",
                                    text = "https://example.com",
                                    isEditable = true,
                                    isFocused = true,
                                    actionLog = actions
                                )
                            )
                        )
                    )
                )
            }
        }

        val navigator = BrowserAddressNavigator()
        var result: Boolean? = null
        navigator.navigate(
            browserPkg = "org.mozilla.firefox",
            url = blockedUrl,
            sdkInt = 35,
            env = env
        ) { ok -> result = ok }

        env.drainAll()

        assertEquals(true, result)
        assertTrue(
            "Expected click on mozac toolbar view/origin, got $actions",
            actions.first().startsWith("click:org.mozilla.firefox:id/mozac_browser_toolbar")
        )
        assertTrue(
            actions.contains("setText:org.mozilla.firefox:id/mozac_browser_toolbar_edit_url_view:$blockedUrl")
        )
        assertTrue(
            actions.last() == "imeEnter:org.mozilla.firefox:id/mozac_browser_toolbar_edit_url_view"
        )
    }

    @Test
    fun chromeUrlBarRemainsSynchronousDirectFillAndEnterRegression() {
        val actions = mutableListOf<String>()
        val blockedUrl = "http://127.0.0.1:5545/blocked?entity=rule1&site=example.com&via=nav"

        val chromeTree = FakeNavNode(
            className = "android.widget.FrameLayout",
            initialChildren = listOf(
                FakeNavNode(
                    viewIdResourceName = "com.android.chrome:id/url_bar",
                    className = "android.widget.EditText",
                    text = "https://example.com",
                    isEditable = true,
                    isFocused = false,
                    isClickable = true,
                    actionLog = actions
                )
            )
        )

        val env = FakeNavEnvironment { chromeTree }
        val navigator = BrowserAddressNavigator()
        var result: Boolean? = null
        navigator.navigate(
            browserPkg = "com.android.chrome",
            url = blockedUrl,
            sdkInt = 35,
            env = env
        ) { ok -> result = ok }

        assertEquals("Chrome direct editable url_bar must complete synchronously", true, result)
        assertEquals(
            listOf(
                "focus:com.android.chrome:id/url_bar",
                "setText:com.android.chrome:id/url_bar:$blockedUrl",
                "imeEnter:com.android.chrome:id/url_bar"
            ),
            actions
        )
    }

    @Test
    fun missingAddressBarReturnsFalseAndTriggersNativeOverlayFallback() {
        val actions = mutableListOf<String>()
        val noBarTree = FakeNavNode(
            className = "android.widget.FrameLayout",
            initialChildren = listOf(
                FakeNavNode(
                    className = "org.mozilla.geckoview.GeckoView",
                    initialChildren = listOf(
                        FakeNavNode(
                            className = "android.widget.TextView",
                            text = "Address Not Found"
                        )
                    )
                )
            )
        )

        val env = FakeNavEnvironment { noBarTree }
        val navigator = BrowserAddressNavigator()
        var result: Boolean? = null
        navigator.navigate(
            browserPkg = "org.mozilla.firefox",
            url = "http://127.0.0.1:5545/blocked?entity=rule1&site=example.com",
            sdkInt = 35,
            env = env
        ) { ok -> result = ok }

        env.drainAll()

        assertEquals(false, result)
        assertTrue(actions.isEmpty())
        assertTrue(
            BrowserAddressNavigator.shouldFallbackToNativeOverlay(
                navigated = result == true,
                isServiceConnected = true,
                currentForegroundPackage = "org.mozilla.firefox",
                targetPackage = "org.mozilla.firefox",
                currentBrowserHost = "example.com",
                targetHost = "example.com"
            )
        )
        assertTrue(
            env.logs.any { it.startsWith("navigateBrowserTo pkg=org.mozilla.firefox step=") && it.contains("ok=false") }
        )
    }

    @Test
    fun alreadyOnBlockedPageDoesNotRenavigateAndPreventsLoop() {
        val actions = mutableListOf<String>()
        val blockedUrl =
            "http://127.0.0.1:5545/blocked?entity=filter_guard&reason=filter_unsupported&site=m.youtube.com"

        val firefoxAlreadyBlocked = FakeNavNode(
            className = "android.widget.FrameLayout",
            initialChildren = listOf(
                FakeNavNode(
                    viewIdResourceName = "org.mozilla.firefox:id/composable_toolbar",
                    className = "android.view.ViewGroup",
                    initialChildren = listOf(
                        FakeNavNode(
                            viewIdResourceName = "ADDRESSBAR_URL_BOX",
                            className = "android.view.View",
                            contentDescription =
                                " http://127.0.0.1:5545/blocked?entity=filter_guard&site=m.youtube.com. Search or enter address",
                            isEditable = false,
                            isClickable = true,
                            actionLog = actions
                        )
                    )
                )
            )
        )

        val env = FakeNavEnvironment { firefoxAlreadyBlocked }
        val navigator = BrowserAddressNavigator()
        var result: Boolean? = null
        navigator.navigate(
            browserPkg = "org.mozilla.firefox",
            url = blockedUrl,
            sdkInt = 35,
            env = env
        ) { ok -> result = ok }

        env.drainAll()

        assertEquals(true, result)
        assertTrue("Must not click/type/enter when already on /blocked: $actions", actions.isEmpty())
        assertTrue(
            env.logs.any { it == "navigateBrowserTo pkg=org.mozilla.firefox step=already_blocked ok=true" }
        )

        // Negative control: external site whose query param contains /blocked must still navigate!
        val externalWithBlockedQuery = FakeNavNode(
            className = "android.widget.FrameLayout",
            initialChildren = listOf(
                FakeNavNode(
                    viewIdResourceName = "com.android.chrome:id/url_bar",
                    className = "android.widget.EditText",
                    text = "https://example.com/?next=http://127.0.0.1:5545/blocked",
                    isEditable = true,
                    actionLog = actions
                )
            )
        )
        val chromeEnv = FakeNavEnvironment { externalWithBlockedQuery }
        var chromeResult: Boolean? = null
        navigator.navigate(
            browserPkg = "com.android.chrome",
            url = blockedUrl,
            sdkInt = 35,
            env = chromeEnv
        ) { ok -> chromeResult = ok }

        assertEquals(true, chromeResult)
        assertTrue("External URL with /blocked query must still navigate", actions.isNotEmpty())
    }

    @Test
    fun concurrentCallsForSameBrowserAndUrlCoalesceWithoutDoubleClick() {
        val actions = mutableListOf<String>()
        var inEditMode = false
        val blockedUrl =
            "http://127.0.0.1:5545/blocked?entity=filter_guard&reason=filter_unsupported&site=m.youtube.com"

        val env = FakeNavEnvironment {
            if (!inEditMode) {
                FakeNavNode(
                    className = "android.widget.FrameLayout",
                    initialChildren = listOf(
                        FakeNavNode(
                            viewIdResourceName = "ADDRESSBAR_URL_BOX",
                            className = "android.view.View",
                            contentDescription = " m.youtube.com. Search or enter address",
                            isEditable = false,
                            isClickable = true,
                            actionLog = actions,
                            onClick = {
                                inEditMode = true
                                true
                            }
                        )
                    )
                )
            } else {
                FakeNavNode(
                    className = "android.widget.FrameLayout",
                    initialChildren = listOf(
                        FakeNavNode(
                            viewIdResourceName = "ADDRESSBAR_URL_INPUT",
                            className = "android.widget.EditText",
                            isEditable = true,
                            isFocused = true,
                            actionLog = actions
                        )
                    )
                )
            }
        }

        val navigator = BrowserAddressNavigator()
        var res1: Boolean? = null
        var res2: Boolean? = null
        navigator.navigate("org.mozilla.firefox", blockedUrl, 35, env) { res1 = it }
        // Second call arrives while first poll is in-flight (e.g. Dart site_events racing Kotlin)
        navigator.navigate("org.mozilla.firefox", blockedUrl, 35, env) { res2 = it }

        env.drainAll()

        assertEquals(true, res1)
        assertEquals(true, res2)
        assertEquals(1, actions.count { it.startsWith("click:") })
    }

    @Test
    fun concurrentBlockedCallsForSameSiteWithDifferentQueryParamsCoalesce() {
        val actions = mutableListOf<String>()
        var inEditMode = false
        val kotlinUrl =
            "http://127.0.0.1:5545/blocked?entity=filter_guard&service=youtube&site=m.youtube.com&reason=filter_unsupported"
        val rustUrl =
            "http://127.0.0.1:5545/blocked?entity=filter_guard&reason=filter_unsupported&site=m.youtube.com"

        val env = FakeNavEnvironment {
            if (!inEditMode) {
                FakeNavNode(
                    className = "android.widget.FrameLayout",
                    initialChildren = listOf(
                        FakeNavNode(
                            viewIdResourceName = "ADDRESSBAR_URL_BOX",
                            className = "android.view.View",
                            contentDescription = " m.youtube.com. Search or enter address",
                            isEditable = false,
                            isClickable = true,
                            actionLog = actions,
                            onClick = {
                                inEditMode = true
                                true
                            }
                        )
                    )
                )
            } else {
                FakeNavNode(
                    className = "android.widget.FrameLayout",
                    initialChildren = listOf(
                        FakeNavNode(
                            viewIdResourceName = "ADDRESSBAR_URL_INPUT",
                            className = "android.widget.EditText",
                            isEditable = true,
                            isFocused = true,
                            actionLog = actions
                        )
                    )
                )
            }
        }

        val navigator = BrowserAddressNavigator()
        var res1: Boolean? = null
        var res2: Boolean? = null
        navigator.navigate("org.mozilla.firefox", kotlinUrl, 35, env) { res1 = it }
        navigator.navigate("org.mozilla.firefox", rustUrl, 35, env) { res2 = it }

        env.drainAll()

        assertEquals(true, res1)
        assertEquals(true, res2)
        assertEquals(1, actions.count { it.startsWith("click:") })
    }

    // ---- FX-1 r2: árvore REAL do Firefox 160 (uiautomator, 2026-12-02): ADDRESSBAR_URL_BOX não é clicável, nem os
    // filhos, nem os pais; o toque é tratado pelo Compose (pointerInput). Só um gesto de toque real abre a edição,
    // que mostra o EditText ADDRESSBAR_SEARCH_BOX.

    private fun ff160DisplayTree(actions: MutableList<String>): FakeNavNode = FakeNavNode(
        className = "android.widget.FrameLayout",
        initialChildren = listOf(
            FakeNavNode(className = "android.webkit.WebView", isClickable = true, actionLog = actions),
            FakeNavNode(
                viewIdResourceName = "org.mozilla.firefox:id/composable_toolbar",
                className = "android.view.ViewGroup",
                initialChildren = listOf(
                    FakeNavNode(
                        className = "android.view.View",
                        initialChildren = listOf(
                            FakeNavNode(
                                viewIdResourceName = "browser.toolbar.site.info.secure",
                                className = "android.widget.Button",
                                contentDescription = "Site information",
                                isClickable = true,
                                actionLog = actions
                            ),
                            FakeNavNode(
                                viewIdResourceName = "ADDRESSBAR_URL_BOX",
                                contentDescription = " m.youtube.com. ",
                                isClickable = false,
                                actionLog = actions,
                                center = 361 to 220
                            ),
                            FakeNavNode(
                                viewIdResourceName = "ADDRESSBAR_TABS_COUNTER",
                                isClickable = true,
                                actionLog = actions
                            )
                        )
                    )
                )
            )
        )
    )

    private fun ff160EditTree(actions: MutableList<String>): FakeNavNode = FakeNavNode(
        className = "android.widget.FrameLayout",
        initialChildren = listOf(
            FakeNavNode(
                viewIdResourceName = "ADDRESSBAR_EDIT_MODE",
                initialChildren = listOf(
                    FakeNavNode(
                        viewIdResourceName = "ADDRESSBAR_SEARCH_BOX",
                        className = "android.widget.EditText",
                        text = "https://m.youtube.com/",
                        isEditable = true,
                        isFocused = true,
                        isClickable = true,
                        actionLog = actions
                    )
                )
            )
        )
    )

    private val ffBlockedUrl =
        "http://127.0.0.1:5545/blocked?entity=filter_guard&reason=filter_unsupported&site=m.youtube.com"

    @Test
    fun fx1r2_firefox160_nonClickableUrlBox_usesTapGesture_thenSetsTextAndEnters() {
        val actions = mutableListOf<String>()
        var editMode = false
        val env = FakeNavEnvironment { if (editMode) ff160EditTree(actions) else ff160DisplayTree(actions) }
        env.onTap = { _, _ -> editMode = true; true }
        var result: Boolean? = null
        BrowserAddressNavigator().navigate("org.mozilla.firefox", ffBlockedUrl, 35, env) { result = it }
        env.drainAll()

        assertEquals(true, result)
        assertEquals(listOf(361 to 220), env.taps)
        assertTrue("setText esperado: $actions", actions.any { it == "setText:ADDRESSBAR_SEARCH_BOX:$ffBlockedUrl" })
        assertTrue("imeEnter esperado: $actions", actions.any { it == "imeEnter:ADDRESSBAR_SEARCH_BOX" })
        assertFalse(
            "nunca clicar em outros itens da barra/página: $actions",
            actions.any { it.contains("site.info") || it.contains("TABS_COUNTER") || it.contains("WebView") }
        )
        assertTrue(env.logs.toString(), env.logs.any { it.contains("step=tap_display ok=true") })
    }

    @Test
    fun fx1r2_tapUnavailable_failsCleanlyAndLogs() {
        val actions = mutableListOf<String>()
        val env = FakeNavEnvironment { ff160DisplayTree(actions) }
        env.onTap = { _, _ -> false } // sem permissão de gesto ou aviso do Chronos por cima
        var result: Boolean? = null
        BrowserAddressNavigator().navigate("org.mozilla.firefox", ffBlockedUrl, 35, env) { result = it }
        env.drainAll()
        assertEquals(false, result)
        assertTrue(env.logs.toString(), env.logs.any { it.contains("step=tap_display ok=false") })
    }

    @Test
    fun fx1r2_tapWorksButEditModeNeverAppears_givesUpAfterAtMostTwoTaps() {
        val actions = mutableListOf<String>()
        val env = FakeNavEnvironment { ff160DisplayTree(actions) }
        env.onTap = { _, _ -> true }
        var result: Boolean? = null
        BrowserAddressNavigator().navigate("org.mozilla.firefox", ffBlockedUrl, 35, env) { result = it }
        env.drainAll(200)
        assertEquals(false, result)
        assertTrue("no máx. 2 toques: ${env.taps}", env.taps.size in 1..2)
    }

    @Test
    fun fx1r2_nodeWithoutBounds_noTap() {
        val actions = mutableListOf<String>()
        val tree = FakeNavNode(
            className = "android.widget.FrameLayout",
            initialChildren = listOf(
                FakeNavNode(viewIdResourceName = "ADDRESSBAR_URL_BOX", isClickable = false, actionLog = actions)
            )
        )
        val env = FakeNavEnvironment { tree }
        env.onTap = { _, _ -> true }
        var result: Boolean? = null
        BrowserAddressNavigator().navigate("org.mozilla.firefox", ffBlockedUrl, 35, env) { result = it }
        env.drainAll()
        assertEquals(false, result)
        assertTrue(env.taps.isEmpty())
    }

    @Test
    fun fx1r2_clickableBar_neverUsesTapGesture() {
        val actions = mutableListOf<String>()
        var editMode = false
        val env = FakeNavEnvironment {
            if (editMode) ff160EditTree(actions) else FakeNavNode(
                className = "android.widget.FrameLayout",
                initialChildren = listOf(
                    FakeNavNode(
                        viewIdResourceName = "ADDRESSBAR_URL_BOX",
                        isClickable = true,
                        actionLog = actions,
                        center = 361 to 220,
                        onClick = { editMode = true; true }
                    )
                )
            )
        }
        env.onTap = { _, _ -> true }
        var result: Boolean? = null
        BrowserAddressNavigator().navigate("org.mozilla.firefox", ffBlockedUrl, 35, env) { result = it }
        env.drainAll()
        assertEquals(true, result)
        assertTrue("sem gesto quando o clique funciona: ${env.taps}", env.taps.isEmpty())
    }
}
