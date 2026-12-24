package cloud.gitwide.ampverse.v2

import android.app.Activity
import android.content.*
import android.content.pm.PackageManager
import android.os.ParcelFileDescriptor
import android.provider.OpenableColumns
import android.system.Os
import android.system.OsConstants
import java.io.File
import org.json.JSONObject

// Retain the selection while Preview can still hand it to Player or DJ.
class OpenedFile(private val activity:Activity) {
    private var held: ParcelFileDescriptor? = null
    private val dj = ComponentName(activity,activity.packageName+".OpenDj")
    private val temp = File(activity.cacheDir,"opened")
    init { temp.listFiles()?.filter { it.name.startsWith("selection-") }?.forEach { it.delete() } }

    fun refresh(enabled:Boolean) {
        val pm=activity.packageManager
        val target=if(enabled) PackageManager.COMPONENT_ENABLED_STATE_ENABLED else PackageManager.COMPONENT_ENABLED_STATE_DISABLED
        if(pm.getComponentEnabledSetting(dj)!=target) pm.setComponentEnabledSetting(dj,target,PackageManager.DONT_KILL_APP)
    }
    @Synchronized fun close(){ held?.close();held=null }
    @Synchronized fun duplicate(path:String):ParcelFileDescriptor{
        val fd=requireNotNull(held)
        require(path=="/proc/self/fd/"+fd.fd)
        return ParcelFileDescriptor.dup(fd.fileDescriptor)
    }
    @Synchronized fun read(intent:Intent):String? {
        if(intent.action!=Intent.ACTION_VIEW) return null
        val mode=when(intent.component?.className?.substringAfterLast('.')){
            "OpenPlayer"->"player"
            "OpenPreview"->"preview"
            "OpenDj"->"dj"
            else->return null
        }
        val uri=intent.data?:return null
        val resolver=activity.contentResolver
        val name=when(uri.scheme){
            "content"->{
                if(uri.authority?.startsWith(activity.packageName)==true) return null
                runCatching {
                    resolver.query(uri,arrayOf(OpenableColumns.DISPLAY_NAME),null,null,null)?.use {
                        if(it.moveToFirst() && it.columnCount > 0) it.getString(0) else null
                    }
                }.getOrNull()
            }
            "file"->{
                val file=File(uri.path?:return null).canonicalFile
                if(!file.path.startsWith("/storage/")||!file.isFile) return null
                file.name
            }
            else->return null
        }?.take(512)?:"Audio"
        val descriptor=resolver.openFileDescriptor(uri,"r")?:return null
        val ready=if(runCatching{Os.lseek(descriptor.fileDescriptor,0,OsConstants.SEEK_SET)}.isSuccess) descriptor else {
            ParcelFileDescriptor.AutoCloseInputStream(descriptor).use { input->
                temp.mkdirs()
                val copy=File.createTempFile("selection-",".audio",temp)
                try{
                    copy.outputStream().use { out->
                        val buffer=ByteArray(65536)
                        var bytes=0L
                        while(true){
                            val count=input.read(buffer)
                            if(count<0) break
                            bytes+=count
                            require(bytes<=256L*1024*1024)
                            out.write(buffer,0,count)
                        }
                    }
                    ParcelFileDescriptor.open(copy,ParcelFileDescriptor.MODE_READ_ONLY)
                }finally{copy.delete()}
            }
        }
        held?.close()
        held=ready
        return JSONObject().put("mode",mode).put("path","/proc/self/fd/"+ready.fd).put("name",name).toString()
    }
}
