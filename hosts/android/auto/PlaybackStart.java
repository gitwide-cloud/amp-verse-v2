package cloud.gitwide.ampverse.v2;

// The queue publishes stopped before play opens the first decoder.
final class PlaybackStart {
    private boolean preparing;

    static boolean startsService(String topic, String state) {
        return "player.preparing".equals(topic)
            || ("player.state".equals(topic) && "playing".equals(state));
    }

    // Android can refuse a foreground service restart between tracks while locked.
    static long idleDelayMs(String state, boolean advancingStream) {
        if (!"stopped".equals(state)) return 600000L;
        // Player allows advance_stream 60 seconds to resolve and open a remote track.
        // Keep five seconds for delivery of the resulting playback event.
        return advancingStream ? 65000L : 5000L;
    }

    static boolean canPause(String state) {
        return "playing".equals(state) || "buffering".equals(state);
    }

    static String sessionState(String state, boolean advancingStream) {
        return "stopped".equals(state) && advancingStream ? "buffering" : state;
    }

    void begin() { preparing = true; }
    void cancel() { preparing = false; }
    boolean awaitPlayback(String state) {
        if (!"stopped".equals(state)) preparing = false;
        return preparing;
    }
}
