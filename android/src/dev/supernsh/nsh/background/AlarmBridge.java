package dev.supernsh.nsh.background;

import android.app.AlarmManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;

public final class AlarmBridge extends BroadcastReceiver {
    private static final String KEY = "key";
    private static final String ID = "id";
    private static final String NETWORK = "network";
    private static final String CHARGING = "charging";
    private static final String BATTERY = "battery";
    private static final String STORAGE = "storage";
    private static final String IDLE = "idle";
    private static final String PERSISTED = "persisted";

    static void set(Context context, String key, int id, long latencyMs, int network,
            boolean charging, boolean batteryNotLow, boolean storageNotLow, boolean idle,
            boolean persisted) {
        Intent intent = new Intent(context, AlarmBridge.class)
                .putExtra(KEY, key)
                .putExtra(ID, id)
                .putExtra(NETWORK, network)
                .putExtra(CHARGING, charging)
                .putExtra(BATTERY, batteryNotLow)
                .putExtra(STORAGE, storageNotLow)
                .putExtra(IDLE, idle)
                .putExtra(PERSISTED, persisted);
        PendingIntent pending = PendingIntent.getBroadcast(context, id, intent,
                PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
        alarms(context).setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP,
                System.currentTimeMillis() + Math.max(0, latencyMs), pending);
    }

    static void cancel(Context context, int id) {
        PendingIntent pending = PendingIntent.getBroadcast(context, id,
                new Intent(context, AlarmBridge.class),
                PendingIntent.FLAG_NO_CREATE | PendingIntent.FLAG_IMMUTABLE);
        if (pending != null) {
            alarms(context).cancel(pending);
            pending.cancel();
        }
    }

    @Override
    public void onReceive(Context context, Intent intent) {
        String key = intent.getStringExtra(KEY);
        if (key == null || JobBridge.running(key)) {
            return;
        }
        JobBridge.schedule(context, key, intent.getIntExtra(ID, 0), 0,
                intent.getIntExtra(NETWORK, 0),
                intent.getBooleanExtra(CHARGING, false),
                intent.getBooleanExtra(BATTERY, false),
                intent.getBooleanExtra(STORAGE, false),
                intent.getBooleanExtra(IDLE, false),
                intent.getBooleanExtra(PERSISTED, false),
                false);
    }

    private static AlarmManager alarms(Context context) {
        return context.getSystemService(AlarmManager.class);
    }
}
