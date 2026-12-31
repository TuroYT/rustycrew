package app.rustycrew

import android.app.LocaleManager
import android.content.Context
import android.os.Build
import android.os.LocaleList
import androidx.annotation.StringRes
import androidx.core.content.edit
import java.io.IOException

/** Where the choice of the page is kept, to apply it only when it changes. */
private const val CHOICE = "language"

/**
 * Gives the app's own screens and notices the language chosen in the page: `system`, `english` or
 * `french`. Before Android 13 they follow the phone.
 */
fun Context.speak(choice: String) {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return
    // Else what the user chose for the app in the settings of Android would be undone.
    if (choice.isEmpty() || choice == preferences().getString(CHOICE, "system")) return
    preferences().edit { putString(CHOICE, choice) }
    getSystemService(LocaleManager::class.java).applicationLocales = when (choice) {
        "english" -> LocaleList.forLanguageTags("en")
        "french" -> LocaleList.forLanguageTags("fr")
        else -> LocaleList.getEmptyLocaleList()
    }
}

/** A failure with words for the user, in the language of whoever shows it. */
internal class Trouble(@StringRes val words: Int, val detail: Any? = null) : IOException()

internal fun Context.why(error: IOException): String =
    if (error is Trouble) getString(error.words, error.detail) else error.message.orEmpty()
