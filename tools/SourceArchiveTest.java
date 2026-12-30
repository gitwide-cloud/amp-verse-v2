package cloud.gitwide.ampverse.addon;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;

public final class SourceArchiveTest {
    public static void main(String[] args) throws Exception {
        Path cache = Files.createTempDirectory("amp-archive");
        try {
            byte[] data = {1, 2, 3};
            SourceArchive.withAudio(cache.toFile(), "selection.audio", new ByteArrayInputStream(data), path -> {
                assert Arrays.equals(Files.readAllBytes(Path.of(path)), data);
                return data;
            });
            String[] previous = {null};
            for (int i = 0; i < 2; i++) {
                SourceArchive.withFile(cache.toFile(), "../../picked.zip", new ByteArrayInputStream(data), path -> {
                    Path zip = Path.of(path);
                    assert zip.getParent().equals(cache) && path.endsWith(".zip");
                    assert previous[0] == null || previous[0].equals(path);
                    previous[0] = path;
                    assert Arrays.equals(Files.readAllBytes(zip), data);
                    return data;
                });
                assert !Files.exists(Path.of(previous[0]));
            }
            try {
                SourceArchive.withAudio(cache.toFile(), "song.FLAC", new ByteArrayInputStream(data), path -> {
                    assert path.endsWith(".FLAC") && Arrays.equals(Files.readAllBytes(Path.of(path)), data);
                    throw new IOException();
                });
                throw new AssertionError();
            } catch (IOException expected) { }
            for (int length : new int[]{0, SourceArchive.LIMIT + 1}) {
                try {
                    SourceArchive.withFile(cache.toFile(), "source.zip", new ByteArrayInputStream(new byte[length]),
                            path -> { throw new AssertionError(); });
                    throw new AssertionError();
                } catch (IOException expected) { }
            }
        } finally {
            Files.delete(cache);
        }
    }
}
