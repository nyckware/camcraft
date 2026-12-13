package com.camcraft.i18n

import java.util.Locale

enum class AppLang(val code: String, val nativeName: String) {
    ES("es", "Español"),
    EN("en", "English");

    fun pick(es: String, en: String): String = if (this == ES) es else en

    companion object {
        fun detectSystem(): AppLang {
            val sys = Locale.getDefault().language.lowercase(Locale.ROOT)
            return if (sys.startsWith("es")) ES else EN
        }

        fun fromCode(code: String?): AppLang {
            return when (code?.lowercase(Locale.ROOT)) {
                "es" -> ES
                "en" -> EN
                else -> detectSystem()
            }
        }
    }
}
