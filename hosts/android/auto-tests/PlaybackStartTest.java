package cloud.gitwide.ampverse.v2;

public final class PlaybackStartTest {
    public static void main(String[] args) {
        assert PlaybackStart.startsService("player.preparing", "");
        assert PlaybackStart.startsService("player.state", "playing");
        assert !PlaybackStart.startsService("remote.state", "playing");
        assert !PlaybackStart.startsService("player.state", "stopped");
        assert PlaybackStart.idleDelayMs("stopped", false) > 308L;
        assert PlaybackStart.idleDelayMs("stopped", false) <= 5000L;
        assert PlaybackStart.idleDelayMs("paused", false) == 600000L;
        assert PlaybackStart.idleDelayMs("stopped", true) > 60000L;
        assert PlaybackStart.idleDelayMs("stopped", true) <= 65000L;
        assert PlaybackStart.idleDelayMs("paused", true) == 600000L;
        assert "buffering".equals(PlaybackStart.sessionState("stopped", true));
        assert "stopped".equals(PlaybackStart.sessionState("stopped", false));
        assert "paused".equals(PlaybackStart.sessionState("paused", true));
        assert PlaybackStart.canPause(PlaybackStart.sessionState("stopped", true));
        assert PlaybackStart.canPause("playing");
        assert !PlaybackStart.canPause("paused");
        assert !PlaybackStart.canPause("stopped");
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
