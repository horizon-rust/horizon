package dev.horizon.android;

import android.content.Context;
import android.os.Handler;
import android.os.Looper;
import java.io.BufferedReader;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.function.Consumer;
import org.json.JSONException;
import org.json.JSONTokener;

/**
 * Runs the launcher's own commands (horizon-android-launcher, docs/launcher-commands.md) and hands
 * back the JSON they print. Answers arrive on the UI thread.
 */
final class Launcher {
    interface Answer {
        /** {@code json} is a JSONObject, JSONArray or null; {@code error} is null on success. */
        void got(Object json, String error);
    }

    private static final long MEMORY_PER_JOB = 1600L << 20;

    private final Context context;
    private final Handler ui = new Handler(Looper.getMainLooper());
    /** Reading may overlap; commands that change files wait for each other. */
    private final ExecutorService reads = Executors.newFixedThreadPool(3);
    private final ExecutorService writes = Executors.newSingleThreadExecutor();

    /** The command that changes files, while one runs. */
    private volatile Process changing;

    Launcher(Context context) {
        this.context = context.getApplicationContext();
    }

    static File home(Context context) {
        return new File(context.getFilesDir(), "launcher");
    }

    void read(Answer answer, String... args) {
        read(answer, line -> { }, args);
    }

    void read(Answer answer, Consumer<String> progress, String... args) {
        reads.execute(() -> run(answer, line -> ui.post(() -> progress.accept(line)), false, args));
    }

    /** {@code progress} gets each line the command says while it works. */
    void change(Answer answer, Consumer<String> progress, String... args) {
        writes.execute(() -> {
            run(answer, line -> ui.post(() -> progress.accept(line)), true, args);
            changing = null;
        });
    }

    /** Ends the command that changes files; its answer is an error. */
    void stop() {
        Process process = changing;
        if (process != null) {
            process.destroy();
        }
    }

    private void run(Answer answer, Consumer<String> progress, boolean changes, String... args) {
        List<String> command = new ArrayList<>(Arrays.asList(
                context.getApplicationInfo().nativeLibraryDir + "/libhorizon_launcher.so",
                "--json"));
        command.addAll(Arrays.asList(args));
        File files = context.getFilesDir();
        ProcessBuilder builder = new ProcessBuilder(command).directory(files);
        Map<String, String> env = builder.environment();
        env.put("HOME", files.getPath());
        env.put("TMPDIR", context.getCacheDir().getPath());
        env.put("HORIZON_LAUNCHER_HOME", home(context).getPath());
        // The worlds and options the first versions of this app made stay where they are.
        env.put("HORIZON_HOME", new File(files, "game").getPath());
        env.put("HORIZON_LAUNCHER_NO_SELF_UPDATE", "1");
        env.put("CARGO_BUILD_JOBS", Integer.toString(jobs()));
        env.put("HORIZON_ANDROID_APK", context.getApplicationInfo().sourceDir);
        Object json = null;
        String error = null;
        try {
            Process process = builder.start();
            if (changes) {
                changing = process;
            }
            process.getOutputStream().close();
            StringBuilder said = new StringBuilder();
            Thread errors = new Thread(() -> lines(process.getErrorStream(), line -> {
                said.append(line).append('\n');
                progress.accept(line);
            }), "launcher-stderr");
            errors.start();
            StringBuilder out = new StringBuilder();
            lines(process.getInputStream(), line -> out.append(line).append('\n'));
            int code = process.waitFor();
            errors.join();
            if (code != 0) {
                error = reason(said.toString(), code);
            } else if (out.length() > 0) {
                json = new JSONTokener(out.toString()).nextValue();
            }
        } catch (IOException | InterruptedException | JSONException e) {
            error = e.toString();
        }
        Object got = json;
        String why = error;
        ui.post(() -> answer.got(got, why));
    }

    /** How many compilers run at once: one takes up to 1.6 GB, and Android ends what takes all. */
    private int jobs() {
        android.app.ActivityManager.MemoryInfo memory =
                new android.app.ActivityManager.MemoryInfo();
        context.getSystemService(android.app.ActivityManager.class).getMemoryInfo(memory);
        return (int) Math.max(1, Math.min(Runtime.getRuntime().availableProcessors(),
                memory.totalMem / MEMORY_PER_JOB));
    }

    private static void lines(InputStream from, Consumer<String> each) {
        try (BufferedReader reader =
                new BufferedReader(new InputStreamReader(from, StandardCharsets.UTF_8))) {
            for (String line; (line = reader.readLine()) != null; ) {
                each.accept(line);
            }
        } catch (IOException e) {
            each.accept(e.toString());
        }
    }

    /** The command's {@code error: } message, or all it said. */
    private static String reason(String said, int code) {
        int at = said.lastIndexOf("error: ");
        String text = (at < 0 ? said : said.substring(at + 7)).trim();
        return text.isEmpty() ? "exit code " + code : text;
    }
}
