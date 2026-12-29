package dev.horizon.android;

import android.content.Context;
import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * The touch controls' settings: the game's {@code horizon-touch.json}
 * (horizon-client-render, touch/layout.rs, whose names, places and rules these are). The app keeps
 * one for every instance, and {@link GameActivity} puts it where the game reads it.
 */
final class Touch {
    static final String FILE = "horizon-touch.json";
    /** The app's own two in that file: {@link Gyro} applies them, not the game. */
    static final String GYRO = "gyro";
    static final String GYRO_SPEED = "gyro_speed";
    /** Mode, whether attack and use act on the crosshair with it. */
    static final String[] MODES = {"crosshair", "tap", "dpad"};
    static final int MOVE = 0;
    static final int SPRINT = 1;
    static final int JUMP = 2;
    static final int SNEAK = 3;
    static final int ATTACK = 4;
    static final int USE = 5;
    static final int INVENTORY = 9;
    static final int OFFHAND = 12;
    static final int SHIELD = 13;
    static final int CONTROLS = 14;
    static final int FOLLOW = 0;
    static final int SHOWN = 1;
    static final int HIDDEN = 2;
    private static final double[][] PLACES = {
        {0.13, 0.76, 0.32}, {0.72, 0.78, 0.105}, {0.92, 0.78, 0.16}, {0.81, 0.86, 0.115},
        {0.80, 0.64, 0.16}, {0.92, 0.52, 0.16}, {0.46, 0.055, 0.075}, {0.50, 0.055, 0.075},
        {0.54, 0.055, 0.075}, {0.73, 0.95, 0.075}, {0.42, 0.055, 0.075}, {0.58, 0.055, 0.075},
        {0.80, 0.96, 0.075}, {0.92, 0.36, 0.12},
    };

    private final File file;
    private JSONObject all;

    Touch(Context context) {
        file = file(context);
        JSONObject read = null;
        try {
            read = new JSONObject(new String(
                    Files.readAllBytes(file.toPath()), StandardCharsets.UTF_8));
        } catch (IOException | JSONException e) {
            // None yet, or half a file: the game's defaults.
        }
        all = read != null ? read : new JSONObject();
    }

    static File file(Context context) {
        return new File(context.getFilesDir(), FILE);
    }

    boolean on(String name, boolean usual) {
        return all.optBoolean(name, usual);
    }

    float number(String name) {
        return (float) all.optDouble(name, 1);
    }

    int mode() {
        for (int i = 0; i < MODES.length; i++) {
            if (MODES[i].equals(all.optString("mode"))) {
                return i;
            }
        }
        return 0;
    }

    /** Whether attack and use have buttons and act on the crosshair. */
    boolean crosshair() {
        return mode() == 0 || mode() == 2 && on("split_controls", false);
    }

    void set(String name, Object value) {
        put(all, name, value);
        save();
    }

    void reset() {
        all = new JSONObject();
        save();
    }

    private static void put(JSONObject to, String name, Object value) {
        try {
            to.put(name, value);
        } catch (JSONException e) {
            throw new IllegalArgumentException(e);
        }
    }

    void save() {
        File half = new File(file.getPath() + ".tmp");
        try {
            Files.write(half.toPath(), all.toString().getBytes(StandardCharsets.UTF_8));
            Files.move(half.toPath(), file.toPath(), StandardCopyOption.REPLACE_EXISTING);
        } catch (IOException e) {
            throw new IllegalStateException(e);
        }
    }

    // Where the controls are.

    static JSONObject place(double x, double y, double size) {
        JSONObject place = new JSONObject();
        JSONArray center = new JSONArray();
        try {
            center.put(x).put(y);
        } catch (JSONException e) {
            throw new IllegalArgumentException(e);
        }
        put(place, "center", center);
        put(place, "size", size);
        put(place, "opacity", 0.65);
        return place;
    }

    static double x(JSONObject place) {
        return place.optJSONArray("center").optDouble(0);
    }

    static double y(JSONObject place) {
        return place.optJSONArray("center").optDouble(1);
    }

    static void move(JSONObject place, double x, double y) {
        put(place, "center", place(x, y, 0).optJSONArray("center"));
    }

    private static JSONArray usualRow(int mode) {
        JSONArray row = new JSONArray();
        for (int i = 0; i < CONTROLS; i++) {
            double[] at = PLACES[i];
            if (mode == 2 && i == SNEAK) {
                at = new double[] {0.13, 0.76, 0.10};
            } else if (mode == 2 && i == JUMP) {
                at = new double[] {0.90, 0.78, 0.14};
            }
            row.put(place(at[0], at[1], at[2]));
        }
        return row;
    }

    /** The control's place with the current mode, to be changed and {@link #save}d. */
    JSONObject place(int control) {
        JSONArray layouts = all.optJSONArray("layouts");
        if (layouts == null || layouts.length() != MODES.length) {
            layouts = new JSONArray();
            for (int i = 0; i < MODES.length; i++) {
                layouts.put(usualRow(i));
            }
            put(all, "layouts", layouts);
        }
        return layouts.optJSONArray(mode()).optJSONObject(control);
    }

    /** Back to the places the game comes with, for the current mode. */
    void resetPlaces() {
        place(MOVE);
        try {
            all.optJSONArray("layouts").put(mode(), usualRow(mode()));
        } catch (JSONException e) {
            throw new IllegalArgumentException(e);
        }
        save();
    }

    int visibility(int control) {
        JSONArray each = all.optJSONArray("button_visibility");
        return each == null ? FOLLOW : each.optInt(control);
    }

    void show(int control, int visibility) {
        JSONArray each = new JSONArray();
        for (int i = 0; i < CONTROLS; i++) {
            each.put(i == control ? visibility : visibility(i));
        }
        set("button_visibility", each);
    }

    boolean visible(int control) {
        int chosen = visibility(control);
        if (chosen != FOLLOW) {
            return chosen == SHOWN;
        }
        switch (control) {
            case OFFHAND:
                return on("offhand_button", false);
            case SHIELD:
                return on("shield_button", true) && !visible(USE);
            case ATTACK:
            case USE:
                return crosshair();
            case SPRINT:
                return on("sprint_button", true) && mode() != 2
                        && !on("sprint_with_joystick", false);
            default:
                return true;
        }
    }

    // The player's own buttons.

    JSONArray buttons() {
        JSONArray own = all.optJSONArray("custom_buttons");
        if (own == null) {
            own = new JSONArray();
            put(all, "custom_buttons", own);
        }
        return own;
    }

    /** {@code key}: {@code key.keyboard.z}, or {@code action:key.drop}. */
    void add(String key) {
        int index = buttons().length();
        JSONArray layouts = new JSONArray();
        for (int i = 0; i < MODES.length; i++) {
            layouts.put(place(0.68 + index % 3 * 0.1, 0.35 + index / 3 % 3 * 0.12, 0.105));
        }
        JSONObject button = new JSONObject();
        put(button, "key", key);
        put(button, "layouts", layouts);
        buttons().put(button);
        save();
    }

    JSONObject buttonPlace(int button) {
        return buttons().optJSONObject(button).optJSONArray("layouts").optJSONObject(mode());
    }
}
