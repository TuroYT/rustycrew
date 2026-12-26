package app.rustycrew

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.text.InputType
import android.view.View
import android.view.inputmethod.EditorInfo
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContract
import androidx.core.net.toUri
import app.rustycrew.core.ConnectAccount
import app.rustycrew.core.CoreException
import app.rustycrew.core.SignedIn

private const val ADDRESS = "address"
private const val IS_NAMED = "is_named"

/** `isNamed`: a link, a code or a typed address leads there, and not the account of this phone. */
class SignIn(val address: String, val isNamed: Boolean = false)

/** The user's own Connect server: signing in to it and out of it. */
class ConnectActivity : Screen() {
    private lateinit var content: LinearLayout
    private lateinit var address: EditText
    private lateinit var name: EditText
    private lateinit var password: EditText
    private lateinit var enter: Button

    /** The server that somebody else may have chosen. It cannot be changed here. */
    private var named: String? = null
    private val server get() = named ?: address.text.toString().trim()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        content = column()
        act { show(core().connectAccount()) }
    }

    /** `account` is also there after its session has ended, to sign in again. */
    private fun show(account: ConnectAccount?) {
        val wanted = intent.getStringExtra(ADDRESS).orEmpty().ifEmpty { account?.address.orEmpty() }
        content.removeAllViews()
        content.add(title(getString(R.string.connect)))
        if (account?.signedIn == true && account.address == wanted) {
            showAccount(account)
        } else {
            val isStranger = intent.getBooleanExtra(IS_NAMED, false) && account?.address != wanted
            named = wanted.takeIf { isStranger }
            showForm(wanted, account)
        }
    }

    private fun showAccount(account: ConnectAccount) {
        content.add(text(getString(R.string.signed_in_as, account.name, account.address)))
        content.add(note(R.string.account_detail), above = 8)
        content.add(outlineButton(R.string.open_server) { openServer(account.address) }, above = 20)
        content.add(quietButton(R.string.sign_out) { signOut(account) }, above = 12)
    }

    private fun showForm(wanted: String, account: ConnectAccount?) {
        val isStranger = named != null
        content.add(note(R.string.connect_about))
        address = field(R.string.server_hint, InputType.TYPE_TEXT_VARIATION_URI)
        address.imeOptions = EditorInfo.IME_ACTION_NEXT
        address.setText(wanted)
        if (isStranger) showStranger(wanted, account) else content.addField(R.string.server, address)
        name = field(R.string.account_name_hint, InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS)
        name.imeOptions = EditorInfo.IME_ACTION_NEXT
        if (!isStranger) name.setText(account?.name.orEmpty())
        content.addField(R.string.account_name, name)
        password = field(R.string.password, InputType.TYPE_TEXT_VARIATION_PASSWORD)
        password.imeOptions = EditorInfo.IME_ACTION_GO
        password.isSaveEnabled = false
        password.setOnEditorActionListener { _, action, _ ->
            (action == EditorInfo.IME_ACTION_GO).also { if (it) submit() }
        }
        content.addField(R.string.password, password)
        if (isStranger) {
            // A password manager knows this app, not the server: it would offer the wrong one.
            for (field in listOf(name, password)) {
                field.importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO
            }
        } else {
            name.setAutofillHints(View.AUTOFILL_HINT_USERNAME)
            password.setAutofillHints(View.AUTOFILL_HINT_PASSWORD)
        }
        enter = primaryButton(R.string.sign_in, ::submit)
        content.add(enter, above = 20)
        content.add(quietButton(R.string.forgotten, ::explainReset), above = 12)
        listOf(address, name, password).first { it.text.isEmpty() }.requestFocus()
    }

    /** Says whose server it is not, before a password is typed for it. */
    private fun showStranger(wanted: String, account: ConnectAccount?) {
        content.add(text(getString(R.string.server), 14f), above = 16)
        content.add(text(wanted, 18f).apply { textDirection = View.TEXT_DIRECTION_LTR }, above = 6)
        val warning = account?.let { getString(R.string.other_server_warning, it.address) }
            ?: getString(R.string.new_server_warning)
        content.add(text(warning), above = 8)
    }

    private fun note(words: Int) = text(getString(words), 14f, R.color.muted_foreground)

    private fun submit() {
        if (!enter.isEnabled) return
        address.error = getString(R.string.missing_server).takeIf { server.isEmpty() }
        name.error = getString(R.string.missing_name).takeIf { name.text.isBlank() }
        password.error = getString(R.string.missing_password).takeIf { password.text.isEmpty() }
        // Android shows the words of an error only beside the field that has the focus.
        val wrong = listOf(address, name, password).firstOrNull { it.error != null }
        if (wrong != null) {
            wrong.requestFocus()
            return
        }
        act { signIn() }
    }

    private suspend fun signIn() {
        enter.isEnabled = false
        enter.setText(R.string.signing_in)
        try {
            val server = server
            allowLocalNetwork(listOf(server))
            val signedIn = signInOrReplace(server) ?: return
            signedIn.stillListedAt?.let {
                say(getString(R.string.server_not_told), getString(R.string.first_not_told_detail, it))
            }
            setResult(RESULT_OK)
            finish()
        } finally {
            enter.isEnabled = true
            enter.setText(R.string.sign_in)
        }
    }

    /** Nothing is sent to the new server before the user agrees to leave the other one. */
    private suspend fun signInOrReplace(server: String): SignedIn? {
        val (who, secret) = name.text.toString() to password.text.toString()
        return try {
            core().signIn(server, who, secret, replace = false)
        } catch (other: CoreException.OtherConnect) {
            val detail = getString(R.string.replace_server_detail, other.message, server)
            if (!ask(getString(R.string.replace_server), detail, R.string.sign_in)) return null
            core().signIn(server, who, secret, replace = true)
        }
    }

    /** The server sends no mail, so a person has to help. */
    private fun explainReset() = act {
        val server = server
        val detail = getString(R.string.forgotten_detail)
        if (server.isEmpty()) {
            say(getString(R.string.forgotten), detail)
        } else if (ask(getString(R.string.forgotten), detail, R.string.open_server)) {
            openServer(if ("://" in server) server else "https://$server")
        }
    }

    private fun openServer(address: String) {
        try {
            startActivity(Intent(Intent.ACTION_VIEW, address.toUri()))
        } catch (_: ActivityNotFoundException) {
            val problem = getString(R.string.no_app_for_link, address)
            Toast.makeText(this, problem, Toast.LENGTH_LONG).show()
        }
    }

    private fun signOut(account: ConnectAccount) = act {
        val question = getString(R.string.sign_out_question, account.address)
        if (!ask(question, getString(R.string.sign_out_detail), R.string.sign_out)) return@act
        if (!core().signOut()) {
            say(getString(R.string.server_not_told), getString(R.string.server_not_told_detail))
        }
        finish()
    }

    /** Takes the address to begin with, if any. Gives whether the user has signed in. */
    object Contract : ActivityResultContract<SignIn, Boolean>() {
        override fun createIntent(context: Context, input: SignIn) =
            Intent(context, ConnectActivity::class.java)
                .putExtra(ADDRESS, input.address)
                .putExtra(IS_NAMED, input.isNamed)

        override fun parseResult(resultCode: Int, intent: Intent?) = resultCode == Activity.RESULT_OK
    }
}
