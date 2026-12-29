package dev.horizon.android;

import android.graphics.Bitmap;
import android.graphics.BitmapShader;
import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.PixelFormat;
import android.graphics.RectF;
import android.graphics.Shader;
import android.graphics.drawable.Drawable;
import android.view.View;

/**
 * Frosted glass: the blurred scene behind the view it is the background of, under the look's
 * plate colour. Round corners, no border. A plate that scrolls is drawn again for its new place.
 */
final class Plate extends Drawable {
    private final SceneView scene;
    private final View view;
    private final float radius;
    private final int fill;
    private final Paint frost = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.FILTER_BITMAP_FLAG);
    private final Paint glass = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Matrix matrix = new Matrix();
    private final RectF bounds = new RectF();
    private final int[] at = new int[2];
    private final int[] origin = new int[2];
    private Bitmap shown;

    Plate(SceneView scene, View view, float radius, int fill) {
        this.scene = scene;
        this.view = view;
        this.radius = radius;
        this.fill = fill;
        view.addOnAttachStateChangeListener(new View.OnAttachStateChangeListener() {
            private final android.view.ViewTreeObserver.OnScrollChangedListener moved =
                    view::invalidate;

            @Override
            public void onViewAttachedToWindow(View v) {
                scene.plates.add(v);
                v.getViewTreeObserver().addOnScrollChangedListener(moved);
            }

            @Override
            public void onViewDetachedFromWindow(View v) {
                scene.plates.remove(v);
                v.getViewTreeObserver().removeOnScrollChangedListener(moved);
            }
        });
    }

    @Override
    public void draw(Canvas canvas) {
        bounds.set(getBounds());
        Bitmap blurred = scene.blurred();
        if (blurred != null) {
            if (blurred != shown) {
                shown = blurred;
                frost.setShader(new BitmapShader(blurred, Shader.TileMode.CLAMP,
                        Shader.TileMode.CLAMP));
            }
            view.getLocationInWindow(at);
            scene.getLocationInWindow(origin);
            matrix.setScale((float) scene.getWidth() / blurred.getWidth(),
                    (float) scene.getHeight() / blurred.getHeight());
            matrix.postTranslate(origin[0] - at[0], origin[1] - at[1]);
            frost.getShader().setLocalMatrix(matrix);
            canvas.drawRoundRect(bounds, radius, radius, frost);
        }
        glass.setColor(fill);
        canvas.drawRoundRect(bounds, radius, radius, glass);
    }

    @Override
    public void setAlpha(int alpha) {
        frost.setAlpha(alpha);
    }

    @Override
    public void setColorFilter(ColorFilter filter) {
        frost.setColorFilter(filter);
    }

    @Override
    public int getOpacity() {
        return PixelFormat.TRANSLUCENT;
    }
}
