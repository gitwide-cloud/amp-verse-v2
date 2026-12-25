package cloud.gitwide.ampverse.addon;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.UUID;

final class SourceArchive {
    static final int LIMIT = 64 * 1024 * 1024;
    interface Import { byte[] run(String path) throws Exception; }

    // The engine binds approval to the inspected path. Recreate that path only inside this APK.
    static synchronized byte[] withFile(File cache, String selection, InputStream source, Import task)
            throws Exception {
        UUID id = UUID.nameUUIDFromBytes(selection.getBytes(StandardCharsets.UTF_8));
        File zip = new File(cache, "source-" + id + ".zip");
        Files.deleteIfExists(zip.toPath());
        if (!zip.createNewFile()) throw new IOException();
        try {
            try (FileOutputStream out = new FileOutputStream(zip)) {
                byte[] buffer = new byte[65536];
                int total = 0;
                for (int n; (n = source.read(buffer)) != -1;) {
                    total += n;
                    if (total > LIMIT) throw new IOException();
                    out.write(buffer, 0, n);
                }
                if (total == 0) throw new IOException();
            }
            return task.run(zip.getAbsolutePath());
        } finally {
            Files.deleteIfExists(zip.toPath());
        }
    }
}
