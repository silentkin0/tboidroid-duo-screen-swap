package org.tboi.recomp;

import android.app.Activity;
import android.content.pm.ActivityInfo;
import android.os.Build;
import android.os.Bundle;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.widget.FrameLayout;

public class IsaacActivity extends Activity {
    private SurfaceView surfaceView;
    private ControlsView controls;
    private boolean started;
    private DuoPanel panel;
    private boolean wantPanel, over;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        try { GameCode.load(); }
        catch (UnsatisfiedLinkError e) {
            android.util.Log.e("IsaacDuo", "game code", e);
            android.widget.Toast.makeText(this, R.string.code_failed, android.widget.Toast.LENGTH_LONG).show();
            finish();
            return;
        }
        setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON
                | WindowManager.LayoutParams.FLAG_FULLSCREEN);

        WindowManager.LayoutParams wide = getWindow().getAttributes();
        wide.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS;
        getWindow().setAttributes(wide);
        FrameLayout root = new FrameLayout(this);
        surfaceView = new SurfaceView(this);
        root.addView(surfaceView, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));
        controls = new ControlsView(this);
        controls.setPicture(surfaceView);
        controls.setDefaultFocusHighlightEnabled(false);
        final android.content.SharedPreferences prefs = getSharedPreferences(Launcher.PREFS, MODE_PRIVATE);
        controls.setTouchMode(prefs.getInt(Launcher.PREF_TOUCH, Launcher.TOUCH_AUTO));
        NativeBridge.setSharp(prefs.getBoolean(Launcher.PREF_SHARP, false));
        NativeBridge.setSaveOnLeave(prefs.getBoolean(Launcher.PREF_SAVE_LEAVE, true));
        wantPanel = prefs.getBoolean(Launcher.PREF_PANEL, true);
        root.addView(controls, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));
        setContentView(root);
        DuoPanel.installScript(this);
        hideSystemBars();

        surfaceView.getHolder().addCallback(new SurfaceHolder.Callback() {
            @Override
            public void surfaceCreated(SurfaceHolder holder) {
                NativeBridge.setSurface(holder.getSurface());
                if (!started) {
                    started = true;
                    final String internal = getFilesDir().getAbsolutePath();
                    java.io.File extf = getExternalFilesDir(null);
                    final String external = extf != null ? extf.getAbsolutePath() : null;
                    Thread t = new Thread(null, new Runnable() {
                        @Override
                        public void run() {
                            java.io.File game = BundledMods.gameRoot(internal, external);
                            BundledMods.setUp(getAssets(), game);
                            BundledMods.keepRuns(game);
                            String lang = GameLanguage.current(IsaacActivity.this);
                            android.util.Log.i("IsaacDuo", "language: " + lang);
                            NativeBridge.setLanguage(GameLanguage.id(lang));
                            Together.start(IsaacActivity.this);
                            int rc = NativeBridge.start(internal, external);
                            runOnUiThread(new Runnable() {
                                @Override
                                public void run() {
                                    over = true;
                                    finish();
                                }
                            });
                        }
                    }, "isaac-main", 64L << 20);
                    t.start();
                }
            }

            @Override
            public void surfaceChanged(SurfaceHolder holder, int format, int w, int h) {
                NativeBridge.setDrawableSize(w, h);
            }

            @Override
            public void surfaceDestroyed(SurfaceHolder holder) {
                NativeBridge.setSurface(null);
            }
        });
    }

    private void hideSystemBars() {
        if (Build.VERSION.SDK_INT >= 30) {
            getWindow().setDecorFitsSystemWindows(false);
            WindowInsetsController c = getWindow().getInsetsController();
            if (c != null) {
                c.hide(WindowInsets.Type.systemBars());
                c.setSystemBarsBehavior(
                        WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            }
        } else {
            getWindow().getDecorView().setSystemUiVisibility(
                    View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                            | View.SYSTEM_UI_FLAG_FULLSCREEN
                            | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                            | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                            | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                            | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        }
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) hideSystemBars();
    }

    @Override
    protected void onResume() {
        super.onResume();
        ControlsView.readPadLayout(this);
        NativeBridge.setPaused(0);
        Together.awake(true);
        showPanel();
    }

    void openMenu() {
        over = true;
        startActivity(Launcher.menuIntent(this));
    }

    private void showPanel() {
        if (!wantPanel || (panel != null && panel.isShowing())) return;
        try {
            android.view.Display currentDisplay = null;
            if (Build.VERSION.SDK_INT >= 30) {
                try { currentDisplay = getDisplay(); } catch (UnsupportedOperationException ignored) { }
            }
            android.view.Display d = DuoPanel.findOtherDisplay(this, currentDisplay);
            if (d == null) return;
            panel = new DuoPanel(this, d);
            panel.setOnDismissListener(x -> NativeBridge.setPanelShown(false));
            panel.show();
            NativeBridge.setPanelShown(true);
            PanelBack.open(this, d);
        } catch (Throwable t) {
            android.util.Log.w("IsaacDuo", "panel: " + t);
            NativeBridge.setPanelShown(false);
            panel = null;
        }
    }

    @Override
    protected void onStop() {
        super.onStop();
        if (getSystemService(android.os.PowerManager.class).isInteractive()) PanelBack.close();
    }

    @Override
    protected void onDestroy() {
        PanelBack.close();
        if (panel != null) { try { panel.dismiss(); } catch (Throwable ignored) { } panel = null; }
        super.onDestroy();
        if (over) new android.os.Handler(android.os.Looper.getMainLooper()).postDelayed(() -> android.os.Process.killProcess(android.os.Process.myPid()), 300);
    }

    @Override
    protected void onPause() {
        super.onPause();
        NativeBridge.setPaused(1);
        Together.awake(false);
        controls.releaseAll();
    }

    @Override
    public boolean dispatchKeyEvent(KeyEvent event) {
        if (event.getAction() == KeyEvent.ACTION_DOWN || event.getAction() == KeyEvent.ACTION_UP) {
            if (controls.handleKey(event)) return true;
        }
        return super.dispatchKeyEvent(event);
    }

    @Override
    public boolean dispatchGenericMotionEvent(MotionEvent event) {
        if (controls.handleMotion(event)) return true;
        return super.dispatchGenericMotionEvent(event);
    }
}
