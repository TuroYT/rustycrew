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

private const val ADDRESS = "address"

/** The user's own Connect server: signing in to it and out of it. */
class ConnectActivity : Screen() {
    private lateinit var content: LinearLayout
    private lateinit var address: EditText
    private lateinit var name: EditText
    private lateinit var password: EditText
    private lateinit var enter: Button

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
            showForm(wanted, account?.name.orEmpty())
        }
    }

    private fun showAccount(account: ConnectAccount) {
        content.add(text(getString(R.string.signed_in_as, account.name, account.address)))
        content.add(note(R.string.account_detail), above = 8)
        content.add(outlineButton(R.string.open_server) { openServer(account.address) }, above = 20)
        content.add(quietButton(R.string.sign_out) { signOut(account) }, above = 12)
    }

    private fun showForm(wanted: String, who: String) {
        content.add(note(R.string.connect_about))
        address = field(R.string.server_hint, InputType.TYPE_TEXT_VARIATION_URI)
        address.imeOptions = EditorInfo.IME_ACTION_NEXT
        address.setText(wanted)
        content.addField(R.string.server, address)
        name = field(R.string.account_name_hint, InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS)
        name.imeOptions = EditorInfo.IME_ACTION_NEXT
        name.setAutofillHints(View.AUTOFILL_HINT_USERNAME)
        name.setText(who)
        content.addField(R.string.account_name, name)
        password = field(R.string.password, InputType.TYPE_TEXT_VARIATION_PASSWORD)
        password.imeOptions = EditorInfo.IME_ACTION_GO
        password.setAutofillHints(View.AUTOFILL_HINT_PASSWORD)
        password.isSaveEnabled = false
        password.setOnEditorActionListener { _, action, _ ->
            (action == EditorInfo.IME_ACTION_GO).also { if (it) submit() }
        }
        content.addField(R.string.password, password)
        enter = primaryButton(R.string.sign_in, ::submit)
        content.add(enter, above = 20)
        content.add(quietButton(R.string.forgotten, ::explainReset), above = 12)
        listOf(address, name, password).first { it.text.isEmpty() }.requestFocus()
    }

    private fun note(words: Int) = text(getString(words), 14f, R.color.muted_foreground)

    private fun submit() {
        if (!enter.isEnabled) return
        address.error = getString(R.string.missing_server).takeIf { address.text.isBlank() }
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
            val server = address.text.toString().trim()
            allowLocalNetwork(listOf(server))
            core().signIn(server, name.text.toString(), password.text.toString())
            setResult(RESULT_OK)
            finish()
        } finally {
            enter.isEnabled = true
            enter.setText(R.string.sign_in)
        }
    }

    /** The server sends no mail, so a person has to help. */
    private fun explainReset() = act {
        val server = address.text.toString().trim()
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
    object Contract : ActivityResultContract<String, Boolean>() {
        override fun createIntent(context: Context, input: String) =
            Intent(context, ConnectActivity::class.java).putExtra(ADDRESS, input)

        override fun parseResult(resultCode: Int, intent: Intent?) = resultCode == Activity.RESULT_OK
    }
}
