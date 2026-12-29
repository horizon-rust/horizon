package dev.horizon.android;

import android.content.Context;
import android.view.View;
import android.view.ViewGroup;

/** Puts its children side by side and goes on in a new line when one is full. */
final class Flow extends ViewGroup {
    private final int gap;

    Flow(Context context, int gap) {
        super(context);
        this.gap = gap;
    }

    @Override
    protected void onMeasure(int width, int height) {
        int most = MeasureSpec.getSize(width);
        measureChildren(MeasureSpec.makeMeasureSpec(most, MeasureSpec.AT_MOST),
                MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED));
        setMeasuredDimension(most, place(most, false));
    }

    @Override
    protected void onLayout(boolean changed, int l, int t, int r, int b) {
        place(r - l, true);
    }

    private int place(int width, boolean lay) {
        int x = 0;
        int y = 0;
        int line = 0;
        for (int i = 0; i < getChildCount(); i++) {
            View child = getChildAt(i);
            if (x > 0 && x + child.getMeasuredWidth() > width) {
                x = 0;
                y += line + gap;
                line = 0;
            }
            if (lay) {
                child.layout(x, y, x + child.getMeasuredWidth(), y + child.getMeasuredHeight());
            }
            x += child.getMeasuredWidth() + gap;
            line = Math.max(line, child.getMeasuredHeight());
        }
        return y + line;
    }
}
