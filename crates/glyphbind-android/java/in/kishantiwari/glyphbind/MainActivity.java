// Glyphbind's Android activity: NativeActivity (which runs the Rust app) plus what only Java can
// do: the system's document picker and "save to" screen (Storage Access Framework), and "Open
// with" / "Share" while Glyphbind is already running. The Rust side (glyphbind-app/src/android.rs)
// calls the static methods below through JNI and polls for results.
// Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
package in.kishantiwari.glyphbind;

import android.app.NativeActivity;
import android.content.ClipData;
import android.content.ContentResolver;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;
import android.provider.DocumentsContract;
import android.provider.OpenableColumns;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.concurrent.ConcurrentLinkedQueue;

public class MainActivity extends NativeActivity {
    private static final int PICK = 1, CREATE = 2, TREE = 3;
    // Events for the app, one string each: a kind, then one address per line.
    // "open" (another app handed over a document), "pick", "create", "tree", "cancel".
    private static final ConcurrentLinkedQueue<String> EVENTS = new ConcurrentLinkedQueue<>();
    private static volatile MainActivity current;

    @Override
    protected void onCreate(Bundle saved) {
        current = this;
        super.onCreate(saved);
        if (saved == null) handOver(getIntent());
    }

    @Override
    protected void onDestroy() {
        if (current == this) current = null;
        super.onDestroy();
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        handOver(intent);
    }

    private static void handOver(Intent i) {
        if (i == null) return;
        Uri u = i.getData();
        if (u == null && Intent.ACTION_SEND.equals(i.getAction())) u = i.getParcelableExtra(Intent.EXTRA_STREAM);
        if (u != null) EVENTS.add("open\n" + u);
    }

    /** The next event, or null. */
    public static String poll() {
        return EVENTS.poll();
    }

    /** Opens the system picker for documents of these types (one per line; "*\/*" for any). */
    public static void pick(final String mimes, final boolean multiple) {
        final String[] m = mimes.split("\n");
        start(PICK, new Intent(Intent.ACTION_OPEN_DOCUMENT)
                .addCategory(Intent.CATEGORY_OPENABLE)
                .setType(m.length == 1 ? m[0] : "*/*")
                .putExtra(Intent.EXTRA_MIME_TYPES, m)
                .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, multiple));
    }

    /** Asks where to save a new document called name. */
    public static void create(String name, String mime) {
        start(CREATE, new Intent(Intent.ACTION_CREATE_DOCUMENT)
                .addCategory(Intent.CATEGORY_OPENABLE)
                .setType(mime)
                .putExtra(Intent.EXTRA_TITLE, name));
    }

    /** Asks for a folder to save several documents in. */
    public static void tree() {
        start(TREE, new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE));
    }

    private static void start(final int request, final Intent intent) {
        final MainActivity a = current;
        if (a == null) {
            EVENTS.add("cancel");
            return;
        }
        a.runOnUiThread(new Runnable() {
            public void run() {
                try {
                    a.startActivityForResult(intent, request);
                } catch (Exception e) {
                    EVENTS.add("cancel");
                }
            }
        });
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (result != RESULT_OK || data == null) {
            EVENTS.add("cancel");
            return;
        }
        StringBuilder s = new StringBuilder(request == PICK ? "pick" : request == CREATE ? "create" : "tree");
        int flags = data.getFlags() & (Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
        ClipData clip = data.getClipData();
        if (clip != null) {
            for (int k = 0; k < clip.getItemCount(); k++) keep(s, clip.getItemAt(k).getUri(), flags);
        } else {
            keep(s, data.getData(), flags);
        }
        EVENTS.add(s.toString());
    }

    // Keeps the permission across restarts, so a saved document can be written back later.
    private void keep(StringBuilder s, Uri u, int flags) {
        if (u == null) return;
        try {
            getContentResolver().takePersistableUriPermission(u, flags);
        } catch (Exception ignored) {
        }
        s.append('\n').append(u);
    }

    /** Copies the document at uri into dir under its own name; its path, or null. */
    public static String copyIn(String uri, String dir) {
        MainActivity a = current;
        if (a == null) return null;
        Uri u = Uri.parse(uri);
        ContentResolver r = a.getContentResolver();
        File out = new File(dir, safeName(displayName(r, u)));
        try (InputStream in = r.openInputStream(u); OutputStream o = new FileOutputStream(out)) {
            if (in == null) return null;
            copy(in, o);
            return out.getPath();
        } catch (Exception e) {
            return null;
        }
    }

    /** Writes the file at path to the document at uri, replacing its contents. */
    public static boolean copyOut(String path, String uri) {
        MainActivity a = current;
        if (a == null) return false;
        try (InputStream in = new FileInputStream(path); OutputStream o = a.getContentResolver().openOutputStream(Uri.parse(uri), "wt")) {
            if (o == null) return false;
            copy(in, o);
            return true;
        } catch (Exception e) {
            return false;
        }
    }

    /** Creates a document called name in the folder tree; its address, or null. */
    public static String createIn(String tree, String name, String mime) {
        MainActivity a = current;
        if (a == null) return null;
        try {
            Uri t = Uri.parse(tree);
            Uri folder = DocumentsContract.buildDocumentUriUsingTree(t, DocumentsContract.getTreeDocumentId(t));
            Uri doc = DocumentsContract.createDocument(a.getContentResolver(), folder, mime, name);
            return doc == null ? null : doc.toString();
        } catch (Exception e) {
            return null;
        }
    }

    private static void copy(InputStream in, OutputStream o) throws java.io.IOException {
        byte[] buf = new byte[1 << 16];
        for (int n; (n = in.read(buf)) > 0; ) o.write(buf, 0, n);
    }

    private static String displayName(ContentResolver r, Uri u) {
        try (Cursor c = r.query(u, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst() && !c.isNull(0)) return c.getString(0);
        } catch (Exception ignored) {
        }
        String last = u.getLastPathSegment();
        return last == null ? "Document.pdf" : last;
    }

    private static String safeName(String name) {
        String base = name.substring(Math.max(name.lastIndexOf('/'), name.lastIndexOf(':')) + 1);
        String s = base.replaceAll("[\\p{Cntrl}<>:\"/\\\\|?*]", "_").trim();
        return s.isEmpty() ? "Document.pdf" : s;
    }
}
