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
        if (name.endsWith(".downloader")) {
            try {
                android.system.Os.setenv("AMP_EXTRACTOR_BIN", getApplicationInfo().nativeLibraryDir, true);
                android.system.Os.setenv("AMP_EXTRACTOR_HOME", extractorDir().getAbsolutePath(), true);
            } catch (Exception error) { throw new IllegalStateException("Downloader configuration failed", error); }
        }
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

    // Called from worker threads via JNI, never exposed through Binder.
    private String bookTree(String path, String operation) {
        if (!getPackageName().endsWith(".bookshelf")) return null;
        try { return BookFolderActivity.access(getContentResolver(), path, operation); }
        catch (Exception ignored) { return null; }
    }

    private boolean sourceRequest(JSONObject request) {
        String method = request.optString("method");
        return "downloader".equals(request.optString("engine"))
            && ("inspect_source".equals(method) || "add_source".equals(method));
    }

    private boolean labImport(JSONObject request) {
        return "lab".equals(request.optString("engine")) && "import_download".equals(request.optString("method"));
    }

    private java.io.File extractorDir() throws android.content.pm.PackageManager.NameNotFoundException {
        long version = getPackageManager().getPackageInfo(getPackageName(), 0).lastUpdateTime;
        return new java.io.File(getNoBackupFilesDir(), "extractor-" + version);
    }

    // Extract only the runtime signed into this APK. No server files enter this directory.
    private synchronized void prepareExtractor() throws Exception {
        var dest = extractorDir();
        if (dest.isDirectory()) return;
        var stage = new java.io.File(dest.getPath() + ".new");
        var archive = new java.io.File(getApplicationInfo().nativeLibraryDir, "libamp_runtime.so");
        try (var zip = new java.util.zip.ZipInputStream(new java.io.BufferedInputStream(new java.io.FileInputStream(archive)))) {
            for (var entry = zip.getNextEntry(); entry != null; entry = zip.getNextEntry()) {
                var file = new java.io.File(stage, entry.getName());
                if (!file.getCanonicalPath().startsWith(stage.getCanonicalPath() + "/")) throw new SecurityException();
                java.nio.file.Files.createDirectories(file.getParentFile().toPath());
                java.nio.file.Files.copy(zip, file.toPath(), java.nio.file.StandardCopyOption.REPLACE_EXISTING);
            }
        }
        if (!new java.io.File(stage, "extract.py").isFile() || !stage.renameTo(dest))
            throw new java.io.IOException("Could not prepare the audio extractor");
    }

    private byte[] checkedDispatch(byte[] data) {
        if (data == null || data.length > LIMIT) throw new IllegalArgumentException("too_large");
        if (getPackageName().endsWith(".downloader")) {
            try {
                String method = new JSONObject(new String(data, "UTF-8")).optString("method");
                if ("resolve".equals(method) || "download".equals(method) || "import_playlist".equals(method)) prepareExtractor();
            } catch (Exception e) { throw new IllegalStateException("Cannot prepare the audio extractor", e); }
        }
        byte[] result = dispatch(data);
        if (result == null) throw new IllegalArgumentException("too_large");
        return result;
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
                    if (sourceRequest(request) && getPackageName().endsWith(".downloader")) {
                        if (file.getStatSize() > SourceArchive.LIMIT) throw new IllegalArgumentException();
                        JSONObject params = request.getJSONObject("params");
                        try (var input = new android.os.ParcelFileDescriptor.AutoCloseInputStream(file)) {
                            return SourceArchive.withFile(getCacheDir(), params.getString("path"), input, path -> {
                                params.put("path", path);
                                return checkedDispatch(request.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
                            });
                        }
                    }
                    boolean djFile = getPackageName().endsWith(".dj") && "dj".equals(request.getString("engine"))
                            && "load_file".equals(request.getString("method"));
                    if (djFile || (labImport(request) && getPackageName().endsWith(".lab"))) {
                        if (file.getStatSize() > SourceArchive.AUDIO_LIMIT) throw new IllegalArgumentException();
                        JSONObject params = request.getJSONObject("params");
                        try (var input = new android.os.ParcelFileDescriptor.AutoCloseInputStream(file)) {
                            // DJ cannot reopen the host's file by path under its own Android identity.
                            String name = djFile ? "selection.audio" : params.getString("name");
                            return SourceArchive.withAudio(getCacheDir(), name, input, path -> {
                                params.put("path", path);
                                return checkedDispatch(request.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
                            });
                        }
                    }
                    throw new IllegalArgumentException();
                } catch(Exception e) { throw new IllegalArgumentException("Cannot open selected file"); }
            }
            public byte[] call(byte[] data) {
                checkCaller();
                if (data == null || data.length > LIMIT) throw new IllegalArgumentException("too_large");
                if (getPackageName().endsWith(".downloader") || getPackageName().endsWith(".lab")) {
                    try {
                        JSONObject request = new JSONObject(new String(data, java.nio.charset.StandardCharsets.UTF_8));
                        if (sourceRequest(request) || labImport(request)) throw new SecurityException("Select the file in AMP Verse.");
                    } catch (org.json.JSONException invalid) { throw new IllegalArgumentException("Invalid request"); }
                }
                return checkedDispatch(data);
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
