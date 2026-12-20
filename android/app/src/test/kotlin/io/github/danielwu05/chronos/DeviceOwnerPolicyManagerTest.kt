package io.github.danielwu05.chronos

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DeviceOwnerPolicyManagerTest {

    private class FakeDevicePolicyManager(
        var deviceOwnerPackage: String? = null,
        var adminActive: Boolean = false,
        var throwOnPolicyWrite: Boolean = false
    ) : DevicePolicyGateway {
        val uninstallBlockedByPackage = mutableMapOf<String, Boolean>()
        val activeRestrictions = mutableSetOf<String>()
        val calls = mutableListOf<String>()

        override fun isDeviceOwnerApp(packageName: String): Boolean {
            calls.add("isDeviceOwnerApp:$packageName")
            return deviceOwnerPackage == packageName
        }

        override fun isAdminActive(): Boolean {
            calls.add("isAdminActive")
            return adminActive
        }

        override fun removeActiveAdmin() {
            calls.add("removeActiveAdmin")
            if (throwOnPolicyWrite) throw SecurityException("denied")
            adminActive = false
        }

        override fun setUninstallBlocked(packageName: String, uninstallBlocked: Boolean) {
            calls.add("setUninstallBlocked:$packageName:$uninstallBlocked")
            if (throwOnPolicyWrite) throw SecurityException("denied")
            uninstallBlockedByPackage[packageName] = uninstallBlocked
        }

        override fun addUserRestriction(key: String) {
            calls.add("addUserRestriction:$key")
            if (throwOnPolicyWrite) throw SecurityException("denied")
            activeRestrictions.add(key)
        }

        override fun clearUserRestriction(key: String) {
            calls.add("clearUserRestriction:$key")
            if (throwOnPolicyWrite) throw SecurityException("denied")
            activeRestrictions.remove(key)
        }
    }

    private val pkg = "io.github.danielwu05.chronos"

    @Test
    fun ignoresPoliciesWhenNotDeviceOwner() {
        val fakeDpm = FakeDevicePolicyManager(deviceOwnerPackage = null)

        assertFalse(DeviceOwnerPolicyManager.isDeviceOwnerApp(fakeDpm, pkg))
        assertFalse(DeviceOwnerPolicyManager.applyParentalRestrictions(fakeDpm, pkg))
        assertFalse(DeviceOwnerPolicyManager.clearParentalRestrictions(fakeDpm, pkg))

        assertTrue(fakeDpm.uninstallBlockedByPackage.isEmpty())
        assertTrue(fakeDpm.activeRestrictions.isEmpty())
        assertEquals(
            listOf(
                "isDeviceOwnerApp:$pkg",
                "isDeviceOwnerApp:$pkg",
                "isDeviceOwnerApp:$pkg"
            ),
            fakeDpm.calls
        )
    }

    @Test
    fun appliesAndClearsAllParentalRestrictionsWhenDeviceOwnerActive() {
        val fakeDpm = FakeDevicePolicyManager(deviceOwnerPackage = pkg)

        assertTrue(DeviceOwnerPolicyManager.isDeviceOwnerApp(fakeDpm, pkg))
        assertTrue(DeviceOwnerPolicyManager.syncParentalRestrictions(fakeDpm, pkg, parentalActive = true))

        assertEquals(true, fakeDpm.uninstallBlockedByPackage[pkg])
        assertEquals(
            setOf(
                DeviceOwnerPolicyManager.DISALLOW_SAFE_BOOT,
                DeviceOwnerPolicyManager.DISALLOW_FACTORY_RESET,
                DeviceOwnerPolicyManager.DISALLOW_ADD_USER
            ),
            fakeDpm.activeRestrictions
        )
        assertEquals("no_safe_boot", DeviceOwnerPolicyManager.DISALLOW_SAFE_BOOT)
        assertEquals("no_factory_reset", DeviceOwnerPolicyManager.DISALLOW_FACTORY_RESET)
        assertEquals("no_add_user", DeviceOwnerPolicyManager.DISALLOW_ADD_USER)

        assertTrue(DeviceOwnerPolicyManager.syncParentalRestrictions(fakeDpm, pkg, parentalActive = false))

        assertEquals(false, fakeDpm.uninstallBlockedByPackage[pkg])
        assertTrue(fakeDpm.activeRestrictions.isEmpty())
    }

    @Test
    fun returnsFalseGracefullyIfDevicePolicyManagerThrows() {
        val fakeDpm = FakeDevicePolicyManager(deviceOwnerPackage = pkg, throwOnPolicyWrite = true)

        assertFalse(DeviceOwnerPolicyManager.applyParentalRestrictions(fakeDpm, pkg))
        assertFalse(DeviceOwnerPolicyManager.clearParentalRestrictions(fakeDpm, pkg))
    }

    @Test
    fun refusesToClearParentalRestrictionsWhileParentalModeActiveWithoutGuardianAuthorization() {
        val fakeDpm = FakeDevicePolicyManager(deviceOwnerPackage = pkg)

        assertTrue(DeviceOwnerPolicyManager.syncParentalRestrictions(fakeDpm, pkg, parentalActive = true))
        assertEquals(true, fakeDpm.uninstallBlockedByPackage[pkg])
        assertEquals(3, fakeDpm.activeRestrictions.size)

        // Attempting to clear while parental mode is active in engine without guardian auth must fail
        assertFalse(
            DeviceOwnerPolicyManager.syncParentalRestrictions(
                gateway = fakeDpm,
                packageName = pkg,
                parentalActive = false,
                parentalModeActiveInEngine = true,
                guardianAuthorized = false
            )
        )
        assertFalse(
            DeviceOwnerPolicyManager.clearParentalRestrictions(
                gateway = fakeDpm,
                packageName = pkg,
                parentalModeActiveInEngine = true,
                guardianAuthorized = false
            )
        )

        // All restrictions must still be enforced
        assertEquals(true, fakeDpm.uninstallBlockedByPackage[pkg])
        assertEquals(
            setOf(
                DeviceOwnerPolicyManager.DISALLOW_SAFE_BOOT,
                DeviceOwnerPolicyManager.DISALLOW_FACTORY_RESET,
                DeviceOwnerPolicyManager.DISALLOW_ADD_USER
            ),
            fakeDpm.activeRestrictions
        )
    }

    @Test
    fun clearsParentalRestrictionsWithGuardianAuthorizationOrAfterEngineLeavesParentalMode() {
        val fakeDpm = FakeDevicePolicyManager(deviceOwnerPackage = pkg)

        assertTrue(DeviceOwnerPolicyManager.syncParentalRestrictions(fakeDpm, pkg, parentalActive = true))
        assertTrue(
            DeviceOwnerPolicyManager.syncParentalRestrictions(
                gateway = fakeDpm,
                packageName = pkg,
                parentalActive = false,
                parentalModeActiveInEngine = true,
                guardianAuthorized = true
            )
        )
        assertEquals(false, fakeDpm.uninstallBlockedByPackage[pkg])
        assertTrue(fakeDpm.activeRestrictions.isEmpty())

        // Also allowed once engine is no longer in parental mode
        assertTrue(DeviceOwnerPolicyManager.syncParentalRestrictions(fakeDpm, pkg, parentalActive = true))
        assertTrue(
            DeviceOwnerPolicyManager.syncParentalRestrictions(
                gateway = fakeDpm,
                packageName = pkg,
                parentalActive = false,
                parentalModeActiveInEngine = false,
                guardianAuthorized = false
            )
        )
        assertEquals(false, fakeDpm.uninstallBlockedByPackage[pkg])
        assertTrue(fakeDpm.activeRestrictions.isEmpty())
    }

    @Test
    fun deactivateDeviceAdminRemovesActiveAdminUnlessDeviceOwner() {
        val fakeDpm = FakeDevicePolicyManager(deviceOwnerPackage = null, adminActive = true)
        assertTrue(DeviceOwnerPolicyManager.deactivateDeviceAdmin(fakeDpm, pkg))
        assertFalse(fakeDpm.adminActive)
        assertTrue(fakeDpm.calls.contains("removeActiveAdmin"))

        // Already inactive -> no-op returns true
        fakeDpm.calls.clear()
        assertTrue(DeviceOwnerPolicyManager.deactivateDeviceAdmin(fakeDpm, pkg))
        assertFalse(fakeDpm.calls.contains("removeActiveAdmin"))

        // Device Owner refuses removal
        val ownerDpm = FakeDevicePolicyManager(deviceOwnerPackage = pkg, adminActive = true)
        assertFalse(DeviceOwnerPolicyManager.deactivateDeviceAdmin(ownerDpm, pkg))
        assertTrue(ownerDpm.adminActive)
        assertFalse(ownerDpm.calls.contains("removeActiveAdmin"))

        // Exception returns false gracefully
        val throwingDpm = FakeDevicePolicyManager(
            deviceOwnerPackage = null,
            adminActive = true,
            throwOnPolicyWrite = true
        )
        assertFalse(DeviceOwnerPolicyManager.deactivateDeviceAdmin(throwingDpm, pkg))
        assertTrue(throwingDpm.adminActive)
    }
}
