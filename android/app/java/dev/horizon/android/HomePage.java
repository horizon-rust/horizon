package dev.horizon.android;

import android.content.ClipData;
import android.content.Intent;
import android.net.Uri;
import android.text.format.DateUtils;
import android.text.format.Formatter;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.Arrays;
import java.util.Collections;
import java.util.Comparator;
import java.util.List;
import org.json.JSONArray;
import org.json.JSONObject;

/** The instances, Play, and what the chosen instance holds. */
final class HomePage extends Page {
    private static final int MODS = 0;
    private static final int WORLDS = 1;
    private static final int SERVERS = 2;
    private static final int RESOURCE_PACKS = 3;
    private static final int SHADERS = 4;
    private static final int SCREENSHOTS = 5;
    private static final int LOG = 6;
    private static final int LOG_LINES = 400;
    /** The desktop's instance colours (glass_instance.rs). */
    private static final int[] COLOURS = {
        0xff6b4bff, 0xff3b82f6, 0xff14b8a6, 0xff22c55e, 0xffeab308, 0xfff97316, 0xffef4444,
        0xff8b8a99,
    };

    private int tab = WORLDS;
    /** The open tab's rows; null while they are read. */
    private JSONArray rows;
    /** Which answer is awaited: one for a tab left meanwhile is dropped. */
    private int asked;

    HomePage(MainActivity app) {
        super(app);
    }

    @Override
    void opened() {
        int ask = ++asked;
        String[] command;
        switch (tab) {
            case MODS:
                command = new String[] {"mods", "list"};
                break;
            case WORLDS:
                command = new String[] {"worlds", "list"};
                break;
            case SERVERS:
                command = new String[] {"multiplayer", "list"};
                break;
            case RESOURCE_PACKS:
                command = new String[] {"packs", "list", "--kind", "resource"};
                break;
            case SHADERS:
                command = new String[] {"packs", "list", "--kind", "shader"};
                break;
            case SCREENSHOTS:
                command = new String[] {"screenshots", "list"};
                break;
            default:
                rebuild();
                return;
        }
        rebuild();
        app.launcher.read((json, error) -> {
            if (ask == asked) {
                rows = array(json);
                if (error != null) {
                    app.say(error);
                }
                rebuild();
            }
        }, about(command));
    }

    /** {@code command} about the open instance. */
    private String[] about(String... command) {
        String[] all = Arrays.copyOf(command, command.length + 2);
        all[command.length] = "--instance";
        all[command.length + 1] = app.id();
        return all;
    }

    @Override
    void build() {
        view.addView(strip());
        head();
        view.addView(tabs(new int[] {R.string.installed_mods, R.string.worlds, R.string.servers,
            R.string.resource_packs, R.string.shaders, R.string.screenshots, R.string.log}, tab,
                i -> {
                    tab = i;
                    rows = null;
                    opened();
                }));
        LinearLayout card = ui.card(8);
        view.addView(Ui.wide(card));
        if (tab == LOG) {
            log(card);
        } else if (rows == null) {
            card.addView(note(s(R.string.loading)));
        } else {
            list(card);
        }
    }

    // The instances.

    /** The desktop's sidebar, laid flat: + and every instance's icon. */
    private View strip() {
        LinearLayout strip = ui.row(8);
        FrameLayout add = ui.iconButton(R.drawable.glass_plus_sign, s(R.string.new_instance),
                this::create);
        ui.plate(add, Ui.LARGE);
        strip.addView(ui.size(add, 48, 48));
        for (int i = 0; i < app.instances.length(); i++) {
            JSONObject each = app.instances.optJSONObject(i);
            boolean on = each.optBoolean("selected");
            FrameLayout cell = new FrameLayout(app);
            cell.addView(icon(each, 36), new FrameLayout.LayoutParams(ui.dp(36), ui.dp(36),
                    Gravity.CENTER));
            cell.setContentDescription(each.optString("name"));
            cell.setSelected(on);
            ui.pressable(cell, on ? Ui.ACCENT & 0xffffff | 0x80000000 : Ui.white(8), Ui.LARGE, () -> app.select(each));
            strip.addView(ui.size(cell, 48, 48));
        }
        HorizontalScrollView scroll = new HorizontalScrollView(app);
        scroll.setHorizontalScrollBarEnabled(false);
        scroll.addView(strip);
        return Ui.wide(scroll);
    }

    /** Horizon's mark, or the instance's first letter on its colour, as the desktop has them. */
    private View icon(JSONObject each, int size) {
        String colour = colour(each);
        if (each.optString("id").equals("horizon") && colour == null) {
            ImageView v = new ImageView(app);
            v.setImageResource(R.drawable.mark);
            return v;
        }
        String name = each.optString("name", "?");
        android.widget.TextView v = ui.heading(
                name.substring(0, name.offsetByCodePoints(0, 1)).toUpperCase());
        v.setTextSize(size * 0.46f);
        v.setGravity(Gravity.CENTER);
        int hash = 0;
        for (byte b : each.optString("id").getBytes(StandardCharsets.UTF_8)) {
            hash = hash * 31 + (b & 255);
        }
        v.setBackground(ui.round(colour != null ? android.graphics.Color.parseColor(colour)
                : COLOURS[Integer.remainderUnsigned(hash, COLOURS.length)], size * 26 / 100));
        return v;
    }

    /** The colour the player chose for it, {@code #rrggbb}, or null. */
    private static String colour(JSONObject each) {
        String icon = text(each, "icon");
        java.util.regex.Matcher hex =
                java.util.regex.Pattern.compile("#[0-9a-fA-F]{6}").matcher(icon);
        return hex.find() ? hex.group() : null;
    }

    private void chooseColour() {
        Sheet sheet = new Sheet(ui, s(R.string.choose_icon), null);
        LinearLayout row = ui.row(8);
        for (int colour : COLOURS) {
            String hex = String.format("#%06x", colour & 0xffffff);
            View swatch = new View(app);
            swatch.setContentDescription(hex);
            ui.pressable(swatch, colour, Ui.CONTROL, () -> {
                sheet.close();
                make("instance", "icon", app.id(), hex);
            });
            row.addView(swatch, new LinearLayout.LayoutParams(0, ui.dp(44), 1));
        }
        sheet.add(Ui.wide(row)).show();
    }

    private void create() {
        new Sheet(ui, s(R.string.new_instance), s(R.string.new_instance_note))
                .action(R.drawable.glass_plus_sign, s(R.string.create_empty), false, () ->
                        named(name -> make("instance", "create", name)))
                .action(R.drawable.glass_copy_01, s(R.string.create_copy, name()), false, () ->
                        named(name -> make("instance", "create", name, "--copy", app.id())))
                .action(R.drawable.glass_package_01, s(R.string.import_file), false, () ->
                        app.pick(file -> make("instance", "import", file.getPath())))
                .show();
    }

    private void named(java.util.function.Consumer<String> done) {
        Sheet.ask(ui, R.string.name_instance, R.string.my_instance, "", R.string.create, done);
    }

    private void make(String... command) {
        app.say(s(R.string.working));
        app.launcher.change((json, error) -> {
            if (error != null) {
                app.say(error);
            }
            JSONObject made = object(json);
            if (made.has("id")) {
                app.select(made);
            } else {
                app.refresh();
            }
        }, line -> { }, command);
    }

    private String name() {
        return app.instance.optString("name", s(R.string.app_name));
    }

    // The head: the name, how long it was played, and Play.

    private void head() {
        LinearLayout title = ui.row(14);
        title.addView(ui.size(icon(app.instance.has("id") ? app.instance : first(), 52), 52, 52));
        title.addView(Ui.grow(Ui.oneLine(ui.title(name()))));
        view.addView(Ui.wide(title));
        view.addView(ui.text(played(), 14, 75));
        switch (app.setup.state) {
            case READY:
                LinearLayout row = ui.row(8);
                row.addView(ui.primary(R.drawable.glass_play, s(R.string.play), app::play));
                FrameLayout edit = ui.iconButton(R.drawable.glass_pencil_edit_02,
                        s(R.string.edit_instance), this::edit);
                ui.pressable(edit, Ui.white(10), Ui.LARGE, this::edit);
                row.addView(ui.size(edit, 52, 52));
                // As wide as the page: under the thumb, whichever hand holds the phone.
                row.getChildAt(0).setLayoutParams(new LinearLayout.LayoutParams(0, ui.dp(52), 1));
                view.addView(Ui.wide(row));
                break;
            case CHECKING:
                view.addView(ui.text(s(R.string.checking), 14, 60));
                break;
            case WORKING:
                working();
                break;
            default:
                needed();
        }
    }

    private static JSONObject first() {
        JSONObject horizon = new JSONObject();
        try {
            horizon.put("id", "horizon");
        } catch (org.json.JSONException e) {
            throw new IllegalStateException(e);
        }
        return horizon;
    }

    private String played() {
        long last = app.instance.optLong("last_played_ms");
        long minutes = app.instance.optLong("played_secs") / 60;
        String version = s(R.string.minecraft_version, s(R.string.game_version));
        if (last == 0) {
            return version;
        }
        CharSequence ago = DateUtils.getRelativeTimeSpanString(last);
        return version + " · " + (minutes == 0 ? ago : s(R.string.played, minutes, ago));
    }

    private void working() {
        Setup setup = app.setup;
        LinearLayout card = ui.card(12);
        LinearLayout line = ui.row(8);
        line.addView(Ui.grow(ui.strong(s(setup.stepName()), 15, 100)));
        line.addView(ui.strong(s(R.string.percent, setup.thousandths / 10), 15, 100));
        card.addView(Ui.wide(line));
        card.addView(ui.bar(setup.thousandths));
        card.addView(Ui.oneLine(ui.text(setup.detail, 12.5f, 55)));
        card.addView(ui.text(s(R.string.keep_open), 13, 65));
        view.addView(Ui.wide(card));
        app.getWindow().addFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
    }

    private void needed() {
        app.getWindow().clearFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        LinearLayout card = ui.card(14);
        boolean failed = app.setup.state == Setup.State.FAILED;
        if (failed) {
            card.addView(ui.heading(s(R.string.setup_stopped)));
            android.widget.TextView why = ui.text(app.setup.error, 13.5f, 100);
            why.setTextColor(Ui.DANGER);
            card.addView(why);
        } else {
            card.addView(ui.heading(s(R.string.getting_ready)));
            card.addView(ui.text(s(R.string.intro), 14, 75));
        }
        LinearLayout row = ui.row(8);
        row.addView(ui.primary(R.drawable.glass_download_04,
                s(failed ? R.string.retry : R.string.install), app.setup::start));
        if (failed) {
            row.addView(ui.quiet(R.drawable.glass_copy_01, s(R.string.copy_log), this::copyLog));
        }
        card.addView(row);
        view.addView(Ui.wide(card));
    }

    private void edit() {
        boolean own = !app.instance.optString("kind").equals("default");
        Sheet sheet = new Sheet(ui, name(), null)
                .action(R.drawable.glass_pencil_edit_02, s(R.string.rename), false, () ->
                        Sheet.ask(ui, R.string.name_instance, R.string.my_instance, name(),
                                R.string.save, to -> make("instance", "rename", app.id(), to)))
                .action(R.drawable.glass_color_picker, s(R.string.choose_icon), false,
                        this::chooseColour)
                .action(R.drawable.glass_copy_01, s(R.string.duplicate), false, () ->
                        named(to -> make("instance", "create", to, "--copy", app.id())))
                .action(R.drawable.glass_upload_04, s(R.string.export), false, this::export);
        if (own) {
            sheet.action(R.drawable.glass_delete_02, s(R.string.delete), true, () ->
                    Sheet.confirm(ui, s(R.string.delete_named, name()),
                            s(R.string.delete_instance_note), R.string.delete,
                            () -> make("instance", "delete", app.id())));
        }
        sheet.show();
    }

    private void export() {
        app.say(s(R.string.working));
        File out = new File(app.getCacheDir(), app.id() + ".mrpack");
        app.launcher.change((json, error) -> {
            if (error != null) {
                app.say(error);
            } else {
                app.save(out, "application/octet-stream");
            }
        }, line -> { }, "instance", "export", app.id(), "--out", out.getPath());
    }

    // The tabs.

    private void list(LinearLayout card) {
        switch (tab) {
            case WORLDS:
                break;
            case SERVERS:
                card.addView(bar(R.drawable.glass_plus_sign, R.string.add_server, () ->
                        Sheet.ask(ui, R.string.add_server, R.string.server_address, "",
                                R.string.add, to -> app.change(R.string.added,
                                        about("multiplayer", "add", to)))));
                break;
            case RESOURCE_PACKS:
            case SHADERS:
                card.addView(bar(R.drawable.glass_plus_sign, R.string.add_pack, () ->
                        app.pick(f -> app.change(R.string.added,
                                about("packs", "add", f.getPath())))));
                break;
            case MODS:
                LinearLayout both = ui.row(8);
                both.setGravity(Gravity.END);
                both.addView(ui.quiet(R.drawable.glass_plus_sign, s(R.string.add_mod),
                        this::addMod));
                both.addView(ui.quiet(R.drawable.glass_search_01, s(R.string.find_mods),
                        () -> app.open(1)));
                card.addView(Ui.wide(both));
                break;
            default:
                break;
        }
        if (tab == SCREENSHOTS) {
            screenshots(card);
            return;
        }
        String[] on = tab == MODS ? switchedOn() : null;
        int shown = 0;
        for (int i = 0; i < rows.length(); i++) {
            JSONObject row = rows.optJSONObject(i);
            // Packs have tabs of their own.
            if (tab == MODS && !text(row, "kind").equals("mod")) {
                continue;
            }
            card.addView(row(row, on));
            shown++;
        }
        if (tab == MODS) {
            for (File mod : Build.others(app.home(), rows)) {
                card.addView(file(mod, on));
                shown++;
            }
        }
        if (shown == 0) {
            card.addView(note(s(new int[] {R.string.no_mods, R.string.no_worlds,
                R.string.no_servers, R.string.no_packs, R.string.no_shaders}[tab])));
        }
    }

    private View bar(int icon, int name, Runnable pressed) {
        LinearLayout row = ui.row(8);
        row.setGravity(Gravity.END);
        row.addView(ui.quiet(icon, s(name), pressed));
        return Ui.wide(row);
    }

    private View row(JSONObject row, String[] on) {
        switch (tab) {
            case WORLDS:
                return world(row);
            case SERVERS:
                String name = text(row, "name");
                String address = text(row, "address");
                return ui.listRow(ui.icon(R.drawable.glass_globe_02, 22, Ui.white(70)), name,
                        address, ui.iconButton(R.drawable.glass_delete_02,
                                s(R.string.remove_named, name),
                                () -> Sheet.confirm(ui, s(R.string.remove_named, name), null,
                                        R.string.remove, () -> app.change(R.string.removed,
                                                about("multiplayer", "remove", address)))), null);
            case MODS:
                String id = text(row, "project");
                boolean active = Arrays.asList(on).contains(id);
                return ui.listRow(null, text(row, "title"), text(row, "number"),
                        ui.toggle(active, text(row, "title"), () -> app.change(
                                active ? R.string.turned_off : R.string.turned_on,
                                about("mods", active ? "disable" : "enable", id))),
                        () -> remove(text(row, "title"), about("mods", "remove", id)));
            default:
                String file = text(row, "file");
                boolean used = row.optBoolean("enabled");
                String kind = text(row, "kind");
                return ui.listRow(null, text(row, "title"), text(row, "description"),
                        ui.toggle(used, text(row, "title"), () -> app.change(
                                used ? R.string.turned_off : R.string.turned_on,
                                about("packs", used ? "off" : "on", file, "--kind", kind))),
                        () -> remove(text(row, "title"),
                                about("packs", "remove", file, "--kind", kind)));
        }
    }

    /** A mod from a file or GitHub: the launcher's list has only what its browser installed. */
    private View file(File mod, String[] on) {
        String id = Build.id(mod);
        String name = null;
        String version = null;
        try {
            String manifest = Build.manifest(mod);
            name = Build.field(manifest, "name", "[^\"]+");
            version = Build.field(manifest, "version", "[^\"]+");
        } catch (IOException e) {
            version = e.getMessage();
        }
        String title = name != null ? name : id;
        boolean active = Arrays.asList(on).contains(id);
        return ui.listRow(null, title, version, ui.toggle(active, title, () -> app.mods(
                active ? R.string.turned_off : R.string.turned_on,
                () -> Build.turn(app.home(), id, !active))),
                () -> new Sheet(ui, title, null).action(R.drawable.glass_delete_02,
                        s(R.string.remove), true, () -> app.mods(R.string.removed,
                                () -> Build.remove(mod, app.home()))).show());
    }

    private void addMod() {
        Sheet sheet = new Sheet(ui, s(R.string.add_mod), null)
                .action(R.drawable.glass_package_01, s(R.string.mod_file), false, () ->
                        app.pick(f -> app.mods(R.string.added, () -> Build.add(f, app.home()))));
        if (Build.possible(app)) {
            sheet.action(R.drawable.glass_globe_02, s(R.string.mod_github), false, () ->
                    Sheet.ask(ui, R.string.mod_github, R.string.mod_github_hint, "",
                            R.string.install, url -> new Build(app).trusted(() -> {
                                app.busy(s(R.string.installing));
                                app.change(R.string.installed, about("mods", "add-github", url,
                                        "--trust-native-code"));
                            })));
        }
        sheet.show();
    }

    private void remove(String name, String... command) {
        new Sheet(ui, name, null).action(R.drawable.glass_delete_02, s(R.string.remove), true,
                () -> app.change(R.string.removed, command)).show();
    }

    /** The content mods the game loads: horizon-mods.txt names them. */
    private String[] switchedOn() {
        try {
            return Files.readAllLines(new File(app.home(), "horizon-mods.txt").toPath()).stream()
                    .filter(l -> l.startsWith("mod.") && l.endsWith(":true"))
                    .map(l -> l.substring(4, l.length() - 5)).toArray(String[]::new);
        } catch (IOException e) {
            return new String[0];
        }
    }

    private View world(JSONObject row) {
        String folder = text(row, "folder");
        String name = text(row, "name");
        ImageView icon = ui.icon(R.drawable.glass_earth, 40, Ui.white(60));
        icon.setPadding(ui.dp(9), ui.dp(9), ui.dp(9), ui.dp(9));
        icon.setBackground(ui.round(Ui.white(8), Ui.CONTROL));
        Pictures.round(icon, ui.dp(Ui.CONTROL));
        if (!text(row, "icon").isEmpty()) {
            Pictures.into(icon, text(row, "icon"), ui.dp(40));
        }
        String about = text(row, "mode") + " · "
                + DateUtils.getRelativeTimeSpanString(row.optLong("last_played_ms")) + " · "
                + Formatter.formatShortFileSize(app, row.optLong("size"));
        Runnable menu = () -> new Sheet(ui, name, about)
                .action(R.drawable.glass_download_04, s(R.string.back_up), false,
                        () -> backUp(folder))
                .action(R.drawable.glass_copy_01, s(R.string.duplicate), false, () ->
                        app.change(R.string.copied, about("worlds", "copy", folder)))
                .action(R.drawable.glass_package_01, s(R.string.data_packs), false,
                        () -> dataPacks(folder, name))
                .action(R.drawable.glass_delete_02, s(R.string.delete), true, () ->
                        Sheet.confirm(ui, s(R.string.delete_named, name),
                                s(R.string.trash_note), R.string.delete, () ->
                                        app.change(R.string.removed,
                                                about("worlds", "delete", folder))))
                .show();
        return ui.listRow(icon, name, about, ui.iconButton(R.drawable.glass_more_vertical,
                s(R.string.more_for, name), menu), menu);
    }

    private void backUp(String folder) {
        app.say(s(R.string.working));
        app.launcher.change((json, error) -> {
            if (error != null) {
                app.say(error);
            } else {
                app.save(new File(object(json).optString("backup")), "application/zip");
            }
        }, line -> { }, about("worlds", "backup", folder));
    }

    private void dataPacks(String world, String name) {
        app.launcher.read((json, error) -> {
            if (error != null) {
                app.say(error);
                return;
            }
            JSONArray packs = array(json);
            Sheet sheet = new Sheet(ui, s(R.string.data_packs), name);
            for (int i = 0; i < packs.length(); i++) {
                String file = packs.optJSONObject(i).optString("file");
                sheet.add(ui.listRow(null, file, packs.optJSONObject(i).optString("description"),
                        ui.iconButton(R.drawable.glass_delete_02, s(R.string.remove_named, file),
                                () -> {
                                    sheet.close();
                                    app.change(R.string.removed, about("worlds",
                                            "datapack-remove", world, file));
                                }), null));
            }
            if (packs.length() == 0) {
                sheet.add(note(s(R.string.no_data_packs)));
            }
            sheet.action(R.drawable.glass_plus_sign, s(R.string.add_pack), false, () ->
                    app.pick(f -> app.change(R.string.added,
                            about("worlds", "datapack-add", world, f.getPath()))));
            sheet.show();
        }, about("worlds", "datapack-list", world));
    }

    private void screenshots(LinearLayout card) {
        if (rows.length() == 0) {
            card.addView(note(s(R.string.no_screenshots)));
        }
        for (int i = 0; i < rows.length(); i += 2) {
            LinearLayout line = ui.row(8);
            for (int k = i; k < i + 2; k++) {
                View cell = new View(app);
                if (k < rows.length()) {
                    JSONObject shot = rows.optJSONObject(k);
                    ImageView picture = new ImageView(app);
                    picture.setBackgroundColor(Ui.white(5));
                    picture.setContentDescription(text(shot, "name"));
                    Pictures.round(picture, ui.dp(Ui.ROW));
                    Pictures.into(picture, text(shot, "path"), ui.dp(180));
                    picture.setOnClickListener(v -> screenshot(shot));
                    cell = picture;
                }
                line.addView(cell, new LinearLayout.LayoutParams(0, ui.dp(96), 1));
            }
            card.addView(Ui.wide(line));
        }
    }

    private void screenshot(JSONObject shot) {
        ImageView picture = new ImageView(app);
        Pictures.round(picture, ui.dp(Ui.ROW));
        Pictures.into(picture, text(shot, "path"), ui.dp(500));
        ui.size(picture, ViewGroup.LayoutParams.MATCH_PARENT, 190);
        new Sheet(ui, s(R.string.screenshot), text(shot, "name")).add(picture)
                .action(R.drawable.glass_download_04, s(R.string.save_copy), false,
                        () -> app.save(new File(text(shot, "path")), "image/png"))
                .action(R.drawable.glass_delete_02, s(R.string.delete), true, () ->
                        app.change(R.string.removed,
                                about("screenshots", "delete", text(shot, "name"))))
                .show();
    }

    // The log.

    private void log(LinearLayout card) {
        LinearLayout both = ui.row(8);
        both.setGravity(Gravity.END);
        both.addView(ui.quiet(R.drawable.glass_copy_01, s(R.string.copy_log), this::copyLog));
        both.addView(ui.quiet(R.drawable.glass_upload_04, s(R.string.share_log), this::shareLog));
        card.addView(Ui.wide(both));
        String text = tail(new File(app.getFilesDir(), "home/logs/latest.log"));
        android.widget.TextView lines = ui.text(
                text.isEmpty() ? s(R.string.no_log) : text, 11, 75);
        lines.setTypeface(app.getResources().getFont(R.font.geist_mono));
        lines.setTextIsSelectable(true);
        card.addView(lines);
    }

    /** The setup's lines, how the game ended, its newest crash report and the end of its log. */
    private String report() {
        StringBuilder text = new StringBuilder(String.join("\n", app.setup.log));
        text.append(CrashRecord.read(app));
        File home = new File(app.getFilesDir(), "home");
        File[] reports = new File(home, "crash-reports").listFiles();
        if (reports != null && reports.length > 0) {
            File newest = Collections.max(Arrays.asList(reports),
                    Comparator.comparingLong(File::lastModified));
            text.append("\n--- ").append(newest.getName()).append('\n').append(tail(newest));
        }
        text.append("\n--- latest.log\n").append(tail(new File(home, "logs/latest.log")));
        return text.toString();
    }

    void copyLog() {
        app.copy(report());
    }

    /** Gives the log to another app as a file: a chat cuts long text off. */
    private void shareLog() {
        try {
            File file = new File(app.getFilesDir(), "game/logs/horizon-log.txt");
            file.getParentFile().mkdirs();
            Files.write(file.toPath(), report().getBytes(StandardCharsets.UTF_8));
            Uri uri = FilesProvider.uri(file.getName());
            Intent send = new Intent(Intent.ACTION_SEND).setType("text/plain")
                    .putExtra(Intent.EXTRA_STREAM, uri)
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
            send.setClipData(ClipData.newRawUri(null, uri));
            app.startActivity(Intent.createChooser(send, s(R.string.share_log)));
        } catch (IOException e) {
            app.say(e.toString());
        }
    }

    private static String tail(File file) {
        try {
            List<String> lines = Arrays.asList(new String(Files.readAllBytes(file.toPath()),
                    StandardCharsets.UTF_8).split("\n"));
            return String.join("\n",
                    lines.subList(Math.max(0, lines.size() - LOG_LINES), lines.size()));
        } catch (IOException e) {
            return ""; // The game has not run yet.
        }
    }
}
