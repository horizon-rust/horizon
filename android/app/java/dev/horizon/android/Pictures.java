package dev.horizon.android;

import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Outline;
import android.os.Handler;
import android.os.Looper;
import android.util.LruCache;
import android.view.View;
import android.view.ViewOutlineProvider;
import android.widget.ImageView;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/** Loads icons and screenshots, from a file or an https address, away from the UI thread. */
final class Pictures {
    /** Larger than any icon should be. */
    private static final int MAX_BYTES = 8 << 20;
    private static final ExecutorService LOADS = Executors.newFixedThreadPool(4);
    private static final Handler UI = new Handler(Looper.getMainLooper());
    private static final LruCache<String, Bitmap> KEPT = new LruCache<String, Bitmap>(24 << 20) {
        @Override
        protected int sizeOf(String key, Bitmap value) {
            return value.getByteCount();
        }
    };

    private Pictures() {}

    /** Shows {@code from} in {@code view}, scaled down to about {@code width} pixels. */
    static void into(ImageView view, String from, int width) {
        String key = width + " " + from;
        view.setTag(key);
        Bitmap kept = KEPT.get(key);
        if (kept != null) {
            show(view, kept);
            return;
        }
        LOADS.execute(() -> {
            Bitmap loaded = load(from, width);
            if (loaded != null) {
                KEPT.put(key, loaded);
                UI.post(() -> {
                    if (key.equals(view.getTag())) {
                        show(view, loaded);
                    }
                });
            }
        });
    }

    private static void show(ImageView view, Bitmap bitmap) {
        view.setImageTintList(null);
        view.setPadding(0, 0, 0, 0);
        view.setScaleType(ImageView.ScaleType.CENTER_CROP);
        view.setImageBitmap(bitmap);
    }

    private static Bitmap load(String from, int width) {
        try {
            byte[] bytes = from.startsWith("https://") ? fetch(from)
                    : Files.readAllBytes(Paths.get(from));
            BitmapFactory.Options options = new BitmapFactory.Options();
            options.inJustDecodeBounds = true;
            BitmapFactory.decodeByteArray(bytes, 0, bytes.length, options);
            options.inSampleSize = Integer.highestOneBit(Math.max(options.outWidth / width, 1));
            options.inJustDecodeBounds = false;
            return BitmapFactory.decodeByteArray(bytes, 0, bytes.length, options);
        } catch (IOException | RuntimeException e) {
            return null; // The placeholder stays.
        }
    }

    private static byte[] fetch(String url) throws IOException {
        HttpURLConnection connection = (HttpURLConnection) new URL(url).openConnection();
        connection.setConnectTimeout(15_000);
        connection.setReadTimeout(15_000);
        try (InputStream in = connection.getInputStream()) {
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] buffer = new byte[16 << 10];
            for (int n; (n = in.read(buffer)) >= 0; ) {
                out.write(buffer, 0, n);
                if (out.size() > MAX_BYTES) {
                    throw new IOException("too large");
                }
            }
            return out.toByteArray();
        } finally {
            connection.disconnect();
        }
    }

    static void round(View view, int radius) {
        view.setOutlineProvider(new ViewOutlineProvider() {
            @Override
            public void getOutline(View v, Outline outline) {
                outline.setRoundRect(0, 0, v.getWidth(), v.getHeight(), radius);
            }
        });
        view.setClipToOutline(true);
    }
}
