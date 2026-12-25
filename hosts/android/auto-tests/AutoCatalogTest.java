package cloud.gitwide.ampverse.v2;

import org.json.*;
import java.util.*;
import static cloud.gitwide.ampverse.v2.AutoCatalog.*;

public final class AutoCatalogTest {
    private static final List<String> calls=new ArrayList<>();
    private static final JSONArray manifest=new JSONArray();
    private static final JSONArray songs=new JSONArray();

    private static Object core(String engine,String method,JSONObject params){
        String call=engine+"."+method;
        calls.add(call+":"+params.optString("id",params.optString("episode","")));
        switch(call){
            case "core.manifest":return manifest;
            case "library.song":return obj("title","Background27");
            case "library.auto_page":return obj("total",songs.length(),"songs",songs);
            case "playlists.list":
                return new JSONArray().put(obj("id","p","name","Friday Night"))
                    .put(obj("id","s","name","Colors","smart",true))
                    .put(obj("id","c","name","Test crate","crate",true));
            case "bookshelf.list":
                return new JSONArray().put(obj("id","b","title","Test Book","kind","audiobook","duration",600,"position",150));
            case "podcasts.list":
                return new JSONArray().put(obj("id","f","title","Test Show"));
            case "podcasts.episodes":
                return new JSONArray().put(obj("episode",obj("id","e","title","Test Episode","duration","12:00"),"seconds",120));
            default:return JSONObject.NULL;
        }
    }

    public static void main(String[] args){
        AutoCatalog model=new AutoCatalog(AutoCatalogTest::core);
        AutoProjection projection=new AutoProjection();
        assert !projection.join("com.android.systemui","phone");
        assert !projection.active();
        assert projection.join(AutoProjection.PACKAGE,"car");
        long token=projection.generation();
        assert !projection.join(AutoProjection.PACKAGE,"browser");
        assert !projection.leave("car");
        assert projection.current(token);
        assert projection.leave("browser");
        assert !projection.current(token);
        assert projection.join(AutoProjection.PACKAGE,"again");
        assert !projection.current(token);
        assert model.playbackTitle(obj("song","tone"),"").equals("Background27");
        assert model.playbackTitle(obj("song","tone"),"tone").isEmpty();
        assert model.playbackTitle(obj("song","file:7","title","From file"),"").equals("From file");
        assert model.playbackTitle(obj("song","tone","book",obj()),"").isEmpty();
        assert model.root().size()==2;
        for(String id:Arrays.asList("podcasts","bookshelf","dj.ai")) manifest.put(obj("id",id));
        assert model.root().size()==4;
        for(int i=0;i<124;i++) songs.put(obj("id","s"+i,"title",i==0?"Friday Night":String.format(Locale.ROOT,"Song %03d",i),
            "artist","AMP","album","Tones","skip",i==9));
        List<Row> forYou=model.children("foryou",0,100);
        assert forYou.size()==3;
        assert forYou.get(0).progress==0.25;
        assert forYou.get(0).tab().equals("foryou");
        assert forYou.get(2).kind.equals("dj");
        List<Row> folders=model.children("library",0,50);
        assert folders.size()==6;
        Row songsFolder=folders.get(5);
        List<Row> first=model.children(songsFolder.id,0,Integer.MAX_VALUE);
        assert first.size()==50;
        assert first.get(0).group.equals("F");
        assert first.get(9).key.equals("s10");
        assert first.get(0).tab().equals("library");
        assert first.get(0).parent.equals(songsFolder.id);
        assert model.children(songsFolder.id,1,50).get(0).key.equals("s51");
        assert model.children(songsFolder.id,2,50).size()==23;
        assert model.children(songsFolder.id,Integer.MAX_VALUE,50).isEmpty();
        assert model.search("song").size()==20;
        assert model.play(model.search("friday night").get(0));
        assert calls.contains("playlists.play:p");
        for(int i=0;i<3;i++) assert model.play(model.children(folders.get(i).id,0,50).get(0));
        assert calls.contains("playlists.play:s") && calls.contains("playlists.play:c");
        assert model.play(model.search("AMP").get(0));
        assert calls.contains("player.set_queue:") && calls.contains("player.play:");
        assert model.play(model.search("test book").get(0));
        assert calls.contains("bookshelf.play:b");
        Row show=model.children("podcasts",0,50).get(0);
        Row episode=model.children(show.id,0,50).get(0);
        assert episode.tab().equals("podcasts");
        assert episode.progress==1./6.;
        assert model.play(episode) && calls.contains("podcasts.play:e");
        Row voiceShow=model.search("test show").get(0);
        assert voiceShow.folder;
        Row voiceEpisode=model.playable(voiceShow);
        assert voiceEpisode.spoken() && !voiceEpisode.folder;
        assert voiceEpisode.title.equals("Test Episode");
        assert voiceEpisode.parent.equals(voiceShow.id) && voiceEpisode.tab().equals("podcasts");
        assert model.play(voiceEpisode);
        assert model.playable(songsFolder)==null;
        assert queueParent(forYou.get(1)).equals("foryou");
        assert queueParent(first.get(0)).equals(songsFolder.id);
        // A cold projection and a catalog that has evicted the parent must both
        // honor a car's saved Browse destination.
        AutoCatalog cold=new AutoCatalog(AutoCatalogTest::core);
        assert cold.children(voiceEpisode.parent,0,50).get(0).id.equals(voiceEpisode.id);
        assert cold.children(songsFolder.id,0,50).get(0).id.equals(first.get(0).id);
        assert cold.resolve("podcasts/show:unlisted")==null;
        assert cold.resolve("library/folder:unknown")==null;
        for(int i=0;i<2100;i++) cold.remember(item("library","song","id"+i,"Tone","Songs"));
        assert cold.lookup(songsFolder.id)==null;
        assert cold.children(songsFolder.id,1,50).get(0).key.equals("s51");
        assert cold.root().size()==4;
        assert model.play(model.search("DJ").get(0)) && calls.contains("dj.ai.start:");
        assert model.play(model.search("Play my library").get(0));
        assert model.search("no match").isEmpty();
        final int[] pageCalls={0};
        AutoCatalog remote=new AutoCatalog((engine,method,params)->{
            if(method.equals("remote_status")) return obj("paired",true);
            if(method.equals("auto_catalog")) {
                pageCalls[0]++;
                if(pageCalls[0]>1) return null;
                JSONArray page=new JSONArray();
                for(int i=0;i<100;i++) page.put(obj("id","track"+i,"title","Track "+i));
                return obj("source","test","revision","test-revision","songs",page,"next_offset",100);
            }
            return core(engine,method,params);
        });
        String parent=remote.children("library",0,50).get(5).id;
        assert remote.children(parent,0,50).get(0).key.equals("server:test:track0");
        assert remote.children(parent,1,50).get(0).key.equals("server:test:track50");
        assert pageCalls[0]==1;
        assert remote.children(parent,2,50).get(0).key.equals("s101");
        assert remote.takeNotice().contains("Showing songs on this phone");
        final List<String> requested=new ArrayList<>();
        AutoCatalog disconnected=new AutoCatalog((engine,method,params)->{
            if(method.equals("remote_status")) return obj("paired",true);
            if(method.equals("auto_catalog")) return obj("source","paired","revision","one",
                "songs",new JSONArray().put(obj("id","remote","title","Server tone")));
            if(method.equals("play")){
                requested.add(params.optString("song"));
                return null;
            }
            return core(engine,method,params);
        });
        String songsTab=disconnected.children("library",0,50).get(5).id;
        Row selected=disconnected.children(songsTab,0,50).get(0);
        assert disconnected.playbackTitle(obj("song",selected.key),"").equals("Server tone");
        assert !disconnected.play(selected);
        assert disconnected.takeNotice().contains("Showing songs on this phone");
        assert !disconnected.children(songsTab,0,50).get(0).key.startsWith("server:");
        assert requested.equals(Collections.singletonList("server:paired:remote"));
        System.out.println("Auto catalog, source tabs, paging, playback routing, stream loss and voice fixtures passed.");
    }
}
