package cloud.gitwide.ampverse.v2;

// The queue publishes stopped before play opens the first decoder.
final class PlaybackStart {
    private boolean preparing;

    static boolean startsService(String topic, String state) {
        return "player.preparing".equals(topic)
            || ("player.state".equals(topic) && "playing".equals(state));
    }

    void begin() { preparing = true; }
    void cancel() { preparing = false; }
    boolean awaitPlayback(String state) {
        if (!"stopped".equals(state)) preparing = false;
        return preparing;
    }
}
