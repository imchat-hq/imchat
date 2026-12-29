package com.imchat.android.data

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

object AppLocale {
    var language by mutableStateOf("zh-CN")

    fun set(code: String) {
        language = if (code == "en-US") "en-US" else "zh-CN"
    }

    fun isEnglish(): Boolean = language == "en-US"
}
