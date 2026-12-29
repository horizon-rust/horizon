package dev.horizon.android;

import android.app.Activity;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.os.Bundle;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.SeekBar;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.function.IntConsumer;
import org.json.JSONObject;

/** The layout of the touch controls: each is dragged to its place on a screen like the game's. */
public final class TouchActivity extends Activity {
    /** The names on the controls, by the game's numbers for them. */
    private static final int[] NAMES = {R.string.touch_move, R.string.touch_sprint,
        R.string.touch_jump, R.string.touch_sneak, R.string.touch_attack, R.string.touch_use,
        R.string.touch_chat, R.string.touch_pause, R.string.touch_settings,
        R.string.touch_inventory, R.string.touch_debug, R.string.touch_camera,
        R.string.touch_offhand, R.string.touch_shield};
    /** What a new button can do, besides pressing a key: the game's names for it. */
    private static final String[] ACTIONS = {"key.drop", "key.swapOffhand", "key.playerlist",
        "key.advancements", "key.screenshot", "key.pickItem", "key.quickActions",
        "key.toggleGui"};
    /** The keys a player can type the name of (horizon-client-input, keybinds.rs). */
    private static final java.util.regex.Pattern KEYS = java.util.regex.Pattern.compile(
            "[a-z0-9]|f[0-9]{1,2}|space|tab|enter|escape|backspace|delete|insert|home|end|up|down"
            + "|left|right|page (up|down)|(left|right) (shift|control|alt)|comma|period|slash"
            + "|minus|equal|semicolon|apostrophe|backslash|grave accent");
    private static final int[] ACTION_NAMES = {R.string.do_drop, R.string.do_swap,
        R.string.do_players, R.string.do_advancements, R.string.do_screenshot,
        R.string.do_pick, R.string.do_quick, R.string.do_hud};
    private static final double SMALLEST = 0.045;
    private static final double LARGEST = 0.45;

    private Ui ui;
    private Touch touch;
    private Board board;
    private LinearLayout tools;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.P) {
            getWindow().getAttributes().layoutInDisplayCutoutMode =
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
        }
        SceneView scene = new SceneView(this);
        ui = new Ui(this, scene);
        touch = new Touch(this);
        board = new Board();
        FrameLayout root = new FrameLayout(this);
        root.addView(scene);
        root.addView(board);
        tools = ui.column(8);
        tools.setPadding(ui.dp(14), ui.dp(12), ui.dp(14), ui.dp(12));
        ui.plate(tools, Ui.PANEL);
        root.addView(tools, new FrameLayout.LayoutParams(ui.dp(340),
                ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER));
        setContentView(root);
        choose(-1);
    }

    @Override
    public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (focused) {
            getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                    | View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                    | View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        }
    }

    /** Shows what can be done to a control; below 0, to the whole layout. */
    private void choose(int control) {
        board.chosen = control;
        board.invalidate();
        tools.removeAllViews();
        LinearLayout buttons = ui.row(8);
        if (control < 0) {
            tools.addView(ui.strong(getString(R.string.touch_layout), 15, 100));
            tools.addView(ui.text(getString(R.string.touch_layout_note), 13, 70));
            buttons.addView(ui.quiet(0, getString(R.string.touch_add),
                    this::add));
            buttons.addView(ui.quiet(0, getString(R.string.touch_reset), () -> {
                touch.resetPlaces();
                choose(-1);
            }));
            buttons.addView(ui.solid(0, getString(R.string.done), this::finish));
            tools.addView(buttons);
            return;
        }
        JSONObject place = place(control);
        tools.addView(ui.strong(name(control), 15, 100));
        tools.addView(slider(R.string.touch_size, (place.optDouble("size") - SMALLEST)
                / (LARGEST - SMALLEST), at -> set(place, "size",
                        SMALLEST + at / 100.0 * (LARGEST - SMALLEST))));
        tools.addView(slider(R.string.touch_opacity, place.optDouble("opacity"),
                at -> set(place, "opacity", at / 100.0)));
        if (control >= Touch.CONTROLS) {
            buttons.addView(ui.danger(R.drawable.glass_delete_02, getString(R.string.delete),
                    () -> {
                        touch.buttons().remove(control - Touch.CONTROLS);
                        touch.save();
                        choose(-1);
                    }));
        } else if (control != Touch.MOVE) {
            boolean shown = touch.visible(control);
            buttons.addView(ui.quiet(0, getString(shown ? R.string.touch_hide
                    : R.string.touch_show), () -> {
                        touch.show(control, shown ? Touch.HIDDEN : Touch.SHOWN);
                        choose(control);
                    }));
        }
        buttons.addView(ui.solid(0, getString(R.string.done), () -> choose(-1)));
        tools.addView(buttons);
    }

    private void set(JSONObject place, String name, double value) {
        try {
            place.put(name, value);
        } catch (org.json.JSONException e) {
            throw new IllegalArgumentException(e);
        }
        board.invalidate();
    }

    private View slider(int name, double at, IntConsumer moved) {
        LinearLayout row = ui.row(10);
        row.addView(ui.size(ui.text(getString(name), 13, 80), 70,
                ViewGroup.LayoutParams.WRAP_CONTENT));
        row.addView(Ui.grow(slider(this, name, 100, (int) Math.round(at * 100), moved,
                touch::save)));
        return Ui.wide(row);
    }

    static SeekBar slider(Activity in, int name, int most, int at, IntConsumer moved,
            Runnable done) {
        SeekBar bar = new SeekBar(in);
        bar.setMax(most);
        bar.setProgress(at);
        android.content.res.ColorStateList accent =
                android.content.res.ColorStateList.valueOf(Ui.ACCENT);
        bar.setProgressTintList(accent);
        bar.setThumbTintList(accent);
        bar.setContentDescription(in.getString(name));
        bar.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override
            public void onProgressChanged(SeekBar bar, int to, boolean byPlayer) {
                if (byPlayer) {
                    moved.accept(to);
                }
            }

            @Override
            public void onStartTrackingTouch(SeekBar bar) { }

            @Override
            public void onStopTrackingTouch(SeekBar bar) {
                done.run();
            }
        });
        return bar;
    }

    private void add() {
        Sheet sheet = new Sheet(ui, getString(R.string.touch_add),
                getString(R.string.touch_add_note));
        android.widget.EditText key = ui.field(getString(R.string.touch_key));
        sheet.add(key);
        sheet.action(0, getString(R.string.touch_add_key), false, () -> {
            String name = key.getText().toString().trim().toLowerCase(Locale.ROOT);
            if (KEYS.matcher(name).matches()) {
                own("key.keyboard." + name.replace(' ', '.'));
            } else {
                add();
            }
        });
        for (int i = 0; i < ACTIONS.length; i++) {
            String action = "action:" + ACTIONS[i];
            sheet.action(0, getString(ACTION_NAMES[i]), false, () -> own(action));
        }
        sheet.show();
    }

    private void own(String key) {
        touch.add(key);
        choose(Touch.CONTROLS + touch.buttons().length() - 1);
    }

    private JSONObject place(int control) {
        return control < Touch.CONTROLS ? touch.place(control)
                : touch.buttonPlace(control - Touch.CONTROLS);
    }

    private String name(int control) {
        if (control < Touch.CONTROLS) {
            return getString(NAMES[control]);
        }
        String key = touch.buttons().optJSONObject(control - Touch.CONTROLS).optString("key");
        for (int i = 0; i < ACTIONS.length; i++) {
            if (key.equals("action:" + ACTIONS[i])) {
                return getString(ACTION_NAMES[i]);
            }
        }
        return key.replace("key.keyboard.", "").replace("action:key.", "")
                .toUpperCase(Locale.ROOT);
    }

    /** The screen of the game, with the controls where touch.rs puts them. */
    private final class Board extends View {
        private final Paint fill = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint line = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint ink = new Paint(Paint.ANTI_ALIAS_FLAG);
        private int chosen = -1;
        private int held = -1;
        private float dx;
        private float dy;

        Board() {
            super(TouchActivity.this);
            line.setStyle(Paint.Style.STROKE);
            line.setStrokeWidth(ui.dp(2));
            ink.setTextAlign(Paint.Align.CENTER);
            ink.setTypeface(ui.strong("", 12, 100).getTypeface());
        }

        /** Its middle and half its size, in pixels: the game's sizes are of the height. */
        private float[] at(int control) {
            JSONObject place = place(control);
            float size = (float) Math.min(1, place.optDouble("size")
                    * touch.number("button_scale")) * getHeight();
            float x = (float) Touch.x(place) * getWidth();
            float y = (float) Touch.y(place) * getHeight();
            if (control < Touch.CONTROLS && touch.on("left_handed", false)) {
                x = getWidth() - x;
            }
            if (control == Touch.OFFHAND && Touch.x(place) == 0.80 && Touch.y(place) == 0.96) {
                // Not moved yet: the game puts it beside the inventory's button.
                float[] beside = at(Touch.INVENTORY);
                float side = touch.on("left_handed", false) ? -1 : 1;
                x = beside[0] + side * (beside[2] + size / 2 + 0.015f * getHeight());
            }
            float half = size / 2;
            return new float[] {Math.max(half, Math.min(getWidth() - half, x)),
                Math.max(half, Math.min(getHeight() - half, y)), half};
        }

        private List<Integer> controls() {
            List<Integer> all = new ArrayList<>();
            for (int i = 0; i < Touch.CONTROLS + touch.buttons().length(); i++) {
                // A hidden one stays in sight while it is chosen, and is faint.
                if (i >= Touch.CONTROLS || touch.visible(i) || i == chosen || chosen < 0) {
                    all.add(i);
                }
            }
            return all;
        }

        @Override
        protected void onDraw(Canvas canvas) {
            for (int control : controls()) {
                float[] at = at(control);
                boolean off = control < Touch.CONTROLS && !touch.visible(control);
                int seen = off ? 12 : (int) Math.round(
                        100 * Math.max(0.15, place(control).optDouble("opacity")));
                fill.setColor(Ui.white(seen * 35 / 100));
                line.setColor(control == chosen ? Ui.ACCENT_SOFT : Ui.white(seen));
                float round = control == Touch.MOVE ? at[2] : at[2] * 0.35f;
                canvas.drawRoundRect(at[0] - at[2], at[1] - at[2], at[0] + at[2], at[1] + at[2],
                        round, round, fill);
                canvas.drawRoundRect(at[0] - at[2], at[1] - at[2], at[0] + at[2], at[1] + at[2],
                        round, round, line);
                String name = name(control);
                ink.setColor(Ui.white(off ? 35 : 100));
                ink.setTextSize(ui.dp(12));
                ink.setTextSize(Math.min(ui.dp(12),
                        ui.dp(12) * at[2] * 1.8f / Math.max(1, ink.measureText(name))));
                canvas.drawText(name, at[0], at[1] + ink.getTextSize() / 3, ink);
            }
        }

        @Override
        public boolean onTouchEvent(MotionEvent event) {
            float x = event.getX();
            float y = event.getY();
            switch (event.getActionMasked()) {
                case MotionEvent.ACTION_DOWN:
                    held = -1;
                    for (int control : controls()) {
                        float[] at = at(control);
                        if (Math.abs(x - at[0]) <= at[2] && Math.abs(y - at[1]) <= at[2]) {
                            held = control;
                            dx = at[0] - x;
                            dy = at[1] - y;
                        }
                    }
                    choose(held);
                    // The panel is in the middle: out of the way while something moves.
                    return true;
                case MotionEvent.ACTION_MOVE:
                    if (held >= 0) {
                        tools.setVisibility(INVISIBLE);
                        double to = Math.max(0.025, Math.min(0.975, (x + dx) / getWidth()));
                        if (held < Touch.CONTROLS && touch.on("left_handed", false)) {
                            to = 1 - to;
                        }
                        Touch.move(place(held), to,
                                Math.max(0.025, Math.min(0.975, (y + dy) / getHeight())));
                        invalidate();
                    }
                    return true;
                default:
                    tools.setVisibility(VISIBLE);
                    if (held >= 0) {
                        touch.save();
                    }
                    held = -1;
                    return true;
            }
        }
    }
}
