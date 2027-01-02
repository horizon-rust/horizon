package dev.horizon.android;

import android.content.Context;
import android.text.Editable;
import android.text.InputType;
import android.text.Selection;
import android.text.SpannableStringBuilder;
import android.view.KeyEvent;
import android.view.View;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;

/**
 * The text box the phone's keyboard types into. It isn't seen: the game draws its own, and gets
 * each change as so many backspaces and the text after them. So the keyboard can suggest, correct
 * and swipe words, and type what no key stands for.
 */
final class Typing extends View {
    interface Into {
        void typed(int back, String text);

        void enter();
    }

    private final Into into;
    private final InputMethodManager keyboards;
    private final Editable text = new SpannableStringBuilder();
    /** What the game has of {@link #text}. */
    private String sent = "";

    Typing(Context context, Into into) {
        super(context);
        this.into = into;
        keyboards = context.getSystemService(InputMethodManager.class);
        setFocusable(true);
        setFocusableInTouchMode(true);
    }

    /** Brings the keyboard up for a text box, or puts it away. */
    void show(boolean shown) {
        clear();
        if (!shown) {
            keyboards.hideSoftInputFromWindow(getWindowToken(), 0);
            clearFocus();
            return;
        }
        requestFocus();
        // Once the focus has settled: the keyboard comes for the view that has it.
        post(() -> {
            keyboards.restartInput(this);
            keyboards.showSoftInput(this, 0);
        });
    }

    private void clear() {
        text.clear();
        text.clearSpans();
        Selection.setSelection(text, 0);
        sent = "";
    }

    private void enter() {
        into.enter();
        clear();
        keyboards.restartInput(this);
    }

    /** Sends the game what changed. */
    private void changed() {
        String now = text.toString();
        int same = same(sent, now);
        int back = sent.codePointCount(same, sent.length());
        if (back > 0 || same < now.length()) {
            into.typed(back, now.substring(same));
        }
        sent = now;
        keyboards.updateSelection(this, Selection.getSelectionStart(text),
                Selection.getSelectionEnd(text), BaseInputConnection.getComposingSpanStart(text),
                BaseInputConnection.getComposingSpanEnd(text));
    }

    /** How much both start with, in whole characters: an emoji is two of Java's. */
    static int same(String a, String b) {
        int at = 0;
        while (at < a.length() && at < b.length() && a.charAt(at) == b.charAt(at)) {
            at++;
        }
        return at > 0 && Character.isHighSurrogate(a.charAt(at - 1)) ? at - 1 : at;
    }

    @Override
    public boolean onCheckIsTextEditor() {
        return true;
    }

    @Override
    public InputConnection onCreateInputConnection(EditorInfo about) {
        // Without automatic corrections, which would make words of commands and names.
        about.inputType = InputType.TYPE_CLASS_TEXT;
        about.imeOptions = EditorInfo.IME_ACTION_SEND | EditorInfo.IME_FLAG_NO_FULLSCREEN
                | EditorInfo.IME_FLAG_NO_EXTRACT_UI;
        about.initialSelStart = Selection.getSelectionStart(text);
        about.initialSelEnd = Selection.getSelectionEnd(text);
        return new Connection();
    }

    private final class Connection extends BaseInputConnection {
        Connection() {
            super(Typing.this, true);
        }

        @Override
        public Editable getEditable() {
            return text;
        }

        @Override
        public boolean commitText(CharSequence typed, int cursor) {
            if (typed.toString().equals("\n")) {
                enter();
                return true;
            }
            super.commitText(line(typed), cursor);
            changed();
            return true;
        }

        @Override
        public boolean setComposingText(CharSequence typed, int cursor) {
            super.setComposingText(line(typed), cursor);
            changed();
            return true;
        }

        /** The game's boxes hold one line. */
        private String line(CharSequence typed) {
            return typed.toString().replaceAll("[\\r\\n]+", " ");
        }

        @Override
        public boolean finishComposingText() {
            super.finishComposingText();
            changed();
            return true;
        }

        @Override
        public boolean deleteSurroundingText(int before, int after) {
            return delete(before, () -> super.deleteSurroundingText(before, after));
        }

        @Override
        public boolean deleteSurroundingTextInCodePoints(int before, int after) {
            return delete(before, () -> super.deleteSurroundingTextInCodePoints(before, after));
        }

        /** What the game's box had before the keyboard came isn't in this one. */
        private boolean delete(int before, Runnable here) {
            if (text.length() == 0) {
                into.typed(before, "");
            } else {
                here.run();
                changed();
            }
            return true;
        }

        @Override
        public boolean performEditorAction(int action) {
            enter();
            return true;
        }

        @Override
        public boolean sendKeyEvent(KeyEvent event) {
            if (event.getAction() != KeyEvent.ACTION_DOWN) {
                return true;
            }
            switch (event.getKeyCode()) {
                case KeyEvent.KEYCODE_DEL:
                    if (Selection.getSelectionStart(text) != Selection.getSelectionEnd(text)) {
                        return commitText("", 1);
                    }
                    return deleteSurroundingTextInCodePoints(1, 0);
                case KeyEvent.KEYCODE_ENTER:
                case KeyEvent.KEYCODE_NUMPAD_ENTER:
                    enter();
                    return true;
                default:
                    int typed = event.getUnicodeChar();
                    return typed == 0 || commitText(new String(Character.toChars(typed)), 1);
            }
        }
    }
}
