package cloud.gitwide.ampverse.v2;

public final class FocusInterruptionTest {
    private static void check(boolean value) {
        if (!value) throw new AssertionError();
    }
    public static void main(String[] args) {
        FocusInterruption f = new FocusInterruption();
        check(!f.lose(false) && !f.gain());
        check(f.lose(true) && !f.lose(true));
        check(!f.paused() && f.pending() && f.gain() && !f.gain());
        check(f.lose(true) && !f.gain() && !f.gain());
        check(f.paused() && !f.paused() && !f.pending());
        check(f.lose(true) && !f.gain() && !f.lose(true));
        check(!f.paused() && f.pending() && f.gain());
        check(f.lose(true) && !f.paused());
        f.cancel();
        check(!f.gain() && !f.pending());
        check(f.lose(true) && !f.gain());
        f.cancel();
        check(!f.paused() && !f.pending());
        System.out.println("Focus interruption regressions passed.");
    }
}
