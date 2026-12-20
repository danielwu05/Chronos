package io.github.danielwu05.chronos

import java.text.Normalizer

/**
 * Pure detector for Android system screens that must be blocked while Anti-Burla
 * (anti-cheat) is active:
 * 1. Chronos "App info"
 * 2. Chronos Accessibility service settings / disable confirmation
 * 3. Device Administrators list & deactivate screen
 * 4. Chronos Force Stop / Uninstall screens and dialogs
 * 5. VPN settings when Chronos DNS VPN is active
 */
object ProtectedScreenDetector {

    data class WindowSnapshot(
        val packageName: String,
        val className: String = "",
        val eventTexts: List<String> = emptyList(),
        val nodeTexts: List<String> = emptyList(),
        val chronosPackageName: String = "io.github.danielwu05.chronos",
        val chronosAppLabel: String = "Chronos"
    )

    data class ProtectionState(
        val antiCheatActive: Boolean,
        val chronosVpnActive: Boolean
    )

    data class ProtectedScreenMatch(
        val kind: String,
        val reasonDetail: String,
        val screenTitle: String
    )

    private val SETTINGS_PACKAGES: Set<String> = setOf(
        "com.android.settings",
        "com.miui.securitycenter",
        "com.coloros.safecenter",
        "com.oplus.safecenter",
        "com.huawei.systemmanager"
    )

    private val COMBINING_DIACRITICS = Regex("\\p{InCombiningDiacriticalMarks}+")
    private val MULTI_SPACE = Regex("\\s+")

    private val APP_INFO_CLASS_HINTS = listOf(
        "installedappdetails",
        "appinfodashboard",
        "applicationsdetails"
    )

    private val APP_INFO_TEXT_HINTS = listOf(
        "informacoes do app",
        "detalhes do app",
        "app info",
        "app details",
        "armazenamento e cache",
        "storage & cache",
        "uso de dados",
        "abrir por padrao",
        "open by default",
        "应用信息",
        "应用程序信息",
        "應用程式資訊"
    )

    private val FORCE_STOP_HINTS = listOf(
        "forcar parada",
        "forcar interrupcao",
        "forcar a interrupcao",
        "force stop",
        "强行停止",
        "强制停止",
        "強制停止"
    )

    private val UNINSTALL_HINTS = listOf(
        "desinstalar",
        "uninstall",
        "deseja desinstalar",
        "do you want to uninstall",
        "卸载",
        "解除安裝",
        "解除安装"
    )

    private val ACCESSIBILITY_CLASS_HINTS = listOf(
        "toggleaccessibilityservice",
        "accessibilityservicesettings",
        "accessibilitydetails"
    )

    private val ACCESSIBILITY_DETAIL_HINTS = listOf(
        "usar chronos",
        "use chronos",
        "usar servico",
        "use service",
        "atalho de chronos",
        "chronos shortcut",
        "desativar chronos",
        "turn off chronos",
        "parar chronos",
        "stop chronos",
        "monitora qual aplicativo",
        "controle total do dispositivo",
        "full control of your device",
        "ver e controlar a tela",
        "view and control screen",
        "停用 chronos",
        "關閉 chronos",
        "使用 chronos"
    )

    private val ACCESSIBILITY_DIALOG_ACTION_HINTS = listOf(
        "desativar",
        "turn off",
        "parar",
        "stop",
        "acessibilidade",
        "accessibility",
        "atalho",
        "shortcut",
        "停用",
        "關閉",
        "无障碍",
        "無障礙"
    )

    private val DEVICE_ADMIN_CLASS_HINTS = listOf(
        "deviceadminsettings",
        "deviceadminadd"
    )

    private val DEVICE_ADMIN_ACTION_HINTS = listOf(
        "desativar este app de administrador",
        "desativar e desinstalar",
        "deactivate this device admin",
        "deactivate & uninstall",
        "停用此设备管理",
        "停用此裝置管理"
    )

    private val DEVICE_ADMIN_TITLE_HINTS = listOf(
        "administradores do dispositivo",
        "administrador do dispositivo",
        "apps de administracao do dispositivo",
        "device admin apps",
        "device administrators",
        "device admin",
        "设备管理器",
        "设备管理应用",
        "裝置管理員",
        "裝置管理應用程式"
    )

    private val SECURITY_DASHBOARD_EXCLUSIONS = listOf(
        "agentes de confianca",
        "trust agents",
        "fixar tela",
        "screen pinning",
        "fixacao de apps",
        "app pinning"
    )

    private val VPN_TEXT_HINTS = listOf(
        "chronos dns filter",
        "redes vpn",
        "configuracoes de vpn",
        "vpn settings",
        "vpn sempre ativa",
        "always-on vpn",
        "esquecer vpn",
        "forget vpn",
        "esquecer perfil",
        "desconectar vpn",
        "disconnect vpn",
        "adicionar vpn",
        "add vpn",
        "nenhuma vpn conectada",
        "perfil de vpn",
        "vpn profile"
    )

    private val NETWORK_DASHBOARD_EXCLUSIONS = listOf(
        "wi-fi",
        "wifi",
        "modo aviao",
        "airplane mode",
        "ponto de acesso",
        "hotspot",
        "bluetooth"
    )

    fun isSettingsPackage(packageName: String?): Boolean {
        val pkg = packageName?.trim()?.lowercase() ?: return false
        if (pkg.isEmpty()) return false
        return pkg in SETTINGS_PACKAGES || pkg.endsWith(".settings")
    }

    fun isPackageInstallerPackage(packageName: String?): Boolean {
        val pkg = packageName?.trim()?.lowercase() ?: return false
        return pkg.contains("packageinstaller")
    }

    fun isCandidatePackage(packageName: String?, chronosPackageName: String = "io.github.danielwu05.chronos"): Boolean {
        val pkg = packageName?.trim()?.lowercase() ?: return false
        if (pkg.isEmpty() || pkg == chronosPackageName.lowercase()) return false
        return isSettingsPackage(pkg) || isPackageInstallerPackage(pkg)
    }

    fun normalizeText(raw: String?): String {
        if (raw.isNullOrBlank()) return ""
        val decomposed = Normalizer.normalize(raw.lowercase(), Normalizer.Form.NFD)
        val noAccents = COMBINING_DIACRITICS.replace(decomposed, "")
        return MULTI_SPACE.replace(noAccents.trim(), " ")
    }

    fun detect(snapshot: WindowSnapshot, state: ProtectionState): ProtectedScreenMatch? {
        if (!state.antiCheatActive) return null

        val pkg = snapshot.packageName.trim().lowercase()
        val chronosPkg = snapshot.chronosPackageName.trim().lowercase()
        if (pkg.isEmpty() || pkg == chronosPkg) return null

        val isSettings = isSettingsPackage(pkg)
        val isInstaller = isPackageInstallerPackage(pkg)
        if (!isSettings && !isInstaller) return null

        val cls = normalizeText(snapshot.className)
        val allTexts = (snapshot.eventTexts + snapshot.nodeTexts)
            .map { normalizeText(it) }
            .filter { it.isNotEmpty() }
        val joined = allTexts.joinToString(" | ")
        val appLabel = normalizeText(snapshot.chronosAppLabel).ifEmpty { "chronos" }
        val mentionsChronos = allTexts.any {
            it.contains(appLabel) || (chronosPkg.isNotEmpty() && it.contains(chronosPkg))
        }
        val isDialog = cls.contains("dialog")

        // 1. Uninstall via PackageInstaller
        if (isInstaller) {
            if (mentionsChronos && (cls.contains("uninstall") || containsAny(joined, UNINSTALL_HINTS))) {
                return ProtectedScreenMatch(
                    kind = "protected_screen_uninstall",
                    reasonDetail = "Tentativa de desinstalar o Chronos com Anti-Burla ativo",
                    screenTitle = "Desinstalar Chronos"
                )
            }
            return null
        }

        // 2. Device Administrators (list or deactivate screen)
        val isDeviceAdminClass = containsAny(cls, DEVICE_ADMIN_CLASS_HINTS)
        val isDeviceAdminAction = containsAny(joined, DEVICE_ADMIN_ACTION_HINTS)
        val isDeviceAdminScreen = containsAny(joined, DEVICE_ADMIN_TITLE_HINTS) &&
            !containsAny(joined, SECURITY_DASHBOARD_EXCLUSIONS)
        if (isDeviceAdminClass || isDeviceAdminAction || isDeviceAdminScreen) {
            return ProtectedScreenMatch(
                kind = "protected_screen_device_admin",
                reasonDetail = "Acesso às configurações de Administradores do dispositivo com Anti-Burla ativo",
                screenTitle = "Administradores do dispositivo"
            )
        }

        // 3. Chronos Accessibility screen / disable dialog
        if (mentionsChronos) {
            val isA11yClass = containsAny(cls, ACCESSIBILITY_CLASS_HINTS)
            val isA11yDetail = containsAny(joined, ACCESSIBILITY_DETAIL_HINTS)
            val isA11yDialog = isDialog && containsAny(joined, ACCESSIBILITY_DIALOG_ACTION_HINTS)
            if (isA11yClass || isA11yDetail || isA11yDialog) {
                return ProtectedScreenMatch(
                    kind = "protected_screen_accessibility",
                    reasonDetail = "Acesso à tela de Acessibilidade do Chronos com Anti-Burla ativo",
                    screenTitle = "Acessibilidade do Chronos"
                )
            }
        }

        // 4. Force stop / Uninstall dialog or App Info for Chronos
        if (mentionsChronos) {
            if (isDialog && containsAny(joined, FORCE_STOP_HINTS)) {
                return ProtectedScreenMatch(
                    kind = "protected_screen_force_stop",
                    reasonDetail = "Tentativa de forçar parada do Chronos com Anti-Burla ativo",
                    screenTitle = "Forçar parada"
                )
            }
            if (isDialog && containsAny(joined, UNINSTALL_HINTS)) {
                return ProtectedScreenMatch(
                    kind = "protected_screen_uninstall",
                    reasonDetail = "Tentativa de desinstalar o Chronos com Anti-Burla ativo",
                    screenTitle = "Desinstalar Chronos"
                )
            }
            val isAppInfoClass = containsAny(cls, APP_INFO_CLASS_HINTS)
            val isAppInfoText = containsAny(joined, APP_INFO_TEXT_HINTS) ||
                containsAny(joined, FORCE_STOP_HINTS) ||
                containsAny(joined, UNINSTALL_HINTS)
            if (isAppInfoClass || isAppInfoText) {
                return ProtectedScreenMatch(
                    kind = "protected_screen_app_info",
                    reasonDetail = "Acesso às Informações do app do Chronos com Anti-Burla ativo",
                    screenTitle = "Informações do app"
                )
            }
        }

        // 5. VPN Settings when Chronos VPN is running
        if (state.chronosVpnActive) {
            val isVpnClass = cls.contains("vpn")
            val hasVpnHints = containsAny(joined, VPN_TEXT_HINTS)
            val isVpnSubScreen = (cls.contains("subsettings") || isDialog) &&
                allTexts.any { it == "vpn" || it.startsWith("vpn ") || it.endsWith(" vpn") } &&
                !containsAny(joined, NETWORK_DASHBOARD_EXCLUSIONS)
            if (isVpnClass || hasVpnHints || isVpnSubScreen) {
                return ProtectedScreenMatch(
                    kind = "protected_screen_vpn",
                    reasonDetail = "Acesso às configurações de VPN com a VPN do Chronos ativa",
                    screenTitle = "Configurações de VPN"
                )
            }
        }

        return null
    }

    private fun containsAny(haystack: String, needles: List<String>): Boolean {
        return needles.any { haystack.contains(it) }
    }
}
