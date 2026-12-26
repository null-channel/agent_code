package dev.agentcode.mobile;

import android.content.Context;
import android.content.SharedPreferences;
import android.net.Uri;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Base64;
import android.webkit.WebMessage;
import android.webkit.WebMessagePort;
import android.webkit.WebView;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.KeyStore;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/** One opaque encrypted login. Only the packaged main document receives a port. */
final class LoginStore extends WebMessagePort.WebMessageCallback {
    private static final String ALIAS = "agentcode.login.v1";
    private static final String KEYSTORE = "AndroidKeyStore";
    private static final ExecutorService STORAGE = Executors.newSingleThreadExecutor();
    private final SharedPreferences prefs;
    private WebMessagePort port;
    private WebView browser;

    LoginStore(Context context) {
        prefs = context.getSharedPreferences(ALIAS, Context.MODE_PRIVATE);
    }

    void attach(WebView view) {
        if (port != null || !BundleClient.ENTRY_URL.equals(view.getUrl())) return;
        WebMessagePort[] channel = view.createWebMessageChannel();
        port = channel[0];
        browser = view;
        port.setWebMessageCallback(this);
        view.postWebMessage(new WebMessage(ALIAS, new WebMessagePort[] {channel[1]}),
                Uri.parse("https://localhost"));
    }

    @Override
    public void onMessage(WebMessagePort sender, WebMessage message) {
        if (port == null) return;
        WebView view = browser;
        String request = message.getData();
        STORAGE.execute(() -> {
            String result = handle(request);
            view.post(() -> {
                if (port != null && browser == view) port.postMessage(new WebMessage(result));
            });
        });
    }

    void close() {
        browser = null;
        if (port != null) port.close();
        port = null;
    }

    private String handle(String request) {
        try {
            if ("read".equals(request)) return read();
            if ("forget".equals(request)) return prefs.edit().clear().commit() ? "ok" : "error";
            if (request != null && request.startsWith("save:") && request.length() <= 16384) {
                return save(request.substring(5)) ? "ok" : "error";
            }
        } catch (GeneralSecurityException | IOException | RuntimeException ignored) {
            // No plaintext fallback or exception details across the WebView boundary.
        }
        return "error";
    }

    private SecretKey key(boolean create) throws GeneralSecurityException, IOException {
        KeyStore store = KeyStore.getInstance(KEYSTORE);
        store.load(null);
        SecretKey existing = (SecretKey) store.getKey(ALIAS, null);
        if (existing != null) return existing;
        if (!create) throw new GeneralSecurityException("Missing device key");
        KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE);
        generator.init(new KeyGenParameterSpec.Builder(ALIAS,
                KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256).build());
        return generator.generateKey();
    }

    private boolean save(String login) throws GeneralSecurityException, IOException {
        Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
        cipher.init(Cipher.ENCRYPT_MODE, key(true));
        byte[] ciphertext = cipher.doFinal(login.getBytes(StandardCharsets.UTF_8));
        return prefs.edit()
                .putString("iv", Base64.encodeToString(cipher.getIV(), Base64.NO_WRAP))
                .putString("record", Base64.encodeToString(ciphertext, Base64.NO_WRAP))
                .commit();
    }

    private String read() throws GeneralSecurityException, IOException {
        String record = prefs.getString("record", null);
        if (record == null) return "empty";
        byte[] iv = Base64.decode(prefs.getString("iv", ""), Base64.NO_WRAP);
        Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
        cipher.init(Cipher.DECRYPT_MODE, key(false), new GCMParameterSpec(128, iv));
        return new String(cipher.doFinal(Base64.decode(record, Base64.NO_WRAP)), StandardCharsets.UTF_8);
    }
}
