package dev.agentcode.mobile;

import android.annotation.TargetApi;
import android.app.Activity;
import android.content.Intent;
import android.os.Build;
import android.os.Bundle;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.webkit.CookieManager;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.widget.Button;
import android.widget.FrameLayout;
import android.window.OnBackInvokedCallback;
import android.window.OnBackInvokedDispatcher;

public final class MainActivity extends Activity {
    private WebView browser;
    private LoginStore login;
    private AgentAlerts alerts;
    private Runnable unregisterBack;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        showApp();
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            unregisterBack = SystemBack.register(this);
        }
    }

    private void showApp() {
        WebView.setWebContentsDebuggingEnabled(false);
        CookieManager.getInstance().setAcceptCookie(false);

        browser = new WebView(this);
        browser.setBackgroundColor(getColor(R.color.app_background));
        browser.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS);
        browser.setSaveEnabled(false);
        login = new LoginStore(this);
        alerts = new AgentAlerts(this);
        browser.setWebViewClient(new BundleClient(getAssets(), this::showReload, login, alerts));

        WebSettings settings = browser.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(false);
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        settings.setJavaScriptCanOpenWindowsAutomatically(false);
        settings.setSupportMultipleWindows(false);
        settings.setGeolocationEnabled(false);
        settings.setMixedContentMode(WebSettings.MIXED_CONTENT_NEVER_ALLOW);
        settings.setCacheMode(WebSettings.LOAD_NO_CACHE);

        setContentView(browser);
        browser.loadUrl(BundleClient.ENTRY_URL);
    }

    private void showReload(WebView exitedBrowser) {
        if (browser != exitedBrowser) {
            return;
        }
        destroyBrowser();
        FrameLayout screen = new FrameLayout(this);
        Button reload = new Button(this);
        reload.setText(R.string.reload);
        reload.setOnClickListener(view -> {
            showApp();
            alerts.resume();
        });
        screen.addView(reload, new FrameLayout.LayoutParams(
            ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER));
        setContentView(screen);
    }

    @Override
    @SuppressWarnings("deprecation") // Android 8 through 12 use this callback.
    public void onBackPressed() {
        dispatchBack();
    }

    private void dispatchBack() {
        WebView activeBrowser = browser;
        if (activeBrowser == null) {
            moveTaskToBack(true);
            return;
        }
        activeBrowser.evaluateJavascript("window.dispatchEvent(new Event('mobileback',{cancelable:true}))",
            unhandled -> {
                if (browser == activeBrowser && !"false".equals(unhandled)) {
                    moveTaskToBack(true);
                }
            });
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        if (browser != null) alerts.open(intent);
    }

    @Override
    public void onRequestPermissionsResult(int code, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(code, permissions, results);
        if (browser != null && code == AgentAlerts.PERMISSION) alerts.permissionResult();
    }

    @Override
    protected void onPause() {
        if (browser != null) {
            alerts.pause();
            if (!alerts.monitoring()) browser.onPause();
        }
        super.onPause();
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (browser != null) {
            browser.onResume();
            alerts.resume();
        }
    }

    @Override
    protected void onDestroy() {
        if (unregisterBack != null) {
            unregisterBack.run();
        }
        destroyBrowser();
        super.onDestroy();
    }

    private void destroyBrowser() {
        if (browser != null) {
            alerts.close();
            login.close();
            ((ViewGroup) browser.getParent()).removeView(browser);
            browser.destroy();
            browser = null;
        }
    }

    @TargetApi(Build.VERSION_CODES.TIRAMISU)
    private static final class SystemBack {
        static Runnable register(MainActivity activity) {
            OnBackInvokedDispatcher dispatcher = activity.getOnBackInvokedDispatcher();
            OnBackInvokedCallback callback = activity::dispatchBack;
            dispatcher.registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, callback);
            return () -> dispatcher.unregisterOnBackInvokedCallback(callback);
        }
    }
}
