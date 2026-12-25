package cloud.gitwide.ampverse.v2;

import java.util.*;
import java.text.*;
import org.json.*;

/** Car-only projection. Never return paths or arbitrary Core method names to controllers. */
final class AutoCatalog {
    interface Backend { Object call(String engine, String method, JSONObject params); }
    final Backend backend;
    private final LinkedHashMap<String, Row> recent = new LinkedHashMap<>();
    private final Map<String, Row> known = new LinkedHashMap<String, Row>() {
        @Override protected boolean removeEldestEntry(Map.Entry<String, Row> e) { return size() > 2048; }
    };
    private String lastList = "";
    private List<JSONObject> index;
    private String source="", revision="";
    private int nextOffset=-1;
    private boolean useCache;
    private boolean phoneOnNextBrowse;
    private static final String PHONE_FALLBACK="Can't reach your AMP Verse server. Showing songs on this phone.";
    private String notice="";
    private final Map<String,String> names=new HashMap<>();
    String title(String id){return names.get(id);}
    String playbackTitle(JSONObject state,String previous){
        String id=text(state,"song");
        if(id.isEmpty() || id.equals(previous) || state.optJSONObject("book")!=null) return "";
        String label=text(state,"title");
        if(!label.isEmpty()) return label;
        String cached=title(id);
        if(cached!=null && !cached.isEmpty()) return cached;
        if(id.startsWith("server:") || id.startsWith("file:")) return "";
        return text(object(call("library","song","id",id)),"title");
    }
    String takeNotice(){String message=notice;notice="";return message;}
    private long loaded;
    volatile boolean dj, books, podcasts;

    AutoCatalog(Backend backend) { this.backend = backend; }
    static JSONObject obj(Object... fields) {
        JSONObject result = new JSONObject();
        try {
            for (int i=0;i<fields.length;i+=2) result.put((String) fields[i],fields[i+1]);
        } catch (JSONException e) { throw new IllegalArgumentException(e); }
        return result;
    }
    Object call(String engine, String method, Object... fields) {
        return backend.call(engine,method,obj(fields));
    }
    static JSONObject object(Object value) {
        return value instanceof JSONObject ? (JSONObject)value : new JSONObject();
    }
    static List<JSONObject> rows(Object value) {
        List<JSONObject> result = new ArrayList<>();
        if (value instanceof JSONArray) {
            JSONArray a = (JSONArray)value;
            for(int i=0;i<a.length();i++) if(a.optJSONObject(i)!=null) result.add(a.optJSONObject(i));
        }
        return result;
    }
    static String text(JSONObject o,String key) {
        return o.isNull(key) ? "" : o.optString(key).trim();
    }
    static String fold(String value) {
        return Normalizer.normalize(value,Normalizer.Form.NFD).replaceAll("\\p{M}","").trim().toLowerCase(Locale.ROOT);
    }
    static final class Row {
        final String id, parent, title, group, kind, key;
        final double progress;
        final boolean folder, grid;
        long date;
        Row(String parent,String kind,String key,String title,String group,double progress) {
            this.parent=parent;
            this.kind=kind;
            this.key=key;
            this.title=title;
            this.group=group;
            this.progress=progress;
            folder=kind.equals("folder") || kind.equals("show");
            grid=key.equals("foryou") || key.equals("bookshelf");
            id=parent.equals("root") ? key : parent+"/"+kind+":"+key.replace("%","%25").replace("/","%2F");
        }
        String tab() { return id.split("/",2)[0]; }
        boolean spoken() { return kind.equals("book") || kind.equals("episode"); }
    }
    static Row folder(String parent,String key,String title) {
        return new Row(parent,"folder",key,title,"",-1);
    }
    static Row item(String parent,String kind,String key,String title,String group) {
        return new Row(parent,kind,key,title,group,-1);
    }
    synchronized Row remember(Row row) { known.put(row.id,row); return row; }
    synchronized Row lookup(String id) { return known.get(id); }
    // Media3 can request a saved parent before the car has browsed its tab again.
    // Rebuild only catalog-issued folders. Never treat a controller ID as a Core key.
    Row resolve(String id) {
        Row cached=lookup(id);
        if(cached!=null) return cached;
        if(id==null || id.isEmpty()) return null;
        String tab=id.split("/",2)[0];
        for(Row root:root()) if(root.id.equals(tab)) {
            if(id.equals(tab)) return root;
            if(tab.equals("podcasts") && id.startsWith("podcasts/show:")) {
                for(Row show:shows(tab)) if(show.id.equals(id)) return remember(show);
            } else if((tab.equals("library") || tab.equals("bookshelf")) && id.startsWith(tab+"/folder:")) {
                for(Row child:children(tab,0,50)) if(child.folder && child.id.equals(id)) return child;
            }
            break;
        }
        return null;
    }

    static String queueParent(Row selected) {
        return selected==null || selected.spoken() ? "library" : selected.parent;
    }

    // Voice search can match a show, but a folder cannot become a playable MediaItem.
    Row playable(Row row) {
        if(row==null || !row.folder) return row;
        if(!row.kind.equals("show")) return null;
        List<Row> entries=episodes(row.id,row.key,false);
        return entries.isEmpty()?null:remember(entries.get(0));
    }

    List<Row> root() {
        Set<String> enabled=new HashSet<>();
        for (JSONObject m:rows(call("core","manifest"))) {
            if (!Arrays.asList("failed","stopped","unavailable").contains(text(m,"state"))) enabled.add(text(m,"id"));
        }
        books=enabled.contains("bookshelf");
        podcasts=enabled.contains("podcasts");
        dj=enabled.contains("dj.ai");
        List<Row> tabs=new ArrayList<>();
        tabs.add(remember(folder("root","foryou","For you")));
        tabs.add(remember(folder("root","library","Library")));
        if(podcasts) tabs.add(remember(folder("root","podcasts","Podcasts")));
        if(books) tabs.add(remember(folder("root","bookshelf","Bookshelf")));
        return tabs;
    }
    static <T> List<T> page(List<T> all,int page,int size) {
        if(page<0 || size<=0) return Collections.emptyList();
        int limit=Math.min(size,50);
        long start=(long)page*limit;
        if(start>=all.size()) return Collections.emptyList();
        return new ArrayList<>(all.subList((int)start, (int)Math.min(start+limit,all.size())));
    }
    private List<JSONObject> songs() { return songs(Integer.MAX_VALUE); }
    private List<JSONObject> songs(int wanted) {
        if(phoneOnNextBrowse){
            phoneOnNextBrowse=false;
            return local();
        }
        if(index==null || System.nanoTime()-loaded>=60_000_000_000L) {
            index=new ArrayList<>();
            names.clear();
            loaded=System.nanoTime();
            source=revision="";
            nextOffset=0;
            useCache=true;
            if(!object(call("server","remote_status")).optBoolean("paired")) return local();
        }
        while(index.size()<wanted && nextOffset>=0) {
            JSONObject page=new JSONObject();
            // Probe the live signed server first. Subsequent pages may come from
            // Library's local cache only for the matching catalog revision.
            if(nextOffset>0 && useCache) {
                page=object(call("library","cached_catalog","offset",nextOffset,"revision",revision));
                useCache=revision.equals(text(page,"revision"));
            }
            if(!useCache || nextOffset==0)
                page=object(call("server","auto_catalog","offset",nextOffset,"revision",revision.isEmpty()?JSONObject.NULL:revision,
                    "source",source.isEmpty()?JSONObject.NULL:source));
            if(nextOffset==0) {
                source=text(page,"source");
                revision=text(page,"revision");
            }
            List<JSONObject> batch=rows(page.opt("songs"));
            int more=page.optInt("next_offset",-1);
            if(source.isEmpty() || revision.isEmpty() || !revision.equals(text(page,"revision")) || !page.has("songs")
                    || (more>=0 && (more<=nextOffset || more!=nextOffset+batch.size()))){
                notice=PHONE_FALLBACK;
                return local();
            }
            for(JSONObject song:batch){
                if(song.optBoolean("skip")) continue;
                String id="server:"+source+":"+text(song,"id");
                names.put(id,text(song,"title"));
                index.add(obj("id",id,"title",text(song,"title"),"artist",text(song,"artist"),"album",text(song,"album")));
            }
            nextOffset=more;
            if(Thread.currentThread().isInterrupted()) break;
        }
        return index;
    }
    private List<JSONObject> local(){
        nextOffset=-1;
        source=revision="";
        names.clear();
        List<JSONObject> result=new ArrayList<>();
        for(int offset=0;;offset+=1000) {
            JSONObject p=object(call("library","auto_page","offset",offset,"limit",1000));
            List<JSONObject> batch=rows(p.opt("songs"));
            for(JSONObject s:batch) if(!s.optBoolean("skip")) result.add(s);
            if(batch.size()<1000 || offset+1000>=p.optInt("total")) break;
        }
        Collections.sort(result,(a,b)->String.CASE_INSENSITIVE_ORDER.compare(text(a,"title"),text(b,"title")));
        if(result.isEmpty() && notice.isEmpty()) notice="Nothing in your library yet";
        loaded=System.nanoTime();
        index=result;
        return result;
    }
    void invalidate() { index=null; }
    private static String letter(String title) {
        if(title.isEmpty()) return "#";
        int first=title.codePointAt(0);
        return Character.isLetter(first) ? new String(Character.toChars(Character.toUpperCase(first))) : "#";
    }
    private List<Row> groups(String parent,String type) {
        Set<String> labels=new TreeSet<>(String.CASE_INSENSITIVE_ORDER);
        for(JSONObject s:songs()) if(!text(s,type).isEmpty()) labels.add(text(s,type));
        List<Row> out=new ArrayList<>();
        for(String label:labels) out.add(item(parent,type,label,label,type.equals("artist")?"Artists":"Albums"));
        return out;
    }
    private List<Row> playlists(String parent,String type) {
        List<Row> out=new ArrayList<>();
        for(JSONObject p:rows(call("playlists","list"))) {
            String kind=p.optBoolean("crate") || text(p,"kind").equals("crate") ? "crates"
                : p.optBoolean("smart") || text(p,"kind").equals("smart") ? "smart" : "playlists";
            if(type.isEmpty() || type.equals(kind)) out.add(item(parent,"playlist",text(p,"id"),text(p,"name"),"Playlists"));
        }
        return out;
    }
    private List<Row> shelf(String parent,String kind,int max) {
        List<Row> out=new ArrayList<>();
        if(!books) return out;
        for(JSONObject b:rows(call("bookshelf","list"))) {
            if(b.optBoolean("locked")) continue;
            double duration=b.optDouble("duration",0), position=b.optDouble("position",0);
            if(kind.isEmpty() ? position<=0 || b.optBoolean("finished") :
                !kind.equals(text(b,"kind")) && !(kind.equals("audiobook") && text(b,"kind").equals("tts"))) continue;
            out.add(new Row(parent,"book",text(b,"id"),text(b,"title"),
                kind.isEmpty()?"Continue listening":"Books", b.optBoolean("finished")?1:duration>0?Math.min(1,position/duration):0));
            if(out.size()>=max) break;
        }
        return out;
    }
    static double duration(String length) {
        double seconds=0;
        try { for(String part:length.split(":")) seconds=seconds*60+Double.parseDouble(part); }
        catch(NumberFormatException e) { return 0; }
        return seconds;
    }
    private List<Row> episodes(String parent,String feed,boolean fresh) {
        List<Row> out=new ArrayList<>();
        DateFormat format=new SimpleDateFormat("EEE, dd MMM yyyy HH:mm:ss Z",Locale.US);
        for(JSONObject row:rows(call("podcasts","episodes","id",feed))) {
            JSONObject ep=object(row.opt("episode"));
            double position=row.optDouble("seconds",0);
            if(fresh && position>0) continue;
            double d=duration(text(ep,"duration"));
            Row r=new Row(parent,"episode",text(ep,"id"),text(ep,"title"),fresh?"New episodes":"Episodes",d>0?Math.min(1,position/d):0);
            Date date=format.parse(text(ep,"date"),new ParsePosition(0));
            r.date=date==null ? 0 : date.getTime();
            out.add(r);
        }
        return out;
    }
    private List<Row> shows(String parent) {
        List<Row> out=new ArrayList<>();
        if(podcasts) for(JSONObject f:rows(call("podcasts","list")))
            out.add(item(parent,"show",text(f,"id"),text(f,"title"),"Podcasts"));
        return out;
    }
    List<Row> children(String parent,int number,int size) {
        if(number<0 || size<=0 || (long)number*Math.min(50,size)>Integer.MAX_VALUE-50) return Collections.emptyList();
        if(parent.equals("root")) return page(root(),number,size);
        Row source=resolve(parent);
        if(source==null) return Collections.emptyList();
        List<Row> out=new ArrayList<>();
        if(source.kind.equals("show")) out=episodes(parent,source.key,false);
        else switch(source.key) {
            case "foryou":
                out.addAll(shelf(parent,"",4));
                out.add(item(parent,"shuffle","","Shuffle my library","Music"));
                if(dj) out.add(item(parent,"dj","","DJ⚡Ai","Music"));
                List<Row> history=new ArrayList<>(recent.values());
                Collections.reverse(history);
                for(Row prev:history) out.add(item(parent,prev.kind,prev.key,prev.title,"Recently played"));
                break;
            case "library":
                String[] ids={"playlists","smart","crates","artist","album","songs"};
                String[] names={"Playlists","Smart playlists","Crates","Artists","Albums","Songs"};
                for(int i=0;i<ids.length;i++) out.add(folder(parent,ids[i],names[i]));
                break;
            case "playlists": case "smart": case "crates": out=playlists(parent,source.key); break;
            case "artist": case "album": out=groups(parent,source.key);break;
            case "songs":
                for(JSONObject s:page(songs((number+1)*Math.min(50,size)),number,size)) {
                    String title=text(s,"title");
                    out.add(remember(item(parent,"song",text(s,"id"),title,letter(title))));
                }
                return out;
            case "bookshelf":
                out.addAll(shelf(parent,"",4));
                out.add(folder(parent,"audiobook","Audiobooks"));
                out.add(folder(parent,"training","Trainings"));
                out.add(folder(parent,"speech","Speeches"));
                break;
            case "audiobook": case "training": case "speech": out=shelf(parent,source.key,Integer.MAX_VALUE);break;
            case "podcasts":
                List<Row> feeds=shows(parent);
                for(Row feed:feeds) out.addAll(episodes(parent,feed.key,true));
                Collections.sort(out,(a,b)->Long.compare(b.date,a.date));
                out=new ArrayList<>(page(out,0,20));
                out.addAll(feeds);
                break;
            default: break;
        }
        out=page(out,number,size);
        for(Row row:out) remember(row);
        return out;
    }

    List<Row> search(String query) {
        String q=fold(query);
        if(q.isEmpty() || q.equals("play my library") || q.equals("my library"))
            return Collections.singletonList(remember(item("foryou",q.isEmpty()?"resume":"shuffle","","Shuffle my library","Music")));
        if(q.equals("dj") || q.equals("dj⚡ai")) return dj
            ?Collections.singletonList(remember(item("foryou","dj","","DJ⚡Ai","Music"))):Collections.emptyList();
        List<Row> hits=new ArrayList<>();
        List<Row> partial=new ArrayList<>();
        List<Row> candidates=playlists("library","");
        candidates.addAll(groups("library","artist"));
        candidates.addAll(groups("library","album"));
        for(JSONObject s:songs()) {
            String title=text(s,"title");
            if(fold(title).contains(q)) candidates.add(item("library","song",text(s,"id"),title,"Songs"));
        }
        for(JSONObject b:books?rows(call("bookshelf","list")):Collections.<JSONObject>emptyList())
            if(!b.optBoolean("locked")) candidates.add(item("bookshelf","book",text(b,"id"),text(b,"title"),"Books"));
        candidates.addAll(shows("podcasts"));
        for(Row row:candidates) {
            String title=fold(row.title);
            if(title.equals(q)) hits.add(row);
            else if(title.contains(q)) partial.add(row);
        }
        hits.addAll(partial);
        List<Row> result=page(hits,0,20);
        for(Row row:result) remember(row);
        return result;
    }

    boolean play(Row row) {
        if(row==null) return false;
        switch(row.kind) {
            case "book": return call("bookshelf","play","id",row.key)!=null;
            case "episode": return call("podcasts","play","episode",row.key)!=null;
            case "show":
                return play(playable(row));
            case "song":
                if(call("player","play","song",row.key)!=null) return true;
                // The server can disappear after browsing but before the first chunk.
                // Switch the next browse to the phone without playing an unrelated song.
                if(row.key.startsWith("server:")){
                    phoneOnNextBrowse=true;
                    notice=PHONE_FALLBACK;
                }
                return false;
            case "playlist":
                if(call("playlists","play","id",row.key)==null) return false;
                lastList=row.key; break;
            case "dj":
                if(!dj) return false;
                JSONObject plan=object(call("dj.ai","plan"));
                String id=text(plan,"playlist_id");
                if(id.isEmpty()) id=lastList;
                if(id.isEmpty()) {
                    List<Row> lists=playlists("library","");
                    if(lists.isEmpty()) return false;
                    id=lists.get(0).key;
                }
                return call("dj.ai","start","playlist_id",id,"energy_style",plan.optString("energy_style","steady"))!=null;
            case "resume":
                if(call("player","play")!=null) return true;
                return play(item("foryou","shuffle","","Shuffle my library","Music"));
            case "artist": case "album": case "shuffle":
                List<String> ids=new ArrayList<>();
                for(JSONObject s:songs()) if(row.kind.equals("shuffle") || row.key.equalsIgnoreCase(text(s,row.kind))) ids.add(text(s,"id"));
                if(ids.isEmpty()) return false;
                if(row.kind.equals("shuffle")) Collections.shuffle(ids);
                if(call("player","set_queue","ids",new JSONArray(ids),"start",0)==null || call("player","play","queue_index",0)==null) return false;
                break;
            default: return false;
        }
        if(row.kind.equals("playlist") || row.kind.equals("album")) {
            String id=row.kind+":"+row.key;
            recent.remove(id);
            recent.put(id,row);
            if(recent.size()>8) recent.remove(recent.keySet().iterator().next());
        }
        return true;
    }
}
