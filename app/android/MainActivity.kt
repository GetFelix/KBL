package dev.dioxus.main

import android.content.Intent

typealias BuildConfig = com.getfelix.kbl.BuildConfig

// KBL's activity: dx's own (dioxus-cli 0.7.12, assets/android/MainActivity.kt.hbs), plus one
// change for sign-on (docs/design/native-sign-in.md). The manifest makes it a single task, so a
// kbl:// link that comes back while KBL runs arrives here instead of starting a second activity.
// Making it the activity's intent is how the app reads it (app/src/phone.rs, getIntent).
class MainActivity : WryActivity() {
    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
    }
}
