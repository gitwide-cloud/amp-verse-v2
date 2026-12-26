package cloud.gitwide.ampverse.v2;

public final class PlaybackStartTest {
    public static void main(String[] args) {
        assert PlaybackStart.startsService("player.preparing", "");
        assert PlaybackStart.startsService("player.state", "playing");
        assert !PlaybackStart.startsService("remote.state", "playing");
        assert !PlaybackStart.startsService("player.state", "stopped");
        PlaybackStart start = new PlaybackStart();
        assert !start.awaitPlayback("stopped");
        start.begin();
        assert start.awaitPlayback("stopped");
        assert !start.awaitPlayback("playing");
        assert !start.awaitPlayback("stopped");
        start.begin();
        start.cancel();
        assert !start.awaitPlayback("stopped");
        start.begin();
        assert !start.awaitPlayback("paused");
        assert !start.awaitPlayback("stopped");
    }
}
