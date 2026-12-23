package com.maxim.svecha.rust;

import android.app.Activity;
import android.app.PendingIntent;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.net.Uri;
import android.provider.Settings;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.os.Build;
import android.util.Log;
import android.widget.Toast;

import java.io.File;
import java.io.FileInputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Установка скачанного APK через PackageInstaller-сессию.
 * Вызывается из Rust по JNI после скачивания обновления.
 * Тот же способ, что в «Свече»: установщик MIUI зависал на обычном intent.
 */
public final class Updater {
    private Updater() {}

    // One install attempt at a time: a repeat tap while the first attempt is
    // still preparing must not queue a second session behind it. Cleared when
    // prepare() returns, so after granting the permission in Settings the
    // next tap retries installing the already-downloaded file.
    private static final AtomicBoolean BUSY = new AtomicBoolean(false);

    @SuppressWarnings("deprecation") // versionCode on API 26/27
    private static long archiveVersion(PackageInfo info) {
        return Build.VERSION.SDK_INT >= 28 ? info.getLongVersionCode() : (long) info.versionCode;
    }

    public static void install(final Activity activity, final String path) {
        if (!BUSY.compareAndSet(false, true)) {
            activity.runOnUiThread(new Runnable() {
                @Override public void run() {
                    Toast.makeText(activity,
                            "Установка обновления уже идёт — подожди окно Android.",
                            Toast.LENGTH_LONG).show();
                }
            });
            return;
        }
        new Thread(new Runnable() {
            @Override public void run() {
                try {
                    prepare(activity, path);
                } finally {
                    BUSY.set(false);
                }
            }
        }, "folio-updater").start();
    }

    /**
     * No "install unknown apps" permission yet: instead of just failing,
     * open the system screen where it is granted for this app (on MIUI the
     * toggle is not reachable from the app list). The downloaded APK stays
     * in place; the user returns and taps update again to install it.
     * Runs on the UI thread.
     */
    private static void requestInstallPermission(final Activity activity) {
        Uri packageUri = Uri.parse("package:" + activity.getPackageName());
        Intent[] attempts = {
                new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, packageUri),
                new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES),
                new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, packageUri),
        };
        for (int i = 0; i < attempts.length; i++) {
            try {
                activity.startActivity(attempts[i]);
                Toast.makeText(activity,
                        i == 0
                                ? "Разреши установку из Folio, вернись и нажми «Обновление приложения» ещё раз — файл уже скачан."
                                : "Включи разрешение на установку из Folio, вернись и нажми «Обновление приложения» ещё раз — файл уже скачан.",
                        Toast.LENGTH_LONG).show();
                return;
            } catch (ActivityNotFoundException | SecurityException e) {
                Log.w("Folio", "install-permission settings screen unavailable: " + i, e);
            }
        }
        Toast.makeText(activity,
                "Android не открыл настройки разрешения на установку. Текущая версия не изменена, скачанный файл сохранён.",
                Toast.LENGTH_LONG).show();
    }

    // Only one worker owns the staged name. A later download may replace the
    // original path but cannot replace the exact archive inspected and streamed.
    private static synchronized void prepare(final Activity activity, final String path) {
        File claimed = null;
        try {
            if (!activity.getPackageManager().canRequestPackageInstalls()) {
                // Return before moving the file: folio-update.apk stays put,
                // so the next tap installs it without downloading again.
                activity.runOnUiThread(new Runnable() {
                    @Override public void run() { requestInstallPermission(activity); }
                });
                return;
            }
            File source = new File(path).getCanonicalFile();
            File dir = activity.getFilesDir().getCanonicalFile();
            if (!new File(dir, "folio-update.apk").equals(source) || !source.isFile()) {
                throw new java.io.IOException("missing private update file");
            }
            File apk = new File(dir, ".folio-installing.apk");
            Files.move(source.toPath(), apk.toPath(), StandardCopyOption.ATOMIC_MOVE,
                    StandardCopyOption.REPLACE_EXISTING);
            claimed = apk;
            PackageManager pm = activity.getPackageManager();
            PackageInfo installed = pm.getPackageInfo(activity.getPackageName(), 0);
            PackageInfo candidate = pm.getPackageArchiveInfo(apk.getPath(), 0);
            if (candidate == null || !InstallResult.isNewerSelf(activity.getPackageName(),
                    archiveVersion(installed), candidate.packageName, archiveVersion(candidate))) {
                activity.runOnUiThread(new Runnable() {
                    @Override public void run() {
                        Toast.makeText(activity, "Это не более новая версия данного приложения. Установка не начата.",
                                Toast.LENGTH_LONG).show();
                    }
                });
                return;
            }
            PackageInstaller installer = pm.getPackageInstaller();
            PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(
                    PackageInstaller.SessionParams.MODE_FULL_INSTALL);
            params.setAppPackageName(activity.getPackageName());
            if (Build.VERSION.SDK_INT >= 31) {
                params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_REQUIRED);
            }
            int sessionId = installer.createSession(params);
            // Session.close() releases a handle; abandonSession() also removes
            // partially staged bytes if open/write/fsync/commit throws.
            try (InstallResult.PendingSession pendingSession =
                         new InstallResult.PendingSession(new Runnable() {
                             @Override public void run() { installer.abandonSession(sessionId); }
                         });
                 PackageInstaller.Session session = installer.openSession(sessionId)) {
                try (InputStream in = new FileInputStream(apk);
                     OutputStream out = session.openWrite("folio.apk", 0, apk.length())) {
                    byte[] buf = new byte[65536];
                    int n;
                    while ((n = in.read(buf)) > 0) {
                        out.write(buf, 0, n);
                    }
                    session.fsync(out);
                }
                Intent intent = new Intent(activity, InstallReceiver.class);
                PendingIntent pending = PendingIntent.getBroadcast(
                        activity, sessionId, intent,
                        PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_MUTABLE);
                session.commit(pending.getIntentSender());
                pendingSession.committed();
            }
            Log.i("Folio", "update session committed: " + sessionId);
        } catch (Exception e) {
            Log.e("Folio", "update install failed", e);
            activity.runOnUiThread(new Runnable() {
                @Override public void run() {
                    Toast.makeText(activity,
                            "Не удалось подготовить обновление. Текущая версия приложения не изменена.",
                            Toast.LENGTH_LONG).show();
                }
            });
        } finally {
            if (claimed != null && !claimed.delete()) {
                Log.w("Folio", "could not clear private staged update file");
            }
        }
    }
}
