package io.github.danielwu05.chronos

import android.app.admin.DevicePolicyManager
import android.content.ComponentName

/**
 * Abstraction over Android [DevicePolicyManager] calls used by Device Owner
 * parental policies so policy logic can be unit-tested with a fake DPM.
 */
interface DevicePolicyGateway {
    fun isDeviceOwnerApp(packageName: String): Boolean
    fun isAdminActive(): Boolean
    fun removeActiveAdmin()
    fun setUninstallBlocked(packageName: String, uninstallBlocked: Boolean)
    fun addUserRestriction(key: String)
    fun clearUserRestriction(key: String)
}

class AndroidDevicePolicyGateway(
    private val dpm: DevicePolicyManager,
    private val adminComponent: ComponentName
) : DevicePolicyGateway {
    override fun isDeviceOwnerApp(packageName: String): Boolean =
        dpm.isDeviceOwnerApp(packageName)

    override fun isAdminActive(): Boolean =
        dpm.isAdminActive(adminComponent)

    override fun removeActiveAdmin() {
        dpm.removeActiveAdmin(adminComponent)
    }

    override fun setUninstallBlocked(packageName: String, uninstallBlocked: Boolean) {
        dpm.setUninstallBlocked(adminComponent, packageName, uninstallBlocked)
    }

    override fun addUserRestriction(key: String) {
        dpm.addUserRestriction(adminComponent, key)
    }

    override fun clearUserRestriction(key: String) {
        dpm.clearUserRestriction(adminComponent, key)
    }
}

/**
 * Applies and clears Android Device Owner parental restrictions while parental
 * mode is active on the supervised device.
 */
object DeviceOwnerPolicyManager {
    // Matches android.os.UserManager.DISALLOW_* string values directly so pure JVM tests need no Android stub runtime.
    const val DISALLOW_SAFE_BOOT = "no_safe_boot"
    const val DISALLOW_FACTORY_RESET = "no_factory_reset"
    const val DISALLOW_ADD_USER = "no_add_user"

    val PARENTAL_RESTRICTIONS: List<String> = listOf(
        DISALLOW_SAFE_BOOT,
        DISALLOW_FACTORY_RESET,
        DISALLOW_ADD_USER
    )

    fun isDeviceOwnerApp(gateway: DevicePolicyGateway, packageName: String): Boolean {
        if (packageName.isBlank()) return false
        return try {
            gateway.isDeviceOwnerApp(packageName)
        } catch (_: Throwable) {
            false
        }
    }

    fun applyParentalRestrictions(gateway: DevicePolicyGateway, packageName: String): Boolean {
        if (!isDeviceOwnerApp(gateway, packageName)) return false
        return try {
            gateway.setUninstallBlocked(packageName, true)
            for (restriction in PARENTAL_RESTRICTIONS) {
                gateway.addUserRestriction(restriction)
            }
            true
        } catch (_: Throwable) {
            false
        }
    }

    fun clearParentalRestrictions(
        gateway: DevicePolicyGateway,
        packageName: String,
        parentalModeActiveInEngine: Boolean = false,
        guardianAuthorized: Boolean = false
    ): Boolean {
        if (parentalModeActiveInEngine && !guardianAuthorized) return false
        if (!isDeviceOwnerApp(gateway, packageName)) return false
        return try {
            gateway.setUninstallBlocked(packageName, false)
            for (restriction in PARENTAL_RESTRICTIONS) {
                gateway.clearUserRestriction(restriction)
            }
            true
        } catch (_: Throwable) {
            false
        }
    }

    fun syncParentalRestrictions(
        gateway: DevicePolicyGateway,
        packageName: String,
        parentalActive: Boolean,
        parentalModeActiveInEngine: Boolean = false,
        guardianAuthorized: Boolean = false
    ): Boolean {
        return if (parentalActive) {
            applyParentalRestrictions(gateway, packageName)
        } else {
            clearParentalRestrictions(
                gateway = gateway,
                packageName = packageName,
                parentalModeActiveInEngine = parentalModeActiveInEngine,
                guardianAuthorized = guardianAuthorized
            )
        }
    }

    fun deactivateDeviceAdmin(gateway: DevicePolicyGateway, packageName: String): Boolean {
        if (isDeviceOwnerApp(gateway, packageName)) return false
        return try {
            if (!gateway.isAdminActive()) return true
            gateway.removeActiveAdmin()
            !gateway.isAdminActive()
        } catch (_: Throwable) {
            false
        }
    }
}
