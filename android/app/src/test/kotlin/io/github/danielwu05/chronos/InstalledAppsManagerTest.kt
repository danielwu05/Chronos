package io.github.danielwu05.chronos

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class InstalledAppsManagerTest {

    private class FakeInstalledAppsGateway(
        val apps: List<AppEntry> = listOf(
            AppEntry("com.google.android.youtube", "YouTube"),
            AppEntry("com.android.chrome", "Chrome"),
            AppEntry("org.mozilla.firefox", "Firefox")
        ),
        val icons: Map<String, ByteArray> = mapOf(
            "com.google.android.youtube" to byteArrayOf(1, 2, 3),
            "com.android.chrome" to byteArrayOf(4, 5, 6),
            "org.mozilla.firefox" to byteArrayOf(7, 8, 9)
        )
    ) : InstalledAppsGateway {
        var queryCalls = 0
        val loadIconCalls = mutableListOf<String>()

        override fun queryLauncherApps(): List<AppEntry> {
            queryCalls++
            return apps
        }

        override fun loadIconBytes(packageName: String, sizePx: Int): ByteArray? {
            loadIconCalls.add(packageName)
            return icons[packageName]
        }
    }

    @Test
    fun getInstalledAppsWithoutIconsDoesNotCallLoadIconBytes() {
        val gateway = FakeInstalledAppsGateway()
        val manager = InstalledAppsManager(gateway)

        val result = manager.getInstalledApps(includeIcons = false)

        assertEquals(1, gateway.queryCalls)
        assertEquals(0, gateway.loadIconCalls.size)
        assertEquals(3, result.size)

        // Sorted by name: Chrome, Firefox, YouTube
        assertEquals("Chrome", result[0]["name"])
        assertEquals("com.android.chrome", result[0]["packageName"])
        assertNull(result[0]["icon"])

        assertEquals("Firefox", result[1]["name"])
        assertEquals("org.mozilla.firefox", result[1]["packageName"])
        assertNull(result[1]["icon"])

        assertEquals("YouTube", result[2]["name"])
        assertEquals("com.google.android.youtube", result[2]["packageName"])
        assertNull(result[2]["icon"])
    }

    @Test
    fun getInstalledAppsWithIconsLoadsAndCachesIcons() {
        val gateway = FakeInstalledAppsGateway()
        val manager = InstalledAppsManager(gateway)

        val result = manager.getInstalledApps(includeIcons = true)

        assertEquals(1, gateway.queryCalls)
        assertEquals(3, gateway.loadIconCalls.size)
        assertEquals(3, result.size)

        assertNotNull(result[0]["icon"])
        assertArrayEquals(byteArrayOf(4, 5, 6), result[0]["icon"] as ByteArray)

        assertNotNull(result[1]["icon"])
        assertArrayEquals(byteArrayOf(7, 8, 9), result[1]["icon"] as ByteArray)

        assertNotNull(result[2]["icon"])
        assertArrayEquals(byteArrayOf(1, 2, 3), result[2]["icon"] as ByteArray)

        // Subsequent call with includeIcons = false now uses cache without calling loadIconBytes again
        val cachedResult = manager.getInstalledApps(includeIcons = false)
        assertEquals(3, gateway.loadIconCalls.size) // No extra load calls
        assertNotNull(cachedResult[0]["icon"])
    }

    @Test
    fun getAppIconLoadsOnDemandAndCachesResult() {
        val gateway = FakeInstalledAppsGateway()
        val manager = InstalledAppsManager(gateway)

        val icon1 = manager.getAppIcon("com.android.chrome")
        assertNotNull(icon1)
        assertArrayEquals(byteArrayOf(4, 5, 6), icon1)
        assertEquals(1, gateway.loadIconCalls.size)

        // Second call should come from cache
        val icon2 = manager.getAppIcon("com.android.chrome")
        assertNotNull(icon2)
        assertArrayEquals(byteArrayOf(4, 5, 6), icon2)
        assertEquals(1, gateway.loadIconCalls.size)
    }

    @Test
    fun getAppIconReturnsNullForUnknownPackage() {
        val gateway = FakeInstalledAppsGateway()
        val manager = InstalledAppsManager(gateway)

        val icon = manager.getAppIcon("com.unknown.app")
        assertNull(icon)
        assertEquals(1, gateway.loadIconCalls.size)
    }

    @Test
    fun clearCacheRemovesCachedIcons() {
        val gateway = FakeInstalledAppsGateway()
        val manager = InstalledAppsManager(gateway)

        manager.cacheIcon("com.test", byteArrayOf(99))
        val cached = manager.getAppIcon("com.test")
        assertNotNull(cached)
        assertArrayEquals(byteArrayOf(99), cached)
        assertEquals(0, gateway.loadIconCalls.size)

        manager.clearCache()
        val afterClear = manager.getAppIcon("com.test")
        assertNull(afterClear)
        assertEquals(1, gateway.loadIconCalls.size)
    }

    @Test
    fun sortingIsCaseInsensitive() {
        val gateway = FakeInstalledAppsGateway(
            apps = listOf(
                AppEntry("com.z", "zebra"),
                AppEntry("com.a", "Apple"),
                AppEntry("com.b", "banana")
            )
        )
        val manager = InstalledAppsManager(gateway)

        val list = manager.getInstalledApps(includeIcons = false)
        assertEquals("Apple", list[0]["name"])
        assertEquals("banana", list[1]["name"])
        assertEquals("zebra", list[2]["name"])
    }

    @Test
    fun prefetchIconsPopulatesCacheWithoutRequerying() {
        val gateway = FakeInstalledAppsGateway()
        val manager = InstalledAppsManager(gateway)

        assertEquals(0, gateway.loadIconCalls.size)
        manager.prefetchIcons(listOf("com.android.chrome", "org.mozilla.firefox"))
        assertEquals(2, gateway.loadIconCalls.size)

        // Subsequent getAppIcon uses cached value
        val cachedChrome = manager.getAppIcon("com.android.chrome")
        assertNotNull(cachedChrome)
        assertArrayEquals(byteArrayOf(4, 5, 6), cachedChrome)
        assertEquals(2, gateway.loadIconCalls.size)
    }

    @Test
    fun selfBlockOmitsChronosPackagesAndKeepsLookalikes() {
        val gateway = FakeInstalledAppsGateway(
            apps = listOf(
                AppEntry("io.github.danielwu05.chronos", "Chronos"),
                AppEntry("io.github.danielwu05.chronos.dev", "Chronos Dev"),
                AppEntry("com.example.chronos_app", "Chronos"),
                AppEntry("com.example.chronos_app.dev", "Chronos"),
                AppEntry("com.example.chronostimer", "Chronos Timer"),
                AppEntry("org.mozilla.firefox", "Firefox")
            )
        )
        val manager = InstalledAppsManager(gateway)
        val pkgs = manager.getInstalledApps(includeIcons = false).map { it["packageName"] as String }

        assertFalse(pkgs.contains("io.github.danielwu05.chronos"))
        assertFalse(pkgs.contains("io.github.danielwu05.chronos.dev"))
        assertFalse(pkgs.contains("com.example.chronos_app"))
        assertFalse(pkgs.contains("com.example.chronos_app.dev"))
        assertTrue(pkgs.contains("com.example.chronostimer"))
        assertTrue(pkgs.contains("org.mozilla.firefox"))
        assertTrue(ChronosSelfGuard.isChronosLocalHost("127.0.0.1:5545"))
        assertTrue(ChronosSelfGuard.isChronosLocalHost("localhost"))
        assertFalse(ChronosSelfGuard.isChronosLocalHost("example.com"))
    }
}
