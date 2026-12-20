package io.github.danielwu05.chronos

import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.drawable.Drawable
import android.os.Build
import android.os.SystemClock
import android.util.Log
import java.io.ByteArrayOutputStream
import java.util.concurrent.ConcurrentHashMap

internal object ChronosSelfGuard {
    private val OWN_PACKAGES = setOf(
        "io.github.danielwu05.chronos",
        "io.github.danielwu05.chronos.dev",
        "com.example.chronos_app",
        "com.example.chronos_app.dev"
    )

    fun isOwnPackage(pkg: String?, contextPkg: String? = null): Boolean {
        val clean = pkg?.trim()?.lowercase() ?: return false
        if (clean.isEmpty()) return false
        if (clean in OWN_PACKAGES) return true
        val ctx = contextPkg?.trim()?.lowercase()
        return !ctx.isNullOrEmpty() && clean == ctx
    }

    fun isChronosLocalHost(hostOrUrl: String?): Boolean {
        val clean = hostOrUrl?.trim()?.lowercase() ?: return false
        if (clean.isEmpty()) return false
        if (clean == "127.0.0.1" || clean == "localhost" || clean == "::1") return true
        return clean.startsWith("127.0.0.1:") || clean.startsWith("localhost:")
    }
}

data class AppEntry(
    val packageName: String,
    val label: String
)

interface InstalledAppsGateway {
    fun queryLauncherApps(): List<AppEntry>
    fun loadIconBytes(packageName: String, sizePx: Int): ByteArray?
}

class AndroidInstalledAppsGateway(
    private val context: Context
) : InstalledAppsGateway {

    override fun queryLauncherApps(): List<AppEntry> {
        val pm = context.packageManager
        val mainIntent = Intent(Intent.ACTION_MAIN, null).apply {
            addCategory(Intent.CATEGORY_LAUNCHER)
        }
        val resolved = try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                pm.queryIntentActivities(mainIntent, PackageManager.ResolveInfoFlags.of(0))
            } else {
                @Suppress("DEPRECATION")
                pm.queryIntentActivities(mainIntent, 0)
            }
        } catch (t: Throwable) {
            Log.e("ChronosApps", "queryLauncherApps failed", t)
            return emptyList()
        }

        val selfPkg = context.packageName
        val seen = mutableSetOf<String>()
        val result = mutableListOf<AppEntry>()
        for (info in resolved) {
            val pkg = info.activityInfo?.packageName?.trim() ?: continue
            if (pkg.isEmpty() || ChronosSelfGuard.isOwnPackage(pkg, selfPkg) || !seen.add(pkg)) {
                continue
            }
            val label = try {
                info.loadLabel(pm).toString().trim().takeIf { it.isNotEmpty() } ?: pkg
            } catch (t: Throwable) {
                Log.w("ChronosApps", "loadLabel failed for $pkg", t)
                pkg
            }
            result.add(AppEntry(packageName = pkg, label = label))
        }
        return result
    }

    override fun loadIconBytes(packageName: String, sizePx: Int): ByteArray? {
        val pm = context.packageManager
        return try {
            val appInfo = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                pm.getApplicationInfo(packageName, PackageManager.ApplicationInfoFlags.of(0))
            } else {
                @Suppress("DEPRECATION")
                pm.getApplicationInfo(packageName, 0)
            }
            val drawable = appInfo.loadIcon(pm)
            renderDrawableToSmallPng(drawable, sizePx)
        } catch (t: Throwable) {
            Log.w("ChronosApps", "loadIconBytes failed for $packageName", t)
            null
        }
    }

    companion object {
        fun renderDrawableToSmallPng(drawable: Drawable?, sizePx: Int): ByteArray {
            if (drawable == null || sizePx <= 0) return ByteArray(0)
            val bitmap = Bitmap.createBitmap(sizePx, sizePx, Bitmap.Config.ARGB_8888)
            return try {
                val canvas = Canvas(bitmap)
                drawable.setBounds(0, 0, sizePx, sizePx)
                drawable.draw(canvas)
                val stream = ByteArrayOutputStream()
                bitmap.compress(Bitmap.CompressFormat.PNG, 100, stream)
                stream.toByteArray()
            } catch (t: Throwable) {
                Log.w("ChronosApps", "renderDrawableToSmallPng failed", t)
                ByteArray(0)
            } finally {
                bitmap.recycle()
            }
        }
    }
}

class InstalledAppsManager(
    private val gateway: InstalledAppsGateway,
    private val iconCache: MutableMap<String, ByteArray> = ConcurrentHashMap()
) {
    companion object {
        const val DEFAULT_ICON_PX = 48
    }

    fun getInstalledApps(includeIcons: Boolean = false): List<Map<String, Any>> {
        val startTime = System.currentTimeMillis()
        Log.i("ChronosApps", "InstalledAppsManager.getInstalledApps: start (includeIcons=$includeIcons)")

        val entries = gateway.queryLauncherApps()
        val result = ArrayList<Map<String, Any>>(entries.size)
        var iconsLoadedCount = 0

        for (entry in entries) {
            val pkg = entry.packageName
            if (ChronosSelfGuard.isOwnPackage(pkg)) {
                continue
            }
            val label = entry.label
            val iconBytes = if (includeIcons) {
                val icon = getAppIcon(pkg)
                if (icon != null && icon.isNotEmpty()) iconsLoadedCount++
                icon
            } else {
                iconCache[pkg]
            }

            val map = HashMap<String, Any>(3)
            map["name"] = label
            map["packageName"] = pkg
            if (iconBytes != null && iconBytes.isNotEmpty()) {
                map["icon"] = iconBytes
            }
            result.add(map)
        }

        result.sortWith(
            compareBy(
                { (it["name"] as String).lowercase() },
                { (it["packageName"] as String).lowercase() }
            )
        )

        val totalDuration = System.currentTimeMillis() - startTime
        Log.i("ChronosApps", "InstalledAppsManager.getInstalledApps: finished in ${totalDuration}ms, count=${result.size}, iconsLoaded=$iconsLoadedCount")
        return result
    }

    fun getAppIcon(packageName: String, sizePx: Int = DEFAULT_ICON_PX): ByteArray? {
        val cached = iconCache[packageName]
        if (cached != null) {
            return cached
        }
        val bytes = gateway.loadIconBytes(packageName, sizePx)
        if (bytes != null && bytes.isNotEmpty()) {
            iconCache[packageName] = bytes
        }
        return bytes
    }

    fun prefetchIcons(packages: List<String>, sizePx: Int = DEFAULT_ICON_PX) {
        for (pkg in packages) {
            if (!iconCache.containsKey(pkg)) {
                val bytes = gateway.loadIconBytes(pkg, sizePx)
                if (bytes != null && bytes.isNotEmpty()) {
                    iconCache[pkg] = bytes
                }
            }
        }
    }

    fun cacheIcon(packageName: String, iconBytes: ByteArray) {
        if (packageName.isNotEmpty() && iconBytes.isNotEmpty()) {
            iconCache[packageName] = iconBytes
        }
    }

    fun clearCache() {
        iconCache.clear()
    }
}
