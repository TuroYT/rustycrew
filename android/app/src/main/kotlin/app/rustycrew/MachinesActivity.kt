package app.rustycrew

import android.Manifest
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.text.InputType
import android.view.View
import android.view.inputmethod.EditorInfo
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import app.rustycrew.core.Core
import app.rustycrew.core.CoreException
import app.rustycrew.core.Machine
import app.rustycrew.core.PairingLink
import app.rustycrew.core.readPairingLink
import kotlinx.coroutines.CompletableDeferred

/** The approved machines, and the way to add one. */
class MachinesActivity : Screen() {
    private lateinit var heading: TextView
    private lateinit var list: LinearLayout
    private lateinit var address: EditText
    private lateinit var code: EditText
    private lateinit var pair: Button
    private var permission: CompletableDeferred<Unit>? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val column = column()
        heading = title(getString(R.string.machines))
        column.add(heading)
        list = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        column.add(list)
        buildForm(column)
        takeLink(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        takeLink(intent)
    }

    override fun onStart() {
        super.onStart()
        act { showMachines(core().machines()) }
    }

    private fun buildForm(column: LinearLayout) {
        column.add(title(getString(R.string.add_machine)), above = 16)
        column.add(text(getString(R.string.no_machine), 14f, R.color.muted_foreground))
        column.add(command(), above = 12)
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
        pair = primaryButton(R.string.pair, ::submit)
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
        for (machine in machines) list.add(row(machine), above = 8)
    }

    private fun row(machine: Machine): View = LinearLayout(this).apply {
        orientation = LinearLayout.VERTICAL
        background = pressable(outline())
        setPadding(dp(16), dp(12), dp(16), dp(12))
        addView(text(machine.name))
        addView(text(machine.addresses.first(), 14f, R.color.muted_foreground))
        setOnClickListener { open(machine) }
        accessibilityDelegate = asButton
    }

    private fun open(machine: Machine) = act {
        allowLocalNetwork(machine.addresses)
        startActivity(MachineActivity.intent(this, machine))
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
        pair.setText(R.string.pairing)
        try {
            val warning = getString(R.string.pair_warning, link.address)
            if (!ask(getString(R.string.pair_question), warning, R.string.pair)) return
            allowLocalNetwork(listOf(link.address))
            val machine = pairOrReplace(link) ?: return
            address.text.clear()
            code.text.clear()
            showMachines(core().machines())
            val paired = getString(R.string.paired, machine.name)
            Toast.makeText(this, paired, Toast.LENGTH_LONG).show()
        } finally {
            pair.isEnabled = true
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

    /** Says why first. A refusal is not the end: the machine may also be on Tailscale. */
    private suspend fun allowLocalNetwork(addresses: List<String>) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.CINNAMON_BUN) return
        if (!needsLocalNetwork(addresses)) return
        val reason = getString(R.string.local_network_reason, addresses.first())
        val title = getString(R.string.local_network)
        if (!ask(title, reason, R.string.continue_action)) return
        val answered = CompletableDeferred<Unit>().also { permission = it }
        requestPermissions(arrayOf(Manifest.permission.ACCESS_LOCAL_NETWORK), LOCAL_NETWORK_REQUEST)
        answered.await()
    }

    override fun onRequestPermissionsResult(request: Int, names: Array<String>, results: IntArray) {
        super.onRequestPermissionsResult(request, names, results)
        if (request == LOCAL_NETWORK_REQUEST) permission?.complete(Unit)
    }

    private suspend fun core(): Core = (application as RustyCrewApp).core.await()
}
