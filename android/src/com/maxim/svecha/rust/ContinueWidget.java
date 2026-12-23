package com.maxim.svecha.rust;

import android.appwidget.AppWidgetManager;
import android.appwidget.AppWidgetProvider;
import android.content.Context;

public final class ContinueWidget extends AppWidgetProvider {
    @Override public void onUpdate(Context ctx, AppWidgetManager manager, int[] ids) {
        FolioExtras.updateWidget(ctx);
    }
}
