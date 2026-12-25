package cloud.gitwide.ampverse.addon;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.UUID;

final class SourceArchive {
    static final int LIMIT = 50 * 1024 * 1024;
    static final long AUDIO_LIMIT = 4L * 1024 * 1024 * 1024;
    interface Import { byte[] run(String path) throws Exception; }

    // The engine binds approval to the inspected path. Recreate that path only inside this APK.
    static synchronized byte[] withFile(File cache, String selection, InputStream source, Import task)
            throws Exception {
        UUID id = UUID.nameUUIDFromBytes(selection.getBytes(StandardCharsets.UTF_8));
        File zip = new File(cache, "source-" + id + ".zip");
        Files.deleteIfExists(zip.toPath());
        if (!zip.createNewFile()) throw new IOException();
        return stage(zip, LIMIT, source, task);
    }

    static byte[] withAudio(File cache, String name, InputStream source, Import task) throws Exception {
        int dot = name.lastIndexOf('.');
        if (dot < 1 || !name.substring(dot + 1).matches("[a-zA-Z0-9]{1,10}")) throw new IOException();
        return stage(File.createTempFile("audio-", name.substring(dot), cache), AUDIO_LIMIT, source, task);
    }

    private static byte[] stage(File target, long limit, InputStream source, Import task) throws Exception {
        try {
            try (FileOutputStream out = new FileOutputStream(target)) {
                byte[] buffer = new byte[65536];
                long total = 0;
                for (int n; (n = source.read(buffer)) != -1;) {
                    total += n;
                    if (total > limit) throw new IOException();
                    out.write(buffer, 0, n);
                }
                if (total == 0) throw new IOException();
            }
            return task.run(target.getAbsolutePath());
        } finally {
            Files.deleteIfExists(target.toPath());
        }
    }
}
