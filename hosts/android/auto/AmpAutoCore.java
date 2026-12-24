package cloud.gitwide.ampverse.v2;

import android.content.Context;
import org.json.JSONObject;
import static cloud.gitwide.ampverse.v2.AutoCatalog.obj;

/** Synchronous JNI facade. Called only on worker threads. */
final class AmpAutoCore implements AutoCatalog.Backend {
    static { System.loadLibrary("amp_android"); }
    private static native String query(String profile, String request);
    private final String profile;
    volatile boolean attached;

    AmpAutoCore(Context context) { profile = context.getApplicationInfo().dataDir; }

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
