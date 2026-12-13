//! (v523) Le magasin du dépôt dans une base MySQL (ou MariaDB), au lieu de fichiers : quand
//! `MINELIB_DEPOT_BASE` est réglée (`mysql://utilisateur:mot de passe@machine:3306/base`).
//! Le serveur inus.fr ne garde aucune donnée dans des fichiers JSON (son README, §0) : son dépôt
//! passe par sa base MySQL, comme ses sites. Partout ailleurs, sans ce réglage, les fichiers
//! restent (`deploiement/depot-linux`).
//!
//! **Une table**, `objets` : un objet par ligne (son empreinte, sa date de fin, l'événement
//! signé tel qu'il est arrivé). Le dépôt en garde l'index en mémoire, comme avec les fichiers
//! (`depot_serveur::Magasin`) : la base n'est que l'endroit où dorment les objets. Les mêmes
//! règles décident de ce qui est gardé, quel que soit l'endroit.
//!
//! **Requêtes** : toutes à paramètres (`?` et `bind`) ; seule la liste de `?` d'une lecture de
//! plusieurs objets est construite (jamais une valeur). Rien de la base (adresse, mot de passe)
//! n'est écrit dans le journal.
//!
//! Le reste du dépôt n'attend jamais ailleurs que sur ses propres fils : chaque requête part sur
//! le petit moteur de la base (`Base::rt`) et le fil qui la demande attend sa réponse (10 s au
//! plus).

use std::future::Future;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use sqlx::mysql::{MySqlConnectOptions, MySqlPool, MySqlPoolOptions};
use sqlx::{AssertSqlSafe, Row};

/// La variable d'environnement qui donne la base.
pub const VARIABLE: &str = "MINELIB_DEPOT_BASE";
/// Au démarrage, la base peut répondre un peu après le dépôt (le serveur redémarre) : elle est
/// attendue jusqu'à ce temps.
const ATTENTE_DEPART: Duration = Duration::from_secs(120);
/// Une requête qui ne répond pas dans ce temps échoue (le dépôt répond « error: storage »).
const DELAI: Duration = Duration::from_secs(10);
/// Au plus tant d'objets par requête de lecture ou d'effacement.
const LOT: usize = 64;

const TABLE: &str = "CREATE TABLE IF NOT EXISTS objets (\
     id CHAR(64) CHARACTER SET ascii COLLATE ascii_bin NOT NULL, \
     fin BIGINT UNSIGNED NOT NULL, \
     evenement MEDIUMBLOB NOT NULL, \
     PRIMARY KEY (id)\
     ) ENGINE=InnoDB";

/// La base du dépôt.
pub struct Base {
    rt: tokio::runtime::Runtime,
    pool: MySqlPool,
}

/// Une erreur de la base, sans rien qui la nomme (ni adresse, ni utilisateur) : sa sorte.
fn sorte(e: &sqlx::Error) -> String {
    match e {
        sqlx::Error::Database(d) => format!("refus de la base{}", d.code().map(|c| format!(" ({c})")).unwrap_or_default()),
        sqlx::Error::Io(e) => format!("réseau : {}", e.kind()),
        sqlx::Error::PoolTimedOut => "pas de réponse".into(),
        sqlx::Error::PoolClosed => "base fermée".into(),
        sqlx::Error::Tls(_) => "chiffrement".into(),
        sqlx::Error::Protocol(_) => "protocole".into(),
        sqlx::Error::Configuration(_) => "réglage".into(),
        _ => "erreur".into(),
    }
}

impl Base {
    /// Ouvre la base de `adresse` (attendue jusqu'à `ATTENTE_DEPART`) et y crée la table si elle
    /// n'y est pas.
    pub fn ouvrir(adresse: &str) -> Result<Base, String> {
        let options: MySqlConnectOptions =
            adresse.trim().parse().map_err(|_| format!("{VARIABLE} : adresse de la base illisible"))?;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("depot-base")
            .enable_all()
            .build()
            .map_err(|e| format!("moteur de la base : {e}"))?;
        let debut = Instant::now();
        let pool = loop {
            let o = options.clone();
            let essai = rt.block_on(async move {
                MySqlPoolOptions::new()
                    .max_connections(8)
                    .acquire_timeout(DELAI)
                    .connect_with(o)
                    .await
            });
            match essai {
                Ok(p) => break p,
                // Un refus de la base (utilisateur, mot de passe, base inconnue) ne passera pas en
                // attendant.
                Err(e @ sqlx::Error::Database(_)) => return Err(format!("la base refuse le dépôt ({})", sorte(&e))),
                Err(e) if debut.elapsed() < ATTENTE_DEPART => {
                    log::warn!("dépôt : la base ne répond pas encore ({}) : nouvel essai dans 5 s", sorte(&e));
                    std::thread::sleep(Duration::from_secs(5));
                }
                Err(e) => return Err(format!("la base ne répond pas ({})", sorte(&e))),
            }
        };
        let b = Base { rt, pool };
        let p = b.pool.clone();
        b.faire(async move { sqlx::query(TABLE).execute(&p).await.map(|_| ()) })?;
        Ok(b)
    }

    /// Fait `f` sur le moteur de la base ; attend sa fin (`DELAI` au plus), d'où qu'on l'appelle.
    fn faire<T: Send + 'static>(
        &self,
        f: impl Future<Output = Result<T, sqlx::Error>> + Send + 'static,
    ) -> Result<T, String> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.rt.spawn(async move {
            let r = match tokio::time::timeout(DELAI, f).await {
                Ok(r) => r.map_err(|e| sorte(&e)),
                Err(_) => Err("pas de réponse".to_string()),
            };
            let _ = tx.send(r);
        });
        rx.recv().unwrap_or_else(|_| Err("moteur de la base arrêté".into()))
    }

    /// Garde un objet (rien ne change s'il y est déjà : son empreinte est celle de son contenu).
    pub fn ecrire(&self, id: &str, fin: u64, json: &str) -> Result<(), String> {
        let (p, id, json) = (self.pool.clone(), id.to_string(), json.as_bytes().to_vec());
        self.faire(async move {
            sqlx::query("INSERT INTO objets (id, fin, evenement) VALUES (?, ?, ?) ON DUPLICATE KEY UPDATE fin = fin")
                .bind(id)
                .bind(fin)
                .bind(json)
                .execute(&p)
                .await
                .map(|_| ())
        })
    }

    /// Efface ces objets.
    pub fn oublier(&self, ids: &[String]) -> Result<(), String> {
        for lot in ids.chunks(LOT) {
            let sql = format!("DELETE FROM objets WHERE id IN ({})", vec!["?"; lot.len()].join(", "));
            let (p, lot) = (self.pool.clone(), lot.to_vec());
            self.faire(async move {
                let mut q = sqlx::query(AssertSqlSafe(sql));
                for id in lot {
                    q = q.bind(id);
                }
                q.execute(&p).await.map(|_| ())
            })?;
        }
        Ok(())
    }

    /// Les objets de ces empreintes qui sont dans la base : (empreinte, événement).
    pub fn lire(&self, ids: &[String]) -> Result<Vec<(String, Vec<u8>)>, String> {
        let mut tout = Vec::new();
        for lot in ids.chunks(LOT) {
            let sql = format!("SELECT id, evenement FROM objets WHERE id IN ({})", vec!["?"; lot.len()].join(", "));
            let (p, lot) = (self.pool.clone(), lot.to_vec());
            let lignes = self.faire(async move {
                let mut q = sqlx::query(AssertSqlSafe(sql));
                for id in lot {
                    q = q.bind(id);
                }
                let lignes = q.fetch_all(&p).await?;
                lignes
                    .iter()
                    .map(|l| Ok((l.try_get::<String, _>("id")?, l.try_get::<Vec<u8>, _>("evenement")?)))
                    .collect::<Result<Vec<_>, sqlx::Error>>()
            })?;
            tout.extend(lignes);
        }
        Ok(tout)
    }

    /// Une page de la table, dans l'ordre des empreintes : au plus `n` objets après `apres`.
    pub fn page(&self, apres: &str, n: u32) -> Result<Vec<(String, Vec<u8>)>, String> {
        let (p, apres) = (self.pool.clone(), apres.to_string());
        self.faire(async move {
            let lignes = sqlx::query("SELECT id, evenement FROM objets WHERE id > ? ORDER BY id LIMIT ?")
                .bind(apres)
                .bind(n)
                .fetch_all(&p)
                .await?;
            lignes
                .iter()
                .map(|l| Ok((l.try_get::<String, _>("id")?, l.try_get::<Vec<u8>, _>("evenement")?)))
                .collect::<Result<Vec<_>, sqlx::Error>>()
        })
    }

    /// (Essais) Vide la table.
    #[cfg(test)]
    pub fn vider(&self) -> Result<(), String> {
        let p = self.pool.clone();
        self.faire(async move { sqlx::query("DELETE FROM objets").execute(&p).await.map(|_| ()) })
    }

    /// (Essais) Combien d'objets dans la table.
    #[cfg(test)]
    pub fn nombre(&self) -> Result<i64, String> {
        let p = self.pool.clone();
        self.faire(async move { sqlx::query("SELECT COUNT(*) AS n FROM objets").fetch_one(&p).await?.try_get::<i64, _>("n") })
    }
}
