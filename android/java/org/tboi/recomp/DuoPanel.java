package org.tboi.recomp;

import android.annotation.SuppressLint;
import android.app.Presentation;
import android.content.Context;
import android.graphics.Color;
import android.hardware.display.DisplayManager;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.util.Log;
import android.view.Display;
import android.view.HapticFeedbackConstants;
import android.view.KeyEvent;
import android.view.WindowManager;
import android.webkit.JavascriptInterface;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;

import org.json.JSONObject;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.util.HashMap;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Isaac Duo: the second screen. A Presentation on the other display
 * holding a WebView page (assets/panel) that draws with the game's own art, read from the player's
 * game files by GameArchive. What it shows comes from the game itself: a snapshot that the game's
 * Lua API returns between frames (native_lua_state_duo.c, assets/panel/snapshot.lua).
 *
 * Without a second display none of this runs and the game is the same as ever.
 */
final class DuoPanel extends Presentation {
    private static final String TAG = "IsaacDuo";
    private static final String HOST = "https://isaacduo.local/";

    private final IsaacActivity act;
    private static String startLang; // the game reads it once, at start
    private final Handler ui = new Handler(Looper.getMainLooper());
    private WebView web;
    private boolean ready, running;
    private int lastMode = -99, lastMenu = -1;
    private static volatile GameArchive.Set archives;
    private static final Map<String, byte[]> cache = new ConcurrentHashMap<>();

    private final Runnable tick = new Runnable() {
        @Override public void run() {
            if (!running) return;
            frame();
            devScript();
            ui.postDelayed(this, 100);
        }
    };

    DuoPanel(IsaacActivity act, Display display) {
        super(act, display);
        this.act = act;
        if (startLang == null) startLang = GameLanguage.current(act);
    }

    /** The display to draw on: a presentation display, else any that is not the main one. */
    static Display findSecondDisplay(Context ctx) {
        return findOtherDisplay(ctx, null);
    }

    /** Any display other than {@code exclude} (defaults to {@link Display#DEFAULT_DISPLAY}). */
    static Display findOtherDisplay(Context ctx, Display exclude) {
        DisplayManager dm = (DisplayManager) ctx.getSystemService(Context.DISPLAY_SERVICE);
        if (dm == null) return null;
        int excludeId = exclude != null ? exclude.getDisplayId() : Display.DEFAULT_DISPLAY;
        Display[] ds = dm.getDisplays(DisplayManager.DISPLAY_CATEGORY_PRESENTATION);
        for (Display d : ds) {
            if (d.getDisplayId() != excludeId) return d;
        }
        for (Display d : dm.getDisplays()) {
            if (d.getDisplayId() != excludeId) return d;
        }
        return null;
    }

    /** The folder with the game's packed archives, where the native side looks for the game. */
    static File packedDir(Context ctx) {
        File ext = ctx.getExternalFilesDir(null);
        File[] roots = { ext != null ? new File(ext, "game") : null, new File(ctx.getFilesDir(), "game") };
        for (File r : roots) {
            if (r == null) continue;
            File p = new File(r, "guest/resources/packed");
            if (new File(p, "afterbirthp.a").isFile()) return p;
        }
        return new File(ctx.getFilesDir(), "game/guest/resources/packed");
    }

    private static String readAsset(Context ctx, String name) {
        try (InputStream in = ctx.getAssets().open(name)) {
            ByteArrayOutputStream o = new ByteArrayOutputStream();
            byte[] b = new byte[16384];
            int n;
            while ((n = in.read(b)) > 0) o.write(b, 0, n);
            return o.toString("UTF-8");
        } catch (IOException e) {
            Log.w(TAG, "asset " + name + ": " + e);
            return null;
        }
    }

    /** Hands the snapshot script to the game (safe to call before the game has started). */
    static void installScript(Context ctx) {
        String src = readAsset(ctx, "panel/snapshot.lua");
        if (src != null) NativeBridge.setPanelScript(src);
    }

    /** Development builds only (android:debuggable): files/dev.lua takes the snapshot script's place whenever it changes. */
    private long devSeen;
    private void devScript() {
        if ((getContext().getApplicationInfo().flags & android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE) == 0) return;
        File f = new File(getContext().getFilesDir(), "dev.lua");
        if (!f.isFile() || f.lastModified() == devSeen) return;
        devSeen = f.lastModified();
        try { NativeBridge.setPanelScript(new String(java.nio.file.Files.readAllBytes(f.toPath()), java.nio.charset.StandardCharsets.UTF_8)); }
        catch (IOException e) { Log.w(TAG, "dev.lua: " + e); }
    }

    @SuppressLint({ "SetJavaScriptEnabled", "AddJavascriptInterface" })
    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        // Touching the panel must not take focus (or the buttons) from the game.
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE | WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        web = new WebView(getContext());
        web.setBackgroundColor(Color.BLACK);
        web.setVerticalScrollBarEnabled(false);
        web.setHorizontalScrollBarEnabled(false);
        web.setOverScrollMode(WebView.OVER_SCROLL_NEVER);
        WebSettings s = web.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setAllowFileAccess(false);
        s.setAllowContentAccess(false);
        s.setSupportZoom(false);
        s.setMediaPlaybackRequiresUserGesture(true);
        web.addJavascriptInterface(new Bridge(), "DuoHost");
        web.setWebViewClient(new WebViewClient() {
            @Override public void onPageFinished(WebView v, String url) { ready = true; lastMode = -99; lastMenu = -1; }
            @Override public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest r) { return true; }
            @Override public WebResourceResponse shouldInterceptRequest(WebView v, WebResourceRequest r) {
                return serve(r.getUrl().toString());
            }
        });
        setContentView(web);
        web.loadUrl(HOST + "panel/index.html");
    }

    @Override protected void onStart() {
        super.onStart();
        running = true;
        ui.removeCallbacks(tick);
        ui.post(tick);
    }

    @Override protected void onStop() {
        running = false;
        ui.removeCallbacks(tick);
        super.onStop();
    }

    private WebResourceResponse serve(String url) {
        if (!url.startsWith(HOST)) return notFound();
        String path = url.substring(HOST.length());
        int q = path.indexOf('?');
        if (q >= 0) path = path.substring(0, q);
        path = android.net.Uri.decode(path);
        try {
            if (path.startsWith("panel/")) {
                if (path.contains("..")) return notFound();
                InputStream in = getContext().getAssets().open(path);
                return response(mime(path), in);
            }
            if (path.startsWith("mods/")) {
                if (path.contains("..")) return notFound();
                InputStream in;
                try { in = getContext().getAssets().open(path); }
                catch (IOException e) { in = new java.io.FileInputStream(new File(Files.root(getContext()), path)); }
                return response(mime(path), in);
            }
            if (path.startsWith("game/")) {
                String res = path.substring(5);
                byte[] data = cache.get(res.toLowerCase(Locale.ROOT));
                if (data == null) {
                    GameArchive.Set set = archives;
                    if (set == null) {
                        synchronized (DuoPanel.class) {
                            if (archives == null) archives = new GameArchive.Set(packedDir(getContext()), startLang);
                            set = archives;
                        }
                    }
                    data = set.read(res);
                    if (data == null) return notFound();
                    cache.put(res.toLowerCase(Locale.ROOT), data);
                }
                return response(mime(res), new ByteArrayInputStream(data));
            }
        } catch (IOException e) {
            return notFound();
        }
        return notFound();
    }

    private static WebResourceResponse response(String mime, InputStream in) {
        WebResourceResponse r = new WebResourceResponse(mime, mime.startsWith("text/") || mime.endsWith("javascript") ? "utf-8" : null, in);
        Map<String, String> h = new HashMap<>();
        h.put("Access-Control-Allow-Origin", "*");
        h.put("Cache-Control", "max-age=86400");
        r.setResponseHeaders(h);
        return r;
    }

    private static WebResourceResponse notFound() {
        WebResourceResponse r = new WebResourceResponse("text/plain", "utf-8", new ByteArrayInputStream(new byte[0]));
        r.setStatusCodeAndReasonPhrase(404, "Not Found");
        return r;
    }

    private static String mime(String p) {
        String l = p.toLowerCase(Locale.ROOT);
        if (l.endsWith(".html")) return "text/html";
        if (l.endsWith(".js")) return "application/javascript";
        if (l.endsWith(".css")) return "text/css";
        if (l.endsWith(".png")) return "image/png";
        if (l.endsWith(".lua")) return "text/plain";
        if (l.endsWith(".anm2") || l.endsWith(".xml")) return "text/xml";
        return "application/octet-stream";
    }

    private final int[] gs = new int[20];

    private void frame() {
        if (web == null || !ready) return;
        try {
            int inRun = NativeBridge.readGameState(gs);
            int mode = inRun != 0 ? 1 : 0;
            if (mode != lastMode) {
                lastMode = mode;
                web.evaluateJavascript("duo.mode(" + mode + "," + gs[1] + ")", null);
            }
            if (mode == 0) {
                int m = NativeBridge.menuState();
                if (m != lastMenu) {
                    lastMenu = m;
                    web.evaluateJavascript("duo.menu(" + ((m >> 16) & 0xff) + "," + ((m >> 8) & 0xff) + "," + ((m & 0xff) - 2) + ")", null);
                }
            } else lastMenu = -1;
            if (mode == 1) {
                String snap = NativeBridge.panelState();
                if (snap != null) web.evaluateJavascript("duo.snap(" + JSONObject.quote(snap) + ")", null);
            }
        } catch (Throwable t) {
            Log.w(TAG, "panel: " + t);
        }
    }

    private final class Bridge {
        @JavascriptInterface public void press(String k) {
            final int code = keyFor(k);
            final int[] pad = padFor(k);
            if (code == 0 && pad == null) return;
            Log.i(TAG, "press " + k);
            ui.post(() -> {
                if (pad != null) NativeBridge.panelPad(pad[0], pad[1], pad[2]);
                if (code != 0) NativeBridge.keyEvent(code, 1);
                ui.postDelayed(() -> {
                    if (pad != null) NativeBridge.panelPad(0, 0, 0);
                    if (code != 0) NativeBridge.keyEvent(code, 0);
                }, 120);
            });
        }

        @JavascriptInterface public void buzz(int ms) {
            ui.post(() -> {
                if (web != null) web.performHapticFeedback(ms >= 40 ? HapticFeedbackConstants.LONG_PRESS : HapticFeedbackConstants.VIRTUAL_KEY,
                        HapticFeedbackConstants.FLAG_IGNORE_GLOBAL_SETTING);
            });
        }

        @JavascriptInterface public String lang() { return startLang; }

        @JavascriptInterface public void menu() {
            ui.post(() -> { if (lastMode == 0) act.openMenu(); });
        }

        @JavascriptInterface public void ask(String what) { NativeBridge.panelAsk(what); }

        @JavascriptInterface public String save(int slot) {
            java.io.File f = Files.save(getContext(), slot);
            if (slot < 1 || slot > 3 || !f.isFile() || f.length() > 1 << 20) return "";
            try { return android.util.Base64.encodeToString(java.nio.file.Files.readAllBytes(f.toPath()), android.util.Base64.NO_WRAP); }
            catch (IOException e) { return ""; }
        }

        @JavascriptInterface public boolean running(int slot) {
            java.io.File f = Files.run(getContext(), slot);
            return slot >= 1 && slot <= 3 && f.isFile() && f.length() > 0;
        }

        @JavascriptInterface public void player(int i) { NativeBridge.panelPlayer(i); }

        @JavascriptInterface public void log(String m) { Log.i(TAG, "page: " + m); }

        @JavascriptInterface public long uptime() { return SystemClock.uptimeMillis(); }
    }

    private static int keyFor(String k) {
        if (k == null) return 0;
        switch (k) {
            case "active": return KeyEvent.KEYCODE_SPACE;
            case "pocket": return KeyEvent.KEYCODE_Q;
            case "drop": return KeyEvent.KEYCODE_CTRL_LEFT;
            case "bomb": return KeyEvent.KEYCODE_E;
            case "map": return KeyEvent.KEYCODE_TAB;
            case "pause": return KeyEvent.KEYCODE_ESCAPE;
            default: return 0;
        }
    }

    private static int[] padFor(String k) {
        switch (k) {
            case "active": return new int[] { 0, 255, 0 };
            case "pocket": return new int[] { 0x0200, 0, 0 };
            case "bomb": return new int[] { 0x0100, 0, 0 };
            case "drop": return new int[] { 0, 0, 255 };
            case "map": return new int[] { 0x0020, 0, 0 };
            case "pause": return new int[] { 0x0010, 0, 0 };
            default: return null;
        }
    }
}
