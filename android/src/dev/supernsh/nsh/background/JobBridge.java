package dev.supernsh.nsh.background;

import android.app.ActivityManager;
import android.app.job.JobInfo;
import android.app.job.JobParameters;
import android.app.job.JobScheduler;
import android.app.job.JobService;
import android.content.ComponentName;
import android.content.Context;
import android.os.Build;
import android.os.PersistableBundle;
import android.provider.Settings;
import android.util.Log;

import java.io.File;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

public final class JobBridge extends JobService {
    private static final String TAG = "nsh";
    private static final String KEY = "nsh-background";
    private static final Map<String, Running> RUNNING = new ConcurrentHashMap<>();

    private static final class Running {
        final JobService service;
        final JobParameters parameters;

        Running(JobService service, JobParameters parameters) {
            this.service = service;
            this.parameters = parameters;
        }
    }

    @Override
    public boolean onStartJob(JobParameters parameters) {
        String key = parameters.getExtras().getString(KEY);
        if (key == null) {
            return false;
        }
        RUNNING.put(key, new Running(this, parameters));
        try {
            System.loadLibrary("nsh");
            if (nativeStartJob(getApplicationContext(), key)) {
                return true;
            }
        } catch (UnsatisfiedLinkError error) {
            Log.e(TAG, "nsh-background: the app library did not load", error);
        }
        RUNNING.remove(key);
        return false;
    }

    @Override
    public boolean onStopJob(JobParameters parameters) {
        String key = parameters.getExtras().getString(KEY);
        if (key != null && RUNNING.remove(key) != null) {
            nativeStopJob(key);
        }
        return false;
    }

    public static void finish(String key) {
        Running running = RUNNING.remove(key);
        if (running != null) {
            running.service.jobFinished(running.parameters, false);
        }
    }

    public static boolean schedule(Context context, String key, int id, long latencyMs, int network,
            boolean charging, boolean batteryNotLow, boolean storageNotLow, boolean idle,
            boolean persisted, boolean alarm) {
        PersistableBundle extras = new PersistableBundle();
        extras.putString(KEY, key);
        JobInfo.Builder job = new JobInfo.Builder(id, new ComponentName(context, JobBridge.class))
                .setExtras(extras)
                .setMinimumLatency(Math.max(0, latencyMs))
                .setRequiresCharging(charging)
                .setRequiresBatteryNotLow(batteryNotLow)
                .setRequiresStorageNotLow(storageNotLow)
                .setRequiresDeviceIdle(idle)
                .setPersisted(persisted);
        if (network != JobInfo.NETWORK_TYPE_NONE) {
            job.setRequiredNetworkType(network);
        }
        try {
            if (scheduler(context).schedule(job.build()) != JobScheduler.RESULT_SUCCESS) {
                return false;
            }
            if (alarm) {
                AlarmBridge.set(context, key, id, latencyMs, network, charging, batteryNotLow,
                        storageNotLow, idle, persisted);
            } else {
                AlarmBridge.cancel(context, id);
            }
            return true;
        } catch (RuntimeException error) {
            Log.e(TAG, "nsh-background: the job was refused", error);
            return false;
        }
    }

    static boolean running(String key) {
        return RUNNING.containsKey(key);
    }

    public static void cancel(Context context, int id) {
        AlarmBridge.cancel(context, id);
        scheduler(context).cancel(id);
    }

    public static void retain(Context context, int[] kept) {
        JobScheduler scheduler = scheduler(context);
        String ours = JobBridge.class.getName();
        for (JobInfo job : scheduler.getAllPendingJobs()) {
            if (!job.getService().getClassName().equals(ours) || contains(kept, job.getId())) {
                continue;
            }
            cancel(context, job.getId());
        }
    }

    public static boolean restricted(Context context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.P) {
            return false;
        }
        return context.getSystemService(ActivityManager.class).isBackgroundRestricted();
    }

    public static String directory(Context context) {
        return new File(context.getFilesDir(), "nsh-background").getAbsolutePath();
    }

    public static String boot(Context context) {
        int count = Settings.Global.getInt(context.getContentResolver(), Settings.Global.BOOT_COUNT, 0);
        return Integer.toString(count);
    }

    private static boolean contains(int[] ids, int id) {
        for (int each : ids) {
            if (each == id) {
                return true;
            }
        }
        return false;
    }

    private static JobScheduler scheduler(Context context) {
        return context.getSystemService(JobScheduler.class);
    }

    private static native boolean nativeStartJob(Context context, String key);

    private static native void nativeStopJob(String key);
}
