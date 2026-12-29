package dev.horizon.android;

import android.view.View;
import android.view.ViewGroup;
import android.widget.HorizontalScrollView;
import android.widget.LinearLayout;
import org.json.JSONArray;
import org.json.JSONObject;

/** One of the app's pages: a column built again whenever what it shows has changed. */
abstract class Page {
    final MainActivity app;
    final Ui ui;
    final LinearLayout view;

    Page(MainActivity app) {
        this.app = app;
        ui = app.ui;
        view = ui.column(14);
    }

    /** Puts the page's parts in the empty {@link #view}. */
    abstract void build();

    /** The page was opened, or the instance it is about changed: what it lists may be old. */
    void opened() {
        rebuild();
    }

    final void rebuild() {
        view.removeAllViews();
        build();
    }

    String s(int id, Object... args) {
        return app.getString(id, args);
    }

    /** A strip of tabs that scrolls sideways when the screen is too narrow for it. */
    View tabs(int[] names, int current, java.util.function.IntConsumer chosen) {
        LinearLayout strip = ui.row(6);
        for (int i = 0; i < names.length; i++) {
            int at = i;
            boolean on = i == current;
            android.widget.TextView tab = ui.strong(s(names[i]), 14, on ? 100 : 70);
            tab.setGravity(android.view.Gravity.CENTER);
            tab.setPadding(ui.dp(14), 0, ui.dp(14), 0);
            tab.setSelected(on);
            ui.pressable(tab, on ? Ui.white(12) : 0, Ui.CONTROL, () -> chosen.accept(at));
            strip.addView(ui.size(tab, ViewGroup.LayoutParams.WRAP_CONTENT, 44));
        }
        HorizontalScrollView scroll = new HorizontalScrollView(app);
        scroll.setHorizontalScrollBarEnabled(false);
        scroll.setPadding(ui.dp(4), ui.dp(4), ui.dp(4), ui.dp(4));
        ui.plate(scroll, Ui.CONTROL + 4);
        scroll.addView(strip);
        scroll.post(() -> {
            View tab = strip.getChildAt(current);
            if (tab.getRight() > scroll.getWidth()) {
                scroll.scrollTo(tab.getLeft() - ui.dp(60), 0);
            }
        });
        return Ui.wide(scroll);
    }

    View note(CharSequence text) {
        android.widget.TextView v = ui.text(text, 14, 60);
        v.setPadding(ui.dp(4), ui.dp(18), ui.dp(4), ui.dp(18));
        return v;
    }

    static JSONArray array(Object json) {
        return json instanceof JSONArray ? (JSONArray) json : new JSONArray();
    }

    static JSONObject object(Object json) {
        return json instanceof JSONObject ? (JSONObject) json : new JSONObject();
    }

    /** {@code optString} says "null" for a JSON null. */
    static String text(JSONObject json, String key) {
        return json.isNull(key) ? "" : json.optString(key);
    }
}
