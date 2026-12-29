package dev.horizon.android;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/**
 * The launcher's pixel sunset, a port of launcher/scenery/src/scene.rs: the same seeds, draws and
 * sums, so a screen shows what a desktop window of its size shows. Pictures are straight ARGB; it
 * draws nothing itself ({@link SceneView} does).
 *
 * <p>Lengths are texels ({@link #px} dp square) except the stars' and the sky's, which are dp.
 */
final class Scene {
    private static final int[] SKY = {
        0x0a0919, 0x0f0c28, 0x151136, 0x1d1444, 0x281850, 0x361b5b, 0x481e66, 0x5d236e, 0x752873,
        0x902f76, 0xab3a75, 0xc64a71, 0xde5f6a, 0xef7c63, 0xf89d62,
    };
    private static final int SKY_STEPS = SKY.length - 4;
    private static final int[] SUN = {
        0xfff5d2, 0xffe4a0, 0xffca78, 0xffac5f, 0xff8c58, 0xfb6c62, 0xee5277,
    };
    private static final int HALO = 0xff8d6a;
    private static final int FOG = 0xe0697c;
    private static final int RIM = 0xffb27c;
    private static final int CLOUD_HIGH = 0x5f2c7c;
    private static final int CLOUD_LOW = 0xc95985;
    private static final int CLOUD_TOP = 0xf3a6bd;
    private static final int MARGIN = 20;
    private static final String[][] TREES = {
        {"..###..", ".#####.", "#######", "#######", ".#####.", "...#...", "...#..."},
        {"..#..", "..#..", ".###.", "..#..", ".###.", "#####", "..#..", "..#.."},
        {".###.", "#####", "#####", "..#..", "..#.."},
    };

    static final class Star {
        double x;
        double y;
        double size;
        double b;
        double phase;
        double speed;
        boolean cool;
    }

    private static final class Cloud {
        double x0;
        int y;
        int w;
        int h;
        /** 1 body, 2 the lit bottom row, 3 the top edge. */
        byte[] mask;
        double speed;
        int body;
        double rimBase;
    }

    private static final class Ridge {
        int[] top;
        int color;
        int rim;
        double rimStrength;
        final List<int[]> trees = new ArrayList<>();
    }

    /** The website's {@code rng}: mulberry32. */
    private static final class Rng {
        private int state;

        Rng(int seed) {
            state = seed;
        }

        double next() {
            state += 0x6d2b79f5;
            int s = state;
            int t = (s ^ (s >>> 15)) * (1 | s);
            t = (t + (t ^ (t >>> 7)) * (61 | t)) ^ t;
            return ((t ^ (t >>> 14)) & 0xffffffffL) / 4294967296.0;
        }
    }

    final double width;
    final double height;
    final double px;
    final int w;
    final int h;
    final List<Star> stars = new ArrayList<>();
    private final int horizon;
    private final int fogTop;
    private final int fogBottom;
    private final int sunX;
    private final int sunY;
    private final int sunR;
    private final double[] glow;
    private final List<Cloud> clouds = new ArrayList<>();
    private final Ridge[] ridges;

    Scene(double width, double height) {
        this.width = width;
        this.height = height;
        double landHeight = clamp(height * 0.3, 180, 320);
        boolean wide = width >= 1024;
        px = clamp(round(width / 340), 3, 6);
        w = (int) Math.ceil(width / px);
        h = (int) Math.ceil(height / px);
        double land = landHeight / px;
        horizon = round(h - land * 0.55);
        sunR = round(land * 0.4 * (wide ? 1.1 : 1));
        sunX = round(w * (wide ? 0.72 : 0.5));
        sunY = round(horizon - sunR * (0.45 + (wide ? 0.1 : 0)));
        fogTop = round(horizon - land * 0.18);
        fogBottom = round(horizon + land * 0.26);
        glow = new double[w];
        for (int x = 0; x < w; x++) {
            double d = (x - sunX) / (w * 0.3);
            glow[x] = Math.exp(-d * d);
        }

        Rng rand = new Rng(7);
        double skyHeight = horizon * px;
        int starCount = round(width * skyHeight / 5200);
        for (int i = 0; i < starCount; i++) {
            Star star = new Star();
            star.x = rand.next() * width;
            star.y = 2 + Math.pow(rand.next(), 1.8) * skyHeight * 0.75;
            star.size = rand.next() < 0.15 ? 1.8 : 1 + rand.next() * 0.4;
            star.b = rand.next() < 0.1 ? 0.8 + rand.next() * 0.2 : 0.25 + rand.next() * 0.4;
            star.phase = rand.next() * Math.PI * 2;
            star.speed = 0.5 + rand.next() * 2;
            rand.next(); // Whether it sparkles: too small to see on a phone, but it is drawn.
            star.cool = rand.next() < 0.35;
            stars.add(star);
        }
        for (int i = 0; i < 3; i++) {
            double cw = (120 + rand.next() * 140) / px;
            double y = horizon - land * (0.45 + rand.next() * 0.25);
            double ch = cw * (0.2 + rand.next() * 0.06);
            addCloud(rand, y, cw, ch, 0.5 + rand.next() * 0.8);
        }
        for (int i = 0; i < 5; i++) {
            double y = horizon - 5 - rand.next() * land * 0.4;
            double cw = w * (0.08 + rand.next() * 0.12);
            double ch = 3 + rand.next() * 3;
            addCloud(rand, y, cw, ch, 1 + rand.next() * 1.6);
        }
        ridges = new Ridge[] {
            ridge(11, horizon, land * 0.3, 2, 170, 0.2, 0x3f1f5c, 0xc45a7f, 1),
            ridge(23, horizon + land * 0.22, land * 0.36, 3, 130, 0.35, 0x25123e, 0x7a3068, 0.8),
            ridge(37, horizon + land * 0.5, land * 0.38, 4, 100, 0.5, 0x100a1f, 0x2c1640, 0.6),
        };
        int cols = w + MARGIN * 2;
        int col = MARGIN + (int) Math.floor(rand.next() * 12);
        while (col < cols - 8) {
            ridges[2].trees.add(new int[] {col, (int) Math.floor(rand.next() * TREES.length)});
            col += 14 + (int) Math.floor(rand.next() * 30);
        }
    }

    private void addCloud(Rng rand, double y, double cw, double ch, double speed) {
        Cloud c = new Cloud();
        double t = clamp((y - horizon * 0.45) / (horizon * 0.55), 0, 1);
        c.x0 = rand.next() * (w + cw);
        c.w = round(cw);
        c.h = round(ch);
        c.y = round(y);
        c.mask = cloudMask(rand, c.w, c.h);
        c.speed = speed;
        double f = Math.pow(clamp(y / horizon, 0, 1), 2.3) * SKY_STEPS;
        int i = (int) Math.floor(f);
        int sky = mix(SKY[i], SKY[Math.min(i + 1, SKY.length - 1)], f - i);
        c.body = mix(sky, mix(CLOUD_HIGH, CLOUD_LOW, t * t), 0.55);
        c.rimBase = 0.15 + t * 0.35;
        clouds.add(c);
    }

    private static byte[] cloudMask(Rng rand, int w, int h) {
        byte[] mask = new byte[Math.max(w * h, 0)];
        lobe(rand, mask, w, h, 0, w);
        if (w > 24 && rand.next() < 0.75) {
            int a = round(w * (0.1 + rand.next() * 0.4));
            lobe(rand, mask, w, h, a, Math.min(w, a + round(w * (0.35 + rand.next() * 0.2))));
        }
        for (int i = 0; i < mask.length; i++) {
            if (mask[i] == 0) {
                continue;
            }
            if (i >= (h - 1) * w) {
                mask[i] = 2;
            } else if (i < w || mask[i - w] == 0) {
                mask[i] = 3;
            }
        }
        return mask;
    }

    private static void lobe(Rng rand, byte[] mask, int w, int h, int left, int right) {
        int y = h;
        while (y > 0 && right - left > 3) {
            for (int k = Math.min(y, 1 + (int) Math.floor(rand.next() * 2)); k > 0; k--) {
                y--;
                Arrays.fill(mask, y * w + left, y * w + right, (byte) 1);
            }
            double span = right - left;
            left += Math.max(1, round(span * (0.06 + rand.next() * 0.2)));
            right -= Math.max(1, round(span * (0.06 + rand.next() * 0.2)));
        }
    }

    private Ridge ridge(int seed, double base, double amp, int block, double feature,
            double valley, int color, int rim, double rimStrength) {
        Rng rng = new Rng(seed);
        float[] lattice = new float[256];
        for (int i = 0; i < lattice.length; i++) {
            lattice[i] = (float) rng.next();
        }
        Ridge ridge = new Ridge();
        ridge.color = color;
        ridge.rim = rim;
        ridge.rimStrength = rimStrength;
        ridge.top = new int[w + MARGIN * 2];
        for (int i = 0; i < ridge.top.length; i += block) {
            double x = (i - MARGIN) + block / 2.0;
            double d = Math.abs(x - sunX) / (w * 0.5);
            double env = valley + (1 - valley) * Math.min(d * d * 1.8, 1);
            double v = clamp((noise(lattice, x * px / feature) - 0.2) / 0.6, 0, 1);
            int y = round((base - amp * env * v) / block) * block;
            Arrays.fill(ridge.top, i, Math.min(i + block, ridge.top.length), y);
        }
        return ridge;
    }

    private static double noise(float[] lattice, double x) {
        double value = 0;
        double amp = 0.5;
        double freq = 1;
        double norm = 0;
        for (int octave = 0; octave < 4; octave++) {
            double p = x * freq;
            double floor = Math.floor(p);
            double s = p - floor;
            long i = (long) floor;
            double a = lattice[(int) (i & 255)];
            double b = lattice[(int) ((i + 1) & 255)];
            value += (a + (b - a) * s * s * (3 - 2 * s)) * amp;
            norm += amp;
            amp *= 0.5;
            freq *= 2.1;
        }
        return value / norm;
    }

    /** The sky with the sun's halo, {@code sw} × {@code sh} samples over the whole scene. */
    int[] sky(int sw, int sh) {
        double[] stops = new double[SKY_STEPS + 1];
        for (int i = 0; i <= SKY_STEPS; i++) {
            stops[i] = Math.pow((double) i / SKY_STEPS, 1 / 2.3);
        }
        int[] out = new int[sw * sh];
        double[] c = new double[3];
        for (int py = 0; py < sh; py++) {
            for (int qx = 0; qx < sw; qx++) {
                skyAt((qx + 0.5) * width / sw, (py + 0.5) * height / sh, stops, c);
                out[py * sw + qx] = 0xff000000 | byteOf(c[0]) << 16 | byteOf(c[1]) << 8
                        | byteOf(c[2]);
            }
        }
        return out;
    }

    private void skyAt(double x, double y, double[] stops, double[] c) {
        double hz = horizon * px;
        double t = clamp(y / hz, 0, 1);
        int i = 0;
        while (i + 1 < SKY_STEPS && t > stops[i + 1]) {
            i++;
        }
        double f = clamp((t - stops[i]) / (stops[i + 1] - stops[i]), 0, 1);
        for (int k = 0; k < 3; k++) {
            c[k] = channel(SKY[i], k) + (channel(SKY[i + 1], k) - channel(SKY[i], k)) * f;
        }
        double ry = hz * 0.32;
        double u = (x - sunX * px) * ry / (width * 0.6);
        double d = Math.sqrt(u * u + (y - hz) * (y - hz)) / ry;
        if (d < 1) {
            gradient(c, new double[] {0, 0.3, 0.65, 1},
                    new int[] {SKY[14], SKY[13], SKY[12], SKY[12]},
                    new double[] {0.9, 0.55, 0.18, 0}, d);
        }
        double fog = fogTop * px;
        if (y >= fog) {
            over(c, FOG, 0.3 * clamp((y - fog) / (hz - fog), 0, 1));
        }
        double r = sunR * 2.4 * px;
        double halo = Math.hypot(x - sunX * px, y - sunY * px) / r;
        if (halo < 1) {
            gradient(c, new double[] {0, 0.45, 1}, new int[] {HALO, HALO, HALO},
                    new double[] {0.475, 0.1425, 0}, halo);
        }
    }

    private static void gradient(double[] c, double[] at, int[] color, double[] alpha, double d) {
        int i = 0;
        while (i + 2 < at.length && d > at[i + 1]) {
            i++;
        }
        double t = clamp((d - at[i]) / (at[i + 1] - at[i]), 0, 1);
        double a = alpha[i] + (alpha[i + 1] - alpha[i]) * t;
        for (int k = 0; k < 3; k++) {
            double v = channel(color[i], k) + (channel(color[i + 1], k) - channel(color[i], k)) * t;
            c[k] = v * a + c[k] * (1 - a);
        }
    }

    private static void over(double[] c, int color, double a) {
        for (int k = 0; k < 3; k++) {
            c[k] = channel(color, k) * a + c[k] * (1 - a);
        }
    }

    /** The clouds and the sun at {@code time} seconds, into {@code out} (w × h, 0 is clear). */
    void moving(double time, int[] out) {
        Arrays.fill(out, 0);
        for (Cloud c : clouds) {
            double span = w + c.w + 16;
            int left = round((c.x0 + c.speed * time) % span) - c.w - 8;
            for (int cy = Math.max(0, -c.y); cy < c.h && c.y + cy < h; cy++) {
                int y = c.y + cy;
                for (int cx = Math.max(0, -left); cx < c.w && left + cx < w; cx++) {
                    int m = c.mask[cy * c.w + cx];
                    int x = left + cx;
                    if (m != 0) {
                        int color = m == 2 ? mix(c.body, RIM, c.rimBase + 0.5 * glow[x])
                                : m == 3 ? mix(c.body, CLOUD_TOP, 0.14) : c.body;
                        out[y * w + x] = 0xff000000 | fogged(x, y, color);
                    }
                }
            }
        }
        double stripe = Math.max(round(sunR / 5.0), 4);
        double phase = time * 2.2;
        for (int y = Math.max(sunY - sunR, 0); y <= Math.min(sunY + sunR, h - 1); y++) {
            double dy = y + 0.5 - sunY;
            double half = Math.sqrt((double) sunR * sunR - dy * dy);
            if (!(half > 0)) {
                continue;
            }
            double v = (dy + sunR) / (2.0 * sunR);
            if (v > 0.38) {
                double gap = 1 + (v - 0.38) / (1 - 0.38) * stripe * 0.6;
                double at = (y - sunY - phase) % stripe;
                if ((at < 0 ? at + stripe : at) < gap) {
                    continue;
                }
            }
            double f = v * (SUN.length - 1);
            int i = (int) Math.floor(f);
            int color = mix(SUN[i], SUN[Math.min(i + 1, SUN.length - 1)], f - i);
            for (int x = Math.max(round(sunX - half), 0); x < Math.min(round(sunX + half), w); x++) {
                out[y * w + x] = 0xff000000 | fogged(x, y, color);
            }
        }
    }

    /** The three ridges and their trees, back to front (w × h, 0 is clear). */
    int[] land() {
        int[] out = new int[w * h];
        for (int n = 0; n < ridges.length; n++) {
            Ridge ridge = ridges[n];
            for (int x = 0; x < w; x++) {
                int top = ridge.top[x + MARGIN];
                int left = ridge.top[x + MARGIN - 1];
                int right = ridge.top[x + MARGIN + 1];
                int rim = mix(ridge.color, ridge.rim, glow[x] * ridge.rimStrength);
                for (int y = Math.max(top, 0); y < h; y++) {
                    int c = y == top || y < left || y < right ? rim : ridge.color;
                    out[y * w + x] = 0xff000000 | (n == 0 ? fogged(x, y, c) : c);
                }
            }
            for (int[] tree : ridge.trees) {
                String[] rows = TREES[tree[1]];
                int trunk = rows[rows.length - 1].indexOf('#');
                for (int ty = 0; ty < rows.length; ty++) {
                    int y = ridge.top[tree[0]] - rows.length + ty;
                    for (int tx = 0; tx < rows[ty].length(); tx++) {
                        int x = tree[0] - trunk + tx - MARGIN;
                        if (rows[ty].charAt(tx) == '#' && x >= 0 && x < w && y >= 0 && y < h) {
                            out[y * w + x] = 0xff000000 | ridge.color;
                        }
                    }
                }
            }
        }
        return out;
    }

    private int fogged(int x, int y, int c) {
        if (y < Math.max(fogTop, 0) || y >= Math.min(fogBottom, h)) {
            return c;
        }
        double t = y < horizon ? (double) (y - fogTop) / (horizon - fogTop)
                : 1 - (double) (y - horizon) / (fogBottom - horizon);
        return mix(c, FOG, t * t * (0.16 + 0.3 * glow[x]));
    }

    private static double channel(int color, int k) {
        return ((color >> (16 - 8 * k)) & 255) / 255.0;
    }

    private static int byteOf(double v) {
        return round(clamp(v, 0, 1) * 255);
    }

    private static int mix(int a, int b, double t) {
        int out = 0;
        for (int s = 0; s <= 16; s += 8) {
            double x = (a >> s) & 255;
            double y = (b >> s) & 255;
            out |= ((int) (x + (y - x) * t) & 255) << s;
        }
        return out;
    }

    private static double clamp(double v, double lo, double hi) {
        return Math.min(Math.max(v, lo), hi);
    }

    /** JavaScript's {@code Math.round}: halves go up. */
    private static int round(double v) {
        return (int) Math.floor(v + 0.5);
    }
}
