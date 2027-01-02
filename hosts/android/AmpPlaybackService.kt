package cloud.gitwide.ampverse.v2

import android.app.*
import android.content.*
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.*
import android.net.ConnectivityManager
import android.net.Network
import android.net.wifi.WifiManager
import android.os.*
import android.support.v4.media.MediaMetadataCompat as Metadata
import android.support.v4.media.session.MediaSessionCompat as Session
import android.support.v4.media.session.PlaybackStateCompat as State
import android.util.Base64
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import androidx.core.graphics.drawable.toBitmap
import androidx.media.app.NotificationCompat.MediaStyle
import org.json.JSONObject

// The foreground service lives in the same process as Core. No WebView callbacks
// or exported command receiver are needed to keep audio and controls alive.
@androidx.annotation.Keep
class AmpPlaybackService : Service(), AudioManager.OnAudioFocusChangeListener {
    companion object {
        private const val CHANNEL = "playback"
        private const val ID = 127
        private const val MIX = "amp.mix"
        private const val BACK = "amp.book.back"
        private const val FORWARD = "amp.book.forward"
        private var instance: AmpPlaybackService? = null
        private var starting = false
        private var runningMix = false
        private val pending = mutableMapOf<String, JSONObject>()

        // Called on the main looper, including during asynchronous service startup.
        fun event(context: Context, topic: String, data: JSONObject) {
            AmpLibraryService.event(topic,data)
            if (topic == "dj.ai.plan") runningMix = data.optBoolean("running")
            instance?.let { it.receive(topic,data); return }
            if (topic == "remote.state") {
                remote(context,data)
                return
            }
            if (starting || topic == "player.state" || topic == "player.preparing") pending[topic] = data
            if (!starting && PlaybackStart.startsService(topic, data.optString("state"))) {
                starting = true
                try {
                    ContextCompat.startForegroundService(context,Intent(context,AmpPlaybackService::class.java))
                } catch (_: IllegalStateException) {
                    starting = false
                    pending.clear()
                }
            }
        }

        @JvmStatic fun carTransport(command:Int, ms:Long) {
            if (Looper.myLooper() != Looper.getMainLooper()) {
                Handler(Looper.getMainLooper()).post { carTransport(command,ms) }
                return
            }
            instance?.cancelResume()
            transport(command,ms,false)
        }
        @JvmStatic fun carEvent(context:Context, topic:String, data:JSONObject) = event(context,topic,data)
        @JvmStatic private external fun transport(command: Int, ms: Long, remote: Boolean)
        private var server: Session? = null
        private var serverName = ""
        private var serverCover: String? = null
        private var serverArt: Bitmap? = null
        private fun watchArt(uri: String?): Bitmap? {
            if (serverCover == uri) return serverArt
            serverCover = uri
            serverArt = uri?.let {
                runCatching {
                    val bytes = Base64.decode(it.substringAfter(','), Base64.DEFAULT)
                    val options = BitmapFactory.Options().apply { inJustDecodeBounds = true }
                    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options)
                    if (options.outWidth in 1..512 && options.outHeight in 1..512)
                        BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
                    else null
                }.getOrNull()
            }
            return serverArt
        }
        private fun remote(context: Context, data: JSONObject) {
            val name = data.optString("name")
            if (name != serverName || data.optString("state") !in listOf("playing","paused")) {
                server?.release()
                server = null
                watchArt(null)
                if (name.isBlank() || data.optString("state") !in listOf("playing","paused")) return
            }
            serverName = name
            val label = "AMP Verse · $name"
            val session = server ?: Session(context.applicationContext,label).also {
                it.setCallback(Controls(true))
                it.setPlaybackToRemote(object: androidx.media.VolumeProviderCompat(androidx.media.VolumeProviderCompat.VOLUME_CONTROL_FIXED,1,1){})
                it.isActive = true
                server = it
            }
            val position = data.optJSONObject("position")
            session.setMetadata(Metadata.Builder()
                .putString(Metadata.METADATA_KEY_TITLE, data.optString("title",label).ifBlank { label })
                .putString(Metadata.METADATA_KEY_ARTIST, data.optString("artist",label).ifBlank { label })
                .putString(Metadata.METADATA_KEY_ALBUM, label)
                .putBitmap(Metadata.METADATA_KEY_ALBUM_ART, watchArt(data.optString("art").takeIf { it.startsWith("data:image/png;base64,") }))
                .putLong(Metadata.METADATA_KEY_DURATION, millis(position,"duration")).build())
            session.setPlaybackState(state(data.optString("state"),millis(position,"seconds"),false))
        }

        private fun millis(obj: JSONObject?, key: String) = ((obj?.optDouble(key,0.0) ?: 0.0)*1000).toLong()
        private fun state(status:String, position:Long, mix:Boolean, book:Boolean=false, rate:Float=1f): State {
            val playing = status == "playing"
            val code = when(status) {
                "playing" -> State.STATE_PLAYING
                "paused" -> State.STATE_PAUSED
                "buffering" -> State.STATE_BUFFERING
                else -> State.STATE_STOPPED
            }
            val steps = if(book) State.ACTION_REWIND or State.ACTION_FAST_FORWARD else State.ACTION_SKIP_TO_PREVIOUS or State.ACTION_SKIP_TO_NEXT
            val actions = State.ACTION_PLAY_PAUSE or State.ACTION_SEEK_TO or steps or State.ACTION_STOP or (if(PlaybackStart.canPause(status)) State.ACTION_PAUSE else State.ACTION_PLAY)
            val builder = State.Builder().setActions(actions).setState(code,position,if(playing) rate else 0f)
            if (book) {
                builder.addCustomAction(BACK,"Back 15 seconds",android.R.drawable.ic_media_rew)
                builder.addCustomAction(FORWARD,"Forward 30 seconds",android.R.drawable.ic_media_ff)
            } else if (mix) builder.addCustomAction(MIX,"DJ⚡Ai: mix next",R.drawable.ic_stat_amp)
            return builder.build()
        }
    }

    private class Controls(private val remote:Boolean): Session.Callback() {
        private fun send(command:Int, ms:Long=0) {
            if (!remote) instance?.cancelResume()
            transport(command,ms,remote)
        }
        override fun onPlay() = send(1)
        override fun onPause() = send(2)
        override fun onStop() = send(0)
        private fun book() = !remote && instance?.book == true
        override fun onSkipToPrevious() = send(if(book()) 7 else 3)
        override fun onSkipToNext() = send(if(book()) 8 else 4)
        override fun onRewind() { if(book()) send(7) }
        override fun onFastForward() { if(book()) send(8) }
        override fun onSeekTo(pos:Long) {
            val local = instance
            if (!remote && local != null && local.book) {
                send(5,local.chapterStart + pos.coerceIn(0L,(local.duration-1).coerceAtLeast(0L)))
            } else send(5,pos)
        }
        override fun onCustomAction(action:String, extras:Bundle?) {
            if (book() && action == BACK) send(7)
            if (book() && action == FORWARD) send(8)
            if (!remote && action == MIX && instance?.mix == true) send(6)
        }
    }

    private lateinit var session:Session
    private val handler = Handler(Looper.getMainLooper())
    private val audio by lazy { getSystemService(Context.AUDIO_SERVICE) as AudioManager }
    private val wake by lazy {
        (getSystemService(Context.POWER_SERVICE) as PowerManager)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK,"AMPVerse:playback").apply { setReferenceCounted(false) }
    }
    @Suppress("DEPRECATION")
    private val wifi by lazy {
        (applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager)
            ?.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF,"AMPVerse:stream")?.apply { setReferenceCounted(false) }
    }
    private val icon by lazy { applicationInfo.loadIcon(packageManager).toBitmap(192,192) }
    private var art:Bitmap? = null
    private var song = ""
    private var title = "AMP Verse"
    private var artist = ""
    private var album = ""
    private var duration = 0L
    private var position = 0L
    private var book = false
    private var chapterStart = 0L
    private var rate = 1f
    private var status = "stopped"
    private var mix = runningMix
    private var focused = false
    private val interruption = FocusInterruption()
    private var focusRequest:AudioFocusRequest? = null
    private val startup = PlaybackStart()
    private val expire = Runnable {
        startup.cancel()
        if (status != "playing") stopSelf()
    }
    private fun cancelResume() {
        if (!interruption.pending()) return
        interruption.cancel()
        abandon()
        if (status != "playing") {
            handler.removeCallbacks(expire)
            handler.postDelayed(expire,600000L)
        }
    }
    private val noisy = object:BroadcastReceiver(){
        override fun onReceive(c:Context,i:Intent){
            if (i.action == AudioManager.ACTION_AUDIO_BECOMING_NOISY) {
                cancelResume()
                if(PlaybackStart.canPause(status)) transport(2,0,false)
            }
        }
    }

    override fun onBind(intent:Intent?):IBinder? = null

    private var routes: ConnectivityManager? = null
    private val routeCallback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) {
            // Wake the cache even when the WebView is asleep. Never resume a paused player.
            transport(9, 0, false)
        }
    }

    override fun onCreate(){
        super.onCreate()
        if (Build.VERSION.SDK_INT >= 26) getSystemService(NotificationManager::class.java)
            .createNotificationChannel(NotificationChannel(CHANNEL,"Playback",NotificationManager.IMPORTANCE_LOW))
        session = Session(this,"AMP Verse")
        session.setCallback(Controls(false))
        session.isActive = true
        ContextCompat.registerReceiver(this,noisy,IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY),ContextCompat.RECEIVER_NOT_EXPORTED)
        instance = this
        starting = false
        metadata()
        startForeground(ID,notification())
        if (Build.VERSION.SDK_INT >= 24) {
            routes = runCatching {
                getSystemService(ConnectivityManager::class.java).also {
                    it.registerDefaultNetworkCallback(routeCallback)
                }
            }.getOrNull()
        }
        pending.remove("player.preparing")?.let { receive("player.preparing", it) }
        pending.toMap().also { pending.clear() }.forEach { (topic,data) -> receive(topic,data) }
    }

    override fun onStartCommand(intent:Intent?,flags:Int,startId:Int):Int {
        if(intent?.action != null) cancelResume()
        when(intent?.action){
            "previous" -> transport(if(book) 7 else 3,0,false)
            "next" -> transport(if(book) 8 else 4,0,false)
            "toggle" -> {
                transport(if(PlaybackStart.canPause(status)) 2 else 1,0,false)
            }
            "stop" -> transport(0,0,false)
        }
        return START_NOT_STICKY
    }

    private fun receive(topic:String,data:JSONObject){
        when(topic){
            "player.preparing" -> {
                startup.begin()
                handler.removeCallbacks(expire)
                handler.postDelayed(expire, PlaybackStart.idleDelayMs("stopped", true))
                holdLocks()
                return
            }
            "remote.state" -> return remote(this,data)
            "player.state" -> {
                val id = data.optString("song")
                if(song!=id){
                    cancelResume()
                    song=id; title="AMP Verse"; artist=""; album=""; art=null; position=0; duration=0
                }
                val chapter=data.optJSONObject("book")
                book=chapter!=null
                chapterStart=millis(chapter,"start")
                rate=chapter?.optDouble("rate",1.0)?.toFloat() ?: 1f
                if (chapter!=null) {
                    title=chapter.optString("chapter")
                    artist=chapter.optString("title")
                    duration=(millis(chapter,"end")-chapterStart).coerceAtLeast(0L)
                    position=(millis(chapter,"position")-chapterStart).coerceIn(0L,duration)
                }
                val previous=status
                status=PlaybackStart.sessionState(data.optString("state"), data.optBoolean("advancing_stream"))
                if (startup.awaitPlayback(status)) return
                handler.removeCallbacks(expire)
                if(status=="playing"){
                    if (interruption.pending() && previous == "paused") cancelResume()
                    if(!focus()) {
                        transport(2,0,false)
                        return
                    }
                    holdLocks()
                } else if(status=="buffering") {
                    holdLocks()
                    handler.postDelayed(expire, PlaybackStart.idleDelayMs("stopped", true))
                } else {
                    if (status != "stopped") releaseLocks()
                    if(status!="paused") interruption.cancel()
                    if(status=="paused" && interruption.paused()) {
                        transport(1,0,false)
                    } else if(!interruption.pending()) {
                        abandon()
                    }
                    if(!interruption.pending()) {
                        val delay = PlaybackStart.idleDelayMs(status, data.optBoolean("advancing_stream"))
                        handler.postDelayed(expire, delay)
                    }
                }
            }
            "player.position" -> {
                val length=if(book) duration else millis(data,"duration")
                position=if(book) (millis(data,"seconds")-chapterStart).coerceIn(0L,length) else millis(data,"seconds")
                if(length!=duration){duration=length;metadata()}
                session.setPlaybackState(state(status,position,mix,book,rate))
                return
            }
            "metadata" -> {
                if(data.optString("song")!=song) return
                title=data.optString("title","AMP Verse")
                artist=data.optString("artist").takeUnless { it=="null" }.orEmpty()
                album=data.optString("album").takeUnless { it=="null" }.orEmpty()
            }
            "artwork" -> {
                if(data.optString("song")!=song) return
                art=runCatching {
                    val bytes=Base64.decode(data.getString("art").substringAfter(','),Base64.DEFAULT)
                    BitmapFactory.decodeByteArray(bytes,0,bytes.size)
                }.getOrNull()
            }
            "dj.ai.plan" -> mix=data.optBoolean("running")
            else -> return
        }
        metadata()
        session.setPlaybackState(state(status,position,mix,book,rate))
        startForeground(ID,notification())
    }

    private fun metadata(){
        session.setMetadata(Metadata.Builder()
            .putString(Metadata.METADATA_KEY_TITLE,title)
            .putString(Metadata.METADATA_KEY_ARTIST,artist)
            .putString(Metadata.METADATA_KEY_ALBUM,album)
            .putBitmap(Metadata.METADATA_KEY_ALBUM_ART,art ?: icon)
            .putLong(Metadata.METADATA_KEY_DURATION,duration).build())
    }
    private fun notification():Notification {
        val flags=PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        fun action(id:String)=PendingIntent.getService(this,0,Intent(this,AmpPlaybackService::class.java).setAction(id),flags)
        val playing=PlaybackStart.canPause(status)
        val builder=NotificationCompat.Builder(this,CHANNEL)
            .setSmallIcon(R.drawable.ic_stat_amp).setLargeIcon(art ?: icon)
            .setContentTitle(title).setContentText(artist).setOnlyAlertOnce(true)
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC).setOngoing(playing)
            .setStyle(MediaStyle().setMediaSession(session.sessionToken).setShowActionsInCompactView(0,1,2))
            .addAction(if(book) android.R.drawable.ic_media_rew else android.R.drawable.ic_media_previous,if(book) "Back 15 seconds" else "Previous",action("previous"))
            .addAction(if(playing) android.R.drawable.ic_media_pause else android.R.drawable.ic_media_play,
                if(playing) "Pause" else "Play",action("toggle"))
            .addAction(if(book) android.R.drawable.ic_media_ff else android.R.drawable.ic_media_next,if(book) "Forward 30 seconds" else "Next",action("next"))
            .addAction(android.R.drawable.ic_delete,"Stop",action("stop"))
        packageManager.getLaunchIntentForPackage(packageName)?.let {
            builder.setContentIntent(PendingIntent.getActivity(this,0,it,flags))
        }
        return builder.build()
    }

    @Suppress("DEPRECATION")
    private fun focus():Boolean {
        if(focused) return true
        val result=if(Build.VERSION.SDK_INT>=26){
            // Music uses Android's automatic ducking for navigation prompts.
            val request=AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build())
                .setOnAudioFocusChangeListener(this,handler).build()
            focusRequest=request
            audio.requestAudioFocus(request)
        }else audio.requestAudioFocus(this,AudioManager.STREAM_MUSIC,AudioManager.AUDIOFOCUS_GAIN)
        focused=result==AudioManager.AUDIOFOCUS_REQUEST_GRANTED
        return focused
    }
    @Suppress("DEPRECATION")
    private fun abandon(){
        if(!focused) return
        if(Build.VERSION.SDK_INT>=26) focusRequest?.let {audio.abandonAudioFocusRequest(it)}
        else audio.abandonAudioFocus(this)
        focused=false
    }
    override fun onAudioFocusChange(change:Int){
        when(change){
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> if(interruption.lose(PlaybackStart.canPause(status))){
                transport(2,0,false)
            }
            AudioManager.AUDIOFOCUS_GAIN -> if(interruption.gain()){
                handler.postDelayed(expire,600000L)
                transport(1,0,false)
            }
            AudioManager.AUDIOFOCUS_LOSS -> {
                cancelResume()
                abandon()
                if(PlaybackStart.canPause(status)) transport(2,0,false)
            }
        }
    }
    private fun holdLocks(){
        if(!wake.isHeld) wake.acquire()
        wifi?.let { if(!it.isHeld) it.acquire() }
    }
    private fun releaseLocks(){
        if(wake.isHeld) wake.release()
        wifi?.let { if(it.isHeld) it.release() }
    }
    override fun onDestroy(){
        handler.removeCallbacks(expire)
        instance=null
        interruption.cancel()
        releaseLocks()
        abandon()
        routes?.unregisterNetworkCallback(routeCallback)
        unregisterReceiver(noisy)
        session.release()
        super.onDestroy()
    }
}
