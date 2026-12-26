package app.rustycrew

import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.text.InputType
import android.view.Gravity
import android.view.View
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.view.inputmethod.EditorInfo
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import app.rustycrew.core.CoreException
import app.rustycrew.core.Forgotten
import app.rustycrew.core.Machine
import app.rustycrew.core.PairingLink
import app.rustycrew.core.readPairingLink
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

private const val MACHINE = "machine"

/** The approved machines, and the way to add one. */
class MachinesActivity : Screen() {
    private lateinit var heading: TextView
    private lateinit var list: LinearLayout
    private lateinit var update: Button
    private lateinit var updateNote: TextView
    private lateinit var address: EditText
    private lateinit var code: EditText
    private lateinit var pair: Button
    private lateinit var scan: Button

    /** Looking where the machines answer. */
    private var looking: Job? = null
    private val scanner = registerForActivityResult(ScanActivity.Contract) { link ->
        if (link != null) act { pairWith(readPairingLink(link)) }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val column = column()
        update = primaryButton(R.string.update) { act { app.updates.install(this) } }
        updateNote = text("", 14f, R.color.muted_foreground)
        updateNote.accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
        column.add(update)
        column.add(updateNote)
        showUpdate(app.updates.state.value)
        scope.launch { app.updates.state.collect(::showUpdate) }
        heading = title(getString(R.string.machines))
        column.add(heading)
        list = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        column.add(list)
        buildForm(column)
        if (savedInstanceState == null && intent.action == Intent.ACTION_MAIN) openLast()
        takeLink(intent)
        takeMachine(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        takeLink(intent)
        takeMachine(intent)
    }

    override fun onStart() {
        super.onStart()
        act { showMachines(core().machines()) }
    }

    override fun onStop() {
        looking?.cancel()
        super.onStop()
    }

    /** From the launcher, the app goes on where it was. Back shows this list. */
    private fun openLast() = act {
        val last = lastMachine() ?: return@act
        core().machines().find { it.id == last }?.let { startActivity(MachineActivity.intent(this, it)) }
    }

    /** Another screen of the app wants this machine open over the list. */
    private fun takeMachine(intent: Intent) {
        val id = intent.getStringExtra(MACHINE) ?: return
        setIntent(Intent(this, javaClass))
        act { core().machines().find { it.id == id }?.let(::open) }
    }

    private fun showUpdate(state: UpdateState) {
        val version = state.update?.version
        update.visibility = if (version == null) View.GONE else View.VISIBLE
        update.isEnabled = state.step == Step.Idle
        update.text = when (val step = state.step) {
            is Step.Loading -> getString(R.string.update_loading, step.percent)
            Step.Installing -> getString(R.string.update_installing)
            Step.Idle, Step.Checking -> getString(R.string.update, version)
        }
        updateNote.text = state.note
        updateNote.visibility = if (state.note.isEmpty()) View.GONE else View.VISIBLE
    }

    private fun buildForm(column: LinearLayout) {
        column.add(title(getString(R.string.add_machine)), above = 16)
        column.add(text(getString(R.string.no_machine), 14f, R.color.muted_foreground))
        column.add(command(), above = 12)
        scan = primaryButton(R.string.scan) { scanner.launch(Unit) }
        column.add(scan, above = 16)
        address = field(R.string.address_hint, InputType.TYPE_TEXT_VARIATION_URI)
        address.imeOptions = EditorInfo.IME_ACTION_NEXT
        column.addField(R.string.address, address)
        val capitals = InputType.TYPE_TEXT_FLAG_CAP_CHARACTERS or
            InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS or
            InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
        code = field(R.string.code_hint, capitals)
        code.imeOptions = EditorInfo.IME_ACTION_GO or EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
        // The code works once and for a few minutes: it is not kept with the screen.
        code.isSaveEnabled = false
        code.setOnEditorActionListener { _, action, _ ->
            (action == EditorInfo.IME_ACTION_GO).also { if (it) submit() }
        }
        column.addField(R.string.code, code)
        pair = outlineButton(R.string.pair, ::submit)
        column.add(pair, above = 16)
    }

    private fun command() = text(getString(R.string.pair_command), 14f).apply {
        typeface = android.graphics.Typeface.MONOSPACE
        setTextIsSelectable(true)
        background = outline()
        setPadding(dp(12), dp(10), dp(12), dp(10))
    }

    private fun field(hint: Int, kind: Int) = EditText(this).apply {
        id = View.generateViewId()
        setHint(hint)
        inputType = InputType.TYPE_CLASS_TEXT or kind
        isSingleLine = true
        textSize = 16f
        minHeight = dp(48)
        setTextColor(getColor(R.color.foreground))
        setHintTextColor(getColor(R.color.muted_foreground))
        background = outline()
        setPadding(dp(12), 0, dp(12), 0)
    }

    private fun LinearLayout.addField(label: Int, field: EditText) {
        val name = text(getString(label), 14f).apply { labelFor = field.id }
        add(name, above = 16)
        add(field, above = 6)
    }

    private fun showMachines(machines: List<Machine>) {
        heading.visibility = if (machines.isEmpty()) View.GONE else View.VISIBLE
        list.removeAllViews()
        looking?.cancel()
        looking = scope.launch {
            for (machine in machines) {
                val place = text(machine.addresses.first(), 14f, R.color.muted_foreground)
                list.add(row(machine, place), above = 8)
                if (!needsLocalNetwork(machine.addresses)) launch { look(machine, place) }
            }
        }
    }

    /** Says where a machine answers now, or that it does not. */
    private suspend fun look(machine: Machine, place: TextView) {
        place.text = try {
            getString(R.string.answers, core().route(machine.id))
        } catch (error: CoreException) {
            if (error is CoreException.Unreachable) getString(R.string.silent) else error.message
        }
    }

    private fun row(machine: Machine, place: TextView): View = LinearLayout(this).apply {
        gravity = Gravity.CENTER_VERTICAL
        background = outline()
        val main = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            background = pressable(outline())
            setPadding(dp(16), dp(12), dp(16), dp(12))
            addView(text(machine.name))
            addView(place)
            setOnClickListener { open(machine) }
            accessibilityDelegate = asButton
        }
        addView(main, LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f))
        val forget = quietButton(R.string.forget) { askToForget(machine) }
        forget.contentDescription = getString(R.string.forget_question, machine.name)
        addView(forget, LinearLayout.LayoutParams(WRAP_CONTENT, MATCH_PARENT))
    }

    private fun open(machine: Machine) = act {
        allowLocalNetwork(machine.addresses)
        startActivity(MachineActivity.intent(this, machine))
    }

    private fun askToForget(machine: Machine) = act {
        val title = getString(R.string.forget_question, machine.name)
        if (!ask(title, getString(R.string.forget_warning), R.string.forget)) return@act
        val forgotten = core().forget(machine.id)
        showMachines(core().machines())
        if (forgotten == Forgotten.ONLY_HERE) {
            val detail = getString(R.string.still_listed_detail, machine.name)
            say(getString(R.string.still_listed), detail)
        }
    }

    /** A link is shown before anything is sent: any app or page can make one. */
    private fun takeLink(intent: Intent) {
        val data = intent.data ?: return
        // Not again after a rotation, and not kept among the recent apps.
        setIntent(Intent(this, javaClass))
        act {
            core()
            pairWith(readPairingLink(data.toString()))
        }
    }

    private fun submit() {
        address.error = getString(R.string.missing_address).takeIf { address.text.isBlank() }
        code.error = getString(R.string.missing_code).takeIf { code.text.isBlank() }
        // Android shows the words of an error only beside the field that has the focus.
        val wrong = listOf(address, code).firstOrNull { it.error != null }
        if (wrong != null) {
            wrong.requestFocus()
            return
        }
        act {
            core()
            pairWith(PairingLink(address.text.toString().trim(), code.text.toString()))
        }
    }

    private suspend fun pairWith(link: PairingLink) {
        if (!pair.isEnabled) return
        pair.isEnabled = false
        scan.isEnabled = false
        pair.setText(R.string.pairing)
        try {
            val warning = getString(R.string.pair_warning, link.address)
            if (!ask(getString(R.string.pair_question), warning, R.string.pair)) return
            allowLocalNetwork(listOf(link.address))
            val machine = pairOrReplace(link) ?: return
            address.text.clear()
            code.text.clear()
            val paired = getString(R.string.paired, machine.name)
            Toast.makeText(this, paired, Toast.LENGTH_LONG).show()
            startActivity(MachineActivity.intent(this, machine))
        } finally {
            pair.isEnabled = true
            scan.isEnabled = true
            pair.setText(R.string.pair)
        }
    }

    private suspend fun pairOrReplace(link: PairingLink): Machine? = try {
        core().pair(link, replace = false)
    } catch (known: CoreException.AlreadyPaired) {
        val warning = getString(R.string.replace_warning, known.message)
        if (ask(getString(R.string.replace_question), warning, R.string.replace)) {
            core().pair(link, replace = true)
        } else {
            null
        }
    }

    companion object {
        /** The list, with `machine` open over it when there is one. */
        fun intent(context: Context, machine: Machine? = null): Intent =
            Intent(context, MachinesActivity::class.java)
                .putExtra(MACHINE, machine?.id)
                .addFlags(TO_THE_APP)
    }
}
