package dev.agentcode.mobile;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.os.Build;
import android.provider.Settings;
import android.webkit.WebMessage;
import android.webkit.WebMessagePort;
import android.widget.Toast;

import org.json.JSONException;
import org.json.JSONObject;

import java.util.UUID;

/** A separate, main-frame-only port for chat IDs, short titles and fixed alert kinds.
 * A tap can select a chat only in the current connection. */
final class AgentAlerts extends WebMessagePort.WebMessageCallback {
    static final int PERMISSION = 41;
    private static final String CHANNEL = "agents";
    private static final int CHAT = 2;
    private final Activity activity;
    private final NotificationManager manager;
    private final SharedPreferences preferences;
    private final Intent service;
    private WebMessagePort port;
    private boolean visible;
    private boolean connected;
    private boolean monitoring;
    private String actionPrefix;

    AgentAlerts(Activity activity) {
        this.activity = activity;
        manager = activity.getSystemService(NotificationManager.class);
        preferences = activity.getSharedPreferences("alerts", Context.MODE_PRIVATE);
        service = new Intent(activity, MonitorService.class);
        manager.createNotificationChannel(new NotificationChannel(
                CHANNEL, "Agent alerts", NotificationManager.IMPORTANCE_DEFAULT));
    }

    void attach(WebMessagePort channel) {
        port = channel;
        port.setWebMessageCallback(this);
    }

    @Override
    public void onMessage(WebMessagePort sender, WebMessage message) {
        String data = message.getData();
        if (port == null || data == null || data.length() > 2048) return;
        switch (data) {
            case "connect" -> {
                connected = true;
                refresh();
            }
            case "disconnect" -> disconnect();
            case "settings" -> {
                if (connected && visible) settings();
            }
            default -> {
                if (monitoring) {
                    if (allowed()) post(data);
                    else refresh();
                }
            }
        }
    }

    boolean monitoring() {
        return monitoring;
    }

    void resume() {
        visible = true;
        refresh();
    }

    void pause() {
        visible = false;
    }

    void close() {
        disconnect();
        if (port != null) port.close();
        port = null;
    }

    private void disconnect() {
        connected = false;
        stop();
    }

    private void stop() {
        if (!monitoring) return;
        monitoring = false;
        actionPrefix = null;
        activity.stopService(service);
        manager.cancelAll();
    }

    private boolean allowed() {
        return manager.areNotificationsEnabled()
                && manager.getNotificationChannel(CHANNEL).getImportance() != NotificationManager.IMPORTANCE_NONE;
    }

    private void refresh() {
        if (!connected) return;
        if (!preferences.getBoolean("enabled", false) || !allowed()) {
            stop();
        } else if (visible && !monitoring) {
            try {
                activity.startForegroundService(service);
                actionPrefix = "dev.agentcode.mobile.OPEN." + UUID.randomUUID() + ".";
                monitoring = true;
            } catch (IllegalStateException | SecurityException unavailable) {
                Toast.makeText(activity, "Could not start background monitoring.", Toast.LENGTH_LONG).show();
            }
        }
        port.postMessage(new WebMessage(monitoring ? "on" : "off"));
    }

    private void enable(boolean value) {
        preferences.edit().putBoolean("enabled", value).apply();
        refresh();
    }

    private void settings() {
        AlertDialog.Builder dialog = new AlertDialog.Builder(activity)
                .setTitle("Agent alerts")
                .setMessage("Get notified when an agent finishes, needs input or fails. Alerts include chat titles. "
                        + "Monitoring keeps the connection active in the background and may use more battery.")
                .setNegativeButton("Cancel", null);
        if (monitoring) {
            dialog.setPositiveButton("Turn off", (d, which) -> enable(false));
        } else if (allowed()) {
            dialog.setPositiveButton("Turn on", (d, which) -> enable(true));
        } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU
                && activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                        != PackageManager.PERMISSION_GRANTED
                && (!preferences.getBoolean("asked", false)
                        || activity.shouldShowRequestPermissionRationale(Manifest.permission.POST_NOTIFICATIONS))) {
            dialog.setPositiveButton("Turn on", (d, which) -> {
                preferences.edit().putBoolean("asked", true).apply();
                activity.requestPermissions(new String[] {Manifest.permission.POST_NOTIFICATIONS}, PERMISSION);
            });
        } else {
            dialog.setMessage("Allow Agent alerts in Android notification settings, then turn alerts on here.")
                    .setPositiveButton("Open settings", (d, which) -> activity.startActivity(
                            new Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                                    .putExtra(Settings.EXTRA_APP_PACKAGE, activity.getPackageName())));
        }
        dialog.show();
    }

    void permissionResult() {
        if (!connected) return;
        enable(allowed());
        if (!allowed()) Toast.makeText(activity, "Agent alerts are off.", Toast.LENGTH_SHORT).show();
    }

    private void post(String data) {
        try {
            JSONObject alert = new JSONObject(data);
            String id = alert.getString("id");
            if (!id.startsWith("ses_") || id.length() <= 4 || id.length() > 256) return;
            String kind = alert.getString("kind");
            if ("clear".equals(kind)) {
                manager.cancel(id, CHAT);
                return;
            }
            String heading = switch (kind) {
                case "done" -> "Agent finished";
                case "input" -> "Agent needs your input";
                case "error" -> "Agent encountered an error";
                default -> null;
            };
            String title = alert.getString("title");
            if (heading == null || title.length() > 100) return;
            Intent intent = new Intent(activity, MainActivity.class).setAction(actionPrefix + id);
            PendingIntent tap = PendingIntent.getActivity(activity, 0, intent, PendingIntent.FLAG_IMMUTABLE);
            manager.notify(id, CHAT, new Notification.Builder(activity, CHANNEL)
                    .setSmallIcon(R.drawable.ic_notification)
                    .setContentTitle(heading)
                    .setContentText(title)
                    .setVisibility(Notification.VISIBILITY_PRIVATE)
                    .setContentIntent(tap)
                    .setAutoCancel(true)
                    .build());
        } catch (JSONException | SecurityException ignored) {
            // Malformed message or notification access revoked during delivery.
        }
    }

    void open(Intent intent) {
        String action = intent.getAction();
        if (monitoring && action != null && action.startsWith(actionPrefix)) {
            port.postMessage(new WebMessage("open:" + action.substring(actionPrefix.length())));
        }
    }
}
