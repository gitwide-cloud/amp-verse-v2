package cloud.gitwide.ampverse.addon;

import android.app.Activity;
import android.content.ContentResolver;
import android.content.Intent;
import android.content.UriPermission;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;
import android.os.Environment;
import android.os.ParcelFileDescriptor;
import android.provider.DocumentsContract;
import android.provider.DocumentsContract.Document;
import org.json.JSONArray;

// Run the Android picker in Bookshelf's own UID. The music app receives a
// display path only. Android retains the read grant for the Bookshelf APK.
public final class BookFolderActivity extends Activity {
    private static final int READ = Intent.FLAG_GRANT_READ_URI_PERMISSION;
    private static final String AUTHORITY = "com.android.externalstorage.documents";

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        if (!"cloud.gitwide.ampverse.v2".equals(getCallingPackage())) {
            finish();
            return;
        }
        if (state == null) {
            Intent picker = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE)
                .addFlags(READ | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION);
            startActivityForResult(picker, 1);
        }
    }

    private static String primary() {
        return Environment.getExternalStorageDirectory().getAbsolutePath();
    }

    private static boolean valid(Uri uri) {
        return uri != null && "content".equals(uri.getScheme()) &&
            AUTHORITY.equals(uri.getAuthority()) && DocumentsContract.isTreeUri(uri);
    }

    @Override protected void onActivityResult(int request, int code, Intent result) {
        super.onActivityResult(request, code, result);
        if (request == 1 && code == RESULT_OK) {
            try {
                Uri tree = result.getData();
                if (!valid(tree) || (result.getFlags() & READ) == 0) throw new IllegalArgumentException();
                String root = BookTree.path(primary(), DocumentsContract.getTreeDocumentId(tree));
                getContentResolver().takePersistableUriPermission(tree, READ);
                setResult(RESULT_OK, new Intent().putExtra("book_folder", root));
            } catch (RuntimeException e) {
                setResult(RESULT_FIRST_USER);
            }
        }
        finish();
    }

    // JNI operations never accept URIs from callers. Derive every child from
    // a live, user-approved grant; Android checks the tree again when opening.
    static String access(ContentResolver resolver, String path, String op) throws Exception {
        String primary = primary();
        Uri best = null;
        String doc = null;
        int depth = 0;
        for (UriPermission permission : resolver.getPersistedUriPermissions()) {
            Uri uri = permission.getUri();
            if (!permission.isReadPermission() || !valid(uri)) continue;
            String root = DocumentsContract.getTreeDocumentId(uri);
            String id = BookTree.document(primary, root, path);
            if (id != null && root.length() > depth) {
                best = uri;
                doc = id;
                depth = root.length();
            }
        }
        if (best == null) return "";
        if ("check".equals(op)) return "yes";
        if ("release".equals(op)) {
            if (doc.equals(DocumentsContract.getTreeDocumentId(best)))
                resolver.releasePersistableUriPermission(best, READ);
            return "ok";
        }
        if ("open".equals(op)) {
            Uri file = DocumentsContract.buildDocumentUriUsingTree(best, doc);
            try (ParcelFileDescriptor input = resolver.openFileDescriptor(file, "r")) {
                if (input == null || input.getStatSize() < 0) throw new IllegalArgumentException();
                return Integer.toString(input.detachFd());
            }
        }
        if (!"list".equals(op)) throw new IllegalArgumentException();
        Uri children = DocumentsContract.buildChildDocumentsUriUsingTree(best, doc);
        JSONArray result = new JSONArray();
        String[] fields = { Document.COLUMN_DOCUMENT_ID, Document.COLUMN_MIME_TYPE };
        try (Cursor c = resolver.query(children, fields, null, null, null)) {
            if (c == null) throw new IllegalArgumentException();
            while (c.moveToNext()) {
                String child = c.getString(0);
                if (child == null || !child.startsWith(doc + "/")) continue;
                String name = child.substring(doc.length() + 1);
                if (name.isEmpty() || name.contains("/") || name.contains("\\") ||
                    name.equals(".") || name.equals("..") || name.indexOf(0) >= 0) continue;
                if (result.length() >= 50000) throw new IllegalArgumentException();
                result.put(new JSONArray().put(name).put(Document.MIME_TYPE_DIR.equals(c.getString(1))));
            }
        }
        return result.toString();
    }
}
