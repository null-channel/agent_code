package dev.agentcode.mobile;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Intent;
import android.os.IBinder;

/** Keeps the process hosting the live WebView feed in the foreground while opted in.
 * There is no second socket or copy of the user's credentials. */
public final class MonitorService extends Service {
    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        String channel = "monitor";
        getSystemService(NotificationManager.class).createNotificationChannel(
                new NotificationChannel(channel, "Connection", NotificationManager.IMPORTANCE_LOW));
        PendingIntent open = PendingIntent.getActivity(this, 0, new Intent(this, MainActivity.class),
                PendingIntent.FLAG_IMMUTABLE);
        startForeground(1, new Notification.Builder(this, channel)
                .setSmallIcon(R.drawable.ic_notification)
                .setContentTitle("Monitoring agent chats")
                .setContentText("Open Chats → Alerts to turn monitoring off.")
                .setContentIntent(open)
                .setOngoing(true)
                .setShowWhen(false)
                .build());
        return START_NOT_STICKY;
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
