package dev.horizon.android;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.os.IBinder;

/**
 * Says in a notification that the app works on something long, with how far it is. Without it
 * Android stops an app the player has left, and the programs that it runs.
 */
public final class Working extends Service {
    private static final String CHANNEL = "work";
    private static final int WORK = 1;

    private static Notification now;

    /**
     * Says how the work goes; {@code thousandths} is negative when nobody knows. An empty title
     * ends it.
     */
    static void say(Context context, String title, int thousandths) {
        if (title.isEmpty()) {
            now = null;
            context.stopService(new Intent(context, Working.class));
            manager(context).cancel(WORK);
            return;
        }
        boolean first = now == null;
        now = builder(context, title).setOngoing(true)
                .setProgress(1000, Math.max(0, thousandths), thousandths < 0).build();
        if (!first) {
            manager(context).notify(WORK, now);
            return;
        }
        try {
            context.startService(new Intent(context, Working.class));
        } catch (IllegalStateException e) {
            // The player has left already: the work goes on for as long as Android lets it.
            now = null;
        }
    }

    private static NotificationManager manager(Context context) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        manager.createNotificationChannel(new NotificationChannel(CHANNEL,
                context.getString(R.string.notifications), NotificationManager.IMPORTANCE_LOW));
        return manager;
    }

    private static Notification.Builder builder(Context context, String title) {
        Intent open = new Intent(context, LauncherActivity.class)
                .setAction(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER);
        return new Notification.Builder(context, CHANNEL)
                .setSmallIcon(R.drawable.working)
                .setContentTitle(title)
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
