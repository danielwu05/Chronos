package io.github.danielwu05.chronos

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class ProtectedScreenDetectorTest {

    private val activeNoVpn = ProtectedScreenDetector.ProtectionState(
        antiCheatActive = true,
        chronosVpnActive = false
    )

    private val activeWithVpn = ProtectedScreenDetector.ProtectionState(
        antiCheatActive = true,
        chronosVpnActive = true
    )

    private val inactive = ProtectedScreenDetector.ProtectionState(
        antiCheatActive = false,
        chronosVpnActive = true
    )

    @Test
    fun detectsChronosAppInfoByClassAndTextAndAllowsWhenAntiCheatOff() {
        val snapshotByClass = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.android.settings",
            className = "com.android.settings.applications.InstalledAppDetailsTop",
            nodeTexts = listOf("Chronos", "Notificações", "Permissões")
        )
        val matchClass = ProtectedScreenDetector.detect(snapshotByClass, activeNoVpn)
        assertNotNull(matchClass)
        assertEquals("protected_screen_app_info", matchClass!!.kind)

        val snapshotByText = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.miui.securitycenter",
            className = "com.miui.appmanager.ApplicationsDetailsActivity",
            eventTexts = listOf("Informações do app"),
            nodeTexts = listOf("Chronos", "Forçar parada", "Desinstalar")
        )
        val matchText = ProtectedScreenDetector.detect(snapshotByText, activeNoVpn)
        assertNotNull(matchText)
        assertEquals("protected_screen_app_info", matchText!!.kind)

        val snapshotApi26En = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.android.settings",
            className = "com.android.settings.applications.InstalledAppDetails",
            eventTexts = listOf("App info"),
            nodeTexts = listOf("Chronos", "FORCE STOP", "UNINSTALL", "Open by default")
        )
        val matchApi26En = ProtectedScreenDetector.detect(snapshotApi26En, activeNoVpn)
        assertNotNull(matchApi26En)
        assertEquals("protected_screen_app_info", matchApi26En!!.kind)

        assertNull(ProtectedScreenDetector.detect(snapshotByClass, inactive))
    }

    @Test
    fun detectsChronosAccessibilityScreenAndDisableDialogWithoutBlockingMainList() {
        val toggleScreen = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.android.settings",
            className = "com.android.settings.accessibility.ToggleAccessibilityServicePreferenceFragment",
            nodeTexts = listOf("Chronos", "Usar Chronos", "Atalho de Chronos")
        )
        val matchToggle = ProtectedScreenDetector.detect(toggleScreen, activeNoVpn)
        assertNotNull(matchToggle)
        assertEquals("protected_screen_accessibility", matchToggle!!.kind)

        val disableDialog = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.android.settings",
            className = "androidx.appcompat.app.AlertDialog",
            eventTexts = listOf("Desativar Chronos?"),
            nodeTexts = listOf("Tocar em Parar interromperá o Chronos.", "Parar", "Cancelar")
        )
        val matchDialog = ProtectedScreenDetector.detect(disableDialog, activeNoVpn)
        assertNotNull(matchDialog)
        assertEquals("protected_screen_accessibility", matchDialog!!.kind)

        // General accessibility service list should not be blocked merely for listing Chronos
        val mainList = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.android.settings",
            className = "com.android.settings.accessibility.AccessibilitySettings",
            nodeTexts = listOf("Acessibilidade", "Serviços transferidos por download", "TalkBack", "Chronos")
        )
        assertNull(ProtectedScreenDetector.detect(mainList, activeNoVpn))
    }

    @Test
    fun allowsActivatingChronosAdminWhileItIsNotAdminYet() {
        val noAdmin = activeNoVpn.copy(deviceAdminActive = false)
        val activateByClass = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.android.settings",
            className = "com.android.settings.applications.specialaccess.deviceadmin.DeviceAdminAdd",
            nodeTexts = listOf("Activate device admin app?", "Chronos", "Uninstall app", "Cancel")
        )
        // Content-changed events carry a generic class: only the texts identify the screen.
        val activateByText = activateByClass.copy(className = "android.widget.FrameLayout")
        assertNull(ProtectedScreenDetector.detect(activateByClass, noAdmin))
        assertNull(ProtectedScreenDetector.detect(activateByText, noAdmin))
        // Once active, the same screen is the deactivation path.
        assertEquals(
            "protected_screen_device_admin",
            ProtectedScreenDetector.detect(activateByClass, activeNoVpn)?.kind
        )

        // Without admin, the other protections stay on.
        val appInfo = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.android.settings",
            className = "com.android.settings.applications.InstalledAppDetailsTop",
            nodeTexts = listOf("Chronos", "Force stop", "Uninstall", "Device admin app")
        )
        assertEquals("protected_screen_app_info", ProtectedScreenDetector.detect(appInfo, noAdmin)?.kind)
        val uninstall = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.google.android.packageinstaller",
            className = "com.android.packageinstaller.UninstallerActivity",
            nodeTexts = listOf("Chronos", "Do you want to uninstall this app?")
        )
        assertEquals("protected_screen_uninstall", ProtectedScreenDetector.detect(uninstall, noAdmin)?.kind)
    }

    @Test
    fun handlesPtActivationListFallthroughAndAntiCheatOffWithAdminState() {
        val noAdmin = activeNoVpn.copy(deviceAdminActive = false)

        // 2. Portuguese activation screen (specific class and generic class)
        val ptActivateByClass = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.android.settings",
            className = "com.android.settings.applications.specialaccess.deviceadmin.DeviceAdminAdd",
            nodeTexts = listOf("Ativar app de administrador do dispositivo?", "Chronos", "Desinstalar app", "Cancelar")
        )
        val ptActivateByText = ptActivateByClass.copy(className = "android.widget.FrameLayout")
        assertNull(ProtectedScreenDetector.detect(ptActivateByClass, noAdmin))
        assertNull(ProtectedScreenDetector.detect(ptActivateByText, noAdmin))
        assertEquals(
            "protected_screen_device_admin",
            ProtectedScreenDetector.detect(ptActivateByClass, activeNoVpn)?.kind
        )
        assertEquals(
            "protected_screen_device_admin",
            ProtectedScreenDetector.detect(ptActivateByText, activeNoVpn)?.kind
        )

        // 3. Device admin list without active admin -> null; with admin -> blocked
        val adminList = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.android.settings",
            className = "com.android.settings.applications.specialaccess.deviceadmin.DeviceAdminSettings",
            nodeTexts = listOf("Administradores do dispositivo", "Chronos Anti-Burla")
        )
        assertNull(ProtectedScreenDetector.detect(adminList, noAdmin))
        assertEquals(
            "protected_screen_device_admin",
            ProtectedScreenDetector.detect(adminList, activeNoVpn)?.kind
        )

        // 4. App info with generic class + "Force stop" + "Device admin app", no admin -> still app_info
        val appInfoGeneric = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.android.settings",
            className = "android.widget.FrameLayout",
            nodeTexts = listOf("Chronos", "Force stop", "Device admin app")
        )
        assertEquals(
            "protected_screen_app_info",
            ProtectedScreenDetector.detect(appInfoGeneric, noAdmin)?.kind
        )

        // 5. Chronos Accessibility screen without admin -> still blocked
        val a11yToggle = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.android.settings",
            className = "com.android.settings.accessibility.ToggleAccessibilityServicePreferenceFragment",
            nodeTexts = listOf("Chronos", "Usar Chronos", "Atalho de Chronos")
        )
        assertEquals(
            "protected_screen_accessibility",
            ProtectedScreenDetector.detect(a11yToggle, noAdmin)?.kind
        )

        // 6. Anti-cheat off -> null in both admin states
        val inactiveNoAdmin = inactive.copy(deviceAdminActive = false)
        assertNull(ProtectedScreenDetector.detect(ptActivateByClass, inactive))
        assertNull(ProtectedScreenDetector.detect(ptActivateByClass, inactiveNoAdmin))
        assertNull(ProtectedScreenDetector.detect(adminList, inactive))
        assertNull(ProtectedScreenDetector.detect(adminList, inactiveNoAdmin))

        // 7. ProtectionState without deviceAdminActive -> blocks as before (defaults to true)
        val defaultState = ProtectedScreenDetector.ProtectionState(
            antiCheatActive = true,
            chronosVpnActive = false
        )
        assertEquals(
            "protected_screen_device_admin",
            ProtectedScreenDetector.detect(ptActivateByClass, defaultState)?.kind
        )
        assertEquals(
            "protected_screen_device_admin",
            ProtectedScreenDetector.detect(adminList, defaultState)?.kind
        )
    }

    @Test
    fun detectsDeviceAdminListAndDeactivateScreenWithoutBlockingGeneralSecurityMenu() {
        val adminList = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.android.settings",
            className = "com.android.settings.applications.specialaccess.deviceadmin.DeviceAdminSettings",
            nodeTexts = listOf("Administradores do dispositivo", "Chronos Anti-Burla")
        )
        val matchList = ProtectedScreenDetector.detect(adminList, activeNoVpn)
        assertNotNull(matchList)
        assertEquals("protected_screen_device_admin", matchList!!.kind)

        val adminDeactivate = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.android.settings",
            className = "com.android.settings.SubSettings",
            nodeTexts = listOf("Chronos Anti-Burla", "Desativar este app de administrador do dispositivo")
        )
        val matchDeactivate = ProtectedScreenDetector.detect(adminDeactivate, activeNoVpn)
        assertNotNull(matchDeactivate)
        assertEquals("protected_screen_device_admin", matchDeactivate!!.kind)

        // General Security dashboard listing "Device admin apps" as one option among others stays open
        val securityMenu = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.android.settings",
            className = "com.android.settings.security.SecuritySettings",
            nodeTexts = listOf("Mais configurações de segurança", "Apps de administração do dispositivo", "Agentes de confiança", "Fixar tela")
        )
        assertNull(ProtectedScreenDetector.detect(securityMenu, activeNoVpn))
    }

    @Test
    fun detectsForceStopAndUninstallOnlyForChronos() {
        val forceStopDialog = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.android.settings",
            className = "android.app.AlertDialog",
            nodeTexts = listOf("Forçar parada?", "Se você forçar a interrupção de Chronos, ele pode falhar.")
        )
        val matchForceStop = ProtectedScreenDetector.detect(forceStopDialog, activeNoVpn)
        assertNotNull(matchForceStop)
        assertEquals("protected_screen_force_stop", matchForceStop!!.kind)

        val uninstallChronos = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.google.android.packageinstaller",
            className = "com.android.packageinstaller.UninstallerActivity",
            nodeTexts = listOf("Chronos", "Deseja desinstalar este app?")
        )
        val matchUninstall = ProtectedScreenDetector.detect(uninstallChronos, activeNoVpn)
        assertNotNull(matchUninstall)
        assertEquals("protected_screen_uninstall", matchUninstall!!.kind)

        val uninstallOtherApp = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.google.android.packageinstaller",
            className = "com.android.packageinstaller.UninstallerActivity",
            nodeTexts = listOf("Instagram", "Deseja desinstalar este app?")
        )
        assertNull(ProtectedScreenDetector.detect(uninstallOtherApp, activeNoVpn))
    }

    @Test
    fun detectsVpnSettingsOnlyWhenChronosVpnIsRunning() {
        val vpnSettings = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.android.settings",
            className = "com.android.settings.vpn2.VpnSettings",
            nodeTexts = listOf("VPN", "Chronos DNS Filter", "Conectada")
        )
        assertNull(ProtectedScreenDetector.detect(vpnSettings, activeNoVpn))

        val matchVpn = ProtectedScreenDetector.detect(vpnSettings, activeWithVpn)
        assertNotNull(matchVpn)
        assertEquals("protected_screen_vpn", matchVpn!!.kind)

        // General network dashboard with Wi-Fi + VPN menu row must not be falsely blocked
        val networkDashboard = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.android.settings",
            className = "com.android.settings.Settings\$NetworkDashboardActivity",
            nodeTexts = listOf("Rede e internet", "Wi-Fi", "Modo avião", "VPN")
        )
        assertNull(ProtectedScreenDetector.detect(networkDashboard, activeWithVpn))
    }

    @Test
    fun ignoresChronosAppAndUnrelatedPackages() {
        val selfSnapshot = ProtectedScreenDetector.WindowSnapshot(
            packageName = "io.github.danielwu05.chronos",
            className = "io.github.danielwu05.chronos.MainActivity",
            nodeTexts = listOf("Chronos", "Informações do app", "Desinstalar")
        )
        assertNull(ProtectedScreenDetector.detect(selfSnapshot, activeWithVpn))

        val chatSnapshot = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.whatsapp",
            className = "com.whatsapp.Conversation",
            nodeTexts = listOf("Desinstalar Chronos", "Administradores do dispositivo")
        )
        assertNull(ProtectedScreenDetector.detect(chatSnapshot, activeWithVpn))
    }

    private fun settingsScreen(vararg texts: String, cls: String = "com.android.settings.SubSettings") =
        ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.android.settings",
            className = cls,
            nodeTexts = texts.toList()
        )

    // Textos reais do AOSP Settings (res/xml/special_access.xml, security_advanced_settings.xml, android13/15).
    @Test
    fun specialAccessAndSecurityMenusThatOnlyListDeviceAdminStayOpenInEveryLanguage() {
        val menus = listOf(
            settingsScreen("Special app access", "All files access", "Device admin apps", "Display over other apps", "Usage access"),
            settingsScreen("Acesso especial para apps", "Acesso a todos os arquivos", "Apps do administrador do dispositivo", "Sobrepor a outros apps"),
            settingsScreen("Acesso especial a apps", "Apps de administração do dispositivo", "Sobrepor a outras apps"),
            settingsScreen("特殊应用权限", "所有文件访问权限", "设备管理应用", "显示在其他应用的上层"),
            settingsScreen("特殊應用程式存取權", "裝置管理員應用程式", "重疊顯示於其他應用程式上方"),
            settingsScreen("更多安全设置", "设备管理应用", "可信代理", "固定应用"),
            settingsScreen("其他安全性設定", "裝置管理員應用程式", "信任的代理程式", "應用程式固定"),
            settingsScreen("Mais definições de segurança", "Apps de administração do dispositivo", "Agentes fidedignos")
        )
        for (menu in menus) {
            assertNull(menu.nodeTexts.toString(), ProtectedScreenDetector.detect(menu, activeNoVpn))
        }

        // A lista e a tela de desativar continuam bloqueadas em todas as línguas.
        val adminScreens = listOf(
            settingsScreen("Device admin apps", "Chronos Anti-Burla"),
            settingsScreen("Apps do administrador do dispositivo", "Chronos Anti-Burla"),
            settingsScreen("设备管理应用", "Chronos Anti-Burla"),
            settingsScreen("裝置管理員應用程式", "Chronos Anti-Burla"),
            settingsScreen("Chronos Anti-Burla", "停用此设备管理应用"),
            settingsScreen("Chronos Anti-Burla", "停用這個裝置管理員應用程式"),
            settingsScreen("Special app access", "Display over other apps", cls = "com.android.settings.DeviceAdminSettings")
        )
        for (screen in adminScreens) {
            assertEquals(
                screen.nodeTexts.toString(),
                "protected_screen_device_admin",
                ProtectedScreenDetector.detect(screen, activeNoVpn)?.kind
            )
        }
        // Info do app do Chronos cita "Sobrepor a outros apps" e continua bloqueada.
        assertEquals(
            "protected_screen_app_info",
            ProtectedScreenDetector.detect(
                settingsScreen("Chronos", "Informações do app", "Sobrepor a outros apps", "Forçar fechamento"),
                activeNoVpn
            )?.kind
        )
    }

    @Test
    fun ptDataUsageListMentioningChronosStaysOpenButChronosOwnPagesStayBlocked() {
        for (title in listOf("Uso de dados móveis", "Uso de dados Wi-Fi")) {
            assertNull(
                title,
                ProtectedScreenDetector.detect(
                    settingsScreen(title, "1 – 23 de dez.", "YouTube", "1,2 GB", "Chronos", "3,4 MB"),
                    activeNoVpn
                )
            )
        }
        for (own in listOf(
            settingsScreen("Chronos", "Uso de dados", "Permissões"),
            settingsScreen("Chronos", "Uso de dados móveis", "Dados em segundo plano"),
            settingsScreen("Chronos", "Uso de dados móveis", "Forçar fechamento", "Desinstalar")
        )) {
            assertEquals(
                own.nodeTexts.toString(),
                "protected_screen_app_info",
                ProtectedScreenDetector.detect(own, activeNoVpn)?.kind
            )
        }
    }

    @Test
    fun chineseAccessibilityPageWithQuotedNameIsBlocked() {
        for (screen in listOf(
            settingsScreen("Chronos", "使用“Chronos”", "“Chronos”快捷方式"),
            settingsScreen("Chronos", "使用「Chronos」", "「Chronos」捷徑"),
            settingsScreen("要关闭“Chronos”吗？", "关闭", "取消", cls = "android.app.AlertDialog")
        )) {
            assertEquals(
                screen.nodeTexts.toString(),
                "protected_screen_accessibility",
                ProtectedScreenDetector.detect(screen, activeNoVpn)?.kind
            )
        }
        assertNull(
            ProtectedScreenDetector.detect(
                settingsScreen("无障碍", "已下载的应用", "TalkBack", "Chronos", "已开启"),
                activeNoVpn
            )
        )
    }

    /** Chronos abre Ajustes: o evento já é de Ajustes, mas a janela ativa ainda é a do Chronos. */
    @Test
    fun textsReadFromAnotherAppsWindowDoNotBlockTheSettingsScreen() {
        val chronosTexts = listOf("Chronos", "Administrador do dispositivo", "Desinstalar o Chronos")
        val transition = ProtectedScreenDetector.WindowSnapshot(
            packageName = "com.android.settings",
            className = "com.android.settings.Settings\$UsageAccessSettingsActivity",
            eventTexts = listOf("Acesso ao uso"),
            nodeTexts = chronosTexts,
            nodesPackageName = "io.github.danielwu05.chronos"
        )
        assertNull(ProtectedScreenDetector.detect(transition, activeNoVpn))
        // Os textos do próprio evento e os da janela certa seguem valendo.
        assertNotNull(
            ProtectedScreenDetector.detect(
                transition.copy(eventTexts = listOf("Apps do administrador do dispositivo")), activeNoVpn
            )
        )
        assertNotNull(
            ProtectedScreenDetector.detect(transition.copy(nodesPackageName = "com.android.settings"), activeNoVpn)
        )
    }

    // AOSP 9-11: ManageApplications usa application_info_label, o mesmo título da página de um app.
    @Test
    fun appListTitledAppInfoStaysOpenButChronosOwnPageStaysBlocked() {
        val titles = listOf(
            "Informações do app" to listOf("Todos os apps", "Apps instalados", "Apps desativados"),
            "App info" to listOf("All apps", "Installed apps", "Disabled apps"),
            "应用信息" to listOf("所有应用", "已安装的应用", "已停用的应用"),
            "應用程式資訊" to listOf("所有應用程式", "已安裝的應用程式", "已停用的應用程式")
        )
        for ((title, filters) in titles) {
            for (filter in filters) {
                assertNull(
                    "$title / $filter",
                    ProtectedScreenDetector.detect(
                        settingsScreen(title, filter, "Calculadora", "1,2 MB", "Chronos", "80 MB"), activeNoVpn
                    )
                )
            }
            // Sem o filtro não dá para distinguir da página do Chronos: continua bloqueada.
            assertEquals(
                title,
                "protected_screen_app_info",
                ProtectedScreenDetector.detect(settingsScreen(title, "Chronos"), activeNoVpn)?.kind
            )
        }
        for (own in listOf(
            settingsScreen("Chronos", "Forçar fechamento"),
            settingsScreen("Chronos", "Forçar paragem"),
            settingsScreen("Informações do app", "Todos os apps", "Chronos", "Desinstalar"),
            settingsScreen("Informações do app", "Todos os apps", "Chronos", "Forçar fechamento"),
            settingsScreen("App info", "All apps", "Chronos", "Force stop"),
            settingsScreen("App info", "All apps", cls = "com.android.settings.applications.InstalledAppDetails")
                .let { it.copy(nodeTexts = it.nodeTexts + "Chronos") },
            // Um app chamado "All apps files" não é o filtro da lista.
            settingsScreen("App info", "All apps files", "Chronos")
        )) {
            assertEquals(
                own.nodeTexts.toString(),
                "protected_screen_app_info",
                ProtectedScreenDetector.detect(own, activeNoVpn)?.kind
            )
        }
    }
}
