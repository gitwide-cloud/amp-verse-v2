package cloud.gitwide.ampverse.v2

import android.annotation.SuppressLint
import android.app.Activity
import android.os.Bundle
import android.view.WindowManager
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient

// This activity has no Tauri bridge. Rust pins the leaf before HTTP and WebSocket traffic.
class ServerViewActivity : Activity() {
    private var browser: WebView? = null
    private external fun closeView(view: String)

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val address = intent.getStringExtra("view") ?: return finish()
        val uri = android.net.Uri.parse(address)
        if (uri.scheme != "http" || uri.host != "127.0.0.1" || uri.port !in 1024..65535 || uri.userInfo != null) return finish()
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        val column = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            fitsSystemWindows = true
        }
        val bar = LinearLayout(this)
        bar.addView(TextView(this).apply { text = intent.getStringExtra("title") }, LinearLayout.LayoutParams(0,-2,1f))
        bar.addView(Button(this).apply {
            text = "Done"
            setOnClickListener { finish() }
        })
        column.addView(bar)
        val view = WebView(this)
        browser = view
        view.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = false
            allowFileAccess = false
            allowContentAccess = false
            javaScriptCanOpenWindowsAutomatically = false
            setSupportMultipleWindows(false)
        }
        view.webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                val target = request.url
                if (target.scheme == uri.scheme && target.encodedAuthority == uri.encodedAuthority) return false
                // Never send scripted redirects, credentials or app-specific schemes to another app.
                if (request.isForMainFrame && request.hasGesture() &&
                    target.scheme in setOf("https", "http") && !target.host.isNullOrBlank() &&
                    target.userInfo == null && target.getQueryParameter("session") == null) {
                    runCatching {
                        startActivity(android.content.Intent(android.content.Intent.ACTION_VIEW, target)
                            .addCategory(android.content.Intent.CATEGORY_BROWSABLE))
                    }
                }
                return true
            }
        }
        column.addView(view,LinearLayout.LayoutParams(-1,0,1f))
        setContentView(column)
        view.loadUrl(address)
    }

    @Deprecated("Support older devices")
    override fun onBackPressed() {
        val view = browser
        if (view?.canGoBack() == true) view.goBack() else finish()
    }
    override fun onDestroy() {
        if (!isChangingConfigurations) intent.getStringExtra("view")?.let { closeView(it) }
        browser?.stopLoading()
        browser?.destroy()
        browser = null
        super.onDestroy()
    }
}
