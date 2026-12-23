package cloud.gitwide.ampverse.v2

import android.app.Activity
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

class UpdateProvider : FileProvider()

@TauriPlugin(permissions = [
    Permission(strings = ["android.permission.READ_MEDIA_AUDIO"], alias = "music"),
    Permission(strings = ["android.permission.READ_EXTERNAL_STORAGE"], alias = "legacyMusic")
])
class UpdatesPlugin(private val activity: Activity) : Plugin(activity) {
    @Command
    fun pickFolder(invoke: Invoke) {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT_TREE)
        val start = invoke.getArgs().optString("start", "")
        if (android.os.Build.VERSION.SDK_INT >= 26 && start.startsWith("/storage/emulated/0/")) {
            val id = "primary:" + start.removePrefix("/storage/emulated/0/")
            intent.putExtra(DocumentsContract.EXTRA_INITIAL_URI,
                DocumentsContract.buildDocumentUri("com.android.externalstorage.documents", id))
        }
        startActivityForResult(invoke, intent, "pickedFolder")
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
            val base = if (volume == "primary") "/storage/emulated/0" else {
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
    fun installed(invoke: Invoke) {
        val pm = activity.packageManager
        val rows = pm.queryIntentServices(Intent("cloud.gitwide.ampverse.ADDON"), PackageManager.GET_META_DATA)
            .mapNotNull { match ->
                val service = match.serviceInfo
                val id = service.packageName.removePrefix("cloud.gitwide.ampverse.v2.addon.")
                if (service.metaData?.getInt("amp.addon.api") != 1 ||
                    !service.exported || !id.matches(Regex("[a-z][a-z0-9]{0,31}"))) return@mapNotNull null
                val pkg = try { pm.getPackageInfo(service.packageName, 0) }
                    catch (_: PackageManager.NameNotFoundException) { return@mapNotNull null }
                mapOf("id" to id, "name" to service.loadLabel(pm).toString().take(96),
                    "version" to (pkg.versionName ?: ""), "publisher" to mapOf("name" to service.packageName),
                    "enabled" to false, "official" to false, "description" to "Installed Android service",
                    "state" to "stopped", "runs_on" to "Android", "size_bytes" to 0,
                    "trust" to "Discovery only", "uses" to emptyMap<String,String>(),
                    "permissions" to emptyList<String>(), "needs" to emptyList<String>(),
                    "provides" to emptyList<String>(), "skin_parts" to emptyList<String>(),
                    "skin_tokens" to emptyList<String>(), "warnings" to listOf("Service control is unavailable."))
            }.distinctBy { it["id"] }
        invoke.resolveObject(rows)
    }

    @Suppress("DEPRECATION")
    @Command
    fun install(invoke: Invoke) {
        try {
            val apk = File(activity.filesDir, "amp-updates/pending.apk")
            require(apk.isFile && apk.canonicalPath == File(invoke.getArgs().getString("path")).canonicalPath)
            val pm = activity.packageManager
            val current = pm.getPackageInfo(activity.packageName, PackageManager.GET_SIGNATURES)
            val update = requireNotNull(pm.getPackageArchiveInfo(apk.path, PackageManager.GET_SIGNATURES))
            require(update.packageName == current.packageName && update.versionCode > current.versionCode)
            val installedSigner = requireNotNull(current.signatures?.singleOrNull())
            require(update.signatures?.singleOrNull() == installedSigner)
            val uri = FileProvider.getUriForFile(activity, activity.packageName + ".updates", apk)
            activity.startActivity(Intent(Intent.ACTION_VIEW)
                .setDataAndType(uri, "application/vnd.android.package-archive")
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION))
            invoke.resolve()
        } catch (_: Exception) {
            invoke.reject("Cannot open Android update.")
        }
    }
}
