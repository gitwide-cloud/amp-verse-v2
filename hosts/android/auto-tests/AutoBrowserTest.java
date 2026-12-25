package cloud.gitwide.ampverse.v2;

import android.content.*;
import android.os.Bundle;
import androidx.media3.common.MediaItem;
import androidx.media3.session.*;
import androidx.test.platform.app.InstrumentationRegistry;
import androidx.test.ext.junit.runners.AndroidJUnit4;
import com.google.common.util.concurrent.ListenableFuture;
import org.junit.*;
import org.junit.runner.RunWith;
import java.util.List;
import java.util.concurrent.*;
import static org.junit.Assert.*;

@RunWith(AndroidJUnit4.class)
public final class AutoBrowserTest {
    private MediaBrowser browser;
    private static <T> T main(Callable<T> task)throws Exception{
        FutureTask<T> run=new FutureTask<>(task);
        InstrumentationRegistry.getInstrumentation().runOnMainSync(run);
        return run.get(5,TimeUnit.SECONDS);
    }
    @Before public void bind() throws Exception {
        AutoFixtureService.extras=true;
        AutoFixtureService.events.clear();
        Context app=InstrumentationRegistry.getInstrumentation().getTargetContext();
        SessionToken token=new SessionToken(app,new ComponentName(app,AutoFixtureService.class));
        ListenableFuture<MediaBrowser> ready=main(()->new MediaBrowser.Builder(app,token).buildAsync());
        browser=ready.get(5,TimeUnit.SECONDS);
    }
    @After public void close() throws Exception {
        if(browser!=null) main(()->{browser.release();return null;});
    }
    private List<MediaItem> children(String id,int page) throws Exception {
        return main(()->browser.getChildren(id,page,50,null)).get(5,TimeUnit.SECONDS).value;
    }
    private void play(MediaItem item,String expected)throws Exception{
        main(()->{browser.setMediaItem(item);browser.prepare();browser.play();return null;});
        assertEquals(expected,AutoFixtureService.events.poll(5,TimeUnit.SECONDS));
    }
    @Test public void rootAndPages() throws Exception {
        String root=main(()->browser.getLibraryRoot(null)).get(5,TimeUnit.SECONDS).value.mediaId;
        assertEquals(4,children(root,0).size());
        String songs=children("library",0).get(5).mediaId;
        assertEquals(50,children(songs,0).size());
        assertEquals(5,children(songs,1).size());
        AutoFixtureService.extras=false;
        assertEquals(2,children(root,0).size());
    }
    @Test public void sessionsAndVoice() throws Exception {
        children("root",0);
        List<MediaItem> lists=children("library",0);
        String[] ids={"p","s","c"};
        for(int i=0;i<3;i++)play(children(lists.get(i).mediaId,0).get(0),"playlists."+ids[i]);
        play(children("podcasts",0).get(0),"podcasts.ep");
        MediaItem voice=new MediaItem.Builder().setRequestMetadata(new MediaItem.RequestMetadata.Builder()
            .setSearchQuery("friday night").build()).build();
        play(voice,"playlists.p");
    }
    @Test public void savedParentAndShowVoice() throws Exception {
        // The car restores a saved parent directly, without first fetching its root.
        String parent="podcasts/show:feed";
        MediaItem episode=children(parent,0).get(0);
        assertEquals("podcasts",episode.mediaMetadata.extras.getString("amp.tab"));
        assertEquals(parent,episode.mediaMetadata.extras.getString("amp.parent"));
        MediaItem voice=new MediaItem.Builder().setRequestMetadata(new MediaItem.RequestMetadata.Builder()
            .setSearchQuery("Show").build()).build();
        play(voice,"podcasts.ep");
        MediaItem playing=null;
        long deadline=System.nanoTime()+TimeUnit.SECONDS.toNanos(5);
        do {
            playing=main(()->browser.getCurrentMediaItem());
            if(playing!=null && episode.mediaId.equals(playing.mediaId)) break;
            Thread.sleep(25);
        } while(System.nanoTime()<deadline);
        assertNotNull(playing);
        assertEquals(episode.mediaId,playing.mediaId);
        assertEquals(Boolean.TRUE,playing.mediaMetadata.isPlayable);
        assertEquals(4,children("root",0).size());
    }
    @Test public void bookJumps() throws Exception {
        children("root",0);
        play(children("bookshelf",0).get(0),"bookshelf.book");
        for(String action:new String[]{"back","forward"}){
            main(()->browser.sendCustomCommand(new SessionCommand("amp.auto."+action,Bundle.EMPTY),Bundle.EMPTY)).get(5,TimeUnit.SECONDS);
            assertEquals(action.equals("back")?"transport.7":"transport.8",AutoFixtureService.events.poll(5,TimeUnit.SECONDS));
        }
    }
}
