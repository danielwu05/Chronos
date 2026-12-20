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
}
