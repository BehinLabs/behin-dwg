package ir.behinlabs.cadviewer

import android.app.LocaleConfig
import android.app.LocaleManager
import android.content.Context
import android.os.Build
import android.os.LocaleList
import android.util.Log
import androidx.annotation.RequiresApi

/** A language the app ships: its BCP 47 tag and its own name for itself ("Deutsch"). */
data class LanguageOption(val tag: String, val name: String)

/** Choosing the app's language in the app needs `LocaleManager` (Android 13+). */
val inAppLanguagePicker: Boolean get() = Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU

/** The translations shipped (`generateLocaleConfig` lists the `values-*` folders), each in its own language. */
@RequiresApi(Build.VERSION_CODES.TIRAMISU)
fun shippedLanguages(context: Context): List<LanguageOption> {
    val locales = runCatching { LocaleConfig(context).supportedLocales }
        .onFailure { Log.w("DwgViewer", "no locale config", it) }
        .getOrNull() ?: return emptyList()
    return (0 until locales.size())
        .map { locales[it] }
        .map { l -> LanguageOption(l.toLanguageTag(), l.getDisplayName(l).replaceFirstChar { it.titlecase(l) }) }
        .sortedBy { it.name.lowercase() }
}

/** The tag the user picked for this app, or null while it follows the system. */
@RequiresApi(Build.VERSION_CODES.TIRAMISU)
fun chosenLanguage(context: Context): String? {
    val manager = context.getSystemService(LocaleManager::class.java) ?: return null
    val list = manager.applicationLocales
    return if (list.isEmpty) null else list[0].toLanguageTag()
}

/** Sets the app's language (null: follow the system). The system recreates the activity. */
@RequiresApi(Build.VERSION_CODES.TIRAMISU)
fun chooseLanguage(context: Context, tag: String?) {
    val manager = context.getSystemService(LocaleManager::class.java)
    if (manager == null) {
        Log.w("DwgViewer", "no LocaleManager; language left as it was")
        return
    }
    manager.applicationLocales = if (tag == null) LocaleList.getEmptyLocaleList() else LocaleList.forLanguageTags(tag)
}
