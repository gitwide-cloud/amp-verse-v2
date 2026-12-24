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
        assert model.play(model.search("DJ").get(0)) && calls.contains("dj.ai.start:");
        assert model.play(model.search("Play my library").get(0));
        assert model.search("no match").isEmpty();
        System.out.println("Auto catalog, source tabs, paging, playback routing and voice fixtures passed.");
    }
}
