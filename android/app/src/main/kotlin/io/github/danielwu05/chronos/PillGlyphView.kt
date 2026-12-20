package io.github.danielwu05.chronos

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.view.View

/**
 * Lightweight vector glyph renderer for the native Android pill overlay:
 * draws crisp rule/group icons, eye/hide icons, and status symbols without
 * external asset dependencies.
 */
class PillGlyphView(context: Context) : View(context) {
    enum class Mode {
        RULE_ICON,
        EYE_OPEN,
        EYE_HIDE
    }

    private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }
    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.FILL
    }
    private val rect = RectF()
    private val path = Path()

    var mode: Mode = Mode.RULE_ICON
        set(value) {
            if (field != value) {
                field = value
                invalidate()
            }
        }

    var iconKind: PillIconKind = PillIconKind.GAME
        set(value) {
            if (field != value) {
                field = value
                invalidate()
            }
        }

    var glyphColor: Int = android.graphics.Color.WHITE
        set(value) {
            if (field != value) {
                field = value
                invalidate()
            }
        }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return

        val s = minOf(w, h)
        val cx = w / 2f
        val cy = h / 2f
        strokePaint.color = glyphColor
        strokePaint.strokeWidth = (s * 0.11f).coerceAtLeast(1.6f)
        fillPaint.color = glyphColor

        when (mode) {
            Mode.EYE_OPEN -> drawEye(canvas, cx, cy, s, slashed = false)
            Mode.EYE_HIDE -> drawEye(canvas, cx, cy, s, slashed = true)
            Mode.RULE_ICON -> drawRuleIcon(canvas, cx, cy, s)
        }
    }

    private fun drawEye(canvas: Canvas, cx: Float, cy: Float, s: Float, slashed: Boolean) {
        val rx = s * 0.36f
        val ry = s * 0.22f
        path.reset()
        path.moveTo(cx - rx, cy)
        path.quadTo(cx, cy - ry * 1.4f, cx + rx, cy)
        path.quadTo(cx, cy + ry * 1.4f, cx - rx, cy)
        path.close()
        canvas.drawPath(path, strokePaint)
        canvas.drawCircle(cx, cy, s * 0.10f, fillPaint)
        if (slashed) {
            canvas.drawLine(
                cx - s * 0.30f,
                cy + s * 0.28f,
                cx + s * 0.30f,
                cy - s * 0.28f,
                strokePaint
            )
        }
    }

    private fun drawRuleIcon(canvas: Canvas, cx: Float, cy: Float, s: Float) {
        val r = s * 0.34f
        when (iconKind) {
            PillIconKind.GLOBE, PillIconKind.SHARE -> {
                canvas.drawCircle(cx, cy, r, strokePaint)
                canvas.drawLine(cx - r, cy, cx + r, cy, strokePaint)
                rect.set(cx - r * 0.48f, cy - r, cx + r * 0.48f, cy + r)
                canvas.drawOval(rect, strokePaint)
            }
            PillIconKind.STACK -> {
                val dx = r * 0.85f
                val dy = r * 0.34f
                path.reset()
                path.moveTo(cx, cy - r * 0.85f)
                path.lineTo(cx + dx, cy - dy)
                path.lineTo(cx, cy + r * 0.15f)
                path.lineTo(cx - dx, cy - dy)
                path.close()
                canvas.drawPath(path, strokePaint)
                canvas.drawLine(cx - dx, cy + dy * 0.4f, cx, cy + r * 0.55f, strokePaint)
                canvas.drawLine(cx, cy + r * 0.55f, cx + dx, cy + dy * 0.4f, strokePaint)
                canvas.drawLine(cx - dx, cy + r * 0.5f, cx, cy + r * 0.9f, strokePaint)
                canvas.drawLine(cx, cy + r * 0.9f, cx + dx, cy + r * 0.5f, strokePaint)
            }
            PillIconKind.SEARCH -> {
                val cr = r * 0.65f
                val ocx = cx - r * 0.16f
                val ocy = cy - r * 0.16f
                canvas.drawCircle(ocx, ocy, cr, strokePaint)
                canvas.drawLine(
                    ocx + cr * 0.7f,
                    ocy + cr * 0.7f,
                    cx + r * 0.9f,
                    cy + r * 0.9f,
                    strokePaint
                )
            }
            PillIconKind.FILM, PillIconKind.TV, PillIconKind.PLAY, PillIconKind.CAMERA -> {
                rect.set(cx - r, cy - r * 0.75f, cx + r, cy + r * 0.75f)
                canvas.drawRoundRect(rect, r * 0.25f, r * 0.25f, strokePaint)
                path.reset()
                path.moveTo(cx - r * 0.25f, cy - r * 0.35f)
                path.lineTo(cx + r * 0.42f, cy)
                path.lineTo(cx - r * 0.25f, cy + r * 0.35f)
                path.close()
                canvas.drawPath(path, fillPaint)
            }
            PillIconKind.GRADUATION, PillIconKind.BOOK, PillIconKind.BRAIN, PillIconKind.NEWS -> {
                rect.set(cx - r * 0.9f, cy - r * 0.7f, cx, cy + r * 0.7f)
                canvas.drawRoundRect(rect, r * 0.15f, r * 0.15f, strokePaint)
                rect.set(cx, cy - r * 0.7f, cx + r * 0.9f, cy + r * 0.7f)
                canvas.drawRoundRect(rect, r * 0.15f, r * 0.15f, strokePaint)
            }
            PillIconKind.CHAT, PillIconKind.PHONE -> {
                rect.set(cx - r, cy - r * 0.75f, cx + r, cy + r * 0.55f)
                canvas.drawRoundRect(rect, r * 0.35f, r * 0.35f, strokePaint)
                canvas.drawLine(cx - r * 0.3f, cy + r * 0.55f, cx - r * 0.65f, cy + r * 0.95f, strokePaint)
            }
            PillIconKind.MUSIC, PillIconKind.HEADPHONES -> {
                canvas.drawCircle(cx - r * 0.42f, cy + r * 0.48f, r * 0.26f, fillPaint)
                canvas.drawCircle(cx + r * 0.42f, cy + r * 0.32f, r * 0.26f, fillPaint)
                canvas.drawLine(cx - r * 0.18f, cy + r * 0.48f, cx - r * 0.18f, cy - r * 0.65f, strokePaint)
                canvas.drawLine(cx + r * 0.66f, cy + r * 0.32f, cx + r * 0.66f, cy - r * 0.8f, strokePaint)
                canvas.drawLine(cx - r * 0.18f, cy - r * 0.65f, cx + r * 0.66f, cy - r * 0.8f, strokePaint)
            }
            PillIconKind.BRIEFCASE, PillIconKind.DESKTOP, PillIconKind.TERMINAL, PillIconKind.CODE, PillIconKind.WRENCH -> {
                rect.set(cx - r, cy - r * 0.55f, cx + r, cy + r * 0.75f)
                canvas.drawRoundRect(rect, r * 0.2f, r * 0.2f, strokePaint)
                rect.set(cx - r * 0.42f, cy - r * 0.9f, cx + r * 0.42f, cy - r * 0.55f)
                canvas.drawRoundRect(rect, r * 0.15f, r * 0.15f, strokePaint)
            }
            PillIconKind.TIMER -> {
                canvas.drawCircle(cx, cy + r * 0.08f, r * 0.78f, strokePaint)
                canvas.drawLine(cx, cy + r * 0.08f, cx, cy - r * 0.38f, strokePaint)
                canvas.drawLine(cx, cy + r * 0.08f, cx + r * 0.35f, cy + r * 0.08f, strokePaint)
                canvas.drawLine(cx - r * 0.28f, cy - r * 0.92f, cx + r * 0.28f, cy - r * 0.92f, strokePaint)
            }
            PillIconKind.SHOPPING -> {
                rect.set(cx - r * 0.85f, cy - r * 0.35f, cx + r * 0.85f, cy + r * 0.82f)
                canvas.drawRoundRect(rect, r * 0.2f, r * 0.2f, strokePaint)
                rect.set(cx - r * 0.42f, cy - r * 0.9f, cx + r * 0.42f, cy - r * 0.1f)
                canvas.drawArc(rect, 180f, 180f, false, strokePaint)
            }
            PillIconKind.HEART -> {
                path.reset()
                path.moveTo(cx, cy + r * 0.8f)
                path.cubicTo(cx - r * 1.25f, cy + r * 0.1f, cx - r * 0.9f, cy - r * 0.95f, cx, cy - r * 0.28f)
                path.cubicTo(cx + r * 0.9f, cy - r * 0.95f, cx + r * 1.25f, cy + r * 0.1f, cx, cy + r * 0.8f)
                canvas.drawPath(path, strokePaint)
            }
            PillIconKind.PROHIBIT -> {
                canvas.drawCircle(cx, cy, r * 0.85f, strokePaint)
                canvas.drawLine(
                    cx - r * 0.58f,
                    cy + r * 0.58f,
                    cx + r * 0.58f,
                    cy - r * 0.58f,
                    strokePaint
                )
            }
            PillIconKind.SPARKLE, PillIconKind.CALCULATOR -> {
                path.reset()
                path.moveTo(cx, cy - r)
                path.lineTo(cx + r * 0.28f, cy - r * 0.28f)
                path.lineTo(cx + r, cy)
                path.lineTo(cx + r * 0.28f, cy + r * 0.28f)
                path.lineTo(cx, cy + r)
                path.lineTo(cx - r * 0.28f, cy + r * 0.28f)
                path.lineTo(cx - r, cy)
                path.lineTo(cx - r * 0.28f, cy - r * 0.28f)
                path.close()
                canvas.drawPath(path, strokePaint)
            }
            PillIconKind.GAME, PillIconKind.ALIEN, PillIconKind.DICE, PillIconKind.ROBOT, PillIconKind.PUZZLE -> {
                rect.set(cx - r, cy - r * 0.62f, cx + r, cy + r * 0.62f)
                canvas.drawRoundRect(rect, r * 0.52f, r * 0.52f, strokePaint)
                // D-pad on left
                canvas.drawLine(cx - r * 0.55f, cy, cx - r * 0.25f, cy, strokePaint)
                canvas.drawLine(cx - r * 0.40f, cy - r * 0.15f, cx - r * 0.40f, cy + r * 0.15f, strokePaint)
                // Action buttons on right
                canvas.drawCircle(cx + r * 0.42f, cy - r * 0.14f, r * 0.11f, fillPaint)
                canvas.drawCircle(cx + r * 0.26f, cy + r * 0.14f, r * 0.11f, fillPaint)
            }
        }
    }
}
