package cloud.gitwide.ampverse.v2

import android.app.Activity
import android.view.ViewGroup
import android.webkit.WebView
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import android.provider.DocumentsContract
import androidx.activity.result.ActivityResult
import app.tauri.annotation.ActivityCallback
import android.content.Intent
import android.content.pm.PackageManager
import androidx.core.content.FileProvider
import app.tauri.annotation.Permission
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.Command
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.Plugin
import java.io.File
import android.content.ComponentName
import android.content.ServiceConnection
import android.os.IBinder
import android.os.Handler
import android.os.Looper
import cloud.gitwide.ampverse.addon.IAmpAddon
import cloud.gitwide.ampverse.addon.IAmpHost
import java.util.concurrent.ConcurrentHashMap

class UpdateProvider : FileProvider()

@TauriPlugin(permissions = [
    Permission(strings = ["android.permission.ACCESS_LOCAL_NETWORK"], alias = "lan"),
    Permission(strings = ["android.permission.READ_MEDIA_AUDIO"], alias = "music"),
    Permission(strings = ["android.permission.READ_EXTERNAL_STORAGE"], alias = "legacyMusic")
])
class UpdatesPlugin(private val activity: Activity) : Plugin(activity) {
    private fun lanAllowed() =
        android.os.Build.VERSION.SDK_INT < 37 || activity.applicationInfo.targetSdkVersion < 37 ||
            activity.checkSelfPermission("android.permission.ACCESS_LOCAL_NETWORK") ==
                PackageManager.PERMISSION_GRANTED

    @Command
    fun lanPermission(invoke: Invoke) {
        if (lanAllowed()) return lanResult(invoke)
        requestPermissionForAlias("lan", invoke, "lanResult")
    }

    @PermissionCallback
    fun lanResult(invoke: Invoke) {
        invoke.resolveObject(if (lanAllowed()) "granted" else "denied")
    }

    private var multicast: android.net.wifi.WifiManager.MulticastLock? = null
    @Command
    fun deviceKey(invoke: Invoke) {
        try {
            val args = invoke.getArgs()
            if (args.has("wifi")) {
                val manager = activity.getSystemService(android.net.ConnectivityManager::class.java)
                val caps = manager?.let { it.getNetworkCapabilities(it.activeNetwork) }
                val wifi = caps?.hasTransport(android.net.NetworkCapabilities.TRANSPORT_WIFI) == true &&
                    !caps.hasTransport(android.net.NetworkCapabilities.TRANSPORT_CELLULAR)
                return invoke.resolveObject(if (wifi) "wifi" else "offline")
            }
            if (args.has("multicast")) {
                if (args.getBoolean("multicast")) {
                    val wifi = activity.applicationContext.getSystemService(android.net.wifi.WifiManager::class.java)
                    val lock = wifi.createMulticastLock("AMPVerse:discovery")
                    lock.acquire()
                    multicast = lock
                    Handler(Looper.getMainLooper()).postDelayed({ if (lock.isHeld) lock.release() }, 5000)
                } else {
                    multicast?.let { if (it.isHeld) it.release() }
                    multicast = null
                }
                return invoke.resolveObject("ok")
            }
            val id = args.getString("device")
            require(id.matches(Regex("[0-9a-f]{64}")))
            val alias = "ampverse.v2.device.$id"
            val vault = java.security.KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            val file = android.util.AtomicFile(File(activity.noBackupFilesDir, alias))
            val key = vault.getKey(alias, null) ?: run {
                require(!args.isNull("save") && !file.baseFile.exists())
                javax.crypto.KeyGenerator.getInstance("AES","AndroidKeyStore").apply {
                    init(android.security.keystore.KeyGenParameterSpec.Builder(alias,
                        android.security.keystore.KeyProperties.PURPOSE_ENCRYPT or
                        android.security.keystore.KeyProperties.PURPOSE_DECRYPT)
                        .setBlockModes("GCM").setEncryptionPaddings("NoPadding").setKeySize(256).build())
                }.generateKey()
            }
            val cipher = javax.crypto.Cipher.getInstance("AES/GCM/NoPadding")
            if (!args.isNull("save")) {
                val raw = android.util.Base64.decode(args.getString("save"),android.util.Base64.NO_WRAP)
                require(raw.size == 32)
                cipher.init(javax.crypto.Cipher.ENCRYPT_MODE,key)
                require(cipher.iv.size == 12)
                val sealed = cipher.iv + cipher.doFinal(raw)
                val stream = file.startWrite()
                try {
                    stream.write(sealed)
                    file.finishWrite(stream)
                } catch (e: Exception) {
                    file.failWrite(stream)
                    throw e
                }
            }
            invoke.resolveObject(AmpAutoCore.readExisting(key,file))
        } catch (_: Exception) {
            invoke.reject("Unable to access the device key.")
        }
    }


    private external fun outputsChanged()
    private val audioDevices = object: android.media.AudioDeviceCallback(){
        override fun onAudioDevicesAdded(added:Array<out android.media.AudioDeviceInfo>){outputsChanged()}
        override fun onAudioDevicesRemoved(removed:Array<out android.media.AudioDeviceInfo>){outputsChanged()}
    }
    private val opened=OpenedFile(activity)
    private external fun openedFile(data:String)
    private external fun pairLink(uri:String)
    @Command
    fun openServerView(invoke: Invoke) {
        val args = invoke.getArgs()
        val intent = android.content.Intent(activity, ServerViewActivity::class.java)
            .putExtra("view", args.getString("view"))
            .putExtra("title", args.getString("title"))
        activity.runOnUiThread {
            runCatching { activity.startActivity(intent) }
                .onSuccess { invoke.resolveObject("opened") }
                .onFailure { invoke.reject("Could not open the server view.") }
        }
    }

    @Command
    fun pairServices(invoke: Invoke) {
        if (!lanAllowed()) return invoke.reject("Local network permission required.")
        PairDiscovery(activity) { result -> invoke.resolveObject(result) }.start()
    }
    @Command
    fun castServices(invoke: Invoke) {
        if (!lanAllowed()) return invoke.reject("Local network permission required.")
        PairDiscovery(activity, cast = true) { result -> invoke.resolveObject(result) }.start()
    }

    private fun pairingShortcut() {
        if (android.os.Build.VERSION.SDK_INT < 25) return
        runCatching {
            val service = activity.getSystemService(android.content.pm.ShortcutManager::class.java) ?: return
            if (service.dynamicShortcuts.any { it.id == "pair-server" }) return
            val open = Intent(activity, activity.javaClass).setAction(Intent.ACTION_VIEW)
                .setData(android.net.Uri.parse("ampverse://pair"))
                .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
            service.addDynamicShortcuts(listOf(android.content.pm.ShortcutInfo.Builder(activity,"pair-server")
                .setShortLabel("Pair server").setIntent(open).build()))
        }
    }
    private fun pairPrompt(uri:String) {
        activity.runOnUiThread {
            if (activity.isFinishing || activity.isDestroyed) return@runOnUiThread
            val fields = android.widget.LinearLayout(activity).apply {
                orientation = android.widget.LinearLayout.VERTICAL
                setPadding(40, 16, 40, 0)
            }
            val link = android.widget.EditText(activity).apply {
                hint = "IP:port or pairing link"
                isSingleLine = true
                isSaveEnabled = false
                inputType = android.text.InputType.TYPE_CLASS_TEXT or android.text.InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD or android.text.InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
                if (uri != "ampverse://pair") setText(uri)
            }
            val address = android.widget.EditText(activity).apply {
                hint = "Server IP (optional override)"
                isSingleLine = true
                visibility = if (uri.contains("&code=")) android.view.View.VISIBLE else android.view.View.GONE
            }
            fields.addView(link)
            fields.addView(address)
            val prompt = android.app.AlertDialog.Builder(activity)
                .setTitle("Pair AMP Verse server")
                .setMessage("On home Wi-Fi or a trusted VPN, enter your server’s IP and port. For extra verification, paste its private link.")
                .setView(fields).setNegativeButton("Cancel", null).setPositiveButton("Pair", null).create()
            prompt.show()
            prompt.getButton(android.app.AlertDialog.BUTTON_POSITIVE).setOnClickListener {
                val value = link.text.toString().trim()
                val targetLink = if (value.startsWith("ampverse://")) value else "ampverse://$value"
                if (value.isNotEmpty() && value.length <= 350 && !value.contains("&code=")) {
                    pairLink(org.json.JSONObject().put("link", targetLink).toString())
                    prompt.dismiss()
                    return@setOnClickListener
                }
                val parsed = android.net.Uri.parse(value)
                if (value.length > 350 || !value.startsWith("ampverse://") || parsed.port !in 1..65535 ||
                    !parsed.isHierarchical || parsed.getQueryParameter("code")?.matches(Regex("[0-9]{8}")) != true ||
                    parsed.getQueryParameter("fp")?.matches(Regex("[A-Fa-f0-9]{64}")) != true) {
                    link.error = "Paste the complete one-time pairing link."
                    return@setOnClickListener
                }
                val params = org.json.JSONObject().put("link", value)
                val ip = address.text.toString().trim()
                if (ip.isNotEmpty() && ip != parsed.host) {
                    val target = if (ip.contains(':')) ip else "$ip:${parsed.port}"
                    params.put("address", target)
                }
                pairLink(params.toString())
                prompt.dismiss()
            }
        }
    }
    private var shareView: WebView? = null
    private var sharedLink: String? = null
    private fun deliverSharedLink(view: WebView) {
        val link = sharedLink ?: return
        if (android.net.Uri.parse(view.url ?: return).host != "tauri.localhost") return
        val quoted = org.json.JSONObject.quote(link)
        view.evaluateJavascript("window.__AMP_DOWNLOADER_LINK__=$quoted;window.dispatchEvent(new CustomEvent('amp-downloader-link',{detail:$quoted}));true") {
            if (it == "true" && sharedLink == link) sharedLink = null
        }
    }

    private fun deliver(intent:Intent) {
        if (intent.action == Intent.ACTION_SEND && intent.type == "text/plain") {
            val text = intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.take(8192)?.toString() ?: return
            intent.removeExtra(Intent.EXTRA_TEXT)
            val link = Regex("""https://[^\s<>"']+""").find(text)?.value ?: return
            if (link.length > 4096 || android.net.Uri.parse(link).host.isNullOrBlank()) return
            sharedLink = link
            shareView?.post { shareView?.let { deliverSharedLink(it) } }
            return
        }
        if(intent.action!=Intent.ACTION_VIEW) return
        if (intent.data?.scheme == "ampverse") {
            intent.dataString?.takeIf { it.length <= 350 }?.let {
                pairPrompt(it)
            }
            intent.data = null
            return
        }
        worker.execute { runCatching { opened.read(intent)?.let { openedFile(it) } } }
    }
    private val packageEvents = object : android.content.BroadcastReceiver() {
        override fun onReceive(context: android.content.Context, intent: Intent) {
            if (intent.data?.schemeSpecificPart == "cloud.gitwide.ampverse.v2.addon.dj") {
                opened.refresh(allowDj && discover().containsKey("dj"))
            }
        }
    }
    override fun onNewIntent(intent:Intent){deliver(intent)}
    override fun onResume(activity:androidx.appcompat.app.AppCompatActivity) {
        opened.refresh(allowDj && discover().containsKey("dj"))
    }
    override fun onDestroy(activity:androidx.appcompat.app.AppCompatActivity){
        runCatching { activity.unregisterReceiver(packageEvents) }
        activity.getSystemService(android.media.AudioManager::class.java)?.unregisterAudioDeviceCallback(audioDevices)
        opened.close()
    }
    override fun load(webView: WebView) {
        activity.getSystemService(android.media.AudioManager::class.java)?.registerAudioDeviceCallback(audioDevices,Handler(Looper.getMainLooper()))
        val filter = android.content.IntentFilter().apply {
            addAction(Intent.ACTION_PACKAGE_ADDED)
            addAction(Intent.ACTION_PACKAGE_REMOVED)
            addAction(Intent.ACTION_PACKAGE_CHANGED)
            addDataScheme("package")
        }
        androidx.core.content.ContextCompat.registerReceiver(
            activity, packageEvents, filter, androidx.core.content.ContextCompat.RECEIVER_NOT_EXPORTED
        )
        pairingShortcut()
        shareView = webView
        deliver(activity.intent)
        webView.post {
            ViewCompat.setOnApplyWindowInsetsListener(webView) { _, insets ->
                publishInsets(webView, insets)
                insets
            }
            ViewCompat.requestApplyInsets(webView)
        }
    }

    override fun onWebViewHistoryChanged(webView: WebView) {
        webView.post { deliverSharedLink(webView) }
        webView.post {
            ViewCompat.getRootWindowInsets(webView)?.let { publishInsets(webView, it) }
        }
    }

    private fun publishInsets(webView: WebView, insets: WindowInsetsCompat) {
        val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
        // In landscape the navigation buttons can occupy a side of the WebView.
        val layout = webView.layoutParams as? ViewGroup.MarginLayoutParams
        if (layout != null && (layout.leftMargin != bars.left || layout.rightMargin != bars.right)) {
            layout.leftMargin = bars.left
            layout.rightMargin = bars.right
            webView.layoutParams = layout
        }
        val keyboard = insets.getInsets(WindowInsetsCompat.Type.ime()).bottom
        val density = webView.resources.displayMetrics.density
        webView.evaluateJavascript("""
            (() => {
                const style = document.documentElement?.style;
                if (!style) return;
                style.setProperty('--amp-host-safe-top', '${bars.top / density}px');
                style.setProperty('--amp-host-safe-bottom', '${bars.bottom / density}px');
                style.setProperty('--amp-host-keyboard', '${keyboard / density}px');
            })()
        """.trimIndent(), null)
    }

    private fun safeSourceName(name: String): Boolean {
        val base = name.substringBefore('.').trimEnd().uppercase()
        return name.length in 1..240 && !name.endsWith('.') && !name.endsWith(' ') &&
            name.all { it in ' '..'~' && it !in "\\/:*?\"<>|~" } &&
            base !in setOf("CON", "AUX", "NUL", "PRN") && !base.matches(Regex("(COM|LPT)[0-9]"))
    }

    @Volatile private var stagedSource: File? = null

    // Only the current selection is kept, until the Downloader service inspects it.
    @Synchronized
    private fun stageSource(uri: android.net.Uri, folder: Boolean): String {
        require(uri.scheme == "content" && !uri.authority.isNullOrEmpty())
        val resolver = activity.contentResolver
        val treeId = if (folder) DocumentsContract.getTreeDocumentId(uri) else null
        fun document(id: String) = DocumentsContract.buildDocumentUriUsingTree(uri, id)
        val root = treeId?.let { document(it) } ?: uri
        // A cloud document provider may expose a readable stream without a display name.
        val label = runCatching {
            resolver.query(root, arrayOf(DocumentsContract.Document.COLUMN_DISPLAY_NAME), null, null, null)?.use {
                if (it.moveToFirst()) it.getString(0) else null
            }
        }.getOrNull()
        val name = label?.takeIf { safeSourceName(it) } ?: if (folder) "source" else "source.zip"
        val zipName = if (folder) "$name.zip" else name.takeIf { it.endsWith(".zip", ignoreCase = true) } ?: "source.zip"
        stagedSource = null
        val cache = File(activity.cacheDir.canonicalFile, "amp-source")
        check(cache.canonicalFile == cache && (cache.isDirectory || cache.mkdir()))
        cache.listFiles()?.forEach { old ->
            if (old.name.matches(Regex("[a-f0-9-]{36}")) && old.canonicalFile == old) {
                old.listFiles()?.forEach { file -> check(file.delete()) }
                check(old.delete())
            }
        }
        val stage = File(cache, java.util.UUID.randomUUID().toString())
        check(stage.mkdir())
        val dest = File(stage, zipName)
        val maxBytes = 50L * 1024 * 1024
        try {
            var remaining = maxBytes
            var entries = 0
            var files = 0
            val buffer = ByteArray(32768)
            fun copyFile(from: android.net.Uri, out: java.io.OutputStream, manifest: Boolean) {
                var size = 0L
                requireNotNull(resolver.openInputStream(from)).use { input ->
                    while (true) {
                        val n = input.read(buffer)
                        if (n < 0) break
                        size += n
                        remaining -= n
                        require(n > 0 && remaining >= 0 && (!manifest || size <= 65536))
                        out.write(buffer, 0, n)
                    }
                }
            }
            if (treeId == null) {
                dest.outputStream().use { copyFile(uri, it, false) }
            } else {
                val columns = arrayOf(DocumentsContract.Document.COLUMN_DOCUMENT_ID, DocumentsContract.Document.COLUMN_DISPLAY_NAME, DocumentsContract.Document.COLUMN_MIME_TYPE)
                val seen = hashSetOf(treeId)
                fun visit(parent: String, zip: java.util.zip.ZipOutputStream, prefix: String, depth: Int) {
                    val children = DocumentsContract.buildChildDocumentsUriUsingTree(uri, parent)
                    val names = hashSetOf<String>()
                    requireNotNull(resolver.query(children, columns, null, null, null)).use { cursor ->
                        while (cursor.moveToNext()) {
                            entries++
                            require(entries <= 1024 && depth <= 16)
                            val id = requireNotNull(cursor.getString(0))
                            val child = requireNotNull(cursor.getString(1))
                            val relative = prefix + child
                            require(id.length in 1..4096 && seen.add(id))
                            require(safeSourceName(child) && relative.length <= 240 && names.add(child.lowercase()))
                            if (cursor.getString(2) == DocumentsContract.Document.MIME_TYPE_DIR) {
                                visit(id, zip, "$relative/", depth + 1)
                            } else {
                                files++
                                require(files <= 200)
                                zip.putNextEntry(java.util.zip.ZipEntry(relative))
                                copyFile(document(id), zip, child == "provider.json")
                                zip.closeEntry()
                            }
                        }
                    }
                }
                java.util.zip.ZipOutputStream(dest.outputStream().buffered()).use { zip ->
                    visit(treeId, zip, "", 1)
                }
            }
            require(dest.length() in 1L..maxBytes)
            stagedSource = dest
            return dest.absolutePath
        } catch (e: Exception) {
            dest.delete()
            stage.delete()
            throw e
        }
    }

    @Command
    fun requestMusicCleanup(invoke: Invoke) {
        if (android.os.Build.VERSION.SDK_INT < 30) {
            invoke.reject("Android 11 or later is required for system confirmation.")
            return
        }
        val args = invoke.getArgs()
        val path = args.optString("path", "")
        val expected = args.optString("sha256", "")
        Thread {
            try {
                val f = File(path)
                require(f.isFile && f.canonicalPath == path && expected.length == 64)
                val resolver = activity.contentResolver
                val media = android.provider.MediaStore.Audio.Media.getContentUri(android.provider.MediaStore.VOLUME_EXTERNAL)
                val uri = resolver.query(media, arrayOf("_id", "volume_name"), "_data = ?", arrayOf(path), null)?.use {
                    require(it.count == 1 && it.moveToFirst())
                    android.content.ContentUris.withAppendedId(android.provider.MediaStore.Audio.Media.getContentUri(it.getString(1)), it.getLong(0))
                } ?: error("Missing audio")
                val digest = java.security.MessageDigest.getInstance("SHA-256")
                requireNotNull(resolver.openInputStream(uri)).use { stream ->
                    val buf = ByteArray(65536)
                    while (true) {
                        val n = stream.read(buf)
                        if (n < 0) break
                        digest.update(buf, 0, n)
                    }
                }
                require(digest.digest().joinToString("") { "%02x".format(it) } == expected)
                val approval = android.provider.MediaStore.createDeleteRequest(resolver, listOf(uri))
                activity.runOnUiThread {
                    try {
                        activity.startIntentSenderForResult(approval.intentSender, 5021, null, 0, 0, 0)
                        invoke.resolveObject("confirmation_requested")
                    } catch (_: Exception) { invoke.reject("Could not show the Android confirmation.") }
                }
            } catch (_: Exception) { invoke.reject("This song could not be verified. The phone copy was kept.") }
        }.start()
    }

    @Command
    fun pickSource(invoke: Invoke) {
        val intent = if (invoke.getArgs().optBoolean("folder", false)) {
            Intent(Intent.ACTION_OPEN_DOCUMENT_TREE)
        } else {
            Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = "*/*"
                // Some SAF providers use a vendor MIME type. Validate actual ZIP bytes in the engine.
            }
        }
        intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        startActivityForResult(invoke, intent, "sourcePicked")
    }

    @ActivityCallback
    fun sourcePicked(invoke: Invoke, result: ActivityResult) {
        if (result.resultCode != Activity.RESULT_OK) return invoke.resolveObject("")
        val folder = invoke.getArgs().optBoolean("folder", false)
        worker.execute {
            try {
                invoke.resolveObject(stageSource(requireNotNull(result.data?.data), folder))
            } catch (_: Exception) {
                invoke.reject("Could not copy the selected source.")
            }
        }
    }

    @Command
    fun pickDownloadFolder(invoke: Invoke) {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).addFlags(
            Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION or
                Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION
        )
        startActivityForResult(invoke, intent, "downloadFolderPicked")
    }

    private fun folderToken(uri: android.net.Uri) =
        "saf:" + java.util.UUID.nameUUIDFromBytes(uri.toString().toByteArray(Charsets.UTF_8))

    @ActivityCallback
    fun downloadFolderPicked(invoke: Invoke, result: ActivityResult) {
        if (result.resultCode != Activity.RESULT_OK) return invoke.resolveObject("")
        try {
            val uri = requireNotNull(result.data?.data)
            require(uri.scheme == "content" && DocumentsContract.getTreeDocumentId(uri).isNotEmpty())
            val flags = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
            activity.contentResolver.takePersistableUriPermission(uri, flags)
            invoke.resolveObject(folderToken(uri))
        } catch (_: Exception) {
            invoke.reject("Choose a writable folder that allows permanent access.")
        }
    }

    @Command
    fun saveDownload(invoke: Invoke) {
        val args = invoke.getArgs()
        worker.execute {
            try {
                invoke.resolveObject(deliverDownload(
                    args.getString("folder"), args.getString("transferId"), args.getLong("job"), args.getLong("index")
                ))
            } catch (_: Exception) {
                invoke.reject("Could not save the download.")
            }
        }
    }

    private val downloadLock = Any()
    private fun deliverDownload(folder: String, transferId: String, job: Long, index: Long): String = synchronized(downloadLock) {
        require(transferId.isNotBlank())
        val service = requireNotNull(services["downloader"])
        fun read(offset: Long): org.json.JSONObject {
            val params = org.json.JSONObject().put("job", job).put("index", index).put("offset", offset)
            val request = org.json.JSONObject().put("kind", "request").put("id", 1)
                .put("engine", "downloader").put("method", "read_completed").put("params", params)
            val reply = requireNotNull(service.call(request.toString().toByteArray(Charsets.UTF_8)))
            require(reply.size <= limit)
            val part = org.json.JSONObject(String(reply, Charsets.UTF_8)).getJSONObject("ok")
            require(part.getString("transfer_id") == transferId && part.getLong("offset") == offset)
            return part
        }

        var part = read(0)
        val length = part.getLong("length")
        val name = part.getString("name")
        require(length in 1L..9007199254740991L)
        writeAudio(folder, name) { out ->
            var offset = 0L
            while (offset < length) {
                require(part.getString("name") == name && part.getLong("length") == length)
                val encoded = part.getString("data")
                require(encoded.length in 1..262144)
                val bytes = android.util.Base64.decode(encoded, android.util.Base64.DEFAULT)
                require(bytes.isNotEmpty() && offset + bytes.size <= length)
                out.write(bytes)
                offset += bytes.size
                if (offset < length) part = read(offset)
            }
        }
    }

    @Command
    fun saveLabWav(invoke: Invoke) {
        val args = invoke.getArgs()
        worker.execute {
            try {
                invoke.resolveObject(deliverLabWav(args))
            } catch (_: Exception) {
                invoke.reject("Could not save Lab WAV.")
            }
        }
    }

    private fun deliverLabWav(args: org.json.JSONObject): String = synchronized(downloadLock) {
        val service = requireNotNull(services["lab"])
        val name = args.getString("name")
        require(name.endsWith(".wav", ignoreCase = true))
        val params = org.json.JSONObject().put("recording", args.getString("recording"))
        val clip = !args.isNull("startFrame")
        if (clip) params.put("start_frame", args.getLong("startFrame")).put("frames", args.getLong("frames"))
        val request = org.json.JSONObject().put("kind", "request").put("id", 1)
            .put("engine", "lab").put("method", "export_wav").put("params", params)
        writeAudio(args.getString("folder"), name) { out ->
            var offset = 0L
            var total = 0L
            do {
                params.put("byte_offset", offset)
                val reply = requireNotNull(service.call(request.toString().toByteArray(Charsets.UTF_8)))
                require(reply.size <= limit)
                val envelope = org.json.JSONObject(String(reply, Charsets.UTF_8))
                require(envelope.getString("kind") == "reply" && envelope.getLong("id") == 1L)
                val part = envelope.getJSONObject("ok")
                if (offset == 0L) total = part.getLong("total_bytes")
                require(total in 44L..4294967295L && part.getLong("total_bytes") == total &&
                    part.getLong("byte_offset") == offset)
                // An older Lab may silently ignore the clip and return the entire recording.
                if (clip) {
                    require(part.getLong("start_frame") == params.getLong("start_frame") &&
                        part.getLong("frames") == params.getLong("frames") &&
                        total - 4L * params.getLong("frames") in 44L..65536L)
                }
                val bytes = part.getJSONArray("bytes")
                require(bytes.length().toLong() == minOf(65536L, total - offset))
                out.write(ByteArray(bytes.length()) { i ->
                    val value = bytes.getInt(i)
                    require(value in 0..255)
                    value.toByte()
                })
                offset += bytes.length()
            } while (offset < total)
        }
    }

    private fun writeAudio(folder: String, name: String, write: (java.io.OutputStream) -> Unit): String {
        require(name.toByteArray().size in 1..240 &&
            !name.startsWith('.') && !name.endsWith(' ') && !name.endsWith('.') &&
            name.none { it.isISOControl() || it in "\\/:*?\"<>|" })
        val ext = name.substringAfterLast('.', "").lowercase()
        val mime = android.webkit.MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext)
            ?: "application/octet-stream"
        val resolver = activity.contentResolver
        val system = folder == "downloads"
        val destination = if (system) {
            require(android.os.Build.VERSION.SDK_INT >= 29)
            val values = android.content.ContentValues().apply {
                put(android.provider.MediaStore.MediaColumns.DISPLAY_NAME, name)
                put(android.provider.MediaStore.MediaColumns.MIME_TYPE, mime)
                put(android.provider.MediaStore.MediaColumns.IS_PENDING, 1)
            }
            requireNotNull(resolver.insert(android.provider.MediaStore.Downloads.EXTERNAL_CONTENT_URI, values))
        } else {
            val tree = resolver.persistedUriPermissions.first {
                it.isReadPermission && it.isWritePermission && folderToken(it.uri) == folder
            }.uri
            val parent = DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))
            requireNotNull(DocumentsContract.createDocument(resolver, parent, mime, name))
        }
        return try {
            requireNotNull(resolver.openOutputStream(destination, "w")).use { out ->
                write(out)
            }
            val display = resolver.query(destination, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
                if (it.moveToFirst()) it.getString(0) else null
            } ?: name
            if (system && android.os.Build.VERSION.SDK_INT >= 29) {
                val publish = android.content.ContentValues().apply {
                    put(android.provider.MediaStore.MediaColumns.IS_PENDING, 0)
                }
                check(resolver.update(destination, publish, null, null) == 1)
            }
            display
        } catch (e: Exception) {
            if (system) resolver.delete(destination, null, null)
            else DocumentsContract.deleteDocument(resolver, destination)
            throw e
        }
    }

    @Command
    fun pickFolder(invoke: Invoke) {
        if (invoke.getArgs().optString("title") == "Add books") {
            val addon = discover()["bookshelf"] ?: return invoke.reject("Install Bookshelf first.")
            val picker = Intent().setComponent(ComponentName(addon.packageName, "cloud.gitwide.ampverse.addon.BookFolderActivity"))
            if (activity.packageManager.resolveActivity(picker, 0) == null)
                return invoke.reject("Update the Bookshelf add-on to choose a folder.")
            startActivityForResult(invoke, picker, "pickedBooks")
            return
        }
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT_TREE)
        val start = invoke.getArgs().optString("start", "")
        val primary = android.os.Environment.getExternalStorageDirectory().absolutePath + "/"
        if (android.os.Build.VERSION.SDK_INT >= 26 && start.startsWith(primary)) {
            val id = "primary:" + start.removePrefix(primary)
            intent.putExtra(DocumentsContract.EXTRA_INITIAL_URI,
                DocumentsContract.buildDocumentUri("com.android.externalstorage.documents", id))
        }
        startActivityForResult(invoke, intent, "pickedFolder")
    }

    @ActivityCallback
    fun pickedBooks(invoke: Invoke, result: ActivityResult) {
        if (result.resultCode == Activity.RESULT_CANCELED) return invoke.resolveObject("")
        val path = result.data?.getStringExtra("book_folder")
        if (result.resultCode != Activity.RESULT_OK || path == null || !path.startsWith("/storage/"))
            return invoke.reject("Choose a folder on the phone or SD card.")
        invoke.resolveObject(path)
    }

    @ActivityCallback
    fun pickedFolder(invoke: Invoke, result: ActivityResult) {
        if (result.resultCode != Activity.RESULT_OK) return invoke.resolveObject("")
        try {
            val uri = requireNotNull(result.data?.data)
            require(uri.scheme == "content" && uri.authority == "com.android.externalstorage.documents")
            val id = DocumentsContract.getTreeDocumentId(uri)
            require(':' in id)
            val volume = id.substringBefore(':')
            val base = if (volume == "primary") android.os.Environment.getExternalStorageDirectory().absolutePath else {
                require(volume.matches(Regex("[a-zA-Z0-9]+(?:-[a-zA-Z0-9]+)*")))
                "/storage/$volume"
            }
            val relative = id.substringAfter(':')
            require(relative.isEmpty() || relative.split('/').all { it.isNotEmpty() && it != "." && it != ".." && '\u0000' !in it })
            invoke.resolveObject(if (relative.isEmpty()) base else "$base/$relative")
        } catch (_: IllegalArgumentException) {
            invoke.reject("Pick a folder on the phone or SD card.")
        }
    }

    private fun allowed(): Boolean {
        val permission = if (android.os.Build.VERSION.SDK_INT >= 33)
            "android.permission.READ_MEDIA_AUDIO" else "android.permission.READ_EXTERNAL_STORAGE"
        return activity.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED
    }

    @Command
    fun mediaPermission(invoke: Invoke) {
        if (allowed()) return musicResult(invoke)
        val alias = if (android.os.Build.VERSION.SDK_INT >= 33) "music" else "legacyMusic"
        requestPermissionForAlias(alias, invoke, "musicResult")
    }

    @PermissionCallback
    fun musicResult(invoke: Invoke) {
        invoke.resolveObject(if (allowed()) "granted" else "denied")
    }

    @Command
    fun profileNotice(invoke: Invoke) {
        val manager = activity.getSystemService(android.app.NotificationManager::class.java)
        if (!manager.areNotificationsEnabled()) return invoke.resolveObject(false)
        val channel = "profiles"
        if (android.os.Build.VERSION.SDK_INT >= 26) {
            manager.createNotificationChannel(android.app.NotificationChannel(
                channel, "Profile changes", android.app.NotificationManager.IMPORTANCE_DEFAULT))
        }
        val message = invoke.getArgs().getString("message").take(256)
        val notice = androidx.core.app.NotificationCompat.Builder(activity, channel)
            .setSmallIcon(android.R.drawable.ic_dialog_info)
            .setContentTitle("AMP Verse · Profile")
            .setContentText(message)
            .setStyle(androidx.core.app.NotificationCompat.BigTextStyle().bigText(message))
            .setVisibility(androidx.core.app.NotificationCompat.VISIBILITY_PRIVATE)
            .build()
        invoke.resolveObject(runCatching { manager.notify(6201, notice) }.isSuccess)
    }

    @Command
    fun mediaEvent(invoke: Invoke) {
        val args=invoke.getArgs()
        val topic=args.getString("topic")
        val data=args.getJSONObject("data")
        mainHandler.post {
            AmpPlaybackService.event(activity.applicationContext,topic,data)
            if (topic == "player.preparing") invoke.resolveObject(true)
            if (topic=="player.state" && data.optString("state")=="playing" &&
                android.os.Build.VERSION.SDK_INT >= 33 && !activity.isFinishing &&
                activity.checkSelfPermission("android.permission.POST_NOTIFICATIONS") != PackageManager.PERMISSION_GRANTED) {
                val prefs=activity.getSharedPreferences("amp-media",Activity.MODE_PRIVATE)
                if(!prefs.getBoolean("asked",false)) {
                    prefs.edit().putBoolean("asked",true).apply()
                    activity.requestPermissions(arrayOf("android.permission.POST_NOTIFICATIONS"),127)
                }
            }
        }
        if (topic != "player.preparing") invoke.resolveObject(true)
    }

    private val services = ConcurrentHashMap<String, IAmpAddon>()
    private val connections = ConcurrentHashMap<String, ServiceConnection>()
    private val worker = java.util.concurrent.Executors.newFixedThreadPool(4)
    private val mainHandler = Handler(Looper.getMainLooper())
    private external fun route(id: String, data: ByteArray): ByteArray?
    private val limit = 512 * 1024

    private val addonIds = setOf("cast","dj","lab","remote","podcasts","downloader","bookshelf")

    private fun discover(): Map<String, android.content.pm.ServiceInfo> {
        val pm = activity.packageManager
        val app = activity.packageName
        return pm.queryIntentServices(Intent("cloud.gitwide.ampverse.ADDON"), PackageManager.GET_META_DATA)
            .mapNotNull { match ->
                val s = match.serviceInfo
                val id = s.metaData?.getString("amp.addon.id") ?: return@mapNotNull null
                if (id !in addonIds ||
                    s.packageName != "$app.addon.$id" || s.name != "cloud.gitwide.ampverse.addon.AmpAddonService" ||
                    s.permission != "$app.permission.ADDON" || !s.exported ||
                    s.metaData.getInt("amp.addon.api") != 1 ||
                    pm.checkSignatures(app,s.packageName) != PackageManager.SIGNATURE_MATCH) return@mapNotNull null
                id to s
            }.toMap()
    }

    @Command
    fun installed(invoke: Invoke) {
        opened.refresh(allowDj && discover().containsKey("dj"))
        val pm = activity.packageManager
        val rows = discover().mapNotNull { (id, s) ->
            val pkg = try { pm.getPackageInfo(s.packageName, 0) }
                catch (_: PackageManager.NameNotFoundException) { return@mapNotNull null }
            val active = services.containsKey(id)
            mapOf("id" to id, "name" to s.loadLabel(pm).toString().removePrefix("AMP Verse "),
                "version" to (pkg.versionName ?: ""), "publisher" to mapOf("name" to "AMP Verse"),
                "enabled" to active, "official" to true, "description" to "Installed Android service",
                "state" to (if (active) "running" else "stopped"), "runs_on" to "Android", "size_bytes" to 0,
                "trust" to "Signed by AMP Verse.", "uses" to emptyMap<String,String>(),
                "permissions" to emptyList<String>(), "needs" to emptyList<String>(),
                "provides" to listOf("engine"), "skin_parts" to emptyList<String>(),
                "skin_tokens" to emptyList<String>(), "warnings" to emptyList<String>())
        }
        invoke.resolveObject(rows)
    }

    @Command
    fun connectAddon(invoke: Invoke) {
        val id = invoke.getArgs().getString("id")
        val s = discover()[id] ?: return invoke.reject("No matching signed service.")
        val finished = java.util.concurrent.atomic.AtomicBoolean()
        val conn = object : ServiceConnection {
            override fun onServiceConnected(name: ComponentName, binder: IBinder) {
                worker.execute {
                    try {
                        val service = IAmpAddon.Stub.asInterface(binder)
                        service.subscribe(object : IAmpHost.Stub() {
                            override fun call(data: ByteArray): ByteArray? =
                                if (data.size <= limit && services[id] === service) route(id,data) else null
                            override fun publish(data: ByteArray) { call(data) }
                        })
                        val hello = """{"kind":"request","engine":"$id","method":"hello","params":{},"id":0}"""
                        val result = service.call(hello.toByteArray())
                        require(result.size <= limit)
                        // Exercise a read-only method before reporting the service as running.
                        val method = when (id) {
                            "dj" -> "ai.plan"
                            "lab" -> "filters"
                            "cast" -> "outputs"
                            "remote" -> "control_status"
                            "podcasts" -> "list"
                            // Listing an entire library here bypasses Binder paging and delays startup.
                            "bookshelf" -> "settings"
                            "downloader" -> "providers"
                            else -> error("Unknown service")
                        }
                        val test = """{"kind":"request","engine":"$id","method":"$method","params":{},"id":1}"""
                        val probe = org.json.JSONObject(String(service.call(test.toByteArray()), Charsets.UTF_8))
                        require(probe.getLong("id") == 1L && probe.has("ok"))
                        if (id == "dj") {
                            // Enumerating outputs needs the service process's own Android context.
                            val devices = """{"kind":"request","engine":"dj","method":"outputs","params":{},"id":2}"""
                            val answer = org.json.JSONObject(String(service.call(devices.toByteArray()), Charsets.UTF_8))
                            require(answer.getLong("id") == 2L && answer.getJSONArray("ok").length() > 0)
                        }
                        android.util.Log.i("AmpAddons", "$id ready")
                        if (connections[id] === this && finished.compareAndSet(false,true)) {
                            services[id] = service
                            invoke.resolveObject(String(result, Charsets.UTF_8))
                        }
                    } catch (_: Exception) {
                        if (finished.compareAndSet(false,true)) invoke.reject("Android service startup failed.")
                    }
                }
            }
            override fun onServiceDisconnected(name: ComponentName) {
                if (connections.remove(id,this)) {
                    services.remove(id)
                    activity.unbindService(this)
                }
            }
        }
        connections.put(id,conn)?.let { activity.unbindService(it) }
        if (!activity.bindService(Intent().setComponent(ComponentName(s.packageName,s.name)),conn,android.content.Context.BIND_AUTO_CREATE)) {
            connections.remove(id,conn)
            return invoke.reject("Android refused this service.")
        }
        mainHandler.postDelayed({
            if (finished.compareAndSet(false,true)) {
                if (connections.remove(id,conn)) activity.unbindService(conn)
                invoke.reject("Android service timed out.")
            }
        },5000)
    }

    @Command
    fun disconnectAddon(invoke: Invoke) {
        val id = invoke.getArgs().getString("id")
        services.remove(id)
        connections.remove(id)?.let { activity.unbindService(it) }
        invoke.resolveObject(true)
    }

    @Command
    fun callAddon(invoke: Invoke) {
        val args = invoke.getArgs()
        worker.execute {
            try {
                val data = args.getString("data").toByteArray()
                require(data.size <= limit)
                val id = args.getString("id")
                val target=id
                val service=requireNotNull(services[target])
                val message=org.json.JSONObject(args.getString("data"))
                val result=if(target=="dj" && message.optString("method")=="load_file"){
                    opened.duplicate(message.getJSONObject("params").getString("path")).use { service.callFile(data,it) }
                } else if (target == "lab" && message.optString("method") == "import_download") {
                    val inbox = File(File(activity.applicationInfo.dataDir).canonicalFile, "engines/lab/inbox")
                    val file = File(message.getJSONObject("params").getString("path"))
                    if (file.parentFile != inbox || file.canonicalFile != file || !file.isFile) {
                        return@execute invoke.reject("Invalid staged Lab file.")
                    }
                    android.os.ParcelFileDescriptor.open(file, android.os.ParcelFileDescriptor.MODE_READ_ONLY).use {
                        service.callFile(data, it)
                    }
                } else if (target == "downloader" && message.optString("method") in setOf("inspect_source", "add_source")) {
                    val source = stagedSource
                    if (source == null || message.getJSONObject("params").getString("path") != source.absolutePath ||
                        source.canonicalFile != source || !source.isFile) {
                        return@execute invoke.reject("Select the source again.")
                    }
                    try {
                        android.os.ParcelFileDescriptor.open(source, android.os.ParcelFileDescriptor.MODE_READ_ONLY).use {
                            service.callFile(data, it)
                        }
                    } finally {
                        // Preserve the private, reviewed selection until approval or the next picker.
                        if (message.optString("method") == "add_source" && stagedSource == source) {
                            stagedSource = null
                            source.delete()
                            source.parentFile?.delete()
                        }
                    }
                } else service.call(data)
                require(result.size <= limit)
                invoke.resolveObject(String(result, Charsets.UTF_8))
            } catch (_: IllegalArgumentException) { invoke.reject("too_large") }
              catch (_: Exception) { invoke.reject("Android service unavailable.") }
        }
    }

    @Command
    fun addonStaging(invoke: Invoke) {
        invoke.resolveObject(File(activity.filesDir, "amp-updates").canonicalPath)
    }

    @Command
    fun removeAddon(invoke: Invoke) {
        val service = discover()[invoke.getArgs().getString("id")] ?: return invoke.reject("Missing add-on.")
        startActivityForResult(invoke, Intent(Intent.ACTION_DELETE, android.net.Uri.parse("package:" + service.packageName))
            .putExtra(Intent.EXTRA_RETURN_RESULT, true), "addonResult")
    }

    @ActivityCallback
    fun addonResult(invoke: Invoke, result: ActivityResult) {
        invoke.resolveObject(result.resultCode == Activity.RESULT_OK)
    }

    private var importingApk: File? = null

    @Command
    fun pickAddon(invoke: Invoke) {
        val picker = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "application/vnd.android.package-archive"
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        startActivityForResult(invoke, picker, "addonPicked")
    }

    @ActivityCallback
    fun addonPicked(invoke: Invoke, result: ActivityResult) {
        if (result.resultCode != Activity.RESULT_OK) return invoke.resolveObject(false)
        if (importingApk != null) return invoke.reject("Finish the current installation first.")
        val uri = result.data?.data
        if (uri == null || uri.scheme != "content") return invoke.reject("Choose a local add-on APK.")
        val apk = try {
            File.createTempFile("import-", ".apk", File(activity.filesDir, "amp-updates").apply { mkdirs() })
        } catch (_: Exception) { return invoke.reject("Cannot stage this APK.") }
        importingApk = apk
        worker.execute {
            try {
                requireNotNull(activity.contentResolver.openInputStream(uri)).use { input ->
                    apk.outputStream().use { output ->
                        val buffer = ByteArray(65536)
                        var size = 0L
                        while (true) {
                            val count = input.read(buffer)
                            if (count < 0) break
                            size += count
                            require(size <= 512L * 1024 * 1024)
                            output.write(buffer, 0, count)
                        }
                    }
                }
                val intent = verifiedInstaller(apk, null)
                mainHandler.post {
                    try {
                        startActivityForResult(invoke, intent.putExtra(Intent.EXTRA_RETURN_RESULT, true), "importResult")
                    } catch (_: Exception) { rejectImport(invoke) }
                }
            } catch (_: Exception) { mainHandler.post { rejectImport(invoke) } }
        }
    }

    private fun rejectImport(invoke: Invoke) {
        importingApk?.delete()
        importingApk = null
        invoke.reject("Choose a newer signed AMP Verse add-on APK.")
    }

    @ActivityCallback
    fun importResult(invoke: Invoke, result: ActivityResult) {
        importingApk?.delete()
        importingApk = null
        addonResult(invoke, result)
    }

    @Command
    fun install(invoke: Invoke) {
        try {
            val id = invoke.getArgs().optString("addon", "")
            require(id.isEmpty() || id in addonIds)
            val apk = File(activity.filesDir, if (id.isEmpty()) "amp-updates/pending.apk" else "amp-updates/$id/pending.apk")
            require(apk.isFile && apk.canonicalPath == File(invoke.getArgs().getString("path")).canonicalPath)
            val intent = verifiedInstaller(apk, id)
            if (id.isEmpty()) {
                activity.startActivity(intent)
                invoke.resolve()
            } else {
                startActivityForResult(invoke, intent.putExtra(Intent.EXTRA_RETURN_RESULT, true), "addonResult")
            }
        } catch (_: Exception) {
            invoke.reject("Cannot open Android update.")
        }
    }

    @Suppress("DEPRECATION")
    private fun verifiedInstaller(apk: File, expected: String?): Intent {
        val pm = activity.packageManager
        val current = pm.getPackageInfo(activity.packageName, PackageManager.GET_SIGNATURES)
        val update = requireNotNull(pm.getPackageArchiveInfo(apk.path, PackageManager.GET_SIGNATURES))
        val id = expected ?: update.packageName.removePrefix(current.packageName + ".addon.").also {
            require(it in addonIds)
        }
        if (id.isEmpty()) {
            require(update.packageName == current.packageName && update.versionCode > current.versionCode)
        } else {
            require(update.packageName == current.packageName + ".addon." + id)
            val prior = try { pm.getPackageInfo(update.packageName, 0).versionCode }
                catch (_: PackageManager.NameNotFoundException) { 0 }
            require(update.versionCode > prior)
        }
        val installedSigner = requireNotNull(current.signatures?.singleOrNull())
        require(update.signatures?.singleOrNull() == installedSigner)
        val uri = FileProvider.getUriForFile(activity, activity.packageName + ".updates", apk)
        return Intent(Intent.ACTION_VIEW)
            .setDataAndType(uri, "application/vnd.android.package-archive")
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    }
}
