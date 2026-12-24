package cloud.gitwide.ampverse.v2;

import android.content.*;
import android.database.Cursor;
import android.graphics.*;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.util.Base64;
import java.io.*;
import java.util.*;

/** Only grants exact, opaque content URIs for artwork the Auto session has offered. */
public final class AmpArtworkProvider extends ContentProvider {
    private static final String AUTHORITY="cloud.gitwide.ampverse.v2.artwork";
    private static final Map<String,String> grants=new LinkedHashMap<String,String>() {
        @Override protected boolean removeEldestEntry(Map.Entry<String,String> e){ return size()>512; }
    };
    static synchronized Uri uri(Context context,String target,String song) {
        if(target==null || song.isEmpty() || song.startsWith("file:") || song.startsWith("server:")) return null;
        String key=UUID.randomUUID().toString();
        grants.put(key,song);
        Uri uri=new Uri.Builder().scheme("content").authority(AUTHORITY).appendPath(key).build();
        context.grantUriPermission(target,uri,Intent.FLAG_GRANT_READ_URI_PERMISSION);
        return uri;
    }
    @Override public ParcelFileDescriptor openFile(Uri uri,String mode) throws FileNotFoundException {
        String id;
        synchronized(AmpArtworkProvider.class){ id=grants.get(uri.getLastPathSegment()); }
        if(!mode.equals("r") || !AUTHORITY.equals(uri.getAuthority()) || id==null) throw new FileNotFoundException();
        return openPipeHelper(uri,"image/png",null,id,(pipe,ignored,mime,options,song)->{
            try(OutputStream output=new ParcelFileDescriptor.AutoCloseOutputStream(pipe)){
                Object art=new AmpAutoCore(getContext()).call("library","artwork",AutoCatalog.obj("id",song,"size",512));
                if(!(art instanceof String)) return;
                String raw=(String)art;
                if(raw.length()>4*1024*1024 || !raw.startsWith("data:image/")) return;
                byte[] bytes=Base64.decode(raw.substring(raw.indexOf(',')+1),Base64.DEFAULT);
                BitmapFactory.Options bounds=new BitmapFactory.Options();
                bounds.inJustDecodeBounds=true;
                BitmapFactory.decodeByteArray(bytes,0,bytes.length,bounds);
                if(bounds.outWidth<=0 || bounds.outHeight<=0) return;
                int max=Math.max(bounds.outWidth,bounds.outHeight);
                bounds.inJustDecodeBounds=false;
                bounds.inSampleSize=1;
                while(max/bounds.inSampleSize>512) bounds.inSampleSize*=2;
                Bitmap image=BitmapFactory.decodeByteArray(bytes,0,bytes.length,bounds);
                if(image!=null && image.getWidth()<=512 && image.getHeight()<=512)
                    image.compress(Bitmap.CompressFormat.PNG,100,output);
            }catch(IOException | IllegalArgumentException ignoredError){ /* missing cover */ }
        });
    }
    static boolean television(Context context) {
        return context.getPackageManager().hasSystemFeature(android.content.pm.PackageManager.FEATURE_LEANBACK)
            || (context.getResources().getConfiguration().uiMode & android.content.res.Configuration.UI_MODE_TYPE_MASK)
                == android.content.res.Configuration.UI_MODE_TYPE_TELEVISION;
    }

    @Override public boolean onCreate(){
        // Android resolves manifest resources at installation without a TV configuration.
        // Providers initialize before the first Activity or Service, even on a cold bind.
        Context context=getContext();
        if(context!=null && television(context)) {
            android.content.pm.PackageManager pm=context.getPackageManager();
            for(Class<?> type:new Class<?>[]{AmpLibraryService.class,AmpArtworkProvider.class}) {
                pm.setComponentEnabledSetting(new ComponentName(context,type),
                    android.content.pm.PackageManager.COMPONENT_ENABLED_STATE_DISABLED,
                    android.content.pm.PackageManager.DONT_KILL_APP);
            }
        }
        return true;
    }
    @Override public String getType(Uri uri){return "image/png";}
    @Override public Cursor query(Uri uri,String[] cols,String where,String[] args,String order){return null;}
    @Override public Uri insert(Uri uri,ContentValues values){throw new UnsupportedOperationException();}
    @Override public int delete(Uri uri,String where,String[] args){throw new UnsupportedOperationException();}
    @Override public int update(Uri uri,ContentValues values,String where,String[] args){throw new UnsupportedOperationException();}
}
