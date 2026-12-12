package io.github.viendax.minelib;

import android.app.Presentation;
import android.content.Context;
import android.graphics.Color;
import android.graphics.PixelFormat;
import android.hardware.HardwareBuffer;
import android.hardware.display.DisplayManager;
import android.hardware.display.VirtualDisplay;
import android.media.Image;
import android.media.ImageReader;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.Looper;
import android.os.SystemClock;
import android.util.Log;
import android.util.SparseArray;
import android.view.InputDevice;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.webkit.CookieManager;
import android.webkit.JavascriptInterface;
import android.webkit.PermissionRequest;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.ServiceWorkerClient;
import android.webkit.ServiceWorkerController;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;

import java.io.ByteArrayInputStream;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;
import java.util.HashMap;
import java.util.Map;

/**
 * (v502) Les pages des écrans du jeu sur Android : « Je ne vois pas les sites internet sur
 * l'écran, tout doit fonctionner comme sur PC » (Viendax, 12 décembre).
 *
 * <p>Sur PC, chaque écran est un onglet d'Edge (WebView2) dont les images partent au jeu. Ici,
 * chaque écran est un WebView d'Android (le Chromium du système) posé seul dans une
 * {@link Presentation} sur un écran virtuel ({@link VirtualDisplay}) qui dessine dans un
 * {@link ImageReader} : on n'en voit rien à l'écran du téléphone, et chaque image de la page
 * (vidéos comprises) part au jeu, qui la pose sur la télé.
 *
 * <p>Ce fichier ne décide rien : il fait ce que dit le jeu (`crates/app/src/edge/android.rs`,
 * par {@link #ordre}) et lui demande tout le reste par les méthodes natives de {@link Jeu}
 * (`ecrans…`) : quelle page peut s'ouvrir (le filtre des pages, le DNS familial, le lecteur
 * du jeu), quelle ressource peut se charger, ce que disent les scripts des pages, les images.
 * Le filtre est le même que sur PC, dans le jeu.
 *
 * <p>Tout se fait sur le fil de l'interface d'Android (le WebView l'exige), sauf la lecture des
 * images (un fil à part) et les questions sur les ressources (les fils du WebView).
 */
final class Ecrans {
    private static final String TAG = "minelib";

    /** Ce que le jeu peut demander (`android.rs` : `Ordre`). */
    static final int OUVRIR = 1, CHARGER = 2, FERMER = 3, SOURIS = 4, MOLETTE = 5, TOUCHE = 6,
            SCRIPT = 7, FOCUS = 8, SCRIPTS = 9, LARGEUR = 10, ARRIERE = 11, AVANT = 12,
            TEXTE = 13, QUITTER = 14, AGENT = 15, DOUBLE = 16;

    /** La page d'un écran, et tout ce qui la fait vivre. */
    private static final class Onglet {
        int id, w, h;
        ImageReader lecteur;
        VirtualDisplay ecran;
        Presentation presentation;
        FrameLayout cadre;
        WebView vue;
        /** La vue du plein écran de la page (une vidéo mise en plein écran), posée sur elle. */
        View pleinEcran;
        WebChromeClient.CustomViewCallback finPleinEcran;
        /** L'adresse de la page principale (ce que les scripts disent vient d'elle). */
        volatile String url = "";
        /** Le jeton de ses scripts : un cadre de la page ne le connaît pas. */
        String jeton;
        /** Les scripts posés à chaque page (le jeu les donne avant l'ouverture). */
        String scripts = "";
        /** Le bouton de la souris est tenu (un glisser) ; depuis quand. */
        boolean bouton;
        long appui;
        boolean ferme;
    }

    private final Jeu jeu;
    private final Handler ui = new Handler(Looper.getMainLooper());
    private final HandlerThread filImages = new HandlerThread("minelib-ecrans");
    private final Handler images;
    private final SparseArray<Onglet> onglets = new SparseArray<>();
    /** Les scripts des pages, par onglet, donnés avant l'ouverture (`SCRIPTS`). */
    private final SparseArray<String> scriptsDonnes = new SparseArray<>();
    private final SecureRandom hasard = new SecureRandom();
    private String agent;
    private boolean travailleurPose;

    Ecrans(Jeu jeu) {
        this.jeu = jeu;
        filImages.start();
        images = new Handler(filImages.getLooper());
    }

    /** Ce que le jeu demande (n'importe quel fil) : fait sur le fil de l'interface. */
    void ordre(final int quoi, final int id, final int a, final int b, final int c, final String texte) {
        ui.post(() -> {
            try {
                faire(quoi, id, a, b, c, texte == null ? "" : texte);
            } catch (Throwable e) {
                Log.w(TAG, "écrans : ordre " + quoi + " (onglet " + id + ") : " + e);
            }
        });
    }

    private void faire(int quoi, int id, int a, int b, int c, String texte) {
        if (quoi == AGENT) {
            agent = texte;
            return;
        }
        if (quoi == SCRIPTS) {
            scriptsDonnes.put(id, texte);
            return;
        }
        if (quoi == QUITTER) {
            for (int i = onglets.size() - 1; i >= 0; i--) {
                fermer(onglets.valueAt(i));
            }
            onglets.clear();
            return;
        }
        if (quoi == OUVRIR) {
            ouvrir(id, Math.max(64, a), Math.max(64, b), texte);
            return;
        }
        Onglet o = onglets.get(id);
        if (o == null || o.ferme) {
            return;
        }
        switch (quoi) {
            case CHARGER:
                o.vue.loadUrl(texte);
                break;
            case FERMER:
                onglets.remove(id);
                fermer(o);
                break;
            case SOURIS:
                souris(o, c, a, b);
                break;
            case MOLETTE:
                molette(o, a, b, c);
                break;
            case TOUCHE:
                touche(o, a, b);
                break;
            case SCRIPT:
                o.vue.evaluateJavascript(texte, null);
                break;
            case FOCUS:
                o.vue.requestFocus();
                break;
            case LARGEUR: {
                // Une page plus étroite que l'écran (le volet est à côté) : elle se met en page
                // dans la partie gauche, comme sur PC.
                int l = (a <= 0 || a >= o.w) ? o.w : Math.max(200, a);
                ViewGroup.LayoutParams p = o.vue.getLayoutParams();
                if (p != null && p.width != l) {
                    p.width = l;
                    o.vue.setLayoutParams(p);
                }
                break;
            }
            case ARRIERE:
                if (o.vue.canGoBack()) {
                    o.vue.goBack();
                }
                break;
            case AVANT:
                if (o.vue.canGoForward()) {
                    o.vue.goForward();
                }
                break;
            case TEXTE:
                // Le texte tapé, dans le champ de la page qui a le focus (comme Input.insertText
                // sur PC).
                o.vue.evaluateJavascript("(()=>{try{document.execCommand('insertText',false,"
                        + chaineJs(texte) + ");}catch(e){}})()", null);
                break;
            case DOUBLE:
                // Le double clic au milieu du lecteur de la page (le plein écran de YouTube) :
                // le script dit où est le lecteur ([x,y]), puis deux clics y arrivent.
                o.vue.evaluateJavascript(texte, r -> doubleClic(o, r));
                break;
            default:
                break;
        }
    }

    /** Un nouvel écran : l'écran virtuel, sa présentation, sa page. */
    private void ouvrir(int id, int w, int h, String url) {
        Onglet ancien = onglets.get(id);
        if (ancien != null && !ancien.ferme) {
            ancien.vue.loadUrl(url);
            return;
        }
        final Onglet o = new Onglet();
        o.id = id;
        o.w = w;
        o.h = h;
        byte[] j = new byte[16];
        hasard.nextBytes(j);
        StringBuilder s = new StringBuilder();
        for (byte x : j) {
            s.append(Integer.toHexString((x & 0xff) | 0x100).substring(1));
        }
        o.jeton = s.toString();
        String donnes = scriptsDonnes.get(id);
        if (donnes == null) {
            donnes = scriptsDonnes.get(0, "");
        }
        o.scripts = donnes;
        if (Build.VERSION.SDK_INT >= 29) {
            o.lecteur = ImageReader.newInstance(w, h, PixelFormat.RGBA_8888, 3,
                    HardwareBuffer.USAGE_CPU_READ_OFTEN | HardwareBuffer.USAGE_GPU_COLOR_OUTPUT);
        } else {
            o.lecteur = ImageReader.newInstance(w, h, PixelFormat.RGBA_8888, 3);
        }
        o.lecteur.setOnImageAvailableListener(r -> image(o, r), images);
        DisplayManager dm = (DisplayManager) jeu.getSystemService(Context.DISPLAY_SERVICE);
        // Un écran à 160 points par pouce : un pixel de la page est un pixel de l'image (comme
        // sur PC). À lui seul : rien d'autre n'y va.
        o.ecran = dm.createVirtualDisplay("minelib-ecran-" + id, w, h, 160, o.lecteur.getSurface(),
                DisplayManager.VIRTUAL_DISPLAY_FLAG_OWN_CONTENT_ONLY
                        | DisplayManager.VIRTUAL_DISPLAY_FLAG_PRESENTATION);
        if (o.ecran == null) {
            Log.w(TAG, "écrans : onglet " + id + " : pas d'écran virtuel");
            o.lecteur.close();
            return;
        }
        o.presentation = new Presentation(jeu, o.ecran.getDisplay());
        Context ctx = o.presentation.getContext();
        o.cadre = new FrameLayout(ctx);
        o.cadre.setBackgroundColor(Color.WHITE);
        o.vue = new WebView(ctx);
        regler(o);
        o.cadre.addView(o.vue, new FrameLayout.LayoutParams(w, h));
        o.presentation.setContentView(o.cadre);
        try {
            o.presentation.show();
        } catch (Throwable e) {
            Log.w(TAG, "écrans : onglet " + id + " : présentation impossible : " + e);
            fermer(o);
            return;
        }
        onglets.put(id, o);
        o.vue.requestFocus();
        o.url = url;
        o.vue.loadUrl(url);
        Log.i(TAG, "écrans : onglet " + id + " ouvert (" + w + " × " + h + ")");
    }

    /** Les réglages d'une page : rien qui ouvre une fenêtre, une permission ou un fichier. */
    private void regler(final Onglet o) {
        WebView v = o.vue;
        WebSettings s = v.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setDatabaseEnabled(true);
        s.setMediaPlaybackRequiresUserGesture(false);
        s.setAllowFileAccess(false);
        s.setAllowContentAccess(false);
        s.setGeolocationEnabled(false);
        s.setSaveFormData(false);
        s.setSupportMultipleWindows(false);
        s.setJavaScriptCanOpenWindowsAutomatically(false);
        s.setSupportZoom(false);
        s.setBuiltInZoomControls(false);
        s.setDisplayZoomControls(false);
        s.setTextZoom(100);
        // La page fait la largeur de l'écran (1 280 pixels), comme sur PC : pas la mise en page
        // d'un téléphone.
        s.setUseWideViewPort(false);
        s.setLoadWithOverviewMode(false);
        s.setUserAgentString(agent != null && !agent.isEmpty() ? agent
                : bureau(WebSettings.getDefaultUserAgent(o.presentation.getContext())));
        CookieManager.getInstance().setAcceptCookie(true);
        CookieManager.getInstance().setAcceptThirdPartyCookies(v, true);
        v.setBackgroundColor(Color.WHITE);
        v.setVerticalScrollBarEnabled(false);
        v.setHorizontalScrollBarEnabled(false);
        v.setFocusable(true);
        v.setFocusableInTouchMode(true);
        v.addJavascriptInterface(new Pont(o), "MinelibHote");
        v.setDownloadListener((url, ua, cd, mime, len) -> {
            // Rien ne se télécharge depuis un écran.
        });
        v.setWebViewClient(new WebViewClient() {
            @Override
            public boolean shouldOverrideUrlLoading(WebView vue, WebResourceRequest r) {
                String url = r.getUrl().toString();
                String d = Jeu.ecransNavigation(o.id, url, r.isForMainFrame(),
                        Build.VERSION.SDK_INT >= 24 && r.isRedirect());
                if ("a".equals(d)) {
                    if (r.isForMainFrame()) {
                        o.url = url;
                    }
                    return false;
                }
                if (d != null && d.length() > 1 && d.charAt(0) == 'o') {
                    vue.loadUrl(d.substring(1));
                }
                // Toute autre réponse (« x », rien) : la page ne s'ouvre pas.
                return true;
            }

            @Override
            public WebResourceResponse shouldInterceptRequest(WebView vue, WebResourceRequest r) {
                return ressource(o.id, r.getUrl().toString(), r.isForMainFrame());
            }

            @Override
            public void onPageStarted(WebView vue, String url, android.graphics.Bitmap icone) {
                o.url = url;
                poserScripts(o);
            }

            @Override
            public void onPageCommitVisible(WebView vue, String url) {
                poserScripts(o);
            }

            @Override
            public void onPageFinished(WebView vue, String url) {
                poserScripts(o);
            }

            @Override
            public void doUpdateVisitedHistory(WebView vue, String url, boolean recharge) {
                o.url = url;
                Jeu.ecransHistorique(o.id, vue.canGoBack(), vue.canGoForward());
            }

            @Override
            public boolean onRenderProcessGone(WebView vue, RenderProcessGoneDetail d) {
                // Le Chromium d'Android est tombé : sans cette réponse, tout le jeu tomberait
                // avec lui. L'onglet se ferme ; le jeu relance son navigateur.
                Log.w(TAG, "écrans : onglet " + o.id + " : moteur des pages tombé");
                onglets.remove(o.id);
                fermer(o);
                Jeu.ecransTombe(o.id);
                return true;
            }
        });
        v.setWebChromeClient(new WebChromeClient() {
            @Override
            public void onPermissionRequest(PermissionRequest r) {
                // Ni caméra, ni micro, ni rien d'autre.
                r.deny();
            }

            @Override
            public void onShowCustomView(View vue, CustomViewCallback fin) {
                // La page met une vidéo en plein écran : elle couvre la page, dans l'écran.
                cacherPleinEcran(o);
                o.pleinEcran = vue;
                o.finPleinEcran = fin;
                o.cadre.addView(vue, new FrameLayout.LayoutParams(o.w, o.h));
            }

            @Override
            public void onHideCustomView() {
                cacherPleinEcran(o);
            }
        });
        if (!travailleurPose && Build.VERSION.SDK_INT >= 24) {
            // Ce que charge un « service worker » d'une page passe aussi par le filtre.
            travailleurPose = true;
            ServiceWorkerController.getInstance().setServiceWorkerClient(new ServiceWorkerClient() {
                @Override
                public WebResourceResponse shouldInterceptRequest(WebResourceRequest r) {
                    return ressource(0, r.getUrl().toString(), false);
                }
            });
        }
    }

    private void cacherPleinEcran(Onglet o) {
        if (o.pleinEcran != null) {
            o.cadre.removeView(o.pleinEcran);
            o.pleinEcran = null;
        }
        if (o.finPleinEcran != null) {
            WebChromeClient.CustomViewCallback f = o.finPleinEcran;
            o.finPleinEcran = null;
            try {
                f.onCustomViewHidden();
            } catch (Throwable e) {
                // (La page a déjà quitté le plein écran.)
            }
        }
    }

    /** Une ressource de la page : le jeu dit si elle se charge, et sert ses propres pages. */
    private static WebResourceResponse ressource(int id, String url, boolean principale) {
        String d = Jeu.ecransRessource(id, url, principale);
        if ("a".equals(d)) {
            return null;
        }
        Map<String, String> entetes = new HashMap<>();
        entetes.put("Cache-Control", "no-store");
        if (d != null && d.length() > 1 && d.charAt(0) == 'h') {
            return new WebResourceResponse("text/html", "utf-8", 200, "OK", entetes,
                    new ByteArrayInputStream(d.substring(1).getBytes(StandardCharsets.UTF_8)));
        }
        String page = "<!doctype html><meta charset=utf-8><body style=\"background:#111;color:#bbb;"
                + "font:20px sans-serif;display:flex;align-items:center;justify-content:center;height:90vh\">"
                + "Ce site ne s'ouvre pas sur les écrans.</body>";
        return new WebResourceResponse("text/html", "utf-8", 403, "Forbidden", entetes,
                new ByteArrayInputStream(page.getBytes(StandardCharsets.UTF_8)));
    }

    /**
     * Les scripts du jeu dans la page (à chaque étape du chargement : ils ne se posent qu'une
     * fois par page). Le premier donne aux suivants `window.chrome.webview.postMessage`, comme
     * dans Edge, avec le jeton de l'onglet.
     */
    private void poserScripts(Onglet o) {
        if (o.ferme) {
            return;
        }
        String pont = "(()=>{if(window.top!==window)return;window.chrome=window.chrome||{};"
                + "if(!window.chrome.webview||!window.chrome.webview.__mlb){const j='" + o.jeton + "';"
                + "const h=window.MinelibHote;window.chrome.webview={__mlb:1,postMessage:m=>{try{"
                + "h.dit(j,typeof m==='string'?m:JSON.stringify(m));}catch(e){}}};}})();";
        String s = scriptsDonnes.get(o.id);
        o.vue.evaluateJavascript(pont + (s != null ? s : o.scripts), null);
    }

    /** Ce que disent les scripts de la page principale (le jeton le prouve). */
    private static final class Pont {
        private final Onglet o;

        Pont(Onglet o) {
            this.o = o;
        }

        @JavascriptInterface
        public void dit(String jeton, String texte) {
            if (o.ferme || jeton == null || !jeton.equals(o.jeton) || texte == null) {
                return;
            }
            Jeu.ecransMessage(o.id, texte, o.url);
        }
    }

    /** Une image de la page est prête : elle part au jeu (sur le fil des images). */
    private static void image(Onglet o, ImageReader r) {
        Image img = null;
        try {
            img = r.acquireLatestImage();
            if (img == null || o.ferme) {
                return;
            }
            Image.Plane p = img.getPlanes()[0];
            Jeu.ecransImage(o.id, p.getBuffer(), img.getWidth(), img.getHeight(), p.getRowStride());
        } catch (Throwable e) {
            Log.w(TAG, "écrans : image de l'onglet " + o.id + " : " + e);
        } finally {
            if (img != null) {
                img.close();
            }
        }
    }

    /** La souris : 0 déplacement, 1 appui, 2 relâche (le bouton gauche). */
    private void souris(Onglet o, int genre, int x, int y) {
        long t = SystemClock.uptimeMillis();
        switch (genre) {
            case 0:
                if (o.bouton) {
                    toucher(o, MotionEvent.ACTION_MOVE, x, y, t, MotionEvent.BUTTON_PRIMARY);
                } else {
                    survol(o, MotionEvent.ACTION_HOVER_MOVE, x, y, t);
                }
                break;
            case 1:
                if (o.bouton) {
                    toucher(o, MotionEvent.ACTION_UP, x, y, t, 0);
                }
                o.bouton = true;
                o.appui = t;
                toucher(o, MotionEvent.ACTION_DOWN, x, y, t, MotionEvent.BUTTON_PRIMARY);
                break;
            case 2:
                if (o.bouton) {
                    o.bouton = false;
                    toucher(o, MotionEvent.ACTION_UP, x, y, t, 0);
                }
                break;
            default:
                break;
        }
    }

    private static MotionEvent evenement(long appui, long t, int action, int x, int y, int boutons) {
        MotionEvent.PointerProperties[] pp = {new MotionEvent.PointerProperties()};
        pp[0].id = 0;
        pp[0].toolType = MotionEvent.TOOL_TYPE_MOUSE;
        MotionEvent.PointerCoords[] pc = {new MotionEvent.PointerCoords()};
        pc[0].x = x;
        pc[0].y = y;
        pc[0].pressure = boutons != 0 ? 1f : 0f;
        pc[0].size = 1f;
        return MotionEvent.obtain(appui, t, action, 1, pp, pc, 0, boutons, 1f, 1f, 0, 0,
                InputDevice.SOURCE_MOUSE, 0);
    }

    private static void toucher(Onglet o, int action, int x, int y, long t, int boutons) {
        MotionEvent e = evenement(o.appui == 0 ? t : o.appui, t, action, x, y, boutons);
        o.vue.dispatchTouchEvent(e);
        e.recycle();
    }

    private static void survol(Onglet o, int action, int x, int y, long t) {
        MotionEvent e = evenement(t, t, action, x, y, 0);
        o.vue.dispatchGenericMotionEvent(e);
        e.recycle();
    }

    /** La molette : `dy` en crans de 120 (comme sous Windows ; vers le bas, négatif). */
    private static void molette(Onglet o, int x, int y, int dy) {
        long t = SystemClock.uptimeMillis();
        MotionEvent.PointerProperties[] pp = {new MotionEvent.PointerProperties()};
        pp[0].id = 0;
        pp[0].toolType = MotionEvent.TOOL_TYPE_MOUSE;
        MotionEvent.PointerCoords[] pc = {new MotionEvent.PointerCoords()};
        pc[0].x = x;
        pc[0].y = y;
        pc[0].setAxisValue(MotionEvent.AXIS_VSCROLL, dy / 120f);
        MotionEvent e = MotionEvent.obtain(t, t, MotionEvent.ACTION_SCROLL, 1, pp, pc, 0, 0, 1f, 1f, 0, 0,
                InputDevice.SOURCE_MOUSE, 0);
        o.vue.dispatchGenericMotionEvent(e);
        e.recycle();
    }

    /** Une touche (code d'Android, touches de modification) : appuyée puis relâchée. */
    private static void touche(Onglet o, int code, int meta) {
        long t = SystemClock.uptimeMillis();
        o.vue.dispatchKeyEvent(new KeyEvent(t, t, KeyEvent.ACTION_DOWN, code, 0, meta));
        o.vue.dispatchKeyEvent(new KeyEvent(t, t, KeyEvent.ACTION_UP, code, 0, meta));
    }

    /** Le double clic au milieu du lecteur ([x,y], la réponse du script). */
    private void doubleClic(Onglet o, String r) {
        if (o.ferme || r == null) {
            return;
        }
        String s = r.replace("[", "").replace("]", "").replace("\"", "").trim();
        String[] xy = s.split(",");
        if (xy.length != 2) {
            return;
        }
        int x, y;
        try {
            x = Math.round(Float.parseFloat(xy[0].trim()));
            y = Math.round(Float.parseFloat(xy[1].trim()));
        } catch (NumberFormatException e) {
            return;
        }
        if (x < 1 || y < 1 || x > 8192 || y > 8192) {
            return;
        }
        long t = SystemClock.uptimeMillis();
        for (int i = 0; i < 2; i++) {
            o.appui = t;
            toucher(o, MotionEvent.ACTION_DOWN, x, y, t, MotionEvent.BUTTON_PRIMARY);
            toucher(o, MotionEvent.ACTION_UP, x, y, t + 40, 0);
            t += 90;
        }
        o.bouton = false;
    }

    private void fermer(Onglet o) {
        if (o.ferme) {
            return;
        }
        o.ferme = true;
        try {
            cacherPleinEcran(o);
            o.vue.stopLoading();
            o.vue.loadUrl("about:blank");
            o.cadre.removeAllViews();
            o.vue.destroy();
        } catch (Throwable e) {
            Log.w(TAG, "écrans : fermeture de l'onglet " + o.id + " : " + e);
        }
        try {
            o.presentation.dismiss();
        } catch (Throwable e) {
            // (Déjà fermée.)
        }
        if (o.ecran != null) {
            o.ecran.release();
        }
        final ImageReader r = o.lecteur;
        // Le lecteur d'images se ferme sur son fil (une image peut y être en cours).
        images.post(r::close);
        Log.i(TAG, "écrans : onglet " + o.id + " fermé");
    }

    /** Une chaîne JavaScript (guillemets compris) qui vaut `s`. */
    private static String chaineJs(String s) {
        StringBuilder b = new StringBuilder("\"");
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c == '"' || c == '\\') {
                b.append('\\').append(c);
            } else if (c < 0x20 || c == 0x2028 || c == 0x2029) {
                b.append(String.format("\\u%04x", (int) c));
            } else {
                b.append(c);
            }
        }
        return b.append('"').toString();
    }

    /** Le jeu passe derrière (`pause`) ou revient : les vidéos des pages s'arrêtent. */
    void enPause(final boolean pause) {
        ui.post(() -> {
            for (int i = 0; i < onglets.size(); i++) {
                Onglet o = onglets.valueAt(i);
                if (o.ferme) {
                    continue;
                }
                try {
                    if (pause) {
                        o.vue.evaluateJavascript("document.querySelectorAll('video,audio').forEach("
                                + "m=>{try{m.pause();}catch(e){}})", null);
                        o.vue.onPause();
                    } else {
                        o.vue.onResume();
                    }
                } catch (Throwable e) {
                    Log.w(TAG, "écrans : pause de l'onglet " + o.id + " : " + e);
                }
            }
            if (onglets.size() > 0) {
                if (pause) {
                    onglets.valueAt(0).vue.pauseTimers();
                } else {
                    onglets.valueAt(0).vue.resumeTimers();
                }
            }
        });
    }

    /**
     * L'agent d'un navigateur de bureau (les pages comme sur PC : la largeur d'un écran, pas le
     * site pour téléphone), au numéro du Chromium d'Android.
     */
    static String bureau(String ua) {
        String chrome = "Chrome/130.0.0.0";
        if (ua != null) {
            java.util.regex.Matcher m = java.util.regex.Pattern.compile("Chrome/[0-9.]+").matcher(ua);
            if (m.find()) {
                chrome = m.group();
            }
        }
        return "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) " + chrome
                + " Safari/537.36";
    }
}
