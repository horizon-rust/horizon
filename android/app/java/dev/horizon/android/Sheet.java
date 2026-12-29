package dev.horizon.android;

import android.app.Dialog;
import android.graphics.drawable.ColorDrawable;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowManager;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import java.util.function.Consumer;

/** A sheet that comes up from the bottom: a title, what is put in it, Back or a tap to close. */
final class Sheet {
    final LinearLayout body;
    private final Ui ui;
    private final Dialog dialog;
    private final LinearLayout frame;

    Sheet(Ui ui, CharSequence title, CharSequence note) {
        this.ui = ui;
        dialog = new Dialog(ui.activity, R.style.Sheet);
        body = ui.column(12);
        body.setPadding(ui.dp(20), ui.dp(22), ui.dp(20), ui.dp(20));
        body.addView(ui.heading(title));
        if (note != null) {
            body.addView(ui.text(note, 14, 70));
        }
        ScrollView scroll = new ScrollView(ui.activity);
        scroll.setVerticalScrollBarEnabled(false);
        scroll.addView(body);
        frame = ui.column(0);
        frame.setBackground(ui.round(Ui.SHEET, 28));
        Pictures.round(frame, ui.dp(28));
        // The buttons keep their place when the text is long.
        frame.addView(scroll, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        LinearLayout around = ui.column(0);
        around.setPadding(ui.dp(8), ui.dp(8), ui.dp(8), ui.dp(8));
        around.setGravity(Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
        around.setOnClickListener(v -> close());
        frame.setClickable(true);
        around.addView(frame, new LinearLayout.LayoutParams(
                Math.min(ui.dp(560), ui.activity.getResources().getDisplayMetrics().widthPixels
                        - ui.dp(16)), ViewGroup.LayoutParams.WRAP_CONTENT));
        around.setFitsSystemWindows(true);
        dialog.setContentView(around);
        Window window = dialog.getWindow();
        window.setBackgroundDrawable(new ColorDrawable(0));
        window.setLayout(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT);
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
    }

    Sheet add(View view) {
        body.addView(view);
        return this;
    }

    /** A menu row that closes the sheet and does something. */
    Sheet action(int icon, CharSequence name, boolean danger, Runnable pressed) {
        LinearLayout row = ui.row(14);
        row.setPadding(ui.dp(14), 0, ui.dp(14), 0);
        int ink = danger ? Ui.DANGER : Ui.white(100);
        if (icon != 0) {
            row.addView(ui.icon(icon, 20, ink));
        } else {
            row.addView(ui.size(new View(ui.activity), 20, 20));
        }
        android.widget.TextView label = ui.strong(name, 15, 100);
        label.setTextColor(ink);
        row.addView(label);
        ui.pressable(row, Ui.white(5), Ui.ROW, () -> {
            close();
            pressed.run();
        });
        ui.size(row, ViewGroup.LayoutParams.MATCH_PARENT, 50);
        return add(row);
    }

    /** Keeps it open until {@link #close}: Back and a tap beside it do nothing. */
    Sheet lock() {
        dialog.setCancelable(false);
        ((View) frame.getParent()).setOnClickListener(null);
        return this;
    }

    Sheet show() {
        dialog.show();
        return this;
    }

    void close() {
        dialog.dismiss();
    }

    /** Asks before something is deleted. */
    static void confirm(Ui ui, CharSequence title, CharSequence note, int action, Runnable yes) {
        Sheet sheet = new Sheet(ui, title, note);
        sheet.buttons(ui.danger(R.drawable.glass_delete_02, ui.activity.getString(action), () -> {
            sheet.close();
            yes.run();
        }));
        sheet.show();
    }

    /** Asks for one line of text. */
    static void ask(Ui ui, int title, int hint, String value, int action, Consumer<String> done) {
        Sheet sheet = new Sheet(ui, ui.activity.getString(title), null);
        EditText field = ui.field(ui.activity.getString(hint));
        field.setText(value);
        field.setSelection(field.length());
        sheet.add(field);
        sheet.buttons(ui.solid(0, ui.activity.getString(action), () -> {
            String text = field.getText().toString().trim();
            if (!text.isEmpty()) {
                sheet.close();
                done.accept(text);
            }
        }));
        sheet.show();
    }

    /** Cancel, or {@code other}, on the left, {@code main} on the right. They stay in sight. */
    void buttons(View main) {
        buttons(main, R.string.cancel, this::close);
    }

    void buttons(View main, int other, Runnable pressed) {
        LinearLayout row = ui.row(10);
        row.setGravity(Gravity.END | Gravity.CENTER_VERTICAL);
        row.addView(ui.quiet(0, ui.activity.getString(other), pressed));
        row.addView(main);
        row.setPadding(ui.dp(20), ui.dp(12), ui.dp(20), ui.dp(16));
        frame.addView(Ui.wide(row));
    }
}
