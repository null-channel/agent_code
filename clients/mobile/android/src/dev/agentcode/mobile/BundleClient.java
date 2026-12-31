package dev.agentcode.mobile;

import android.content.res.AssetManager;
import android.net.Uri;
import android.net.http.SslError;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.SslErrorHandler;
import android.webkit.WebMessage;
import android.webkit.WebMessagePort;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebView;
import android.webkit.WebViewClient;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.HashMap;
import java.util.Map;
import java.util.function.Consumer;
import java.util.regex.Pattern;

final class BundleClient extends WebViewClient {
    static final String ENTRY_URL = "https://localhost/";

    private static final Pattern ASSET_PATH = Pattern.compile("/assets/[A-Za-z0-9][A-Za-z0-9._-]*");
    private static final String CONTENT_POLICY = "default-src 'none'; script-src 'self'; "
        + "style-src 'self'; img-src 'self'; font-src 'self'; connect-src wss:; "
        + "base-uri 'none'; form-action 'none'; frame-ancestors 'none'; worker-src 'none'";

    private final AssetManager assets;
    private final Consumer<WebView> onRendererExit;
    private final LoginStore login;
    private final AgentAlerts alerts;
    private boolean attached;

    BundleClient(AssetManager assets, Consumer<WebView> onRendererExit, LoginStore login, AgentAlerts alerts) {
        this.assets = assets;
        this.onRendererExit = onRendererExit;
        this.login = login;
        this.alerts = alerts;
    }

    @Override
    public void onPageFinished(WebView view, String url) {
        if (attached || !ENTRY_URL.equals(url) || !ENTRY_URL.equals(view.getUrl())) return;
        attached = true;
        WebMessagePort[] storage = view.createWebMessageChannel();
        WebMessagePort[] notifications = view.createWebMessageChannel();
        login.attach(view, storage[0]);
        alerts.attach(notifications[0]);
        view.postWebMessage(new WebMessage("agentcode.login.v1",
                new WebMessagePort[] {storage[1], notifications[1]}), Uri.parse("https://localhost"));
    }

    @Override
    public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
        // The Activity alone initiates the entry page load. Links stay in the app.
        return true;
    }

    @Override
    public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
        Uri url = request.getUrl();
        if (!"GET".equals(request.getMethod()) || !"https".equals(url.getScheme())
                || !"localhost".equals(url.getEncodedAuthority()) || url.getEncodedQuery() != null) {
            return error(403, "Forbidden");
        }

        String path = url.getEncodedPath();
        if (path == null) {
            return error(404, "Not Found");
        }
        if (request.isForMainFrame()) {
            if ("/".equals(path)) {
                return read("/index.html", "text/html", "UTF-8");
            }
            return error(404, "Not Found");
        }
        if (!ASSET_PATH.matcher(path).matches()) {
            return error(404, "Not Found");
        }

        String mimeType = assetMimeType(path);
        if (mimeType == null) {
            return error(404, "Not Found");
        }
        return read(path, mimeType, null);
    }

    @Override
    public void onReceivedSslError(WebView view, SslErrorHandler handler, SslError error) {
        handler.cancel();
    }

    @Override
    public boolean onRenderProcessGone(WebView view, RenderProcessGoneDetail detail) {
        onRendererExit.accept(view);
        return true;
    }

    private static String assetMimeType(String path) {
        String extension = path.substring(path.lastIndexOf('.') + 1);
        return switch (extension) {
            case "js", "mjs" -> "text/javascript";
            case "css" -> "text/css";
            case "svg" -> "image/svg+xml";
            case "png" -> "image/png";
            case "jpg", "jpeg" -> "image/jpeg";
            case "webp" -> "image/webp";
            case "woff" -> "font/woff";
            case "woff2" -> "font/woff2";
            default -> null;
        };
    }

    private WebResourceResponse read(String path, String mimeType, String encoding) {
        try {
            return response(mimeType, encoding, 200, "OK", assets.open("mobile" + path));
        } catch (IOException e) {
            return error(404, "Not Found");
        }
    }

    private static WebResourceResponse error(int status, String reason) {
        return response("text/plain", "UTF-8", status, reason, new ByteArrayInputStream(new byte[0]));
    }

    private static WebResourceResponse response(
            String mimeType, String encoding, int status, String reason, InputStream stream) {
        Map<String, String> headers = new HashMap<>();
        headers.put("Cache-Control", "no-store");
        headers.put("Content-Security-Policy", CONTENT_POLICY);
        headers.put("X-Content-Type-Options", "nosniff");
        return new WebResourceResponse(mimeType, encoding, status, reason, headers, stream);
    }
}
