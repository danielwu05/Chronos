package io.github.danielwu05.chronos

import java.util.Locale
import kotlin.math.max

enum class PillDisplayMode {
    HIDDEN,
    COMPACT,
    EYE
}

enum class PillUrgency {
    NORMAL,
    WARNING,
    DANGER
}

enum class PillIconKind {
    GAME,
    ALIEN,
    DICE,
    ROBOT,
    PUZZLE,
    FILM,
    TV,
    PLAY,
    GLOBE,
    SHARE,
    CAMERA,
    CHAT,
    PHONE,
    GRADUATION,
    BOOK,
    BRAIN,
    CALCULATOR,
    BRIEFCASE,
    DESKTOP,
    TERMINAL,
    CODE,
    WRENCH,
    MUSIC,
    HEADPHONES,
    SHOPPING,
    NEWS,
    TIMER,
    HEART,
    SPARKLE,
    STACK,
    SEARCH,
    PROHIBIT
}

data class PillVisibilityInput(
    val enabled: Boolean,
    val accessibilityActive: Boolean,
    val hasActiveRule: Boolean,
    val blockOverlayShowing: Boolean,
    val hideWhenAppOpen: Boolean,
    val appInForeground: Boolean,
    val hideToEye: Boolean,
    val shrunkToEye: Boolean,
    val currentActivityKey: String?,
    val dismissedActivityKey: String?
)

object AndroidPillPolicy {
    const val QUOTA_NOTICE_DURATION_MS = 3000L
    const val ACCESSIBILITY_OVERLAY_WINDOW_TYPE = 4

    fun shouldIgnoreAccessibilityPackage(
        eventPackage: String,
        ownPackage: String,
        eventClassName: String,
        windowType: Int?,
        mainActivityInForeground: Boolean,
        blockOverlayShowing: Boolean
    ): Boolean {
        if (eventPackage == "com.android.systemui") return true
        if (eventClassName == "android.widget.Toast" ||
            eventClassName == "android.inputmethodservice.SoftInputWindow"
        ) {
            return true
        }
        if (eventPackage != ownPackage) return false
        if (windowType == ACCESSIBILITY_OVERLAY_WINDOW_TYPE) return true
        if (eventClassName.contains("PillOverlay", ignoreCase = true)) return true
        if (eventClassName.endsWith("MainActivity")) return false
        if (blockOverlayShowing) return true
        return !mainActivityInForeground
    }

    private val legacyIconMap = mapOf(
        "sports_esports" to "gameController",
        "videogame_asset" to "gameController",
        "casino" to "diceSix",
        "smart_toy" to "robot",
        "extension" to "puzzlePiece",
        "movie" to "filmStrip",
        "live_tv" to "television",
        "play_circle" to "playCircle",
        "smart_display" to "monitorPlay",
        "ondemand_video" to "monitorPlay",
        "subscriptions" to "youtubeLogo",
        "public" to "globe",
        "share" to "shareNetwork",
        "camera_alt" to "camera",
        "thumb_up" to "thumbsUp",
        "tag" to "hash",
        "alternate_email" to "at",
        "chat" to "chatCenteredText",
        "forum" to "chatsTeardrop",
        "message" to "chatCenteredText",
        "mail" to "envelope",
        "call" to "phone",
        "school" to "graduationCap",
        "menu_book" to "bookOpen",
        "auto_stories" to "books",
        "psychology" to "brain",
        "calculate" to "calculator",
        "work" to "briefcase",
        "computer" to "desktop",
        "laptop" to "laptop",
        "terminal" to "terminalWindow",
        "code" to "code",
        "build" to "wrench",
        "edit_note" to "notepad",
        "music_note" to "musicNotes",
        "headphones" to "headphones",
        "radio" to "radio",
        "podcasts" to "broadcast",
        "graphic_eq" to "waveform",
        "shopping_cart" to "shoppingCart",
        "shopping_bag" to "shoppingBag",
        "storefront" to "storefront",
        "credit_card" to "creditCard",
        "newspaper" to "newspaper",
        "article" to "article",
        "timer" to "timer",
        "alarm" to "alarm",
        "palette" to "palette",
        "fitness_center" to "barbell",
        "coffee" to "coffee",
        "restaurant" to "forkKnife",
        "flight" to "airplane",
        "explore" to "compass",
        "favorite" to "heart",
        "auto_awesome" to "sparkle",
        "gpp_bad" to "prohibit",
        "block" to "prohibit",
        "search" to "globe",
        "folder_special" to "stack"
    )

    fun formatRemaining(seconds: Long): String {
        val clamped = max(0L, seconds)
        return if (clamped >= 3600L) {
            String.format(
                Locale.US,
                "%d:%02d:%02d",
                clamped / 3600L,
                (clamped % 3600L) / 60L,
                clamped % 60L
            )
        } else {
            String.format(
                Locale.US,
                "%02d:%02d",
                clamped / 60L,
                clamped % 60L
            )
        }
    }

    fun formatQuotaNotice(displayName: String, kind: String, value: Long): String {
        val clean = displayName.trim().ifEmpty { "Chronos" }
        val shortName = if (clean.length > 16) clean.substring(0, 15) + "…" else clean
        return if (kind.trim().lowercase(Locale.US) == "percent") {
            "$shortName · $value%"
        } else {
            "$shortName · ${value}m"
        }
    }

    fun formatDisplayText(
        remainingSeconds: Long,
        dailyQuotaSeconds: Long,
        isBlocked: Boolean,
        noticeText: String? = null
    ): String {
        val notice = noticeText?.trim()
        if (!notice.isNullOrEmpty()) {
            return notice
        }
        if (isBlocked) {
            return "00:00"
        }
        if (dailyQuotaSeconds <= 0L) {
            return "--:--"
        }
        return formatRemaining(remainingSeconds)
    }

    fun urgencyFor(
        remainingSeconds: Long,
        isBlocked: Boolean,
        dailyQuotaSeconds: Long
    ): PillUrgency {
        if (isBlocked) return PillUrgency.DANGER
        if (dailyQuotaSeconds <= 0L) return PillUrgency.NORMAL
        return when {
            remainingSeconds < 120L -> PillUrgency.DANGER
            remainingSeconds < 600L -> PillUrgency.WARNING
            else -> PillUrgency.NORMAL
        }
    }

    fun urgencyForNoticeLevel(level: String?): PillUrgency {
        return when (level?.trim()?.lowercase(Locale.US)) {
            "danger" -> PillUrgency.DANGER
            "warning" -> PillUrgency.WARNING
            else -> PillUrgency.NORMAL
        }
    }

    fun resolveVisibility(input: PillVisibilityInput): PillDisplayMode {
        if (!input.enabled ||
            !input.accessibilityActive ||
            input.blockOverlayShowing ||
            !input.hasActiveRule
        ) {
            return PillDisplayMode.HIDDEN
        }
        val currentKey = input.currentActivityKey?.trim()
        if (currentKey.isNullOrEmpty()) {
            return PillDisplayMode.HIDDEN
        }
        if (input.hideWhenAppOpen && input.appInForeground) {
            return PillDisplayMode.HIDDEN
        }
        val dismissedKey = input.dismissedActivityKey?.trim()
        if (!dismissedKey.isNullOrEmpty() && dismissedKey == currentKey) {
            return PillDisplayMode.HIDDEN
        }
        return if (input.hideToEye && input.shrunkToEye) {
            PillDisplayMode.EYE
        } else {
            PillDisplayMode.COMPACT
        }
    }

    fun resolveIconKind(
        iconName: String?,
        targetType: String?,
        isBlocked: Boolean = false
    ): PillIconKind {
        if (isBlocked) return PillIconKind.PROHIBIT
        val raw = iconName?.trim()?.takeIf { it.isNotEmpty() }
        val canonical = if (raw != null) legacyIconMap[raw] ?: raw else null
        when (canonical) {
            "prohibit" -> return PillIconKind.PROHIBIT
            "gameController" -> return PillIconKind.GAME
            "alien" -> return PillIconKind.ALIEN
            "diceSix" -> return PillIconKind.DICE
            "robot" -> return PillIconKind.ROBOT
            "puzzlePiece" -> return PillIconKind.PUZZLE
            "filmStrip" -> return PillIconKind.FILM
            "television" -> return PillIconKind.TV
            "playCircle", "monitorPlay", "youtubeLogo" -> return PillIconKind.PLAY
            "globe", "compass" -> return PillIconKind.GLOBE
            "shareNetwork", "thumbsUp", "hash", "at" -> return PillIconKind.SHARE
            "camera" -> return PillIconKind.CAMERA
            "chatCenteredText", "chatsTeardrop", "envelope" -> return PillIconKind.CHAT
            "phone" -> return PillIconKind.PHONE
            "graduationCap" -> return PillIconKind.GRADUATION
            "bookOpen", "books" -> return PillIconKind.BOOK
            "brain" -> return PillIconKind.BRAIN
            "calculator" -> return PillIconKind.CALCULATOR
            "briefcase" -> return PillIconKind.BRIEFCASE
            "desktop", "laptop" -> return PillIconKind.DESKTOP
            "terminalWindow" -> return PillIconKind.TERMINAL
            "code" -> return PillIconKind.CODE
            "wrench", "notepad" -> return PillIconKind.WRENCH
            "musicNotes", "radio", "broadcast", "waveform" -> return PillIconKind.MUSIC
            "headphones" -> return PillIconKind.HEADPHONES
            "shoppingCart", "shoppingBag", "storefront", "creditCard" -> return PillIconKind.SHOPPING
            "newspaper", "article" -> return PillIconKind.NEWS
            "timer", "alarm" -> return PillIconKind.TIMER
            "heart", "barbell" -> return PillIconKind.HEART
            "sparkle", "palette", "coffee", "forkKnife", "airplane" -> return PillIconKind.SPARKLE
        }
        return when (targetType?.trim()?.uppercase(Locale.US)) {
            "SITE", "SITE_GROUP" -> PillIconKind.GLOBE
            "KEYWORD" -> PillIconKind.SEARCH
            "GROUP" -> PillIconKind.STACK
            else -> PillIconKind.GAME
        }
    }

    fun clampPosition(
        x: Int,
        y: Int,
        viewWidth: Int,
        viewHeight: Int,
        screenWidth: Int,
        screenHeight: Int,
        marginPx: Int,
        topInsetPx: Int,
        bottomInsetPx: Int
    ): Pair<Int, Int> {
        val minX = marginPx.coerceAtLeast(0)
        val maxX = (screenWidth - viewWidth - marginPx).coerceAtLeast(minX)
        val minY = (topInsetPx + marginPx).coerceAtLeast(0)
        val maxY = (screenHeight - viewHeight - bottomInsetPx).coerceAtLeast(minY)
        return x.coerceIn(minX, maxX) to y.coerceIn(minY, maxY)
    }

    fun defaultPosition(
        viewWidth: Int,
        viewHeight: Int,
        screenWidth: Int,
        screenHeight: Int,
        marginPx: Int,
        topInsetPx: Int,
        bottomInsetPx: Int
    ): Pair<Int, Int> {
        return clampPosition(
            x = screenWidth - viewWidth - marginPx,
            y = screenHeight - viewHeight - bottomInsetPx,
            viewWidth = viewWidth,
            viewHeight = viewHeight,
            screenWidth = screenWidth,
            screenHeight = screenHeight,
            marginPx = marginPx,
            topInsetPx = topInsetPx,
            bottomInsetPx = bottomInsetPx
        )
    }
}
