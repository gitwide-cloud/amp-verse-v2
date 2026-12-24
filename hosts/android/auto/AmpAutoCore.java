package cloud.gitwide.ampverse.v2;

import android.content.Context;
import org.json.JSONObject;
import static cloud.gitwide.ampverse.v2.AutoCatalog.obj;

/** Synchronous JNI facade. Called only on worker threads. */
final class AmpAutoCore implements AutoCatalog.Backend {
    static { System.loadLibrary("amp_android"); }
    private static native String query(String profile, String request);
    private final String profile;
    private final Context app;
    private native void attachVault();

    // The media service can read an existing pairing before the Tauri activity
    // attaches. Only the normal pairing screen can create or replace it.
    private String readPairing(String id) {
        try {
            if(!id.matches("[0-9a-f]{64}")) return null;
            String alias="ampverse.v2.device."+id;
            java.security.KeyStore store=java.security.KeyStore.getInstance("AndroidKeyStore");
            store.load(null);
            java.security.Key key=store.getKey(alias,null);
            if(key==null) return null;
            android.util.AtomicFile file=new android.util.AtomicFile(new java.io.File(app.getNoBackupFilesDir(),alias));
            return readExisting(key,file);
        } catch(Exception unavailable) { return null; }
    }

    static String readExisting(java.security.Key key,android.util.AtomicFile file) throws Exception {
        byte[] sealed=file.readFully();
        if(sealed.length!=60) throw new java.io.IOException();
        javax.crypto.Cipher cipher=javax.crypto.Cipher.getInstance("AES/GCM/NoPadding");
        cipher.init(javax.crypto.Cipher.DECRYPT_MODE,key,new javax.crypto.spec.GCMParameterSpec(128,sealed,0,12));
        byte[] raw=cipher.doFinal(sealed,12,48);
        try { return android.util.Base64.encodeToString(raw,android.util.Base64.NO_WRAP); }
        finally { java.util.Arrays.fill(raw,(byte)0); }
    }
    volatile boolean attached;

    AmpAutoCore(Context context) { app=context.getApplicationContext(); profile=app.getApplicationInfo().dataDir; attachVault(); }

    @Override public Object call(String engine, String method, JSONObject params) {
        String reply = query(profile, obj("engine", engine, "method", method, "params", params).toString());
        if (reply == null) return null;
        try {
            JSONObject envelope = new JSONObject(reply);
            attached = envelope.optBoolean("attached");
            return envelope.opt("result");
        } catch (org.json.JSONException invalid) {
            return null;
        }
    }
}
