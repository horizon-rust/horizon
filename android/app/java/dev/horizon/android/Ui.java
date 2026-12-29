package dev.horizon.android;

import android.app.Activity;
import android.content.SharedPreferences;
import android.content.res.ColorStateList;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

/**
 * The glass look's parts (docs/design-system.md, "Glass"; launcher/src/glass_ui.rs), at the
 * desktop's sizes and colours, with touch targets no smaller than 44 dp.
 */
final class Ui {
    /** The desktop's accents and their colours (launcher/src/themes.rs). */
    static final String[] ACCENTS = {"violet", "blue", "teal", "green", "amber", "red", "pink"};
    static final int[] SWATCHES = {
        0xff6b4bff, 0xff2563eb, 0xff0f766e, 0xff15803d, 0xffc2410c, 0xffdc2626, 0xffbe185d,
    };
    /** The accent, and its lighter shade for icons and small text ({@link #accent}). */
    static int ACCENT = SWATCHES[0];
    static int ACCENT_SOFT = soft(SWATCHES[0]);
    static final int ON_LIGHT = 0xff100a1f;
    static final int LIVE = 0xff4ade80;
    static final int WARN = 0xfff2c46b;
    static final int DANGER = 0xffff8a8a;
    /** The desktop's panels as they look over the scene: all but opaque, so text stays easy to read. */
    private static final int PLATE = 0xe62c2840;

    /** A sheet over the page: the plate as it looks over the night sky. */
    static final int SHEET = 0xff282439;

    static final int PANEL = 20;
    static final int LARGE = 14;
    static final int ROW = 12;
    static final int CONTROL = 10;

    final Activity activity;
    final SceneView scene;
    private final float density;
    private final Typeface regular;
    private final Typeface medium;
    private final Typeface semibold;
    private final Typeface display;
    private final Typeface heading;

    Ui(Activity activity, SceneView scene) {
        this.activity = activity;
        this.scene = scene;
        accent(look(activity).getString("accent", ACCENTS[0]));
        if (scene != null) {
            scene.picture(look(activity).getString("background", ""));
        }
        density = activity.getResources().getDisplayMetrics().density;
        regular = activity.getResources().getFont(R.font.geist_regular);
        medium = activity.getResources().getFont(R.font.geist_medium);
        semibold = activity.getResources().getFont(R.font.geist_semibold);
        display = activity.getResources().getFont(R.font.bricolage_display);
        heading = activity.getResources().getFont(R.font.bricolage_heading);
    }

    private static SharedPreferences look(Activity activity) {
        return activity.getSharedPreferences("look", Activity.MODE_PRIVATE);
    }

    /** Wears the accent named so from now on, and says whether that changes anything. */
    boolean keepAccent(String name) {
        look(activity).edit().putString("accent", name).apply();
        int before = ACCENT;
        accent(name);
        return ACCENT != before;
    }

    /** Shows the player's picture behind the pages; empty for the scene. */
    void keepBackground(String path) {
        look(activity).edit().putString("background", path).apply();
        scene.picture(path);
    }

    private static void accent(String name) {
        int at = java.util.Arrays.asList(ACCENTS).indexOf(name);
        ACCENT = SWATCHES[Math.max(at, 0)];
        ACCENT_SOFT = soft(ACCENT);
    }

    /** {@code color-mix(in oklab, accent 52%, white)}, as crates/horizon-theme/src/glass.rs. */
    static int soft(int accent) {
        double[] c = new double[3];
        for (int i = 0; i < 3; i++) {
            double v = (accent >> (16 - 8 * i) & 255) / 255.0;
            c[i] = v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
        }
        double l = Math.cbrt(0.4122214708 * c[0] + 0.5363325363 * c[1] + 0.0514459929 * c[2]);
        double m = Math.cbrt(0.2119034982 * c[0] + 0.6806995451 * c[1] + 0.1073969566 * c[2]);
        double s = Math.cbrt(0.0883024619 * c[0] + 0.2817188376 * c[1] + 0.6299787005 * c[2]);
        // White is 1 in each, and the mix is linear in these as in oklab.
        l = Math.pow(l * 0.52 + 0.48, 3);
        m = Math.pow(m * 0.52 + 0.48, 3);
        s = Math.pow(s * 0.52 + 0.48, 3);
        double[] out = {
            4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
            -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
            -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
        };
        int mixed = 0xff;
        for (double v : out) {
            v = Math.max(0, Math.min(1, v));
            v = v <= 0.0031308 ? v * 12.92 : 1.055 * Math.pow(v, 1 / 2.4) - 0.055;
            mixed = mixed << 8 | (int) Math.round(v * 255);
        }
        return mixed;
    }

    /** {@code color} at 71 % of its light. */
    private static int darker(int color) {
        int out = 0xff;
        for (int shift = 16; shift >= 0; shift -= 8) {
            out = out << 8 | Math.round((color >> shift & 255) * 0.71f);
        }
        return out;
    }

    int dp(float v) {
        return Math.round(v * density);
    }

    /** White at {@code percent} opacity: the look's text and fills. */
    static int white(int percent) {
        return Math.round(percent * 2.55f) << 24 | 0xffffff;
    }

    // Text.

    TextView text(CharSequence s, float size, int percent) {
        return type(s, regular, size, white(percent));
    }

    TextView strong(CharSequence s, float size, int percent) {
        return type(s, semibold, size, white(percent));
    }

    TextView title(CharSequence s) {
        return type(s, display, 34, white(100));
    }

    TextView heading(CharSequence s) {
        return type(s, heading, 20, white(100));
    }

    private TextView type(CharSequence s, Typeface face, float size, int color) {
        TextView v = new TextView(activity);
        v.setText(s);
        v.setTypeface(face);
        v.setTextSize(size);
        v.setTextColor(color);
        v.setIncludeFontPadding(false);
        v.setLineSpacing(0, 1.15f);
        // Live numbers must not move the words beside them.
        v.setFontFeatureSettings("tnum");
        return v;
    }

    static TextView oneLine(TextView v) {
        v.setSingleLine(true);
        v.setEllipsize(TextUtils.TruncateAt.END);
        return v;
    }

    // Boxes.

    LinearLayout column(int gap) {
        return stack(LinearLayout.VERTICAL, gap);
    }

    LinearLayout row(int gap) {
        LinearLayout row = stack(LinearLayout.HORIZONTAL, gap);
        row.setGravity(Gravity.CENTER_VERTICAL);
        return row;
    }

    private LinearLayout stack(int orientation, int gap) {
        LinearLayout box = new LinearLayout(activity);
        box.setOrientation(orientation);
        GradientDrawable space = new GradientDrawable();
        space.setSize(dp(gap), dp(gap));
        box.setDividerDrawable(space);
        box.setShowDividers(LinearLayout.SHOW_DIVIDER_MIDDLE);
        return box;
    }

    /** A frosted panel around what is put in it. */
    LinearLayout card(int gap) {
        LinearLayout card = column(gap);
        card.setBackground(new Plate(scene, card, dp(PANEL), PLATE));
        card.setPadding(dp(16), dp(16), dp(16), dp(16));
        return card;
    }

    void plate(View view, int radius) {
        view.setBackground(new Plate(scene, view, dp(radius), PLATE));
    }

    Drawable round(int color, int radius) {
        GradientDrawable d = new GradientDrawable();
        d.setColor(color);
        d.setCornerRadius(dp(radius));
        return d;
    }

    /** Lets {@code view} be pressed: its fill lights up under the finger. */
    <V extends View> V pressable(V view, int color, int radius, Runnable pressed) {
        view.setBackground(new RippleDrawable(ColorStateList.valueOf(white(16)),
                round(color, radius), round(0xffffffff, radius)));
        view.setOnClickListener(v -> pressed.run());
        view.setFocusable(true);
        return view;
    }

    static <V extends View> V grow(V view) {
        view.setLayoutParams(new LinearLayout.LayoutParams(0,
                ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        return view;
    }

    static <V extends View> V wide(V view) {
        view.setLayoutParams(new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT));
        return view;
    }

    <V extends View> V size(V view, int width, int height) {
        view.setLayoutParams(new LinearLayout.LayoutParams(width < 0 ? width : dp(width),
                height < 0 ? height : dp(height)));
        return view;
    }

    // Controls.

    ImageView icon(int drawable, int size, int color) {
        ImageView v = new ImageView(activity);
        v.setImageResource(drawable);
        v.setImageTintList(ColorStateList.valueOf(color));
        return size(v, size, size);
    }

    /** The main action: the accent, 52 dp high. */
    LinearLayout primary(int drawable, CharSequence label, Runnable pressed) {
        LinearLayout b = button(drawable, label, 16, 52, LARGE, ACCENT, 0xffffffff, pressed);
        // Darker towards the far end, as on the desktop.
        GradientDrawable fill = new GradientDrawable(GradientDrawable.Orientation.TL_BR,
                new int[] {ACCENT, darker(ACCENT)});
        fill.setCornerRadius(dp(LARGE));
        b.setBackground(new RippleDrawable(ColorStateList.valueOf(white(16)), fill, null));
        return b;
    }

    /** A white button: the one to press in a card or dialog. */
    LinearLayout solid(int drawable, CharSequence label, Runnable pressed) {
        return button(drawable, label, 14, 44, CONTROL, 0xffffffff, ON_LIGHT, pressed);
    }

    LinearLayout quiet(int drawable, CharSequence label, Runnable pressed) {
        return button(drawable, label, 14, 44, CONTROL, white(8), white(100), pressed);
    }

    LinearLayout danger(int drawable, CharSequence label, Runnable pressed) {
        return button(drawable, label, 14, 44, CONTROL, 0x1fff6b6b, DANGER, pressed);
    }

    private LinearLayout button(int drawable, CharSequence label, float text, int height,
            int radius, int fill, int ink, Runnable pressed) {
        LinearLayout b = row(8);
        b.setGravity(Gravity.CENTER);
        b.setPadding(dp(16), 0, dp(16), 0);
        if (drawable != 0) {
            b.addView(icon(drawable, 18, ink));
        }
        b.addView(oneLine(type(label, semibold, text, ink)));
        b.setContentDescription(label);
        pressable(b, fill, radius, pressed);
        return size(b, ViewGroup.LayoutParams.WRAP_CONTENT, height);
    }

    /** A 44 dp icon alone; {@code label} is what a screen reader says. */
    FrameLayout iconButton(int drawable, CharSequence label, Runnable pressed) {
        FrameLayout b = new FrameLayout(activity);
        ImageView v = icon(drawable, 20, white(80));
        b.addView(v, new FrameLayout.LayoutParams(dp(20), dp(20), Gravity.CENTER));
        b.setContentDescription(label);
        pressable(b, 0, CONTROL, pressed);
        return size(b, 44, 44);
    }

    /** A list row: something on the left, a name over a note, something on the right. */
    LinearLayout listRow(View left, CharSequence name, CharSequence note, View right,
            Runnable pressed) {
        return listRow(left, name, note, null, right, pressed);
    }

    LinearLayout listRow(View left, CharSequence name, CharSequence note, CharSequence small,
            View right, Runnable pressed) {
        LinearLayout r = row(12);
        r.setPadding(dp(12), dp(10), dp(right == null ? 12 : 4), dp(10));
        r.setMinimumHeight(dp(60));
        if (left != null) {
            r.addView(left);
        }
        LinearLayout words = column(3);
        words.addView(oneLine(strong(name, 14.5f, 100)));
        if (note != null && note.length() > 0) {
            TextView under = text(note, 13, 60);
            under.setMaxLines(2);
            under.setEllipsize(TextUtils.TruncateAt.END);
            words.addView(under);
        }
        if (small != null) {
            words.addView(oneLine(text(small, 12, 45)));
        }
        r.addView(grow(words));
        if (right != null) {
            r.addView(right);
        }
        if (pressed != null) {
            pressable(r, white(5), ROW, pressed);
        } else {
            r.setBackground(round(white(5), ROW));
        }
        return wide(r);
    }

    TextView dotted(CharSequence label, int color) {
        TextView v = type(label, medium, 12, color);
        v.setPadding(dp(8), dp(4), dp(8), dp(4));
        v.setBackground(round(color & 0xffffff | 0x24000000, 8));
        return oneLine(v);
    }

    /** The desktop's switch: 44 × 26, the accent when on. */
    View toggle(boolean on, CharSequence label, Runnable pressed) {
        FrameLayout hit = new FrameLayout(activity);
        FrameLayout track = new FrameLayout(activity);
        track.setBackground(round(on ? ACCENT : white(14), 13));
        View knob = new View(activity);
        knob.setBackground(round(0xffffffff, 10));
        FrameLayout.LayoutParams at = new FrameLayout.LayoutParams(dp(20), dp(20),
                Gravity.CENTER_VERTICAL | (on ? Gravity.END : Gravity.START));
        at.setMargins(dp(3), 0, dp(3), 0);
        track.addView(knob, at);
        hit.addView(track, new FrameLayout.LayoutParams(dp(44), dp(26), Gravity.CENTER));
        hit.setContentDescription(label);
        hit.setOnClickListener(v -> pressed.run());
        hit.setAccessibilityDelegate(new View.AccessibilityDelegate() {
            @Override
            public void onInitializeAccessibilityNodeInfo(View host,
                    android.view.accessibility.AccessibilityNodeInfo info) {
                super.onInitializeAccessibilityNodeInfo(host, info);
                info.setClassName("android.widget.Switch");
                info.setCheckable(true);
                info.setChecked(on);
            }
        });
        return size(hit, 56, 44);
    }

    EditText field(CharSequence hint) {
        EditText f = new EditText(activity);
        f.setHint(hint);
        f.setHintTextColor(white(40));
        f.setTextColor(white(100));
        f.setTypeface(regular);
        f.setTextSize(15);
        f.setSingleLine(true);
        f.setBackground(round(white(7), ROW));
        f.setPadding(dp(14), 0, dp(14), 0);
        f.setMinHeight(dp(46));
        return wide(f);
    }

    /** A thin bar, {@code thousandths} full. */
    View bar(int thousandths) {
        LinearLayout track = new LinearLayout(activity);
        track.setBackground(round(white(12), 3));
        View done = new View(activity);
        done.setBackground(round(ACCENT_SOFT, 3));
        track.addView(done, new LinearLayout.LayoutParams(0, dp(6), thousandths));
        track.addView(new View(activity),
                new LinearLayout.LayoutParams(0, dp(6), 1000 - thousandths));
        return wide(track);
    }
}
