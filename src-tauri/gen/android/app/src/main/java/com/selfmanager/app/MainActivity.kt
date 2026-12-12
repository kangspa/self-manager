package com.selfmanager.app

import android.os.Bundle
import android.view.View
import androidx.activity.enableEdgeToEdge
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    // Edge-to-edge stops adjustResize from shrinking the window when the
    // on-screen keyboard opens, so the WebView kept its full height and the
    // keyboard covered bottom sheets and the chat input. Pad the content view
    // by the keyboard's height instead (0 while it is hidden). The status and
    // navigation bars stay with the page (env(safe-area-inset-*) in CSS); the
    // keyboard inset is consumed here so the WebView does not add it again.
    // The IME inset is measured from the window bottom and so includes the
    // navigation bar, which the page already keeps clear through
    // env(safe-area-inset-bottom): pad only by the part above it, or a
    // nav-bar-high blank strip would sit between the page and the keyboard.
    val content = findViewById<View>(android.R.id.content)
    ViewCompat.setOnApplyWindowInsetsListener(content) { v, insets ->
      val ime = insets.getInsets(WindowInsetsCompat.Type.ime()).bottom
      val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars()).bottom
      v.setPadding(v.paddingLeft, v.paddingTop, v.paddingRight, maxOf(0, ime - bars))
      WindowInsetsCompat.Builder(insets).setInsets(WindowInsetsCompat.Type.ime(), Insets.NONE).build()
    }
  }
}
