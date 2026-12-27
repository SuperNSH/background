package dev.supernsh.nsh.background;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;
import android.os.Looper;

import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;

public final class ForegroundBridge extends Service {
    private static final String CHANNEL = "nsh-background";
    private static final String TITLE = "title";
    private static final String TEXT = "text";
    private static final String DATA_SYNC = "dataSync";
    private static final int NOTIFICATION = 0x4e534842;
    private static final int WAIT_SECONDS = 5;
    private static volatile CompletableFuture<String> starting = new CompletableFuture<>();

    public static String start(Context context, String title, String text, boolean dataSync) {
        if (dataSync && Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE
                && context.checkSelfPermission("android.permission.FOREGROUND_SERVICE_DATA_SYNC")
                        != PackageManager.PERMISSION_GRANTED) {
            return "permission: build nsh-background with the data-sync feature";
        }
        CompletableFuture<String> started = new CompletableFuture<>();
        starting = started;
        Intent intent = new Intent(context, ForegroundBridge.class)
                .putExtra(TITLE, title)
                .putExtra(TEXT, text)
                .putExtra(DATA_SYNC, dataSync);
        try {
            context.startForegroundService(intent);
            if (Looper.myLooper() == Looper.getMainLooper()) {
                return "";
            }
            return started.get(WAIT_SECONDS, TimeUnit.SECONDS);
        } catch (TimeoutException error) {
            return "the service did not start in time";
        } catch (InterruptedException error) {
            Thread.currentThread().interrupt();
            return error.toString();
        } catch (ExecutionException | RuntimeException error) {
            return error.toString();
        }
    }

    public static void stop(Context context) {
        context.stopService(new Intent(context, ForegroundBridge.class));
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent == null) {
            stopSelf();
            return START_NOT_STICKY;
        }
        NotificationManager manager = getSystemService(NotificationManager.class);
        manager.createNotificationChannel(
                new NotificationChannel(CHANNEL, "Background work", NotificationManager.IMPORTANCE_LOW));
        int icon = getApplicationInfo().icon;
        Notification notification = new Notification.Builder(this, CHANNEL)
                .setContentTitle(intent.getStringExtra(TITLE))
                .setContentText(intent.getStringExtra(TEXT))
                .setSmallIcon(icon != 0 ? icon : android.R.drawable.stat_notify_sync)
                .setOngoing(true)
                .build();
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                startForeground(NOTIFICATION, notification, intent.getBooleanExtra(DATA_SYNC, false)
                        ? ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC
                        : ServiceInfo.FOREGROUND_SERVICE_TYPE_SHORT_SERVICE);
            } else {
                startForeground(NOTIFICATION, notification);
            }
            starting.complete("");
        } catch (RuntimeException error) {
            starting.complete(error.toString());
            stopSelf();
        }
        return START_NOT_STICKY;
    }

    @Override
    public void onTimeout(int startId) {
        stopSelf();
    }

    @Override
    public void onTimeout(int startId, int type) {
        stopSelf();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
