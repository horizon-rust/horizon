package dev.horizon.android;

import android.app.NativeActivity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.graphics.Color;
import android.net.Uri;
import android.os.Bundle;
import android.os.Process;
import android.provider.OpenableColumns;
import android.system.ErrnoException;
import android.system.Os;
import android.view.Display;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.Window;
import android.view.WindowManager;
import android.widget.FrameLayout;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import java.util.ArrayList;
import java.util.List;

/**
 * The launcher's window: libhorizon_app.so, which is the desktop's launcher (launcher/src), draws
 * it and does everything in it. This is only what Android gives to Java alone: the keyboard, other
 * apps and their files, and starting the game.
 */
public final class LauncherActivity extends NativeActivity {
    private static final int PICK = 1;
    /** What setup and the compiler need of the memory for each job at a time. */
    private static final long JOB_MEGABYTES = 1600;
    private static final int STACK_BYTES = 16 << 20;
    /** The frame around the launcher's page, which the system's bars go on. */
    private static final int FRAME = 0xff16131f;

    private Typing typing;
    private SurfaceView surface;
    private boolean ready;
    private long picking;
    private final List<String> early = new ArrayList<>();

    @Override
    protected void onCreate(Bundle state) {
        try {
            environment();
        } catch (ErrnoException e) {
            throw new IllegalStateException(e);
        }
        Window window = getWindow();
        window.getAttributes().preferredRefreshRate = fastest();
        super.onCreate(state);
        // Its surface is the space between the system's bars and above the keyboard, not the whole
        // window's: a view keeps to that by itself.
        window.takeSurface(null);
        window.setFormat(android.graphics.PixelFormat.OPAQUE);
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        window.setStatusBarColor(Color.TRANSPARENT);
        window.setNavigationBarColor(FRAME);
        FrameLayout root = new FrameLayout(this);
        root.setFitsSystemWindows(true);
        root.setBackgroundColor(FRAME);
        surface = new SurfaceView(this);
        surface.getHolder().addCallback(this);
        root.addView(surface);
        typing = new Typing(this, new Typing.Into() {
            @Override
            public void typed(int back, String text) {
                LauncherActivity.typed(back, text);
            }

            @Override
            public void enter() {
                LauncherActivity.enter();
            }
        });
        root.addView(typing, new FrameLayout.LayoutParams(1, 1));
        setContentView(root);
        surface.addOnLayoutChangeListener((v, l, t, r, b, ol, ot, or, ob) -> place());
        if (state == null) {
            shared(getIntent());
        }
    }

    private void environment() throws ErrnoException {
        File files = getFilesDir();
        android.app.ActivityManager.MemoryInfo memory =
                new android.app.ActivityManager.MemoryInfo();
        getSystemService(android.app.ActivityManager.class).getMemoryInfo(memory);
        long jobs = Math.max(1, Math.min(Runtime.getRuntime().availableProcessors(),
                (memory.totalMem >> 20) / JOB_MEGABYTES));
        File home = new File(files, "launcher");
        String[][] all = {
            {"RUST_MIN_STACK", Integer.toString(STACK_BYTES)},
            {"HOME", files.getPath()},
            {"TMPDIR", getCacheDir().getPath()},
            {"HORIZON_LAUNCHER_HOME", home.getPath()},
            {"HORIZON_HOME", new File(files, "game").getPath()},
            // Android has no trash of its own.
            {"HORIZON_LAUNCHER_TRASH", new File(home, "trash").getPath()},
            // It updates with the app, whose game plays alone without an account.
            {"HORIZON_LAUNCHER_NO_SELF_UPDATE", "1"},
            {"HORIZON_LAUNCHER_DEVELOPER_OFFLINE", "1"},
            {"HORIZON_ANDROID_APK", getApplicationInfo().sourceDir},
            {"HORIZON_ANDROID_PROGRAMS", getApplicationInfo().nativeLibraryDir},
            {"HORIZON_ANDROID_SCREEN", screen()},
            {"CARGO_BUILD_JOBS", Long.toString(jobs)},
        };
        for (String[] each : all) {
            Os.setenv(each[0], each[1], true);
        }
    }

    /** The whole screen's size, which the game has: {@code 1220x2712}. */
    private String screen() {
        android.util.DisplayMetrics all = new android.util.DisplayMetrics();
        getWindowManager().getDefaultDisplay().getRealMetrics(all);
        return all.widthPixels + "x" + all.heightPixels;
    }

    // launcher/android's java.rs registers these, then calls ready.

    private static native void typed(int back, String text);

    private static native void enter();

    private static native void placed(int x, int y);

    private static native void picked(long id, String[] files);

    private static native void opened(String file);

    @SuppressWarnings("unused")
    void ready() {
        runOnUiThread(() -> {
            ready = true;
            place();
            early.forEach(LauncherActivity::opened);
            early.clear();
        });
    }

    /** Tells where the surface is in the window, whose touches the launcher gets. */
    private void place() {
        if (ready) {
            int[] at = new int[2];
            surface.getLocationInWindow(at);
            placed(at[0], at[1]);
        }
    }

    // What the launcher asks for, from its own thread.

    @SuppressWarnings("unused")
    void keyboard(boolean shown) {
        runOnUiThread(() -> typing.show(shown));
    }

    @SuppressWarnings("unused")
    void copy(String text) {
        runOnUiThread(() -> getSystemService(ClipboardManager.class)
                .setPrimaryClip(ClipData.newPlainText("Horizon", text)));
    }

    @SuppressWarnings("unused")
    String pasted() {
        ClipData clip = getSystemService(ClipboardManager.class).getPrimaryClip();
        return clip == null || clip.getItemCount() == 0 ? null
                : clip.getItemAt(0).coerceToText(this).toString();
    }

    @SuppressWarnings("unused")
    void browse(String url) {
        open(new Intent(Intent.ACTION_VIEW, Uri.parse(url)));
    }

    /** Shows a file or a folder of the app in the phone's file manager ({@link FilesProvider}). */
    @SuppressWarnings("unused")
    void reveal(String path) {
        Intent intent = FilesProvider.show(this, new File(path));
        if (intent != null) {
            open(intent);
        }
    }

    private void open(Intent intent) {
        runOnUiThread(() -> {
            try {
                startActivity(intent);
            } catch (android.content.ActivityNotFoundException e) {
                Uri uri = intent.getData();
                copy(uri == null ? "" : uri.toString());
            }
        });
    }

    /** Starts the game on {@code folder}, with the library in {@code built} unless it is empty. */
    @SuppressWarnings("unused")
    void play(String folder, String built) {
        Intent game = new Intent(this, GameActivity.class).putExtra(GameActivity.FILES, folder);
        if (!built.isEmpty()) {
            game.putExtra(GameActivity.BUILT, built);
        }
        runOnUiThread(() -> startActivity(game));
    }

    /** Says in a notification what is worked on; an empty title when it is done. */
    @SuppressWarnings("unused")
    void working(String title, int thousandths) {
        runOnUiThread(() -> Working.say(this, title, thousandths));
    }

    @SuppressWarnings("unused")
    boolean gyroscope() {
        return Gyro.has(this);
    }

    /** What Android recorded of the game's last end, when it crashed (launcher/src/tombstone.rs). */
    @SuppressWarnings("unused")
    byte[] crash() throws IOException {
        if (android.os.Build.VERSION.SDK_INT < android.os.Build.VERSION_CODES.S) {
            return null;
        }
        for (android.app.ApplicationExitInfo exit
                : getSystemService(android.app.ActivityManager.class)
                        .getHistoricalProcessExitReasons(null, 0, 0)) {
            if (exit.getProcessName().endsWith(":game")) {
                try (InputStream trace = exit.getTraceInputStream()) {
                    java.io.ByteArrayOutputStream all = new java.io.ByteArrayOutputStream();
                    byte[] buffer = new byte[1 << 16];
                    for (int n; trace != null && (n = trace.read(buffer)) > 0; ) {
                        all.write(buffer, 0, n);
                    }
                    return all.toByteArray();
                }
            }
        }
        return null;
    }

    // Other apps' files. The launcher gets copies, as it reads files and not documents.

    @SuppressWarnings("unused")
    void pick(long id, boolean folder, boolean several) {
        // Folders of other apps can't be read as files.
        if (folder) {
            picked(id, new String[0]);
            return;
        }
        runOnUiThread(() -> {
            picking = id;
            startActivityForResult(new Intent(Intent.ACTION_OPEN_DOCUMENT)
                    .addCategory(Intent.CATEGORY_OPENABLE).setType("*/*")
                    .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, several), PICK);
        });
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        List<Uri> chosen = new ArrayList<>();
        if (result == RESULT_OK && data != null) {
            ClipData several = data.getClipData();
            for (int i = 0; several != null && i < several.getItemCount(); i++) {
                chosen.add(several.getItemAt(i).getUri());
            }
            if (several == null && data.getData() != null) {
                chosen.add(data.getData());
            }
        }
        long id = picking;
        copies(chosen, files -> picked(id, files.toArray(new String[0])));
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        shared(intent);
    }

    /** Another app opened or sent a file with this one. */
    private void shared(Intent intent) {
        Uri uri = Intent.ACTION_VIEW.equals(intent.getAction()) ? intent.getData()
                : Intent.ACTION_SEND.equals(intent.getAction())
                        ? intent.getParcelableExtra(Intent.EXTRA_STREAM) : null;
        if (uri != null) {
            copies(java.util.Collections.singletonList(uri), files -> {
                if (ready) {
                    files.forEach(LauncherActivity::opened);
                } else {
                    early.addAll(files);
                }
            });
        }
    }

    private void copies(List<Uri> from, java.util.function.Consumer<List<String>> then) {
        new Thread(() -> {
            List<String> files = new ArrayList<>();
            for (Uri uri : from) {
                File copy = new File(getCacheDir(), "picked/" + name(uri));
                copy.getParentFile().mkdirs();
                try (InputStream in = getContentResolver().openInputStream(uri)) {
                    Files.copy(in, copy.toPath(), StandardCopyOption.REPLACE_EXISTING);
                    files.add(copy.getPath());
                } catch (IOException | RuntimeException e) {
                    android.util.Log.w("horizon", "a picked file can't be read", e);
                }
            }
            runOnUiThread(() -> then.accept(files));
        }, "documents").start();
    }

    /** The picked file's own name, without any folder in it. */
    private String name(Uri uri) {
        try (Cursor c = getContentResolver().query(uri,
                new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst() && c.getString(0) != null) {
                return new File(c.getString(0)).getName();
            }
        } catch (RuntimeException e) {
            // Its provider doesn't say.
        }
        return "file";
    }

    // The screen.

    /** The screen's fastest rate at the size it has now: phones keep an app at 60 Hz unasked. */
    private float fastest() {
        return fastest(getWindowManager().getDefaultDisplay());
    }

    static float fastest(Display display) {
        Display.Mode now = display.getMode();
        float rate = now.getRefreshRate();
        for (Display.Mode mode : display.getSupportedModes()) {
            if (mode.getPhysicalWidth() == now.getPhysicalWidth()
                    && mode.getPhysicalHeight() == now.getPhysicalHeight()) {
                rate = Math.max(rate, mode.getRefreshRate());
            }
        }
        return rate;
    }

    @Override
    public void surfaceCreated(SurfaceHolder holder) {
        if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.R) {
            holder.getSurface().setFrameRate(fastest(), Surface.FRAME_RATE_COMPATIBILITY_DEFAULT);
        }
        super.surfaceCreated(holder);
    }

    /** The launcher gets Back as Escape from the native input queue. */
    @Override
    public void onBackPressed() {}

    /** Ends the process: the launcher's one start in it is over. */
    @Override
    protected void onDestroy() {
        if (isFinishing()) {
            Working.say(this, "", 0);
        }
        Process.killProcess(Process.myPid());
        super.onDestroy();
    }
}
