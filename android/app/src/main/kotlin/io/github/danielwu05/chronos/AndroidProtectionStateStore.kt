package io.github.danielwu05.chronos

import android.content.Context
import android.content.pm.ApplicationInfo
import org.json.JSONArray
import org.json.JSONObject
import java.security.SecureRandom
import java.util.Locale

object AndroidProtectionStateStore {
    private const val PREFS_NAME = "chronos_platform_prefs"
    private const val KEY_LOCAL_API_TOKEN = "local_api_token"
    private const val KEY_ANTI_CHEAT_ACTIVE = "anti_cheat_active"
    private const val KEY_BLOCK_TITLE = "anti_cheat_block_title"
    private const val KEY_BLOCK_REASON = "anti_cheat_block_reason"
    private const val KEY_BLOCK_BADGE = "anti_cheat_block_badge"
    private const val KEY_BLOCK_BUTTON = "anti_cheat_block_button"
    private const val KEY_A11Y_NOTIF_TITLE = "a11y_disabled_notif_title"
    private const val KEY_A11Y_NOTIF_BODY = "a11y_disabled_notif_body"
    private const val KEY_A11Y_TAMPER_PENDING = "a11y_return_penalty_pending"
    private const val KEY_A11Y_DISABLE_LOGGED = "a11y_disable_logged"
    private const val KEY_PENDING_TAMPER_EVENTS = "pending_tamper_events"
    private const val KEY_PENDING_TIME_CHANGED = "pending_time_changed"
    private const val KEY_PARENTAL_MODE_ACTIVE = "parental_mode_active"
    private const val KEY_FG_NOTIF_TITLE = "foreground_notif_title"
    private const val KEY_FG_NOTIF_BODY = "foreground_notif_body"
    private const val KEY_FG_NOTIF_CHANNEL_DESC = "foreground_notif_channel_desc"
    private const val KEY_PILL_ENABLED = "desktop_pill_enabled"
    private const val KEY_PILL_HIDE_WHEN_APP_OPEN = "desktop_pill_hide_when_app_open"
    private const val KEY_PILL_ALPHA = "android_pill_alpha"
    private const val KEY_PILL_SCALE = "android_pill_scale"
    private const val KEY_PILL_HIDE_TO_EYE = "android_pill_hide_to_eye"
    private const val KEY_PILL_UI_STYLE = "android_pill_ui_style"
    private const val KEY_PILL_THEME_MODE = "android_pill_theme_mode"
    private const val KEY_PILL_POS_X = "android_pill_pos_x"
    private const val KEY_PILL_POS_Y = "android_pill_pos_y"
    private const val KEY_FILTER_GUARD_SERVICES = "filter_guard_active_services"
    private const val KEY_FILTER_GUARD_CONNECTED_BROWSERS = "filter_guard_connected_browsers"
    private const val KEY_FILTER_GUARD_API_PORT = "filter_guard_api_port"
    private const val KEY_FILTER_GUARD_BADGE = "filter_guard_badge"
    private const val KEY_FILTER_GUARD_OPEN_BTN = "filter_guard_open_btn"
    private const val KEY_FILTER_GUARD_DISMISS_BTN = "filter_guard_dismiss_btn"
    private const val KEY_FILTER_GUARD_REASON_TMPL = "filter_guard_reason_tmpl"
    private const val KEY_FILTER_GUARD_ALLOWED_PACKAGES = "filter_guard_allowed_packages"
    private const val KEY_UNSUPPORTED_BROWSER_REASON = "filter_guard_unsupported_browser_reason"
    private const val MAX_QUEUED_EVENTS = 100

    private val lock = Any()

    private fun prefs(context: Context) =
        context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    fun getOrCreateLocalApiToken(context: Context): String {
        synchronized(lock) {
            val sp = prefs(context)
            val existing = sp.getString(KEY_LOCAL_API_TOKEN, null)?.trim()
            if (!existing.isNullOrEmpty()) {
                return existing
            }
            val bytes = ByteArray(32)
            SecureRandom().nextBytes(bytes)
            val token = bytes.joinToString("") { "%02x".format(it) }
            sp.edit().putString(KEY_LOCAL_API_TOKEN, token).apply()
            return token
        }
    }

    fun getLocalApiToken(context: Context): String? {
        return prefs(context).getString(KEY_LOCAL_API_TOKEN, null)?.trim()?.takeIf { it.isNotEmpty() }
    }

    fun isAntiCheatActive(context: Context): Boolean {
        return prefs(context).getBoolean(KEY_ANTI_CHEAT_ACTIVE, false)
    }

    fun isParentalModeActive(context: Context): Boolean {
        return prefs(context).getBoolean(KEY_PARENTAL_MODE_ACTIVE, false)
    }

    fun setParentalModeActive(context: Context, active: Boolean) {
        prefs(context).edit().putBoolean(KEY_PARENTAL_MODE_ACTIVE, active).apply()
    }

    fun setProtectionState(
        context: Context,
        antiCheatActive: Boolean,
        blockTitle: String?,
        blockReason: String?,
        blockBadge: String?,
        blockButton: String?,
        a11yNotifTitle: String?,
        a11yNotifBody: String?
    ) {
        prefs(context).edit().apply {
            putBoolean(KEY_ANTI_CHEAT_ACTIVE, antiCheatActive)
            if (!blockTitle.isNullOrBlank()) putString(KEY_BLOCK_TITLE, blockTitle)
            if (!blockReason.isNullOrBlank()) putString(KEY_BLOCK_REASON, blockReason)
            if (!blockBadge.isNullOrBlank()) putString(KEY_BLOCK_BADGE, blockBadge)
            if (!blockButton.isNullOrBlank()) putString(KEY_BLOCK_BUTTON, blockButton)
            if (!a11yNotifTitle.isNullOrBlank()) putString(KEY_A11Y_NOTIF_TITLE, a11yNotifTitle)
            if (!a11yNotifBody.isNullOrBlank()) putString(KEY_A11Y_NOTIF_BODY, a11yNotifBody)
            if (!antiCheatActive) {
                putBoolean(KEY_A11Y_DISABLE_LOGGED, false)
            }
        }.apply()
    }

    fun getBlockTitle(context: Context): String =
        prefs(context).getString(KEY_BLOCK_TITLE, null)?.takeIf { it.isNotBlank() }
            ?: "Chronos Anti-Burla"

    fun getBlockReason(context: Context): String =
        prefs(context).getString(KEY_BLOCK_REASON, null)?.takeIf { it.isNotBlank() }
            ?: "Configuração protegida bloqueada enquanto o Anti-Burla estiver ativo."

    fun getBlockBadge(context: Context): String =
        prefs(context).getString(KEY_BLOCK_BADGE, null)?.takeIf { it.isNotBlank() }
            ?: "CHRONOS • ANTI-BURLA"

    fun getBlockButton(context: Context): String =
        prefs(context).getString(KEY_BLOCK_BUTTON, null)?.takeIf { it.isNotBlank() }
            ?: "Voltar para o início"

    fun getA11yDisabledNotifTitle(context: Context): String =
        prefs(context).getString(KEY_A11Y_NOTIF_TITLE, null)?.takeIf { it.isNotBlank() }
            ?: "Acessibilidade do Chronos desligada"

    fun getA11yDisabledNotifBody(context: Context): String =
        prefs(context).getString(KEY_A11Y_NOTIF_BODY, null)?.takeIf { it.isNotBlank() }
            ?: "O Anti-Burla está ativo. Toque para reativar a Acessibilidade do Chronos."

    fun setForegroundNotificationTexts(
        context: Context,
        title: String?,
        body: String?,
        channelDescription: String?
    ) {
        prefs(context).edit().apply {
            if (!title.isNullOrBlank()) putString(KEY_FG_NOTIF_TITLE, title)
            if (!body.isNullOrBlank()) putString(KEY_FG_NOTIF_BODY, body)
            if (!channelDescription.isNullOrBlank()) putString(KEY_FG_NOTIF_CHANNEL_DESC, channelDescription)
        }.apply()
    }

    private fun defaultLocaleTag(): String {
        val loc = Locale.getDefault()
        return "${loc.language}-${loc.script}-${loc.country}".lowercase()
    }

    fun getForegroundNotifTitle(context: Context): String {
        prefs(context).getString(KEY_FG_NOTIF_TITLE, null)?.takeIf { it.isNotBlank() }?.let { return it }
        val tag = defaultLocaleTag()
        return when {
            tag.startsWith("pt") -> "Chronos ativo"
            tag.startsWith("zh-hant") || tag.contains("-tw") || tag.contains("-hk") -> "Chronos 運行中"
            tag.startsWith("zh") -> "Chronos 运行中"
            else -> "Chronos active"
        }
    }

    fun getForegroundNotifBody(context: Context): String {
        prefs(context).getString(KEY_FG_NOTIF_BODY, null)?.takeIf { it.isNotBlank() }?.let { return it }
        val tag = defaultLocaleTag()
        return when {
            tag.startsWith("pt") -> "Registrando tempo de uso em segundo plano"
            tag.startsWith("zh-hant") || tag.contains("-tw") || tag.contains("-hk") -> "正在背景記錄使用時間"
            tag.startsWith("zh") -> "正在后台记录使用时间"
            else -> "Tracking screen time in the background"
        }
    }

    fun getForegroundNotifChannelDesc(context: Context): String {
        prefs(context).getString(KEY_FG_NOTIF_CHANNEL_DESC, null)?.takeIf { it.isNotBlank() }?.let { return it }
        val tag = defaultLocaleTag()
        return when {
            tag.startsWith("pt") -> "Monitoramento de tempo de uso e foco do Chronos"
            tag.startsWith("zh-hant") || tag.contains("-tw") || tag.contains("-hk") -> "Chronos 使用時間與專注監控"
            tag.startsWith("zh") -> "Chronos 使用时间与专注监控"
            else -> "Chronos screen time and focus monitoring"
        }
    }

    fun isAccessibilityReturnPenaltyPending(context: Context): Boolean =
        prefs(context).getBoolean(KEY_A11Y_TAMPER_PENDING, false)

    fun setAccessibilityReturnPenaltyPending(context: Context, pending: Boolean) {
        prefs(context).edit().putBoolean(KEY_A11Y_TAMPER_PENDING, pending).apply()
    }

    fun isAccessibilityDisableLogged(context: Context): Boolean =
        prefs(context).getBoolean(KEY_A11Y_DISABLE_LOGGED, false)

    fun setAccessibilityDisableLogged(context: Context, logged: Boolean) {
        prefs(context).edit().putBoolean(KEY_A11Y_DISABLE_LOGGED, logged).apply()
    }

    fun hasPendingTimeChanged(context: Context): Boolean =
        prefs(context).getBoolean(KEY_PENDING_TIME_CHANGED, false)

    fun setPendingTimeChanged(context: Context, pending: Boolean) {
        prefs(context).edit().putBoolean(KEY_PENDING_TIME_CHANGED, pending).apply()
    }

    fun queueTamperEvent(
        context: Context,
        kind: String,
        detail: String,
        applyPenaltyIfConfigured: Boolean
    ) {
        synchronized(lock) {
            val sp = prefs(context)
            val arr = try {
                JSONArray(sp.getString(KEY_PENDING_TAMPER_EVENTS, "[]") ?: "[]")
            } catch (_: Throwable) {
                JSONArray()
            }
            val item = JSONObject().apply {
                put("kind", kind)
                put("detail", detail)
                put("applyPenaltyIfConfigured", applyPenaltyIfConfigured)
                put("atUtc", System.currentTimeMillis() / 1000L)
            }
            arr.put(item)
            val trimmed = if (arr.length() > MAX_QUEUED_EVENTS) {
                JSONArray().apply {
                    for (i in (arr.length() - MAX_QUEUED_EVENTS) until arr.length()) {
                        put(arr.get(i))
                    }
                }
            } else {
                arr
            }
            sp.edit().putString(KEY_PENDING_TAMPER_EVENTS, trimmed.toString()).apply()
        }
    }

    fun consumePendingTamperEvents(context: Context): List<Map<String, Any>> {
        synchronized(lock) {
            val sp = prefs(context)
            val raw = sp.getString(KEY_PENDING_TAMPER_EVENTS, null) ?: return emptyList()
            sp.edit().remove(KEY_PENDING_TAMPER_EVENTS).apply()
            val out = mutableListOf<Map<String, Any>>()
            try {
                val arr = JSONArray(raw)
                for (i in 0 until arr.length()) {
                    val obj = arr.optJSONObject(i) ?: continue
                    val kind = obj.optString("kind", "").trim()
                    if (kind.isEmpty()) continue
                    out.add(
                        mapOf(
                            "kind" to kind,
                            "detail" to obj.optString("detail", ""),
                            "applyPenaltyIfConfigured" to obj.optBoolean("applyPenaltyIfConfigured", true),
                            "atUtc" to obj.optLong("atUtc", 0L)
                        )
                    )
                }
            } catch (_: Throwable) {
            }
            return out
        }
    }

    fun isPillEnabled(context: Context): Boolean =
        prefs(context).getBoolean(KEY_PILL_ENABLED, true)

    fun isPillHideWhenAppOpen(context: Context): Boolean =
        prefs(context).getBoolean(KEY_PILL_HIDE_WHEN_APP_OPEN, false)

    fun setPillHideWhenAppOpen(context: Context, hide: Boolean) {
        prefs(context).edit().putBoolean(KEY_PILL_HIDE_WHEN_APP_OPEN, hide).apply()
    }

    fun getPillAlpha(context: Context): Float =
        prefs(context).getFloat(KEY_PILL_ALPHA, 0.94f).coerceIn(0.15f, 1.0f)

    fun getPillScale(context: Context): Float =
        prefs(context).getFloat(KEY_PILL_SCALE, 1.0f).coerceIn(0.70f, 1.60f)

    fun isPillHideToEye(context: Context): Boolean =
        prefs(context).getBoolean(KEY_PILL_HIDE_TO_EYE, true)

    fun getPillUiStyle(context: Context): String =
        prefs(context).getString(KEY_PILL_UI_STYLE, "") ?: ""

    fun getPillThemeMode(context: Context): String =
        prefs(context).getString(KEY_PILL_THEME_MODE, "dark") ?: "dark"

    fun savePillConfig(
        context: Context,
        enabled: Boolean,
        alpha: Float,
        scale: Float,
        hideToEye: Boolean,
        hideWhenAppOpen: Boolean?,
        uiStyle: String,
        themeMode: String
    ) {
        prefs(context).edit().apply {
            putBoolean(KEY_PILL_ENABLED, enabled)
            putFloat(KEY_PILL_ALPHA, alpha.coerceIn(0.15f, 1.0f))
            putFloat(KEY_PILL_SCALE, scale.coerceIn(0.70f, 1.60f))
            putBoolean(KEY_PILL_HIDE_TO_EYE, hideToEye)
            if (hideWhenAppOpen != null) {
                putBoolean(KEY_PILL_HIDE_WHEN_APP_OPEN, hideWhenAppOpen)
            }
            putString(KEY_PILL_UI_STYLE, uiStyle)
            putString(KEY_PILL_THEME_MODE, themeMode)
        }.apply()
    }

    fun getPillPosition(context: Context): Pair<Int, Int>? {
        val sp = prefs(context)
        if (!sp.contains(KEY_PILL_POS_X) || !sp.contains(KEY_PILL_POS_Y)) {
            return null
        }
        return sp.getInt(KEY_PILL_POS_X, 0) to sp.getInt(KEY_PILL_POS_Y, 0)
    }

    fun savePillPosition(context: Context, x: Int, y: Int) {
        prefs(context).edit()
            .putInt(KEY_PILL_POS_X, x)
            .putInt(KEY_PILL_POS_Y, y)
            .apply()
    }

    fun clearPillPosition(context: Context) {
        prefs(context).edit()
            .remove(KEY_PILL_POS_X)
            .remove(KEY_PILL_POS_Y)
            .apply()
    }

    fun setFilterGuardState(
        context: Context,
        activeServices: List<String>,
        badgeText: String?,
        openButtonText: String?,
        dismissButtonText: String?,
        reasonTemplate: String?,
        connectedExtensionBrowsers: List<String>? = null,
        apiPort: Int? = null,
        allowedPackages: List<String>? = null,
        unsupportedBrowserReason: String? = null
    ) {
        val cleaned = activeServices
            .map { it.trim().lowercase() }
            .filter { it.isNotEmpty() }
            .toSet()
        val cleanedBrowsers = connectedExtensionBrowsers
            ?.map { it.trim().lowercase() }
            ?.filter { it.isNotEmpty() }
            ?.toSet()
        val cleanedAllowed = allowedPackages
            ?.map { it.trim().lowercase() }
            ?.filter { it.isNotEmpty() }
            ?.toSet()
        prefs(context).edit().apply {
            putStringSet(KEY_FILTER_GUARD_SERVICES, cleaned)
            if (cleanedBrowsers != null) {
                putStringSet(KEY_FILTER_GUARD_CONNECTED_BROWSERS, cleanedBrowsers)
            }
            if (cleanedAllowed != null) {
                putStringSet(KEY_FILTER_GUARD_ALLOWED_PACKAGES, cleanedAllowed)
            }
            if (apiPort != null && apiPort in 1..65535) {
                putInt(KEY_FILTER_GUARD_API_PORT, apiPort)
            }
            if (!badgeText.isNullOrBlank()) putString(KEY_FILTER_GUARD_BADGE, badgeText)
            if (!openButtonText.isNullOrBlank()) putString(KEY_FILTER_GUARD_OPEN_BTN, openButtonText)
            if (!dismissButtonText.isNullOrBlank()) putString(KEY_FILTER_GUARD_DISMISS_BTN, dismissButtonText)
            if (!reasonTemplate.isNullOrBlank()) putString(KEY_FILTER_GUARD_REASON_TMPL, reasonTemplate)
            if (!unsupportedBrowserReason.isNullOrBlank()) {
                putString(KEY_UNSUPPORTED_BROWSER_REASON, unsupportedBrowserReason)
            }
        }.apply()
    }

    fun getActiveFilterGuardServices(context: Context): Set<String> {
        return prefs(context).getStringSet(KEY_FILTER_GUARD_SERVICES, emptySet())
            ?.map { it.trim().lowercase() }
            ?.filter { it.isNotEmpty() }
            ?.toSet()
            ?: emptySet()
    }

    fun getConnectedExtensionBrowsers(context: Context): Set<String> {
        return prefs(context).getStringSet(KEY_FILTER_GUARD_CONNECTED_BROWSERS, emptySet())
            ?.map { it.trim().lowercase() }
            ?.filter { it.isNotEmpty() }
            ?.toSet()
            ?: emptySet()
    }

    fun getFilterGuardApiPort(context: Context): Int {
        val saved = prefs(context).getInt(KEY_FILTER_GUARD_API_PORT, 0)
        if (saved in 1..65535) return saved
        val isDebuggable = try {
            (context.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE) != 0
        } catch (_: Throwable) {
            false
        }
        return if (isDebuggable) 5545 else 4545
    }

    fun getFilterGuardBadge(context: Context): String =
        prefs(context).getString(KEY_FILTER_GUARD_BADGE, null)?.takeIf { it.isNotBlank() }
            ?: "FILTRO SEM SUPORTE"

    fun getFilterGuardOpenButton(context: Context): String =
        prefs(context).getString(KEY_FILTER_GUARD_OPEN_BTN, null)?.takeIf { it.isNotBlank() }
            ?: "Abrir no Navegador focado"

    fun getFilterGuardDismissButton(context: Context): String =
        prefs(context).getString(KEY_FILTER_GUARD_DISMISS_BTN, null)?.takeIf { it.isNotBlank() }
            ?: "Voltar para o início"

    fun formatFilterGuardReason(context: Context, serviceDisplayName: String): String {
        val tmpl = prefs(context).getString(KEY_FILTER_GUARD_REASON_TMPL, null)?.takeIf { it.isNotBlank() }
            ?: "O filtro do {service} está ligado — abra no Navegador focado."
        return tmpl.replace("{service}", serviceDisplayName)
    }

    fun getAllowedPackages(context: Context): Set<String> {
        return prefs(context).getStringSet(KEY_FILTER_GUARD_ALLOWED_PACKAGES, emptySet())
            ?.map { it.trim().lowercase() }
            ?.filter { it.isNotEmpty() }
            ?.toSet()
            ?: emptySet()
    }

    fun getUnsupportedBrowserReason(context: Context): String =
        prefs(context).getString(KEY_UNSUPPORTED_BROWSER_REASON, null)?.takeIf { it.isNotBlank() }
            ?: UnknownBrowserPolicy.DEFAULT_REASON
}
