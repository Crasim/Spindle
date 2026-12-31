package org.spindleapp.spindle;

import android.app.NativeActivity;
import android.os.Bundle;
import android.text.Editable;
import android.text.InputType;
import android.text.TextWatcher;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;
import android.widget.PopupWindow;
import android.graphics.drawable.ColorDrawable;
import android.view.Gravity;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebView;
import android.webkit.WebViewClient;

import java.io.ByteArrayInputStream;
import java.io.FilterInputStream;
import java.io.IOException;
import java.net.HttpURLConnection;
import java.net.Proxy;
import java.net.URL;
import java.util.HashMap;
import java.util.Map;

import java.util.concurrent.atomic.AtomicReference;

public final class SpindleActivity extends NativeActivity implements TextWatcher {
    static {
        // Register this library with ART for the Java-to-Rust callbacks.
        System.loadLibrary("spindle");
    }

    private WebView htmlPreview;
    private PopupWindow htmlPreviewWindow;
    private String htmlPreviewUrl;
    private boolean handlesBack;
    private android.window.OnBackInvokedCallback backCallback;
    private native void nativeBack();
    static native void nativeBackgroundState(boolean visible, boolean active);
    private native void nativeOpenReply(long chat);
    private static final int PICK_CONVERSATION = 7693;
    private static final int PICK_ATTACHMENT = 7694;
    private final AtomicReference<String> conversationFile = new AtomicReference<>();
    private final AtomicReference<String> attachmentFile = new AtomicReference<>();

    public void chooseConversationFile() {
        chooseDocument(PICK_CONVERSATION, conversationFile);
    }

    public void chooseAttachmentFile() {
        chooseDocument(PICK_ATTACHMENT, attachmentFile);
    }

    private void chooseDocument(int request, AtomicReference<String> output) {
        runOnUiThread(() -> {
            android.content.Intent picker = new android.content.Intent(android.content.Intent.ACTION_OPEN_DOCUMENT)
                    .addCategory(android.content.Intent.CATEGORY_OPENABLE)
                    .setType("*/*");
            try {
                startActivityForResult(picker, request);
            } catch (android.content.ActivityNotFoundException error) {
                output.set("error:Android could not open the file picker.");
            }
        });
    }

    public String takeConversationFile() {
        return conversationFile.getAndSet(null);
    }

    public String takeAttachmentFile() {
        return attachmentFile.getAndSet(null);
    }

    public boolean microphonePermission() {
        String permission = android.Manifest.permission.RECORD_AUDIO;
        if (checkSelfPermission(permission) == android.content.pm.PackageManager.PERMISSION_GRANTED) return true;
        runOnUiThread(() -> requestPermissions(new String[] {permission}, 7695));
        return false;
    }

    @Override
    protected void onActivityResult(int request, int result, android.content.Intent data) {
        super.onActivityResult(request, result, data);
        boolean attachment = request == PICK_ATTACHMENT;
        if (!attachment && request != PICK_CONVERSATION) return;
        if (result != RESULT_OK || data == null || data.getData() == null) {
            if (attachment) attachmentFile.set("cancel");
            return;
        }
        AtomicReference<String> destination = attachment ? attachmentFile : conversationFile;
        android.net.Uri uri = data.getData();
        new Thread(() -> {
            java.io.File copy = null;
            try {
                String title = documentName(uri);
                boolean note = !attachment && title.toLowerCase(java.util.Locale.ROOT).endsWith(".md");
                int dot = title.lastIndexOf('.');
                String suffix = attachment && dot >= 0 && title.substring(dot).matches("[.][a-zA-Z0-9]{1,12}") ? title.substring(dot) : note ? ".md" : ".tmp";
                String prefix = attachment ? "chat-attach-" : "chat-import-";
                copy = java.io.File.createTempFile(prefix, suffix, getFilesDir());
                try (java.io.InputStream input = getContentResolver().openInputStream(uri);
                     java.io.OutputStream output = new java.io.FileOutputStream(copy)) {
                    if (input == null) throw new IOException("Unreadable document");
                    byte[] buffer = new byte[32 * 1024];
                    long size = 0;
                    int count;
                    long limit = (attachment ? 16L : 64L) * 1024 * 1024;
                    while ((count = input.read(buffer)) != -1) {
                        size += count;
                        if (size > limit) throw new IOException("Document exceeds the size limit");
                        output.write(buffer, 0, count);
                    }
                }
                String previous = destination.getAndSet("file:" + copy.getName() + (attachment || note ? "\n" + title : ""));
                if (previous != null && previous.startsWith("file:")) {
                    String stored = previous.substring(5).split("\n", 2)[0];
                    if (stored.startsWith(prefix)) new java.io.File(getFilesDir(), stored).delete();
                }
            } catch (IOException | SecurityException error) {
                if (copy != null) copy.delete();
                destination.set("error:Could not read the selected file (maximum " + (attachment ? "16" : "64") + " MB).");
            }
        }, "spindle-conversation-import").start();
    }

    private String documentName(android.net.Uri uri) {
        String column = android.provider.OpenableColumns.DISPLAY_NAME;
        try (android.database.Cursor cursor = getContentResolver().query(uri, new String[] {column}, null, null, null)) {
            if (cursor != null && cursor.moveToFirst()) {
                String label = cursor.getString(0);
                if (label != null && !label.isEmpty()) return label.replaceAll("[\\p{Cntrl}]", "_");
            }
        }
        return "Attachment.txt";
    }

    @Override
    protected void onStart() {
        super.onStart();
        SpindleBackgroundService.setVisible(true);
    }

    @Override
    protected void onResume() {
        super.onResume();
        startBackgroundServiceIfEnabled();
    }

    @Override
    protected void onStop() {
        SpindleBackgroundService.setVisible(false);
        super.onStop();
    }

    @Override
    protected void onNewIntent(android.content.Intent intent) {
        super.onNewIntent(intent);
        openReply(intent);
    }

    private void openReply(android.content.Intent intent) {
        android.net.Uri uri = intent == null ? null : intent.getData();
        if (uri == null || !"spindle".equals(uri.getScheme()) || !"reply".equals(uri.getHost())) return;
        try {
            long chat = Long.parseLong(uri.getLastPathSegment());
            if (chat >= 0) nativeOpenReply(chat);
        } catch (NumberFormatException ignored) { }
    }

    private void startBackgroundServiceIfEnabled() {
        if (!SpindleBackgroundService.enabled(this) || SpindleBackgroundService.active()) return;
        try {
            startForegroundService(new android.content.Intent(this, SpindleBackgroundService.class));
        } catch (RuntimeException error) {
            android.util.Log.w("Spindle", "Background work unavailable", error);
        }
    }

    public void setBackgroundEnabled(boolean enabled) {
        runOnUiThread(() -> {
            SpindleBackgroundService.setEnabled(this, enabled);
            if (enabled) {
                startBackgroundServiceIfEnabled();
                requestBackgroundNotifications();
            } else {
                stopService(new android.content.Intent(this, SpindleBackgroundService.class));
            }
        });
    }

    public void setBackgroundBusy(boolean busy) {
        runOnUiThread(() -> SpindleBackgroundService.setBusy(busy));
    }

    public void notifyBackgroundReply(long chat) {
        runOnUiThread(() -> SpindleBackgroundService.notifyReply(chat));
    }

    public int backgroundStatus() {
        android.os.PowerManager power = getSystemService(android.os.PowerManager.class);
        return (SpindleBackgroundService.enabled(this) ? 1 : 0)
                | (SpindleBackgroundService.active() ? 2 : 0)
                | (SpindleBackgroundService.repliesEnabled(this) ? 4 : 0)
                | (power.isIgnoringBatteryOptimizations(getPackageName()) ? 8 : 0);
    }

    private void requestBackgroundNotifications() {
        if (android.os.Build.VERSION.SDK_INT >= 33
                && checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS)
                        != android.content.pm.PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[] {android.Manifest.permission.POST_NOTIFICATIONS}, 562);
        }
    }

    public void openBackgroundSettings(boolean notifications) {
        runOnUiThread(() -> {
            android.content.Intent intent = notifications
                    ? new android.content.Intent(android.provider.Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                            .putExtra(android.provider.Settings.EXTRA_APP_PACKAGE, getPackageName())
                    : new android.content.Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                            android.net.Uri.fromParts("package", getPackageName(), null));
            startActivity(intent);
        });
    }

    public void setBackNavigation(boolean enabled) {
        runOnUiThread(() -> {
            if (handlesBack == enabled || isDestroyed()) return;
            handlesBack = enabled;
            if (android.os.Build.VERSION.SDK_INT >= 33) {
                if (enabled) {
                    backCallback = this::nativeBack;
                    getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                            android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT, backCallback);
                } else if (backCallback != null) {
                    getOnBackInvokedDispatcher().unregisterOnBackInvokedCallback(backCallback);
                    backCallback = null;
                }
            }
        });
    }

    @Override
    public void onBackPressed() {
        if (handlesBack) {
            nativeBack();
        } else if (SpindleBackgroundService.active()) {
            moveTaskToBack(true);
        } else {
            super.onBackPressed();
        }
    }

    private static final int WEB_LOCATION_PERMISSION = 561;
    private long pendingWebLocation;
    private static native void nativeWebLocation(long id, double latitude, double longitude, double accuracy);

    public void requestWebLocation(long id) {
        runOnUiThread(() -> {
            if (checkSelfPermission(android.Manifest.permission.ACCESS_COARSE_LOCATION)
                    == android.content.pm.PackageManager.PERMISSION_GRANTED) {
                readWebLocation(id);
            } else {
                pendingWebLocation = id;
                requestPermissions(new String[] {android.Manifest.permission.ACCESS_COARSE_LOCATION}, WEB_LOCATION_PERMISSION);
            }
        });
    }

    @Override
    public void onRequestPermissionsResult(int request, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(request, permissions, results);
        if (request != WEB_LOCATION_PERMISSION || pendingWebLocation == 0) return;
        long id = pendingWebLocation;
        pendingWebLocation = 0;
        if (results.length > 0 && results[0] == android.content.pm.PackageManager.PERMISSION_GRANTED) {
            readWebLocation(id);
        } else {
            nativeWebLocation(id, Double.NaN, Double.NaN, Double.NaN);
        }
    }

    private void readWebLocation(long id) {
        android.location.LocationManager manager = getSystemService(android.location.LocationManager.class);
        if (manager == null) {
            nativeWebLocation(id, Double.NaN, Double.NaN, Double.NaN);
            return;
        }
        java.util.List<String> providers = manager.getProviders(true);
        String provider = providers.contains("fused") ? "fused" :
            providers.contains(android.location.LocationManager.NETWORK_PROVIDER) ? android.location.LocationManager.NETWORK_PROVIDER :
            providers.contains(android.location.LocationManager.GPS_PROVIDER) ? android.location.LocationManager.GPS_PROVIDER : null;
        if (provider == null) {
            nativeWebLocation(id, Double.NaN, Double.NaN, Double.NaN);
            return;
        }
        final boolean[] finished = {false};
        android.os.Handler timer = new android.os.Handler(getMainLooper());
        android.location.LocationListener listener = new android.location.LocationListener() {
            @Override public void onLocationChanged(android.location.Location position) {
                if (finished[0]) return;
                finished[0] = true;
                manager.removeUpdates(this);
                nativeWebLocation(id, position.getLatitude(), position.getLongitude(), position.getAccuracy());
            }
            @Override public void onProviderEnabled(String name) { }
            @Override public void onProviderDisabled(String name) { }
            @Override public void onStatusChanged(String name, int status, Bundle extras) { }
        };
        try {
            manager.requestLocationUpdates(provider, 0L, 0f, listener, getMainLooper());
            timer.postDelayed(() -> {
                if (finished[0]) return;
                finished[0] = true;
                manager.removeUpdates(listener);
                nativeWebLocation(id, Double.NaN, Double.NaN, Double.NaN);
            }, 12000L);
        } catch (SecurityException | IllegalArgumentException e) {
            nativeWebLocation(id, Double.NaN, Double.NaN, Double.NaN);
        }
    }

    public void showHtmlPreview(String url, String scope, int x, int y, int width, int height) {
        runOnUiThread(() -> {
            if (htmlPreview == null || !url.equals(htmlPreviewUrl)) {
                removeHtmlPreview();
                WebView web = new WebView(this);
                // NativeActivity's EGL surface and WebView's hardware overlay compete on
                // some GPUs. Draw the WebView into its child window's software layer.
                web.setLayerType(View.LAYER_TYPE_SOFTWARE, null);
                android.webkit.WebSettings settings = web.getSettings();
                settings.setJavaScriptEnabled(true);
                settings.setBlockNetworkLoads(true);
                settings.setAllowFileAccess(false);
                settings.setAllowContentAccess(false);
                settings.setGeolocationEnabled(false);
                web.setWebViewClient(new WebViewClient() {
                    @Override
                    public void onReceivedError(WebView view, WebResourceRequest request,
                            android.webkit.WebResourceError error) {
                        if (request.isForMainFrame()) {
                            android.util.Log.w("Spindle", "HTML preview load failed: " + error.getDescription());
                        }
                    }

                    @Override
                    public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                        return !request.getUrl().toString().startsWith(scope);
                    }

                    @Override
                    public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
                        String address = request.getUrl().toString();
                        if (!address.startsWith(scope) || !"GET".equals(request.getMethod())) {
                            return unavailablePreviewResource();
                        }
                        return previewResource(address);
                    }
                });
                htmlPreview = web;
                htmlPreviewUrl = url;
                // NativeActivity hands its main surface to Rust. Use a child window for the
                // WebView so Android can draw it above the matching area of the Rust panel.
                PopupWindow preview = new PopupWindow(web, width, height, false);
                preview.setBackgroundDrawable(new ColorDrawable(android.graphics.Color.WHITE));
                preview.setInputMethodMode(PopupWindow.INPUT_METHOD_NOT_NEEDED);
                if (android.os.Build.VERSION.SDK_INT >= 29) {
                    preview.setFocusable(true);
                    preview.setTouchModal(false);
                }
                htmlPreviewWindow = preview;
                preview.showAtLocation(getWindow().getDecorView(), Gravity.TOP | Gravity.LEFT, x, y);
                web.loadUrl(url);
            } else {
                htmlPreviewWindow.update(x, y, width, height);
            }
        });
    }

    public void hideHtmlPreview() {
        runOnUiThread(this::removeHtmlPreview);
    }

    private void removeHtmlPreview() {
        if (htmlPreview == null) return;
        htmlPreviewWindow.dismiss();
        htmlPreviewWindow = null;
        htmlPreview.destroy();
        htmlPreview = null;
        htmlPreviewUrl = null;
    }

    private static WebResourceResponse unavailablePreviewResource() {
        return new WebResourceResponse("text/plain", "UTF-8", 404, "Not Found",
                java.util.Collections.emptyMap(), new ByteArrayInputStream(new byte[0]));
    }

    private static WebResourceResponse previewResource(String address) {
        HttpURLConnection connection = null;
        try {
            connection = (HttpURLConnection) new URL(address).openConnection(Proxy.NO_PROXY);
            connection.setInstanceFollowRedirects(false);
            connection.setConnectTimeout(3000);
            connection.setReadTimeout(5000);
            if (connection.getResponseCode() != 200) {
                connection.disconnect();
                return unavailablePreviewResource();
            }
            String type = connection.getContentType();
            String mime = type.split(";", 2)[0];
            String encoding = type.contains("charset=utf-8") ? "UTF-8" : null;
            Map<String, String> headers = new HashMap<>();
            for (String name : new String[]{"Content-Security-Policy", "Access-Control-Allow-Origin",
                    "Cache-Control", "Referrer-Policy", "X-Content-Type-Options"}) {
                String value = connection.getHeaderField(name);
                if (value != null) headers.put(name, value);
            }
            HttpURLConnection current = connection;
            return new WebResourceResponse(mime, encoding, 200, "OK", headers,
                    new FilterInputStream(current.getInputStream()) {
                        @Override public void close() throws IOException {
                            try { super.close(); } finally { current.disconnect(); }
                        }
                    });
        } catch (IOException error) {
            if (connection != null) connection.disconnect();
            return unavailablePreviewResource();
        }
    }

    @Override
    protected void onDestroy() {
        removeHtmlPreview();
        if (isFinishing()) {
            stopService(new android.content.Intent(this, SpindleBackgroundService.class));
        }
        super.onDestroy();
    }

    public void copyChatSelection(String text) {
        runOnUiThread(() -> {
            android.content.ClipboardManager clipboard =
                (android.content.ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
            clipboard.setPrimaryClip(android.content.ClipData.newPlainText("Spindle", text));
        });
    }

    public String buildApk(String request) {
        return org.spindleapp.spindle.builder.ApkBuilder.build(this, request);
    }

    public String openUpdateApk(String version) {
        try {
            java.io.File apk = UpdateApkProvider.file(this, version);
            android.content.pm.PackageManager packages = getPackageManager();
            android.content.pm.PackageInfo update = packages.getPackageArchiveInfo(apk.getPath(), 0);
            if (update == null || !getPackageName().equals(update.packageName)) {
                return "This download is not a Spindle APK.";
            }
            android.content.pm.PackageInfo installed = packages.getPackageInfo(getPackageName(), 0);
            if (apkVersion(update) <= apkVersion(installed)) {
                return "This APK build is already installed or older than your current build.";
            }
        } catch (IOException | android.content.pm.PackageManager.NameNotFoundException error) {
            return "Android could not inspect the downloaded APK.";
        }
        java.util.concurrent.FutureTask<String> open = new java.util.concurrent.FutureTask<>(() -> {
            android.content.Intent intent = new android.content.Intent(android.content.Intent.ACTION_VIEW)
                    .setDataAndType(UpdateApkProvider.uri(this, version), UpdateApkProvider.MIME)
                    .addFlags(android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION);
            try {
                startActivity(intent);
                return "";
            } catch (android.content.ActivityNotFoundException error) {
                return "Android’s package installer is unavailable.";
            } catch (SecurityException error) {
                return "Android blocked the installer. Allow installs from Spindle in Android Settings and try again.";
            }
        });
        runOnUiThread(open);
        try {
            return open.get(5, java.util.concurrent.TimeUnit.SECONDS);
        } catch (Exception error) {
            open.cancel(false);
            return "Android could not open the package installer.";
        }
    }

    private static long apkVersion(android.content.pm.PackageInfo info) {
        return android.os.Build.VERSION.SDK_INT >= 28 ? info.getLongVersionCode() : info.versionCode;
    }

    public String downloadFile(String name, byte[] bytes) throws Exception {
        String lower = name.toLowerCase(java.util.Locale.ROOT);
        boolean markdown = lower.endsWith(".md");
        boolean text = markdown || lower.endsWith(".diff");
        boolean safeTextName = text && name.length() <= 160 && !name.startsWith(".")
                && name.indexOf('/') < 0 && name.indexOf('\\') < 0
                && name.chars().noneMatch(Character::isISOControl);
        boolean archive = name.matches("Spindle-(chat|data|chats|notes)-[0-9.-]{1,72}[.](json|zip)");
        if (!safeTextName && !archive && !name.matches("[a-zA-Z0-9][a-zA-Z0-9_.-]{0,95}[.](apk|exe|elf)")) {
            throw new IllegalArgumentException("Invalid download name");
        }
        if (android.os.Build.VERSION.SDK_INT < 29) {
            java.io.File folder = getExternalFilesDir(android.os.Environment.DIRECTORY_DOWNLOADS);
            if (folder == null) throw new java.io.IOException("Downloads storage is unavailable");
            java.io.File file = new java.io.File(folder, name);
            java.nio.file.Files.write(file.toPath(), bytes, java.nio.file.StandardOpenOption.CREATE_NEW);
            return file.getAbsolutePath();
        }
        android.content.ContentResolver resolver = getContentResolver();
        android.content.ContentValues values = new android.content.ContentValues();
        values.put(android.provider.MediaStore.Downloads.DISPLAY_NAME, name);
        String mime = name.endsWith(".apk") ? "application/vnd.android.package-archive"
                : archive ? (lower.endsWith(".zip") ? "application/zip" : "application/json")
                : markdown ? "text/markdown" : text ? "text/plain" : "application/octet-stream";
        values.put(android.provider.MediaStore.Downloads.MIME_TYPE, mime);
        values.put(android.provider.MediaStore.Downloads.RELATIVE_PATH, android.os.Environment.DIRECTORY_DOWNLOADS);
        values.put(android.provider.MediaStore.Downloads.IS_PENDING, 1);
        android.net.Uri uri = resolver.insert(android.provider.MediaStore.Downloads.EXTERNAL_CONTENT_URI, values);
        if (uri == null) throw new java.io.IOException("Could not create the download");
        try {
            try (java.io.OutputStream output = resolver.openOutputStream(uri)) {
                if (output == null) throw new java.io.IOException("Could not open the download");
                output.write(bytes);
            }
            values.clear();
            values.put(android.provider.MediaStore.Downloads.IS_PENDING, 0);
            resolver.update(uri, values, null, null);
            try (android.database.Cursor row = resolver.query(uri,
                    new String[]{android.provider.MediaStore.Downloads.DISPLAY_NAME}, null, null, null)) {
                if (row != null && row.moveToFirst()) name = row.getString(0);
            }
            return "Downloads/" + name;
        } catch (Exception error) {
            resolver.delete(uri, null, null);
            throw error;
        }
    }

    // This key belongs to the installed app and stays in Android Keystore.
    private static final String PROVIDER_KEY = "spindle-provider-credentials-v1";

    public synchronized byte[] protectProviderCredential(byte[] input, boolean encrypt)
            throws Exception {
        java.security.KeyStore store = java.security.KeyStore.getInstance("AndroidKeyStore");
        store.load(null);
        javax.crypto.SecretKey key = (javax.crypto.SecretKey) store.getKey(PROVIDER_KEY, null);
        if (encrypt && key == null) {
            javax.crypto.KeyGenerator generator = javax.crypto.KeyGenerator.getInstance(
                android.security.keystore.KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
            generator.init(new android.security.keystore.KeyGenParameterSpec.Builder(PROVIDER_KEY,
                android.security.keystore.KeyProperties.PURPOSE_ENCRYPT |
                android.security.keystore.KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(android.security.keystore.KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(android.security.keystore.KeyProperties.ENCRYPTION_PADDING_NONE)
                .build());
            key = generator.generateKey();
        }
        if (key == null) throw new java.security.KeyStoreException("Credential key is unavailable");
        javax.crypto.Cipher cipher = javax.crypto.Cipher.getInstance("AES/GCM/NoPadding");
        if (!encrypt) {
            if (input.length < 28) throw new IllegalArgumentException("Invalid credential");
            cipher.init(javax.crypto.Cipher.DECRYPT_MODE, key,
                new javax.crypto.spec.GCMParameterSpec(128, input, 0, 12));
            return cipher.doFinal(input, 12, input.length - 12);
        }
        cipher.init(javax.crypto.Cipher.ENCRYPT_MODE, key);
        byte[] iv = cipher.getIV();
        if (iv.length != 12) throw new java.security.GeneralSecurityException("Unexpected IV length");
        byte[] payload = cipher.doFinal(input);
        byte[] sealed = java.util.Arrays.copyOf(iv, iv.length + payload.length);
        System.arraycopy(payload, 0, sealed, iv.length, payload.length);
        return sealed;
    }

    // Rust draws the text fields. The EditText supplies the Android input connection.
    private EditText editor;
    private View nativeView;
    private int revision;
    private int editorMode;
    private boolean applying;
    private boolean composerShowPending;
    private final Runnable showComposerKeyboard = this::showComposerKeyboardIfReady;
    private final AtomicReference<String[]> snapshot = new AtomicReference<>();

    private static final class ComposerEditor extends EditText {
        private final SpindleActivity activity;

        ComposerEditor(SpindleActivity activity) {
            super(activity);
            this.activity = activity;
        }

        @Override
        protected void onSelectionChanged(int start, int end) {
            super.onSelectionChanged(start, end);
            if (activity != null) activity.publish();
        }
    }

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        openReply(getIntent());
        ViewGroup content = findViewById(android.R.id.content);
        nativeView = content.getChildAt(0);
        editor = new ComposerEditor(this);
        editor.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE
                | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES | InputType.TYPE_TEXT_FLAG_AUTO_CORRECT);
        editor.setImeOptions(EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_FULLSCREEN);
        editor.setFocusableInTouchMode(true);
        editor.setAlpha(0);
        editor.setSaveEnabled(false);
        editor.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        editor.setVisibility(View.INVISIBLE);
        editor.addTextChangedListener(this);
        content.addView(editor, new ViewGroup.LayoutParams(1, 1));
    }

    @Override
    public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (focused && composerShowPending && editor != null) {
            editor.post(showComposerKeyboard);
        }
    }

    private void showComposerKeyboardIfReady() {
        if (!composerShowPending || revision == 0 || editor == null
                || !editor.isShown() || !editor.hasWindowFocus()) return;
        if (!editor.hasFocus() && !editor.requestFocus()) return;
        composerShowPending = false;
        if (android.os.Build.VERSION.SDK_INT >= 30) {
            WindowInsetsController controller = editor.getWindowInsetsController();
            if (controller != null) {
                controller.show(WindowInsets.Type.ime());
                return;
            }
        }
        InputMethodManager keyboard = getSystemService(InputMethodManager.class);
        if (keyboard != null) keyboard.showSoftInput(editor, 0);
    }

    @Override
    public void beforeTextChanged(CharSequence text, int start, int count, int after) {}

    @Override
    public void onTextChanged(CharSequence text, int start, int before, int count) {}

    @Override
    public void afterTextChanged(Editable text) {
        publish();
    }

    private void publish() {
        if (editor != null && revision != 0 && !applying) {
            snapshot.set(new String[] {Integer.toString(revision), editor.getText().toString(),
                    Integer.toString(editor.getSelectionStart()), Integer.toString(editor.getSelectionEnd())});
        }
    }

    // Called from the render thread. View and Editable operations run on Android's UI thread.
    public void setComposerIme(int version, String text, int start, int end, boolean show, int mode) {
        runOnUiThread(() -> {
            if (editor == null) return;
            boolean opening = editor.getVisibility() != View.VISIBLE;
            revision = version;
            applying = true;
            try {
                if (mode != editorMode) {
                    editorMode = mode;
                    editor.setSingleLine(mode != 0);
                    int inputType = InputType.TYPE_CLASS_TEXT;
                    if (mode == 0) {
                        inputType |= InputType.TYPE_TEXT_FLAG_MULTI_LINE
                                | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
                                | InputType.TYPE_TEXT_FLAG_AUTO_CORRECT;
                    } else if (mode == 2) {
                        inputType |= InputType.TYPE_TEXT_VARIATION_PASSWORD
                                | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS;
                    }
                    editor.setInputType(inputType);
                    editor.setImeOptions(EditorInfo.IME_FLAG_NO_EXTRACT_UI
                            | EditorInfo.IME_FLAG_NO_FULLSCREEN
                            | (mode == 2 ? EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING : 0));
                }
                if (!text.contentEquals(editor.getText())) editor.setText(text);
                int len = editor.length();
                editor.setSelection(Math.max(0, Math.min(start, len)), Math.max(0, Math.min(end, len)));
                if (opening) editor.setVisibility(View.VISIBLE);
                if (!editor.hasFocus()) editor.requestFocus();
                if (opening || show) {
                    composerShowPending = true;
                    editor.removeCallbacks(showComposerKeyboard);
                    editor.post(showComposerKeyboard);
                }
            } finally {
                applying = false;
            }
        });
    }

    public String[] takeComposerIme() {
        return snapshot.getAndSet(null);
    }

    public void closeComposerIme() {
        runOnUiThread(() -> {
            if (editor == null || editor.getVisibility() != View.VISIBLE) return;
            revision = 0;
            composerShowPending = false;
            editor.removeCallbacks(showComposerKeyboard);
            getSystemService(InputMethodManager.class)
                    .hideSoftInputFromWindow(editor.getWindowToken(), 0);
            editor.clearFocus();
            editor.setVisibility(View.INVISIBLE);
            editor.setText("");
            snapshot.set(null);
            if (nativeView != null) nativeView.requestFocus();
        });
    }

    // Speech with Android's own voices and recognizer. With onDeviceOnly, only voices and
    // recognition that work without the internet are used, so nothing said leaves the phone.

    private android.speech.tts.TextToSpeech tts;
    private volatile int ttsStatus = Integer.MIN_VALUE;

    /** Render text to a WAV file. Returns "" when done, or "error:<reason>". Not on the UI thread. */
    public String speakToFile(String text, String path, boolean onDeviceOnly) {
        try {
            if (tts == null || ttsStatus != android.speech.tts.TextToSpeech.SUCCESS) {
                final java.util.concurrent.CountDownLatch ready = new java.util.concurrent.CountDownLatch(1);
                runOnUiThread(() -> tts = new android.speech.tts.TextToSpeech(this, status -> {
                    ttsStatus = status;
                    ready.countDown();
                }));
                if (!ready.await(15, java.util.concurrent.TimeUnit.SECONDS)) {
                    return "error:Android's text-to-speech didn't start";
                }
            }
            if (ttsStatus != android.speech.tts.TextToSpeech.SUCCESS) {
                return "error:Android's text-to-speech isn't available. Check Settings › Accessibility › Text-to-speech output.";
            }
            if (onDeviceOnly) {
                android.speech.tts.Voice chosen = null;
                android.speech.tts.Voice current = tts.getVoice();
                if (current != null && offline(current)) {
                    chosen = current;
                }
                java.util.Set<android.speech.tts.Voice> voices = tts.getVoices();
                if (chosen == null && voices != null) {
                    String language = java.util.Locale.getDefault().getLanguage();
                    for (android.speech.tts.Voice voice : voices) {
                        if (offline(voice) && voice.getLocale().getLanguage().equals(language)) {
                            chosen = voice;
                            break;
                        }
                    }
                }
                if (chosen == null) {
                    return "error:No voice on this phone works without the internet. Download one in Android's text-to-speech settings, or turn off Keep my voice on this phone.";
                }
                tts.setVoice(chosen);
            }
            final java.util.concurrent.CountDownLatch done = new java.util.concurrent.CountDownLatch(1);
            final String[] failed = {null};
            tts.setOnUtteranceProgressListener(new android.speech.tts.UtteranceProgressListener() {
                @Override public void onStart(String id) { }
                @Override public void onDone(String id) { done.countDown(); }
                @Override public void onError(String id) {
                    failed[0] = "error:Android couldn't speak it";
                    done.countDown();
                }
                @Override public void onError(String id, int code) {
                    failed[0] = "error:Android couldn't speak it (" + code + ")";
                    done.countDown();
                }
            });
            String id = "spindle-" + System.nanoTime();
            int queued = tts.synthesizeToFile(text, new Bundle(), new java.io.File(path), id);
            if (queued != android.speech.tts.TextToSpeech.SUCCESS) {
                return "error:Android couldn't start speaking";
            }
            if (!done.await(180, java.util.concurrent.TimeUnit.SECONDS)) {
                return "error:Android took too long to speak it";
            }
            return failed[0] == null ? "" : failed[0];
        } catch (Exception e) {
            return "error:" + e;
        }
    }

    private static boolean offline(android.speech.tts.Voice voice) {
        return !voice.isNetworkConnectionRequired()
            && !voice.getFeatures().contains(android.speech.tts.TextToSpeech.Engine.KEY_FEATURE_NETWORK_SYNTHESIS);
    }

    private android.speech.SpeechRecognizer recognizer;
    private final AtomicReference<String> dictation = new AtomicReference<>(null);
    private volatile long dictationId;
    private boolean dictationDone;

    // Keep only the newest hypothesis. A late callback cannot replace a final
    // result or write to a different recording (including a notebook session).
    private synchronized void reportDictation(long id, String value) {
        if (id != dictationId || dictationDone) return;
        dictationDone = !value.startsWith("partial:");
        dictation.set(value);
    }

    /** Start listening; the result comes back through takeDictation. */
    public synchronized long startDictation(final boolean onDeviceOnly, final boolean preview) {
        final long id = ++dictationId;
        dictationDone = false;
        dictation.set(null);
        runOnUiThread(() -> {
            if (id != dictationId) return;
            try {
                if (recognizer != null) {
                    recognizer.destroy();
                    recognizer = null;
                }
                if (onDeviceOnly) {
                    if (android.os.Build.VERSION.SDK_INT < 31
                        || !android.speech.SpeechRecognizer.isOnDeviceRecognitionAvailable(this)) {
                        reportDictation(id, "error:This phone can't recognize speech on the device. Turn off Keep my voice on this phone, or use a speech server.");
                        return;
                    }
                    recognizer = android.speech.SpeechRecognizer.createOnDeviceSpeechRecognizer(this);
                } else {
                    if (!android.speech.SpeechRecognizer.isRecognitionAvailable(this)) {
                        reportDictation(id, "error:This phone has no speech recognition service.");
                        return;
                    }
                    recognizer = android.speech.SpeechRecognizer.createSpeechRecognizer(this);
                }
                recognizer.setRecognitionListener(new android.speech.RecognitionListener() {
                    @Override public void onReadyForSpeech(Bundle params) { }
                    @Override public void onBeginningOfSpeech() { }
                    @Override public void onRmsChanged(float rms) { }
                    @Override public void onBufferReceived(byte[] buffer) { }
                    @Override public void onEndOfSpeech() { }
                    @Override public void onPartialResults(Bundle results) {
                        if (!preview || results == null) return;
                        java.util.ArrayList<String> found =
                            results.getStringArrayList(android.speech.SpeechRecognizer.RESULTS_RECOGNITION);
                        if (found != null && !found.isEmpty() && found.get(0) != null && !found.get(0).isEmpty()) {
                            reportDictation(id, "partial:" + found.get(0));
                        }
                    }
                    @Override public void onEvent(int type, Bundle params) { }
                    @Override public void onResults(Bundle results) {
                        java.util.ArrayList<String> found =
                            results.getStringArrayList(android.speech.SpeechRecognizer.RESULTS_RECOGNITION);
                        reportDictation(id, "text:" + (found == null || found.isEmpty() ? "" : found.get(0)));
                    }
                    @Override public void onError(int code) {
                        String reason;
                        switch (code) {
                            case android.speech.SpeechRecognizer.ERROR_NO_MATCH:
                            case android.speech.SpeechRecognizer.ERROR_SPEECH_TIMEOUT:
                                reason = "text:";
                                break;
                            case android.speech.SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS:
                                reason = "error:Allow microphone access, then tap the microphone again.";
                                break;
                            case android.speech.SpeechRecognizer.ERROR_NETWORK:
                            case android.speech.SpeechRecognizer.ERROR_NETWORK_TIMEOUT:
                                reason = "error:Speech recognition needs the internet on this phone.";
                                break;
                            default:
                                reason = "error:Speech recognition stopped (" + code + ")";
                        }
                        reportDictation(id, reason);
                    }
                });
                android.content.Intent intent = new android.content.Intent(android.speech.RecognizerIntent.ACTION_RECOGNIZE_SPEECH);
                intent.putExtra(android.speech.RecognizerIntent.EXTRA_PARTIAL_RESULTS, preview);
                intent.putExtra(android.speech.RecognizerIntent.EXTRA_LANGUAGE_MODEL,
                    android.speech.RecognizerIntent.LANGUAGE_MODEL_FREE_FORM);
                if (onDeviceOnly) {
                    intent.putExtra(android.speech.RecognizerIntent.EXTRA_PREFER_OFFLINE, true);
                }
                recognizer.startListening(intent);
            } catch (Exception e) {
                reportDictation(id, "error:" + e);
            }
        });
        return id;
    }

    public void stopDictation(long id) {
        runOnUiThread(() -> {
            if (id == dictationId && recognizer != null) {
                recognizer.stopListening();
            }
        });
    }

    public synchronized void cancelDictation(long id) {
        if (id != dictationId) return;
        dictationDone = true;
        dictation.set(null);
        runOnUiThread(() -> {
            if (id == dictationId && recognizer != null) {
                recognizer.cancel();
            }
        });
    }

    /** The latest partial, final text or error, or null if nothing changed. */
    public synchronized String takeDictation(long id) {
        if (id != dictationId) return "error:Another microphone session started.";
        return dictation.getAndSet(null);
    }
}
