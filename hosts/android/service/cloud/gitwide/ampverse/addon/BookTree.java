package cloud.gitwide.ampverse.addon;

// ExternalStorageProvider maps document IDs to primary/SD paths. Never use a
// display name as an identifier or allow a sibling with the same text prefix.
final class BookTree {
    static String path(String primary, String id) {
        int split = id.indexOf(':');
        if (split < 1 || split == id.length() - 1) throw new IllegalArgumentException();
        String volume = id.substring(0, split);
        String base;
        if ("primary".equals(volume)) base = primary;
        else if (volume.matches("[A-Za-z0-9]+(-[A-Za-z0-9]+)*") && !"emulated".equals(volume))
            base = "/storage/" + volume;
        else throw new IllegalArgumentException();
        String relative = id.substring(split + 1);
        validate(relative);
        return base + "/" + relative;
    }

    private static void validate(String path) {
        for (String part : path.split("/", -1))
            if (part.isEmpty() || part.equals(".") || part.equals("..") ||
                part.indexOf(0) >= 0 || part.indexOf('\\') >= 0)
                throw new IllegalArgumentException();
    }

    static String document(String primary, String tree, String path) {
        String root = path(primary, tree);
        if (path.equals(root)) return tree;
        if (!path.startsWith(root + "/")) return null;
        String tail = path.substring(root.length() + 1);
        validate(tail);
        return tree + "/" + tail;
    }
}
