// Glyphbind's Android activity: NativeActivity (which runs the Rust app) plus what only Java can
// do: the system's document picker and "save to" screen (Storage Access Framework), and "Open
// with" / "Share" while Glyphbind is already running. The Rust side (glyphbind-app/src/mobile/android.rs)
// calls the static methods below through JNI and polls for results.
// Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
package in.kishantiwari.glyphbind;

import android.app.NativeActivity;
import android.app.PendingIntent;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Intent;
import android.content.pm.PackageInstaller;
import android.database.Cursor;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.CancellationSignal;
import android.os.ParcelFileDescriptor;
import android.print.PageRange;
import android.print.PrintAttributes;
import android.print.PrintDocumentAdapter;
import android.print.PrintDocumentInfo;
import android.print.PrintManager;
import android.provider.DocumentsContract;
import android.provider.MediaStore;
import android.provider.OpenableColumns;
import android.speech.tts.TextToSpeech;
import android.text.InputType;
import android.view.HapticFeedbackConstants;
import android.view.KeyEvent;
import android.view.View;
import android.view.WindowManager;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.concurrent.ConcurrentLinkedQueue;

public class MainActivity extends NativeActivity {
    private static final int PICK = 1, CREATE = 2, TREE = 3, PHOTO = 4;
    // Events for the app, one string each: a kind, then one address per line.
    // "open" (another app handed over a document), "pick", "create", "tree", "photo", "nocamera",
    // "cancel".
    private static final ConcurrentLinkedQueue<String> EVENTS = new ConcurrentLinkedQueue<>();
    private static volatile MainActivity current;

    /** Tells the app that there is an event (a Rust function, registered at the app's first call). */
    private static native void wake();

    private static void send(String event) {
        EVENTS.add(event);
        try {
            wake();
        } catch (UnsatisfiedLinkError e) {
            // The app is still starting: it looks at the events once it runs.
        }
    }
    // Takes what the on-screen keyboard types (NativeActivity has no text field of its own).
    private View typing;
    private static volatile TextToSpeech voice;
    private static volatile int speech;

    @Override
    protected void onCreate(Bundle saved) {
        current = this;
        // The keyboard takes its room from the window instead of covering the field typed in.
        getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE | WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_HIDDEN);
        super.onCreate(saved);
        typing = new Typing(this);
        addContentView(typing, new android.view.ViewGroup.LayoutParams(1, 1));
        if (saved == null) handOver(getIntent());
    }

    @Override
    protected void onDestroy() {
        if (current == this) current = null;
        stopSpeaking();
        // NativeActivity waits here for the app's own thread to end, which it never does, and a
        // second one cannot start in the same process: the app hung until Android stopped it.
        // End at once instead; Android starts the app afresh.
        android.os.Process.killProcess(android.os.Process.myPid());
        super.onDestroy();
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        if (intent.hasExtra(PackageInstaller.EXTRA_STATUS)) {
            installResult(intent);
            return;
        }
        setIntent(intent);
        handOver(intent);
    }

    private static void handOver(Intent i) {
        if (i == null) return;
        Uri u = i.getData();
        if (u == null && Intent.ACTION_SEND.equals(i.getAction())) u = i.getParcelableExtra(Intent.EXTRA_STREAM);
        if (u != null) send("open\n" + u);
    }

    /** An invisible view the keyboard writes to; every change goes to the app as an event. */
    private static class Typing extends View {
        Typing(Context c) {
            super(c);
            setFocusable(true);
            setFocusableInTouchMode(true);
        }

        @Override
        public boolean onCheckIsTextEditor() {
            return true;
        }

        @Override
        public InputConnection onCreateInputConnection(EditorInfo info) {
            info.inputType = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_AUTO_CORRECT;
            info.imeOptions = EditorInfo.IME_FLAG_NO_FULLSCREEN | EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_ACTION_DONE;
            return new BaseInputConnection(this, false) {
                // The word being composed, already shown in the app's field: replaced as it changes.
                private String word = "";

                private void replace(CharSequence with) {
                    int same = 0;
                    while (same < word.length() && same < with.length() && word.charAt(same) == with.charAt(same)) same++;
                    // Never half of an emoji.
                    if (same > 0 && Character.isHighSurrogate(word.charAt(same - 1))) same--;
                    int gone = word.codePointCount(same, word.length());
                    if (gone > 0) send("erase\n" + gone);
                    if (same < with.length()) send("text\n" + with.subSequence(same, with.length()));
                }

                @Override
                public boolean setComposingText(CharSequence t, int cursor) {
                    replace(t);
                    word = t.toString();
                    return true;
                }

                @Override
                public boolean commitText(CharSequence t, int cursor) {
                    replace(t);
                    word = "";
                    return true;
                }

                @Override
                public boolean finishComposingText() {
                    word = "";
                    return true;
                }

                @Override
                public boolean deleteSurroundingText(int before, int after) {
                    if (before > 0) send("erase\n" + before);
                    return true;
                }

                @Override
                public boolean performEditorAction(int action) {
                    send("enter");
                    return true;
                }

                @Override
                public boolean sendKeyEvent(KeyEvent e) {
                    if (e.getAction() != KeyEvent.ACTION_DOWN) return true;
                    int c = e.getUnicodeChar();
                    if (e.getKeyCode() == KeyEvent.KEYCODE_DEL) send("erase\n1");
                    else if (e.getKeyCode() == KeyEvent.KEYCODE_ENTER) send("enter");
                    else if (c > 0) send("text\n" + new String(Character.toChars(c)));
                    return true;
                }
            };
        }
    }

    private static volatile boolean wantKeyboard;

    /** Shows or hides the on-screen keyboard. */
    public static void keyboard(final boolean show) {
        final MainActivity a = current;
        wantKeyboard = show;
        if (a == null) return;
        a.runOnUiThread(new Runnable() {
            public void run() {
                final InputMethodManager m = (InputMethodManager) a.getSystemService(INPUT_METHOD_SERVICE);
                if (m == null) return;
                if (show) {
                    a.typing.requestFocus();
                    m.restartInput(a.typing);
                    a.show(m, 20);
                } else {
                    m.hideSoftInputFromWindow(a.typing.getWindowToken(), 0);
                    a.typing.clearFocus();
                }
            }
        });
    }

    // Android refuses the keyboard until it has taken note that the view has the focus, which
    // takes a moment on some phones: ask again until it accepts, for a second at most.
    private void show(final InputMethodManager m, final int tries) {
        if (!wantKeyboard || m.showSoftInput(typing, 0) || tries == 0) return;
        typing.postDelayed(new Runnable() {
            public void run() {
                typing.requestFocus();
                show(m, tries - 1);
            }
        }, 50);
    }

    /** Puts the app in the background, as Back does on a start screen. */
    public static void leave() {
        final MainActivity a = current;
        if (a == null) return;
        a.runOnUiThread(new Runnable() {
            public void run() {
                a.moveTaskToBack(true);
            }
        });
    }

    /** Reads text aloud with the phone's voice. */
    public static void speak(final String text) {
        final MainActivity a = current;
        if (a == null) return;
        stopSpeaking();
        final int turn = ++speech;
        voice = new TextToSpeech(a.getApplicationContext(), new TextToSpeech.OnInitListener() {
            public void onInit(int status) {
                TextToSpeech v = voice;
                // (A voice that was replaced or stopped while it was starting.)
                if (turn != speech || v == null) return;
                if (status != TextToSpeech.SUCCESS) {
                    send("novoice");
                    return;
                }
                // In pieces: a voice refuses very long texts. Each ends at a space.
                int max = Math.min(3000, TextToSpeech.getMaxSpeechInputLength() - 1);
                for (int i = 0; i < text.length(); ) {
                    int end = Math.min(text.length(), i + max);
                    if (end < text.length()) {
                        int space = text.lastIndexOf(' ', end);
                        if (space > i) end = space;
                    }
                    v.speak(text.substring(i, end), TextToSpeech.QUEUE_ADD, null, "page" + i);
                    i = end;
                }
                send("speaking");
            }
        });
    }

    public static void stopSpeaking() {
        TextToSpeech v = voice;
        voice = null;
        if (v != null) v.shutdown();
    }

    public static boolean speaking() {
        TextToSpeech v = voice;
        return v != null && v.isSpeaking();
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

    // Where the camera app puts the photo being taken: an entry of the gallery that Glyphbind
    // made, which needs no permission (from Android 10 on) and is deleted once it is read.
    private static volatile Uri photo;

    /** Takes a photo with the camera app. */
    public static void photo() {
        MainActivity a = current;
        try {
            if (a == null || Build.VERSION.SDK_INT < 29) throw new Exception();
            ContentValues v = new ContentValues();
            v.put(MediaStore.MediaColumns.DISPLAY_NAME, "Glyphbind scan.jpg");
            v.put(MediaStore.MediaColumns.MIME_TYPE, "image/jpeg");
            photo = a.getContentResolver().insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, v);
            if (photo == null) throw new Exception();
        } catch (Exception e) {
            send("nocamera");
            return;
        }
        start(PHOTO, new Intent(MediaStore.ACTION_IMAGE_CAPTURE).putExtra(MediaStore.EXTRA_OUTPUT, photo));
    }

    // Reads the photo beside the app and takes it out of the gallery again.
    private void photoTaken(final boolean taken) {
        final Uri u = photo;
        photo = null;
        if (u == null) {
            send("cancel");
            return;
        }
        new Thread(new Runnable() {
            public void run() {
                File dir = new File(getCacheDir(), "photo-" + System.currentTimeMillis());
                String path = taken && dir.mkdirs() ? copyIn(u.toString(), dir.getPath()) : null;
                try {
                    getContentResolver().delete(u, null, null);
                } catch (Exception ignored) {
                }
                send(path == null ? "cancel" : "photo\n" + path);
            }
        }).start();
    }

    /** A short buzz: the finger held down has selected something. */
    public static void buzz() {
        final MainActivity a = current;
        if (a == null) return;
        a.runOnUiThread(new Runnable() {
            public void run() {
                a.getWindow().getDecorView().performHapticFeedback(HapticFeedbackConstants.LONG_PRESS);
            }
        });
    }

    private static void start(final int request, final Intent intent) {
        final MainActivity a = current;
        if (a == null) {
            send("cancel");
            return;
        }
        a.runOnUiThread(new Runnable() {
            public void run() {
                try {
                    a.startActivityForResult(intent, request);
                } catch (Exception e) {
                    if (request == PHOTO) a.photoTaken(false);
                    send(request == PHOTO ? "nocamera" : "cancel");
                }
            }
        });
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request == PHOTO) {
            photoTaken(result == RESULT_OK);
            return;
        }
        if (result != RESULT_OK || data == null) {
            send("cancel");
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
        send(s.toString());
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
            // (Half a document is none.)
            out.delete();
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

    /** Opens a web, DOI or e-mail address in the app the system chooses. */
    public static boolean openUrl(String url) {
        MainActivity a = current;
        if (a == null) return false;
        try {
            a.startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)));
            return true;
        } catch (Exception e) {
            return false;
        }
    }

    /** Puts text on the clipboard. */
    public static void copyText(final String text) {
        final MainActivity a = current;
        if (a == null) return;
        a.runOnUiThread(new Runnable() {
            public void run() {
                ClipboardManager c = (ClipboardManager) a.getSystemService(CLIPBOARD_SERVICE);
                if (c != null) c.setPrimaryClip(ClipData.newPlainText("Glyphbind", text));
            }
        });
    }

    /** Prints the PDF at path with the system's print screen (printers, Save as PDF). */
    public static void print(final String path, final String title) {
        final MainActivity a = current;
        if (a == null) return;
        a.runOnUiThread(new Runnable() {
            public void run() {
                PrintManager pm = (PrintManager) a.getSystemService(PRINT_SERVICE);
                if (pm == null) return;
                pm.print(title, new PrintDocumentAdapter() {
                    @Override
                    public void onLayout(PrintAttributes old, PrintAttributes now, CancellationSignal cancel, LayoutResultCallback done, Bundle extras) {
                        if (cancel.isCanceled()) {
                            done.onLayoutCancelled();
                            return;
                        }
                        done.onLayoutFinished(new PrintDocumentInfo.Builder(title + ".pdf").setContentType(PrintDocumentInfo.CONTENT_TYPE_DOCUMENT).build(), true);
                    }

                    @Override
                    public void onWrite(PageRange[] pages, ParcelFileDescriptor dest, CancellationSignal cancel, WriteResultCallback done) {
                        try (InputStream in = new FileInputStream(path); OutputStream o = new FileOutputStream(dest.getFileDescriptor())) {
                            copy(in, o);
                            done.onWriteFinished(new PageRange[] {PageRange.ALL_PAGES});
                        } catch (Exception e) {
                            done.onWriteFailed(e.toString());
                        }
                    }
                }, null);
            }
        });
    }

    /** Installs the APK at path (an update of Glyphbind): Android asks the user to confirm. */
    public static boolean install(String path) {
        MainActivity a = current;
        if (a == null) return false;
        try {
            PackageInstaller pi = a.getPackageManager().getPackageInstaller();
            PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
            params.setAppPackageName(a.getPackageName());
            int id = pi.createSession(params);
            try (PackageInstaller.Session s = pi.openSession(id)) {
                File f = new File(path);
                try (InputStream in = new FileInputStream(f); OutputStream o = s.openWrite("update.apk", 0, f.length())) {
                    copy(in, o);
                    s.fsync(o);
                }
                // The result comes back to onNewIntent (the activity is singleTask).
                Intent back = new Intent(a, MainActivity.class).setAction("in.kishantiwari.glyphbind.INSTALLED");
                PendingIntent pending = PendingIntent.getActivity(a, id, back, PendingIntent.FLAG_UPDATE_CURRENT | 0x02000000 /* FLAG_MUTABLE */);
                s.commit(pending.getIntentSender());
            }
            return true;
        } catch (Exception e) {
            return false;
        }
    }

    // Android asks the user to confirm the installation (and, the first time, to allow
    // installing apps from Glyphbind) through the activity in EXTRA_INTENT.
    private void installResult(Intent i) {
        if (i.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE) == PackageInstaller.STATUS_PENDING_USER_ACTION) {
            Intent confirm = i.getParcelableExtra(Intent.EXTRA_INTENT);
            if (confirm != null) startActivity(confirm.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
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
