package dev.horizon.android;

import android.graphics.Typeface;
import android.text.SpannableStringBuilder;
import android.text.Spanned;
import android.text.style.BulletSpan;
import android.text.style.RelativeSizeSpan;
import android.text.style.StyleSpan;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/**
 * A mod page's text to read: headings, lists and bold. Pictures and HTML are left out, and a link
 * is its words: the page itself is one tap away.
 */
final class Markdown {
    private static final Pattern BOLD = Pattern.compile("(\\*\\*|__)(?=\\S)(.+?)\\1");

    private Markdown() {}

    static CharSequence read(String text) {
        SpannableStringBuilder out = new SpannableStringBuilder();
        String plain = text.replace("\r", "")
                .replaceAll("(?s)<!--.*?-->", "")
                .replaceAll("(?i)<br */?>\n?", "  \n")
                .replaceAll("</?[a-zA-Z][^>\n]*>", "")
                .replaceAll("!\\[[^\\]\n]*\\]\\([^)\n]*\\)", "")
                .replaceAll("\\[([^\\]\n]*)\\]\\([^)\n]*\\)", "$1")
                .replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">")
                .replace("&amp;", "&").replace("`", "");
        boolean blank = true;
        boolean broken = false;
        for (String raw : plain.split("\n")) {
            String line = raw.trim();
            if (line.isEmpty() || line.matches("([-*_=] ?){3,}")) {
                blank = true;
                continue;
            }
            Matcher heading = Pattern.compile("(#{1,6}) +(.*?)#*").matcher(line);
            Matcher item = Pattern.compile("[-*+] +(.*)").matcher(line);
            boolean isHeading = heading.matches();
            boolean isItem = item.matches();
            if (line.matches("#+")) {
                continue;
            }
            // A line break inside a paragraph is only where its author's editor wrapped it, unless
            // two spaces end the line before.
            boolean goesOn = !blank && !isHeading && !isItem && !broken;
            if (out.length() > 0) {
                out.append(goesOn ? " " : blank || isHeading ? "\n\n" : "\n");
            }
            blank = isHeading;
            broken = raw.endsWith("  ");
            int from = out.length();
            words(out, isHeading ? heading.group(2) : isItem ? item.group(1) : line);
            if (isHeading) {
                span(out, new StyleSpan(Typeface.BOLD), from);
                span(out, new RelativeSizeSpan(1.2f), from);
            } else if (isItem) {
                span(out, new BulletSpan(20), from);
            }
        }
        return out;
    }

    private static void words(SpannableStringBuilder out, String line) {
        Matcher bold = BOLD.matcher(line);
        int at = 0;
        while (bold.find()) {
            out.append(line, at, bold.start());
            int from = out.length();
            out.append(bold.group(2));
            span(out, new StyleSpan(Typeface.BOLD), from);
            at = bold.end();
        }
        out.append(line, at, line.length());
    }

    private static void span(SpannableStringBuilder out, Object what, int from) {
        out.setSpan(what, from, out.length(), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
    }
}
