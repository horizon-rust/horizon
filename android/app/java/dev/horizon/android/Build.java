package dev.horizon.android;

import android.content.Context;
import android.view.WindowManager;
import android.widget.TextView;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import org.json.JSONArray;
import org.json.JSONObject;

/**
 * Native mods: Rust code that the launcher compiles on the phone, as on a desktop, against the mod
 * kit in the APK (horizon-android-launcher's kit.rs). The result is a folder with the game and its
 * mods as libraries, which {@link GameActivity} starts instead of the APK's own game.
 */
final class Build {
    /** Where an instance keeps them, beside the list of its mods. */
    private static final String FOLDER = "horizon-native-mods";
    private static final String CONTENT = "horizon-mods";
    private static final String LIST = "horizon-mods.txt";
    private static final String LEFT_OUT = "native-mods-left-out";
    private static final String TRUSTED = "native-mods-trusted";
    /** The compiler, the mod kit and one build. */
    private static final long NEEDED_BYTES = 3500L << 20;

    private final MainActivity app;
    private Sheet sheet;
    private TextView said;

    Build(MainActivity app) {
        this.app = app;
    }

    /** Whether this APK can build them, and this phone: an older Android ends the compiler. */
    static boolean possible(Context context) {
        if (android.os.Build.VERSION.SDK_INT < android.os.Build.VERSION_CODES.S) {
            return false;
        }
        try (InputStream in = context.getAssets().open("mod-kit.txt")) {
            return in.read() >= 0;
        } catch (IOException e) {
            return false;
        }
    }

    /** Whether the instance at {@code home} has one turned on. */
    static boolean needed(File home) {
        File[] mods = new File(home, FOLDER).listFiles();
        if (mods == null || mods.length == 0) {
            return false;
        }
        Set<String> on = new HashSet<>();
        try {
            on.addAll(Files.readAllLines(new File(home, LIST).toPath()));
        } catch (IOException e) {
            return false;
        }
        for (File mod : mods) {
            String id = mod.getName();
            id = id.endsWith(".hmod") ? id.substring(0, id.length() - 5) : id;
            if (on.contains("mod." + id + ":true")) {
                return true;
            }
        }
        return false;
    }

    /**
     * Puts a mod's file into the instance at {@code home} and turns it on, as a player on a desktop
     * does by hand. The launcher and the game check the package before they use it.
     */
    static void add(File file, File home) throws IOException {
        String manifest = manifest(file);
        String id = field(manifest, "id", "[a-z0-9_-]+");
        if (id == null) {
            throw new IOException(file.getName() + ": no id");
        }
        boolean isNative = java.util.regex.Pattern.compile("(?m)^\\[native").matcher(manifest)
                .find();
        File folder = new File(home, isNative ? FOLDER : CONTENT);
        folder.mkdirs();
        Files.copy(file.toPath(), new File(folder, id + ".hmod").toPath(),
                java.nio.file.StandardCopyOption.REPLACE_EXISTING);
        turn(home, id, true);
    }

    /** Turns a mod on or off, or with null takes it off the instance's list. */
    static void turn(File home, String id, Boolean on) throws IOException {
        java.nio.file.Path list = new File(home, LIST).toPath();
        List<String> lines = Files.isRegularFile(list)
                ? new ArrayList<>(Files.readAllLines(list)) : new ArrayList<>();
        lines.removeIf(line -> line.startsWith("mod." + id + ":"));
        if (on != null) {
            lines.add("mod." + id + ":" + on);
        }
        Files.write(list, lines);
    }

    /** Takes a mod's file out that the launcher keeps no record of, or only of its GitHub page. */
    static void remove(File file, File home) throws IOException {
        String id = id(file);
        Files.deleteIfExists(file.toPath());
        Files.deleteIfExists(new File(file.getParentFile(), id + ".origin.json").toPath());
        turn(home, id, null);
    }

    /** The mods in the instance's folders that aren't in {@code known}, the launcher's list. */
    static List<File> others(File home, JSONArray known) {
        Set<String> files = new HashSet<>();
        for (int i = 0; i < known.length(); i++) {
            files.add(new File(known.optJSONObject(i).optString("file")).getName());
        }
        List<File> all = new ArrayList<>();
        for (String folder : new String[] {FOLDER, CONTENT}) {
            File[] mods = new File(home, folder).listFiles();
            for (File mod : mods == null ? new File[0] : mods) {
                if (mod.getName().endsWith(".hmod") && !files.contains(mod.getName())) {
                    all.add(mod);
                }
            }
        }
        return all;
    }

    static String id(File mod) {
        return mod.getName().substring(0, mod.getName().length() - ".hmod".length());
    }

    /** A line of a mod's manifest, or null. */
    static String field(String manifest, String name, String value) {
        java.util.regex.Matcher found = java.util.regex.Pattern.compile(
                "(?m)^" + name + "\\s*=\\s*\"(" + value + ")\"").matcher(manifest);
        return found.find() ? found.group(1) : null;
    }

    static String manifest(File file) throws IOException {
        try (java.util.zip.ZipFile zip = new java.util.zip.ZipFile(file)) {
            java.util.zip.ZipEntry entry = zip.getEntry("horizon-mod.toml");
            if (entry == null) {
                throw new IOException(file.getName() + ": no horizon-mod.toml");
            }
            java.io.ByteArrayOutputStream text = new java.io.ByteArrayOutputStream();
            try (InputStream in = zip.getInputStream(entry)) {
                byte[] part = new byte[8192];
                for (int n; (n = in.read(part)) > 0 && text.size() < 1 << 20; ) {
                    text.write(part, 0, n);
                }
            }
            return text.toString("UTF-8");
        }
    }

    /** Asks once: native mods are not kept apart from the app's files, as the others are. */
    void trusted(Runnable then) {
        android.content.SharedPreferences asked =
                app.getSharedPreferences("app", Context.MODE_PRIVATE);
        if (asked.getBoolean(TRUSTED, false)) {
            then.run();
            return;
        }
        Sheet ask = new Sheet(app.ui, app.getString(R.string.native_trust),
                app.getString(R.string.native_trust_note));
        ask.buttons(app.ui.solid(0, app.getString(R.string.native_allow), () -> {
            asked.edit().putBoolean(TRUSTED, true).apply();
            ask.close();
            then.run();
        }));
        ask.show();
    }

    /** Builds what changed, then starts the game with it. */
    void play() {
        long free = app.getFilesDir().getUsableSpace();
        if (free < NEEDED_BYTES && !new File(Launcher.home(app), "rust").isDirectory()) {
            app.say(app.getString(R.string.native_space,
                    android.text.format.Formatter.formatShortFileSize(app, free)));
            return;
        }
        String id = app.id();
        said = app.ui.text(app.getString(R.string.working), 14, 100);
        sheet = new Sheet(app.ui, app.getString(R.string.building_mods),
                app.getString(R.string.building_mods_note));
        sheet.add(said).lock();
        sheet.buttons(app.ui.quiet(0, app.getString(R.string.stop), app.launcher::stop));
        sheet.show();
        app.getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        Working.on(app, R.string.building_mods, app.getString(R.string.working), -1);
        app.launcher.change((json, error) -> {
            if (error != null) {
                done(error);
            } else {
                start(id);
            }
        }, line -> {
            if (!line.startsWith("WARNING:") && !line.startsWith("error:")) {
                said.setText(line);
                Working.on(app, R.string.building_mods, line, -1);
            }
        }, "native-build", "--instance", id, "--trust-native-code");
    }

    private void start(String id) {
        app.launcher.read((json, error) -> {
            JSONArray all = Page.array(json);
            for (int i = 0; i < all.length(); i++) {
                JSONObject each = all.optJSONObject(i);
                if (each.optString("id").equals(id)) {
                    File built = new File(Launcher.home(app),
                            "versions/" + each.optString("version"));
                    boolean whole = new File(built, "native-mods.json").isFile();
                    done(whole ? null : app.getString(R.string.build_lost));
                    if (whole) {
                        // Android starts nothing for an app that the player has left.
                        app.once(() -> leftOut(built, () -> app.start(built)));
                    }
                    return;
                }
            }
            done(error);
        }, "instance", "list");
    }

    /** Says once for each build which mods it is without, and why; then goes on. */
    private void leftOut(File built, Runnable then) {
        StringBuilder list = new StringBuilder();
        try {
            JSONArray out = new org.json.JSONObject(new String(
                    Files.readAllBytes(new File(built, "native-mods.json").toPath()),
                    java.nio.charset.StandardCharsets.UTF_8)).optJSONArray("left_out");
            for (int i = 0; out != null && i < out.length(); i++) {
                String id = out.optJSONObject(i).optString("id");
                String with = out.optJSONObject(i).optString("with");
                list.append(i == 0 ? "" : "\n\n").append(
                        out.optJSONObject(i).optString("why").equals("needs")
                                ? app.getString(R.string.left_out_needs, id, with)
                                : with.isEmpty() ? id : with.startsWith(id) ? with
                                        : id + ": " + with);
            }
        } catch (IOException | org.json.JSONException e) {
            // The game reads the same file, and says what is wrong with it.
        }
        android.content.SharedPreferences said =
                app.getSharedPreferences("app", Context.MODE_PRIVATE);
        if (list.length() == 0 || built.getName().equals(said.getString(LEFT_OUT, null))) {
            then.run();
            return;
        }
        Sheet tell = new Sheet(app.ui, app.getString(R.string.left_out), null);
        tell.add(app.ui.text(list, 13.5f, 85));
        tell.buttons(app.ui.solid(0, app.getString(R.string.play_without), () -> {
            said.edit().putString(LEFT_OUT, built.getName()).apply();
            tell.close();
            then.run();
        }), R.string.copy_log, () -> app.copy(list));
        tell.show();
    }

    private void done(String said) {
        // What Rust's cc crate says where there is no C compiler.
        String error = said != null && said.contains("failed to find tool")
                ? app.getString(R.string.native_c) : said;
        app.getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        sheet.close();
        Working.off(app);
        if (!MainActivity.shown) {
            Working.done(app, error == null ? R.string.mods_built : R.string.build_failed,
                    error == null ? app.getString(R.string.tap_to_play) : error);
        }
        if (error == null) {
            return;
        }
        Sheet why = new Sheet(app.ui, app.getString(R.string.build_failed), null);
        why.add(app.ui.text(error, 13.5f, 85));
        why.buttons(app.ui.solid(0, app.getString(R.string.play_without), () -> {
            why.close();
            app.start(null);
        }), R.string.copy_log, () -> app.copy(error));
        why.show();
    }
}
