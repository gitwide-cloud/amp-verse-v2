package cloud.gitwide.ampverse.v2;

import android.content.*;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import androidx.media3.common.*;
import androidx.media3.session.*;
import androidx.media3.session.MediaSession.ControllerInfo;
import androidx.media3.session.MediaSession.ConnectionResult;
import com.google.common.collect.ImmutableList;
import com.google.common.util.concurrent.*;
import java.util.*;
import java.util.concurrent.*;
import org.json.*;
import static cloud.gitwide.ampverse.v2.AutoCatalog.*;
import static androidx.media3.session.MediaConstants.*;

/** Android Auto draws its own screens. This session projects Core's single transport. */
public class AmpLibraryService extends MediaLibraryService {
    private static final String AUTO=AutoProjection.PACKAGE;
    private static final String[] ACTIONS={"shuffle","repeat","mix","back","forward","speed"};
    private static volatile AmpLibraryService live;
    final Handler main=new Handler(Looper.getMainLooper());
    final ListeningExecutorService io=MoreExecutors.listeningDecorator(Executors.newSingleThreadExecutor());
    private MediaLibrarySession session;
    private AmpAutoCore core;
    AutoCatalog catalog;
    AutoPlayer player;
    private SharedPreferences prefs;
    private final AutoProjection projection=new AutoProjection();
    private String priorState="";
    private String priorSong="";
    private volatile String autoTarget;

    AutoCatalog.Backend createBackend(){
        core=new AmpAutoCore(this);
        return core;
    }
    void transport(int action,long time) { AmpPlaybackService.carTransport(action,time); }

    @Override public void onCreate(){
        super.onCreate();
        prefs=getSharedPreferences("android-auto",MODE_PRIVATE);
        catalog=new AutoCatalog(createBackend());
        player=new AutoPlayer(this);
        session=new MediaLibrarySession.Builder(this,player,new Browser()).build();
        live=this;
        actions();
    }

    @Override public MediaLibrarySession onGetSession(ControllerInfo c){
        return !AmpArtworkProvider.television(this) && trusted(c)?session:null;
    }

    private boolean trusted(ControllerInfo c){
        if(c.getUid()==android.os.Process.myUid() || c.isTrusted()) return true;
        String[] apps=getPackageManager().getPackagesForUid(c.getUid());
        return AUTO.equals(c.getPackageName()) && apps!=null && Arrays.asList(apps).contains(AUTO);
    }

    // AmpPlaybackService owns the notification, focus, disconnect handling and wake locks.
    @Override public void onUpdateNotification(MediaSession s,boolean foreground) {}

    static void event(String topic,JSONObject data){
        AmpLibraryService current=live;
        if(current!=null && current.projection.active()) current.player.receive(topic,data);
    }

    private boolean current(long token){return live==this && projection.current(token);}

    private void poll(long token){
        if(!current(token)) return;
        String previous=priorSong;
        io.execute(()->{
            JSONObject state=object(catalog.call("player","state"));
            JSONObject position=object(catalog.call("player","position"));
            boolean cold=!core.attached;
            String title=catalog.playbackTitle(state,previous);
            main.post(()->{
                if(!current(token))return;
                String song=text(state,"song"), status=text(state,"state");
                boolean changed=!song.equals(priorSong)||!status.equals(priorState);
                if(changed) {
                    priorSong=song;
                    priorState=status;
                    if(cold) AmpPlaybackService.carEvent(this,"player.state",state);
                    else if(!player.mixing) player.receive("player.state",state);
                    if(!title.isEmpty()){
                        JSONObject metadata=obj("song",song,"title",title);
                        // The phone's local Library cannot resolve a paired catalog ID.
                        if(cold || (!player.mixing && song.startsWith("server:")))
                            AmpPlaybackService.carEvent(this,"metadata",metadata);
                        else if(!player.mixing) player.receive("metadata",metadata);
                    }
                    refreshQueue();
                }
                if(cold) AmpPlaybackService.carEvent(this,"player.position",position);
                else if(!player.mixing) player.receive("player.position",position);
                main.postDelayed(()->poll(token),1000);
            });
        });
    }

    void refreshQueue(){
        long token=projection.generation();
        String parent=player.browseParent();
        io.execute(()->{
            JSONObject queue=object(catalog.call("player","queue"));
            JSONArray ids=queue.optJSONArray("ids");
            int start=queue.optInt("start",0);
            List<MediaItem> entries=new ArrayList<>();
            if(ids!=null) for(int i=start+1;i<Math.min(start+21,ids.length());i++){
                String id=ids.optString(i);
                JSONObject song=id.startsWith("server:")?obj("title",catalog.title(id)):object(catalog.call("library","song","id",id));
                if(!text(song,"title").isEmpty()) {
                    Row row=catalog.remember(item(parent,"song",id,text(song,"title"),"Songs"));
                    entries.add(media(row,autoTarget));
                }
            }
            main.post(()->{if(current(token)) player.queue(entries,start);});
        });
    }

    void save(Row row){
        prefs.edit().putString("last",obj("kind",row.kind,"key",row.key,"title",row.title,"parent",row.parent).toString()).apply();
    }
    private void restore(long token){
        String last=prefs.getString("last","");
        if(last.isEmpty()) return;
        try{
            JSONObject data=new JSONObject(last);
            Row row=catalog.remember(item(text(data,"parent"),text(data,"kind"),text(data,"key"),text(data,"title"),""));
            boolean resume=object(catalog.call("core","settings.get","engine","auto")).optBoolean("resume_on_connect",row.spoken());
            JSONObject state=object(catalog.call("player","state"));
            if("playing".equals(text(state,"state")))return;
            MediaItem selected=media(row,autoTarget);
            main.post(()->{
                if(!current(token)) return;
                player.select(selected,row);
                if(resume) player.play();
            });
        }catch(JSONException invalid){prefs.edit().remove("last").apply();}
    }

    static MediaItem media(Row row,String target){
        Bundle hints=new Bundle();
        int style=row.grid ? EXTRAS_VALUE_CONTENT_STYLE_GRID_ITEM : EXTRAS_VALUE_CONTENT_STYLE_LIST_ITEM;
        hints.putInt(EXTRAS_KEY_CONTENT_STYLE_BROWSABLE,style);
        hints.putInt(EXTRAS_KEY_CONTENT_STYLE_PLAYABLE,style);
        hints.putInt(EXTRAS_KEY_CONTENT_STYLE_SINGLE_ITEM,style);
        hints.putString("amp.parent",row.parent);
        hints.putString("amp.tab",row.tab());
        if(!row.group.isEmpty()) hints.putString(EXTRAS_KEY_CONTENT_STYLE_GROUP_TITLE,row.group);
        if(row.progress>=0){
            hints.putDouble(EXTRAS_KEY_COMPLETION_PERCENTAGE,row.progress);
            hints.putInt(EXTRAS_KEY_COMPLETION_STATUS,row.progress>=1?EXTRAS_VALUE_COMPLETION_STATUS_FULLY_PLAYED:
                row.progress>0?EXTRAS_VALUE_COMPLETION_STATUS_PARTIALLY_PLAYED:EXTRAS_VALUE_COMPLETION_STATUS_NOT_PLAYED);
        }
        MediaMetadata.Builder m=new MediaMetadata.Builder().setTitle(row.title).setIsBrowsable(row.folder)
                .setIsPlayable(!row.folder).setExtras(hints);
        if(row.kind.equals("song") && live!=null && target!=null)
            m.setArtworkUri(AmpArtworkProvider.uri(live,target,row.key));
        return new MediaItem.Builder().setMediaId(row.id).setMediaMetadata(m.build()).build();
    }
    private static List<MediaItem> items(List<Row> rows,String target){
        List<MediaItem> out=new ArrayList<>();
        for(Row row:rows) out.add(media(row,target));
        return out;
    }
    private static SessionCommand action(String key){ return new SessionCommand("amp.auto."+key,Bundle.EMPTY); }
    void actions(){
        String[] labels={"Shuffle","Repeat","DJ⚡Ai: mix next","−15 s","+30 s","Speed "+player.rate+"×"};
        int[] icons={CommandButton.ICON_SHUFFLE_ON,CommandButton.ICON_REPEAT_ALL,CommandButton.ICON_NEXT,
            CommandButton.ICON_SKIP_BACK_15,CommandButton.ICON_SKIP_FORWARD_30,CommandButton.ICON_PLAYBACK_SPEED};
        List<CommandButton> buttons=new ArrayList<>();
        for(int i=player.spoken()?3:0;i<(player.spoken()?6:player.mixing?3:2);i++)
            buttons.add(new CommandButton.Builder(icons[i]).setDisplayName(labels[i]).setSessionCommand(action(ACTIONS[i])).build());
        session.setCustomLayout(buttons);
        session.setMediaButtonPreferences(buttons);
    }

    private final class Browser implements MediaLibrarySession.Callback {
        @Override public ConnectionResult onConnect(MediaSession s,ControllerInfo c){
            if(!trusted(c)) return ConnectionResult.reject();
            SessionCommands.Builder cmds=ConnectionResult.DEFAULT_SESSION_AND_LIBRARY_COMMANDS.buildUpon();
            for(String key:ACTIONS) cmds.add(action(key));
            return new ConnectionResult.AcceptedResultBuilder(s).setAvailableSessionCommands(cmds.build()).build();
        }
        @Override public void onPostConnect(MediaSession s,ControllerInfo c) {
            if(projection.join(c.getPackageName(),c)) {
                long token=projection.generation();
                autoTarget=c.getPackageName();
                if(core!=null) poll(token);
                io.execute(()->{catalog.root();restore(token);});
            }
        }
        @Override public void onDisconnected(MediaSession s,ControllerInfo c){
            if(projection.leave(c)){
                autoTarget=null;
                priorSong=priorState="";
                player.disconnect();
            }
        }
        @Override public ListenableFuture<LibraryResult<MediaItem>> onGetLibraryRoot(MediaLibrarySession s,ControllerInfo c,LibraryParams params) {
            return Futures.immediateFuture(LibraryResult.ofItem(media(folder("","root","AMP Verse"),null).buildUpon().setMediaId("root").build(),params));
        }
        @Override public ListenableFuture<LibraryResult<ImmutableList<MediaItem>>> onGetChildren(MediaLibrarySession s,ControllerInfo c,String parent,int page,int size,LibraryParams params){
            return io.submit(()->{
                List<Row> result=catalog.children(parent,page,size);
                String warning=catalog.takeNotice();
                if(!warning.isEmpty()) main.post(()->{
                    if(live==AmpLibraryService.this) session.sendError(c,new SessionError(SessionError.ERROR_IO,warning));
                });
                return LibraryResult.ofItemList(items(result,c.getPackageName()),params);
            });
        }
        @Override public ListenableFuture<LibraryResult<MediaItem>> onGetItem(MediaLibrarySession s,ControllerInfo c,String id){
            if(id.equals("root")) return onGetLibraryRoot(s,c,null);
            return io.submit(()->{
                Row row=catalog.resolve(id);
                return row==null ? LibraryResult.ofError(SessionError.ERROR_BAD_VALUE) : LibraryResult.ofItem(media(row,c.getPackageName()),null);
            });
        }
        @Override public ListenableFuture<LibraryResult<Void>> onSearch(MediaLibrarySession s,ControllerInfo c,String q,LibraryParams p){
            return io.submit(()->{
                int count=catalog.search(q).size();
                main.post(()->{if(live==AmpLibraryService.this)s.notifySearchResultChanged(c,q,count,p);});
                return LibraryResult.ofVoid();
            });
        }
        @Override public ListenableFuture<LibraryResult<ImmutableList<MediaItem>>> onGetSearchResult(MediaLibrarySession s,ControllerInfo c,String q,int page,int size,LibraryParams p){
            return io.submit(()->LibraryResult.ofItemList(items(page(catalog.search(q),page,size),c.getPackageName()),p));
        }
        @Override public ListenableFuture<List<MediaItem>> onAddMediaItems(MediaSession s,ControllerInfo c,List<MediaItem> requests){
            return io.submit(()->{
                List<MediaItem> result=new ArrayList<>();
                for(MediaItem request:requests){
                    String q=request.requestMetadata.searchQuery;
                    Row row;
                    if(q!=null) {
                        List<Row> matches=catalog.search(q);
                        row=matches.isEmpty()?null:matches.get(0);
                    } else row=catalog.resolve(request.mediaId);
                    row=catalog.playable(row);
                    if(row!=null) {
                        result.add(media(row,c.getPackageName()));
                        break;
                    }
                }
                return result;
            });
        }
        @Override public ListenableFuture<SessionResult> onCustomCommand(MediaSession s,ControllerInfo c,SessionCommand command,Bundle args){
            for(String key:ACTIONS) if(command.equals(action(key)) && player.custom(key))
                return Futures.immediateFuture(new SessionResult(SessionResult.RESULT_SUCCESS));
            return Futures.immediateFuture(new SessionResult(SessionError.ERROR_NOT_SUPPORTED));
        }
    }
    @Override public void onDestroy(){
        live=null;
        main.removeCallbacksAndMessages(null);
        session.release();
        player.release();
        io.shutdownNow();
        super.onDestroy();
    }
}
