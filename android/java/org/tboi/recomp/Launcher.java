package org.tboi.recomp;

import android.animation.ValueAnimator;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.content.pm.ShortcutInfo;
import android.content.pm.ShortcutManager;
import android.content.res.ColorStateList;
import android.content.res.Configuration;
import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.Insets;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.Shader;
import android.graphics.Typeface;
import android.graphics.drawable.Animatable;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.Icon;
import android.graphics.drawable.StateListDrawable;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.view.WindowManager;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.RadioButton;
import android.widget.ScrollView;
import android.widget.Switch;
import android.widget.TextView;

import java.io.File;
import java.io.IOException;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Date;
import java.util.List;
import java.util.Locale;

public final class Launcher extends Activity {
    static final String PREFS = "isaacduo";
    static final String PREF_PANEL = "second_screen", PREF_SWAP_SCREENS = "swap_screens",
            PREF_SKIP = "skip_menu", PREF_SHARP = "sharp",
            PREF_TOUCH = "touch_buttons", PREF_SAVE_LEAVE = "save_on_leave", PREF_PLAYED = "played_at";
    static final int TOUCH_AUTO = 0, TOUCH_ALWAYS = 1, TOUCH_NEVER = 2;
    static final String ACTION_OPTIONS = "io.github.espi0207.tboidroidduo.OPTIONS";

    private static final int PICK_GAME = 1, PICK_MOD = 2, PICK_SAVE_IN = 3, PICK_SAVE_OUT = 4, PICK_LOG = 5;
    private static final int MAIN = 0, LANGUAGE = 1, MODS = 2, MORE = 3, TOGETHER = 4;

    private static final int CASE = 0xFF33283A, DROP = 0xFF3D3146, SCREEN_TOP = 0xFF231829, SCREEN_LOW = 0xFF150D1A,
            BEZEL = 0xFF4E3B53, LINE = 0xFF3B2C41, KEY = 0xFF4A3850, KEY_LIT = 0xFF6D5571, SHELL = 0xFFE8705A, SHELL_LOW = 0xFFC9523F,
            LIGHT = 0xFFFFE2B0, TEAR = 0xFF6CC5E8, CHALK = 0xFFF6EDE4, DUST = 0xFFC3AFC1, INK = 0xFF231629, ALERT = 0xFFFFA58F;

    private Typeface plain, bold;
    private TextView play, status, importBtn;
    private ProgressBar bar;
    private ScrollView pages;
    private int page = MAIN, exportSlot = 1;
    private static boolean busy;
    private final Handler ui = new Handler(Looper.getMainLooper());

    private int dp(float v) { return Math.round(TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v, getResources().getDisplayMetrics())); }
    private SharedPreferences prefs() { return getSharedPreferences(PREFS, MODE_PRIVATE); }

    @Override protected void attachBaseContext(Context base) {
        Configuration c = new Configuration();
        c.setLocale(GameLanguage.menu(base));
        super.attachBaseContext(base.createConfigurationContext(c));
    }

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        publishShortcut();
        if (b != null) exportSlot = b.getInt("slot", 1);
        if (!isTaskRoot() && Intent.ACTION_MAIN.equals(getIntent().getAction()) && getIntent().hasCategory(Intent.CATEGORY_LAUNCHER)) {
            finish();
            return;
        }
        if (b == null && prefs().getBoolean(PREF_SKIP, false) && !ACTION_OPTIONS.equals(getIntent().getAction()) && Files.installed(this) && GameCode.ready(this)) {
            opening();
            return;
        }
        if (Files.installed(this)) BundledMods.setUp(getAssets(), Files.root(this));

        plain = Typeface.createFromAsset(getAssets(), "fonts/NationalPark-Regular.ttf");
        bold = Typeface.createFromAsset(getAssets(), "fonts/NationalPark-Bold.ttf");

        WindowManager.LayoutParams wide = getWindow().getAttributes();
        wide.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS;
        getWindow().setAttributes(wide);
        getWindow().setDecorFitsSystemWindows(false);
        LinearLayout root = new LinearLayout(this);
        root.setBackground(new Shell());
        root.setOnApplyWindowInsetsListener((v, in) -> {
            Insets i = in.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
            v.setPadding(i.left, i.top, i.right, i.bottom);
            return in;
        });
        root.addView(left(b == null), new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 0.42f));
        pages = new ScrollView(this);
        pages.setFillViewport(true);
        pages.setVerticalScrollBarEnabled(false);
        pages.setBackground(new Glass());
        pages.setClipToOutline(true);
        pages.setPadding(dp(8), dp(6), dp(8), dp(6));
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 0.58f);
        lp.setMargins(0, dp(18), dp(22), dp(18));
        android.widget.FrameLayout bezel = new android.widget.FrameLayout(this);
        bezel.setBackground(shape(BEZEL, 0, 0));
        ((GradientDrawable) bezel.getBackground()).setCornerRadius(dp(18));
        bezel.setPadding(dp(6), dp(6), dp(6), dp(6));
        bezel.addView(pages);
        root.addView(bezel, lp);
        setContentView(root);
        root.setSystemUiVisibility(View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY);

        show(b == null ? MAIN : b.getInt("page", MAIN));
        refresh();
        if (play.isEnabled()) play.requestFocus();
        if (Files.installed(this) && !GameCode.ready(this)) work(this::prepare);
    }

    private Files.Result prepare(Files.Progress p) {
        try { GameCode.prepare(getApplicationContext(), p); return new Files.Result(true, getString(R.string.prepared)); }
        catch (java.io.IOException | UnsatisfiedLinkError e) {
            android.util.Log.w("IsaacDuo", "game code", e);
            return new Files.Result(false, getString(R.string.code_failed));
        }
    }

    @Override protected void onSaveInstanceState(Bundle out) {
        super.onSaveInstanceState(out);
        out.putInt("slot", exportSlot);
        out.putInt("page", page == LANGUAGE ? MAIN : page);
    }

    @Override protected void onResume() {
        super.onResume();
        if (play != null && !busy) refresh();
    }

    @Override public void onBackPressed() {
        if (page != MAIN) show(MAIN); else super.onBackPressed();
    }

    private boolean opening;
    private final Runnable go = () -> { opening = false; startGame(); finish(); };

    private void opening() {
        opening = true;
        plain = Typeface.createFromAsset(getAssets(), "fonts/NationalPark-Regular.ttf");
        bold = Typeface.createFromAsset(getAssets(), "fonts/NationalPark-Bold.ttf");
        LinearLayout l = column();
        l.setGravity(Gravity.CENTER);
        l.setBackgroundColor(CASE);
        ImageView mark = new ImageView(this);
        mark.setImageResource(R.drawable.marca_anim);
        l.addView(mark, new LinearLayout.LayoutParams(dp(104), dp(131)));
        if (ValueAnimator.areAnimatorsEnabled() && mark.getDrawable() instanceof Animatable) mark.post(((Animatable) mark.getDrawable())::start);
        TextView t = text(getString(R.string.opening), 24, bold, CHALK), h = text(getString(R.string.opening_menu), 16, plain, DUST);
        t.setGravity(Gravity.CENTER);
        h.setGravity(Gravity.CENTER);
        l.addView(t, below(18));
        l.addView(h, below(4));
        setContentView(l);
        l.setSystemUiVisibility(View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY);
        ui.postDelayed(go, 1600);
    }

    private boolean toMenu() {
        if (!opening) return false;
        opening = false;
        ui.removeCallbacks(go);
        getIntent().setAction(ACTION_OPTIONS);
        recreate();
        return true;
    }

    @Override public boolean dispatchKeyEvent(android.view.KeyEvent e) {
        if (opening) { if (e.getAction() == android.view.KeyEvent.ACTION_DOWN && e.getRepeatCount() == 0) toMenu(); return true; }
        return super.dispatchKeyEvent(e);
    }

    @Override public boolean dispatchTouchEvent(android.view.MotionEvent e) {
        if (opening) { if (e.getActionMasked() == android.view.MotionEvent.ACTION_DOWN) toMenu(); return true; }
        return super.dispatchTouchEvent(e);
    }

    @Override protected void onStop() {
        super.onStop();
        if (opening) { opening = false; ui.removeCallbacks(go); finish(); }
    }

    static Intent menuIntent(Context c) {
        return new Intent(ACTION_OPTIONS).setClass(c, Launcher.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TASK);
    }

    private ImageView mark;
    private boolean low() { return getResources().getConfiguration().screenHeightDp < 420; }
    private View left(boolean open) {
        boolean low = low();
        LinearLayout col = column();
        col.setGravity(Gravity.CENTER_VERTICAL);
        col.setPadding(dp(38), dp(low ? 10 : 16), dp(34), dp(low ? 10 : 16));

        mark = new ImageView(this);
        mark.setImageResource(R.drawable.marca_anim);
        mark.setScaleType(ImageView.ScaleType.FIT_START);
        col.addView(mark, new LinearLayout.LayoutParams(dp(low ? 62 : 86), dp(low ? 78 : 108)));
        if (open && ValueAnimator.areAnimatorsEnabled() && mark.getDrawable() instanceof Animatable)
            mark.post(((Animatable) mark.getDrawable())::start);

        TextView title = text(getString(R.string.app_name), 40, bold, CHALK);
        title.setMaxLines(1);
        title.setAutoSizeTextTypeUniformWithConfiguration(24, low ? 40 : 48, 1, TypedValue.COMPLEX_UNIT_SP);
        title.setGravity(Gravity.CENTER_VERTICAL);
        title.setIncludeFontPadding(false);
        title.setLetterSpacing(-0.02f);
        LinearLayout.LayoutParams tlp = below(low ? 8 : 12);
        tlp.height = dp(low ? 46 : 54);
        col.addView(title, tlp);
        col.addView(text(getString(R.string.tagline), 14.5f, plain, DUST), below(4));

        play = text(getString(R.string.btn_play), 25, bold, INK);
        play.setGravity(Gravity.CENTER);
        StateListDrawable key = new StateListDrawable();
        key.addState(new int[] { android.R.attr.state_pressed }, new Key(SHELL_LOW, 0));
        key.addState(new int[] { android.R.attr.state_focused }, new Key(SHELL, CHALK));
        key.addState(new int[0], new Key(SHELL, 0));
        play.setBackground(key);
        play.setFocusable(true);
        play.setOnClickListener(v -> startGame());
        LinearLayout.LayoutParams plp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(62));
        plp.topMargin = dp(low ? 14 : 22);
        col.addView(play, plp);

        bar = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
        bar.setMax(100);
        bar.setProgressTintList(ColorStateList.valueOf(TEAR));
        bar.setVisibility(View.GONE);
        col.addView(bar, below(12));
        status = text("", 14, plain, DUST);
        status.setVisibility(View.GONE);
        status.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        col.addView(status, below(10));
        importBtn = button(R.string.btn_import, v -> pickFolder(PICK_GAME));
        importBtn.setVisibility(View.GONE);
        LinearLayout.LayoutParams ip = below(10);
        ip.width = ViewGroup.LayoutParams.WRAP_CONTENT;
        col.addView(importBtn, ip);

        ScrollView sv = new ScrollView(this);
        sv.setFillViewport(true);
        sv.setVerticalScrollBarEnabled(false);
        sv.addView(col);
        return sv;
    }

    private void say(String m, boolean alert) {
        status.setText(m);
        status.setTextColor(alert ? ALERT : DUST);
        status.setVisibility(m == null || m.isEmpty() ? View.GONE : View.VISIBLE);
    }

    private void refresh() {
        boolean ok = Files.installed(this);
        play.setEnabled(ok && !busy);
        play.setFocusable(ok);
        play.setAlpha(ok && !busy ? 1f : 0.4f);
        importBtn.setVisibility(ok || busy ? View.GONE : View.VISIBLE);
        mark.setVisibility(importBtn.getVisibility() == View.VISIBLE && low() ? View.GONE : View.VISIBLE);
        if (!ok) { say(getString(R.string.no_data), true); return; }
        long at = prefs().getLong(PREF_PLAYED, 0);
        File crash = Files.crashFile(this);
        if (at > 0 && crash.isFile() && crash.length() > 0 && crash.lastModified() > at) say(getString(R.string.crash), true);
    }

    private void startGame() {
        prefs().edit().putLong(PREF_PLAYED, System.currentTimeMillis()).commit();
        Intent intent = new Intent(this, IsaacActivity.class);
        if (prefs().getBoolean(PREF_SWAP_SCREENS, false) && android.os.Build.VERSION.SDK_INT >= 26) {
            android.view.Display current = null;
            if (android.os.Build.VERSION.SDK_INT >= 30) {
                try { current = getDisplay(); } catch (UnsupportedOperationException ignored) { }
            }
            android.view.Display other = DuoPanel.findOtherDisplay(this, current);
            if (other != null) {
                Bundle opts = android.app.ActivityOptions.makeBasic()
                        .setLaunchDisplayId(other.getDisplayId())
                        .toBundle();
                startActivity(intent, opts);
                return;
            }
        }
        startActivity(intent);
    }

    private void show(int which) {
        int from = page;
        page = which;
        LinearLayout p = which == LANGUAGE ? languagePage() : which == MODS ? modsPage() : which == MORE ? morePage() : which == TOGETHER ? togetherPage() : mainPage();
        pages.removeAllViews();
        pages.addView(p);
        pages.scrollTo(0, 0);
        if (which != MAIN) p.getChildAt(0).requestFocus();
        else if (from != MAIN) { View row = p.findViewWithTag(from); if (row != null) row.requestFocus(); }
    }

    private LinearLayout mainPage() {
        LinearLayout p = column();
        p.setGravity(Gravity.CENTER_VERTICAL);
        p.addView(tag(row(getString(R.string.row_language), null, value(GameLanguage.name(GameLanguage.current(this))), v -> show(LANGUAGE)), LANGUAGE));
        p.addView(line());
        boolean second = DuoPanel.findSecondDisplay(this) != null;
        p.addView(toggle(getString(R.string.row_panel), getString(second ? R.string.row_panel_help : R.string.row_panel_none),
                second && prefs().getBoolean(PREF_PANEL, true), second, on -> keep(PREF_PANEL, on)));
        p.addView(line());
        boolean swap = prefs().getBoolean(PREF_SWAP_SCREENS, false);
        p.addView(toggle("Inverser les écrans",
                second ? (swap ? "Jeu sur l'écran secondaire, panneau sur le principal" : "Jeu sur le principal, panneau sur l'écran secondaire")
                        : "Nécessite un second écran",
                second && swap, second, on -> { keep(PREF_SWAP_SCREENS, on); show(MAIN); }));
        p.addView(line());
        p.addView(tag(row(getString(R.string.row_together), getString(R.string.row_together_help), arrow(0), v -> show(TOGETHER)), TOGETHER));
        p.addView(line());
        List<Files.Mod> mods = Files.mods(this);
        int on = 0;
        for (Files.Mod m : mods) if (m.on) on++;
        p.addView(tag(row(getString(R.string.row_mods), mods.isEmpty() ? getString(R.string.mods_none) : getString(R.string.mods_count, on, mods.size()),
                arrow(0), v -> show(MODS)), MODS));
        p.addView(line());
        p.addView(toggle(getString(R.string.row_direct), getString(R.string.row_direct_help), prefs().getBoolean(PREF_SKIP, false), true, x -> keep(PREF_SKIP, x)));
        p.addView(line());
        p.addView(tag(row(getString(R.string.row_more), getString(R.string.row_more_help), arrow(0), v -> show(MORE)), MORE));
        return p;
    }

    private static View tag(View v, int page) { v.setTag(page); return v; }
    private void keep(String pref, boolean on) { prefs().edit().putBoolean(pref, on).apply(); }

    private LinearLayout languagePage() {
        LinearLayout p = subPage(R.string.row_language);
        List<String> have = GameLanguage.available(this);
        String now = GameLanguage.current(this);
        for (String code : GameLanguage.all()) {
            boolean there = have.contains(code);
            RadioButton dot = dot(code.equals(now));
            LinearLayout r = row(GameLanguage.name(code), there ? null : getString(R.string.lang_missing), dot, !there ? null : v -> {
                GameLanguage.choose(this, code);
                recreate();
            });
            if (!there) r.setAlpha(0.5f);
            p.addView(r);
        }
        if (have.size() < GameLanguage.all().size()) p.addView(note(getString(R.string.lang_help)));
        return p;
    }

    private LinearLayout togetherPage() {
        LinearLayout p = subPage(R.string.row_together);
        p.addView(row(getString(R.string.tog_name), null, value(Together.name(this)), v -> askName()));
        p.addView(note(getString(R.string.tog_near)));
        p.addView(note(getString(R.string.tog_same)));
        p.addView(heading(R.string.tog_far));
        boolean far = Together.far(this);
        p.addView(toggle(getString(R.string.tog_far_on), getString(R.string.tog_far_help), far, true, on -> { Together.far(this, on); show(TOGETHER); }));
        if (!far) return p;
        p.addView(row(getString(R.string.tog_code), getString(R.string.tog_code_help), value(Together.code(this)), v -> shareCode()));
        java.util.Map<String, String> friends = Together.friends(this);
        for (java.util.Map.Entry<String, String> f : friends.entrySet())
            p.addView(row(f.getValue(), f.getKey(), arrow(0), v -> askForget(f.getKey(), f.getValue())));
        if (friends.size() < Together.FRIENDS_MAX) p.addView(buttons(button(R.string.tog_add, v -> askFriend())));
        p.addView(note(getString(R.string.tog_refresh)));
        p.addView(note(getString(R.string.tog_private)));
        return p;
    }

    private android.widget.EditText field(String hint, String now, int type, int max) {
        android.widget.EditText e = new android.widget.EditText(this);
        e.setHint(hint);
        e.setSingleLine(true);
        e.setInputType(type);
        e.setFilters(new android.text.InputFilter[] { new android.text.InputFilter.LengthFilter(max) });
        if (now != null) { e.setText(now); e.setSelection(e.length()); }
        return e;
    }

    private AlertDialog.Builder ask(int title, android.widget.EditText... fields) {
        LinearLayout l = column();
        l.setPadding(dp(22), dp(8), dp(22), 0);
        for (android.widget.EditText e : fields) l.addView(e);
        return new AlertDialog.Builder(this).setTitle(title).setView(l).setNegativeButton(R.string.cancel, null);
    }

    private static final int WORDS = android.text.InputType.TYPE_CLASS_TEXT | android.text.InputType.TYPE_TEXT_FLAG_CAP_WORDS | android.text.InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS,
            CODES = android.text.InputType.TYPE_CLASS_TEXT | android.text.InputType.TYPE_TEXT_FLAG_CAP_CHARACTERS | android.text.InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD;

    private void askName() {
        android.widget.EditText e = field(getString(R.string.tog_name), Together.name(this), WORDS, 16);
        ask(R.string.tog_name, e).setPositiveButton(R.string.save, (d, i) -> { Together.name(this, e.getText().toString()); show(TOGETHER); }).show();
    }

    private void askFriend() {
        android.widget.EditText code = field(getString(R.string.tog_friend_code), null, CODES, 12), name = field(getString(R.string.tog_friend_name), null, WORDS, 24);
        AlertDialog d = ask(R.string.tog_add, code, name).setPositiveButton(R.string.save, null).show();
        d.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(v -> {
            String c = Together.readCode(code.getText().toString());
            if (c == null || c.equals(Together.code(this))) { code.setError(getString(c == null ? R.string.tog_code_bad : R.string.tog_code_own)); code.requestFocus(); return; }
            String n = name.getText().toString().trim();
            Together.friend(this, c, n.isEmpty() ? c : n);
            d.dismiss();
            show(TOGETHER);
        });
    }

    private void askForget(String code, String name) {
        new AlertDialog.Builder(this).setTitle(name).setMessage(getString(R.string.tog_forget_sure, code)).setNegativeButton(R.string.cancel, null)
                .setPositiveButton(R.string.tog_forget, (d, i) -> { Together.friend(this, code, null); show(TOGETHER); }).show();
    }

    private void shareCode() {
        Intent i = new Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, getString(R.string.tog_share, Together.code(this)));
        startActivity(Intent.createChooser(i, getString(R.string.tog_code)));
    }

    private LinearLayout modsPage() {
        LinearLayout p = subPage(R.string.row_mods);
        List<Files.Mod> mods = Files.mods(this);
        TextView achievements = note("");
        Runnable tell = () -> {
            boolean foreign = false;
            for (Files.Mod m : mods) foreign |= m.on && !m.trusted;
            achievements.setText(foreign ? R.string.mods_ach_no : R.string.mods_ach_ok);
            achievements.setTextColor(foreign ? ALERT : DUST);
        };
        if (mods.isEmpty()) p.addView(note(getString(R.string.mods_none)));
        for (Files.Mod m : mods)
            p.addView(toggle(m.name, getString(m.ours ? R.string.mods_ours : R.string.mods_own), m.on, true, on -> {
                try { Files.turn(m, on); } catch (IOException e) { say(getString(R.string.imp_failed, m.name), true); }
                tell.run();
            }));
        if (!mods.isEmpty()) { tell.run(); p.addView(achievements); p.addView(note(getString(R.string.mods_run))); }
        boolean eid = false, bars = false;
        for (Files.Mod m : mods) { eid |= m.dir.getName().equalsIgnoreCase(BundledMods.EID); bars |= m.dir.getName().equalsIgnoreCase(BundledMods.BARS); }
        if (!bars && Files.installed(this))
            p.addView(row(getString(R.string.mods_bars), getString(R.string.mods_bars_help), arrow(0), v -> work(x -> Files.downloadBars(this, x))));
        if (!eid) p.addView(note(getString(R.string.mods_eid)));
        if (Files.installed(this)) p.addView(buttons(button(R.string.btn_add_mod, v -> pickFolder(PICK_MOD))));
        return p;
    }

    private LinearLayout morePage() {
        LinearLayout p = subPage(R.string.row_more);
        p.addView(heading(R.string.hdr_picture));
        choice(p, new int[] { R.string.pic_soft, R.string.pic_sharp }, new int[] { R.string.pic_soft_help, R.string.pic_sharp_help },
                prefs().getBoolean(PREF_SHARP, false) ? 1 : 0, i -> keep(PREF_SHARP, i == 1));
        p.addView(heading(R.string.hdr_touch));
        choice(p, new int[] { R.string.touch_auto, R.string.touch_always, R.string.touch_never },
                new int[] { R.string.touch_auto_help, R.string.touch_always_help, R.string.touch_never_help },
                prefs().getInt(PREF_TOUCH, TOUCH_AUTO), i -> prefs().edit().putInt(PREF_TOUCH, i).apply());

        p.addView(heading(R.string.hdr_saves));
        p.addView(toggle(getString(R.string.save_leave), getString(R.string.save_leave_help), prefs().getBoolean(PREF_SAVE_LEAVE, true), true, x -> keep(PREF_SAVE_LEAVE, x)));
        if (Files.installed(this)) {
            p.addView(note(Files.describe(this, 1) + "\n" + Files.describe(this, 2) + "\n" + Files.describe(this, 3)));
            p.addView(buttons(button(R.string.btn_import_save, v -> pickFile()), button(R.string.btn_export_save, v -> askExport())));
            p.addView(buttons(button(R.string.btn_restore_run, v -> askRestore())));
            p.addView(note(getString(R.string.save_help)));
        }

        p.addView(heading(R.string.hdr_files));
        if (Files.installed(this)) {
            StringBuilder l = new StringBuilder();
            for (String c : GameLanguage.available(this)) l.append(l.length() > 0 ? ", " : "").append(GameLanguage.name(c));
            p.addView(note(getString(R.string.files_ok, android.text.format.Formatter.formatShortFileSize(this, Files.size(new File(Files.root(this), "guest"))))
                    + "\n" + getString(R.string.files_langs, l)));
        } else p.addView(note(getString(R.string.no_data)));
        p.addView(buttons(button(R.string.btn_import, v -> pickFolder(PICK_GAME))));
        p.addView(note(getString(R.string.files_help)));

        p.addView(heading(R.string.hdr_problem));
        p.addView(buttons(button(R.string.btn_copy_log, v -> copyLog()), button(R.string.btn_export_log, v -> askLog())));
        p.addView(heading(R.string.hdr_about));
        p.addView(note(getString(R.string.about, version())));
        return p;
    }

    private String version() {
        try { return getPackageManager().getPackageInfo(getPackageName(), 0).versionName; }
        catch (PackageManager.NameNotFoundException e) { return "?"; }
    }

    private interface Work { Files.Result run(Files.Progress p); }

    private void work(Work w) {
        if (busy) return;
        busy = true;
        refresh();
        say("", false);
        bar.setProgress(0);
        bar.setVisibility(View.VISIBLE);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        new Thread(() -> {
            long[] last = { 0 };
            Files.Result r = w.run((file, pct) -> {
                long now = System.currentTimeMillis();
                if (now - last[0] < 150) return;
                last[0] = now;
                ui.post(() -> { bar.setProgress(pct); say(file == null ? getString(R.string.preparing, pct) : getString(R.string.imp_copying, file, pct), false); });
            });
            ui.post(() -> {
                busy = false;
                bar.setVisibility(View.GONE);
                getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
                if (isDestroyed()) return;
                refresh();
                show(page);
                say(r.message, !r.ok);
                if (r.ok && page == MAIN && play.isEnabled()) play.requestFocus();
            });
        }, "files").start();
    }

    private void pick(Intent i, int what) {
        try { startActivityForResult(i, what); }
        catch (android.content.ActivityNotFoundException e) { say(getString(R.string.imp_failed, "Android"), true); }
    }

    private void pickFolder(int what) { if (!busy) pick(new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE), what); }
    private void pickFile() { pick(new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*"), PICK_SAVE_IN); }
    private interface Slot { void picked(int slot); }
    private void askSlot(String title, String[] items, Slot then) { new AlertDialog.Builder(this).setTitle(title).setItems(items, (d, i) -> then.picked(i + 1)).setNegativeButton(R.string.cancel, null).show(); }
    private String[] slots() { return new String[] { Files.describe(this, 1), Files.describe(this, 2), Files.describe(this, 3) }; }

    private void askExport() {
        askSlot(getString(R.string.dlg_export), slots(), s -> {
            if (!Files.save(this, s).isFile()) { say(getString(R.string.save_none, s), true); return; }
            exportSlot = s;
            pick(new Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("application/octet-stream")
                    .putExtra(Intent.EXTRA_TITLE, "rep+persistentgamedata" + s + ".dat"), PICK_SAVE_OUT);
        });
    }

    private void askRestore() {
        List<Integer> there = new ArrayList<>();
        List<String> names = new ArrayList<>();
        for (int s = 1; s <= 3; s++) {
            File f = Files.earlierRun(this, s);
            if (f.isFile()) { there.add(s); names.add(getString(R.string.run_from, s, Files.when(this, f))); }
        }
        if (there.isEmpty()) { say(getString(R.string.run_none), false); return; }
        askSlot(getString(R.string.dlg_restore), names.toArray(new String[0]), i -> done(Files.restoreRun(this, there.get(i - 1))));
    }

    private void done(Files.Result r) { show(page); say(r.message, !r.ok); }

    private void copyLog() {
        ClipboardManager cm = getSystemService(ClipboardManager.class);
        String t = Files.log(this, version(), 150);
        cm.setPrimaryClip(ClipData.newPlainText("TboiDroid Duo", t.substring(Math.max(0, t.length() - 60_000))));
        say(getString(R.string.log_copied), false);
    }

    private void askLog() {
        pick(new Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("text/plain").putExtra(Intent.EXTRA_TITLE,
                "tboidroid-duo-" + new SimpleDateFormat("yyyyMMdd-HHmm", Locale.ROOT).format(new Date()) + ".txt"), PICK_LOG);
    }

    private void writeLog(Uri to) {
        try (OutputStream o = getContentResolver().openOutputStream(to)) {
            byte[] b = Files.log(this, version(), 5000).getBytes(StandardCharsets.UTF_8);
            o.write(b);
            say(getString(R.string.log_done, (b.length + 1023) / 1024), false);
        } catch (IOException | RuntimeException e) { say(getString(R.string.log_failed, String.valueOf(e.getMessage())), true); }
    }

    @Override protected void onActivityResult(int what, int result, Intent data) {
        super.onActivityResult(what, result, data);
        if (result != RESULT_OK || data == null || data.getData() == null || play == null) return;
        Uri u = data.getData();
        switch (what) {
            case PICK_GAME: work(p -> {
                Files.Result r = Files.importGame(this, u, p);
                if (r.ok) BundledMods.setUp(getAssets(), Files.root(this));
                return r;
            }); break;
            case PICK_MOD: work(p -> Files.addMods(this, u, p)); break;
            case PICK_SAVE_IN: {
                String name = Files.name(getContentResolver(), u);
                String[] s = slots();
                int guess = Files.guessSlot(name);
                s[guess - 1] += " \u2190";
                askSlot(getString(R.string.dlg_import, name), s, i -> done(Files.importSave(this, u, i)));
                break;
            }
            case PICK_SAVE_OUT: done(Files.exportSave(this, exportSlot, u)); break;
            case PICK_LOG: writeLog(u); break;
            default: break;
        }
    }

    private void publishShortcut() {
        try {
            ShortcutManager sm = getSystemService(ShortcutManager.class);
            sm.setDynamicShortcuts(Collections.singletonList(new ShortcutInfo.Builder(this, "options")
                    .setShortLabel(getString(R.string.shortcut_options)).setLongLabel(getString(R.string.shortcut_options_long))
                    .setIcon(Icon.createWithResource(this, R.mipmap.ic_launcher))
                    .setIntent(menuIntent(this)).build()));
        } catch (RuntimeException ignored) { }
    }

    private interface Flip { void set(boolean on); }
    private interface Pick { void set(int i); }

    private LinearLayout column() { LinearLayout l = new LinearLayout(this); l.setOrientation(LinearLayout.VERTICAL); return l; }

    private LinearLayout subPage(int title) {
        LinearLayout p = column(), back = new LinearLayout(this);
        p.setPadding(0, dp(6), 0, dp(18));
        back.setGravity(Gravity.CENTER_VERTICAL);
        back.setPadding(dp(8), 0, dp(14), 0);
        back.setBackground(rowStates());
        back.setFocusable(true);
        back.setContentDescription(getString(R.string.back_from, getString(title)));
        back.setOnClickListener(v -> show(MAIN));
        back.addView(arrow(180));
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.leftMargin = dp(8);
        back.addView(text(getString(title), 23, bold, CHALK), lp);
        p.addView(back, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(54)));
        return p;
    }

    private LinearLayout row(String title, String help, View control, View.OnClickListener click) {
        LinearLayout r = new LinearLayout(this), words = column();
        r.setGravity(Gravity.CENTER_VERTICAL);
        r.setMinimumHeight(dp(56));
        r.setPadding(dp(14), dp(8), dp(12), dp(8));
        words.addView(text(title, 17.5f, bold, CHALK));
        if (help != null) words.addView(text(help, 13.5f, plain, DUST));
        r.addView(words, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.leftMargin = dp(18);
        r.addView(control, lp);
        if (click != null) {
            r.setBackground(rowStates());
            r.setFocusable(true);
            r.setOnClickListener(click);
        }
        return r;
    }

    private View toggle(String title, String help, boolean on, boolean enabled, Flip then) {
        Switch s = new Switch(this);
        int[][] st = { { android.R.attr.state_checked }, { } };
        s.setThumbTintList(new ColorStateList(st, new int[] { LIGHT, DUST }));
        s.setTrackTintList(new ColorStateList(st, new int[] { SHELL, KEY_LIT }));
        s.setChecked(on);
        s.setClickable(false);
        s.setFocusable(false);
        if (!enabled) { s.setEnabled(false); s.setAlpha(0.4f); }
        return row(title, help, s, !enabled ? null : v -> { s.toggle(); then.set(s.isChecked()); });
    }

    private RadioButton dot(boolean on) {
        RadioButton d = new RadioButton(this);
        d.setButtonTintList(new ColorStateList(new int[][] { { android.R.attr.state_checked }, { } }, new int[] { LIGHT, DUST }));
        d.setClickable(false);
        d.setFocusable(false);
        d.setChecked(on);
        return d;
    }

    private void choice(LinearLayout p, int[] names, int[] helps, int now, Pick then) {
        RadioButton[] dots = new RadioButton[names.length];
        for (int i = 0; i < names.length; i++) {
            int me = i;
            dots[i] = dot(i == now);
            p.addView(row(getString(names[i]), getString(helps[i]), dots[i], v -> {
                for (int k = 0; k < dots.length; k++) dots[k].setChecked(k == me);
                then.set(me);
            }));
        }
    }

    private View value(String s) {
        LinearLayout l = new LinearLayout(this);
        l.setGravity(Gravity.CENTER_VERTICAL);
        l.addView(text(s, 17, bold, LIGHT));
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(dp(20), dp(20));
        lp.leftMargin = dp(6);
        l.addView(arrow(0), lp);
        return l;
    }

    private ImageView arrow(int turn) { ImageView i = new ImageView(this); i.setImageResource(R.drawable.ic_flecha); i.setRotation(turn); return i; }

    private View line() {
        View v = new View(this);
        v.setBackgroundColor(LINE);
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Math.max(1, dp(1.5f)));
        lp.setMargins(dp(14), dp(2), dp(14), dp(2));
        v.setLayoutParams(lp);
        return v;
    }

    private TextView heading(int s) { TextView t = text(getString(s), 19, bold, LIGHT); t.setPadding(dp(14), dp(24), dp(14), dp(2)); t.setAccessibilityHeading(true); return t; }
    private TextView note(String s) { TextView t = text(s, 13.5f, plain, DUST); t.setLineSpacing(0, 1.12f); t.setPadding(dp(14), dp(6), dp(14), dp(6)); return t; }

    private TextView button(int label, View.OnClickListener click) {
        TextView t = text(getString(label), 15, bold, CHALK);
        t.setGravity(Gravity.CENTER);
        t.setMinHeight(dp(48));
        t.setPadding(dp(16), dp(6), dp(16), dp(6));
        StateListDrawable bg = new StateListDrawable();
        bg.addState(new int[] { android.R.attr.state_pressed }, shape(KEY_LIT, 0, 0));
        bg.addState(new int[] { android.R.attr.state_focused }, shape(KEY, LIGHT, 2));
        bg.addState(new int[0], shape(KEY, 0, 0));
        t.setBackground(bg);
        t.setFocusable(true);
        t.setOnClickListener(click);
        return t;
    }

    private View buttons(TextView... bs) {
        LinearLayout l = new LinearLayout(this);
        l.setPadding(dp(14), dp(6), dp(14), dp(6));
        for (int i = 0; i < bs.length; i++) {
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 1);
            if (i > 0) lp.leftMargin = dp(10);
            l.addView(bs[i], lp);
        }
        return l;
    }

    private TextView text(String s, float sp, Typeface tf, int color) { TextView t = new TextView(this); t.setText(s); t.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp); t.setTypeface(tf); t.setTextColor(color); return t; }

    private GradientDrawable shape(int fill, int stroke, int width) {
        GradientDrawable g = new GradientDrawable();
        g.setColor(fill);
        g.setCornerRadius(dp(8));
        if (width > 0) g.setStroke(dp(width), stroke);
        return g;
    }

    private StateListDrawable rowStates() {
        StateListDrawable s = new StateListDrawable();
        s.addState(new int[] { android.R.attr.state_pressed }, shape(KEY, 0, 0));
        s.addState(new int[] { android.R.attr.state_focused }, shape(0x33A07C8E, LIGHT, 2));
        return s;
    }

    private LinearLayout.LayoutParams below(int top) {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.topMargin = dp(top);
        return lp;
    }

    private abstract static class Drawn extends Drawable {
        final Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
        @Override public void setAlpha(int a) { }
        @Override public void setColorFilter(ColorFilter f) { }
        @Override public int getOpacity() { return PixelFormat.TRANSLUCENT; }
    }

    private final class Shell extends Drawn {
        private final android.graphics.Path drop = new android.graphics.Path();
        @Override public void draw(Canvas c) {
            Rect b = getBounds();
            c.drawColor(CASE);
            p.setColor(DROP);
            float left = b.left + dp(18), right = b.left + b.width() * 0.42f - dp(15);
            float[][] at = { { left, 0.16f, 1f }, { left, 0.55f, 0.7f }, { left, 0.86f, 1.15f }, { right, 0.08f, 0.8f }, { right, 0.38f, 1.1f }, { right, 0.72f, 0.75f } };
            for (float[] d : at) {
                float x = d[0], y = b.top + b.height() * d[1], r = dp(6) * d[2];
                drop.reset();
                drop.moveTo(x, y - 2.4f * r);
                drop.cubicTo(x + 0.5f * r, y - 1.3f * r, x + r, y - 0.7f * r, x + r, y);
                drop.arcTo(x - r, y - r, x + r, y + r, 0, 180, false);
                drop.cubicTo(x - r, y - 0.7f * r, x - 0.5f * r, y - 1.3f * r, x, y - 2.4f * r);
                drop.close();
                c.drawPath(drop, p);
            }
        }
    }

    private final class Glass extends Drawn {
        @Override public void draw(Canvas c) {
            Rect b = getBounds();
            p.setShader(new LinearGradient(0, b.top, 0, b.bottom, SCREEN_TOP, SCREEN_LOW, Shader.TileMode.CLAMP));
            c.drawRect(b, p);
        }
        @Override public void getOutline(android.graphics.Outline o) { o.setRoundRect(getBounds(), dp(12)); }
    }

    private final class Key extends Drawn {
        private final int color, ring;
        Key(int color, int ring) { this.color = color; this.ring = ring; }
        @Override public void draw(Canvas c) {
            Rect b = getBounds();
            float r = dp(14);
            p.setStyle(Paint.Style.FILL);
            p.setColor(SHELL_LOW);
            c.drawRoundRect(b.left, b.top, b.right, b.bottom, r, r, p);
            p.setColor(color);
            c.drawRoundRect(b.left, b.top, b.right, b.bottom - dp(4), r, r, p);
            if (ring != 0) {
                float w = dp(3);
                p.setStyle(Paint.Style.STROKE);
                p.setStrokeWidth(w);
                p.setColor(ring);
                c.drawRoundRect(b.left + w / 2, b.top + w / 2, b.right - w / 2, b.bottom - w / 2, r, r, p);
            }
        }
    }
}