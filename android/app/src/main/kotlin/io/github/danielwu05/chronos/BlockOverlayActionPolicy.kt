package io.github.danielwu05.chronos

import android.accessibilityservice.AccessibilityService
import android.view.WindowManager

enum class BlockDismissAction {
    GO_HOME,
    GO_BACK
}

data class BlockOverlayBehavior(
    val goHomeOnShow: Boolean,
    val dismissGlobalAction: Int,
    val dismissAction: BlockDismissAction
)

object BlockOverlayActionPolicy {
    /** Focusable and touchable (covers the app); the screen turns off by itself as usual. */
    const val WINDOW_FLAGS = WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN

    fun resolve(isSite: Boolean, goHome: Boolean): BlockOverlayBehavior {
        if (isSite) {
            return BlockOverlayBehavior(
                goHomeOnShow = false,
                dismissGlobalAction = AccessibilityService.GLOBAL_ACTION_BACK,
                dismissAction = BlockDismissAction.GO_BACK
            )
        }
        return BlockOverlayBehavior(
            goHomeOnShow = goHome,
            dismissGlobalAction = AccessibilityService.GLOBAL_ACTION_HOME,
            dismissAction = BlockDismissAction.GO_HOME
        )
    }

    fun stableNotificationId(tag: String): Int {
        val hash = tag.hashCode() and 0x0FFF_FFFF
        return 3000 + (hash % 900_000)
    }
}
