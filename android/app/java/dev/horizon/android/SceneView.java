package dev.horizon.android;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Rect;
import android.graphics.RectF;
import android.view.View;

/**
 * Draws the {@link Scene} behind every page, and keeps a blurred copy of it for the frosted
 * plates ({@link Plate}). It moves a few times a second, and only while the app is on screen.
 */
final class SceneView extends View {
    /** The clouds move a texel a second or so: more frames would show nothing new. */
    private static final int FRAME_MILLIS = 125;
    /** dp per texel of the smooth sky, and of the plates' blurred picture. */
    private static final int SKY_TEXEL = 4;
    private static final int BLUR_TEXEL = 6;

    /** Over a picture of any colour, so that the white text on it can be read. */
    private static final int SHADE = 0x80000000;

    private final float density;
    private final Paint smooth = new Paint(Paint.FILTER_BITMAP_FLAG);
    private final Paint sharp = new Paint();
    private final Paint star = new Paint();
    private final Rect from = new Rect();
    private final RectF to = new RectF();
    private Scene scene;
    private Bitmap sky;
    private Bitmap land;
    private Bitmap moving;
    private Bitmap blurred;
    private int[] texels;
    /** The views on screen that have a {@link Plate}. */
    final java.util.Set<View> plates = new java.util.HashSet<>();
    /** The player's own picture, shown in the scene's place, and its file. */
    private Bitmap picture;
    private String file = "";
    private final long started = System.nanoTime();

    SceneView(Context context) {
        super(context);
        density = getResources().getDisplayMetrics().density;
    }

    /** The scene blurred for the plates, stretched over this whole view; null before a size. */
    Bitmap blurred() {
        return blurred;
    }

    @Override
    protected void onSizeChanged(int width, int height, int oldWidth, int oldHeight) {
        if (width == 0 || height == 0) {
            return;
        }
        scene = new Scene(width / density, height / density);
        int sw = (int) Math.ceil(scene.width / SKY_TEXEL);
        int sh = (int) Math.ceil(scene.height / SKY_TEXEL);
        sky = Bitmap.createBitmap(scene.sky(sw, sh), sw, sh, Bitmap.Config.ARGB_8888);
        land = Bitmap.createBitmap(scene.land(), scene.w, scene.h, Bitmap.Config.ARGB_8888);
        moving = Bitmap.createBitmap(scene.w, scene.h, Bitmap.Config.ARGB_8888);
        texels = new int[scene.w * scene.h];
        blurred = blur(width, height);
        if (!file.isEmpty()) {
            read(file, width, height);
        }
    }

    /** Shows the picture in {@code path} from now on; empty shows the scene again. */
    void picture(String path) {
        if (path.equals(file)) {
            return;
        }
        file = path;
        if (path.isEmpty()) {
            picture = null;
            if (scene != null) {
                blurred = blur(getWidth(), getHeight());
            }
            all();
        } else if (scene != null) {
            read(path, getWidth(), getHeight());
        }
    }

    private void read(String path, int width, int height) {
        new Thread(() -> {
            BitmapFactory.Options size = new BitmapFactory.Options();
            size.inJustDecodeBounds = true;
            BitmapFactory.decodeFile(path, size);
            BitmapFactory.Options smaller = new BitmapFactory.Options();
            smaller.inSampleSize = Math.max(1,
                    Math.min(size.outWidth / width, size.outHeight / height));
            Bitmap read = BitmapFactory.decodeFile(path, smaller);
            post(() -> {
                // Another was chosen, or the phone was turned, while this one was read.
                if (read == null || !path.equals(file) || width != getWidth()
                        || height != getHeight()) {
                    return;
                }
                picture = read;
                blurred = blur(width, height);
                all();
            });
        }, "picture").start();
    }

    /** Draws the view and the plates, which show parts of it. */
    private void all() {
        invalidate();
        plates.forEach(View::invalidate);
    }

    private Bitmap blur(int width, int height) {
        int w = (int) Math.ceil(scene.width / BLUR_TEXEL);
        int h = (int) Math.ceil(scene.height / BLUR_TEXEL);
        Bitmap small = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888);
        Canvas canvas = new Canvas(small);
        canvas.scale((float) w / width, (float) h / height);
        paint(canvas, width, height, 0);
        int[] pixels = new int[w * h];
        small.getPixels(pixels, 0, w, 0, 0, w, h);
        // Three box passes are close to the desktop's 24 px Gaussian.
        int radius = Math.round(24f / BLUR_TEXEL);
        for (int pass = 0; pass < 3; pass++) {
            box(pixels, w, h, 1, w, radius);
            box(pixels, h, w, w, 1, radius);
        }
        for (int i = 0; i < pixels.length; i++) {
            pixels[i] = saturate(pixels[i]);
        }
        small.setPixels(pixels, 0, w, 0, 0, w, h);
        return small;
    }

    /** Averages each of {@code lines} lines of {@code length} pixels, {@code step} apart. */
    private static void box(int[] pixels, int length, int lines, int step, int next, int radius) {
        int[] line = new int[length];
        int count = 2 * radius + 1;
        for (int n = 0; n < lines; n++) {
            for (int i = 0; i < length; i++) {
                line[i] = pixels[n * next + i * step];
            }
            for (int i = 0; i < length; i++) {
                int r = 0;
                int g = 0;
                int b = 0;
                for (int k = -radius; k <= radius; k++) {
                    int c = line[Math.min(Math.max(i + k, 0), length - 1)];
                    r += (c >> 16) & 255;
                    g += (c >> 8) & 255;
                    b += c & 255;
                }
                pixels[n * next + i * step] =
                        0xff000000 | r / count << 16 | g / count << 8 | b / count;
            }
        }
    }

    /** CSS's {@code saturate(140%)}, as the plates have it. */
    private static int saturate(int c) {
        float r = (c >> 16) & 255;
        float g = (c >> 8) & 255;
        float b = c & 255;
        float grey = 0.213f * r + 0.715f * g + 0.072f * b;
        return 0xff000000 | channel(grey, r) << 16 | channel(grey, g) << 8 | channel(grey, b);
    }

    private static int channel(float grey, float v) {
        return Math.min(Math.max(Math.round(grey + (v - grey) * 1.4f), 0), 255);
    }

    @Override
    protected void onDraw(Canvas canvas) {
        if (scene == null) {
            return;
        }
        paint(canvas, getWidth(), getHeight(), (System.nanoTime() - started) / 1e9);
        if (picture == null && android.animation.ValueAnimator.areAnimatorsEnabled()) {
            postInvalidateDelayed(FRAME_MILLIS);
        }
    }

    private void paint(Canvas canvas, int width, int height, double time) {
        if (picture != null) {
            // Its middle, filling the view.
            float scale = Math.max((float) width / picture.getWidth(),
                    (float) height / picture.getHeight());
            float w = picture.getWidth() * scale;
            float h = picture.getHeight() * scale;
            to.set((width - w) / 2, (height - h) / 2, (width + w) / 2, (height + h) / 2);
            canvas.drawBitmap(picture, null, to, smooth);
            canvas.drawColor(SHADE);
            return;
        }
        layer(canvas, sky, width, height, smooth);
        for (Scene.Star s : scene.stars) {
            double twinkle = 0.7 + 0.3 * Math.sin(time * s.speed + s.phase);
            star.setColor(s.cool ? 0xffd2c8ff : 0xfffff3e4);
            star.setAlpha((int) (255 * Math.min(s.b * twinkle, 1)));
            float x = (float) s.x * density;
            float y = (float) s.y * density;
            float size = (float) s.size * density;
            canvas.drawRect(x, y, x + size, y + size, star);
        }
        scene.moving(time, texels);
        moving.setPixels(texels, 0, scene.w, 0, 0, scene.w, scene.h);
        layer(canvas, moving, width, height, sharp);
        layer(canvas, land, width, height, sharp);
    }

    /** The texel layers are cut at the edge like the desktop's, not squeezed into the view. */
    private void layer(Canvas canvas, Bitmap bitmap, int width, int height, Paint paint) {
        from.set(0, 0, bitmap.getWidth(), bitmap.getHeight());
        if (paint == sharp) {
            float texel = (float) scene.px * density;
            to.set(0, 0, bitmap.getWidth() * texel, bitmap.getHeight() * texel);
        } else {
            to.set(0, 0, width, height);
        }
        canvas.drawBitmap(bitmap, from, to, paint);
    }
}
