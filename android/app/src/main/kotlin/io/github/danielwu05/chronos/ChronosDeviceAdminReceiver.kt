package io.github.danielwu05.chronos

import android.app.admin.DeviceAdminReceiver
import android.app.admin.DevicePolicyManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent

class ChronosDeviceAdminReceiver : DeviceAdminReceiver() {

    override fun onDisableRequested(context: Context, intent: Intent): CharSequence? {
        if (AndroidProtectionStateStore.isAntiCheatActive(context)) {
            ChronosPlatformChannel.reportNativeTamperEvent(
                context = context,
                kind = "device_admin_disable_attempt",
                detail = "Tentativa de desativar o Administrador do dispositivo do Chronos com Anti-Burla ativo",
                applyPenaltyIfConfigured = true
            )
            if (ChronosAccessibilityService.isAccessibilityActive(context)) {
                ChronosAccessibilityService.showBlockScreen(
                    groupName = AndroidProtectionStateStore.getBlockTitle(context),
                    reason = AndroidProtectionStateStore.getBlockReason(context),
                    timeUntilUnlock = "",
                    badgeText = AndroidProtectionStateStore.getBlockBadge(context),
                    buttonText = AndroidProtectionStateStore.getBlockButton(context),
                    packageName = context.packageName,
                    goHome = true
                )
            }
            return context.getString(R.string.device_admin_disable_warning)
        }
        return super.onDisableRequested(context, intent)
    }

    override fun onDisabled(context: Context, intent: Intent) {
        super.onDisabled(context, intent)
        if (AndroidProtectionStateStore.isAntiCheatActive(context)) {
            ChronosPlatformChannel.reportNativeTamperEvent(
                context = context,
                kind = "device_admin_disabled",
                detail = "Administrador do dispositivo do Chronos desativado com Anti-Burla ativo",
                applyPenaltyIfConfigured = true
            )
        }
    }

    companion object {
        fun componentName(context: Context): ComponentName =
            ComponentName(context.applicationContext, ChronosDeviceAdminReceiver::class.java)

        fun isDeviceAdminActive(context: Context): Boolean {
            return try {
                val dpm = context.getSystemService(Context.DEVICE_POLICY_SERVICE) as? DevicePolicyManager
                    ?: return false
                dpm.isAdminActive(componentName(context))
            } catch (_: Throwable) {
                false
            }
        }

        fun isDeviceOwnerApp(context: Context): Boolean {
            return try {
                val dpm = context.getSystemService(Context.DEVICE_POLICY_SERVICE) as? DevicePolicyManager
                    ?: return false
                val gateway = AndroidDevicePolicyGateway(dpm, componentName(context))
                DeviceOwnerPolicyManager.isDeviceOwnerApp(gateway, context.packageName)
            } catch (_: Throwable) {
                false
            }
        }

        fun deactivateDeviceAdmin(context: Context): Boolean {
            return try {
                val appContext = context.applicationContext
                val dpm = appContext.getSystemService(Context.DEVICE_POLICY_SERVICE) as? DevicePolicyManager
                    ?: return false
                val gateway = AndroidDevicePolicyGateway(dpm, componentName(appContext))
                DeviceOwnerPolicyManager.deactivateDeviceAdmin(gateway, appContext.packageName)
            } catch (_: Throwable) {
                false
            }
        }

        fun syncParentalDeviceOwnerPolicies(
            context: Context,
            parentalActive: Boolean,
            guardianAuthorized: Boolean = false
        ): Boolean {
            return try {
                val appContext = context.applicationContext
                if (parentalActive) {
                    AndroidProtectionStateStore.setParentalModeActive(appContext, true)
                }
                val engineParentalActive = AndroidProtectionStateStore.isParentalModeActive(appContext)
                val dpm = appContext.getSystemService(Context.DEVICE_POLICY_SERVICE) as? DevicePolicyManager
                    ?: return false
                val gateway = AndroidDevicePolicyGateway(dpm, componentName(appContext))
                val ok = DeviceOwnerPolicyManager.syncParentalRestrictions(
                    gateway = gateway,
                    packageName = appContext.packageName,
                    parentalActive = parentalActive,
                    parentalModeActiveInEngine = engineParentalActive,
                    guardianAuthorized = guardianAuthorized
                )
                if (!parentalActive && ok) {
                    AndroidProtectionStateStore.setParentalModeActive(appContext, false)
                }
                ok
            } catch (_: Throwable) {
                false
            }
        }

        fun createAddAdminIntent(context: Context): Intent {
            return Intent(DevicePolicyManager.ACTION_ADD_DEVICE_ADMIN).apply {
                putExtra(DevicePolicyManager.EXTRA_DEVICE_ADMIN, componentName(context))
                putExtra(
                    DevicePolicyManager.EXTRA_ADD_EXPLANATION,
                    context.getString(R.string.device_admin_description)
                )
            }
        }
    }
}
