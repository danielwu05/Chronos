package io.github.danielwu05.chronos

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class FilterGuardPolicyTest {

    @Test
    fun packageToServiceTableMapsAllSupportedNativeAppsAndExcludesMusicKidsAndBrowsers() {
        assertEquals("youtube", FilterGuardPolicy.serviceForPackage("com.google.android.youtube"))
        assertEquals("youtube", FilterGuardPolicy.serviceForPackage("COM.GOOGLE.ANDROID.YOUTUBE"))
        assertEquals("instagram", FilterGuardPolicy.serviceForPackage("com.instagram.android"))
        assertEquals("tiktok", FilterGuardPolicy.serviceForPackage("com.zhiliaoapp.musically"))
        assertEquals("tiktok", FilterGuardPolicy.serviceForPackage("com.ss.android.ugc.trill"))
        assertEquals("linkedin", FilterGuardPolicy.serviceForPackage("com.linkedin.android"))
        assertEquals("x", FilterGuardPolicy.serviceForPackage("com.twitter.android"))
        assertEquals("reddit", FilterGuardPolicy.serviceForPackage("com.reddit.frontpage"))

        // Explicit exclusion: YouTube Music & Kids do not enter the filter guard
        assertNull(FilterGuardPolicy.serviceForPackage("com.google.android.apps.youtube.music"))
        assertNull(FilterGuardPolicy.serviceForPackage("com.google.android.apps.youtube.kids"))

        // Browsers and unrelated packages do not map to a native service app
        assertNull(FilterGuardPolicy.serviceForPackage("com.android.chrome"))
        assertNull(FilterGuardPolicy.serviceForPackage("org.mozilla.firefox"))
        assertNull(FilterGuardPolicy.serviceForPackage("com.whatsapp"))
        assertNull(FilterGuardPolicy.serviceForPackage(null))
        assertNull(FilterGuardPolicy.serviceForPackage("   "))
    }

    @Test
    fun foregroundNativePackageTriggersBlockMatchOnlyWhenServiceFilterIsActive() {
        val activeOnlyYoutube = setOf("youtube")

        val ytMatch = FilterGuardPolicy.evaluateForegroundPackage(
            packageName = "com.google.android.youtube",
            activeGuardedServices = activeOnlyYoutube
        )
        assertNotNull(ytMatch)
        assertEquals("youtube", ytMatch!!.serviceId)
        assertEquals("YouTube", ytMatch.displayName)
        assertEquals("com.google.android.youtube", ytMatch.packageName)

        // Instagram filter is OFF -> Instagram app is allowed
        assertNull(
            FilterGuardPolicy.evaluateForegroundPackage(
                packageName = "com.instagram.android",
                activeGuardedServices = activeOnlyYoutube
            )
        )

        // Multiple services active -> both TikTok package names block with serviceId "tiktok"
        val multi = setOf("youtube", "tiktok", "x")
        val tt1 = FilterGuardPolicy.evaluateForegroundPackage("com.zhiliaoapp.musically", multi)
        val tt2 = FilterGuardPolicy.evaluateForegroundPackage("com.ss.android.ugc.trill", multi)
        assertEquals("tiktok", tt1?.serviceId)
        assertEquals("tiktok", tt2?.serviceId)

        val xMatch = FilterGuardPolicy.evaluateForegroundPackage("com.twitter.android", multi)
        assertEquals("x", xMatch?.serviceId)

        // Turning off all guarded services releases the native app
        assertNull(
            FilterGuardPolicy.evaluateForegroundPackage(
                packageName = "com.google.android.youtube",
                activeGuardedServices = emptySet()
            )
        )
    }

    @Test
    fun browserGuardBlocksGuardedHostsWithoutUiAndExcludesSimilarMusicKidsAndUnfiltered() {
        val activeOnlyYoutube = setOf("youtube")

        // Chrome + m.youtube.com with YouTube filter active -> blocks
        val chromeMatch = FilterGuardPolicy.evaluateBrowserSite(
            packageName = "com.android.chrome",
            siteHostOrUrl = "m.youtube.com",
            activeGuardedServices = activeOnlyYoutube,
            connectedExtensionBrowsers = emptySet()
        )
        assertNotNull(chromeMatch)
        assertEquals("youtube", chromeMatch!!.serviceId)
        assertEquals("YouTube", chromeMatch.displayName)
        assertEquals("com.android.chrome", chromeMatch.packageName)
        assertEquals("m.youtube.com", chromeMatch.host)

        // Full URL + youtu.be shortener also match
        val shortMatch = FilterGuardPolicy.evaluateBrowserSite(
            packageName = "com.android.chrome",
            siteHostOrUrl = "https://youtu.be/dQw4w9WgXcQ",
            activeGuardedServices = activeOnlyYoutube
        )
        assertNotNull(shortMatch)
        assertEquals("youtube", shortMatch!!.serviceId)
        assertEquals("youtu.be", shortMatch.host)

        // Lookalike hosts must NEVER match
        assertNull(
            FilterGuardPolicy.evaluateBrowserSite(
                packageName = "com.android.chrome",
                siteHostOrUrl = "notyoutube.com",
                activeGuardedServices = activeOnlyYoutube
            )
        )
        assertNull(
            FilterGuardPolicy.evaluateBrowserSite(
                packageName = "com.android.chrome",
                siteHostOrUrl = "youtube.com.evil.com",
                activeGuardedServices = activeOnlyYoutube
            )
        )

        // YouTube Music & YouTube Kids stay excluded
        assertNull(
            FilterGuardPolicy.evaluateBrowserSite(
                packageName = "com.android.chrome",
                siteHostOrUrl = "music.youtube.com",
                activeGuardedServices = activeOnlyYoutube
            )
        )
        assertNull(
            FilterGuardPolicy.evaluateBrowserSite(
                packageName = "com.android.chrome",
                siteHostOrUrl = "kids.youtube.com",
                activeGuardedServices = activeOnlyYoutube
            )
        )
        assertNull(
            FilterGuardPolicy.evaluateBrowserSite(
                packageName = "com.android.chrome",
                siteHostOrUrl = "www.youtubekids.com",
                activeGuardedServices = activeOnlyYoutube
            )
        )

        // Service without filter enabled -> allowed
        assertNull(
            FilterGuardPolicy.evaluateBrowserSite(
                packageName = "com.android.chrome",
                siteHostOrUrl = "www.instagram.com",
                activeGuardedServices = activeOnlyYoutube
            )
        )

        // Non-browser package -> not evaluated as browser
        assertNull(
            FilterGuardPolicy.evaluateBrowserSite(
                packageName = "com.whatsapp",
                siteHostOrUrl = "m.youtube.com",
                activeGuardedServices = activeOnlyYoutube
            )
        )

        // Empty active services set -> never blocks
        assertNull(
            FilterGuardPolicy.evaluateBrowserSite(
                packageName = "com.android.chrome",
                siteHostOrUrl = "m.youtube.com",
                activeGuardedServices = emptySet()
            )
        )
    }

    @Test
    fun browserGuardAllowsFirefoxWithConnectedExtensionAndAlwaysBlocksChrome() {
        val activeOnlyYoutube = setOf("youtube")

        // Firefox without connected extension -> blocked
        val firefoxNoExt = FilterGuardPolicy.evaluateBrowserSite(
            packageName = "org.mozilla.firefox",
            siteHostOrUrl = "m.youtube.com",
            activeGuardedServices = activeOnlyYoutube,
            connectedExtensionBrowsers = emptySet()
        )
        assertNotNull(firefoxNoExt)
        assertEquals("youtube", firefoxNoExt!!.serviceId)

        // Firefox / Fenix with synced connected extension -> allowed
        assertNull(
            FilterGuardPolicy.evaluateBrowserSite(
                packageName = "org.mozilla.firefox",
                siteHostOrUrl = "m.youtube.com",
                activeGuardedServices = activeOnlyYoutube,
                connectedExtensionBrowsers = setOf("firefox")
            )
        )
        assertNull(
            FilterGuardPolicy.evaluateBrowserSite(
                packageName = "org.mozilla.fenix",
                siteHostOrUrl = "https://www.youtube.com/shorts/abc",
                activeGuardedServices = activeOnlyYoutube,
                connectedExtensionBrowsers = setOf("FIREFOX")
            )
        )

        // Chrome ALWAYS blocks, even if extension set contains firefox or chrome
        val chromeEvenWithConnected = FilterGuardPolicy.evaluateBrowserSite(
            packageName = "com.android.chrome",
            siteHostOrUrl = "m.youtube.com",
            activeGuardedServices = activeOnlyYoutube,
            connectedExtensionBrowsers = setOf("firefox", "chrome")
        )
        assertNotNull(chromeEvenWithConnected)
        assertEquals("youtube", chromeEvenWithConnected!!.serviceId)

        // Blocked URL points to local /blocked with filter_unsupported reason
        val url = FilterGuardPolicy.blockedUrlForGuard("youtube", "m.youtube.com", apiPort = 5545)
        assertEquals(
            "http://127.0.0.1:5545/blocked?entity=filter_guard&service=youtube&site=m.youtube.com&name=YouTube&reason=filter_unsupported&url=https%3A%2F%2Fm.youtube.com&via=nav",
            url
        )
    }
}
