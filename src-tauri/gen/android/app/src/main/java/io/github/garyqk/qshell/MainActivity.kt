package io.github.garyqk.qshell

import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.view.View
import android.webkit.JavascriptInterface
import android.webkit.WebView
import androidx.activity.enableEdgeToEdge
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)

    // An edge-to-edge window is not resized for the keyboard, which would hide
    // the terminal's last lines. Shrink the content instead.
    val content = findViewById<View>(android.R.id.content)
    ViewCompat.setOnApplyWindowInsetsListener(content) { view, insets ->
      val keyboard = insets.getInsets(WindowInsetsCompat.Type.ime()).bottom
      view.setPadding(0, 0, 0, keyboard)
      insets
    }
  }

  override fun onWebViewCreate(webView: WebView) {
    webView.addJavascriptInterface(SystemBridge(), "QShellSystem")
  }

  /** What the page needs from the system, see src/lib/system.ts. */
  inner class SystemBridge {
    /** Without this permission, connections to local servers just time out. */
    @JavascriptInterface
    fun requestLocalNetwork() = runOnUiThread {
      val permission = "android.permission.ACCESS_LOCAL_NETWORK"
      if (Build.VERSION.SDK_INT >= 37 && checkSelfPermission(permission) != PackageManager.PERMISSION_GRANTED) {
        requestPermissions(arrayOf(permission), LOCAL_NETWORK_REQUEST)
      }
    }

    /** Keeps the system bar icons readable on the page's theme. */
    @JavascriptInterface
    fun setDark(dark: Boolean) = runOnUiThread {
      WindowCompat.getInsetsController(window, window.decorView).apply {
        isAppearanceLightStatusBars = !dark
        isAppearanceLightNavigationBars = !dark
      }
    }
  }

  private companion object {
    const val LOCAL_NETWORK_REQUEST = 7001
  }
}
