package cloud.gitwide.ampverse.v2

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Handler
import android.os.Looper
import java.net.Inet6Address
import java.util.ArrayDeque
import org.json.JSONArray
import org.json.JSONObject

/** Collect all matching service advertisements. Rust verifies the certificate and LAN restrictions. */
@Suppress("DEPRECATION")
internal class PairDiscovery(context: Context, private val complete: (String) -> Unit) {
    private val nsd = context.applicationContext.getSystemService(NsdManager::class.java)
    private val main = Handler(Looper.getMainLooper())
    private val pending = ArrayDeque<NsdServiceInfo>()
    private val results = JSONArray()
    private var resolving = false
    private var closed = false

    fun start() {
        main.post {
            main.postDelayed({ finish() }, 4600)
            runCatching { nsd.discoverServices("_ampverse._tcp.", NsdManager.PROTOCOL_DNS_SD, discovery) }
                .onFailure { finish() }
        }
    }

    private fun finish() {
        if (closed) return
        closed = true
        main.removeCallbacksAndMessages(null)
        runCatching { nsd.stopServiceDiscovery(discovery) }
        complete(results.toString())
    }

    private val discovery = object: NsdManager.DiscoveryListener {
        override fun onDiscoveryStarted(type: String) {}
        override fun onDiscoveryStopped(type: String) { main.post { finish() } }
        override fun onStartDiscoveryFailed(type: String, error: Int) { main.post { finish() } }
        override fun onStopDiscoveryFailed(type: String, error: Int) {}
        override fun onServiceLost(info: NsdServiceInfo) {}
        override fun onServiceFound(info: NsdServiceInfo) {
            main.post {
                if (!closed && pending.size + results.length() < 64) {
                    pending.add(info)
                    resolve()
                }
            }
        }
    }

    // Older Android versions support a single outstanding resolution.
    private fun resolve() {
        if (closed || resolving || pending.isEmpty()) return
        resolving = true
        val listener = object: NsdManager.ResolveListener {
            override fun onResolveFailed(info: NsdServiceInfo, error: Int) { main.post { next(null) } }
            override fun onServiceResolved(info: NsdServiceInfo) { main.post { next(info) } }
        }
        runCatching { nsd.resolveService(pending.remove(), listener) }
            .onFailure { main.post { next(null) } }
    }

    private fun next(info: NsdServiceInfo?) {
        if (closed) return
        resolving = false
        if (info != null && results.length() < 64) runCatching {
            val address = info.host ?: return@runCatching
            val literal = address.hostAddress?.substringBefore('%') ?: return@runCatching
            val host = if (address is Inet6Address) "[$literal]" else literal
            val fields = info.attributes
            fun txt(key: String) = fields[key]?.toString(Charsets.UTF_8)
            val certificate = buildString {
                for (i in 0 until 38) append(txt("cert$i") ?: break)
            }
            results.put(JSONObject().put("address","$host:${info.port}")
                .put("name",txt("name") ?: info.serviceName)
                .put("version",txt("version").orEmpty())
                .put("certificate",certificate)
                .put("fingerprint",txt("fp")))
        }
        resolve()
    }
}
