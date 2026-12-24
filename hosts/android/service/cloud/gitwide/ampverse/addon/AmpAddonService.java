package cloud.gitwide.ampverse.addon;

import android.app.Service;
import android.content.Intent;
import android.os.Binder;
import android.os.IBinder;
import org.json.JSONObject;

public final class AmpAddonService extends Service {
    private static final int LIMIT = 512 * 1024;
    private volatile IAmpHost host;
    private native boolean boot(String dir);
    private native byte[] dispatch(byte[] input);

    private android.media.AudioDeviceCallback devices;
    private android.os.HandlerThread deviceThread;

    private void watchOutputs() {
        deviceThread = new android.os.HandlerThread("amp-dj-routes");
        deviceThread.start();
        android.os.Handler handler = new android.os.Handler(deviceThread.getLooper());
        Runnable refresh = () -> dispatch(("{\"kind\":\"request\",\"id\":0,\"engine\":\"dj\","
                + "\"method\":\"refresh_outputs\",\"params\":{}}")
                .getBytes(java.nio.charset.StandardCharsets.UTF_8));
        devices = new android.media.AudioDeviceCallback() {
            private void changed() {
                // Allow AAudio's disconnect callback to settle before reopening the stream.
                handler.removeCallbacks(refresh);
                handler.postDelayed(refresh, 200);
            }
            @Override public void onAudioDevicesAdded(android.media.AudioDeviceInfo[] added) { changed(); }
            @Override public void onAudioDevicesRemoved(android.media.AudioDeviceInfo[] removed) { changed(); }
        };
        getSystemService(android.media.AudioManager.class).registerAudioDeviceCallback(devices, handler);
    }

    private void checkCaller() {
        String[] names = getPackageManager().getPackagesForUid(Binder.getCallingUid());
        if (names == null || !java.util.Arrays.asList(names).contains("cloud.gitwide.ampverse.v2"))
            throw new SecurityException();
    }

    @Override public void onCreate() {
        super.onCreate();
        String name = getPackageName();
        System.loadLibrary("amp_addon_" + name.substring(name.lastIndexOf('.') + 1));
        if (!boot(getFilesDir().getAbsolutePath())) throw new IllegalStateException("Engine startup failed");
        if (name.endsWith(".dj")) watchOutputs();
    }

    private byte[] forward(byte[] data) {
        IAmpHost h = host;
        if (h == null || data.length > LIMIT) return null;
        try {
            if ("announcement".equals(new JSONObject(new String(data, "UTF-8")).getString("kind"))) {
                h.publish(data);
                return null;
            }
            byte[] reply = h.call(data);
            return reply != null && reply.length <= LIMIT ? reply : null;
        } catch (Exception error) { return null; }
    }

    @Override public IBinder onBind(Intent intent) {
        return new IAmpAddon.Stub() {
            public void subscribe(IAmpHost client) { checkCaller(); host = client; }
            public void stop() { checkCaller(); host = null; stopSelf(); }
            public byte[] callFile(byte[] data, android.os.ParcelFileDescriptor file) {
                checkCaller();
                try (file) {
                    if (data == null || data.length > LIMIT) throw new IllegalArgumentException();
                    JSONObject request = new JSONObject(new String(data, java.nio.charset.StandardCharsets.UTF_8));
                    if (getPackageName().endsWith(".downloader") && "downloader".equals(request.getString("engine"))
                            && ("inspect_source".equals(request.getString("method")) || "add_source".equals(request.getString("method")))) {
                        java.io.File zip = java.io.File.createTempFile("provider-", ".zip", getCacheDir());
                        try {
                            try (java.io.InputStream input = new android.os.ParcelFileDescriptor.AutoCloseInputStream(file);
                                 java.io.OutputStream output = new java.io.FileOutputStream(zip)) {
                                byte[] block = new byte[65536];
                                int count, total = 0;
                                while ((count = input.read(block)) != -1) {
                                    total += count;
                                    if (total > 50 * 1024 * 1024) throw new IllegalArgumentException();
                                    output.write(block, 0, count);
                                }
                            }
                            request.getJSONObject("params").put("path", zip.getCanonicalPath());
                            return call(request.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
                        } finally {
                            zip.delete();
                        }
                    }
                    if (!"dj".equals(request.getString("engine")) || !"load_file".equals(request.getString("method")))
                        throw new IllegalArgumentException();
                    request.getJSONObject("params").put("path", "/proc/self/fd/" + file.getFd());
                    return call(request.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
                } catch(Exception e) { throw new IllegalArgumentException("Cannot open selected file"); }
            }
            public byte[] call(byte[] data) {
                checkCaller();
                if (data == null || data.length > LIMIT) throw new IllegalArgumentException("too_large");
                byte[] result = dispatch(data);
                if (result == null) throw new IllegalArgumentException("too_large");
                return result;
            }
        };
    }

    @Override public void onDestroy() {
        if (devices != null) {
            getSystemService(android.media.AudioManager.class).unregisterAudioDeviceCallback(devices);
            deviceThread.quitSafely();
        }
        super.onDestroy();
        android.os.Process.killProcess(android.os.Process.myPid());
    }
}
