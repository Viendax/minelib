package io.github.viendax.minelib.launcher;

import android.app.Activity;
import android.app.PendingIntent;
import android.content.ActivityNotFoundException;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageInfo;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageManager;
import android.content.pm.Signature;
import android.graphics.Typeface;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.provider.Settings;
import android.util.Log;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.lang.ref.WeakReference;
import java.net.HttpURLConnection;
import java.net.SocketTimeoutException;
import java.net.URL;
import java.net.UnknownHostException;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.HashSet;
import java.util.Locale;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * (v477) Le lanceur de Minelib pour Android : l'icône qu'on ouvre.
 *
 * <p>À l'ouverture, il lit la dernière Release sur GitHub (comme le lanceur pour Windows et Mac,
 * crates/launcher), installe ou met à jour le jeu ({@link #JEU}) s'il le faut, puis le lance.
 * Sans réseau, il lance le jeu déjà installé.
 *
 * <p>Ce qu'il installe est vérifié deux fois : l'empreinte SHA-256 publiée dans la même Release
 * (comme sur Windows), puis la clé qui a signé l'APK, qui doit être celle qui a signé ce lanceur.
 * Android, de son côté, refuse toute mise à jour signée par une autre clé. Le jeu arrive
 * compressé (`.gz`, environ 40 % de moins) quand la Release le porte, décompressé en le recevant.
 *
 * <p>Mises à jour sans appui (Android 12 et plus) : c'est lui qui a installé le jeu, il a la
 * permission UPDATE_PACKAGES_WITHOUT_USER_ACTION, et le jeu vise une version récente d'Android.
 * La première installation demande toujours un appui, et une fois la permission « installer des
 * applis inconnues ».
 *
 * <p>Lui-même se met à jour quand la Release porte un lanceur plus récent
 * (Minelib-Launcher-Android.version, comparé à son versionCode) : juste après avoir lancé le
 * jeu, sans appui (Android 12 et plus) ; avant Android 12, par un bouton.
 */
public final class Lanceur extends Activity {
    private static final String TAG = "MinelibLanceur";
    /** Le jeu (android/jeu/AndroidManifest.xml). */
    static final String JEU = "io.github.viendax.minelib";
    private static final String ACTIVITE_JEU = "android.app.NativeActivity";
    private static final String API =
            "https://api.github.com/repos/Viendax/minelib/releases/latest";
    /** Pièces jointes du lanceur dans chaque Release (noms comparés en minuscules). */
    private static final String LANCEUR_APK = "minelib-launcher-android.apk";
    private static final String LANCEUR_NUMERO = "minelib-launcher-android.version";
    private static final String ACTION_FIN = "io.github.viendax.minelib.launcher.FIN";
    private static final String EXTRA_LANCEUR = "lanceur";
    private static final int ATTENTE_MS = 15_000;
    /** Au-delà, un fichier sans taille annoncée est refusé. */
    private static final long TAILLE_MAX = 512L << 20;

    /** L'écran ouvert, pour le récepteur de fin d'installation ({@link Fin}). */
    private static WeakReference<Lanceur> ouvert = new WeakReference<>(null);

    private final Handler ui = new Handler(Looper.getMainLooper());
    private final ExecutorService fil = Executors.newSingleThreadExecutor();

    private TextView etat;
    private TextView versions;
    private ProgressBar barre;
    private Button bouton;
    private Button bouton2;

    /** Une vérification, un téléchargement ou une installation en cours. */
    private boolean occupe;
    /** Lancer le jeu dès qu'il est à jour (ouverture par l'icône). */
    private boolean lancerApres;
    /** Le lanceur plus récent, téléchargé et vérifié, qui attend d'être installé. */
    private volatile File lanceurPret;

    /** Ce que dit la dernière Release. */
    static final class Release {
        int version;
        String jeu;
        String jeuEmpreinte;
        long jeuTaille;
        /** Le même APK compressé (gzip) : moins à télécharger, s'il est publié. */
        String jeuGz;
        long jeuGzTaille;
        String lanceur;
        String lanceurEmpreinte;
        String lanceurNumero;
        long lanceurTaille;
        long lanceurVersion;
    }

    /** Un refus, avec sa raison telle qu'elle est montrée au joueur. */
    static final class Verification extends Exception {
        private static final long serialVersionUID = 1L;

        Verification(String raison) {
            super(raison);
        }
    }

    // -------------------------------------------------------------------------------------
    // L'écran
    // -------------------------------------------------------------------------------------

    @Override
    protected void onCreate(Bundle etatSauve) {
        super.onCreate(etatSauve);
        ouvert = new WeakReference<>(this);
        lancerApres = etatSauve == null;
        construireEcran();
        fil.execute(this::viderTelechargements);
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        lancerApres = true;
    }

    @Override
    protected void onResume() {
        super.onResume();
        ouvert = new WeakReference<>(this);
        if (!occupe) {
            verifier();
        }
    }

    private void construireEcran() {
        LinearLayout boite = new LinearLayout(this);
        boite.setOrientation(LinearLayout.VERTICAL);
        boite.setGravity(Gravity.CENTER);
        int marge = dp(24);
        boite.setPadding(marge, marge, marge, marge);
        boite.setBackgroundColor(0xFF12161C);

        TextView titre = texte(34, 0xFFFFFFFF);
        titre.setText("Minelib");
        titre.setTypeface(Typeface.DEFAULT_BOLD);
        boite.addView(titre);

        etat = texte(16, 0xFFD8DEE6);
        etat.setPadding(0, dp(16), 0, dp(12));
        boite.addView(etat);

        barre = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
        barre.setMax(1000);
        barre.setVisibility(View.GONE);
        boite.addView(barre, new LinearLayout.LayoutParams(
                dp(360), ViewGroup.LayoutParams.WRAP_CONTENT));

        bouton = new Button(this);
        bouton.setVisibility(View.GONE);
        boite.addView(bouton);
        bouton2 = new Button(this);
        bouton2.setVisibility(View.GONE);
        boite.addView(bouton2);

        versions = texte(12, 0xFF8A94A3);
        versions.setPadding(0, dp(16), 0, 0);
        boite.addView(versions);
        setContentView(boite);
    }

    private TextView texte(int sp, int couleur) {
        TextView t = new TextView(this);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        t.setTextColor(couleur);
        t.setGravity(Gravity.CENTER);
        return t;
    }

    private int dp(int v) {
        return Math.round(v * getResources().getDisplayMetrics().density);
    }

    private void montrer(String texte) {
        etat.setText(texte);
    }

    private void boutons(String a, Runnable quoiA, String b, Runnable quoiB) {
        regler(bouton, a, quoiA);
        regler(bouton2, b, quoiB);
    }

    private static void regler(Button bt, String texte, Runnable quoi) {
        if (texte == null) {
            bt.setVisibility(View.GONE);
            bt.setOnClickListener(null);
            return;
        }
        bt.setText(texte);
        bt.setOnClickListener(v -> quoi.run());
        bt.setVisibility(View.VISIBLE);
    }

    private void progression(long fait, long total) {
        if (total <= 0) {
            barre.setIndeterminate(true);
        } else {
            barre.setIndeterminate(false);
            barre.setProgress((int) Math.min(1000, fait * 1000 / total));
            montrer(String.format(Locale.FRANCE, "Téléchargement du jeu : %.1f Mo sur %.1f Mo",
                    fait / 1048576.0, total / 1048576.0));
        }
        barre.setVisibility(View.VISIBLE);
    }

    private void afficherVersions(long installe, Release r) {
        StringBuilder s = new StringBuilder();
        s.append(installe > 0 ? "Jeu installé : v" + installe : "Jeu pas encore installé");
        if (r != null) {
            s.append(" · dernière version : v").append(r.version);
        }
        s.append(" · lanceur ").append(maVersion());
        versions.setText(s);
    }

    // -------------------------------------------------------------------------------------
    // Ce qu'il fait
    // -------------------------------------------------------------------------------------

    /** Lit la dernière Release (et prend le lanceur plus récent s'il y en a un), puis décide. */
    private void verifier() {
        occupe = true;
        boutons(null, null, null, null);
        barre.setVisibility(View.GONE);
        montrer("Recherche de la dernière version…");
        fil.execute(() -> {
            Release r = null;
            String erreur = null;
            try {
                r = lireDerniere();
            } catch (Exception e) {
                Log.w(TAG, "GitHub : " + e);
                erreur = raison(e);
            }
            if (r != null && r.lanceurVersion > maVersion() && lanceurPret == null) {
                try {
                    lanceurPret = telechargerVerifie(r.lanceur, null, 0, r.lanceurEmpreinte,
                            r.lanceurTaille, "lanceur.apk", getPackageName(), r.lanceurVersion,
                            false);
                } catch (Exception e) {
                    // Pas grave : le jeu passe avant, on réessaiera à la prochaine ouverture.
                    Log.w(TAG, "lanceur v" + r.lanceurVersion + " : " + e);
                }
            }
            final Release lu = r;
            final String pourquoi = erreur;
            ui.post(() -> apresVerification(lu, pourquoi));
        });
    }

    private void apresVerification(Release r, String erreur) {
        long installe = versionDe(JEU);
        afficherVersions(installe, r);
        if (r == null || r.jeu == null) {
            String pourquoi = r == null
                    ? "GitHub : " + erreur
                    : "La version " + r.version + " pour Android n'est pas encore prête";
            if (installe > 0) {
                pret(pourquoi + ". On joue avec la version installée (v" + installe + ").");
            } else {
                occupe = false;
                montrer(pourquoi + ". Il faut Internet et une version publiée pour installer"
                        + " le jeu la première fois.");
                boutons("Réessayer", this::verifier, null, null);
            }
            return;
        }
        if (installe >= r.version) {
            pret("Le jeu est à jour (v" + installe + ").");
            return;
        }
        if (!getPackageManager().canRequestPackageInstalls()) {
            occupe = false;
            montrer((installe > 0 ? "La version " + r.version + " du jeu est sortie."
                    : "Le jeu n'est pas encore installé.")
                    + " Android doit d'abord autoriser Minelib à installer des applis"
                    + " (une seule fois).");
            if (installe > 0) {
                boutons("Autoriser", this::ouvrirAutorisation,
                        "Jouer à la v" + installe, this::lancerJeu);
            } else {
                boutons("Autoriser", this::ouvrirAutorisation, null, null);
            }
            return;
        }
        installerJeu(r, installe);
    }

    /** Le jeu est là : on le lance (ouverture par l'icône), ou on montre « Jouer ». */
    private void pret(String texte) {
        occupe = false;
        barre.setVisibility(View.GONE);
        montrer(texte);
        File lanceur = lanceurPret;
        boolean lanceurAvecAppui = lanceur != null && Build.VERSION.SDK_INT < 31;
        if (lanceurAvecAppui) {
            // Avant Android 12, Android demande toujours un appui : pas par-dessus le jeu.
            montrer(texte + " Une nouvelle version du lanceur est prête.");
            boutons("Mettre à jour le lanceur", () -> {
                lanceurPret = null;
                occupe = true;
                boutons(null, null, null, null);
                montrer("Mise à jour du lanceur…");
                installer(lanceur, getPackageName(), true);
            }, "Jouer", this::lancerJeu);
            return;
        }
        if (lancerApres) {
            lancerJeu();
            return;
        }
        boutons("Jouer", this::lancerJeu, null, null);
    }

    private void lancerJeu() {
        Intent jeu = new Intent(Intent.ACTION_MAIN)
                .setClassName(JEU, ACTIVITE_JEU)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        try {
            startActivity(jeu);
        } catch (ActivityNotFoundException | SecurityException e) {
            Log.w(TAG, "lancement : " + e);
            occupe = false;
            montrer("Le jeu ne s'ouvre pas (" + raison(e) + ").");
            boutons("Réessayer", this::verifier, null, null);
            return;
        }
        lancerApres = false;
        File lanceur = lanceurPret;
        if (lanceur != null && Build.VERSION.SDK_INT >= 31) {
            // Sans appui, pendant que le jeu tourne (il a son propre processus) : Android
            // arrête ce lanceur et le remplace.
            lanceurPret = null;
            installer(lanceur, getPackageName(), true);
        }
        finish();
    }

    private void ouvrirAutorisation() {
        try {
            startActivity(new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                    Uri.parse("package:" + getPackageName())));
        } catch (ActivityNotFoundException e) {
            startActivity(new Intent(Settings.ACTION_SECURITY_SETTINGS));
        }
    }

    private void echec(String texte) {
        occupe = false;
        barre.setVisibility(View.GONE);
        montrer(texte);
        long installe = versionDe(JEU);
        if (installe > 0) {
            boutons("Réessayer", this::verifier, "Jouer à la v" + installe, this::lancerJeu);
        } else {
            boutons("Réessayer", this::verifier, null, null);
        }
    }

    private void installerJeu(Release r, long installe) {
        occupe = true;
        boutons(null, null, null, null);
        montrer(installe > 0
                ? "Mise à jour du jeu : v" + installe + " → v" + r.version + "…"
                : "Installation du jeu (v" + r.version + ")…");
        progression(0, r.jeuTaille);
        fil.execute(() -> {
            File apk;
            try {
                apk = telechargerJeu(r);
            } catch (Exception e) {
                Log.w(TAG, "jeu v" + r.version + " : " + e);
                String pourquoi = raison(e);
                ui.post(() -> echec("Téléchargement du jeu : " + pourquoi + "."));
                return;
            }
            ui.post(() -> {
                barre.setIndeterminate(true);
                montrer("Installation de la v" + r.version + "…");
            });
            installer(apk, JEU, false);
        });
    }

    // -------------------------------------------------------------------------------------
    // Installation (PackageInstaller)
    // -------------------------------------------------------------------------------------

    /** Installe `apk` (`paquet`) ; la suite arrive dans {@link #finInstallation}. */
    private void installer(File apk, String paquet, boolean lanceur) {
        fil.execute(() -> {
            try {
                PackageInstaller pi = getPackageManager().getPackageInstaller();
                PackageInstaller.SessionParams p = new PackageInstaller.SessionParams(
                        PackageInstaller.SessionParams.MODE_FULL_INSTALL);
                p.setAppPackageName(paquet);
                p.setSize(apk.length());
                p.setInstallReason(PackageManager.INSTALL_REASON_USER);
                if (Build.VERSION.SDK_INT >= 31) {
                    p.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED);
                }
                if (Build.VERSION.SDK_INT >= 34 && !lanceur) {
                    // Les autres magasins devront demander au joueur pour mettre le jeu à jour.
                    p.setRequestUpdateOwnership(true);
                }
                int id = pi.createSession(p);
                try (PackageInstaller.Session s = pi.openSession(id)) {
                    try (InputStream in = new FileInputStream(apk);
                         OutputStream out = s.openWrite("base.apk", 0, apk.length())) {
                        byte[] tampon = new byte[64 * 1024];
                        int n;
                        while ((n = in.read(tampon)) > 0) {
                            out.write(tampon, 0, n);
                        }
                        s.fsync(out);
                    }
                    // Le récepteur n'est pas exporté : seules les réponses à ce lanceur y
                    // arrivent. FLAG_MUTABLE : Android y ajoute le résultat.
                    Intent fin = new Intent(this, Fin.class)
                            .setAction(ACTION_FIN)
                            .putExtra(EXTRA_LANCEUR, lanceur);
                    int drapeaux = PendingIntent.FLAG_UPDATE_CURRENT;
                    if (Build.VERSION.SDK_INT >= 31) {
                        drapeaux |= PendingIntent.FLAG_MUTABLE;
                    }
                    s.commit(PendingIntent.getBroadcast(this, id, fin, drapeaux).getIntentSender());
                }
            } catch (Exception e) {
                Log.w(TAG, "installation de " + paquet + " : " + e);
                String pourquoi = raison(e);
                if (!lanceur) {
                    ui.post(() -> echec("Installation : " + pourquoi + "."));
                }
            } finally {
                if (!apk.delete()) {
                    Log.w(TAG, "pas effacé : " + apk);
                }
            }
        });
    }

    /** Résultat d'une installation (sur le fil de l'écran). */
    void finInstallation(Intent i) {
        int statut = i.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
        boolean lanceur = i.getBooleanExtra(EXTRA_LANCEUR, false);
        String message = i.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE);
        Log.i(TAG, (lanceur ? "lanceur" : "jeu") + " : statut " + statut + " " + message);
        if (statut == PackageInstaller.STATUS_PENDING_USER_ACTION) {
            Intent confirmer = confirmation(i);
            if (confirmer == null) {
                echec("Android n'a pas montré sa demande d'installation.");
                return;
            }
            try {
                startActivity(confirmer);
            } catch (ActivityNotFoundException e) {
                echec("Android n'a pas montré sa demande d'installation.");
            }
            return;
        }
        if (lanceur) {
            // Réussie, Android a déjà arrêté ce lanceur : on n'arrive ici qu'en cas d'échec.
            if (statut != PackageInstaller.STATUS_SUCCESS) {
                pret("La mise à jour du lanceur n'a pas pu s'installer.");
            }
            return;
        }
        switch (statut) {
            case PackageInstaller.STATUS_SUCCESS:
                lancerApres = true;
                pret("Jeu installé (v" + versionDe(JEU) + ").");
                break;
            case PackageInstaller.STATUS_FAILURE_ABORTED:
                echec("Installation annulée.");
                break;
            case PackageInstaller.STATUS_FAILURE_CONFLICT:
                echec("Un autre Minelib, signé par une autre clé, est déjà installé :"
                        + " désinstalle-le, puis réessaie.");
                break;
            case PackageInstaller.STATUS_FAILURE_STORAGE:
                echec("Pas assez de place sur le téléphone pour installer le jeu.");
                break;
            case PackageInstaller.STATUS_FAILURE_INCOMPATIBLE:
                echec("Le jeu ne va pas sur ce téléphone (il faut Android 8 ou plus et un"
                        + " processeur ARM 64 bits).");
                break;
            case PackageInstaller.STATUS_FAILURE_BLOCKED:
                echec("Android a bloqué l'installation" + (message != null ? " (" + message + ")" : "")
                        + ".");
                break;
            default:
                echec("Installation refusée" + (message != null ? " : " + message : "") + ".");
        }
    }

    @SuppressWarnings("deprecation")
    private static Intent confirmation(Intent i) {
        if (Build.VERSION.SDK_INT >= 33) {
            return i.getParcelableExtra(Intent.EXTRA_INTENT, Intent.class);
        }
        return i.getParcelableExtra(Intent.EXTRA_INTENT);
    }

    /**
     * Fin d'une installation, transmise à l'écran ouvert. Pas exporté (manifeste) : aucune autre
     * appli ne peut l'appeler.
     */
    public static final class Fin extends BroadcastReceiver {
        @Override
        public void onReceive(Context c, Intent i) {
            Lanceur l = ouvert.get();
            if (l != null && !l.isDestroyed() && !l.isFinishing()) {
                l.finInstallation(i);
            } else {
                // Jeu lancé, lanceur fermé : rien à montrer (une mise à jour du lanceur qui
                // demande un appui sera reprise à sa prochaine ouverture).
                Log.i(TAG, "fin d'installation, écran fermé : statut "
                        + i.getIntExtra(PackageInstaller.EXTRA_STATUS, -99));
            }
        }
    }

    // -------------------------------------------------------------------------------------
    // GitHub
    // -------------------------------------------------------------------------------------

    private Release lireDerniere() throws Exception {
        HttpURLConnection c = ouvrir(API);
        c.setRequestProperty("Accept", "application/vnd.github+json");
        String corps;
        try {
            int code = c.getResponseCode();
            if (code == 404) {
                throw new Verification("aucune version publiée");
            }
            if (code == 403 || code == 429) {
                throw new Verification("trop de demandes, réessaie dans un moment");
            }
            if (code != 200) {
                throw new Verification("réponse " + code);
            }
            corps = lire(c.getInputStream(), 4 << 20);
        } finally {
            c.disconnect();
        }
        JSONObject o = new JSONObject(corps);
        Release r = new Release();
        r.version = numeroDe(o.getString("tag_name"));
        String jeu = "minelib_v" + r.version + "_android.apk";
        JSONArray pieces = o.getJSONArray("assets");
        for (int k = 0; k < pieces.length(); k++) {
            JSONObject a = pieces.getJSONObject(k);
            String nom = a.optString("name", "").toLowerCase(Locale.ROOT);
            String url = a.optString("browser_download_url", "");
            long taille = a.optLong("size", 0);
            if (!url.startsWith("https://")) {
                continue;
            }
            if (nom.equals(jeu)) {
                r.jeu = url;
                r.jeuTaille = taille;
            } else if (nom.equals(jeu + ".gz")) {
                r.jeuGz = url;
                r.jeuGzTaille = taille;
            } else if (nom.equals(jeu + ".sha256")) {
                r.jeuEmpreinte = url;
            } else if (nom.equals(LANCEUR_APK)) {
                r.lanceur = url;
                r.lanceurTaille = taille;
            } else if (nom.equals(LANCEUR_APK + ".sha256")) {
                r.lanceurEmpreinte = url;
            } else if (nom.equals(LANCEUR_NUMERO)) {
                r.lanceurNumero = url;
            }
        }
        if (r.jeuEmpreinte == null) {
            r.jeu = null; // jamais d'APK sans son empreinte
        }
        if (r.lanceur != null && r.lanceurEmpreinte != null && r.lanceurNumero != null) {
            try {
                r.lanceurVersion = Long.parseLong(texteDe(r.lanceurNumero).trim());
            } catch (Exception e) {
                Log.w(TAG, "numéro du lanceur : " + e);
            }
        }
        return r;
    }

    /** `v472` → 472. */
    static int numeroDe(String tag) throws Verification {
        String t = tag.trim();
        while (t.startsWith("v") || t.startsWith("V")) {
            t = t.substring(1);
        }
        int fin = 0;
        while (fin < t.length() && Character.isDigit(t.charAt(fin))) {
            fin++;
        }
        if (fin == 0) {
            throw new Verification("numéro de version illisible");
        }
        return Integer.parseInt(t.substring(0, fin));
    }

    /**
     * L'APK du jeu : sa version compressée si elle est publiée (comme le `.zst` de Windows,
     * décompressée en la recevant), sinon, ou si elle échoue, l'APK lui-même.
     */
    private File telechargerJeu(Release r) throws Exception {
        if (r.jeuGz != null) {
            try {
                return telechargerVerifie(r.jeu, r.jeuGz, r.jeuGzTaille, r.jeuEmpreinte,
                        r.jeuTaille, "jeu.apk", JEU, r.version, true);
            } catch (Verification | java.util.zip.ZipException e) {
                Log.w(TAG, "version compressée : " + e + " ; on prend l'APK");
            }
        }
        return telechargerVerifie(r.jeu, null, 0, r.jeuEmpreinte, r.jeuTaille, "jeu.apk", JEU,
                r.version, true);
    }

    /** Ce qui est passé par un flux (les octets reçus, avant décompression). */
    static final class Compteur extends java.io.FilterInputStream {
        long n;

        Compteur(InputStream in) {
            super(in);
        }

        @Override
        public int read() throws IOException {
            int b = super.read();
            if (b >= 0) {
                n++;
            }
            return b;
        }

        @Override
        public int read(byte[] b, int off, int len) throws IOException {
            int k = super.read(b, off, len);
            if (k > 0) {
                n += k;
            }
            return k;
        }
    }

    /**
     * Télécharge `url` (ou sa version gzip `gz`, décompressée en la recevant) dans le cache,
     * vérifie l'empreinte de l'APK (publiée à `empreinteUrl`), puis que c'est bien `paquet` en
     * version `version`, signé par la clé de ce lanceur.
     */
    private File telechargerVerifie(String url, String gz, long tailleGz, String empreinteUrl,
            long taille, String nom, String paquet, long version, boolean visible)
            throws Exception {
        byte[] attendu = empreinteDe(texteDe(empreinteUrl));
        File dossier = new File(getCacheDir(), "telechargement");
        if (!dossier.isDirectory() && !dossier.mkdirs()) {
            throw new IOException("dossier de téléchargement");
        }
        File f = new File(dossier, nom);
        MessageDigest sha = MessageDigest.getInstance("SHA-256");
        boolean compresse = gz != null;
        HttpURLConnection c = ouvrir(compresse ? gz : url);
        try {
            if (c.getResponseCode() != 200) {
                throw new Verification("réponse " + c.getResponseCode() + " de GitHub");
            }
            long annonce = c.getContentLengthLong();
            long recuTotal = compresse ? tailleGz : taille;
            final long total = recuTotal > 0 ? recuTotal : annonce;
            // Jamais plus que ce qui est annoncé : ni reçu, ni (une fois décompressé) écrit.
            long limiteRecue = total > 0 ? total : TAILLE_MAX;
            long limite = taille > 0 ? taille : TAILLE_MAX;
            Compteur recu = new Compteur(c.getInputStream());
            try (InputStream brut = recu;
                 InputStream in = compresse
                         ? new java.util.zip.GZIPInputStream(brut, 64 * 1024) : brut;
                 OutputStream out = new FileOutputStream(f)) {
                byte[] tampon = new byte[64 * 1024];
                long fait = 0;
                long dernier = 0;
                int n;
                while ((n = in.read(tampon)) > 0) {
                    fait += n;
                    if (fait > limite || recu.n > limiteRecue) {
                        throw new Verification("le fichier reçu est plus gros qu'annoncé");
                    }
                    out.write(tampon, 0, n);
                    sha.update(tampon, 0, n);
                    long maintenant = SystemClock.uptimeMillis();
                    if (visible && maintenant - dernier > 150) {
                        dernier = maintenant;
                        final long ici = recu.n;
                        ui.post(() -> progression(ici, total));
                    }
                }
            }
        } catch (Exception e) {
            f.delete();
            throw e;
        } finally {
            c.disconnect();
        }
        if (!MessageDigest.isEqual(sha.digest(), attendu)) {
            f.delete();
            throw new Verification(
                    "le fichier reçu ne correspond pas à son empreinte publiée, rien n'est installé");
        }
        try {
            verifierApk(f, paquet, version);
        } catch (Verification e) {
            f.delete();
            throw e;
        }
        return f;
    }

    /** L'APK téléchargé est `paquet` en version `version`, signé par la clé de ce lanceur. */
    private void verifierApk(File f, String paquet, long version) throws Verification {
        PackageManager pm = getPackageManager();
        int drapeaux = Build.VERSION.SDK_INT >= 28
                ? PackageManager.GET_SIGNING_CERTIFICATES
                : signaturesAvant28();
        PackageInfo apk = pm.getPackageArchiveInfo(f.getPath(), drapeaux);
        if (apk == null) {
            throw new Verification("le fichier reçu n'est pas une appli Android lisible");
        }
        if (!paquet.equals(apk.packageName)) {
            throw new Verification("le fichier reçu n'est pas Minelib (" + apk.packageName + ")");
        }
        if (versionDe(apk) != version) {
            throw new Verification("le fichier reçu n'est pas la version annoncée (v"
                    + versionDe(apk) + " au lieu de v" + version + ")");
        }
        Set<String> siens = signataires(apk);
        Set<String> miens;
        try {
            miens = signataires(pm.getPackageInfo(getPackageName(), drapeaux));
        } catch (PackageManager.NameNotFoundException e) {
            miens = null;
        }
        if (siens == null || miens == null) {
            // Ne devrait pas arriver : reste l'empreinte publiée, comme sur Windows, et Android
            // qui refuse une mise à jour signée par une autre clé.
            Log.w(TAG, "signatures illisibles sur cet Android : seule l'empreinte est vérifiée");
            return;
        }
        if (!siens.equals(miens)) {
            throw new Verification("le fichier reçu n'est pas signé par la clé de Minelib,"
                    + " rien n'est installé");
        }
    }

    @SuppressWarnings("deprecation")
    private static int signaturesAvant28() {
        return PackageManager.GET_SIGNATURES;
    }

    /** Empreintes SHA-256 des certificats qui ont signé l'APK. */
    @SuppressWarnings("deprecation")
    private static Set<String> signataires(PackageInfo pi) {
        Signature[] s;
        if (Build.VERSION.SDK_INT >= 28) {
            if (pi.signingInfo == null) {
                return null;
            }
            s = pi.signingInfo.getApkContentsSigners();
        } else {
            s = pi.signatures;
        }
        if (s == null || s.length == 0) {
            return null;
        }
        Set<String> out = new HashSet<>();
        try {
            MessageDigest sha = MessageDigest.getInstance("SHA-256");
            for (Signature x : s) {
                out.add(hex(sha.digest(x.toByteArray())));
            }
        } catch (Exception e) {
            return null;
        }
        return out;
    }

    private static String hex(byte[] b) {
        StringBuilder s = new StringBuilder(b.length * 2);
        for (byte x : b) {
            s.append(String.format(Locale.ROOT, "%02x", x & 0xff));
        }
        return s.toString();
    }

    /** Les 64 premiers signes hexadécimaux d'un fichier `.sha256`. */
    static byte[] empreinteDe(String texte) throws Verification {
        String hex = texte.trim().split("\\s+")[0];
        if (hex.length() != 64) {
            throw new Verification("empreinte publiée illisible");
        }
        byte[] out = new byte[32];
        for (int k = 0; k < 32; k++) {
            int hi = Character.digit(hex.charAt(2 * k), 16);
            int lo = Character.digit(hex.charAt(2 * k + 1), 16);
            if (hi < 0 || lo < 0) {
                throw new Verification("empreinte publiée illisible");
            }
            out[k] = (byte) (hi * 16 + lo);
        }
        return out;
    }

    private static HttpURLConnection ouvrir(String url) throws IOException {
        if (!url.startsWith("https://")) {
            throw new IOException("adresse sans HTTPS refusée");
        }
        HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
        c.setConnectTimeout(ATTENTE_MS);
        c.setReadTimeout(ATTENTE_MS * 2);
        // Les redirections de GitHub (vers ses serveurs de fichiers) restent en HTTPS : un
        // passage en HTTP n'est jamais suivi.
        c.setInstanceFollowRedirects(true);
        c.setRequestProperty("User-Agent", "minelib-lanceur-android");
        return c;
    }

    private static String texteDe(String url) throws Exception {
        HttpURLConnection c = ouvrir(url);
        try {
            if (c.getResponseCode() != 200) {
                throw new Verification("réponse " + c.getResponseCode() + " de GitHub");
            }
            return lire(c.getInputStream(), 64 * 1024);
        } finally {
            c.disconnect();
        }
    }

    private static String lire(InputStream in, int max) throws IOException {
        try (InputStream i = in) {
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] tampon = new byte[16 * 1024];
            int n;
            while ((n = i.read(tampon)) > 0) {
                out.write(tampon, 0, n);
                if (out.size() > max) {
                    throw new IOException("réponse trop longue");
                }
            }
            return new String(out.toByteArray(), StandardCharsets.UTF_8);
        }
    }

    // -------------------------------------------------------------------------------------
    // Divers
    // -------------------------------------------------------------------------------------

    private long versionDe(String paquet) {
        try {
            return versionDe(getPackageManager().getPackageInfo(paquet, 0));
        } catch (PackageManager.NameNotFoundException e) {
            return -1;
        }
    }

    @SuppressWarnings("deprecation")
    private static long versionDe(PackageInfo pi) {
        return Build.VERSION.SDK_INT >= 28 ? pi.getLongVersionCode() : pi.versionCode;
    }

    private long maVersion() {
        return versionDe(getPackageName());
    }

    /** Ce qu'un téléchargement interrompu a pu laisser (avant toute vérification). */
    private void viderTelechargements() {
        File[] restes = new File(getCacheDir(), "telechargement").listFiles();
        if (restes == null) {
            return;
        }
        for (File f : restes) {
            if (!f.delete()) {
                Log.w(TAG, "pas effacé : " + f);
            }
        }
    }

    private static String raison(Exception e) {
        if (e instanceof Verification) {
            return e.getMessage();
        }
        if (e instanceof UnknownHostException) {
            return "pas de réseau";
        }
        if (e instanceof SocketTimeoutException) {
            return "pas de réponse à temps";
        }
        if (e instanceof javax.net.ssl.SSLException) {
            return "connexion sécurisée impossible";
        }
        String m = e.getMessage();
        return m != null ? m : e.getClass().getSimpleName();
    }
}
