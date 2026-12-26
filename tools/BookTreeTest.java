package cloud.gitwide.ampverse.addon;

public final class BookTreeTest {
    public static void main(String[] args) {
        String primary = "/storage/emulated/10";
        String id = "primary:Audiobooks/Kids";
        String root = primary + "/Audiobooks/Kids";
        assert BookTree.path(primary, id).equals(root);
        assert BookTree.document(primary, id, root).equals(id);
        String file = "/Volume 1/A & B #2.mp3.download";
        assert BookTree.document(primary, id, root + file).equals(id + file);
        assert BookTree.document(primary, id, root + "2" + file) == null;
        assert BookTree.document(primary, id, "/storage/emulated/0/Audiobooks/Kids") == null;
        assert BookTree.path(primary, "ABCD-1234:Stories").equals("/storage/ABCD-1234/Stories");
        for (String bad : new String[]{"primary:", "primary:/books", "primary:books/..", "x:foo//bar",
                                      "emulated:0/books", "bad/vol:x", "missing", "primary:x\\y"}) {
            try { BookTree.path(primary, bad); throw new AssertionError(bad); }
            catch (IllegalArgumentException ok) { }
        }
        try { BookTree.document(primary, id, root + "/../other"); throw new AssertionError(); }
        catch (IllegalArgumentException ok) { }
        System.out.println("Scoped Bookshelf path checks passed");
    }
}
