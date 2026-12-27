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
    private var isInFront = false
    private val arm = Runnable { approve.isEnabled = !isSending }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val asked = Asked.of(intent) ?: return finish()
        column = column()
        column.add(title(getString(R.string.approve_question)))
        column.addPart(R.string.approve_machine, text(asked.machineName))
        column.addPart(R.string.approve_thread, text(asked.title))
        asked.reason?.let { column.addPart(R.string.approve_reason, saying(it)) }
        column.addPart(R.string.approve_folder, exact(asked.folder))
        val command = exact(asked.command).apply {
            background = outline()
            setPadding(dp(12), dp(10), dp(12), dp(10))
        }
        column.addPart(R.string.approve_command, command)
        // Right below the command: nothing that the agent writes about it stands between them.
        approve = primaryButton(R.string.approve) { send(asked) }
        approve.isEnabled = false
        column.add(approve, above = 24)
        scope.launch { app.lock.locked.collect { armLater(hasWindowFocus()) } }
    }

    override fun onResume() {
        super.onResume()
        isInFront = true
        armLater(hasWindowFocus())
    }

    override fun onPause() {
        isInFront = false
        armLater(hasFocus = false)
        super.onPause()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        armLater(hasFocus)
    }

    /** Counts from the moment the command can be seen, each time anew. */
    private fun armLater(hasFocus: Boolean) {
        if (!::approve.isInitialized) return
        approve.removeCallbacks(arm)
        approve.isEnabled = false
        val isSeen = isInFront && hasFocus && !app.lock.locked.value
        if (isSeen) approve.postDelayed(arm, ARMED_AFTER_MS)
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

    private fun LinearLayout.addPart(name: Int, value: View) {
        add(text(getString(name), 14f, R.color.muted_foreground), above = 16)
        add(value, above = 4)
    }

    /** Words of the agent, which must not look like a part of this screen. */
    private fun saying(words: String) = LinearLayout(this).apply {
        val bar = View(context).apply { setBackgroundColor(getColor(R.color.muted_foreground)) }
        addView(bar, LinearLayout.LayoutParams(dp(3), LinearLayout.LayoutParams.MATCH_PARENT))
        val said = exact(words).apply {
            setTypeface(resources.getFont(R.font.sans), Typeface.ITALIC)
            setTextColor(getColor(R.color.muted_foreground))
            setPadding(dp(12), 0, 0, 0)
        }
        addView(said, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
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
            typeface = resources.getFont(R.font.mono)
            textDirection = View.TEXT_DIRECTION_LTR
            setTextIsSelectable(true)
        }
    }
}
