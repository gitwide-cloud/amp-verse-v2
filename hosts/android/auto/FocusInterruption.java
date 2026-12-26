package cloud.gitwide.ampverse.v2;

// Main-looper only. The asynchronous Core pause and Android gain can arrive
// in either order. Resume once, and only after both have arrived.
final class FocusInterruption {
    private enum State { IDLE, PAUSING, PAUSED, GAIN_PENDING }
    private State state = State.IDLE;

    boolean pending() { return state != State.IDLE; }
    void cancel() { state = State.IDLE; }

    boolean lose(boolean playing) {
        if (state == State.GAIN_PENDING) state = State.PAUSING;
        if (!playing || pending()) return false;
        state = State.PAUSING;
        return true;
    }

    boolean paused() {
        if (state == State.GAIN_PENDING) {
            cancel();
            return true;
        }
        if (state == State.PAUSING) state = State.PAUSED;
        return false;
    }

    boolean gain() {
        if (state == State.PAUSED) {
            cancel();
            return true;
        }
        if (state == State.PAUSING) state = State.GAIN_PENDING;
        return false;
    }
}
