package dev.horizon.android;

import android.app.ActivityManager;
import android.content.Context;
import android.os.Handler;
import android.os.Looper;
import java.io.BufferedReader;
import java.io.File;
import java.io.IOException;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.Map;

/**
 * Runs the setup program (horizon-android-setup), which downloads Minecraft and prepares it, and
 * keeps what it said last. It belongs to the process, so it goes on when the screen is rebuilt.
 */
final class Setup {
    enum State { CHECKING, NEEDED, WORKING, READY, FAILED }

    private static final int LOG_LINES = 400;
    /** Below this much memory the preparation runs one Java at a time, not three. */
    private static final long ROOMY_BYTES = 10L << 30;
    private static Setup shared;

    State state = State.CHECKING;
    /** The step's name: minecraft, java, prepare or clean. */
    String step = "";
    String detail = "";
    String error = "";
    int thousandths;
    final ArrayDeque<String> log = new ArrayDeque<>();
    /** Called on the UI thread after each change. */
    Runnable changed = () -> { };

    private final Context context;
    private final Handler ui = new Handler(Looper.getMainLooper());

    private Setup(Context context) {
        this.context = context;
        run(true);
    }

    static Setup of(Context context) {
        if (shared == null) {
            shared = new Setup(context.getApplicationContext());
        }
        return shared;
    }

    void start() {
        state = State.WORKING;
        step = "";
        detail = "";
        thousandths = 0;
        changed.run();
        run(false);
    }

    private void run(boolean check) {
        String libraries = context.getApplicationInfo().nativeLibraryDir;
        File files = context.getFilesDir();
        List<String> command = new ArrayList<>(Arrays.asList(
                libraries + "/libhorizon_setup.so",
                "--files", files.getPath(),
                "--apk", context.getApplicationInfo().sourceDir));
        if (check) {
            command.add("--check");
        }
        ProcessBuilder builder =
                new ProcessBuilder(command).directory(files).redirectErrorStream(true);
        Map<String, String> env = builder.environment();
        env.put("HOME", files.getPath());
        env.put("TMPDIR", context.getCacheDir().getPath());
        // The Java runtime leaves the C++ library to the app; setup adds the runtime's own.
        env.put("LD_LIBRARY_PATH", libraries);
        env.remove("JAVA_HOME");
        ActivityManager.MemoryInfo memory = new ActivityManager.MemoryInfo();
        context.getSystemService(ActivityManager.class).getMemoryInfo(memory);
        if (memory.totalMem < ROOMY_BYTES) {
            env.put("HORIZON_PREPARE_JOBS", "1");
        }
        new Thread(() -> {
            String failed = null;
            int code = -1;
            try {
                Process process = builder.start();
                BufferedReader lines = new BufferedReader(
                        new InputStreamReader(process.getInputStream(), StandardCharsets.UTF_8));
                for (String line; (line = lines.readLine()) != null; ) {
                    String said = line;
                    if (line.startsWith("error ")) {
                        failed = line.substring(6);
                    }
                    ui.post(() -> line(said));
                }
                code = process.waitFor();
            } catch (IOException | InterruptedException e) {
                failed = e.toString();
            }
            int ended = code;
            String why = failed;
            ui.post(() -> ended(check, ended, why));
        }, "setup").start();
    }

    private void ended(boolean check, int code, String why) {
        if (code == 0) {
            state = State.READY;
        } else if (check) {
            state = State.NEEDED;
        } else {
            state = State.FAILED;
            error = why != null ? why : context.getString(R.string.stopped, code);
        }
        if (!check) {
            Working.off(context);
            if (!MainActivity.shown) {
                Working.done(context, code == 0 ? R.string.setup_ready : R.string.setup_stopped,
                        code == 0 ? context.getString(R.string.tap_to_play) : error);
            }
        }
        changed.run();
    }

    private void line(String line) {
        int space = line.indexOf(' ');
        String kind = space < 0 ? line : line.substring(0, space);
        String text = space < 0 ? "" : line.substring(space + 1);
        if (kind.equals("progress")) {
            thousandths = Integer.parseInt(text);
        } else {
            if (kind.equals("step")) {
                step = text;
                detail = "";
            } else if (kind.equals("log")) {
                detail = text;
            }
            log.add(line);
            if (log.size() > LOG_LINES) {
                log.remove();
            }
        }
        if (state == State.WORKING) {
            Working.on(context, R.string.getting_ready, context.getString(stepName()),
                    thousandths);
        }
        changed.run();
    }

    int stepName() {
        switch (step) {
            case "minecraft":
                return R.string.step_minecraft;
            case "java":
                return R.string.step_java;
            case "prepare":
                return R.string.step_prepare;
            case "clean":
                return R.string.step_clean;
            default:
                return R.string.starting;
        }
    }
}
