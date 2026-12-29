package dev.horizon.android;

import android.view.Gravity;
import android.view.View;
import android.view.inputmethod.EditorInfo;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.LinearLayout;
import java.text.NumberFormat;
import java.util.HashSet;
import java.util.Set;
import org.json.JSONArray;
import org.json.JSONObject;

/** The mod browser: Horizon's registry and Modrinth. */
final class ModsPage extends Page {
    private static final String[] KINDS = {"mod", "modpack", "resource", "shader", "datapack"};
    /** What one search answers at most. */
    private static final int PAGE = 20;
    private static final int PICTURES = 12;
    /** The newest Minecraft versions the filters offer. */
    private static final int VERSIONS = 24;
    private static final String[] SORTS = {"", "relevance", "downloads", "follows", "newest", "updated"};
    private static final int[] ORDERS = {R.string.sort_default, R.string.sort_relevance,
        R.string.sort_downloads, R.string.sort_follows, R.string.sort_newest, R.string.sort_updated};
    /** Few of the registry's mods load here, and it is one file: look through all of it at once. */
    private static final int REGISTRY = 10000;

    private final EditText search;
    private int kind;
    private boolean modrinth;
    /** Leave out what the game on Android can't load yet. */
    private boolean works = true;
    /** The order and the filters, as {@code mods search} takes them; empty for its default order. */
    private String sort = "";
    private final Set<String> categories = new java.util.LinkedHashSet<>();
    private final Set<String> tags = new java.util.LinkedHashSet<>();
    private String version = "";
    private JSONArray found;
    private String failed;
    private boolean more;
    private boolean loading;
    private int offset;
    private int asked;
    private final Set<String> installed = new HashSet<>();
    private String installing;

    private final boolean kit;

    ModsPage(MainActivity app) {
        super(app);
        kit = Build.possible(app);
        search = ui.field("");
        search.setImeOptions(EditorInfo.IME_ACTION_SEARCH);
        search.setOnEditorActionListener((v, action, event) -> {
            find();
            v.clearFocus();
            return false;
        });
    }

    @Override
    void opened() {
        app.launcher.read((json, error) -> {
            installed.clear();
            for (int i = 0; i < array(json).length(); i++) {
                installed.add(array(json).optJSONObject(i).optString("project"));
            }
            rebuild();
        }, "mods", "list", "--instance", app.id());
        if (found == null) {
            find();
        } else {
            rebuild();
        }
    }

    private void find() {
        found = null;
        offset = 0;
        next();
    }

    private void next() {
        int ask = ++asked;
        failed = null;
        loading = true;
        int from = offset;
        int size = works && !modrinth ? REGISTRY : PAGE;
        rebuild();
        java.util.List<String> command = new java.util.ArrayList<>(java.util.Arrays.asList(
                "mods", "search", "--source", source(), "--kind", KINDS[kind], "--offset",
                Integer.toString(from), "--limit", Integer.toString(size), "--instance", app.id()));
        if (!sort.isEmpty()) {
            command.addAll(java.util.Arrays.asList("--sort", sort));
        }
        if (!version.isEmpty()) {
            command.addAll(java.util.Arrays.asList("--game-version", version));
        }
        categories.forEach(c -> command.addAll(java.util.Arrays.asList("--category", c)));
        tags.forEach(t -> command.addAll(java.util.Arrays.asList("--tag", t)));
        command.addAll(java.util.Arrays.asList("--", search.getText().toString()));
        app.launcher.read((json, error) -> {
            if (ask != asked) {
                return;
            }
            loading = false;
            failed = error;
            if (error != null) {
                rebuild();
                return;
            }
            JSONArray got = array(json);
            more = got.length() >= size;
            offset = from + got.length();
            JSONArray all = found == null ? new JSONArray() : found;
            for (int i = 0; i < got.length(); i++) {
                JSONObject each = got.optJSONObject(i);
                if (!works || loads(each)) {
                    all.put(each);
                }
            }
            found = all;
            // A page of mods this phone can't load says nothing: go on to the next.
            if (more && all.length() < 8) {
                next();
            } else {
                rebuild();
            }
        }, command.toArray(new String[0]));
    }

    /** Horizon has no data packs to install into a world, and Modrinth's shaders are Java's. */
    private String source() {
        return modrinth ? "modrinth" : "horizon";
    }

    @Override
    void build() {
        view.addView(ui.title(s(R.string.mods)));
        view.addView(ui.text(s(R.string.mods_note,
                app.instance.optString("name", s(R.string.app_name))), 14, 75));
        view.addView(tabs(new int[] {R.string.mods, R.string.modpacks, R.string.resource_packs,
            R.string.shaders, R.string.data_packs}, kind, i -> {
                kind = i;
                clear();
                find();
            }));
        LinearLayout card = ui.card(8);
        view.addView(Ui.wide(card));
        search.setHint(s(modrinth ? R.string.search_modrinth : R.string.search_horizon));
        if (search.getParent() != null) {
            ((LinearLayout) search.getParent()).removeView(search);
        }
        card.addView(search);
        LinearLayout filters = ui.row(6);
        for (boolean each : new boolean[] {false, true}) {
            android.widget.TextView pick = Ui.oneLine(ui.strong(each ? "Modrinth" : "Horizon", 13,
                    each == modrinth ? 100 : 65));
            pick.setGravity(Gravity.CENTER);
            pick.setPadding(ui.dp(10), 0, ui.dp(10), 0);
            ui.pressable(pick, each == modrinth ? Ui.white(12) : 0, Ui.CONTROL, () -> {
                modrinth = each;
                clear();
                find();
            });
            filters.addView(ui.size(pick, -2, 40));
        }
        if (!modrinth && kind == 0) {
            android.widget.TextView label = Ui.oneLine(ui.text(s(R.string.works_here), 12.5f, 75));
            label.setGravity(Gravity.END);
            filters.addView(Ui.grow(label));
            filters.addView(ui.toggle(works, s(R.string.works_here), () -> {
                works = !works;
                find();
            }));
        }
        card.addView(Ui.wide(filters));
        LinearLayout tools = ui.row(8);
        tools.addView(Ui.grow(tool(R.drawable.glass_arrow_down_01, s(ORDERS[order()]),
                this::chooseOrder)));
        int picked = categories.size() + tags.size() + (version.isEmpty() ? 0 : 1);
        tools.addView(Ui.grow(tool(R.drawable.glass_sliders_horizontal,
                picked == 0 ? s(R.string.filters) : s(R.string.filters_on, picked),
                this::chooseFilters)));
        card.addView(Ui.wide(tools));
        if (failed != null) {
            card.addView(note(failed));
            card.addView(ui.quiet(R.drawable.glass_refresh, s(R.string.retry), this::next));
        }
        for (int i = 0; found != null && i < found.length(); i++) {
            card.addView(row(found.optJSONObject(i)));
        }
        if (loading) {
            card.addView(note(s(R.string.searching)));
        } else if (found != null && found.length() == 0 && !more && failed == null) {
            card.addView(note(s(R.string.nothing_found)));
        } else if (found != null && more && failed == null) {
            card.addView(ui.quiet(0, s(R.string.show_more), this::next));
        }
    }

    private View row(JSONObject mod) {
        String id = text(mod, "id");
        ImageView icon = ui.icon(R.drawable.glass_puzzle, 44, Ui.white(50));
        icon.setPadding(ui.dp(11), ui.dp(11), ui.dp(11), ui.dp(11));
        icon.setBackground(ui.round(Ui.white(6), Ui.CONTROL));
        Pictures.round(icon, ui.dp(Ui.CONTROL));
        if (!text(mod, "icon").isEmpty()) {
            Pictures.into(icon, text(mod, "icon"), ui.dp(44));
        }
        View state = null;
        if (id.equals(installing)) {
            state = chip(R.string.installing, Ui.ACCENT_SOFT);
        } else if (installed.contains(id)) {
            state = chip(R.string.installed, Ui.LIVE);
        } else if (!loads(mod)) {
            state = chip(R.string.not_yet, Ui.WARN);
        }
        return ui.listRow(icon, text(mod, "title"),
                text(mod, "summary"), s(R.string.by_line,
                        few(mod.optLong("downloads")), text(mod, "author")), state,
                () -> details(mod));
    }

    private View chip(int name, int color) {
        android.widget.TextView chip = ui.dotted(s(name), color);
        LinearLayout.LayoutParams at = new LinearLayout.LayoutParams(-2, -2);
        at.rightMargin = ui.dp(8);
        chip.setLayoutParams(at);
        return chip;
    }

    private View tool(int icon, String name, Runnable pressed) {
        LinearLayout b = ui.row(6);
        b.setPadding(ui.dp(12), 0, ui.dp(12), 0);
        b.setMinimumHeight(ui.dp(42));
        b.setGravity(Gravity.CENTER);
        b.addView(ui.icon(icon, 15, Ui.white(75)));
        b.addView(Ui.oneLine(ui.strong(name, 13, 85)));
        ui.pressable(b, Ui.white(6), Ui.CONTROL, pressed);
        return ui.size(b, -2, -2);
    }

    private void clear() {
        categories.clear();
        tags.clear();
        version = "";
    }

    private int order() {
        return Math.max(java.util.Arrays.asList(SORTS).indexOf(sort), 0);
    }

    private void chooseOrder() {
        Sheet sheet = new Sheet(ui, s(R.string.sort_by), null);
        for (int i = 0; i < SORTS.length; i++) {
            String each = SORTS[i];
            // The registry has no followers.
            if (modrinth || !each.equals("follows")) {
                sheet.action(i == order() ? R.drawable.glass_tick_02 : 0, s(ORDERS[i]), false, () -> {
                    sort = each;
                    find();
                });
            }
        }
        sheet.show();
    }

    private void chooseFilters() {
        Sheet sheet = new Sheet(ui, s(R.string.filters), null);
        LinearLayout choices = ui.column(12);
        choices.addView(ui.text(s(R.string.loading), 14, 60));
        sheet.add(choices);
        sheet.buttons(ui.solid(0, s(R.string.show_results), () -> {
            sheet.close();
            find();
        }), R.string.clear, () -> {
            clear();
            sheet.close();
            find();
        });
        sheet.show();
        app.launcher.read((json, error) -> {
            choices.removeAllViews();
            if (error != null) {
                choices.addView(ui.text(error, 14, 75));
                return;
            }
            JSONObject all = object(json);
            java.util.Map<String, Flow> groups = new java.util.LinkedHashMap<>();
            JSONArray each = array(all.opt("categories"));
            for (int i = 0; i < each.length(); i++) {
                JSONObject category = each.optJSONObject(i);
                pick(group(choices, groups, text(category, "group")), text(category, "label"),
                        text(category, "name"), categories);
            }
            each = array(all.opt("tags"));
            for (int i = 0; i < each.length(); i++) {
                pick(group(choices, groups, s(R.string.tags)), each.optString(i),
                        each.optString(i), tags);
            }
            each = array(all.opt("game_versions"));
            if (each.length() > 0) {
                Set<String> one = new HashSet<>();
                one.add(version);
                Flow versions = group(choices, groups, s(R.string.game_versions));
                for (int i = 0; i < Math.min(each.length(), VERSIONS); i++) {
                    String name = each.optString(i);
                    android.widget.TextView chip = choice(name, one.contains(name));
                    chip.setOnClickListener(v -> {
                        version = version.equals(name) ? "" : name;
                        for (int c = 0; c < versions.getChildCount(); c++) {
                            android.widget.TextView other =
                                    (android.widget.TextView) versions.getChildAt(c);
                            paint(other, version.contentEquals(other.getText()));
                        }
                    });
                    versions.addView(chip);
                }
            }
        }, "mods", "filters", "--source", source(), "--kind", KINDS[kind]);
    }

    private Flow group(LinearLayout in, java.util.Map<String, Flow> groups, String name) {
        return groups.computeIfAbsent(name, n -> {
            in.addView(ui.strong(n.isEmpty() ? n : Character.toUpperCase(n.charAt(0))
                    + n.substring(1), 13, 60));
            Flow flow = new Flow(app, ui.dp(8));
            in.addView(Ui.wide(flow));
            return flow;
        });
    }

    private void pick(Flow in, String label, String name, Set<String> chosen) {
        android.widget.TextView chip = choice(label, chosen.contains(name));
        chip.setOnClickListener(v -> {
            if (!chosen.remove(name)) {
                chosen.add(name);
            }
            paint(chip, chosen.contains(name));
        });
        in.addView(chip);
    }

    private android.widget.TextView choice(String label, boolean on) {
        android.widget.TextView chip = Ui.oneLine(ui.strong(label, 13, 100));
        chip.setPadding(ui.dp(13), ui.dp(11), ui.dp(13), ui.dp(11));
        paint(chip, on);
        return chip;
    }

    private void paint(android.widget.TextView chip, boolean on) {
        chip.setSelected(on);
        chip.setTextColor(Ui.white(on ? 100 : 75));
        chip.setBackground(ui.round(on ? Ui.ACCENT : Ui.white(7), Ui.CONTROL));
    }

    /** The project's page: what the search said of it at once, then what its source adds. */
    private void details(JSONObject mod) {
        String id = text(mod, "id");
        Sheet sheet = new Sheet(ui, text(mod, "title"), text(mod, "summary"));
        Flow facts = new Flow(app, ui.dp(8));
        facts.addView(ui.dotted(text(mod, "author"), Ui.white(100)));
        facts.addView(ui.dotted(s(R.string.downloads, count(mod)), Ui.white(100)));
        if (!text(mod, "license").isEmpty()) {
            facts.addView(ui.dotted(text(mod, "license"), Ui.white(100)));
        }
        sheet.add(Ui.wide(facts));
        String code = text(mod, "code");
        if (!code.isEmpty() && !loads(mod)) {
            android.widget.TextView why = ui.text(s(R.string.native_note), 13.5f, 100);
            why.setTextColor(Ui.WARN);
            sheet.add(why);
        } else if (!text(mod, "reason").isEmpty()) {
            sheet.add(ui.text(text(mod, "reason"), 13.5f, 75));
        }
        LinearLayout more = ui.column(14);
        more.addView(ui.text(s(R.string.loading), 14, 60));
        sheet.add(more);
        sheet.action(R.drawable.glass_link_01, s(R.string.open_page), false,
                () -> app.browse(text(mod, "page")));
        if (installed.contains(id)) {
            sheet.buttons(ui.danger(R.drawable.glass_delete_02, s(R.string.remove), () -> {
                sheet.close();
                app.change(R.string.removed, "mods", "remove", "--instance", app.id(), id);
            }));
        } else if (loads(mod) && !text(mod, "support").equals("No")) {
            sheet.buttons(ui.solid(R.drawable.glass_download_04, s(R.string.install_mod), () -> {
                sheet.close();
                if (KINDS[kind].equals("datapack")) {
                    chooseWorld(id);
                } else {
                    install(id);
                }
            }));
        }
        sheet.show();
        app.launcher.read((json, error) -> {
            more.removeAllViews();
            if (error != null) {
                more.addView(ui.text(error, 13.5f, 60));
                return;
            }
            about(more, facts, object(json));
        }, "mods", "project", id, "--source", source());
    }

    private void about(LinearLayout more, Flow facts, JSONObject page) {
        String updated = text(page, "updated");
        if (updated.length() >= 10) {
            facts.addView(ui.dotted(s(R.string.updated, updated.substring(0, 10)), Ui.white(100)));
        }
        JSONArray each = array(page.opt("categories"));
        for (int i = 0; i < each.length(); i++) {
            facts.addView(ui.dotted(each.optString(i), Ui.ACCENT_SOFT));
        }
        each = array(page.opt("gallery"));
        if (each.length() > 0) {
            LinearLayout strip = ui.row(8);
            for (int i = 0; i < Math.min(each.length(), PICTURES); i++) {
                JSONObject picture = each.optJSONObject(i);
                ImageView view = new ImageView(app);
                view.setBackground(ui.round(Ui.white(6), Ui.ROW));
                view.setContentDescription(text(picture, "title"));
                Pictures.round(view, ui.dp(Ui.ROW));
                Pictures.into(view, text(picture, "url"), ui.dp(240));
                view.setOnClickListener(v -> app.browse(text(picture, "url")));
                strip.addView(ui.size(view, 240, 135));
            }
            android.widget.HorizontalScrollView scroll =
                    new android.widget.HorizontalScrollView(app);
            scroll.setHorizontalScrollBarEnabled(false);
            scroll.addView(strip);
            more.addView(Ui.wide(scroll));
        }
        CharSequence body = Markdown.read(text(page, "body"));
        if (body.length() > 0) {
            more.addView(ui.text(body, 14, 80));
        }
        each = array(page.opt("dependencies"));
        if (each.length() > 0) {
            more.addView(ui.strong(s(R.string.dependencies), 14, 100));
            for (int i = 0; i < each.length(); i++) {
                JSONObject needed = each.optJSONObject(i);
                String name = text(needed, "name");
                more.addView(ui.listRow(null, name.isEmpty() ? text(needed, "id") : name,
                        text(needed, "kind") + " " + text(needed, "version"), null, null));
            }
        }
        each = array(page.opt("links"));
        if (each.length() > 0) {
            Flow links = new Flow(app, ui.dp(8));
            for (int i = 0; i < each.length(); i++) {
                JSONObject link = each.optJSONObject(i);
                links.addView(tool(R.drawable.glass_link_01, text(link, "label"),
                        () -> app.browse(text(link, "url"))));
            }
            more.addView(Ui.wide(links));
        }
    }

    /** 130,429 as 130K. */
    private static String few(long count) {
        return count < 1000 ? Long.toString(count) : count < 1_000_000 ? count / 1000 + "K"
                : count / 1_000_000 + "." + count / 100_000 % 10 + "M";
    }

    private static String count(JSONObject mod) {
        return NumberFormat.getInstance().format(mod.optLong("downloads"));
    }

    /**
     * Whether the game here loads it: a native mod needs the kit it is built with, and the
     * registry's "(assets)" halves do nothing without theirs.
     */
    private boolean loads(JSONObject mod) {
        return kit || !text(mod, "code").equals("native") && !text(mod, "title").endsWith("(assets)");
    }

    private void chooseWorld(String id) {
        app.launcher.read((json, error) -> {
            JSONArray worlds = array(json);
            if (worlds.length() == 0) {
                app.say(error != null ? error : s(R.string.no_worlds));
                return;
            }
            Sheet sheet = new Sheet(ui, s(R.string.which_world), null);
            for (int i = 0; i < worlds.length(); i++) {
                JSONObject world = worlds.optJSONObject(i);
                sheet.action(R.drawable.glass_earth, text(world, "name"), false,
                        () -> install(id, "--world", text(world, "folder")));
            }
            sheet.show();
        }, "worlds", "list", "--instance", app.id());
    }

    private void install(String id, String... more) {
        installing = id;
        rebuild();
        String[] base = {"mods", "install", id, "--source", source(), "--instance", app.id()};
        String[] all = java.util.Arrays.copyOf(base, base.length + more.length);
        System.arraycopy(more, 0, all, base.length, more.length);
        app.busy(s(R.string.installing));
        app.launcher.change((json, error) -> {
            installing = null;
            app.say(error != null ? error : s(R.string.installed));
            if (KINDS[kind].equals("modpack")) {
                app.refresh();
            } else {
                opened();
            }
        }, app::busy, all);
    }
}
