package app.rustycrew

import android.graphics.Typeface
import android.os.Bundle
import android.text.SpannableStringBuilder
import android.text.Spanned
import android.text.style.BackgroundColorSpan
import android.view.View
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import app.rustycrew.core.Answered
import app.rustycrew.core.visibleText
import kotlinx.coroutines.launch

/** A touch meant for what was here before does not approve anything. */
private const val ARMED_AFTER_MS = 700L

/** Shows a whole command, then the one button that lets it run, once. */
class ApproveActivity : Screen() {
    private lateinit var column: LinearLayout
    private lateinit var approve: Button
    private var isSending = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val asked = Asked.of(intent) ?: return finish()
        // Nothing of another app may cover a part of the command.
        window.setHideOverlayWindows(true)
        column = column()
        column.add(title(getString(R.string.approve_question)))
        column.addPart(R.string.approve_machine, text(asked.machineName))
        column.addPart(R.string.approve_thread, text(asked.title))
        column.addPart(R.string.approve_folder, exact(asked.folder))
        column.addPart(R.string.approve_command, exact(asked.command))
        asked.reason?.let { column.addPart(R.string.approve_reason, exact(it)) }
        // Below all of it: whoever reaches the button has passed the end of the command.
        approve = primaryButton(R.string.approve) { send(asked) }
        approve.isEnabled = false
        column.add(approve, above = 24)
    }

    override fun onResume() {
        super.onResume()
        if (!::approve.isInitialized) return
        approve.isEnabled = false
        approve.postDelayed({ approve.isEnabled = !isSending }, ARMED_AFTER_MS)
    }

    private fun send(asked: Asked) {
        isSending = true
        approve.isEnabled = false
        approve.setText(R.string.approving)
        scope.launch {
            val answered = app.answers.give(asked, allow = true)
            if (answered == Answered.Given) {
                Toast.makeText(this@ApproveActivity, R.string.approved, Toast.LENGTH_SHORT).show()
                return@launch finish()
            }
            column.removeView(approve)
            val problem = text(words(answered))
            problem.accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
            column.add(problem, above = 24)
            column.add(
                outlineButton(R.string.open) {
                    startActivity(NoticeActivity.intent(this@ApproveActivity, asked.machine, asked.thread))
                    finish()
                },
                above = 12,
            )
        }
    }

    private fun LinearLayout.addPart(name: Int, value: TextView) {
        add(text(getString(name), 14f, R.color.muted_foreground), above = 16)
        add(value, above = 4)
    }

    /** With the codes of the characters that a screen does not show. */
    private fun exact(text: String): TextView {
        val shown = SpannableStringBuilder()
        for (part in visibleText(text)) {
            val start = shown.length
            shown.append(part.text)
            if (part.isCode) {
                val mark = BackgroundColorSpan(getColor(R.color.pressed))
                shown.setSpan(mark, start, shown.length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            }
        }
        return text("").apply {
            setText(shown)
            typeface = Typeface.MONOSPACE
            textDirection = View.TEXT_DIRECTION_LTR
            setTextIsSelectable(true)
        }
    }
}
