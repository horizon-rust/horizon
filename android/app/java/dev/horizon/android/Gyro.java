package dev.horizon.android;

import android.app.Activity;
import android.hardware.Sensor;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.view.Surface;

/**
 * Turns the view as the phone turns. A turn around the upright axis looks sideways however far the
 * phone leans back, which the gravity sensor tells; without one, the screen's own axis counts.
 */
final class Gyro implements SensorEventListener {
    interface Into {
        /** Degrees to the right and down. */
        void turned(float yaw, float pitch);
    }

    private static final int EVERY_MICROS = 5000;
    /** A longer gap is a pause, not a turn. */
    private static final float LONGEST = 0.1f;
    /** How much a turn between the upright and the screen's axis may gain. */
    private static final double LEAN = Math.sqrt(2);

    private final Activity activity;
    private final SensorManager sensors;
    private final float speed;
    private final Into into;
    private final float[] gravity = new float[3];
    private long last;

    Gyro(Activity activity, float speed, Into into) {
        this.activity = activity;
        this.speed = speed;
        this.into = into;
        sensors = activity.getSystemService(SensorManager.class);
    }

    static boolean has(Activity activity) {
        return activity.getSystemService(SensorManager.class)
                .getDefaultSensor(Sensor.TYPE_GYROSCOPE) != null;
    }

    void start() {
        stop();
        for (int type : new int[] {Sensor.TYPE_GRAVITY, Sensor.TYPE_GYROSCOPE}) {
            Sensor sensor = sensors.getDefaultSensor(type);
            if (sensor != null) {
                sensors.registerListener(this, sensor, EVERY_MICROS);
            }
        }
    }

    void stop() {
        sensors.unregisterListener(this);
        last = 0;
    }

    @Override
    public void onSensorChanged(SensorEvent event) {
        if (event.sensor.getType() == Sensor.TYPE_GRAVITY) {
            System.arraycopy(event.values, 0, gravity, 0, 3);
            return;
        }
        float seconds = (event.timestamp - last) / 1e9f;
        boolean first = last == 0;
        last = event.timestamp;
        if (first || seconds <= 0 || seconds > LONGEST) {
            return;
        }
        double[] turn = turn(event.values, gravity,
                activity.getWindowManager().getDefaultDisplay().getRotation());
        double degrees = Math.toDegrees(seconds) * speed;
        into.turned((float) (turn[0] * degrees), (float) (turn[1] * degrees));
    }

    /** The view's turn to the right and down, for a phone turning at {@code spin} per second. */
    static double[] turn(float[] spin, float[] gravity, int rotation) {
        double[] s = onScreen(spin, rotation);
        double[] g = onScreen(gravity, rotation);
        double length = Math.sqrt(g[0] * g[0] + g[1] * g[1] + g[2] * g[2]);
        double left = s[1];
        if (length > 0) {
            double upright = (s[1] * g[1] + s[2] * g[2]) / length;
            left = Math.signum(upright)
                    * Math.min(Math.abs(upright) * LEAN, Math.hypot(s[1], s[2]));
        }
        return new double[] {-left, -s[0]};
    }

    /** The phone's axes as the screen lies now: right, up, and out of it. */
    private static double[] onScreen(float[] v, int rotation) {
        switch (rotation) {
            case Surface.ROTATION_90:
                return new double[] {-v[1], v[0], v[2]};
            case Surface.ROTATION_180:
                return new double[] {-v[0], -v[1], v[2]};
            case Surface.ROTATION_270:
                return new double[] {v[1], -v[0], v[2]};
            default:
                return new double[] {v[0], v[1], v[2]};
        }
    }

    @Override
    public void onAccuracyChanged(Sensor sensor, int accuracy) {}
}
