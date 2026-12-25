# Called from the web page by name.
-keepclassmembers class io.github.garyqk.qshell.MainActivity$SystemBridge {
    @android.webkit.JavascriptInterface <methods>;
}
