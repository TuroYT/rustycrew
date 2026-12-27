package app.rustycrew

import android.content.Context
import android.content.Intent
import android.graphics.Rect
import android.net.ConnectivityManager
import android.net.Network
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.text.InputType
import android.text.format.DateUtils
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
import androidx.core.view.isNotEmpty
import androidx.core.view.isVisible
import app.rustycrew.core.ConnectAccount
import app.rustycrew.core.ConnectMachine
import app.rustycrew.core.CoreException
import app.rustycrew.core.Forgotten
import app.rustycrew.core.Machine
import app.rustycrew.core.PairingLink
import app.rustycrew.core.RouteKind
import app.rustycrew.core.isThisPhone
import app.rustycrew.core.readPairingLink
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

private const val MACHINE = "machine"
private const val THREAD = "thread"

/** Between two questions to a Connect server that does not answer. */
private const val RETRY_MS = 5_000L

/** What is known of the Connect server. `machines` is null until it has answered. */
private data class Behind(
    val account: ConnectAccount? = null,
    val machines: List<ConnectMachine>? = null,
    val problem: String? = null,
)

/** The approved machines, those of the Connect server, and the way to add one. */
class MachinesActivity : Screen() {
    private lateinit var heading: TextView
    private lateinit var list: LinearLayout
    private lateinit var update: Button
    private lateinit var updateNote: TextView
    private lateinit var check: Button
    private lateinit var checkNote: TextView

    /** What the update did when it was last drawn. */
    private var step: Step = Step.Idle

    private lateinit var address: EditText
    private lateinit var code: EditText
    private lateinit var pair: Button
    private lateinit var scan: Button

    private lateinit var connectList: LinearLayout

    /** The approved machines, each with the line that says where it is. */
    private var rows = emptyList<Pair<Machine, TextView>>()
    private var connect = Behind()

    /** Looking where the machines answer. */
    private var looking: Job? = null

    /** Listening to the Connect server. */
    private var following: Job? = null
    private var signingIn: CompletableDeferred<Boolean>? = null
    private val signIn = registerForActivityResult(ConnectActivity.Contract) { isDone ->
        signingIn?.complete(isDone)
    }
    private val network = object : ConnectivityManager.NetworkCallback() {
        // Called once at the start too, for the network that is there.
        override fun onAvailable(network: Network) {
            follow()
            look()
        }
    }
    private val scanner = registerForActivityResult(ScanActivity.Contract) { link ->
        if (link != null) act { pairWithLink(link) }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val column = column()
        update = primaryButton(R.string.update) { act { app.updates.install(this) } }
        updateNote = updateNote()
        column.add(update)
        column.add(updateNote, above = 8)
        heading = title(getString(R.string.machines))
        column.add(heading)
        list = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        column.add(list)
        connectList = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        column.add(connectList)
        buildForm(column)
        check = quietButton(R.string.check) { app.updates.check() }
        checkNote = updateNote()
        column.add(check, above = 24)
        column.add(checkNote, above = 8)
        showUpdate(app.updates.state.value)
        scope.launch { app.updates.state.collect(::showUpdate) }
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
        follow()
        getSystemService(ConnectivityManager::class.java)
            .registerDefaultNetworkCallback(network, Handler(Looper.getMainLooper()))
    }

    override fun onStop() {
        getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(network)
        looking?.cancel()
        following?.cancel()
        super.onStop()
    }

    /** From the launcher, the app goes on where it was. Back shows this list. */
    private fun openLast() = act {
        val last = lastMachine() ?: return@act
        core().machines().find { it.id == last }?.let { startActivity(MachineActivity.intent(this, it.id)) }
    }

    /** Another screen of the app wants this machine open over the list. */
    private fun takeMachine(intent: Intent) {
        val id = intent.getStringExtra(MACHINE) ?: return
        val thread = intent.getStringExtra(THREAD)
        setIntent(Intent(this, javaClass))
        act { core().machines().find { it.id == id }?.let { open(it, thread) } }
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
        updateNote.show(state.note.takeIf { version != null })
        check.visibility = if (version == null) View.VISIBLE else View.GONE
        check.isEnabled = state.step == Step.Idle
        checkNote.show(state.note.takeIf { version == null })
        // The answer may be out of sight: the button for an update is above the list, the question below it.
        val hasEnded = step != Step.Idle && state.step == Step.Idle
        step = state.step
        if (hasEnded) listOf(updateNote, checkNote, update).find { it.isVisible }?.bringIntoView()
    }

    private fun updateNote() = text("", 14f, R.color.muted_foreground).apply {
        accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
    }

    private fun TextView.show(note: String?) {
        text = note
        visibility = if (note.isNullOrEmpty()) View.GONE else View.VISIBLE
    }

    /** Once it has its place on the screen. */
    private fun View.bringIntoView() {
        post { requestRectangleOnScreen(Rect(0, 0, width, height)) }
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
        code = codeField()
        code.setOnEditorActionListener { _, action, _ ->
            (action == EditorInfo.IME_ACTION_GO).also { if (it) submit() }
        }
        column.addField(R.string.code, code)
        pair = outlineButton(R.string.pair, ::submit)
        column.add(pair, above = 16)
    }

    private fun codeField(): EditText {
        val capitals = InputType.TYPE_TEXT_FLAG_CAP_CHARACTERS or
            InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS or
            InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
        return field(R.string.code_hint, capitals).apply {
            imeOptions = EditorInfo.IME_ACTION_GO or EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
            // The code works once and for a few minutes: it is not kept with the screen.
            isSaveEnabled = false
        }
    }

    private fun command() = text(getString(R.string.pair_command), 14f).apply {
        typeface = resources.getFont(R.font.mono)
        setTextIsSelectable(true)
        background = outline()
        setPadding(dp(12), dp(10), dp(12), dp(10))
    }

    private fun showMachines(machines: List<Machine>) {
        heading.visibility = if (machines.isEmpty()) View.GONE else View.VISIBLE
        list.removeAllViews()
        rows = machines.map { machine ->
            val place = text(getString(R.string.looking), 14f, R.color.muted_foreground)
            list.add(row(machine, place), above = 8)
            machine to place
        }
        look()
    }

    /** Says where each machine answers now, or that it does not. */
    private fun look() {
        looking?.cancel()
        looking = scope.launch {
            for ((machine, place) in rows) launch { place.text = whereabouts(machine) }
        }
    }

    private suspend fun whereabouts(machine: Machine): String {
        val behind = connect.machines?.find { it.approved == machine.id }
        // Without the permission its own addresses look as if nothing answered.
        if (behind == null && needsLocalNetwork(machine.addresses)) return machine.addresses.first()
        return try {
            val route = core().route(machine.id)
            val address = route.address.takeIf { route.kind != RouteKind.CONNECT }
            listOfNotNull(words(route.kind), address).joinToString(", ")
        } catch (error: CoreException) {
            when (error) {
                is CoreException.Unreachable,
                is CoreException.Offline,
                is CoreException.ConnectUnreachable,
                is CoreException.SignedOut,
                -> if (behind == null || behind.online) getString(R.string.silent) else offline(behind)
                // Said once, below, and not for every machine.
                is CoreException.NotConnect ->
                    if (connect.problem == null) error.message.orEmpty() else getString(R.string.silent)
                else -> error.message.orEmpty()
            }
        }
    }

    private fun offline(machine: ConnectMachine): String {
        val seen = machine.lastSeenAt ?: return getString(R.string.never_online)
        // Also when the clock of the phone is behind the one of the server.
        val isRecent = System.currentTimeMillis() - seen < DateUtils.MINUTE_IN_MILLIS
        if (isRecent) return getString(R.string.offline_now)
        return getString(R.string.offline, DateUtils.getRelativeTimeSpanString(seen))
    }

    // The Connect server

    /** Shows the machines there and what changes, until the screen goes. */
    private fun follow() {
        following?.cancel()
        following = scope.launch {
            var tag = ""
            while (true) {
                val account = core().connectAccount()
                if (account?.signedIn != true) return@launch showConnect(Behind(account))
                if (connect.account != account) showConnect(Behind(account))
                try {
                    val next = core().connectMachines(tag)
                    tag = next.tag
                    showConnect(Behind(account, next.machines))
                } catch (error: CoreException) {
                    // The next round says that the session has ended.
                    if (error is CoreException.SignedOut) continue
                    tag = ""
                    showConnect(connect.copy(problem = error.message))
                    delay(RETRY_MS)
                }
            }
        }
    }

    private fun showConnect(next: Behind) {
        if (next == connect && connectList.isNotEmpty()) return
        val changed = next.machines != connect.machines || (next.problem == null) != (connect.problem == null)
        connect = next
        connectList.removeAllViews()
        connectList.add(title(getString(R.string.connect)), above = 16)
        val account = next.account
        when {
            account?.signedIn == true -> showAccount(account, next)
            account?.ended == true -> {
                connectList.add(note(getString(R.string.connect_ended, account.address)))
                val button = primaryButton(R.string.sign_in_again) { signIn.launch(SignIn(account.address)) }
                connectList.add(button, above = 12)
            }
            else -> {
                connectList.add(note(getString(R.string.connect_about)))
                val button = outlineButton(R.string.connect_sign_in) {
                    signIn.launch(SignIn(account?.address.orEmpty()))
                }
                connectList.add(button, above = 12)
            }
        }
        if (changed) look()
    }

    private fun showAccount(account: ConnectAccount, behind: Behind) {
        val who = getString(R.string.signed_in_as, account.name, account.address)
        val open = quietButton(R.string.account) { signIn.launch(SignIn(account.address)) }
        connectList.add(note(who))
        behind.problem?.let { connectList.add(note(it), above = 8) }
        val others = behind.machines?.filter { it.approved == null }.orEmpty()
        if (others.isNotEmpty()) connectList.add(note(getString(R.string.connect_others)), above = 12)
        for (machine in others) connectList.add(stranger(machine), above = 8)
        if (behind.machines?.isEmpty() == true) {
            connectList.add(note(getString(R.string.connect_empty, account.address)), above = 12)
        }
        connectList.add(open, above = 12)
    }

    private fun note(words: String) = text(words, 14f, R.color.muted_foreground)

    /** A machine of the account that has not approved this phone. */
    private fun stranger(machine: ConnectMachine) = LinearLayout(this).apply {
        orientation = LinearLayout.VERTICAL
        background = pressable(outline())
        setPadding(dp(16), dp(12), dp(16), dp(12))
        addView(text(machine.title))
        addView(note(if (machine.online) getString(R.string.not_paired) else offline(machine)))
        setOnClickListener { act { pairBehind(machine) } }
        accessibilityDelegate = asButton
    }

    private suspend fun pairBehind(machine: ConnectMachine) {
        val server = connect.account?.address ?: return
        val code = codeField()
        val detail = getString(R.string.connect_code, getString(R.string.pair_command))
        if (!ask(getString(R.string.connect_pair, machine.title), detail, R.string.pair, code)) return
        if (code.text.isBlank()) return say(getString(R.string.failed), getString(R.string.missing_code))
        pairWith(PairingLink(server, code.text.toString(), machine.id), isAsked = true)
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

    private fun open(machine: Machine, thread: String? = null) = act {
        allowLocalNetwork(machine.addresses)
        startActivity(MachineActivity.intent(this, machine.id, thread))
    }

    private fun askToForget(machine: Machine) = act {
        val title = getString(R.string.forget_question, machine.name)
        if (!ask(title, getString(R.string.forget_warning), R.string.forget)) return@act
        val forgotten = core().forget(machine.id)
        showMachines(core().machines())
        follow()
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
        act { pairWithLink(data.toString()) }
    }

    private suspend fun pairWithLink(text: String) {
        core()
        val link = readPairingLink(text)
        // No machine runs here, but another app can listen here for a password.
        if (!BuildConfig.DEBUG && isThisPhone(link.address)) {
            return say(getString(R.string.failed), getString(R.string.link_to_phone, link.address))
        }
        pairWith(link)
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
            pairWith(PairingLink(address.text.toString().trim(), code.text.toString(), machine = null))
        }
    }

    private suspend fun pairWith(link: PairingLink, isAsked: Boolean = false) {
        if (!pair.isEnabled) return
        pair.isEnabled = false
        scan.isEnabled = false
        pair.setText(R.string.pairing)
        try {
            val warning = getString(R.string.pair_warning, link.address)
            if (!isAsked && !ask(getString(R.string.pair_question), warning, R.string.pair)) return
            allowLocalNetwork(listOf(link.address))
            val machine = pairSignedIn(link) ?: return
            address.text.clear()
            code.text.clear()
            val paired = getString(R.string.paired, machine.name)
            Toast.makeText(this, paired, Toast.LENGTH_LONG).show()
            startActivity(MachineActivity.intent(this, machine.id))
        } finally {
            pair.isEnabled = true
            scan.isEnabled = true
            pair.setText(R.string.pair)
        }
    }

    /** A machine behind a Connect server needs a session there first. */
    private suspend fun pairSignedIn(link: PairingLink): Machine? = try {
        pairOrReplace(link)
    } catch (error: CoreException) {
        val isSession = error is CoreException.NeedsConnect || error is CoreException.SignedOut
        if (!isSession) throw error
        val isDone = CompletableDeferred<Boolean>().also { signingIn = it }
        signIn.launch(SignIn(link.address, isNamed = true))
        if (isDone.await()) pairOrReplace(link) else null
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
        /** The list, with `machine` open over it when there is one, at `thread` if it is given. */
        fun intent(context: Context, machine: String? = null, thread: String? = null): Intent =
            Intent(context, MachinesActivity::class.java)
                .putExtra(MACHINE, machine)
                .putExtra(THREAD, thread)
                .addFlags(TO_THE_APP)
    }
}
