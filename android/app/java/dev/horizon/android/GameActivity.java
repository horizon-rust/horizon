package dev.horizon.android;

import android.app.NativeActivity;
import android.os.Bundle;
import android.os.Process;
import android.os.VibrationEffect;
import android.os.Vibrator;
import android.system.ErrnoException;
import android.system.Os;
import android.view.Display;
import android.view.InputDevice;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;

/** The game: loads libhorizon_android.so, whose android_main plays it (horizon-android). */
public final class GameActivity extends NativeActivity {
    /** The folder with the instance's resources, game and home ({@link MainActivity#play}). */
    static final String FILES = "dev.horizon.android.FILES";

    /** The folder of a game built with native mods ({@link Build}); without it, the APK's plays. */
    static final String BUILT = "dev.horizon.android.BUILT";
    private static final String BUILT_LIBRARY = "horizon-client";

    private ClassLoader builtLoader;
    private Typing typing;
    private Gyro gyro;
    private boolean front;

    /**
     * The game's thread is a Rust thread, 2 MiB by default. Mods run on it, and need what
     * horizon-guest-stack asks for: 136 MiB, of which only what is used takes memory.
     */
    private static final int STACK_BYTES = 144 << 20;

    @Override
    protected void onCreate(Bundle state) {
        File files = getFilesDir();
        String instance = getIntent().getStringExtra(FILES);
        try {
            // Before super.onCreate, which starts the game's thread.
            Os.setenv("RUST_MIN_STACK", Integer.toString(STACK_BYTES), true);
            Os.setenv("HORIZON_ANDROID_FILES",
                    instance != null ? instance : files.getPath(), true);
            // The app's touch controls are every instance's.
            File touch = Touch.file(this);
            new File(instance != null ? instance : files.getPath(), "game").mkdirs();
            if (touch.isFile()) {
                Files.copy(touch.toPath(), new File(instance != null ? instance : files.getPath(),
                        "game/" + Touch.FILE).toPath(), StandardCopyOption.REPLACE_EXISTING);
            }
            String built = getIntent().getStringExtra(BUILT);
            File program = program(files);
            if (built != null) {
                File own = new File(built, program.getName());
                for (File file : program.getParentFile().listFiles()) {
                    Files.copy(file.toPath(), new File(built, file.getName()).toPath(),
                            StandardCopyOption.REPLACE_EXISTING);
                }
                program = own;
                builtLoader = new BuiltLoader(built);
            }
            Os.setenv("HORIZON_ANDROID_PROGRAM", program.getPath(), true);
            Os.setenv("HORIZON_ANDROID_COMPILER",
                    getApplicationInfo().nativeLibraryDir + "/libhorizon_setup.so", true);
            Os.setenv("HOME", files.getPath(), true);
            Os.setenv("TMPDIR", getCacheDir().getPath(), true);
        } catch (ErrnoException | IOException e) {
            throw new IllegalStateException(e);
        }
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.P) {
            getWindow().getAttributes().layoutInDisplayCutoutMode =
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
        }
        getWindow().getAttributes().preferredRefreshRate = fastest();
        super.onCreate(state);
        typing = new Typing(this, new Typing.Into() {
            @Override
            public void typed(int back, String text) {
                GameActivity.typed(back, text);
            }

            @Override
            public void enter() {
                GameActivity.enter();
            }
        });
        addContentView(typing, new ViewGroup.LayoutParams(1, 1));
    }

    // horizon-android's keyboard.rs: it registers these two before the game asks for a keyboard,
    // and calls the third from the game's thread.
    private static native void typed(int back, String text);

    private static native void enter();

    @SuppressWarnings("unused")
    void keyboard(boolean shown) {
        runOnUiThread(() -> typing.show(shown));
    }

    // horizon-android's gyro.rs registers the first, then calls the second.
    private static native void turned(float yaw, float pitch);

    @SuppressWarnings("unused")
    void gyro() {
        runOnUiThread(() -> {
            Touch touch = new Touch(this);
            if (touch.on(Touch.GYRO, false)) {
                gyro = new Gyro(this, touch.number(Touch.GYRO_SPEED), GameActivity::turned);
                if (front) {
                    gyro.start();
                }
            }
        });
    }

    @Override
    protected void onResume() {
        super.onResume();
        front = true;
        if (gyro != null) {
            gyro.start();
        }
    }

    @Override
    protected void onPause() {
        front = false;
        if (gyro != null) {
            gyro.stop();
        }
        super.onPause();
    }

    /** The screen's fastest rate at the size it has now: phones keep a game at 60 Hz unasked. */
    private float fastest() {
        Display.Mode now = getWindowManager().getDefaultDisplay().getMode();
        float rate = now.getRefreshRate();
        for (Display.Mode mode : getWindowManager().getDefaultDisplay().getSupportedModes()) {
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

    /**
     * What the player feels: on the controller {@code device}, or without one on the phone. The
     * game's thread calls it (horizon-android, controllers.rs); {@code level} is 1 to 255.
     */
    @SuppressWarnings("unused")
    void vibrate(int millis, int level, int device) {
        InputDevice pad = device >= 0 ? InputDevice.getDevice(device) : null;
        Vibrator motor = pad != null ? pad.getVibrator() : getSystemService(Vibrator.class);
        if (motor != null && motor.hasVibrator()) {
            motor.vibrate(VibrationEffect.createOneShot(millis, level));
        }
    }

    /** NativeActivity asks its class loader where its library is, and lets it load from there. */
    @Override
    public ClassLoader getClassLoader() {
        return builtLoader != null ? builtLoader : super.getClassLoader();
    }

    private final class BuiltLoader extends dalvik.system.PathClassLoader {
        private final String folder;

        BuiltLoader(String folder) {
            super("", folder + ":" + getApplicationInfo().nativeLibraryDir,
                    GameActivity.super.getClassLoader());
            this.folder = folder;
        }

        @Override
        public String findLibrary(String name) {
            return name.equals("horizon_android") ? folder + "/" + BUILT_LIBRARY
                    : super.findLibrary(name);
        }
    }

    /**
     * What stands for the game's executable, whose folder has the files that come with the game:
     * written anew after each update of the app.
     */
    private File program(File files) throws IOException {
        File program = new File(files, "program/horizon");
        String build = getApplicationInfo().sourceDir + " "
                + new File(getApplicationInfo().sourceDir).lastModified();
        if (program.isFile() && build.equals(new String(
                Files.readAllBytes(program.toPath()), StandardCharsets.UTF_8))) {
            return program;
        }
        program.getParentFile().mkdirs();
        try (InputStream in = getAssets().open("horizon-wasm-std.wasm")) {
            Files.copy(in, new File(files, "program/horizon-wasm-std.wasm").toPath(),
                    StandardCopyOption.REPLACE_EXISTING);
        }
        Files.write(program.toPath(), build.getBytes(StandardCharsets.UTF_8));
        return program;
    }

    @Override
    public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (focused) {
            getWindow().getDecorView().setSystemUiVisibility(
                    View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                            | View.SYSTEM_UI_FLAG_FULLSCREEN
                            | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                            | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                            | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                            | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        }
    }

    /** The game gets Back as Escape from the native input queue; it never closes the activity. */
    @Override
    public void onBackPressed() {}

    /**
     * Ends the process: the game returned, or the player swiped the app away, when the world was
     * saved as the game left the screen. super.onDestroy would wait for a game that isn't ending.
     */
    @Override
    protected void onDestroy() {
        Process.killProcess(Process.myPid());
        super.onDestroy();
    }
}
