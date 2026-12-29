package dev.horizon.android;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.os.IBinder;
import android.os.SystemClock;

/**
 * Says in a notification that the app works on something long, with how far it is. Without it
 * Android stops an app the player has left, and the programs that it runs.
 */
public final class Working extends Service {
    private static final String CHANNEL = "work";
    private static final int WORK = 1;
    private static final int DONE = 2;
    private static final long EVERY_MS = 500;

    private static Notification now;
    private static long told;

    /** Starts it, or says how the work goes; {@code thousandths} is negative when nobody knows. */
    static void on(Context context, int title, CharSequence text, int thousandths) {
        boolean first = now == null;
        long time = SystemClock.elapsedRealtime();
        if (!first && time - told < EVERY_MS) {
            return;
        }
        told = time;
        now = builder(context, title, text).setOngoing(true)
                .setProgress(1000, Math.max(0, thousandths), thousandths < 0).build();
        if (!first) {
            manager(context).notify(WORK, now);
            return;
        }
        manager(context).cancel(DONE);
        try {
            context.startService(new Intent(context, Working.class));
        } catch (IllegalStateException e) {
            // The player has left already: the work goes on for as long as Android lets it.
            now = null;
        }
    }

    static void off(Context context) {
        now = null;
        context.stopService(new Intent(context, Working.class));
        manager(context).cancel(WORK);
    }

    /** For a player who has left: it is done, or needs them. A tap brings the app back. */
    static void done(Context context, int title, CharSequence text) {
        manager(context).notify(DONE, builder(context, title, text).setAutoCancel(true).build());
    }

    private static NotificationManager manager(Context context) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        manager.createNotificationChannel(new NotificationChannel(CHANNEL,
                context.getString(R.string.notifications), NotificationManager.IMPORTANCE_LOW));
        return manager;
    }

    private static Notification.Builder builder(Context context, int title, CharSequence text) {
        Intent open = new Intent(context, MainActivity.class)
                .setAction(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER);
        return new Notification.Builder(context, CHANNEL)
                .setSmallIcon(R.drawable.glass_download_04)
                .setColor(Ui.ACCENT)
                .setContentTitle(context.getString(title))
                .setContentText(text)
                .setContentIntent(PendingIntent.getActivity(context, 0, open,
                        PendingIntent.FLAG_IMMUTABLE));
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int id) {
        Notification notification = now;
        if (notification == null) {
            stopSelf();
        } else {
            startForeground(WORK, notification);
        }
        return START_NOT_STICKY;
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
