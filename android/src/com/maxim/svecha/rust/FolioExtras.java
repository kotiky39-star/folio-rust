package com.maxim.svecha.rust;

import android.app.Activity;
import android.app.AlarmManager;
import android.app.PendingIntent;
import android.appwidget.AppWidgetManager;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.os.Build;
import android.widget.RemoteViews;

import java.util.Calendar;

/** Напоминания (цель 20:00, цитата 9:00) и виджет «Продолжить», как в обычной «Свече». */
public final class FolioExtras {
    private FolioExtras() {}

    public static void apply(Activity activity, boolean goal, boolean quote,
                             String title, String meta) {
        Context ctx = activity.getApplicationContext();
        SharedPreferences prefs = ctx.getSharedPreferences("folio-extras", Context.MODE_PRIVATE);
        prefs.edit().putBoolean("goal", goal).putBoolean("quote", quote)
                .putString("title", title).putString("meta", meta).apply();
        if ((goal || quote) && Build.VERSION.SDK_INT >= 33
                && activity.checkSelfPermission("android.permission.POST_NOTIFICATIONS")
                        != PackageManager.PERMISSION_GRANTED) {
            activity.requestPermissions(
                    new String[]{"android.permission.POST_NOTIFICATIONS"}, 7);
        }
        schedule(ctx, goal, quote);
        updateWidget(ctx);
    }

    static void reschedule(Context ctx) {
        SharedPreferences prefs = ctx.getSharedPreferences("folio-extras", Context.MODE_PRIVATE);
        schedule(ctx, prefs.getBoolean("goal", false), prefs.getBoolean("quote", false));
        updateWidget(ctx);
    }

    private static void schedule(Context ctx, boolean goal, boolean quote) {
        AlarmManager am = (AlarmManager) ctx.getSystemService(Context.ALARM_SERVICE);
        if (am == null) return;
        arm(ctx, am, 1, goal, 20, "Цель чтения",
                "Откройте Folio ненадолго — сегодняшняя цель ждёт.");
        arm(ctx, am, 2, quote, 9, "Цитата дня",
                "Загляните в сохранённые цитаты Folio.");
    }

    private static void arm(Context ctx, AlarmManager am, int code, boolean on,
                            int hour, String title, String text) {
        Intent intent = new Intent(ctx, ReminderReceiver.class)
                .putExtra("title", title).putExtra("text", text);
        PendingIntent pi = PendingIntent.getBroadcast(ctx, code, intent,
                PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
        if (!on) {
            am.cancel(pi);
            return;
        }
        Calendar cal = Calendar.getInstance();
        cal.set(Calendar.HOUR_OF_DAY, hour);
        cal.set(Calendar.MINUTE, 0);
        cal.set(Calendar.SECOND, 0);
        if (cal.getTimeInMillis() <= System.currentTimeMillis()) {
            cal.add(Calendar.DAY_OF_YEAR, 1);
        }
        // Неточный повтор: не требует SCHEDULE_EXACT_ALARM и не будит телефон зря.
        am.setInexactRepeating(AlarmManager.RTC_WAKEUP, cal.getTimeInMillis(),
                AlarmManager.INTERVAL_DAY, pi);
    }

    static void updateWidget(Context ctx) {
        SharedPreferences prefs = ctx.getSharedPreferences("folio-extras", Context.MODE_PRIVATE);
        AppWidgetManager manager = AppWidgetManager.getInstance(ctx);
        int[] ids = manager.getAppWidgetIds(new ComponentName(ctx, ContinueWidget.class));
        for (int id : ids) {
            RemoteViews views = new RemoteViews(ctx.getPackageName(), R.layout.widget_continue);
            views.setTextViewText(R.id.widget_title,
                    prefs.getString("title", "Folio"));
            views.setTextViewText(R.id.widget_progress,
                    prefs.getString("meta", "Выберите книгу в каталоге"));
            Intent open = new Intent(ctx, android.app.NativeActivity.class);
            PendingIntent pi = PendingIntent.getActivity(ctx, 0, open,
                    PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
            views.setOnClickPendingIntent(R.id.widget_root, pi);
            manager.updateAppWidget(id, views);
        }
    }
}
