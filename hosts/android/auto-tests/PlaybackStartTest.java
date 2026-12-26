package cloud.gitwide.ampverse.v2;

public final class PlaybackStartTest {
    public static void main(String[] args) {
        assert PlaybackStart.startsService("player.preparing", "");
        assert PlaybackStart.startsService("player.state", "playing");
        assert !PlaybackStart.startsService("remote.state", "playing");
        assert !PlaybackStart.startsService("player.state", "stopped");
        assert PlaybackStart.idleDelayMs("stopped") > 308L;
        assert PlaybackStart.idleDelayMs("stopped") <= 5000L;
        assert PlaybackStart.idleDelayMs("paused") == 600000L;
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
