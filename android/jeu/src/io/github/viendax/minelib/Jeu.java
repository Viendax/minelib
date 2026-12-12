package io.github.viendax.minelib;

import android.app.NativeActivity;
import android.content.Context;
import android.graphics.Insets;
import android.os.Build;
import android.os.Bundle;
import android.text.InputType;
import android.util.Log;
import android.view.DisplayCutout;
import android.view.KeyEvent;
import android.view.RoundedCorner;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;

/**
 * (v490) L'activité du jeu : la NativeActivity d'Android (elle charge libminelib.so et lui
 * donne la surface et les touchers), avec ce que le jeu ne peut pas faire sans Java :
 * <ul>
 * <li>le plein écran : les barres d'Android (état, navigation, barre des tâches des grands
 * écrans) sont cachées et reviennent d'un glissé depuis le bord, comme dans tous les jeux ;
 * avant, la barre du bas couvrait le bas de l'interface (les boutons « Retour » et « Créer » de
 * l'écran du compte étaient coupés), et l'image s'étend sous l'encoche ;</li>
 * <li>les bords : la place que prennent l'encoche de la caméra et les gestes du système, que le
 * jeu lit ({@link #bords}) pour n'y rien mettre d'important ;</li>
 * <li>le clavier : une vue invisible reçoit ce que tape le clavier à l'écran, quel qu'il soit
 * (lettres accentuées, émojis, correction), et le jeu le lit ({@link #texte}). La
 * NativeActivity seule ne reçoit que les touches qu'un clavier veut bien envoyer une à une, et
 * en paysage Android couvrait tout l'écran d'une zone de saisie.</li>
 * </ul>
 * Rien d'autre ne change : le jeu reste tout entier dans libminelib.so.
 */
public class Jeu extends NativeActivity {
    /** (v502) Les pages des écrans du jeu ({@link Ecrans}), créées au premier ordre du jeu. */
    private volatile Ecrans ecrans;

    /** Encoche (gauche, haut, droite, bas), gestes du système (pareil), puis hauteur du clavier, en pixels. */
    private volatile int[] bords = new int[9];
    /** Ce que le clavier à l'écran a tapé depuis la dernière lecture. */
    private final StringBuilder tape = new StringBuilder();
    private Saisie saisie;
    private int relus;

    @Override
    protected void onCreate(Bundle etat) {
        Window w = getWindow();
        if (Build.VERSION.SDK_INT >= 28) {
            // L'image va aussi sous l'encoche (sur tous les bords à partir d'Android 11).
            WindowManager.LayoutParams p = w.getAttributes();
            p.layoutInDisplayCutoutMode = Build.VERSION.SDK_INT >= 30
                    ? WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
                    : WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
            w.setAttributes(p);
        }
        super.onCreate(etat);
        saisie = new Saisie(this);
        addContentView(saisie, new ViewGroup.LayoutParams(1, 1));
        w.getDecorView().setOnApplyWindowInsetsListener((v, in) -> {
            lireBords(in);
            return v.onApplyWindowInsets(in);
        });
        pleinEcran();
    }

    /**
     * (v502) Un ordre du jeu pour les pages de ses écrans (crates/app/src/edge/android.rs), fait
     * sur le fil de l'interface : voir {@link Ecrans}.
     */
    public void ecrans(int quoi, int id, int a, int b, int c, String texte) {
        Ecrans e = ecrans;
        if (e == null) {
            synchronized (this) {
                if (ecrans == null) {
                    ecrans = new Ecrans(this);
                }
                e = ecrans;
            }
        }
        e.ordre(quoi, id, a, b, c, texte);
    }

    // (v502) Les questions des pages des écrans au jeu : méthodes de libminelib.so, enregistrées
    // par le jeu quand il lance ses écrans (crates/app/src/edge/android.rs, `enregistrer`).
    // Les réponses : « a » oui, « x » non, « o<adresse> » ouvrir plutôt celle-là, « h<html> »
    // cette page ; toute autre réponse vaut non.
    static native String ecransNavigation(int id, String url, boolean principale, boolean redirige);

    static native String ecransRessource(int id, String url, boolean principale);

    static native void ecransMessage(int id, String texte, String source);

    static native void ecransHistorique(int id, boolean arriere, boolean avant);

    static native void ecransImage(int id, java.nio.ByteBuffer pixels, int largeur, int hauteur, int pas);

    static native void ecransTombe(int id);

    @Override
    protected void onPause() {
        super.onPause();
        // (v502) Le jeu passe derrière : les vidéos des écrans s'arrêtent.
        Ecrans e = ecrans;
        if (e != null) {
            e.enPause(true);
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        Ecrans e = ecrans;
        if (e != null) {
            e.enPause(false);
        }
    }

    @Override
    public void onWindowFocusChanged(boolean a) {
        super.onWindowFocusChanged(a);
        if (a) {
            pleinEcran();
        }
        relireBords();
    }

    /** Relit les bords de la fenêtre telle qu'elle est maintenant (sur le fil de l'interface). */
    private void relireBords() {
        View d = getWindow().getDecorView();
        WindowInsets in = d.getRootWindowInsets();
        if (in != null) {
            lireBords(in);
        }
        if (relus < 2) {
            // (Deux fois au lancement : ce que dit Android, pour le journal d'un appareil où les
            // bords ne viennent pas.)
            relus++;
            Log.i("minelib", "bords relus : " + in);
        }
    }

    /** Cache les barres d'Android ; un glissé depuis le bord les montre un instant. */
    @SuppressWarnings("deprecation")
    private void pleinEcran() {
        Window w = getWindow();
        if (Build.VERSION.SDK_INT >= 30) {
            w.setDecorFitsSystemWindows(false);
            WindowInsetsController c = w.getInsetsController();
            if (c != null) {
                c.hide(WindowInsets.Type.systemBars());
                c.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            }
        } else {
            w.getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                    | View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                    | View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        }
    }

    private void lireBords(WindowInsets in) {
        int[] b = new int[9];
        if (Build.VERSION.SDK_INT >= 28) {
            DisplayCutout c = in.getDisplayCutout();
            if (c != null) {
                b[0] = c.getSafeInsetLeft();
                b[1] = c.getSafeInsetTop();
                b[2] = c.getSafeInsetRight();
                b[3] = c.getSafeInsetBottom();
            }
        }
        if (Build.VERSION.SDK_INT >= 29) {
            Insets g = in.getMandatorySystemGestureInsets();
            b[4] = g.left;
            b[5] = g.top;
            b[6] = g.right;
            b[7] = g.bottom;
        }
        if (Build.VERSION.SDK_INT >= 30) {
            b[8] = in.getInsets(WindowInsets.Type.ime()).bottom;
        }
        if (Build.VERSION.SDK_INT >= 31) {
            // Les coins arrondis de l'écran : un coin de rayon r mange le coin de l'image sur
            // 0,3 r (r − r/√2) ; rien d'important plus près des bords que cela.
            int r = 0;
            int[] coins = {RoundedCorner.POSITION_TOP_LEFT, RoundedCorner.POSITION_TOP_RIGHT,
                    RoundedCorner.POSITION_BOTTOM_RIGHT, RoundedCorner.POSITION_BOTTOM_LEFT};
            for (int p : coins) {
                RoundedCorner c = in.getRoundedCorner(p);
                if (c != null) {
                    r = Math.max(r, c.getRadius());
                }
            }
            int marge = (r * 3 + 9) / 10;
            for (int i = 0; i < 4; i++) {
                b[i] = Math.max(b[i], marge);
            }
        }
        if (!java.util.Arrays.equals(b, bords)) {
            Log.i("minelib", "bords : encoche et coins " + b[0] + " " + b[1] + " " + b[2] + " " + b[3]
                    + ", gestes " + b[4] + " " + b[5] + " " + b[6] + " " + b[7] + ", clavier " + b[8]);
        }
        bords = b;
    }

    /**
     * Lu par le jeu : encoche et coins (gauche, haut, droite, bas), gestes du système, hauteur du
     * clavier, en pixels. La valeur connue est rendue tout de suite, et relue pour la fois
     * suivante (le jeu redemande chaque seconde).
     */
    public int[] bords() {
        runOnUiThread(this::relireBords);
        return bords;
    }

    /** Lu par le jeu : ce que le clavier à l'écran a tapé depuis la dernière fois (« \b » : effacer, « \n » : Entrée). */
    public String texte() {
        synchronized (tape) {
            if (tape.length() == 0) {
                return "";
            }
            String s = tape.toString();
            tape.setLength(0);
            return s;
        }
    }

    private void ajoute(CharSequence s) {
        synchronized (tape) {
            if (tape.length() < 4096) {
                tape.append(s);
            }
        }
    }

    /** Demandé par le jeu : ouvre ou ferme le clavier à l'écran. */
    public void clavier(final boolean ouvert) {
        runOnUiThread(() -> {
            InputMethodManager m = (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
            if (m == null || saisie == null) {
                return;
            }
            if (ouvert) {
                boolean main = saisie.requestFocus();
                m.restartInput(saisie);
                boolean vu = m.showSoftInput(saisie, 0);
                Log.i("minelib", "clavier demandé (vue de saisie : " + main + ", clavier : " + vu + ")");
            } else {
                m.hideSoftInputFromWindow(saisie.getWindowToken(), 0);
                pleinEcran();
            }
        });
    }

    /** La vue invisible qui a la main pour le clavier à l'écran. */
    private final class Saisie extends View {
        Saisie(Context c) {
            super(c);
            setFocusable(true);
            setFocusableInTouchMode(true);
        }

        @Override
        public boolean onCheckIsTextEditor() {
            return true;
        }

        @Override
        public InputConnection onCreateInputConnection(EditorInfo o) {
            // Du texte simple, sans proposition ni correction (pseudos, mots de passe, commandes),
            // et jamais la zone de saisie en plein écran qu'Android ouvre en paysage.
            o.inputType = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
                    | InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD;
            o.imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_FULLSCREEN
                    | EditorInfo.IME_ACTION_DONE;
            return new BaseInputConnection(this, false) {
                @Override
                public boolean commitText(CharSequence t, int position) {
                    ajoute(t);
                    return true;
                }

                @Override
                public boolean deleteSurroundingText(int avant, int apres) {
                    for (int i = 0; i < Math.max(1, avant); i++) {
                        ajoute("\b");
                    }
                    return true;
                }

                @Override
                public boolean sendKeyEvent(KeyEvent e) {
                    if (e.getAction() == KeyEvent.ACTION_DOWN) {
                        int k = e.getKeyCode();
                        if (k == KeyEvent.KEYCODE_DEL) {
                            ajoute("\b");
                        } else if (k == KeyEvent.KEYCODE_ENTER || k == KeyEvent.KEYCODE_NUMPAD_ENTER) {
                            ajoute("\n");
                        } else {
                            int c = e.getUnicodeChar();
                            if (c >= 32) {
                                ajoute(new String(Character.toChars(c)));
                            }
                        }
                    }
                    return true;
                }

                @Override
                public boolean performEditorAction(int action) {
                    ajoute("\n");
                    return true;
                }
            };
        }
    }
}
