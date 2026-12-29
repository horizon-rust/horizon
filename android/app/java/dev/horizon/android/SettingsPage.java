package dev.horizon.android;

import android.content.pm.PackageManager;
import android.text.format.Formatter;
import android.view.View;
import android.widget.LinearLayout;
import java.io.File;
import org.json.JSONArray;
import org.json.JSONObject;

/** Settings: the desktop's, for what a phone has. */
final class SettingsPage extends Page {
    private JSONObject settings = new JSONObject();
    private JSONObject account = new JSONObject();
    private JSONObject data = new JSONObject();
    private JSONObject links = new JSONObject();
    private long trash;
    private long tools;

    SettingsPage(MainActivity app) {
        super(app);
    }

    @Override
    void opened() {
        rebuild();
        app.launcher.read((json, error) -> {
            settings = object(json);
            if (!text(settings, "accent").isEmpty() && ui.keepAccent(text(settings, "accent"))) {
                app.show();
            }
            if (settings.length() > 0) {
                ui.keepBackground(text(settings, "background"));
            }
            rebuild();
        }, "settings");
        app.launcher.read((json, error) -> {
            account = object(json);
            rebuild();
        }, "account", "list");
        app.launcher.read((json, error) -> {
            data = object(json);
            rebuild();
        }, "data", "status");
        app.launcher.read((json, error) -> {
            links = object(json);
            rebuild();
        }, "links");
        new Thread(() -> {
            long size = size(trash());
            long built = 0;
            for (File each : tools()) {
                built += size(each);
            }
            long all = built;
            app.runOnUiThread(() -> {
                trash = size;
                tools = all;
                rebuild();
            });
        }, "trash").start();
    }

    @Override
    void build() {
        view.addView(ui.title(s(R.string.settings)));
        accounts();

        accent();

        touch();

        LinearLayout network = section(R.drawable.glass_globe_02, R.string.network);
        String proxy = text(settings, "proxy");
        network.addView(ui.listRow(null, s(R.string.proxy),
                proxy.isEmpty() ? s(R.string.none) : proxy, null, () ->
                        Sheet.ask(ui, R.string.proxy, R.string.proxy_hint, "", R.string.save,
                                to -> app.change(R.string.saved, "settings", "proxy", to))));

        LinearLayout storage = section(R.drawable.glass_package_01, R.string.storage);
        storage.addView(ui.listRow(null, s(R.string.trash),
                s(R.string.trash_size, Formatter.formatShortFileSize(app, trash)),
                trash == 0 ? null : ui.quiet(0, s(R.string.empty), () ->
                        Sheet.confirm(ui, s(R.string.empty_trash), s(R.string.empty_trash_note),
                                R.string.empty, this::emptyTrash)), null));
        if (tools > 0) {
            storage.addView(ui.listRow(null, s(R.string.build_tools),
                    s(R.string.build_tools_size, Formatter.formatShortFileSize(app, tools)),
                    ui.quiet(0, s(R.string.delete), () ->
                            Sheet.confirm(ui, s(R.string.delete_tools), s(R.string.delete_tools_note),
                                    R.string.delete, () -> clear(tools()))), null));
        }

        LinearLayout privacy = section(R.drawable.glass_view, R.string.privacy);
        privacy.addView(ui.text(s(R.string.privacy_note), 13, 60));
        JSONObject choices = data.optJSONObject("choices");
        String[] kinds = {"performance", "crashes", "bugs", "benchmarks"};
        int[] names = {R.string.data_performance, R.string.data_crashes, R.string.data_bugs,
            R.string.data_benchmarks};
        for (int i = 0; choices != null && i < kinds.length; i++) {
            String kind = kinds[i];
            boolean on = choices.optBoolean(kind);
            privacy.addView(ui.listRow(null, s(names[i]), null,
                    ui.toggle(on, s(names[i]), () -> app.change(R.string.saved, "data",
                            on ? "deny" : "allow", kind)), null));
        }

        LinearLayout about = section(R.drawable.glass_information_circle, R.string.about);
        about.addView(ui.listRow(null, s(R.string.app_name), version(), null, null));
        link(about, R.drawable.glass_discord, "Discord", "discord");
        link(about, R.drawable.glass_globe_02, s(R.string.website), "website");
        link(about, R.drawable.glass_book, s(R.string.docs), "docs");
    }

    /** The desktop's accent swatches. */
    private void accent() {
        LinearLayout card = section(R.drawable.glass_color_picker, R.string.appearance);
        LinearLayout box = ui.column(6);
        box.setPadding(ui.dp(12), ui.dp(12), ui.dp(12), ui.dp(6));
        box.setBackground(ui.round(Ui.white(5), Ui.ROW));
        box.addView(ui.strong(s(R.string.accent), 14.5f, 100));
        LinearLayout row = ui.row(0);
        int[] names = {R.string.accent_violet, R.string.accent_blue, R.string.accent_teal,
            R.string.accent_green, R.string.accent_amber, R.string.accent_red,
            R.string.accent_pink};
        for (int i = 0; i < Ui.ACCENTS.length; i++) {
            String name = Ui.ACCENTS[i];
            boolean on = Ui.SWATCHES[i] == Ui.ACCENT;
            android.widget.FrameLayout hit = new android.widget.FrameLayout(app);
            View dot = new View(app);
            android.graphics.drawable.GradientDrawable fill =
                    new android.graphics.drawable.GradientDrawable();
            fill.setShape(android.graphics.drawable.GradientDrawable.OVAL);
            fill.setColor(Ui.SWATCHES[i]);
            fill.setStroke(ui.dp(on ? 2 : 1), Ui.white(on ? 100 : 20));
            dot.setBackground(fill);
            hit.addView(dot, new android.widget.FrameLayout.LayoutParams(ui.dp(30), ui.dp(30),
                    android.view.Gravity.CENTER));
            hit.setContentDescription(s(names[i]));
            hit.setSelected(on);
            hit.setOnClickListener(v -> {
                ui.keepAccent(name);
                app.show();
                rebuild();
                app.change(R.string.saved, "settings", "accent", name);
            });
            row.addView(hit, new LinearLayout.LayoutParams(0, ui.dp(44), 1));
        }
        box.addView(Ui.wide(row));
        card.addView(Ui.wide(box));
        boolean own = !text(settings, "background").isEmpty();
        card.addView(ui.listRow(null, s(R.string.background),
                s(own ? R.string.background_own : R.string.background_scene),
                own ? ui.quiet(0, s(R.string.background_reset), () ->
                        app.change(R.string.saved, "settings", "background", "default")) : null,
                () -> app.pick(f -> app.change(R.string.saved, "settings", "background",
                        f.getPath()))));
    }

    private void touch() {
        Touch touch = new Touch(app);
        LinearLayout card = section(R.drawable.glass_game_controller_01,
                R.string.touch_controls);
        int[] schemes = {R.string.scheme_crosshair, R.string.scheme_tap, R.string.scheme_dpad_tap,
            R.string.scheme_dpad};
        int now = touch.mode() == 2 && touch.crosshair() ? 3 : touch.mode();
        card.addView(ui.listRow(null, s(R.string.touch_scheme), s(schemes[now]), null, () -> {
            Sheet sheet = new Sheet(ui, s(R.string.touch_scheme), s(R.string.touch_scheme_note));
            for (int i = 0; i < schemes.length; i++) {
                int scheme = i;
                sheet.action(i == now ? R.drawable.glass_tick_02 : 0, s(schemes[i]), false, () -> {
                    touch.set("mode", Touch.MODES[Math.min(scheme, 2)]);
                    touch.set("split_controls", scheme == 3);
                    rebuild();
                });
            }
            sheet.show();
        }));
        card.addView(ui.listRow(null, s(R.string.touch_layout), s(R.string.touch_layout_row), null,
                () -> app.startActivity(new android.content.Intent(app, TouchActivity.class))));
        slider(card, touch, "sensitivity", R.string.touch_sensitivity, 10, 300);
        if (Gyro.has(app)) {
            toggle(card, touch, Touch.GYRO, false, R.string.touch_gyro);
            if (touch.on(Touch.GYRO, false)) {
                slider(card, touch, Touch.GYRO_SPEED, R.string.touch_gyro_speed, 25, 400);
            }
        }
        slider(card, touch, "button_scale", R.string.touch_scale, 50, 200);
        toggle(card, touch, "dynamic_joystick", false, R.string.touch_dynamic);
        toggle(card, touch, "sprint_with_joystick", false, R.string.touch_rim_sprint);
        toggle(card, touch, "sprint_toggle", false, R.string.touch_sprint_toggle);
        if (touch.crosshair()) {
            toggle(card, touch, "crosshair_gestures", false, R.string.touch_gestures);
        }
        toggle(card, touch, "offhand_button", false, R.string.touch_offhand_button);
        toggle(card, touch, "left_handed", false, R.string.touch_left_handed);
        card.addView(ui.quiet(0, s(R.string.touch_reset_all), () -> Sheet.confirm(ui,
                s(R.string.touch_reset_all), s(R.string.touch_reset_all_note),
                R.string.touch_reset, () -> {
                    touch.reset();
                    rebuild();
                })));
    }

    private void toggle(LinearLayout card, Touch touch, String name, boolean usual, int label) {
        boolean on = touch.on(name, usual);
        card.addView(ui.listRow(null, s(label), null, ui.toggle(on, s(label), () -> {
            touch.set(name, !on);
            rebuild();
        }), null));
    }

    /** A setting that multiplies, in percent. */
    private void slider(LinearLayout card, Touch touch, String name, int label, int least,
            int most) {
        int now = Math.round(touch.number(name) * 100);
        android.widget.TextView value = ui.text(now + "%", 13, 70);
        LinearLayout head = ui.row(8);
        head.addView(Ui.grow(ui.strong(s(label), 14.5f, 100)));
        head.addView(value);
        LinearLayout row = ui.column(8);
        row.setPadding(ui.dp(12), ui.dp(12), ui.dp(12), ui.dp(10));
        row.setBackground(ui.round(Ui.white(5), Ui.ROW));
        row.addView(Ui.wide(head));
        int[] chosen = {now};
        row.addView(Ui.wide(TouchActivity.slider(app, label, most - least, now - least, at -> {
            chosen[0] = at + least;
            value.setText(chosen[0] + "%");
        }, () -> touch.set(name, chosen[0] / 100.0))));
        card.addView(Ui.wide(row));
    }

    private void accounts() {
        LinearLayout card = section(R.drawable.glass_user, R.string.accounts);
        JSONArray all = account.optJSONArray("accounts");
        for (int i = 0; all != null && i < all.length(); i++) {
            JSONObject each = all.optJSONObject(i);
            String uuid = text(each, "uuid");
            boolean on = each.optBoolean("selected");
            card.addView(ui.listRow(ui.icon(R.drawable.glass_user, 22, Ui.white(80)),
                    text(each, "name"), on ? s(R.string.playing_as) : null,
                    ui.iconButton(R.drawable.glass_cancel_01, s(R.string.sign_out), () ->
                            app.change(R.string.signed_out, "account", "sign-out", uuid)),
                    () -> app.change(R.string.saved, "account", "select", uuid)));
        }
        if (account.optBoolean("sign_in_configured")) {
            card.addView(ui.solid(R.drawable.glass_user_add_01, s(R.string.sign_in),
                    this::signIn));
        } else {
            card.addView(ui.text(s(R.string.no_sign_in), 14, 70));
        }
    }

    /** Microsoft's device code: the command prints the address and the code, then waits. */
    private void signIn() {
        app.launcher.read((json, error) -> {
            app.say(error != null ? error : s(R.string.signed_in));
            opened();
        }, line -> {
            java.util.regex.Matcher code = java.util.regex.Pattern
                    .compile("open (https://\\S+) .* the code (\\S+)").matcher(line);
            if (code.find()) {
                new Sheet(ui, code.group(2), s(R.string.enter_code))
                        .action(R.drawable.glass_link_01, s(R.string.copy_and_open), false, () -> {
                            app.copy(code.group(2));
                            app.browse(code.group(1));
                        }).show();
            }
        }, "account", "sign-in");
    }

    private LinearLayout section(int icon, int name) {
        LinearLayout card = ui.card(8);
        LinearLayout head = ui.row(10);
        head.setPadding(0, 0, 0, ui.dp(4));
        head.addView(ui.icon(icon, 19, Ui.ACCENT_SOFT));
        head.addView(ui.strong(s(name), 16, 100));
        card.addView(head);
        view.addView(Ui.wide(card));
        return card;
    }

    private void link(LinearLayout card, int icon, String name, String key) {
        String url = text(links, key);
        if (!url.isEmpty()) {
            View arrow = ui.icon(R.drawable.glass_arrow_right_01, 20, Ui.white(50));
            card.addView(ui.listRow(ui.icon(icon, 20, Ui.white(80)), name, null, arrow,
                    () -> app.browse(url)));
        }
    }

    private String version() {
        try {
            return app.getPackageManager().getPackageInfo(app.getPackageName(), 0).versionName;
        } catch (PackageManager.NameNotFoundException e) {
            throw new IllegalStateException(e);
        }
    }

    // The launcher's own trash (desktop_seams.rs): Android has none.

    private File trash() {
        return new File(Launcher.home(app), "trash");
    }

    private void emptyTrash() {
        clear(java.util.Collections.singletonList(trash()));
    }

    /** What native mods are built with, and leave behind: the next build gets it again. */
    private java.util.List<File> tools() {
        File home = Launcher.home(app);
        java.util.List<File> all = new java.util.ArrayList<>();
        for (String name : new String[] {"rust", "cargo", "native", "mod-kit"}) {
            all.add(new File(home, name));
        }
        File[] versions = new File(home, "versions").listFiles();
        for (File version : versions == null ? new File[0] : versions) {
            if (version.getName().startsWith("developer-")) {
                all.add(version);
            }
        }
        return all;
    }

    private void clear(java.util.List<File> files) {
        app.busy(s(R.string.working));
        new Thread(() -> {
            files.forEach(SettingsPage::delete);
            app.runOnUiThread(() -> {
                app.say(s(R.string.deleted));
                opened();
            });
        }, "clear").start();
    }

    private static boolean link(File file) {
        return java.nio.file.Files.isSymbolicLink(file.toPath());
    }

    private static long size(File file) {
        if (link(file)) {
            return 0;
        }
        File[] inside = file.listFiles();
        if (inside == null) {
            return file.length();
        }
        long all = 0;
        for (File each : inside) {
            all += size(each);
        }
        return all;
    }

    private static void delete(File file) {
        File[] inside = link(file) ? null : file.listFiles();
        if (inside != null) {
            for (File each : inside) {
                delete(each);
            }
        }
        file.delete();
    }
}
