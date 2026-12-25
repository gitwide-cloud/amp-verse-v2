package cloud.gitwide.ampverse.v2;

import android.os.Looper;
import androidx.media3.common.*;
import com.google.common.util.concurrent.*;
import java.util.*;
import org.json.JSONObject;
import static cloud.gitwide.ampverse.v2.AutoCatalog.*;

/** A transport adapter only. PCM, queue ownership and timing always stay in Core. */
final class AutoPlayer extends SimpleBasePlayer {
    private final AmpLibraryService owner;
    private Row pending, selected;
    private MediaItem current;
    private List<MediaItem> next=Collections.emptyList();
    private int start,repeat;
    private boolean playing,book,shuffle;
    boolean mixing;
    float rate=1;
    private long position,duration,chapter;
    private PlaybackException failure;
    private String song="";
    AutoPlayer(AmpLibraryService service) { super(Looper.getMainLooper()); owner=service; }
    String browseParent(){ return queueParent(selected); }
    boolean spoken(){return book || selected!=null && selected.spoken();}
    private static long ms(JSONObject o,String field){return (long)(1000*o.optDouble(field,0));}
    void receive(String topic,JSONObject data){
        boolean was=spoken(),dj=mixing;
        float old=rate;
        switch(topic) {
            case "player.state":
                JSONObject info=data.optJSONObject("book");
                book=info!=null;
                chapter=book?ms(info,"start"):0;
                String id=text(data,"song");
                if(!id.equals(song)){
                    song=id; position=duration=0;
                    if(selected!=null && selected.spoken() && !book && !id.equals(selected.key)) selected=null;
                    if(!id.isEmpty() && selected==null)
                        current=AmpLibraryService.media(item("library","song",id,"AMP Verse","Songs"),null);
                }
                if(book){
                    rate=(float)info.optDouble("rate",1);
                    duration=Math.max(0,ms(info,"end")-chapter);
                    title(text(info,"chapter"),text(info,"title"));
                } else if(!spoken()) rate=1;
                playing=text(data,"state").equals("playing");
                if(playing) failure=null;
                if(data.has("shuffle")) shuffle=data.optBoolean("shuffle");
                if(data.has("repeat")) repeat="one".equals(text(data,"repeat"))?REPEAT_MODE_ONE:
                        "all".equals(text(data,"repeat"))?REPEAT_MODE_ALL:REPEAT_MODE_OFF;
                break;
            case "metadata":
                if(!song.equals(text(data,"song")))return;
                title(text(data,"title"),text(data,"artist"));break;
            case "player.position":
                if(!book) duration=ms(data,"duration");
                position=Math.max(0,ms(data,"seconds")-chapter);break;
            case "dj.ai.plan":mixing=data.optBoolean("running");break;
            default:return;
        }
        if(spoken()!=was || old!=rate || dj!=mixing)owner.actions();
        invalidateState();
    }
    // Retire only the projection. Phone playback, focus and wake locks stay intact.
    void disconnect(){
        playing=book=mixing=false;
        song="";
        position=duration=chapter=0;
        current=null;
        selected=pending=null;
        failure=null;
        next=Collections.emptyList();
        rate=1;
        owner.actions();
        invalidateState();
    }
    void select(MediaItem entry,Row row){
        current=entry;
        pending=selected=row;
        failure=null;
        next=Collections.emptyList();
        position=duration=0;
        rate=1;
        book=row.kind.equals("book");
        owner.actions();
        invalidateState();
    }
    private void title(String title,String artist) {
        if(current!=null && !title.isEmpty()) current=current.buildUpon().setMediaMetadata(
            current.mediaMetadata.buildUpon().setTitle(title).setArtist(artist).build()).build();
    }
    void queue(List<MediaItem> tail,int offset){
        next=tail; start=offset;
        invalidateState();
    }
    @Override protected State getState(){
        Commands.Builder commands=new Commands.Builder().addAll(COMMAND_PLAY_PAUSE,COMMAND_PREPARE,COMMAND_STOP,
            COMMAND_RELEASE,COMMAND_GET_CURRENT_MEDIA_ITEM,COMMAND_GET_TIMELINE,COMMAND_GET_METADATA,COMMAND_SET_MEDIA_ITEM,
            COMMAND_SEEK_TO_PREVIOUS,COMMAND_SEEK_TO_NEXT,COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM,COMMAND_SEEK_TO_NEXT_MEDIA_ITEM,
            COMMAND_SEEK_TO_MEDIA_ITEM,COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM,COMMAND_SET_SHUFFLE_MODE,COMMAND_SET_REPEAT_MODE);
        if(spoken()) commands.add(COMMAND_SET_SPEED_AND_PITCH);
        State.Builder state=new State.Builder().setAvailableCommands(commands.build())
            .setPlayWhenReady(playing,PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST)
            .setPlaybackParameters(new PlaybackParameters(rate))
            .setRepeatMode(repeat).setShuffleModeEnabled(shuffle);
        if(failure!=null) return state.setPlayerError(failure).setPlaybackState(STATE_IDLE).build();
        if(current==null) return state.setPlaybackState(STATE_IDLE).build();
        List<MediaItemData> queue=new ArrayList<>();
        queue.add(new MediaItemData.Builder(current.mediaId+"/current").setMediaItem(current)
            .setIsSeekable(true).setDurationUs(duration>0?duration*1000:C.TIME_UNSET).build());
        if(!spoken()) for(MediaItem entry:next)
            queue.add(new MediaItemData.Builder(queue.size()).setMediaItem(entry).build());
        return state.setPlaylist(queue).setPlaybackState(STATE_READY)
            .setCurrentMediaItemIndex(0).setContentPositionMs(position).build();
    }
    private static ListenableFuture<?> done(){return Futures.immediateVoidFuture();}
    private ListenableFuture<?> transport(int action,long time){
        owner.transport(action,time);
        return done();
    }
    @Override protected ListenableFuture<?> handleSetMediaItems(List<MediaItem> list,int index,long ms){
        if(list.isEmpty()) return done();
        MediaItem entry=list.get(Math.max(0,index));
        Row row=owner.catalog.lookup(entry.mediaId);
        if(row==null)return done();
        select(entry,row);
        return playing?handleSetPlayWhenReady(true):done();
    }
    @Override protected ListenableFuture<?> handleSetPlayWhenReady(boolean ready){
        if(!ready || pending==null) return transport(ready?1:2,0);
        Row row=pending;
        pending=null;
        return owner.io.submit(()->{
            if(owner.catalog.play(row)) owner.save(row);
            else {
                String reason=owner.catalog.takeNotice();
                owner.main.post(()->{
                    playing=false;
                    failure=new PlaybackException(reason.isEmpty()?"Unable to play this selection":reason,
                            null,PlaybackException.ERROR_CODE_IO_FILE_NOT_FOUND);
                    invalidateState();
                });
            }
        });
    }
    @Override protected ListenableFuture<?> handleSeek(int index,long time,int command){
        if(command==COMMAND_SEEK_TO_NEXT || command==COMMAND_SEEK_TO_NEXT_MEDIA_ITEM) return transport(4,0);
        if(command==COMMAND_SEEK_TO_PREVIOUS || command==COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM) return transport(3,0);
        if(index>0 && index<=next.size())return owner.io.submit(()->owner.catalog.call("player","play","queue_index",start+index));
        return transport(5,chapter+Math.max(0,time));
    }
    @Override protected ListenableFuture<?> handleSetShuffleModeEnabled(boolean enabled){
        return owner.io.submit(()->{
            if(owner.catalog.call("player","set_shuffle","on",enabled)!=null)
                owner.main.post(()->{shuffle=enabled;invalidateState();});
        });
    }
    @Override protected ListenableFuture<?> handleSetRepeatMode(int mode){
        return owner.io.submit(()->{
            if(owner.catalog.call("player","set_repeat","mode",mode==REPEAT_MODE_ALL?"all":mode==REPEAT_MODE_ONE?"one":"off")!=null)
                owner.main.post(()->{repeat=mode;invalidateState();});
        });
    }
    @Override protected ListenableFuture<?> handleSetPlaybackParameters(PlaybackParameters params){
        return owner.io.submit(()->{
            if(owner.catalog.call("player","set_speed","rate",params.speed)!=null)
                owner.main.post(()->{rate=params.speed;owner.actions();invalidateState();});
        });
    }
    boolean custom(String key){
        switch(key){
            case "shuffle":if(spoken())return false;setShuffleModeEnabled(!shuffle);break;
            case "repeat":if(spoken())return false;setRepeatMode((repeat+1)%3);break;
            case "mix":if(!mixing || spoken())return false;transport(6,0);break;
            case "back":case "forward":
                if(!spoken())return false;
                if(book)transport(key.equals("back")?7:8,0);
                else transport(5,Math.max(0,position+(key.equals("back")?-15000:30000)));
                break;
            case "speed":if(!spoken())return false;setPlaybackSpeed(rate<1.25f?1.25f:rate<1.5f?1.5f:rate<2f?2f:1f);break;
            default:return false;
        }
        return true;
    }
    @Override protected ListenableFuture<?> handleStop(){return transport(0,0);}
    @Override protected ListenableFuture<?> handlePrepare(){return done();}
    @Override protected ListenableFuture<?> handleRelease(){return done();}
}
