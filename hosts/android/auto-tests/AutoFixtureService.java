package cloud.gitwide.ampverse.v2;

import java.util.concurrent.LinkedBlockingQueue;
import org.json.*;
import static cloud.gitwide.ampverse.v2.AutoCatalog.*;

/** Only copied to the debug source set. No Native Core, real profiles or media. */
public final class AutoFixtureService extends AmpLibraryService {
    static final LinkedBlockingQueue<String> events=new LinkedBlockingQueue<>();
    static volatile boolean extras=true;
    @Override void transport(int action,long time){events.add("transport."+action);}
    @Override AutoCatalog.Backend createBackend(){
        return (engine,method,params)->{
            switch(engine+"."+method) {
                case "core.manifest":
                    return extras ? new JSONArray().put(obj("id","bookshelf")).put(obj("id","podcasts")):new JSONArray();
                case "playlists.list":
                    return new JSONArray().put(obj("id","p","name","Friday Night"))
                        .put(obj("id","s","name","Smart","smart",true))
                        .put(obj("id","c","name","Crate","crate",true));
                case "library.auto_page":
                    JSONArray songs=new JSONArray();
                    for(int i=0;i<55;i++) songs.put(obj("id","s"+i,"title","Song "+i));
                    return obj("songs",songs,"total",55);
                case "bookshelf.list":
                    return new JSONArray().put(obj("id","book","title","Book","kind","audiobook","position",150,"duration",600));
                case "podcasts.list":return new JSONArray().put(obj("id","feed","title","Show"));
                case "podcasts.episodes":
                    return new JSONArray().put(obj("episode",obj("id","ep","title","Episode","duration","12:00"),"seconds",0));
                default:
                    if(method.equals("play")) events.add(engine+"."+params.optString("id",params.optString("episode","")));
                    return JSONObject.NULL;
            }
        };
    }
}
