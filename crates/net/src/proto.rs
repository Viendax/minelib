//! Messages échangés entre le jeu et le relais (sérialisés en postcard, chiffrés par
//! `transport`).

use serde::{Deserialize, Serialize};

/// Version du protocole : le relais refuse un jeu trop ancien.
/// (v222) 55 : la lampe torche en main part avec la position (poses, `BuildMsg::Player`).
/// (v224) 56 : les lumières de l'éditeur dans les mondes de construction en ligne
/// (`BuildMsg::LightPut`, `Light`, `LightDenied`).
/// (v227) 57 : la foule d'essai des OP en construction en ligne (`BuildMsg::Crowd`,
/// `CrowdHit`, `CrowdDenied`).
/// (v229) 58 : la météo imposée par un OP pour tout le serveur (`SERVER_WEATHER`,
/// `Response::SetWeather`, `ProvinceSettings::weather`) et la foudre de `/thor` et de la
/// Foudre de Zeus montrée aux joueurs proches (`BuildMsg::ThorAsk`, `Thor`, `ThorDenied`).
/// (v231) 59 : où sont ses amis (`Response::Friends::places`), demandes d'ami
/// (`Response::Friends::requests`, `Request::FriendDecline`, `Response::FriendAdded`),
/// invitations dans un monde de construction (`Request::Invite`, `Response::Invited`), statut
/// invisible (`Request::Presence`).
/// (v240) 60 : clés d'accès (`Request::PasskeyChallenge`, `PasskeyLogin`, `PasskeyAdd`,
/// `PasskeyList`, `PasskeyRemove`).
/// (v241) 61 : la Foudre de Zeus dans le dos de qui l'a sur lui sans la tenir (bit
/// `poses::Held::BACK` de l'objet tenu, avec la position ; un jeu d'avant rejetait tout le
/// paquet des positions qui le contient).
/// (v242) 62 : invitations gardées par le relais sans limite de temps, jusqu'à la réponse
/// (`Response::Friends::invites`), Accepter / Refuser / Ignorer (`Request::InviteReply`), et
/// le refus dit à qui avait invité (`Response::InviteDeclined`).
/// (v243) 63 : partie FPS avec des bots sur un serveur de construction, menée par un OP
/// (`SERVER_MATCH`, `Response::BuildMatch`, `Response::MatchPeer`) ; dans un monde de
/// construction, `ToHost`, `ToPeer` et `Broadcast` vont entre l'hôte de cette partie et ses
/// joueurs.
/// (v244) 64 : la Foudre de Zeus légendaire en ligne, tenue par le relais du monde
/// (`Request::Zeus`, `Response::Zeus`, `BuildMsg::ZeusAsk`, `Zeus`).
/// (v247) 65 : la Foudre de Zeus rendue au menu créatif (`ZEUS_RETURN`) ; accroupi plus vite (la posture ne traîne plus à la fin) et plus bas (la tête,
/// donc sa boîte des coups en partie FPS, reste dans la boîte de 1,5 bloc) : la simulation et
/// les coups doivent être les mêmes chez l'hôte et ses invités.
/// (v249) 66 : les tirs d'une partie FPS disent la direction de chaque balle
/// (`game::ToPeer::Shot::dirs`) : chacun voit les impacts des autres sur les blocs.
/// (v256) 67 : en partie FPS, les balles touchent les sept pavés du modèle du joueur, tournés
/// avec lui (plus une boîte droite) : l'hôte et le vérificateur doivent compter les mêmes
/// touches.
/// (v260) 68 : la copie de la partie FPS confiée au garant porte le regard de la dernière
/// entrée de chaque joueur (`Backup::looks`) : ses boîtes des coups, tournées avec lui, sont
/// les mêmes chez l'hôte et chez le vérificateur ; accroupi, le dos du modèle se plie à la
/// taille (boîtes des coups comprises).
/// (v264) 69 : la tête du personnage rapetisse (4 colonnes du skin du corps) et son corps
/// grandit d'autant : ses boîtes des coups en partie FPS, les pavés du modèle, doivent être
/// les mêmes chez l'hôte, ses invités et le vérificateur.
/// (v270) 70 : voie rapide des parties FPS (`crate::fast`) : passeurs (`PasseurOffer`,
/// `PasseurTask`), routes des joueurs (`FastWant`, `FastGuest`, `FastHost`), entrées
/// envoyées aussi par la voie rapide (`game::ToHost::InputsFast`) et sondes
/// (`game::ToPeer::FastPing`).
/// (v274) 71 : voie rapide : l'hôte signale un passeur muet ou lent (`FastBad`), les états
/// complets partent aussi par les passeurs.
/// (v283) 72 : les tapis ont une hitbox (un seizième de bloc) et s'empilent (nouveaux blocs, en
/// fin de registre), on s'enfonce d'une couche dans la neige fine : la simulation des joueurs
/// d'une partie FPS (et les blocs d'un serveur) doivent être les mêmes chez tous.
/// (v285) 73 : positions rapprochées (`Request::NearbyClose`).
/// (v290) 74 : le personnage a des genoux : accroupi, ses jambes ne se tassent plus, elles se
/// plient (cuisse en avant, bas de jambe en arrière) ; ses boîtes des coups en partie FPS, les
/// pavés du modèle (onze : chaque jambe et chaque bras en deux), doivent être les mêmes chez
/// l'hôte, ses invités et le vérificateur.
/// (v301) 75 : tunnels iroh par les passeurs (`Request::TunnelWant`, `Response::TunnelWay`).
/// (v304-v312, toujours 75 : pas encore publié) chaînes de deux passeurs (`PasseurLink`),
/// journal réseau (`NetLog`, `NetLogWanted`), signalement d'une carte (`MapReport`), mondes
/// endormis (`ServerEntry` : record, dernière activité, gardien) et `DeleteWorld` ; (v312)
/// L'Évidé partagé en construction en ligne (`BuildMsg::Evide`, `EvideBite`, `EvideEat`,
/// surveillés par le relais : `evide::Watch`).
/// (v315, toujours 75) `LeaderboardFrom` : la suite du classement.
/// (v318, toujours 75) En construction en ligne, les places (joueurs, retours, apparitions,
/// objets au sol, foudre, foule d'essai, Évidés) sont en double précision et sur la carte
/// bouclée (`wrap_chunk`) : loin du centre du monde comme de part et d'autre de sa limite,
/// chacun voit les autres et le monde à leur place exacte.
/// (v322, toujours 75) Le mode FPS loin du centre du monde : une partie FPS compte depuis
/// l'origine de sa carte (`fpsmap::match_origin`, chez l'hôte, ses invités, le garant, le
/// vérificateur), la partie FPS d'un serveur de construction depuis celle du jeu de son hôte
/// (`Response::BuildMatch::origin`).
/// (v323, toujours 75) Les couleurs des couches d'une pile de tapis posée en construction en
/// ligne (`game::BuildMsg::CarpetPut`, `Carpet`, en fin d'énumération).
/// (v401, toujours 75) Les réglages d'une machine de soirée (la lumière d'une lyre :
/// `game::BuildMsg::MachinePut`, `Machine`, en fin d'énumération : un jeu ou un relais d'avant
/// ne les lit pas et les laisse).
/// (v325, toujours 75) `Host::wake`, `Hosted::world`, `Joined::world`, `ServerEntry::world`
/// et `ServerEntry::creator`.
/// (v326, toujours 75) `Host::replace`, `Host::code` et `Response::WorldLimit`.
/// (v328, toujours 75) La graine du monde verrouillée (`SERVER_SEED`, `Response::SeedLock`,
/// `ProvinceSettings::seed_open`).
/// (v495, toujours 75) Le PvP en construction (`SERVER_PVP`, `game::BuildMsg::PvpHit` et
/// `Pvp`, en fin d'énumération : un jeu ou un relais d'avant ne les lit pas et les laisse).
/// (v329, toujours 75) `TunnelWant::turn`, `TunnelWay::turn` et `Request::TurnAt`.
/// (v330, toujours 75) La graine d'un monde de construction n'est plus dans sa carte, et ses
/// joueurs qui ne sont pas OP ne la reçoivent plus : `Request::Host::seed` et `terrain`,
/// `Response::Hosted::terrain`, `Response::Joined::terrain`, `Response::SeedLock::seed`.
/// (v331, toujours 75) `FastGuest::turn` et `FastWay::turn` (`FastTurn`).
/// (v333, toujours 75) `Request::LinkTurn` et `Response::NearWay`.
/// (v340, toujours 75) `Request::MapCertify`, `MapEntry::certified`.
/// (v345, toujours 75) `Request::AccountMove`, `Request::AccountTotp` et `Response::Moved`
/// (envoyés seulement à un relais officiel : un relais d'avant ferme la connexion, le jeu
/// recopie alors le compte comme avant, sans sa double authentification).
/// (v349, toujours 75) `Response::WorldsForgotten` (poussé seulement aux jeux de la v349 ou
/// après).
/// (v350, toujours 75) `Response::RelayLevel` (poussé aux jeux de la v350 ou après) et
/// `Request::WakeKept` (envoyé seulement à un relais qui a dit son niveau).
/// (Cartes compactes, toujours 75) `Request::MapGetPacked`, et `Request::MapPut` qui porte
/// une carte en écriture compacte (`compact::pack_map`) : seulement vers un relais de niveau
/// `MAP_PACKED_LEVEL`.
/// (Dépôt, toujours 75) `Request::DepotPut`, `Request::DepotGet`, `Request::DepotForget` et
/// `Response::Depot` : seulement avec un relais de niveau `DEPOT_LEVEL`.
/// (Propriétaire, secours, toujours 75) `Request::Owner`, `Request::RecoverySet`,
/// `Request::RecoveryClear`, `Request::AccountRecover`, `Response::Recovery` et
/// `Response::Recovered` : seulement avec un relais de niveau `DEPOT_LEVEL`.
pub const PROTOCOL: u32 = 75;

/// (v350) Ce que sait faire un relais, dit aux jeux (`Response::RelayLevel`) : 350, il garde
/// les mondes endormis et les rouvre sans le PC de personne (`Request::WakeKept`) ; (v352)
/// 352, il dit où prendre une carte (`Request::MapWhere`) ; 368, il prend et donne les cartes
/// en écriture compacte (`MAP_PACKED_LEVEL`) ; 371, il tient un dépôt (`DEPOT_LEVEL`), lit les
/// actes du propriétaire et les clés de secours ; (v432) 432, il garde ses mondes publics
/// chez les gardiens du dépôt (`WORLDS_STORED_LEVEL`) ; (v434) 434, il montre les mondes à
/// liste d'invités des autres relais à qui y est invité (`GUEST_LISTS_LEVEL`) ; (v442) 442, il
/// dit à chacun l'état de ses mondes et montre les mondes publics des relais éteints lus au
/// dépôt (`WORLD_LISTS_LEVEL`) ; (v446) 446, il tient la file commune des parties FPS
/// (`COMMON_QUEUE_LEVEL`) ; (v449) 449, il ouvre une liaison directe entre son propriétaire
/// et un ami quand les deux l'ont acceptée (`DIRECT_FRIENDS_LEVEL`) ; (v486) 486, il règle
/// lui-même combien de paquets de positions il envoie à chacun de ses joueurs joints par les
/// serveurs relais d'iroh (`POSES_PLANNED_LEVEL`) ; (v497) 497, il fait voir les joueurs de
/// la partie FPS d'un monde, au rythme de la partie, à tous ceux qui la regardent
/// (`MATCH_WATCH_LEVEL`) ; (v505) 505, il met ensemble ceux qui visent pareil en FPS
/// (`FAMILLE_LEVEL`) ; (v522) 522, il demande la double authentification d'un compte même sur
/// une copie qui ne l'a pas, et la prend quand on la lui apporte (`DOUBLE_LEVEL`). Un relais qui
/// ne dit rien est d'avant. (Un seuil, pas un numéro de version : les versions 371 à 377 sont
/// parues sans ce niveau, et leurs relais disent 352.)
pub const RELAY_LEVEL: u32 = 522;
/// (v522) Relais qui lit l'avis de double authentification des comptes au dépôt
/// (`depot::DOUBLE`) : il ne donne pas le coffre d'un compte qui en a une sans elle, et la prend
/// quand on la lui apporte (`Request::TotpBring`).
pub const DOUBLE_LEVEL: u32 = 522;
/// Relais qui tient un dépôt (`minelib_net::depot`) : il garde les objets scellés des comptes
/// (dernier skin, sauvegarde de secours, droit de certifier) et va les poser pour eux chez
/// des gardiens du dehors. Il lit aussi les actes du propriétaire (`Request::Owner`) et les
/// clés de secours (`Request::RecoverySet`, `Request::AccountRecover`). Un seuil, pas un
/// numéro de version du jeu.
pub const DEPOT_LEVEL: u32 = 371;
/// (v350) Relais qui garde les mondes endormis (`RELAY_LEVEL`).
pub const RELAY_KEEPS_WORLDS: u32 = 350;
/// (v432) Relais qui range une copie de ses mondes publics endormis chez les gardiens du
/// dépôt, et rouvre ceux d'un relais éteint depuis leur copie (`Request::WakeStored`,
/// `Request::RelaySign`, `Response::Fetching`, `Response::RelaySign`, toujours au protocole
/// 75 : seulement avec un relais de ce niveau).
pub const WORLDS_STORED_LEVEL: u32 = 432;
/// (v434) Relais qui montre à ses joueurs les mondes à liste d'invités des autres relais où ils
/// peuvent entrer (`Request::GuestServers`), et les siens à qui le prouve
/// (`Request::PeerGuestServers`), au protocole 75 : seulement avec un relais de ce niveau.
pub const GUEST_LISTS_LEVEL: u32 = 434;
/// (v442) Relais qui dit à un joueur l'état de ses propres mondes (`Request::WorldStates` :
/// fermé ou public, gardé au dépôt ou non) et lui montre les mondes publics des relais qu'il
/// connaît et qui ne répondent pas, lus dans la liste que chacun pose au dépôt
/// (`Request::StoredServers`, `depot::ANNUAIRE`), au protocole 75 : seulement avec un relais de
/// ce niveau. Il lit aussi les certifications signées des cartes FPS (`depot::CERTIFS`).
pub const WORLD_LISTS_LEVEL: u32 = 442;
/// (v446) Relais qui tient la file commune des parties FPS : il pose au dépôt un avis de ses
/// parties en attente (`depot::ATTENTE`), lit ceux des autres relais, envoie ses joueurs seuls
/// vers la partie en attente la plus ancienne (`Response::SearchElsewhere`) et reçoit ceux des
/// autres comme visiteurs (`Request::VisitorLogin`, `Request::VisitorProve`), après avoir
/// demandé à leur relais si la partie attend toujours (`Request::WaitingRoom`) ; il prend
/// aussi la liste des joueurs qu'un compte a signalés (`Request::Avoids`) et ce que son jeu
/// lui dit d'une partie qui ne l'a pas pris (`Request::VisitFailed`). Au protocole 75 :
/// seulement avec un relais de ce niveau, et un jeu de la version `COMMON_QUEUE_SINCE` au
/// moins (le relais ne pousse `SearchElsewhere` qu'à ceux-là).
pub const COMMON_QUEUE_LEVEL: u32 = 446;
pub const COMMON_QUEUE_SINCE: u32 = 446;
/// (v449) Relais qui sait ouvrir une liaison directe ami par ami : entre le compte qui joue
/// sur son PC (son propriétaire) et un ami connecté, quand les deux l'ont acceptée
/// (`Request::DirectLink`). Au protocole 75 : seulement avec un relais de ce niveau.
pub const DIRECT_FRIENDS_LEVEL: u32 = 449;
/// (v449) Le relais ne pousse `Response::DirectLink` qu'à un jeu de cette version au moins.
pub const DIRECT_FRIENDS_SINCE: u32 = 449;
/// (v486) Relais qui règle, pour chacun de ses joueurs d'un monde joints par les serveurs
/// relais d'iroh, l'attente la plus courte entre deux paquets de positions et de blocs, pour
/// que tout ce qu'il envoie par eux tienne dans leur limite, à parts égales (128 par seconde
/// au moins quand ça tient, jusqu'à 256). Avec un relais de ce niveau, un jeu dont le lien
/// vers lui passe par ces serveurs ne bride plus ses positions à 60 par seconde.
pub const POSES_PLANNED_LEVEL: u32 = 486;
/// (v497) Relais qui, dans un monde où une partie FPS est ouverte, remet la position de
/// chacun de ses joueurs à tous ceux qui sont à portée, à chaque fois, au rythme de la partie,
/// et n'y transmet plus qu'une position sur huit de ceux qui la regardent
/// (`minelib_relay::zones::STAR_HZ`). Avec un relais de ce niveau, un joueur de la partie lui
/// envoie sa position 128 fois par seconde, quelle que soit la foule autour.
pub const MATCH_WATCH_LEVEL: u32 = 497;
/// (v505) Les familles du FPS en ligne, d'après ce avec quoi on vise : on cherche une partie
/// avec ceux de sa famille (« joueurs manette avec joueurs manette, clavier-souris avec
/// clavier-souris », Viendax, 12 décembre). 0 : inconnue (un jeu d'avant, ou rien dit).
pub const FAMILLE_CLAVIER: u8 = 1;
pub const FAMILLE_MANETTE: u8 = 2;
pub const FAMILLE_TACTILE: u8 = 3;
/// (v505) Relais qui met ensemble ceux de la même famille : il prend la famille de chaque jeu
/// (`Request::Famille`), ne fait se rencontrer que ceux d'une même famille (un groupe d'amis :
/// la plus forte des leurs, `famille_groupe`), dit à chacun la famille de sa partie
/// (`Response::RoomFamily`), la pose dans l'avis de la file commune (`depot::Avis::famille`)
/// et la redit à qui demande si sa partie attend (`Waiting::famille`) ; il compte aussi ce que
/// voient les garants vérificateurs (`CHEAT_VUE_MANETTE`, `CHEAT_CHANGE_FAMILLE`). Au
/// protocole 75 : seulement avec un relais de ce niveau.
pub const FAMILLE_LEVEL: u32 = 505;
/// (v505) Le relais ne pousse `Response::RoomFamily` qu'à un jeu de cette version au moins.
pub const FAMILLE_SINCE: u32 = 505;
/// (v505) Pourquoi la partie n'est pas de la famille du joueur (`Response::RoomFamily`) : son
/// groupe a un joueur d'une famille plus forte ; un garant a vu chez lui une vue plus rapide
/// qu'un stick (`CHEAT_VUE_MANETTE`) ; trop de changements de famille en trois jours.
pub const FAMILLE_RAISON_AUCUNE: u8 = 0;
pub const FAMILLE_RAISON_GROUPE: u8 = 1;
pub const FAMILLE_RAISON_VUE: u8 = 2;
pub const FAMILLE_RAISON_CHANGEMENTS: u8 = 3;

/// (v505) La force d'une famille pour viser : 0 tactile, 1 manette, 2 clavier-souris (une
/// famille inconnue compte comme la plus forte).
pub fn famille_force(f: u8) -> u8 {
    match f {
        FAMILLE_TACTILE => 0,
        FAMILLE_MANETTE => 1,
        _ => 2,
    }
}

/// (v505) La famille d'un groupe qui cherche ensemble : la plus forte des leurs (inconnue :
/// clavier-souris). Un groupe d'amis qui ne jouent pas tous pareil joue avec la plus forte de
/// ses familles : jamais un joueur plus fort que sa partie.
pub fn famille_groupe(fs: impl IntoIterator<Item = u8>) -> u8 {
    let mut best: Option<u8> = None;
    for f in fs {
        let f = if matches!(f, FAMILLE_MANETTE | FAMILLE_TACTILE) {
            f
        } else {
            FAMILLE_CLAVIER
        };
        if best.is_none_or(|b| famille_force(f) > famille_force(b)) {
            best = Some(f);
        }
    }
    best.unwrap_or(FAMILLE_CLAVIER)
}
/// (v446) Au plus tant de joueurs signalés dans `Request::Avoids` et `Request::VisitorProve`.
pub const AVOIDS_MAX: usize = 200;

/// (v446) Empreinte courte d'un joueur signalé, telle qu'un visiteur la donne au relais de sa
/// partie (`Request::VisitorProve::avoid`) : tirée du défi de cette entrée et du pseudo (en
/// minuscules). Le relais ne reçoit pas la liste en clair : il peut seulement demander « ce
/// pseudo-ci en fait-il partie ? » pour les joueurs de la partie, ce qu'il lui faut pour
/// appliquer la règle. Quatre octets : une empreinte ne dit pas le pseudo (des milliers de
/// pseudos possibles la partagent), et elle ne vaut que pour cette entrée (un autre défi en
/// donne une autre).
pub fn avoid_mark(challenge: &[u8; 32], pseudo: &str) -> u32 {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    h.update(b"minelib/evite/v1\0");
    h.update(challenge);
    h.update(pseudo.to_ascii_lowercase().as_bytes());
    let d = h.finalize();
    u32::from_le_bytes([d[0], d[1], d[2], d[3]])
}

/// (v446) Réponse d'un relais à `Request::WaitingRoom` : sa partie FPS attend des joueurs.
/// `players` : sa taille ; `waiting` : combien y sont (places gardées comprises) ; `created` :
/// l'heure de son ouverture ; `locked` : un lobby y joue ensemble.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Waiting {
    pub players: u8,
    pub waiting: u8,
    pub version: u32,
    pub created: u64,
    pub locked: bool,
    /// (v505) La famille de la partie (`FAMILLE_*`). À la fin : un relais d'avant lit la
    /// réponse d'un relais de la v505 sans la voir ; l'inverse ne se lit pas (la partie d'un
    /// relais d'avant ne mélange pas les familles qu'on y enverrait : on n'y va pas).
    pub famille: u8,
}
/// (v442) État d'un monde dans `Response::WorldStates` : fermé (liste d'invités : seuls son
/// créateur, ses OP et ses invités le voient et y entrent) ; une copie en est gardée chez les
/// gardiens du dépôt ; trop gros pour y être gardé.
pub const WORLD_CLOSED: u8 = 1;
pub const WORLD_STORED: u8 = 2;
pub const WORLD_TOO_BIG: u8 = 4;
/// (v352) Relais qui dit où prendre une carte (`Request::MapWhere`, `Request::MapHave`).
pub const MAP_SOURCES_LEVEL: u32 = 352;
/// Relais qui prend une carte en écriture compacte (`Request::MapPut` dont les octets
/// commencent par `compact::MAP_PACKED`), la garde et la donne ainsi
/// (`Request::MapGetPacked`, et son nœud aux machines qui la prennent par iroh-blobs) : 13 à
/// 20 fois moins d'octets pour une carte importée. Ce n'est qu'un seuil, pas un numéro de
/// version du jeu : un jeu qui lit ce niveau envoie compact, sinon comme avant.
pub const MAP_PACKED_LEVEL: u32 = 368;
/// (Dépôt) Mot que le jeu ajoute à la fin de son bonjour (`Request::Hello::client`) quand il
/// sait lire `Response::RelayLevel` dès le bonjour, avant de se connecter : le relais ne
/// l'envoie si tôt qu'à ceux-là. (Les jeux d'avant annoncent leurs cartes dès qu'ils lisent le
/// niveau : avant la connexion, le relais leur répondrait par un refus.)
pub const HELLO_WANTS_LEVEL: &str = "niveau";
/// (v522) Mot que le jeu ajoute à son bonjour quand il sait apporter la double
/// authentification d'un compte à un relais qui ne l'a pas (`ErrorCode::TotpElsewhere`,
/// `Request::TotpBring`). Aux jeux d'avant, le relais répond par un refus expliqué.
pub const HELLO_KNOWS_DOUBLE: &str = "double";
/// (v350) Jeux qui lisent `Response::RelayLevel` (le relais ne l'envoie qu'à eux).
pub const RELAY_LEVEL_SINCE: u32 = 350;
/// (v353) Jeux qui lisent `Response::Ops` (le relais ne l'envoie qu'à eux).
pub const OPS_SINCE: u32 = 353;

/// (v326) Mondes (ouverts ou endormis) d'un même créateur sur un relais. Au-delà, un nouveau
/// monde ne s'ouvre qu'en supprimant son plus ancien monde endormi, ce que le joueur
/// confirme (`Response::WorldLimit`).
pub const WORLDS_PER_CREATOR: usize = 20;

/// Région souveraine : l'hôte principal envoie ses lots au relais du monde, et l'autre
/// hôte sa confirmation, au plus une fois par ce temps (ms) chacun, regroupés.
pub const ARCHIVE_EVERY_MS: u64 = 250;

/// Version du jeu annoncée dans le bonjour (`client` : « minelib 0.1.0 v95 ») ; 0 si
/// absente.
pub fn client_version(client: &str) -> u32 {
    client
        .split_whitespace()
        .rev()
        .find_map(|w| w.strip_prefix('v')?.parse().ok())
        .unwrap_or(0)
}

/// (v315) Lignes du classement par réponse (une ligne fait moins de 100 octets, une trame
/// 65 535 au plus).
pub const RANK_PAGE: usize = 200;

/// Morceau d'une carte transférée (octets).
pub const MAP_PART: usize = 48 * 1024;
/// Taille maximale d'une carte partagée.
pub const MAP_MAX: u64 = 64 * 1024 * 1024;
/// Joueurs d'une partie FPS classée (5 contre 5).
pub const FPS_PLAYERS: u16 = 10;
/// Joueurs au plus d'une carte FPS (`/fps set maxplayer`, toujours pair : 10 contre 10).
pub const FPS_MAX_PLAYERS: u16 = 20;

/// Pseudo : 3 à 16 caractères, lettres sans accent, chiffres et `_`. Unique sans tenir
/// compte des majuscules.
/// Actions des OP d'un serveur de construction (`Request::ServerAdmin`).
pub const SERVER_BAN: u8 = 0;
pub const SERVER_UNBAN: u8 = 1;
pub const SERVER_OP: u8 = 2;
pub const SERVER_DEOP: u8 = 3;
pub const SERVER_LIST: u8 = 4;
/// Tuer un joueur du serveur (OP).
pub const SERVER_KILL: u8 = 5;
/// Liste blanche (OP) : activer, désactiver, ajouter, retirer, montrer.
pub const SERVER_WL_ON: u8 = 6;
pub const SERVER_WL_OFF: u8 = 7;
pub const SERVER_WL_ADD: u8 = 8;
pub const SERVER_WL_REMOVE: u8 = 9;
pub const SERVER_WL_LIST: u8 = 10;
/// Changer de mode de jeu (OP) : `reason` = le mode, `pseudo` = qui (vide : soi-même).
pub const SERVER_GAMEMODE: u8 = 11;
/// Mode de jeu par défaut des joueurs à leur arrivée (OP) : `reason` = le mode (vide :
/// aucun).
pub const SERVER_DEFAULT_GAMEMODE: u8 = 12;
/// À l'arrivée sur un serveur de construction : le relais renvoie (`SetGamemode`) le mode
/// par défaut du serveur si l'on n'est pas OP. Réponse sans texte.
pub const SERVER_GAMEMODE_QUERY: u8 = 13;
/// Renommer le serveur (OP) : `reason` = le nouveau nom.
pub const SERVER_RENAME: u8 = 14;
/// Heure du serveur (OP) : `reason` = l'heure (0..24) ; l'arrêter (`reason` 1) ou la
/// relancer (0).
pub const SERVER_TIMESET: u8 = 15;
pub const SERVER_TIMEFIX: u8 = 16;
/// (v223) Téléporter (OP) : `pseudo` = qui (vide : soi-même), `reason` = « x y z », ou
/// « @pseudo » pour aller là où est ce joueur. Le relais renvoie `BuildSpawn` à celui qui
/// part.
pub const SERVER_TELEPORT: u8 = 17;
/// (v223) Point d'apparition du serveur (OP) : `reason` = « x y z lacet tangage » (là où
/// est l'OP). Un joueur qui arrive pour la première fois y apparaît (`BuildSpawn`).
pub const SERVER_SETSPAWN: u8 = 18;
/// (v229) Météo du serveur (OP), pour tous ses joueurs : `reason` = « clear », « rain » ou
/// « storm » (ce temps, pour une durée ordinaire que tire le relais ; sans fin si la météo
/// est figée), « fix <temps> » (figer : ce temps-là, celui que voit l'OP, ne change plus),
/// « auto » (la météo change de nouveau toute seule). Le relais le dit à tous
/// (`Response::SetWeather`), et à ceux qui arrivent. `reason` vide (tout joueur du serveur) :
/// rien ne change, le relais redit la météo du serveur à celui qui la demande.
pub const SERVER_WEATHER: u8 = 19;
/// (v243) Partie FPS sur le serveur de construction : `reason` = « open » (un OP l'ouvre et
/// la mène : son jeu en est l'hôte, avec ses bots), « close » (son hôte ou un OP la ferme),
/// « join » / « leave » (un joueur en mode FPS y entre, en sort), « query » (est-elle
/// ouverte ?). Le relais dit à tous les joueurs du serveur qu'elle s'ouvre ou se ferme
/// (`Response::BuildMatch`, aussi à ceux qui arrivent), et à son hôte qui y entre ou en sort
/// (`Response::MatchPeer`). Les messages de la partie (`ToHost`, `ToPeer`, `Broadcast`) ne vont
/// qu'entre son hôte et ses joueurs.
pub const SERVER_MATCH: u8 = 20;
/// (v328) La graine du monde (`/seed`) : `reason` = « lock » ou « unlock » (OP : la verrouiller
/// ou non pour les autres joueurs), vide (tout joueur du serveur : son état, rien ne change).
/// Verrouillée (par défaut), seuls les OP (et le créateur) la voient et peuvent télécharger
/// une copie de la carte (menu Échap). Le relais dit à chacun ce qui vaut pour lui
/// (`Response::SeedLock`) : à l'arrivée, quand un OP la change, quand on devient OP ou qu'on
/// ne l'est plus, et à qui le demande.
pub const SERVER_SEED: u8 = 21;
/// (v344) Réapparition après une mort en construction en ligne : le relais place le joueur
/// (`BuildSpawn`) au point d'apparition du serveur (`/setspawn`) s'il en a un, et le dit
/// dans sa réponse (`ServerAdmin { text: RESPAWN_FOLLOWS }`, le placement part après elle) ;
/// sinon (réponse vide, ou relais d'avant qui ne connaît pas l'action), le jeu fait
/// réapparaître le joueur tout de suite au point d'apparition du monde.
pub const SERVER_RESPAWN: u8 = 22;
/// (v344) Réponse à `SERVER_RESPAWN` : un `BuildSpawn` suit.
pub const RESPAWN_FOLLOWS: &str = "spawn";
/// (v345) Passeurs de confiance par invitation : un passeur sans joueur (machine toujours
/// allumée) ne joue jamais, il n'avait donc jamais les 3 parties qu'il faut pour porter la
/// voie rapide d'une partie FPS. (v346) Seul le compte `CERTIFIER` l'invite, pour l'instant
/// (`can_invite_forwarders`) ; en v345, les administrateurs du relais.
/// Ces actions valent hors de tout monde (un relais d'avant répond « Seulement sur un
/// serveur de construction. », sans couper la connexion).
/// `SERVER_PASSEUR_INVITE` : une invitation pour `reason` passeurs (4 si vide), valable
/// `PASSEUR_INVITE_DAYS` jours ; réponse : son secret, en hexadécimal (32 caractères).
pub const SERVER_PASSEUR_INVITE: u8 = 23;
/// (v345) La liste des passeurs de confiance et des invitations ouvertes.
pub const SERVER_PASSEUR_LIST: u8 = 24;
/// (v345) Retirer sa confiance au passeur `pseudo`.
pub const SERVER_PASSEUR_REMOVE: u8 = 25;
/// (v345) Un passeur donne son invitation (`reason` : le secret, en hexadécimal) ; réponse :
/// `PASSEUR_TRUSTED` s'il est maintenant (ou déjà) de confiance, sinon pourquoi pas.
pub const SERVER_PASSEUR_CLAIM: u8 = 26;
/// (v345) Réponse à `SERVER_PASSEUR_CLAIM` : ce passeur est de confiance sur ce relais.
pub const PASSEUR_TRUSTED: &str = "confiance";
/// (v345) Durée d'une invitation de passeurs, et passeurs par invitation au plus.
pub const PASSEUR_INVITE_DAYS: u64 = 7;
pub const PASSEUR_INVITE_MAX: u8 = 16;
/// (v495) Le PvP d'un serveur de construction (`/pvp`) : `reason` = « on » ou « off » (OP :
/// les joueurs peuvent se frapper ou non ; activé par défaut), vide (tout joueur du serveur :
/// son état, rien ne change). Le relais du monde le dit (`game::BuildMsg::Pvp`) à l'arrivée,
/// à tous quand un OP le change, et à qui le demande ; il ne publie les coups entre joueurs
/// (`game::BuildMsg::PvpHit`) que s'il est activé. Gardé par le relais du monde (fichier
/// `….pvp`), comme la liste blanche. Un relais d'avant répond qu'il ne connaît pas l'action.
pub const SERVER_PVP: u8 = 27;

/// (v348) Début d'un skin au format compact (`Request::SkinPut`, `Response::Skin`) : seulement
/// les pixels dont le modèle se sert, par une palette, compressés ; un octet de format (bit 0 :
/// format 64 × 64, bit 1 : couleurs directes au lieu de la palette), puis les données
/// (deflate). Le jeu l'écrit et le lit (`skin.rs`) ; le relais le garde et le donne tel quel.
pub const SKIN_COMPACT: &[u8; 4] = b"MSK1";
/// Début d'un skin au format compact n° 2 (`skin.rs` : même contenu, écrit par le codeur de
/// `compact`, environ un quart plus petit ; ou la tête seule, pour les têtes des cartes). Les
/// jeux le lisent ; ils envoient encore le n° 1, que tous lisent. Le relais le garde tel
/// quel, comme le n° 1.
pub const SKIN_COMPACT2: &[u8; 4] = b"MSK2";
/// (v348) Taille maximale d'un skin compact (souvent 1 à 2 Ko ; un PNG : 24 Ko au plus).
pub const SKIN_COMPACT_MAX: usize = 16 * 1024;

/// (v347) Dans `Response::Skin`, à la place du PNG : « redemande plus tard ». Le relais a
/// déjà envoyé ce qu'il s'est fixé de skins (par connexion, et en tout vers les joueurs venus
/// sans adresse IP, dont le lien passe sans doute par un serveur relais d'iroh). Ce n'est pas
/// un PNG : un jeu d'avant la v347 y voit un skin illisible et garde le modèle par défaut.
pub const SKIN_LATER: &[u8] = b"plus tard";

/// (v229) Temps qu'il fait, dans `Response::SetWeather` : beau temps, pluie, orage ; ou
/// aucun temps imposé (celui des horloges du monde, que chaque jeu calcule).
pub const WEATHER_CLEAR: u8 = 0;
pub const WEATHER_RAIN: u8 = 1;
pub const WEATHER_STORM: u8 = 2;
pub const WEATHER_NATURAL: u8 = 255;

/// (v229) Durée ordinaire (s, de… à…) d'un temps imposé : celles de Minecraft (une période
/// de beau temps, une averse, un orage). `None` : pas un temps.
pub fn weather_span(kind: u8) -> Option<(f32, f32)> {
    match kind {
        WEATHER_CLEAR => Some((600.0, 9000.0)),
        WEATHER_RAIN => Some((600.0, 1200.0)),
        WEATHER_STORM => Some((180.0, 780.0)),
        _ => None,
    }
}

/// Triches trouvées par le rejeu : sauts parfaits en chaîne (script de bunny hop), appuis
/// plus rapides qu'une main (macro).
pub const CHEAT_BHOP_SCRIPT: u8 = 1;
pub const CHEAT_MACRO: u8 = 2;
/// (v505) Une vue plus rapide qu'un stick chez un joueur qui déclarait une manette : le relais
/// le range avec les clavier-souris ; la deuxième fois (un autre garant), c'est une triche.
pub const CHEAT_VUE_MANETTE: u8 = 3;
/// (v505) Un joueur a commandé avec une famille plus forte que celle de sa partie : un
/// changement, compté par le relais comme le jeu le compte lui-même (pas une triche).
/// Seulement à un relais de niveau `FAMILLE_LEVEL` : un relais d'avant prendrait ces deux
/// sortes pour des preuves de script.
pub const CHEAT_CHANGE_FAMILLE: u8 = 4;

/// (v505) Une sorte de `Request::CheatFound` qui n'est pas une preuve de script : un relais
/// d'avant le niveau `FAMILLE_LEVEL` ne doit pas la recevoir.
pub fn cheat_famille(kind: u8) -> bool {
    matches!(kind, CHEAT_VUE_MANETTE | CHEAT_CHANGE_FAMILLE)
}
// (Elle renvoie aussi `BuildSpawn` : la position qu'on avait sur ce serveur.)

pub fn valid_pseudo(p: &str) -> bool {
    (3..=16).contains(&p.chars().count())
        && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// (v271) Caractères qui se ressemblent dans un pseudo (« je n'arrive pas à ajouter mon pote
/// 1side » : son pseudo est « lside », un L minuscule que la police du jeu dessinait comme
/// un 1) : 1, l et i ; 0 et o ; 5 et s ; 2 et z ; 8 et b. En minuscules : les pseudos se
/// comparent sans la casse.
const LOOKALIKE: [&str; 5] = ["1li", "0o", "5s", "2z", "8b"];

/// (v271) Variantes d'un pseudo par ces ressemblances (en minuscules, lui compris en
/// premier), `max` au plus.
pub fn lookalikes(pseudo: &str, max: usize) -> Vec<String> {
    let mut out = vec![String::new()];
    for c in pseudo.to_ascii_lowercase().chars() {
        let class = LOOKALIKE.iter().find(|k| k.contains(c));
        let options: Vec<char> = match class {
            // Le caractère tapé d'abord : la première variante est le pseudo lui-même.
            Some(k) => std::iter::once(c)
                .chain(k.chars().filter(|&o| o != c))
                .collect(),
            None => vec![c],
        };
        let mut next = Vec::with_capacity(out.len() * options.len());
        'all: for v in &out {
            for &o in &options {
                if next.len() >= max.max(1) {
                    break 'all;
                }
                let mut s = v.clone();
                s.push(o);
                next.push(s);
            }
        }
        out = next;
    }
    out
}

/// (v271) Ce que le relais répond pour un pseudo inconnu, avec celui qui lui ressemble s'il
/// y en a un (voir `suggested_player`) : la lettre qui change est nommée, la police pouvant
/// montrer pareil un l et un 1.
pub fn unknown_player(who: &str, alike: Option<&str>) -> String {
    let Some(a) = alike else {
        return format!("Joueur « {who} » inconnu.");
    };
    let name = |c: char| {
        if c.is_ascii_digit() {
            format!("le chiffre {c}")
        } else if c.is_ascii_uppercase() {
            format!("un {c} majuscule")
        } else {
            format!("un {} minuscule", c.to_ascii_uppercase())
        }
    };
    let hint = who
        .chars()
        .zip(a.chars())
        .find(|(w, s)| !w.eq_ignore_ascii_case(s))
        .map(|(w, s)| format!(" ({}, pas {})", name(s), name(w)))
        .unwrap_or_default();
    format!("Joueur « {who} » inconnu. Voulais-tu dire « {a} »{hint} ?")
}

/// (v271) Pseudo proposé par un message de `unknown_player` (bouton « Ajouter » du panneau
/// des amis).
pub fn suggested_player(msg: &str) -> Option<&str> {
    let rest = msg.split_once("Voulais-tu dire « ")?.1;
    let p = rest.split_once(" »")?.0;
    valid_pseudo(p).then_some(p)
}

/// Mot de passe : au moins 8 caractères, au plus 128.
pub fn valid_password(p: &str) -> bool {
    (8..=128).contains(&p.chars().count())
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum Request {
    Hello {
        protocol: u32,
        client: String,
    },
    /// Entre relais : ce pseudo a-t-il un compte ici (et avec quelle clé) ? Les pseudos
    /// sont uniques sur tous les relais qui se connaissent (ceux du DHT).
    Whois {
        pseudo: String,
    },
    /// Entre relais : les parties ouvertes ici (0 = FPS en attente, 1 = construction).
    /// Chaque relais montre à ses joueurs les parties des relais qu'il connaît.
    PeerServers {
        kind: u8,
    },
    /// Création d'un compte : clé publique, preuve de mot de passe, coffre chiffré et
    /// preuve de travail (`crypto::pow_ok`).
    Register {
        pseudo: String,
        pubkey: [u8; 32],
        auth: [u8; 32],
        vault: Vec<u8>,
        pow: u64,
    },
    /// Première étape de connexion : preuve de mot de passe (et code 2FA si activé).
    Login {
        pseudo: String,
        auth: [u8; 32],
        totp: Option<u32>,
        /// Empreintes des composants de la machine, salées par la clé du relais (`hw`).
        hw: Vec<[u8; 32]>,
        /// Jeton d'appareil de confiance (donné à une connexion avec 2FA) : la 2FA n'est
        /// pas redemandée sur cet appareil.
        device: Option<[u8; 32]>,
    },
    /// Administrateur du relais : bannit un compte (à vie) et ses machines (3 mois).
    Ban {
        pseudo: String,
        reason: String,
    },
    /// OP du serveur de construction où l'on est : `action` = `SERVER_BAN`, `…_UNBAN`,
    /// `…_OP`, `…_DEOP` ou `…_LIST`.
    ServerAdmin {
        action: u8,
        pseudo: String,
        reason: String,
    },
    /// Deuxième étape : signature du défi reçu avec le coffre.
    Prove {
        signature: Vec<u8>,
    },
    /// Double authentification (session ouverte) : nouveau secret, confirmation, retrait.
    TotpBegin,
    TotpConfirm {
        code: u32,
    },
    TotpDisable {
        code: u32,
    },
    /// Liste des parties d'un mode (0 = FPS en attente, 1 = construction).
    Servers {
        kind: u8,
    },
    Ping,
    /// Ouvre une partie dont ce jeu est l'hôte (serveur qui fait foi).
    Host {
        kind: u8,
        name: String,
        map: String,
        map_sig: [u8; 32],
        /// 0 : sans limite (construction).
        max_players: u16,
        /// (v325) Clé du monde endormi à réveiller (`ServerEntry::world`), par son créateur
        /// ou celui qui en garde le dernier état. Vide : un nouveau monde, même si ce monde
        /// solo a déjà été ouvert en ligne (chaque monde en ligne a sa propre copie).
        wake: String,
        /// (v326) Un nouveau monde alors que son créateur en a déjà `mondes::PER_CREATOR` :
        /// le monde que le joueur a accepté de supprimer pour lui faire place (celui que dit
        /// `Response::WorldLimit`), et le code de double authentification si son compte en a
        /// une (la même protection que `DeleteWorld`). Vide : aucun.
        replace: String,
        code: Option<u32>,
        /// (v330) Monde de construction : sa graine (`seed` : celle d'un monde d'avant la
        /// v330, ou de 64 bits, `minelib_net::graine`) et sa clé de terrain (`terrain` : la
        /// graine d'un monde d'avant, sinon `graine::terrain_key`) ; 0 : on ne la connaît pas
        /// (une copie gardée par un invité), et en FPS (la carte les porte). Ni l'une ni
        /// l'autre n'est dans la carte envoyée au relais : il les garde pour ce monde (celles
        /// de son créateur font foi), donne la clé à qui le rejoint (`Response::Joined`) ou le
        /// réveille (`Response::Hosted`), et la graine à ses OP seulement
        /// (`Response::SeedLock`).
        seed: u64,
        terrain: u64,
    },
    /// Mode FPS : cherche une partie en attente sur cette carte (compatible : personne
    /// qu'on a signalé, réputation proche) ; sans résultat, en ouvre une dont on est l'hôte.
    Search {
        map_sig: [u8; 32],
        map: String,
        /// Joueurs d'une partie sur cette carte (`FpsMap::players`).
        players: u8,
    },
    /// Signale un joueur de la partie en cours.
    Report {
        pseudo: String,
    },
    /// Hôte FPS : joueur garant de secours (il reçoit l'état complet de la partie et la
    /// reprend si l'hôte part).
    SetBackup {
        peer: u64,
    },
    /// Ce jeu peut servir de garant indépendant (au menu, sans partie).
    GarantAvailable {
        on: bool,
    },
    /// Garant en attente : copie reçue, prêt à reprendre la partie.
    GarantReady,
    /// Garant vérificateur : désaccord avec l'hôte.
    Conflict {
        player: u64,
        seq: u32,
        host_pos: [f32; 3],
        audit_pos: [f32; 3],
        proof: bool,
    },
    /// Jugement d'un joueur sur un désaccord le concernant.
    Vote {
        conflict: u64,
        auditor_right: bool,
    },
    /// Garant arbitre : après avoir rejoué les pièces de l'affaire `case`, l'hôte
    /// a-t-il triché ?
    Verdict {
        case: u64,
        guilty: bool,
    },
    /// Chat vocal (`voice::VoiceMsg` chiffré) à ces joueurs de la partie (0 = l'hôte en
    /// FPS). Le relais ne peut pas le lire.
    Voice {
        to: Vec<u64>,
        data: Vec<u8>,
    },
    /// Annule son signalement d'un joueur.
    Unreport {
        pseudo: String,
    },
    /// Résultat d'une partie (`game::MatchSummary` sérialisé), envoyé par chaque joueur.
    MatchResult {
        data: Vec<u8>,
    },
    /// Garant vérificateur : en rejouant la partie, triche prouvée sur les entrées d'un
    /// joueur (`kind` : `CHEAT_BHOP_SCRIPT`, `CHEAT_MACRO`).
    CheatFound {
        pseudo: String,
        kind: u8,
        detail: String,
    },
    /// Classement : les `RANK_PAGE` meilleurs (la suite : `LeaderboardFrom`), ou ses amis.
    Leaderboard {
        friends: bool,
    },
    /// Ajoute ou retire un ami (pseudo vide : seulement la liste).
    Friend {
        pseudo: String,
        add: bool,
    },
    /// Lobby (jusqu'à 5 joueurs qui lancent ensemble, dans la même équipe) : voir
    /// `PARTY_*` ; `pseudo` : l'invité, celui qui invite, ou le membre visé.
    Party {
        action: u8,
        pseudo: String,
    },
    /// Son skin (PNG 64 × 64 ou 64 × 32, 24 Ko au plus ; vide : retirer).
    SkinPut {
        png: Vec<u8>,
    },
    /// Skin d'un joueur.
    SkinGet {
        pseudo: String,
    },
    /// Cartes FPS connues du relais.
    Maps,
    /// Envoi d'une carte au relais, morceau par morceau.
    MapPut {
        sig: [u8; 32],
        name: String,
        offset: u64,
        total: u64,
        data: Vec<u8>,
        /// Carte de partie FPS en ligne (proposée à tous) ; sinon un monde de construction.
        fps: bool,
    },
    MapGet {
        sig: [u8; 32],
        offset: u64,
    },
    /// Construction : capacités de ce jeu pour être garant de zones.
    Caps {
        caps: GarantCaps,
    },
    /// Construction : position (le relais n'envoie que ce qui se passe autour).
    /// Relais de région : entrée avec le billet donné par le relais du monde, et le
    /// certificat de la clé du compte (les modifications signées dans une région
    /// souveraine ; aucun pour un autre relais de la région).
    ShardLogin {
        room: u64,
        pseudo: String,
        expires: u64,
        /// (v155) Signé par le relais du monde (`ticket_msg`) : avant, un code fait avec le
        /// secret du monde, que tout hôte de région connaissait.
        sig: Vec<u8>,
        cert: Option<crate::sovereign::Cert>,
    },
    /// Hôte d'une région (connexion de garant) : son relais de région est prêt.
    ShardReady {
        region: [i32; 2],
        /// Nœud iroh (joignable de partout) et adresse directe (réseau local, essais).
        node: [u8; 32],
        addr: String,
        key: [u8; 32],
    },
    /// Hôte principal d'une région souveraine, au relais du monde : les lots qu'il vient
    /// de publier, qui se suivent (archivés quand un autre hôte de la région les a
    /// confirmés, `Ack`). Regroupés : un message toutes les `ARCHIVE_EVERY_MS` au plus.
    Archive {
        region: [i32; 2],
        batches: Vec<crate::sovereign::Batch>,
    },
    /// Autre hôte d'une région souveraine, au relais du monde : il a vérifié tout ce qu'a
    /// publié l'hôte principal jusqu'au rang `seq` exclu, d'empreinte `chain`.
    Ack {
        region: [i32; 2],
        epoch: u64,
        seq: u64,
        chain: [u8; 32],
    },
    /// Autre hôte d'une région souveraine : faute de l'hôte principal, prouvée par ses
    /// propres lots signés (le relais du monde refait la vérification).
    Accuse {
        region: [i32; 2],
        epoch: u64,
        why: String,
        evidence: Vec<crate::sovereign::Batch>,
    },
    /// Hôte d'une région souveraine dont l'époque vient de finir (hôte principal parti ou
    /// remplacé) : les lots qu'il avait vérifiés, pour que rien ne se perde.
    Handover {
        region: [i32; 2],
        epoch: u64,
        batches: Vec<crate::sovereign::Batch>,
    },
    Position {
        chunk: [i32; 2],
    },
    /// Entre relais d'une même région : position d'un joueur entré par le relais qui
    /// envoie (chaque relais la transmet à ses propres joueurs proches).
    PeerNearby {
        peer: u64,
        chunk: [i32; 2],
        data: Vec<u8>,
    },
    /// Région souveraine, d'un autre relais de la région à l'hôte principal : la
    /// modification signée d'un de ses joueurs, avec son certificat.
    PeerAsk {
        edit: crate::sovereign::Edit,
        cert: Option<crate::sovereign::Cert>,
    },
    /// Région souveraine, de l'hôte principal aux autres relais de la région : un lot
    /// qu'il publie (ils le vérifient avant de le transmettre à leurs joueurs).
    PeerBatch {
        batch: crate::sovereign::Batch,
    },
    /// Région souveraine, de l'hôte principal : modification refusée, à dire à son auteur
    /// (joueur de l'autre relais).
    PeerReject {
        pseudo: String,
        pos: [i32; 3],
    },
    /// Hôte du relais de secours d'un monde, au relais du monde : son relais est prêt
    /// (nœud iroh, adresse directe, clé du canal chiffré).
    StandbyReady {
        node: [u8; 32],
        addr: String,
        key: [u8; 32],
    },
    /// Gardien d'un monde (relais de secours ou témoin), au relais du monde : son bail
    /// (« je t'entends »), qui rappelle l'heure `t` du battement entendu et la version de
    /// la liste des gardiens qu'il connaît (voir `crate::guard`).
    Lease {
        room: u64,
        version: u64,
        t: u64,
    },
    /// Gardien d'un monde qui s'en va proprement : il promet de ne jamais voter (il est
    /// remplacé sans attendre).
    Resign {
        room: u64,
    },
    /// Connexion de garant d'un joueur, au relais qui a repris son monde (il n'y a pas de
    /// compte) : entrée avec le certificat de la clé de son compte. Réponse :
    /// `TakeoverChallenge`, puis `GarantProve` → `Welcome`.
    GarantLogin {
        cert: crate::sovereign::Cert,
    },
    GarantProve {
        signature: Vec<u8>,
    },
    /// Témoin d'un monde, au relais de secours : entrée avec son certificat (signé par le
    /// relais du monde). Réponse : `TakeoverChallenge`, puis `WitnessProve` → `Done`.
    WitnessLogin {
        cert: crate::sovereign::Cert,
    },
    WitnessProve {
        signature: Vec<u8>,
    },
    /// Témoin, au relais de secours, quatre fois par seconde : la dernière liste des
    /// gardiens qu'il connaît, et son vote pour la reprise s'il n'entend plus le relais du
    /// monde (la liste qu'il avait en votant, et son vote signé pour elle).
    WitnessBeat {
        committee: crate::guard::Committee,
        vote: Option<(crate::guard::Committee, crate::guard::Vote)>,
    },
    /// Au relais de secours, après la chute du relais du monde : « j'étais dans ce
    /// monde » (certificat de la clé de mon compte, signé par l'ancien relais du monde).
    /// Réponse : `TakeoverChallenge`.
    Takeover {
        cert: crate::sovereign::Cert,
    },
    /// Signature du défi avec la clé du compte. Réponse : `Joined` (le monde repris).
    TakeoverProve {
        signature: Vec<u8>,
    },
    /// Région souveraine, d'un autre relais à l'hôte principal : des lots lui manquent,
    /// à partir du rang `from` (qu'il les renvoie).
    PeerResend {
        from: u64,
    },
    /// Construction, au relais du monde : demande sur ce chunk (changer un bloc, lâcher ou
    /// ramasser un objet, ouvrir un coffre). Lui seul décide et publie le résultat.
    ToZone {
        chunk: [i32; 2],
        data: Vec<u8>,
    },
    /// Construction : diffusion à tous les joueurs proches du chunk.
    Nearby {
        chunk: [i32; 2],
        data: Vec<u8>,
    },
    /// La partie a commencé (une partie FPS en cours n'est plus listée) ou non.
    RoomStarted {
        started: bool,
    },
    /// Partie FPS en pause (true) ou reprise : le temps de pause ne compte pas dans les
    /// absences.
    RoomPaused {
        paused: bool,
    },
    Join {
        room: u64,
    },
    Leave,
    /// Données de jeu d'un joueur vers l'hôte (sans réponse).
    ToHost {
        data: Vec<u8>,
    },
    /// Données de l'hôte vers un joueur, ou vers tous (sans réponse).
    ToPeer {
        peer: u64,
        data: Vec<u8>,
    },
    Broadcast {
        data: Vec<u8>,
    },
    /// Aller-retour mesuré par le jeu jusqu'au relais (ms). Le relais mesure aussi
    /// lui-même (`Response::Probe`) et retient le pire des deux : un jeu modifié ne peut
    /// pas s'annoncer mieux connecté qu'il ne l'est.
    Rtt {
        ms: u16,
    },
    /// Réponse immédiate à `Response::Probe` (même numéro).
    Echo {
        nonce: u32,
    },
    /// Modifications en masse d'un OP (WorldEdit) dans un monde de construction : le
    /// relais vérifie qu'il est OP, les publie comme des blocs validés et répond par
    /// `BulkDone` (même `id`).
    BulkEdit {
        id: u32,
        cells: Vec<([i32; 3], u16)>,
    },
    /// Construction : régions dont un relais de région sert en ce moment les blocs à ce
    /// joueur (liste complète à chaque changement). Le relais du monde ne lui envoie pas
    /// ces blocs une deuxième fois ; une région retirée de la liste : il lui remet aussitôt
    /// ce qui lui manque.
    Served {
        regions: Vec<[i32; 2]>,
    },
    /// Hôte d'un relais de région, au relais du monde : vérification d'un lot d'une autre
    /// région qu'il lui a confiée (`Response::Audit`), et la faute trouvée s'il y en a une.
    Audited {
        id: u64,
        fault: Option<String>,
    },
    /// Construction, au relais du monde, toutes les 10 s quand ses positions partent à un
    /// relais de région : où est le joueur (gardé pour son retour sur ce serveur).
    Spot {
        pos: [f64; 3],
        yaw: f32,
        pitch: f32,
    },
    /// Construction (v137) : voix adressée par pseudo, au relais de région de là où l'on
    /// est (qui la remet à ses joueurs et aux autres relais de la région), ou au relais du
    /// monde. Réponse aux destinataires : `Response::VoiceFrom`.
    VoiceTo {
        to: Vec<String>,
        data: Vec<u8>,
    },
    /// Entre relais d'une même région : la voix d'un de ses joueurs, pour les siens.
    PeerVoice {
        from: String,
        to: Vec<String>,
        data: Vec<u8>,
    },
    /// Provinces (v138), de l'hôte d'une province (connexion de garant) au relais du
    /// monde : son relais de province est prêt (voir `ProvinceInfo`).
    ProvinceReady {
        room: u64,
        province: [i32; 2],
        epoch: u64,
        node: [u8; 32],
        addr: String,
        key: [u8; 32],
        /// (v141) Rang jusqu'où il a l'historique de la province (relais de secours qui
        /// prend la place du relais tombé : ce qui manque lui part ; 0 sinon).
        have: u64,
    },
    /// (v141) Relais de secours d'une province → son relais : il en tient la copie (jeton du
    /// relais du monde, pseudo et clé du compte de son hôte).
    ProvinceFollow {
        room: u64,
        province: [i32; 2],
        epoch: u64,
        pseudo: String,
        signer: [u8; 32],
        token: [u8; 32],
        /// (v144) Où joindre son propre relais (les provinces d'un pays s'y rattacheront s'il
        /// prend la place du pays).
        node: [u8; 32],
        addr: String,
        key: [u8; 32],
    },
    /// (v146) Au fond d'un pays (tout ce qu'on a en vue est servi par ses provinces) : le
    /// joueur quitte la partie au relais du monde sans quitter le monde, puis ferme sa
    /// connexion. Réponse : `Dozed`.
    Doze {
        room: u64,
    },
    /// (v146) Retour au relais du monde d'un joueur qui l'avait quitté ainsi : certificat
    /// de la clé de son compte, signé par ce relais pour ce monde. Réponse :
    /// `TakeoverChallenge`, puis (`TakeoverProve`) `Joined`.
    Wake {
        room: u64,
        cert: crate::sovereign::Cert,
    },
    /// (v143) Hôte d'une province d'un pays (ou de son relais de secours) → relais du pays :
    /// il entre, avec le jeton que le relais du monde lui a donné avec sa tâche (voir
    /// `child_token`) ; tout ce qui concerne la province passe ensuite par cette connexion.
    ProvinceChild {
        room: u64,
        province: [i32; 2],
        size: i32,
        epoch: u64,
        pseudo: String,
        signer: [u8; 32],
        token: [u8; 32],
        standby: bool,
    },
    /// (v141) Hôte d'un relais de secours de province → relais du monde : la copie est à
    /// jour jusqu'au rang `have` ; il peut prendre la place du relais de la province.
    ProvinceStandbyReady {
        room: u64,
        province: [i32; 2],
        epoch: u64,
        have: u64,
    },
    /// Renouvellement du bail (toutes les `PROVINCE_RENEW_MS`) ; `t` : son heure à lui
    /// (ms), rendue dans la réponse (le bail court à partir de l'envoi).
    ProvinceLease {
        room: u64,
        province: [i32; 2],
        epoch: u64,
        t: u64,
        /// (v140) Joueurs de chaque région peuplée de la province (le relais du monde ne
        /// reçoit plus leurs positions), et relais de région dont l'hôte joue dans la
        /// région qu'il sert (région, rang : il doit être relevé).
        counts: Vec<([i32; 2], u32)>,
        inside: Vec<([i32; 2], u16)>,
        /// (v142) Son relais de secours la suit (connecté).
        followed: bool,
        /// (v143) Relais de pays : hôtes qu'il lui faut pour ses provinces (le relais du
        /// monde les choisit parmi les connexions de garant et leur donne la tâche), et ses
        /// provinces servies quand elles ont changé (le relais du monde y rattache les relais
        /// de leurs régions).
        wants: Vec<Want>,
        children: Option<Vec<ProvinceInfo>>,
        /// (v145) Province d'un pays : joueurs arrivés chez elle et partis depuis le dernier
        /// bail (pseudos) ; le pays sait ainsi où sont ses joueurs sans recevoir leurs
        /// positions.
        arrived: Vec<String>,
        left: Vec<String>,
        /// (v147) Dernier rang qu'elle a donné : un pays dont la plage s'épuise (il en donne
        /// une à chaque époque de ses provinces) en reçoit une nouvelle (`more`).
        seq: u64,
        /// (v150) Joueurs de toute la province (avec ceux de ses provinces) : `counts` ne dit
        /// plus que les régions assez peuplées pour avoir leurs propres relais (`dense`).
        total: u32,
    },
    /// Ce que le relais de province vient de publier (zone, rang, message) : le relais du
    /// monde en garde une copie, pour reprendre la province aussitôt si son hôte tombe.
    /// Numérotés (`n`) : il confirme chacun (`Response::ProvinceArchived`).
    ProvinceArchive {
        room: u64,
        province: [i32; 2],
        epoch: u64,
        n: u64,
        entries: Vec<([i32; 2], u64, Vec<u8>)>,
        /// (v139) Sacs de survie prêtés qui ont changé : (pseudo, objets, crédits de
        /// minage) ; positions de retour de ses joueurs (pseudo, x, y, z, lacet, tangage).
        bags: Vec<BagCopy>,
        spots: Vec<(String, [f64; 5])>,
        /// (v139) Blocs changés dans la province par des joueurs en survie dont elle n'a
        /// pas le sac (pseudo, bloc : 0 cassé, sinon posé) : comptés par le relais du monde.
        loose: Vec<(String, u16)>,
        /// (v142) `entries` est tout ce qu'elle a, en réponse à la demande `dump` du relais du
        /// monde (0 : un envoi ordinaire).
        dump: u64,
    },
    /// (v142) Relais de secours d'une province → son relais : il a copié l'envoi `n` (et
    /// ceux d'avant).
    ProvinceCopied {
        room: u64,
        province: [i32; 2],
        epoch: u64,
        n: u64,
    },
    /// (v139) Un joueur en survie est dans la province : son sac, s'il vous plaît (le
    /// relais du monde le prête à une seule province à la fois).
    ProvinceBag {
        room: u64,
        province: [i32; 2],
        epoch: u64,
        pseudo: String,
    },
    /// (v139) Sac rendu (le joueur est parti, ou le relais du monde l'a redemandé) : son
    /// état final.
    ProvinceBagBack {
        room: u64,
        province: [i32; 2],
        epoch: u64,
        pseudo: String,
        items: Vec<(u32, u32)>,
        mined: u32,
    },
    /// Relais de région prêts dans la province (région, rang), à chaque changement : le
    /// relais du monde en choisit toujours les hôtes et les remplace.
    ProvinceShards {
        room: u64,
        province: [i32; 2],
        epoch: u64,
        ready: Vec<([i32; 2], u16)>,
    },
    /// Départ propre : tout a été archivé (dernier `ProvinceArchive` juste avant), le
    /// relais du monde reprend la province tout de suite.
    ProvinceRelease {
        room: u64,
        province: [i32; 2],
        epoch: u64,
    },
    /// Hôte d'un relais de région, au relais de sa province : entrée avec le jeton donné
    /// par le relais du monde (voir `province_token`).
    RegionHost {
        room: u64,
        region: [i32; 2],
        slot: u16,
        pseudo: String,
        /// Clé de son compte (il signe ses lots d'hôte principal), dans le jeton.
        signer: [u8; 32],
        token: [u8; 32],
    },
    /// (v231) Invite un ami (dans les deux sens) dans le monde de construction où l'on est : il
    /// en est prévenu (`Response::Invited`) et peut le rejoindre. (v232) Hors ligne ou
    /// invisible : prévenu quand il demande sa liste d'amis (à sa connexion). (v242) Le relais
    /// la garde sans limite de temps (une par joueur qui invite, la plus récente), jusqu'à ce
    /// qu'il y réponde (`InviteReply`) : elle est dans sa liste d'amis
    /// (`Response::Friends::invites`).
    Invite {
        pseudo: String,
    },
    /// (v242) Réponse à l'invitation de `from` (`INVITE_ACCEPT`, `INVITE_DECLINE`,
    /// `INVITE_IGNORE`) : elle est retirée ; refusée, `from` en est prévenu
    /// (`Response::InviteDeclined`, gardé pour lui s'il n'est pas en ligne) ; ignorée, il n'en
    /// sait rien. Accepter ne fait pas entrer dans le monde (`Join` ensuite). Réponse :
    /// `Response::Friends`.
    InviteReply {
        from: String,
        reply: u8,
    },
    /// (v231) Statut vu par ses amis : `hidden` (invisible) : hors ligne pour eux, et pas
    /// d'invitations.
    Presence {
        hidden: bool,
    },
    /// (v231) Refuse la demande d'ami de `pseudo` (on est retiré de sa liste). Réponse :
    /// `Response::Friends`.
    FriendDecline {
        pseudo: String,
    },
    /// (v240) Défi pour se connecter par une clé d'accès (`Response::PasskeyChallenge`).
    PasskeyChallenge,
    /// (v240) Connexion par une clé d'accès (`crate::passkey`) : la clé `id` a signé les
    /// données de l'authentificateur et celles du client pour le dernier défi donné. Réponse :
    /// `Response::PasskeyOk` : le coffre de cette clé (les clés du compte, comme si le mot de
    /// passe avait été tapé) et un jeton d'appareil de confiance (pas de 2FA : la clé vérifie
    /// déjà l'utilisateur, visage, empreinte ou code) ; le jeu se connecte ensuite avec eux
    /// (`Login`).
    PasskeyLogin {
        pseudo: String,
        id: Vec<u8>,
        authenticator_data: Vec<u8>,
        signature: Vec<u8>,
        hw: Vec<[u8; 32]>,
    },
    /// (v240) Compte connecté : nouvelle clé d'accès (données de l'authentificateur de sa
    /// création, coffre chiffré par la clé gardée dans son identifiant d'utilisateur, nom).
    /// Réponse : `Response::Passkeys`.
    PasskeyAdd {
        id: Vec<u8>,
        authenticator_data: Vec<u8>,
        vault: Vec<u8>,
        name: String,
    },
    /// (v240) Compte connecté : ses clés d'accès (`Response::Passkeys`).
    PasskeyList,
    /// (v240) Compte connecté : retire cette clé d'accès (`Response::Passkeys`).
    PasskeyRemove {
        id: Vec<u8>,
    },
    /// (v244) Foudre de Zeus légendaire d'un serveur de construction, tenue par le relais du
    /// monde : `act` (`ZEUS_…`), demande `seq` du jeu. `chunk` : où vise le coup
    /// (`ZEUS_SKY`, `ZEUS_STRIKE`, `ZEUS_ARC`). `seed` : graine du monde (`ZEUS_SYNC` du
    /// créateur du monde : le relais en tire les éclairs des nuages qui la chargent).
    /// `charges` : ses charges en solo (`ZEUS_HOLD`). Réponse : `Response::Done` ; ce qu'en
    /// dit le relais arrive par `Response::Zeus` (poussé).
    Zeus {
        seq: u32,
        act: u8,
        chunk: [i32; 2],
        seed: u32,
        charges: u8,
    },
    /// Voie rapide (`crate::fast`) : ce jeu peut servir de passeur. `port` : son port UDP ;
    /// `external` : l'adresse publique (IPv4, port) que sa box lui a donnée en ouvrant ce
    /// port, si elle l'a fait (sinon le relais essaie l'adresse d'où vient la connexion,
    /// avec `port`). Le relais vérifie en y envoyant une sonde UDP, à laquelle le jeu
    /// répond par `PasseurEcho` : seul un passeur vérifié reçoit des routes.
    PasseurOffer {
        port: u16,
        external: Option<([u8; 4], u16)>,
    },
    /// La sonde UDP du relais est arrivée (même numéro) : le port est joignable.
    PasseurEcho {
        nonce: u64,
    },
    /// Ce jeu ne sert plus de passeur.
    PasseurOff,
    /// Hôte d'une partie FPS : demande des passeurs pour ses joueurs, groupés par équipe
    /// (un passeur ne porte qu'une équipe par partie). Refaite à chaque changement (début
    /// de partie, joueur arrivé ou parti, nouvel hôte) : tout est redonné (`FastHost` à
    /// l'hôte, `FastGuest` à chaque joueur), avec des routes et des clés neuves.
    FastWant {
        groups: Vec<Vec<u64>>,
    },
    /// (v274) Hôte d'une partie FPS : le passeur numéro `via` de la route du joueur `peer`
    /// est muet ou nettement plus lent que l'autre (aller-retour mesuré de bout en bout).
    /// Le relais l'écarte de cette partie et refait l'attribution avec un autre.
    FastBad {
        peer: u64,
        via: u8,
    },
    /// (v285) Construction, dans une foule : une position de plus, pour les seuls voisins
    /// les plus proches (3 : `POS_CLOSE_TO` côté relais). Avec elles, ces voisins voient le
    /// joueur 256 fois par seconde ; les autres continuent de recevoir les `Nearby`, au
    /// rythme d'avant.
    NearbyClose {
        chunk: [i32; 2],
        data: Vec<u8>,
    },
    /// (v301) Ce jeu ouvre, ou garde ouvert, un tunnel iroh vers le relais du nœud `node`
    /// (région, province, relais de secours, hébergés par d'autres joueurs) : le relais du
    /// monde lui donne une route par des passeurs (`Response::TunnelWay`, à lui et à
    /// l'hôte du nœud), s'il en a. Refaite toutes les 30 s tant que le tunnel sert : une
    /// route qu'on ne redemande plus est reprise. Sans réponse : le tunnel passe, comme
    /// avant, par les serveurs relais d'iroh.
    TunnelWant {
        node: [u8; 32],
        /// (v329) L'adresse relayée du nœud qui ouvre le tunnel, chez un serveur TURN (IPv4,
        /// port), s'il en a une : avec celle de l'hôte, la route a un saut par TURN.
        turn: Option<([u8; 4], u16)>,
    },
    /// (v304) D'un bout du tunnel de la route `route` : plus rien n'y passe depuis
    /// quelques secondes. Le relais écarte ses passeurs pour ce tunnel et en donne
    /// d'autres, sur la même route.
    TunnelBad {
        route: u64,
    },
    /// (v307) Lignes du journal réseau d'un joueur qui a accepté de les partager (voir
    /// `crate::netlog`), au relais qui a dit les recevoir (`Response::NetLogWanted`).
    /// Ni pseudo, ni adresse, ni nœud dans ces lignes.
    NetLog {
        lines: Vec<String>,
    },
    /// (v307) Pendant une partie FPS : ce joueur signale la carte (elle n'a rien d'une
    /// carte FPS, ou elle est faite pour gonfler un classement). Une fois par compte et
    /// par carte ; voir `maps::Store::rankable` côté relais.
    MapReport,
    /// (v311) Le créateur d'un monde de construction, qui y est, le supprime : tous ses
    /// joueurs en sortent, le relais oublie ses réglages (OP, bannis, liste blanche,
    /// positions) et il quitte la liste des mondes. Si le compte a la double
    /// authentification, `code` doit en être un code valable (sinon `WrongTotp`) ; sinon
    /// le jeu fait confirmer d'un clic avant d'envoyer. Les copies enregistrées sur les PC
    /// ne sont pas touchées.
    DeleteWorld {
        code: Option<u32>,
    },
    /// (v315) La suite du classement mondial, à partir du rang `from` (compté de zéro) :
    /// `RANK_PAGE` lignes au plus (réponse `Leaderboard`). Le classement n'est plus coupé
    /// aux 50 premiers : le jeu demande la page suivante quand on approche de la fin.
    LeaderboardFrom {
        from: u32,
    },
    /// (v329) L'adresse relayée du nœud iroh `node` de ce jeu chez un serveur TURN (rien :
    /// il n'en a plus). Dite à chaque relais quand elle change et à chaque connexion : le
    /// relais en fait un saut des routes vers ce nœud quand le joueur en a une aussi.
    TurnAt {
        node: [u8; 32],
        turn: Option<([u8; 4], u16)>,
    },
    /// (v333) Le lien de ce jeu avec ce relais passe (ou ne passe plus) par un serveur TURN.
    /// Dit à chaque connexion et quand cela change. Le relais ne relie directement par TURN
    /// des voisins d'un monde de construction (`Response::NearWay`) que si leurs liens avec
    /// lui y passent déjà : sinon ce qu'il leur remet ne coûte rien au quota du serveur.
    LinkTurn {
        on: bool,
    },
    /// (v340) Certifier une carte FPS (`on`), ou lui retirer sa certification : une carte
    /// certifiée passe en tête de la liste des cartes de tous les joueurs, avant les plus
    /// jouées. Seul le compte `CERTIFIER` le peut (`can_certify`), et seulement pour une carte
    /// de la liste FPS du relais. Réponse : `Done`.
    MapCertify {
        sig: [u8; 32],
        on: bool,
    },
    /// (v345) Un compte qui déménage vers ce relais (un relais officiel), avec sa double
    /// authentification : comme `Register` (même clé, même preuve de mot de passe, même
    /// coffre, preuve de travail), plus le secret 2FA que garde le relais d'où il vient, un
    /// code de ce secret (vérifié : pas de compte créé avec une 2FA à laquelle son
    /// propriétaire ne sait pas répondre), et ses appareils de confiance. Le jeu ne l'envoie
    /// qu'à un relais officiel. Réponse : `Moved`.
    AccountMove {
        pseudo: String,
        pubkey: [u8; 32],
        auth: [u8; 32],
        vault: Vec<u8>,
        pow: u64,
        totp: Vec<u8>,
        code: u32,
        devices: Vec<[u8; 32]>,
    },
    /// (v345) Compte connecté, arrivé ici sans sa double authentification (recopié avec son
    /// coffre) : la lui rendre, avec le secret du relais d'où il vient et un code de ce
    /// secret, et ses appareils de confiance. Réponse : `TotpOn` (aussi s'il l'avait déjà).
    AccountTotp {
        totp: Vec<u8>,
        code: u32,
        devices: Vec<[u8; 32]>,
    },
    /// (v350) Réveille un monde endormi depuis la copie qu'en garde le relais
    /// (`RELAY_LEVEL`), sans copie sur ce PC : `Response::Joined`, comme pour le rejoindre.
    /// Seulement à un relais qui a dit son niveau (un relais d'avant fermerait la connexion).
    WakeKept {
        world: String,
    },
    /// (v352) Où prendre une carte : `Response::MapSources`, les machines qui l'ont (relais
    /// de niveau `MAP_SOURCES_LEVEL`). La carte est prise chez elles par iroh-blobs
    /// (`minelib_p2p::cartes`) ; `MapGet` reste le dernier recours.
    MapWhere {
        sig: [u8; 32],
    },
    /// (v352) Les cartes que ce jeu (ou ce passeur) garde et sert, par son nœud iroh `node`
    /// (le relais le vérifie : c'est celui de la connexion), et celles qu'il n'a plus
    /// (`gone`). Sans réponse.
    MapHave {
        node: [u8; 32],
        maps: Vec<MapHeld>,
        gone: Vec<[u8; 32]>,
    },
    /// (v352) Passeur qui a `room` octets libres : les cartes que peu de machines gardent,
    /// à prendre pour les servir aussi. Réponse : `Response::MapsToKeep`.
    MapsToKeep {
        room: u64,
    },
    /// Un morceau de la carte telle que le relais la garde (`Response::MapPart`) : en
    /// écriture compacte (`compact::MAP_PACKED`) s'il l'a ainsi, sinon comme `MapGet`.
    /// Seulement à un relais de niveau `MAP_PACKED_LEVEL` (un relais d'avant fermerait la
    /// connexion). `total` peut changer d'un morceau à l'autre (le relais vient de la
    /// réécrire) : le jeu reprend alors du début.
    MapGetPacked {
        sig: [u8; 32],
        offset: u64,
    },
    /// (Dépôt) Range un objet scellé chez ce relais, qui le posera aussi dehors : un
    /// événement signé (`depot::evenement`), et une marque de son contenu que seul le
    /// déposant sait calculer (même marque : rien n'est refait avant sept jours). Compte
    /// connecté. Seulement à un relais de niveau `DEPOT_LEVEL`. Réponse : `Response::Done`.
    DepotPut {
        evenement: String,
        marque: [u8; 8],
    },
    /// (Dépôt) Les objets gardés à cette adresse (`Response::Depot`, vide s'il n'y en a
    /// pas : le relais les cherche alors dehors, redemander quelques secondes plus tard).
    /// Permis avant la connexion : c'est par là qu'un compte que ce relais ne connaît pas
    /// retrouve sa sauvegarde.
    DepotGet {
        adresse: [u8; 32],
    },
    /// (Dépôt) Efface ce que ce compte a rangé à cette adresse sur ce relais. `effacement` :
    /// la demande d'effacement pour les gardiens du dehors (`nostr::deletion`), signée par
    /// la clé qui a signé l'objet, que le relais leur porte ; vide : il s'y efface seul à sa
    /// date de fin.
    DepotForget {
        adresse: [u8; 32],
        effacement: String,
    },
    /// (Propriétaire) Un acte du propriétaire du jeu (`OwnerAct`, en postcard), signé par une
    /// de ses clés (`key`, une de `owner_keys`) : `sig` signe `owner_signed(acte)`. Permis
    /// sans compte connecté : le jeu l'envoie par une connexion à part, qui ne se connecte à
    /// aucun compte. Réponse : `Done`, `ServerAdmin` (un texte) ou `Error`.
    Owner {
        key: [u8; 32],
        acte: Vec<u8>,
        sig: Vec<u8>,
    },
    /// (Secours) Compte connecté, avec la double authentification : sa clé de secours est
    /// désormais celle dont `key` est la clé publique (tirée de la clé de secours, que le
    /// relais ne voit jamais), et sa sauvegarde de secours est rangée au dépôt à `adresse`.
    /// L'ancienne clé ne vaut plus. `code` : un code de la double authentification ; sans,
    /// seulement dans les dix minutes qui suivent son activation sur cette connexion.
    /// Réponse : `Recovery`, avec l'adresse de la sauvegarde d'avant (à effacer).
    RecoverySet {
        key: [u8; 32],
        adresse: [u8; 32],
        code: Option<u32>,
    },
    /// (Secours) Compte connecté, double authentification retirée : il n'a plus de clé de
    /// secours. Réponse : `Recovery`.
    RecoveryClear,
    /// (Secours) Le compte `pseudo`, qui existe ici et y a une clé de secours, prend un
    /// nouveau mot de passe (`auth`, `vault`, comme `Register`), prouvé par sa clé de secours
    /// (`proof` signe `recovery_signed`, avec `when` à dix minutes près). Sa double
    /// authentification, ses appareils de confiance et sa clé de secours lui sont retirés :
    /// elle ne sert qu'une fois. Permis sans compte connecté. Réponse : `Recovered`.
    AccountRecover {
        pseudo: String,
        auth: [u8; 32],
        vault: Vec<u8>,
        when: u64,
        proof: Vec<u8>,
    },
    /// (v432) Réveille un monde endormi, au besoin depuis sa copie gardée chez les gardiens du
    /// dépôt (`WORLDS_STORED_LEVEL`) : `home`, la clé du relais qui garde le monde (zéro : ce
    /// relais), `world`, sa clé. Le relais le cherche, vérifie qu'il n'est pas ouvert ailleurs,
    /// puis le rouvre comme `WakeKept`. Réponses : `Fetching` tant qu'il n'est pas prêt (le
    /// jeu redemande), `Joined`, ou `Error`. Seulement à un relais de ce niveau.
    WakeStored {
        home: [u8; 32],
        world: String,
    },
    /// (v432) Entre relais : la clé publique (Ed25519) avec laquelle ce relais signe ce qu'il
    /// range au dépôt (les copies de ses mondes). Réponse : `RelaySign`. Permis sans compte
    /// connecté ; demandée en dernier sur sa connexion (un relais d'avant la ferme).
    RelaySign,
    /// (v434) Le jeu demande à son relais les parties (`kind` 0) ou les mondes (1) à liste
    /// d'invités des autres relais où ce compte peut entrer (invité, OP ou créateur). `sig` :
    /// la signature, par la clé du compte, de `invite_proof(pseudo, at)` ; le relais la porte
    /// aux autres relais (`PeerGuestServers`), qui la vérifient. Réponse : `GuestServers`.
    /// Connecté seulement, à un relais de niveau `GUEST_LISTS_LEVEL`.
    GuestServers {
        kind: u8,
        at: u64,
        sig: Vec<u8>,
    },
    /// (v434) Entre relais : les parties ou mondes à liste d'invités de ce relais où `pseudo`
    /// peut entrer, s'il prouve être ce compte (`sig`, comme dans `GuestServers`). Réponse :
    /// `GuestServers` (vide si la preuve ne tient pas). Permis sans compte connecté ; seul sur
    /// sa connexion (un relais d'avant la ferme).
    PeerGuestServers {
        kind: u8,
        pseudo: String,
        at: u64,
        sig: Vec<u8>,
    },
    /// (v442) L'état des mondes de ce relais dont ce compte est le créateur ou un OP : fermé
    /// (liste d'invités) ou public, gardé au dépôt ou non. Réponse : `WorldStates`. Connecté
    /// seulement, à un relais de niveau `WORLD_LISTS_LEVEL`.
    WorldStates,
    /// (v442) Les mondes publics des relais que ce relais connaît et qui ne répondent pas, lus
    /// dans la liste que chacun pose au dépôt (`depot::ANNUAIRE`, signée par lui). Réponse :
    /// `StoredServers`. Connecté seulement, à un relais de niveau `WORLD_LISTS_LEVEL`.
    StoredServers,
    /// (v446) File commune : entrée d'un visiteur dans la partie FPS `room` qui attend des
    /// joueurs sur ce relais (un avis `depot::ATTENTE` l'y envoie). Ni mot de passe, ni preuve
    /// de mot de passe, ni coffre : le compte se prouve par sa clé (`key`), et le relais n'en
    /// garde rien. `pow` : la preuve de travail du pseudo et de la clé, comme à l'inscription
    /// (`Hello::pow_bits`) ; `hw` : les empreintes de la machine, comme à la connexion.
    /// Réponse : `TakeoverChallenge`, puis `VisitorProve`. Avant toute connexion, à un relais
    /// de niveau `COMMON_QUEUE_LEVEL`.
    VisitorLogin {
        pseudo: String,
        key: [u8; 32],
        hw: Vec<[u8; 32]>,
        pow: u64,
        room: u64,
        map_sig: [u8; 32],
    },
    /// (v446) Suite de `VisitorLogin` : la signature de `visitor_proof` par la clé du compte.
    /// `avoid` : les joueurs que ce compte a signalés (`AVOIDS_MAX` au plus), pour ne pas
    /// retomber dessus, chacun par son empreinte courte (`avoid_mark`, tirée du défi) : jamais
    /// la liste en clair. Le visiteur entre dans la partie si elle l'accepte (les règles de la
    /// recherche d'une partie : personne qu'il a signalé ou qui l'a signalé, confiance proche,
    /// place libre) : `Response::Joined`. Sinon un refus, et il n'est pas connecté. Un
    /// visiteur ne peut que jouer cette partie.
    VisitorProve {
        signature: Vec<u8>,
        avoid: Vec<u32>,
    },
    /// (v446) Les joueurs que ce compte a signalés, tels que son jeu les garde (un signalement
    /// fait sur un autre relais n'est connu que de ce relais-là) : ce relais les ajoute aux
    /// siens, pour la recherche d'une partie seulement (rien ne change à leur réputation).
    /// Réponse : `Avoids`, la liste complète. Connecté seulement (pas en visiteur), à un
    /// relais de niveau `COMMON_QUEUE_LEVEL` : le relais de son compte.
    Avoids {
        list: Vec<String>,
    },
    /// (v446) Entre relais : la partie FPS `room` attend-elle toujours des joueurs sur cette
    /// carte ? Un relais le demande avant d'y envoyer ses joueurs (l'avis lu au dépôt peut
    /// être périmé, ou faux : n'importe qui peut en écrire un). Réponse : `WaitingRoom`. Avant
    /// toute connexion, à un relais de niveau `COMMON_QUEUE_LEVEL`.
    WaitingRoom {
        room: u64,
        map_sig: [u8; 32],
    },
    /// (v446) File commune : le jeu dit au relais de son compte que la partie du relais
    /// `relay`, où ce relais venait de l'envoyer, ne l'a pas pris (refusé, ou relais
    /// injoignable). Ce relais-là ne lui est plus proposé pendant un moment. Réponse : `Done`.
    /// Connecté seulement (pas en visiteur), à un relais de niveau `COMMON_QUEUE_LEVEL`.
    VisitFailed {
        relay: [u8; 32],
    },
    /// (v449) Liaison directe ami par ami. Un joueur connecté à ce relais (pas en visiteur,
    /// pas depuis ce PC) dit s'il accepte une liaison directe avec `owner`, le compte qui
    /// joue sur le PC du relais : `node` est l'identifiant du nœud à part de son jeu pour
    /// cet essai (`minelib_p2p::Node::start_friends`), ou rien (il ne l'accepte plus : son
    /// nœud est oublié). Sans nom de propriétaire, il demande seulement où on en est, et rien
    /// ne change. Réponse : `DirectLink`. Le relais ne donne le nœud
    /// à part de son propriétaire que si celui-ci a dit oui pour ce joueur, qu'ils sont amis
    /// dans les deux sens, et que `owner` est bien son propriétaire. À un relais de niveau
    /// `DIRECT_FRIENDS_LEVEL`.
    DirectLink {
        owner: String,
        node: Option<[u8; 32]>,
    },
    /// (v505) La famille de ce jeu pour le FPS en ligne (`FAMILLE_*` : avec quoi il vise),
    /// dite quand elle change et juste avant une recherche ; d'un visiteur de la file commune,
    /// juste avant d'entrer (une partie d'une autre famille ne le prend pas). Sans réponse. À
    /// un relais de niveau `FAMILLE_LEVEL`.
    Famille {
        famille: u8,
    },
    /// (v522) Connexion à un relais dont la copie du compte n'a pas sa double authentification
    /// (`ErrorCode::TotpElsewhere`) : comme `Login`, avec le secret de la double authentification
    /// du compte (`totp`) et un code tiré de lui (`code`), et ses appareils de confiance. Le
    /// relais vérifie la preuve de mot de passe, que l'empreinte du secret est celle de l'avis du
    /// compte au dépôt (personne d'autre ne connaît ce secret), puis le code ; il garde la double
    /// authentification et répond comme à `Login` (`Vault`, avec un jeton d'appareil de
    /// confiance). À un relais qui a répondu `TotpElsewhere`.
    TotpBring {
        pseudo: String,
        auth: [u8; 32],
        hw: Vec<[u8; 32]>,
        totp: Vec<u8>,
        code: u32,
        devices: Vec<[u8; 32]>,
    },
    /// (v522) L'avis de double authentification du compte `pseudo` (`depot::DOUBLE`, un événement
    /// en JSON), signé par lui, rangé par ce relais sans être connecté : le jeu d'un compte
    /// retrouvé par sa clé de secours sur un relais qui ne le connaissait pas y retire ainsi la
    /// double authentification avant d'entrer. Seulement l'avis de ce compte. Réponse : `Done`.
    /// À un relais de niveau `DOUBLE_LEVEL`.
    DoubleAvis {
        pseudo: String,
        evenement: String,
    },
    /// (v525) Le jeu d'un appareil qui tient aussi un relais (un téléphone, un autre PC) : la clé
    /// de signature (Ed25519) de ce relais-là, `sign`, sur une connexion dont la poignée de main
    /// prouve sa clé de canal (la clé statique du côté qui appelle, Noise XX :
    /// `Channel::connect_as`). Le relais appelé la retient (comme celle d'un relais fédéré) et
    /// répond par la sienne (`RelaySign`) : chacun lit ensuite au dépôt ce que l'autre y pose
    /// (copies des mondes, baux), même éteint. Permis sans compte, une fois par connexion, peu
    /// par heure. Un relais d'avant ne la connaît pas (la connexion échoue : rien n'est appris).
    RelaySignSwap {
        sign: [u8; 32],
    },
}

/// (v446) Ce que signe la clé d'un compte pour entrer en visiteur dans une partie en attente
/// (`Request::VisitorProve`) : le relais à qui il parle (sa clé de canal, celle que le canal
/// chiffré a vérifiée), son pseudo (en minuscules), la partie et le défi du relais. Une
/// signature faite pour un relais ne vaut pour aucun autre : un relais ne peut pas la rejouer
/// ailleurs.
pub fn visitor_proof(relay: &[u8; 32], pseudo: &str, room: u64, challenge: &[u8; 32]) -> Vec<u8> {
    let mut m = b"minelib/visiteur/v1\0".to_vec();
    m.extend_from_slice(relay);
    m.extend_from_slice(pseudo.to_ascii_lowercase().as_bytes());
    m.push(0);
    m.extend_from_slice(&room.to_le_bytes());
    m.extend_from_slice(challenge);
    m
}

/// (v434) Ce que signe la clé d'un compte pour voir les mondes à liste d'invités des autres
/// relais où il peut entrer (`Request::GuestServers`) : son pseudo (en minuscules) et l'heure
/// (secondes). Une preuve vaut dix minutes.
pub fn invite_proof(pseudo: &str, at: u64) -> Vec<u8> {
    let mut m = b"minelib/invites/v1\0".to_vec();
    m.extend_from_slice(pseudo.to_ascii_lowercase().as_bytes());
    m.push(0);
    m.extend_from_slice(&at.to_le_bytes());
    m
}

/// (v434) Durée d'une preuve de `invite_proof` (secondes, dans les deux sens).
pub const INVITE_PROOF_S: u64 = 600;

/// (v352) Une carte gardée par une machine : sa signature, son empreinte BLAKE3 (celle
/// d'iroh-blobs) et sa taille.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MapHeld {
    pub sig: [u8; 32],
    pub hash: [u8; 32],
    pub size: u64,
}

/// (v352) Où prendre une carte : les nœuds iroh des machines qui l'ont, le relais en
/// dernier (il garde sa copie en dernier recours).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct MapSource {
    pub map: MapHeld,
    pub nodes: Vec<[u8; 32]>,
}

/// (v352) Cartes au plus par `Request::MapHave` (une trame fait 65 535 octets au plus).
pub const MAP_HAVE_PART: usize = 600;

/// (v244) `Request::Zeus` : où en est l'éclair du serveur (rien ne change ; le créateur du
/// monde y joint la graine).
pub const ZEUS_SYNC: u8 = 0;
/// Le prendre dans le menu créatif ou par `/give` (une seule fois par serveur ; en
/// créatif d'après le relais).
pub const ZEUS_CLAIM: u8 = 1;
/// Un coup vers le ciel : deux font une charge.
pub const ZEUS_SKY: u8 = 2;
/// La foudre chargée, du ciel sur ce qu'on vise : une charge de moins.
pub const ZEUS_STRIKE: u8 = 3;
/// Le petit éclair sans charge, de sa pointe.
pub const ZEUS_ARC: u8 = 4;
/// Le créateur du monde l'a déjà, de son monde en solo (le serveur n'en a pas encore).
pub const ZEUS_HOLD: u8 = 5;
/// (Poussé par le relais seulement) l'orage vient de la charger ((v282) une charge toutes les
/// 10 secondes ; avant, un éclair des nuages passé au-dessus de celui qui la porte).
pub const ZEUS_CLOUD: u8 = 6;
/// (v247) La rendre au menu créatif (supprimée en créatif : « la supprimer depuis le créatif la
/// remet dans l'inventaire créatif ») : personne ne l'a plus, ses charges restent avec elle.
pub const ZEUS_RETURN: u8 = 7;

/// (v244) Réponses du relais (`Response::Zeus::why`).
pub const ZEUS_OK: u8 = 0;
/// Déjà prise par quelqu'un (`holder`).
pub const ZEUS_TAKEN: u8 = 1;
/// Pas en créatif (le catalogue et `/give` sont pour le mode créatif).
pub const ZEUS_NOT_CREATIVE: u8 = 2;
/// Ce n'est pas lui qui l'a.
pub const ZEUS_NOT_HOLDER: u8 = 3;
/// Pas de charge pour la foudre du ciel.
pub const ZEUS_EMPTY: u8 = 4;
/// Trop de coups à la suite, monde en pause, demande absurde.
pub const ZEUS_BUSY: u8 = 5;

/// (v244) Charges de la Foudre de Zeus au plus, et coups vers le ciel pour une charge
/// (règles de Viendax : `claude/foudre-de-zeus.md`).
pub const ZEUS_MAX_CHARGES: u8 = 10;
pub const ZEUS_SKY_HITS: u8 = 2;

/// (v244) Durée de vie d'un laissez-passer de la Foudre de Zeus (`Response::Zeus::permit`),
/// en secondes : l'arbitre du chunk visé le refuse ensuite.
pub const ZEUS_PERMIT_S: u64 = 10;

/// (v244) Ce que signe le relais du monde pour laisser passer un coup de la Foudre de Zeus
/// (`BuildMsg::ZeusAsk`) chez l'arbitre du chunk visé (lui, ou le relais d'une province, qui
/// connaît sa clé) : le monde, le joueur, sa demande, la sorte de coup, le chunk, la fin.
pub fn zeus_permit_msg(
    room: u64,
    pseudo: &str,
    seq: u32,
    act: u8,
    chunk: [i32; 2],
    expires: u64,
) -> Vec<u8> {
    let mut m = b"minelib/foudre/v244".to_vec();
    m.extend_from_slice(&room.to_le_bytes());
    m.extend_from_slice(pseudo.to_ascii_lowercase().as_bytes());
    m.push(0);
    m.extend_from_slice(&seq.to_le_bytes());
    m.push(act);
    m.extend_from_slice(&chunk[0].to_le_bytes());
    m.extend_from_slice(&chunk[1].to_le_bytes());
    m.extend_from_slice(&expires.to_le_bytes());
    m
}

impl Request {
    /// Envoi sans réponse attendue (données de jeu).
    pub fn is_oneway(&self) -> bool {
        matches!(
            self,
            Request::ToHost { .. }
                | Request::Famille { .. }
                | Request::StandbyReady { .. }
                | Request::Lease { .. }
                | Request::Resign { .. }
                | Request::WitnessBeat { .. }
                | Request::SetBackup { .. }
                | Request::GarantAvailable { .. }
                | Request::GarantReady
                | Request::Conflict { .. }
                | Request::Vote { .. }
                | Request::Verdict { .. }
                | Request::Voice { .. }
                | Request::ToPeer { .. }
                | Request::Broadcast { .. }
                | Request::Position { .. }
                | Request::PeerNearby { .. }
                | Request::PeerAsk { .. }
                | Request::PeerBatch { .. }
                | Request::PeerReject { .. }
                | Request::PeerResend { .. }
                | Request::ToZone { .. }
                | Request::Nearby { .. }
                | Request::Archive { .. }
                | Request::Ack { .. }
                | Request::Accuse { .. }
                | Request::Handover { .. }
                | Request::ShardReady { .. }
                | Request::Rtt { .. }
                | Request::Echo { .. }
                | Request::PasseurOffer { .. }
                | Request::PasseurEcho { .. }
                | Request::PasseurOff
                | Request::FastWant { .. }
                | Request::FastBad { .. }
                | Request::NearbyClose { .. }
                | Request::TunnelWant { .. }
                | Request::TunnelBad { .. }
                | Request::TurnAt { .. }
                | Request::LinkTurn { .. }
                | Request::NetLog { .. }
                | Request::MapReport
                | Request::BulkEdit { .. }
                | Request::Served { .. }
                | Request::CheatFound { .. }
                | Request::Audited { .. }
                | Request::Spot { .. }
                | Request::VoiceTo { .. }
                | Request::PeerVoice { .. }
                | Request::ProvinceLease { .. }
                | Request::ProvinceArchive { .. }
                | Request::ProvinceShards { .. }
                | Request::ProvinceRelease { .. }
                | Request::ProvinceBag { .. }
                | Request::ProvinceBagBack { .. }
                | Request::ProvinceStandbyReady { .. }
                | Request::ProvinceCopied { .. }
        )
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    /// Version du jeu trop ancienne ou trop récente.
    Protocol,
    BadPseudo,
    BadPassword,
    PseudoTaken,
    BadProofOfWork,
    /// Pseudo inconnu ou mot de passe faux (indistinguables, exprès).
    WrongCredentials,
    WrongTotp,
    /// Trop d'essais : attendre (secondes dans le message).
    TooManyAttempts,
    NotLoggedIn,
    Banned,
    Internal,
    /// Refus expliqué par le message.
    Refused,
    /// (v522) Ce compte a la double authentification (son avis au dépôt, `depot::DOUBLE`), et
    /// la copie qu'en garde ce relais ne l'a pas, ou plus la bonne : le jeu l'apporte, avec un
    /// code (`Request::TotpBring`). Le message : l'empreinte attendue du secret
    /// (`depot::double_empreinte`), en hexadécimal. Seulement aux jeux qui ont dit la connaître
    /// (`HELLO_KNOWS_DOUBLE`) ; aux autres, `Refused`, avec une phrase.
    TotpElsewhere,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ServerEntry {
    pub id: u64,
    pub host: String,
    pub name: String,
    pub map: String,
    pub players: u32,
    pub max_players: u32,
    pub region: String,
    /// Partie d'un autre relais (relais fédérés) : son nœud, sa clé et, s'il en donne une,
    /// son adresse directe. Tout à zéro et vide : une partie de ce relais.
    pub relay_node: [u8; 32],
    pub relay_key: [u8; 32],
    pub relay_addr: String,
    /// (v311) Mondes de construction : plus grand nombre de joueurs présents en même
    /// temps, dernière activité et première ouverture (secondes depuis 1970 ; 0 : inconnu).
    pub peak: u32,
    pub active: u64,
    pub opened: u64,
    /// (v311) Monde endormi : son dernier joueur est parti, on n'y entre pas tant que
    /// celui qui en garde le dernier état (`keeper`), ou son créateur, ne l'a pas rouvert.
    pub asleep: bool,
    pub keeper: String,
    /// (v325) Clé du monde de construction (de quoi réveiller ce monde-là s'il dort), et
    /// son créateur (ses propres mondes en tête de la liste).
    pub world: String,
    pub creator: String,
}

impl ServerEntry {
    /// La partie est-elle sur un autre relais que celui qui a donné la liste ?
    pub fn elsewhere(&self) -> bool {
        self.relay_key != [0; 32]
    }
}

/// Ligne du classement (statistiques façon CS).
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct RankEntry {
    pub rank: u32,
    pub pseudo: String,
    pub elo: i32,
    pub matches: u32,
    pub wins: u32,
    pub losses: u32,
    pub ties: u32,
    pub kills: u32,
    pub deaths: u32,
    pub assists: u32,
    pub headshots: u32,
    pub damage: u64,
    pub rounds: u32,
    pub mvps: u32,
}

/// Carte FPS connue du relais.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct MapEntry {
    pub sig: [u8; 32],
    pub name: String,
    pub author: String,
    pub size: u64,
    /// Parties jouées dessus.
    pub plays: u32,
    /// Joueurs en attente d'une partie sur cette carte.
    pub waiting: u32,
    /// Le relais a la carte complète (téléchargeable).
    pub stored: bool,
    /// Joueurs d'une partie sur cette carte (10 : 5 contre 5, la seule classée).
    pub players: u8,
    /// (v340) Certifiée par le compte `CERTIFIER` (`Request::MapCertify`) : en tête de la
    /// liste.
    pub certified: bool,
}

/// (v340) Le seul compte qui certifiait les cartes FPS (`Request::MapCertify`) : celui de
/// Viendax. (Propriétaire) Seulement tant qu'aucune clé du propriétaire n'est inscrite
/// (`OWNER_KEYS`) : un pseudo se prend sur tout relais où il est libre.
pub const CERTIFIER: &str = "Fox";

/// (Propriétaire) Les clés publiques du propriétaire du jeu (Viendax) : des clés Ed25519 à
/// part de tout compte, créées sur ses PC (`/fps proprio`) et gardées là, liées à la machine.
/// Elles signent ses actes (`OwnerAct`) : certifier une carte FPS, donner le droit de
/// certifier (`depot::DROITS`), inviter des passeurs de confiance. Un relais vérifie la
/// signature, pas un pseudo. Le jeu envoie ces actes par une connexion à part, où aucun compte
/// ne se connecte : le relais ne voit pas quel compte les envoie, et les autres joueurs rien.
/// Plusieurs clés : une par PC (une machine perdue n'emporte pas tout).
/// Vide : aucune clé inscrite, le propriétaire est encore reconnu à son pseudo (`CERTIFIER`).
/// (v469) La clé du portable de Viendax : créée par le jeu tout seul (v464, `tend_owner`) le
/// 7 décembre 2026 à 2 h 08, en « Fox » sur le relais de ce PC, et lue dans le fichier où il
/// écrit sa clé publique (`bin\cle-proprietaire.txt`). Sa clé secrète n'a jamais quitté ce PC.
pub const OWNER_KEYS: &[[u8; 32]] = &[[
    0x12, 0x86, 0x06, 0xc1, 0xbf, 0x50, 0x35, 0x09, 0x65, 0xbc, 0x2b, 0x58, 0x52, 0xf5, 0x08, 0x5a, 0x02, 0x4c, 0xb8, 0x88,
    0x8d, 0x00, 0xd0, 0xa3, 0x65, 0x83, 0xe0, 0x75, 0xc2, 0x73, 0x54, 0x3b,
]];

/// (Essais) Clés acceptées en plus de `OWNER_KEYS`, dans ce programme seulement.
static EXTRA_OWNER_KEYS: std::sync::Mutex<Vec<[u8; 32]>> = std::sync::Mutex::new(Vec::new());

/// (Essais) Accepte aussi cette clé comme clé du propriétaire, dans ce programme seulement
/// (un relais d'essai). Ne change rien au repli sur le pseudo (`owner_by_pseudo`).
#[doc(hidden)]
pub fn add_owner_key_for_tests(key: [u8; 32]) {
    let mut v = EXTRA_OWNER_KEYS.lock().unwrap_or_else(|e| e.into_inner());
    if !v.contains(&key) {
        v.push(key);
    }
}

/// (Propriétaire) Les clés du propriétaire que ce programme accepte.
pub fn owner_keys() -> Vec<[u8; 32]> {
    let mut v = OWNER_KEYS.to_vec();
    v.extend(EXTRA_OWNER_KEYS.lock().unwrap_or_else(|e| e.into_inner()).iter().copied());
    v
}

/// (Propriétaire) Une clé du propriétaire ?
pub fn is_owner_key(key: &[u8; 32]) -> bool {
    owner_keys().contains(key)
}

/// (Propriétaire) Aucune clé du propriétaire n'est inscrite dans le jeu : il est encore
/// reconnu à son pseudo (`CERTIFIER`), comme avant.
pub fn owner_by_pseudo() -> bool {
    OWNER_KEYS.is_empty() || BY_PSEUDO_FOR_TESTS.load(std::sync::atomic::Ordering::Relaxed)
}

/// (Essais) Voir `owner_by_pseudo_for_tests`.
static BY_PSEUDO_FOR_TESTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// (v469, essais) Dans ce programme seulement, le propriétaire reconnu à son pseudo
/// (`CERTIFIER`) comme avant l'inscription de sa clé : pour les essais de ce qui ne dépend pas
/// de la clé (inviter des passeurs, la liste des cartes certifiées), et pour celui du passage
/// du pseudo à la clé. Le jeu ne l'appelle jamais.
#[doc(hidden)]
pub fn owner_by_pseudo_for_tests() {
    BY_PSEUDO_FOR_TESTS.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// (Propriétaire) Ce qu'un acte du propriétaire fait faire au relais.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum OwnerWhat {
    /// Certifier une carte FPS de la liste du relais, ou lui retirer sa certification.
    Certify { sig: [u8; 32], on: bool },
    /// Une invitation pour `uses` passeurs de confiance (`SERVER_PASSEUR_INVITE`).
    PasseurInvite { uses: u8 },
    /// La liste des passeurs de confiance (`SERVER_PASSEUR_LIST`).
    PasseurList,
    /// Retirer sa confiance à un passeur (`SERVER_PASSEUR_REMOVE`).
    PasseurRemove { pseudo: String },
    /// Un objet du dépôt signé par cette même clé (`depot::DROITS` : la liste des comptes qui
    /// peuvent certifier), que le relais garde et pose dehors.
    Depot { evenement: String },
}

/// (Propriétaire) Un acte du propriétaire : pour un relais (sa clé `Noise`), à une heure
/// près, une fois.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct OwnerAct {
    /// La clé du relais à qui l'acte est destiné (celle de la connexion) : il ne vaut pas
    /// ailleurs.
    pub relay: [u8; 32],
    /// Quand (secondes depuis 1970) : il ne vaut qu'à `OWNER_ACT_WINDOW_S` près.
    pub when: u64,
    /// Au hasard : un relais ne prend un acte qu'une fois.
    pub nonce: [u8; 16],
    pub what: OwnerWhat,
}

/// (Propriétaire) Écart permis entre l'heure d'un acte et celle du relais.
pub const OWNER_ACT_WINDOW_S: u64 = 600;

/// (Propriétaire) Ce que signe la clé du propriétaire pour un acte (en postcard).
pub fn owner_signed(acte: &[u8]) -> Vec<u8> {
    [b"minelib/proprietaire/acte/v1".as_slice(), acte].concat()
}

/// (Propriétaire) La signature d'un acte est-elle de cette clé du propriétaire ?
pub fn owner_verify(key: &[u8; 32], acte: &[u8], sig: &[u8]) -> bool {
    use ed25519_dalek::Verifier;
    let (Ok(k), Ok(sig)) = (
        ed25519_dalek::VerifyingKey::from_bytes(key),
        ed25519_dalek::Signature::from_slice(sig),
    ) else {
        return false;
    };
    is_owner_key(key) && k.verify(&owner_signed(acte), &sig).is_ok()
}

/// (Secours) Ce que signe la clé de secours d'un compte pour lui donner un nouveau mot de
/// passe (`Request::AccountRecover`) : pour ce relais (sa clé `Noise`), ce compte, ce mot de
/// passe et ce coffre, à cette heure.
pub fn recovery_signed(relay: &[u8; 32], pseudo: &str, auth: &[u8; 32], vault: &[u8], when: u64) -> Vec<u8> {
    use sha2::Digest;
    let mut m = b"minelib/secours/compte/v1".to_vec();
    m.extend_from_slice(relay);
    let p = pseudo.to_lowercase();
    m.extend_from_slice(&(p.len() as u32).to_le_bytes());
    m.extend_from_slice(p.as_bytes());
    m.extend_from_slice(auth);
    m.extend_from_slice(&sha2::Sha256::digest(vault));
    m.extend_from_slice(&when.to_le_bytes());
    m
}

/// (v340) Ce compte peut-il certifier les cartes FPS par son pseudo ? Sans casse, comme les
/// pseudos du registre. (Propriétaire) Seulement tant qu'aucune clé du propriétaire n'est
/// inscrite (`owner_by_pseudo`).
pub fn can_certify(pseudo: &str) -> bool {
    owner_by_pseudo() && pseudo.eq_ignore_ascii_case(CERTIFIER)
}

/// (v346) Ce compte peut-il inviter des passeurs sans joueur (`SERVER_PASSEUR_INVITE`, la
/// liste, les retirer) ? Pour l'instant, celui de Viendax seulement (le même que
/// `CERTIFIER`) : un passeur de confiance voit l'adresse IP d'un bout de chaque route qu'il
/// porte. Demande de Viendax (26 novembre) : « pour l'instant que moi ».
pub fn can_invite_forwarders(pseudo: &str) -> bool {
    can_certify(pseudo)
}

/// Ce qu'un jeu peut offrir comme garant de zones (construction).
#[derive(Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq)]
pub struct GarantCaps {
    /// Cœurs du processeur.
    pub cores: u16,
    /// Images par seconde moyennes.
    pub fps: u16,
    /// Mémoire libre (Mio).
    pub ram_mb: u32,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum Response {
    Hello {
        protocol: u32,
        relay: String,
        /// Difficulté de la preuve de travail demandée à l'inscription (bits à zéro).
        pow_bits: u8,
    },
    /// Compte inscrit au registre (numéro de la ligne).
    Registered {
        index: u64,
    },
    /// Le compte a la double authentification : renvoyer `Login` avec le code.
    NeedTotp,
    /// Clé du compte qui porte ce pseudo sur ce relais (aucune : pseudo libre).
    Whois {
        pubkey: Option<[u8; 32]>,
    },
    /// Coffre chiffré et défi à signer.
    Vault {
        vault: Vec<u8>,
        challenge: [u8; 32],
        /// Après un code 2FA juste : jeton de cet appareil, désormais de confiance.
        device: Option<[u8; 32]>,
    },
    Welcome {
        pseudo: String,
        totp: bool,
    },
    TotpSecret {
        secret: Vec<u8>,
    },
    TotpOn,
    TotpOff,
    Servers {
        list: Vec<ServerEntry>,
    },
    Pong,
    /// (v325) `world` : clé du monde de construction (vide en FPS), pour que le jeu sache
    /// quel monde il garde quand il en est le propriétaire.
    Hosted {
        room: u64,
        world: String,
        /// (v330) La clé de terrain du monde de construction que garde le relais (0 : aucune ;
        /// en FPS, 0) : celui qui réveille un monde dont sa copie ne l'a pas en a besoin.
        terrain: u64,
    },
    /// (v326) Réponse à un nouveau monde quand son créateur en a déjà le nombre permis : pour
    /// l'ouvrir, son plus ancien monde endormi (`world`, nommé `name`) doit être supprimé, ce
    /// que le joueur confirme (`Request::Host::replace`), avec un code si son compte a la
    /// double authentification (`totp`). Rien n'est ouvert ni supprimé.
    WorldLimit {
        world: String,
        name: String,
        totp: bool,
    },
    Joined {
        room: u64,
        host: String,
        map: String,
        map_sig: [u8; 32],
        world: String,
        /// (v330) La clé de terrain du monde de construction (0 : le relais ne la connaît pas,
        /// ou une partie FPS : la carte la porte). Pas dans la carte téléchargée : le jeu la
        /// garde en mémoire le temps de la partie (le terrain en vient), jamais dans ses
        /// fichiers. D'un monde d'avant la v330, c'est sa graine ; d'un monde créé depuis, on
        /// n'en remonte pas à la graine (`minelib_net::graine`).
        terrain: u64,
    },
    Leaderboard {
        list: Vec<RankEntry>,
        me: Option<RankEntry>,
    },
    Friends {
        list: Vec<String>,
        /// En ligne sur ce relais (même ordre que `list`). (v231) Seulement pour un ami qui
        /// nous a ajouté aussi, et qui n'est pas invisible.
        online: Vec<bool>,
        /// (v231) Où ils sont (même ordre ; défaut pour ceux qui sont hors ligne,
        /// `FRIEND_PENDING` pour ceux qui ne nous ont pas ajouté).
        places: Vec<FriendPlace>,
        /// (v231) Demandes d'ami : ceux qui nous ont ajouté et qu'on n'a pas ajoutés.
        requests: Vec<String>,
        /// (v242) Invitations reçues, pas encore répondues (la plus récente d'abord).
        invites: Vec<WorldInvite>,
    },
    /// Skin d'un joueur (vide : aucun ; (v347) `SKIN_LATER` : à redemander plus tard).
    Skin {
        pseudo: String,
        png: Vec<u8>,
    },
    /// Poussé : ce joueur de la partie de construction a changé de skin.
    SkinChanged {
        pseudo: String,
    },
    /// Poussé : invitation dans le lobby de `from`.
    PartyInvite {
        from: String,
    },
    /// Poussé : son lobby (id 0 et liste vide : plus de lobby). Le premier est l'hôte.
    Party {
        id: u64,
        members: Vec<String>,
    },
    /// Poussé : l'hôte du lobby a trouvé une partie, on la rejoint (même équipe).
    PartyGo {
        room: u64,
        map: String,
        map_sig: [u8; 32],
    },
    Maps {
        list: Vec<MapEntry>,
    },
    /// Carte reçue jusqu'à `offset` ; `complete` : le relais l'a entière (vérifiée).
    MapStored {
        offset: u64,
        complete: bool,
    },
    MapPart {
        sig: [u8; 32],
        offset: u64,
        total: u64,
        data: Vec<u8>,
    },
    /// Construction : zones (chunks `x / ZONE`, `z / ZONE`) dont ce jeu devient ou n'est
    /// plus le garant.
    Zones {
        gained: Vec<[i32; 2]>,
        lost: Vec<[i32; 2]>,
    },
    /// Construction : données d'un joueur (pour le garant de la zone, ou d'un garant).
    FromZone {
        peer: u64,
        chunk: [i32; 2],
        data: Vec<u8>,
    },
    Left,
    Done,
    // Messages poussés par le relais à tout moment (pas des réponses).
    PeerJoined {
        peer: u64,
        pseudo: String,
        /// Lobby du joueur (0 : seul) : les joueurs d'un même lobby jouent ensemble.
        party: u64,
    },
    PeerLeft {
        peer: u64,
    },
    /// L'hôte a fermé la partie (ou est parti).
    RoomClosed,
    /// L'hôte est parti : ce jeu devient l'hôte (avec les joueurs restants).
    Promoted {
        members: Vec<(u64, String)>,
        /// L'ancien hôte reste dans la partie (remplacé par un garant) : son numéro.
        old_host: Option<u64>,
    },
    /// Garant indépendant : une partie à servir (`standby` : en attente, vérificateur).
    GarantTask {
        room: u64,
        map_sig: [u8; 32],
        map: String,
        members: Vec<(u64, String)>,
        standby: bool,
    },
    /// À une connexion de garant : héberger le relais d'une région d'un monde (joueur d'une
    /// autre partie, sans lien avec celle-ci). L'historique de la région suit (`FromZone`).
    ShardTask {
        room: u64,
        region: [i32; 2],
        /// (v155) Son propre billet (au nom `#relaisN`, signé par le relais du monde) pour
        /// entrer chez les autres relais de sa région : il ne reçoit plus le secret du monde.
        peer: Vec<u8>,
        peer_expires: u64,
        /// Rang de ce relais dans sa région.
        slot: u16,
        /// Clé du relais du monde (il certifie les clés des joueurs et peut signer à leur
        /// place).
        root: [u8; 32],
        /// Région d'une province confiée à un relais de province (v138) : le relais de
        /// région s'y rattache (jeton d'entrée) au lieu du relais du monde, et l'historique
        /// de la région vient de lui.
        province: Option<ProvinceAt>,
    },
    /// À l'hôte d'un relais de région : tous les relais prêts de sa région (lui compris).
    /// Ils se relient entre eux : une région très peuplée est servie par plusieurs relais.
    /// `sov` : la région est souveraine (voir `crate::sovereign`), son époque en cours.
    ShardPeers {
        region: [i32; 2],
        list: Vec<ShardInfo>,
        sov: Option<Sov>,
    },
    /// À l'hôte principal d'une région souveraine : modifications arrivées au relais du
    /// monde (joueur pas encore relié au relais de la région, modification en masse d'un
    /// OP), signées par lui à la place de leurs auteurs.
    RootEdits {
        region: [i32; 2],
        edits: Vec<crate::sovereign::Edit>,
        /// Certificats des auteurs des modifications signées par eux (v138 : transmises par
        /// un relais de province, qui ne signe pas à leur place).
        certs: Vec<crate::sovereign::Cert>,
    },
    /// Au joueur choisi : héberger le relais de secours du monde `room` (voir
    /// `StandbyInfo`) ; `root` : clé qui signe les certificats des comptes de ce monde.
    StandbyTask {
        room: u64,
        root: [u8; 32],
        info: StandbyInfo,
    },
    /// À l'hôte du relais de secours : une entrée de l'historique du monde, à son rang.
    Replica {
        zone: [i32; 2],
        seq: u64,
        data: Vec<u8>,
    },
    /// À l'hôte du relais de secours : sac d'un joueur en survie, et mode donné par un OP.
    ReplicaBag {
        pseudo: String,
        items: Vec<(u32, u32)>,
        mined: u32,
    },
    ReplicaMode {
        pseudo: String,
        mode: String,
    },
    /// Aux gardiens d'un monde, quatre fois par seconde : battement du relais du monde
    /// (`t` : son heure, à rappeler dans le bail), la liste des gardiens (signée), et où
    /// joindre le relais de secours.
    Beat {
        t: u64,
        committee: crate::guard::Committee,
        standby: Option<StandbyAt>,
        /// Le monde est en pause chez lui (il n'a plus le quorum des témoins) : le relais de
        /// secours peut reprendre avec leurs votes même s'il l'entend encore.
        paused: bool,
    },
    /// Au garant choisi : être témoin du monde `room` (clé des listes et des certificats
    /// de ce relais ; certificat de la clé de son compte, pour entrer chez le relais de
    /// secours).
    WitnessTask {
        room: u64,
        root: [u8; 32],
        cert: crate::sovereign::Cert,
    },
    /// Relais de secours, au témoin qui a une liste plus ancienne que la sienne.
    Committee {
        committee: crate::guard::Committee,
    },
    /// Au relais de secours : le relais du monde s'arrête proprement et ne servira plus
    /// jamais ce monde ; il peut le reprendre tout de suite (`sig` : cet arrêt, signé par
    /// le relais du monde, que les joueurs vérifient).
    Released {
        room: u64,
        sig: Vec<u8>,
    },
    /// Aux joueurs d'un monde qui a des gardiens, deux fois par seconde au moins : le
    /// monde est en pause (le relais du monde n'entend plus assez de gardiens, rien n'y
    /// change) ou non.
    Paused {
        paused: bool,
    },
    /// Aux joueurs d'un monde : où est son relais de secours (aucun : pas encore).
    Standby {
        at: Option<StandbyAt>,
    },
    /// Relais de secours : défi à signer avec la clé du compte ; pour un joueur, la preuve
    /// qu'il a le droit de servir le monde (votes des gardiens, ou arrêt propre du relais du
    /// monde), à vérifier avant d'y entrer.
    TakeoverChallenge {
        challenge: [u8; 32],
        proof: Option<crate::guard::Proof>,
    },
    /// Aux joueurs d'un monde : relais de ses régions (les autres passent par ce relais).
    Shards {
        list: Vec<ShardInfo>,
    },
    /// Provinces (v138), au joueur choisi (connexion de garant) : tenir le relais de la
    /// province `province` du monde `room` (`size` régions de côté), époque `epoch`.
    /// L'historique des blocs suit (`ProvinceSeed`).
    ProvinceTask {
        room: u64,
        province: [i32; 2],
        size: i32,
        epoch: u64,
        secret: [u8; 32],
        root: [u8; 32],
        info: StandbyInfo,
        settings: ProvinceSettings,
        /// (v141) Relais de secours : la province est servie par ce relais (avec le jeton
        /// qui lui prouve que le relais du monde l'a choisi) ; on en tient une copie, prête
        /// à prendre sa place (`ProvincePromote`).
        follow: Option<Box<ProvinceAt>>,
        /// (v143) Province d'un pays : tout passe par le relais de ce pays (on y entre avec
        /// ce jeton, `Request::ProvinceChild`), pas par le relais du monde.
        parent: Option<Box<ProvinceAt>>,
        /// (v143) Pays : il confie lui-même ses provinces peuplées (de cette taille).
        nest: Option<Nest>,
        /// (v148) Étages d'en dessous : ses provinces seront à leur tour des pays (le premier
        /// est le leur), et ainsi de suite.
        deeper: Vec<Nest>,
    },
    /// (v141) Relais de province → son relais de secours : un envoi `n` gardé par le relais
    /// du monde (zone, rang, message), et les sacs de survie qu'elle tient.
    ProvinceCopy {
        room: u64,
        province: [i32; 2],
        epoch: u64,
        n: u64,
        entries: Vec<([i32; 2], u64, Vec<u8>)>,
        bags: Vec<BagCopy>,
        held: Vec<String>,
        /// (v144) Positions de retour de ses joueurs (toutes, de temps en temps).
        spots: Vec<(String, [f64; 5])>,
    },
    /// (v144) Relais d'un pays → son relais de secours : ses provinces (pour qu'elles se
    /// rattachent à lui s'il prend la place du pays). (v150) Seulement celles qui ont changé,
    /// et celles qui ne sont plus servies (`gone`) ; toutes d'un coup (`full`) quand il
    /// arrive.
    ProvinceChildren {
        room: u64,
        province: [i32; 2],
        epoch: u64,
        children: Vec<ChildCopy>,
        gone: Vec<[i32; 2]>,
        full: bool,
    },
    /// (v145) Relais d'un pays → une de ses provinces : ses voisines (les provinces du pays
    /// proches d'elle, elle comprise) ; elle les annonce à ses joueurs, qui n'ont plus besoin
    /// d'entrer chez le pays pour les connaître.
    ProvinceNeighbours {
        room: u64,
        province: [i32; 2],
        epoch: u64,
        list: Vec<ProvinceInfo>,
    },
    /// (v144) Relais d'un pays → hôte d'une de ses provinces (ou de son relais de secours) :
    /// où est le relais de secours du pays ; s'il prend la place du pays, la province s'y
    /// rattache (même jeton) au lieu de s'arrêter.
    ProvinceParent {
        room: u64,
        province: [i32; 2],
        epoch: u64,
        standby: Option<ProvinceInfo>,
    },
    /// (v141) Relais du monde → hôte du relais de secours d'une province (époque `old`) :
    /// le relais de la province ne répond plus ; ce relais prend sa place (époque `epoch`).
    ProvincePromote {
        room: u64,
        province: [i32; 2],
        old: u64,
        epoch: u64,
    },
    /// (v139) Réglages du serveur changés (OP, bannis, mode par défaut) : à chaque relais
    /// de province du monde.
    ProvinceSettings {
        room: u64,
        settings: ProvinceSettings,
    },
    /// (v139) Le sac de survie d'un joueur, prêté à la province (elle seule s'en sert
    /// jusqu'à ce qu'elle le rende) ; `mode` : son mode de jeu donné par un OP.
    ProvinceBagLent {
        room: u64,
        province: [i32; 2],
        epoch: u64,
        pseudo: String,
        items: Vec<(u32, u32)>,
        mined: u32,
        mode: Option<String>,
    },
    /// (v139) Le relais du monde redemande ce sac (le joueur est ailleurs) : il faut le
    /// rendre (`ProvinceBagBack`) et ne plus s'en servir.
    ProvinceBagRecall {
        room: u64,
        province: [i32; 2],
        epoch: u64,
        pseudo: String,
    },
    /// (v139) WorldEdit d'un OP dans la province : les cases, chacune signée par le relais
    /// du monde à la place de l'OP (transmise telle quelle à l'hôte principal d'une région
    /// souveraine).
    ProvinceBulk {
        room: u64,
        province: [i32; 2],
        epoch: u64,
        pseudo: String,
        edits: Vec<crate::sovereign::Edit>,
    },
    /// Historique des blocs de la province : (zone, rang, message). `go` (dernier envoi,
    /// quand l'hôte est prêt) : premier rang de sa plage ; il sert dès son premier bail.
    ProvinceSeed {
        room: u64,
        province: [i32; 2],
        epoch: u64,
        entries: Vec<([i32; 2], u64, Vec<u8>)>,
        go: Option<u64>,
    },
    /// Réponse au renouvellement du bail (`ok` : faux si le monde est en pause, ou si la
    /// province n'est plus confiée à cette époque).
    ProvinceLeased {
        room: u64,
        province: [i32; 2],
        epoch: u64,
        t: u64,
        ok: bool,
        /// (v142) Vrai : ce qu'elle publie part au relais du monde (il en garde la copie) ;
        /// faux : seulement à son relais de secours, qui la garde (le relais du monde n'en a
        /// plus que les sacs et les positions de retour).
        copies: bool,
        /// (v142) Sa copie n'est plus à jour : tout ce qu'elle a doit lui partir (numéro de
        /// la demande ; 0 : aucune).
        dump: u64,
        /// (v143) Durée du bail (ms, à partir de `t`) : celui d'une province d'un pays finit
        /// avant celui du pays.
        ms: u32,
        /// (v147) Pays → ses provinces : il appelle des garants parmi ses joueurs (elles le
        /// disent aux leurs, `GarantCall`).
        call: Option<GarantCall>,
        /// (v147) Relais du monde → pays : nouvelle plage de rangs (son début ; `low`).
        more: Option<u64>,
        /// (v150) Régions à dire une par une dans `counts` : celles qui ont au moins ce
        /// nombre de joueurs (les relais de région du relais du monde commencent là). Ses
        /// provinces servies (`children`) : seulement si c'est le relais du monde qui les
        /// demande (un pays n'en a pas besoin).
        dense: u32,
        kids: bool,
    },
    /// (v147) Relais d'un pays (ou d'une de ses provinces) → ses joueurs : le pays appelle des
    /// garants parmi eux ; chacun en est s'il tire moins que `share` (d'après son pseudo,
    /// `GarantCall::picks`), et prête alors sa connexion de garant au pays (`at`).
    GarantCall {
        room: u64,
        call: Option<GarantCall>,
    },
    /// Le relais du monde a gardé l'envoi `n` de la province (et tous ceux d'avant).
    ProvinceArchived {
        room: u64,
        province: [i32; 2],
        epoch: u64,
        n: u64,
    },
    /// Relais de province, à ses joueurs : ce qu'il vous a envoyé jusqu'ici part au relais
    /// du monde dans l'envoi `n` (voir `ProvinceConfirmed`).
    ProvinceMark {
        n: u64,
    },
    /// Relais de province, à ses joueurs : le relais du monde a gardé tout ce qui précède la
    /// marque `n`. Ce qui n'est pas confirmé ainsi reste en doute : si la province tombe,
    /// ce que le relais du monde n'a pas reçu revient comme avant (jamais deux versions du
    /// monde).
    ProvinceConfirmed {
        n: u64,
    },
    /// Le relais du monde reprend la province (ou la confie ailleurs) : le relais de
    /// province s'arrête.
    ProvinceStop {
        room: u64,
        province: [i32; 2],
        epoch: u64,
    },
    /// Aux joueurs d'un monde : les provinces confiées à un relais de province, en vue (les
    /// blocs de leurs zones viennent de ce relais ; les autres du relais du monde).
    Provinces {
        list: Vec<ProvinceInfo>,
    },
    /// Billet pour entrer dans les relais de région de ce monde, et certificat de la clé
    /// du compte (pour signer ses modifications dans une région souveraine).
    ShardTicket {
        room: u64,
        pseudo: String,
        expires: u64,
        sig: Vec<u8>,
        cert: Option<crate::sovereign::Cert>,
        /// Clé du relais du monde (celle des certificats) : le jeu vérifie avec elle les
        /// bonjours signés de la voix (v137).
        root: [u8; 32],
    },
    /// Garant extérieur d'un serveur de construction (un joueur d'une autre partie, sans
    /// lien avec celle-ci) : il recevra ses zones (`Zones`) et validera les modifications.
    BuildGarant {
        room: u64,
    },
    /// À l'hôte : le garant de secours désigné (garant indépendant).
    BackupIs {
        peer: u64,
    },
    /// À un troisième garant, sans lien avec la partie : le vérificateur accuse l'hôte de
    /// tricher. Les pièces suivent (`Evidence`) ; il rejoue tout et rend son `Verdict`.
    Arbitrate {
        case: u64,
        map_sig: [u8; 32],
        map: String,
    },
    /// Pièces de l'affaire, gardées par le relais lui-même (ce que le vérificateur a reçu
    /// de l'hôte et des joueurs, dans l'ordre), en morceaux : `Vec<(Option<u64>, Vec<u8>)>`
    /// (joueur et sa demande, ou une copie entière de la partie).
    Evidence {
        case: u64,
        part: u16,
        of: u16,
        data: Vec<u8>,
    },
    /// À un joueur : un désaccord le concerne ; juger avec sa propre prédiction.
    Judge {
        conflict: u64,
        seq: u32,
        host_pos: [f32; 3],
        audit_pos: [f32; 3],
    },
    /// Chat vocal d'un joueur (0 = l'hôte en FPS).
    Voice {
        from: u64,
        data: Vec<u8>,
    },
    /// Réponse à `ServerAdmin` : texte à afficher.
    ServerAdmin {
        text: String,
    },
    /// Exclu de la partie (banni de ce serveur), avec la raison.
    Kicked {
        reason: String,
    },
    /// Tué par un OP du serveur (`/kill`).
    Slain {
        by: String,
    },
    /// (v146) Réponse à `Doze` : plus rien à se dire (la connexion se ferme).
    Dozed {
        room: u64,
    },
    /// (v146) Relais du monde → relais de ses provinces (et d'un pays → ses provinces) : un
    /// OP a tué ce joueur, qui n'est pas connecté au relais du monde (au fond d'un pays) ;
    /// la province où il se trouve le lui dit.
    ProvinceSlay {
        room: u64,
        pseudo: String,
        by: String,
    },
    /// L'hôte est parti : `host` reprend la partie.
    HostChanged {
        host: String,
    },
    FromPeer {
        peer: u64,
        data: Vec<u8>,
    },
    FromHost {
        data: Vec<u8>,
    },
    /// Copie, pour le garant vérificateur, d'une demande d'un joueur à l'hôte (tir,
    /// grenade, achat…) : le relais atteste qu'elle vient bien de ce joueur.
    Witness {
        peer: u64,
        data: Vec<u8>,
    },
    Error {
        code: ErrorCode,
        message: String,
    },
    /// Mode de jeu donné par un OP du serveur de construction (`/gamemode`), ou mode par
    /// défaut du serveur à l'arrivée (`by` vide). `mode` : nom du mode (`creative`…).
    SetGamemode {
        mode: String,
        by: String,
    },
    /// Arrivée sur un serveur de construction : là où l'on était à son départ (le relais
    /// la garde ; ce qu'on a fait ailleurs entre-temps n'y change rien).
    BuildSpawn {
        pos: [f64; 3],
        yaw: f32,
        pitch: f32,
    },
    /// Réponse à `BulkEdit` : `error` vide si tout est publié, sinon pourquoi c'est refusé.
    /// Heure du serveur de construction (à l'arrivée, et quand un OP la change).
    SetTime {
        hours: f32,
        fixed: bool,
    },
    BulkDone {
        id: u32,
        error: String,
    },
    /// Poussé : le relais mesure l'aller-retour jusqu'à ce jeu, qui renvoie `Echo` aussitôt.
    Probe {
        nonce: u32,
    },
    /// Du relais du monde à l'hôte d'un relais de région (surveillance mutuelle) : un lot
    /// d'une région souveraine d'un autre hôte, tiré au hasard, à vérifier comme le ferait
    /// le relais du monde (`crate::sovereign::judge`) ; réponse `Request::Audited`. Le
    /// relais du monde ne revérifie lui-même que ce qui est signalé.
    Audit {
        id: u64,
        room: u64,
        region: [i32; 2],
        epoch: u64,
        /// Clé de l'hôte principal qui a signé le lot, et clé du relais du monde (celle des
        /// certificats).
        key: [u8; 32],
        root: [u8; 32],
        floor_t: u64,
        batch: crate::sovereign::Batch,
    },
    /// Du relais du monde à l'hôte d'un relais de région, deux fois par seconde : le monde
    /// `room` est servi (ou en pause). Le relais de région le redit à ses joueurs : le
    /// relais du monde n'a plus à l'envoyer lui-même à chacun d'eux.
    WorldBeat {
        room: u64,
        paused: bool,
    },
    /// Construction (v137) : voix d'un joueur, nommé par le relais qui la transmet (celui de
    /// sa session, pas celui qu'il annonce).
    VoiceFrom {
        from: String,
        data: Vec<u8>,
    },
    /// (v229) Météo du serveur de construction (à l'arrivée, et quand un OP la change) :
    /// `kind` (`WEATHER_…`) imposé pour encore `left` secondes (négatif : sans fin), ou
    /// `WEATHER_NATURAL` : celle des horloges du monde. `fixed` : figée (`/weather fix`).
    SetWeather {
        kind: u8,
        left: f32,
        fixed: bool,
    },
    /// (v328) Poussé (voir `SERVER_SEED`) : la graine du monde est verrouillée (`locked`), et
    /// ce joueur peut la voir et télécharger la carte (`allowed` : elle ne l'est pas, ou il est
    /// OP).
    SeedLock {
        locked: bool,
        allowed: bool,
        /// (v330) La graine, à qui peut la voir et si le relais la connaît (sinon 0).
        seed: u64,
    },
    /// (v231) Poussé : `from` nous invite dans son monde de construction `room` (`name`).
    Invited {
        from: String,
        room: u64,
        name: String,
    },
    /// (v243) Poussé : la partie FPS du serveur de construction est ouverte, menée par `host`
    /// (`open`), ou fermée. (v322) `origin` : l'origine (en chunks) depuis laquelle le jeu de
    /// son hôte compte ; on y entre compté depuis elle (les places de la partie sont les mêmes
    /// chez tous, loin du centre du monde aussi).
    BuildMatch {
        host: String,
        open: bool,
        origin: [i32; 2],
    },
    /// (v243) Poussé à l'hôte de la partie FPS d'un serveur de construction : le joueur `peer`
    /// (`pseudo`) y entre (`joined`) ou en sort.
    MatchPeer {
        peer: u64,
        pseudo: String,
        joined: bool,
    },
    /// (v242) Poussé : `by` a refusé notre invitation dans le monde `name`.
    InviteDeclined {
        by: String,
        name: String,
    },
    /// (v231) Poussé : `from` vient de nous ajouter en ami ; `mutual` : on l'avait ajouté
    /// (vous êtes amis), sinon c'est une demande.
    FriendAdded {
        from: String,
        mutual: bool,
    },
    /// (v240) Défi à faire signer par une clé d'accès (deux minutes, une fois).
    PasskeyChallenge {
        challenge: [u8; 32],
    },
    /// (v240) Clé d'accès vérifiée : son coffre, et un jeton d'appareil de confiance.
    PasskeyOk {
        vault: Vec<u8>,
        device: [u8; 32],
    },
    /// (v240) Clés d'accès du compte.
    Passkeys {
        list: Vec<PasskeyInfo>,
    },
    /// (v244) Poussé : la Foudre de Zeus du serveur. En réponse à la demande `seq` d'un
    /// `Request::Zeus` (`act`, `why` : `ZEUS_OK` ou la raison du refus), à son arrivée, quand
    /// quelqu'un la prend (`seq` 0, à tous), ou quand l'orage la charge (`ZEUS_CLOUD`, à
    /// celui qui l'a). `holder` : celui qui l'a (vide : personne). Pour un
    /// coup accepté, `permit` (signé par le relais du monde, jusqu'à `expires`, secondes
    /// Unix) le fait passer chez l'arbitre du chunk visé (`BuildMsg::ZeusAsk`).
    Zeus {
        seq: u32,
        act: u8,
        why: u8,
        holder: String,
        charges: u8,
        sky_hits: u8,
        expires: u64,
        permit: Vec<u8>,
    },
    /// Voie rapide, à un passeur : les routes à porter pour l'attribution `lot` (route, clé
    /// du sceau). Elles remplacent celles qu'il portait pour elle ; liste vide : plus rien.
    /// Il ne sait ni de quelle partie il s'agit, ni qui sont les joueurs.
    PasseurTask {
        lot: u64,
        routes: Vec<(u64, [u8; 32])>,
    },
    /// Voie rapide, à un joueur d'une partie FPS : sa route vers l'hôte (clé qui scelle de
    /// bout en bout, passeurs de son équipe). Aucun passeur : voie fermée, tout passe par
    /// le relais comme avant. (v331) `turn` : un chemin de plus, par TURN (aucun passeur :
    /// le seul).
    FastGuest {
        route: u64,
        key: [u8; 32],
        passeurs: Vec<FastHop>,
        turn: Option<FastTurn>,
    },
    /// Voie rapide, à l'hôte : les routes de ses joueurs (elles remplacent les précédentes).
    FastHost {
        ways: Vec<FastWay>,
    },
    /// (v301) Route d'un tunnel iroh par des passeurs, entre un joueur et le relais du
    /// nœud `node` : au joueur qui l'a demandée (`host` faux) et à l'hôte du nœud (`host`
    /// vrai). Le numéro de route reste le même tant que le tunnel vit ; redonnée avec
    /// d'autres passeurs quand l'un s'en va ; aucun passeur : route reprise. `own` (à
    /// l'hôte seulement) : le passeur est celui de son propre jeu.
    TunnelWay {
        node: [u8; 32],
        route: u64,
        host: bool,
        own: bool,
        passeurs: Vec<FastHop>,
        /// (v329) L'adresse relayée de l'autre bout chez un serveur TURN, et la clé du
        /// sceau de ce saut : un chemin de plus, après les passeurs (ou sans eux).
        turn: Option<FastHop>,
    },
    /// (v304) Ce relais a (`n` > 0) ou n'a plus de passeurs vérifiés : dit à chaque
    /// connexion ouverte, et quand cela change. Sans passeur, le jeu ouvre ses tunnels
    /// sans demander de route ni l'attendre.
    PasseursKnown {
        n: u32,
    },
    /// (v304) À un passeur, pour une chaîne de deux : la route `route` (clé du sceau
    /// `seal`), qui remplace ce qu'il portait pour l'attribution `lot`. Les paquets du
    /// sens `dir` lui viennent de l'autre passeur, à cette adresse. Chacun des deux ne
    /// voit qu'un bout de la route.
    PasseurLink {
        lot: u64,
        route: u64,
        seal: [u8; 32],
        dir: u8,
        addr: [u8; 4],
        port: u16,
    },
    /// (v307) L'hôte de ce relais reçoit (ou ne reçoit plus) les journaux réseau des
    /// joueurs qui ont accepté de les partager (`Request::NetLog`).
    NetLogWanted {
        on: bool,
    },
    /// (v333) Voie directe d'un monde de construction (`crate::fast::Near`) : une route par
    /// TURN vers le joueur `peer` (son numéro sur ce relais), l'un de nos voisins les plus
    /// proches. `dir` : notre sens sur elle ; `send` : nos positions rapides lui vont par
    /// elle (il est parmi nos plus proches voisins) ; `turn` vide : route reprise.
    NearWay {
        peer: u64,
        route: u64,
        key: [u8; 32],
        dir: u8,
        send: bool,
        turn: Option<FastTurn>,
    },
    /// (v345) Compte déménagé (`AccountMove`) : sa ligne au registre, et le jeton de cet
    /// appareil, désormais de confiance (le code 2FA vient d'être donné).
    Moved {
        index: u64,
        device: [u8; 32],
    },
    /// (v349) Poussé à l'entrée d'un jeu de la v349 ou après : des mondes endormis que ce
    /// relais a oubliés pour faire de la place (personne n'y avait joué depuis au moins
    /// 30 jours), dont ce compte est le créateur ou garde le dernier état.
    WorldsForgotten {
        worlds: Vec<ForgottenWorld>,
    },
    /// (v350) Poussé à l'entrée d'un jeu de la v350 ou après : ce que sait faire ce relais
    /// (`RELAY_LEVEL`).
    RelayLevel {
        level: u32,
    },
    /// (v352) Réponse à `Request::MapWhere` (`None` : personne n'a cette carte).
    MapSources {
        source: Option<MapSource>,
    },
    /// (v352) Réponse à `Request::MapsToKeep`.
    MapsToKeep {
        list: Vec<MapSource>,
    },
    /// (v353) Poussé aux jeux de la v353 ou après (`OPS_SINCE`) : les OP du serveur de
    /// construction où l'on est (son créateur d'abord, en minuscules), à l'arrivée et chaque
    /// fois qu'ils changent. Un OP se sert de tous les écrans vidéo et peut les retirer ; le
    /// jeu de celui qui a posé un écran le sait par là.
    Ops {
        ops: Vec<String>,
    },
    /// (Dépôt) Réponse à `Request::DepotGet` : les objets de cette adresse, du plus récent au
    /// plus ancien (un par déposant ; c'est à celui qui lit de garder le premier qui s'ouvre
    /// et qui est signé par qui il faut).
    Depot {
        evenements: Vec<String>,
    },
    /// (Secours) Réponse à `Request::RecoverySet` et `Request::RecoveryClear` : l'adresse au
    /// dépôt de la sauvegarde de secours d'avant, s'il y en avait une.
    Recovery {
        before: Option<[u8; 32]>,
    },
    /// (Secours) Réponse à `Request::AccountRecover` : le compte a son nouveau mot de passe.
    Recovered,
    /// (v432) Réponse à `Request::WakeStored` : le monde n'est pas encore prêt (sa copie se
    /// lit chez les gardiens, ou le relais vérifie qu'il n'est pas ouvert ailleurs) : `done`
    /// morceaux sur `total` (0 sur 0 : vérification). Redemander dans une seconde.
    Fetching {
        done: u32,
        total: u32,
    },
    /// (v432) Réponse à `Request::RelaySign`.
    RelaySign {
        key: [u8; 32],
    },
    /// (v434) Réponse à `Request::GuestServers` et `Request::PeerGuestServers` : les parties ou
    /// mondes à liste d'invités où ce compte peut entrer (de quoi joindre leur relais, comme
    /// dans `Servers`).
    GuestServers {
        list: Vec<ServerEntry>,
    },
    /// (v442) Réponse à `Request::WorldStates` : pour chaque monde de ce relais dont ce compte
    /// est le créateur ou un OP, sa clé et son état (`WORLD_CLOSED`, `WORLD_STORED`,
    /// `WORLD_TOO_BIG`).
    WorldStates {
        list: Vec<(String, u8)>,
    },
    /// (v442) Réponse à `Request::StoredServers` : les mondes publics des relais éteints, tels
    /// que leur relais les a posés au dépôt (endormis ; `relay_key` : leur relais, `relay_node` :
    /// son nœud, pour le joindre quand il reviendra).
    StoredServers {
        list: Vec<ServerEntry>,
    },
    /// (v446) Poussé à un joueur seul qui attend une partie FPS ici : une partie plus ancienne
    /// attend des joueurs sur la même carte, sur un autre relais (son avis `depot::ATTENTE`).
    /// Le jeu quitte la sienne et y entre en visiteur (`Request::VisitorLogin`) ; refusé, il
    /// revient chercher ici. Seulement aux jeux de la version `COMMON_QUEUE_SINCE` au moins.
    SearchElsewhere {
        relay_key: [u8; 32],
        relay_node: [u8; 32],
        relay_name: String,
        room: u64,
        map: String,
        map_sig: [u8; 32],
    },
    /// (v446) Réponse à `Request::Avoids` : tous les joueurs que ce compte a signalés, ceux que
    /// ce relais connaissait compris.
    Avoids {
        list: Vec<String>,
    },
    /// (v446) Réponse à `Request::WaitingRoom` : l'état de la partie si elle attend toujours
    /// des joueurs, sinon rien.
    WaitingRoom {
        state: Option<Waiting>,
    },
    /// (v449) Réponse à `Request::DirectLink`, ou poussée à un ami connecté quand le
    /// propriétaire change d'avis. `wanted` : le compte qui joue sur le PC de ce relais
    /// accepte la liaison directe avec ce joueur, son ami dans les deux sens. `owner` : ce
    /// compte, dit seulement dans ce cas (vide sinon : les autres joueurs n'ont pas à savoir
    /// chez qui ils sont). `node` : l'identifiant de son nœud à part, seulement quand les
    /// deux ont dit oui.
    DirectLink {
        owner: String,
        wanted: bool,
        node: Option<[u8; 32]>,
    },
    /// (v466) Au relais de secours d'un monde public gardé au dépôt, juste après
    /// `StandbyTask`, et quand ça change : la version du dépôt d'où repart ce monde (`home` :
    /// le relais du monde, sa clé de canal ; `version`, `empreinte` : sa tête). `version` 0 :
    /// plus rien (le monde n'est plus public). Si ce relais de secours reprend le monde, puis
    /// s'arrête sans le confier à un autre, le relais du PC de son joueur en pose la suite au
    /// dépôt, comme un relais qui l'aurait réveillé du dépôt. Seulement aux jeux de la version
    /// `STANDBY_STORED_SINCE` au moins (relais).
    StandbyStored {
        room: u64,
        home: [u8; 32],
        version: u64,
        empreinte: [u8; 32],
    },
    /// (v505) Poussée à qui entre dans une partie FPS du relais (joueur, visiteur, garant) :
    /// la famille de cette partie (`FAMILLE_*`), et, quand elle n'est pas celle du joueur,
    /// pourquoi (`FAMILLE_RAISON_*`) et jusqu'à quand le relais le range ainsi (secondes unix ;
    /// 0 : pas de date). Seulement aux jeux de la version `FAMILLE_SINCE` au moins.
    RoomFamily {
        room: u64,
        famille: u8,
        raison: u8,
        jusqu_a: u64,
    },
}

/// (v349) Un monde endormi oublié par le relais (`Response::WorldsForgotten`) : de quoi faire
/// de sa copie un monde solo complet, à rouvrir en ligne.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ForgottenWorld {
    /// Sa clé (`ServerEntry::world`) et son nom.
    pub world: String,
    pub name: String,
    /// Jours sans joueurs quand il a été oublié.
    pub idle_days: u32,
    /// Clé de son terrain (0 : pas connue) ; sa graine, à son créateur seulement (0 sinon).
    pub terrain: u64,
    pub seed: u64,
}

/// Passeur d'une route de la voie rapide : où lui écrire (IPv4, port UDP) et la clé du
/// sceau qu'il vérifie.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct FastHop {
    pub addr: [u8; 4],
    pub port: u16,
    pub seal: [u8; 32],
}

/// Route de la voie rapide entre l'hôte et le joueur `peer`, et (v331) son chemin par TURN.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct FastWay {
    pub peer: u64,
    pub route: u64,
    pub key: [u8; 32],
    pub passeurs: Vec<FastHop>,
    pub turn: Option<FastTurn>,
}

/// (v331) Chemin par TURN d'une route de la voie rapide : l'adresse relayée par laquelle
/// envoyer (celle d'un nœud de ce jeu) et celle de l'autre bout (IPv4, port).
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct FastTurn {
    pub mine: ([u8; 4], u16),
    pub peer: ([u8; 4], u16),
}

impl FastHop {
    pub fn via(&self) -> crate::fast::Via {
        crate::fast::Via {
            addr: std::net::SocketAddr::from((self.addr, self.port)),
            seal: self.seal,
        }
    }
}

impl FastWay {
    pub fn way(&self) -> crate::fast::Way {
        let v4 = |(ip, port): ([u8; 4], u16)| std::net::SocketAddrV4::new(ip.into(), port);
        crate::fast::Way {
            peer: self.peer,
            route: self.route,
            key: self.key,
            vias: self.passeurs.iter().map(FastHop::via).collect(),
            turn: self.turn.map(|t| crate::fast::TurnPair {
                mine: v4(t.mine),
                peer: v4(t.peer),
            }),
        }
    }
}

/// (v240) Clé d'accès d'un compte, telle que le joueur la voit.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct PasskeyInfo {
    pub id: Vec<u8>,
    pub name: String,
    /// Création, dernière connexion (secondes Unix ; 0 : jamais).
    pub created: u64,
    pub used: u64,
}

/// (v231) Où est un ami en ligne : au menu (`FRIEND_MENU`), dans un monde de construction
/// (`FRIEND_BUILD`), dans une partie FPS (`FRIEND_FPS`) ; `room`, `name` : la partie ;
/// `joinable` : on peut l'y rejoindre (monde de construction ouvert à tous ou à nous).
/// `FRIEND_PENDING` : il ne nous a pas (encore) ajouté, on ne sait rien de lui.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct FriendPlace {
    pub kind: u8,
    pub room: u64,
    pub name: String,
    pub joinable: bool,
}

pub const FRIEND_MENU: u8 = 0;
pub const FRIEND_BUILD: u8 = 1;
pub const FRIEND_FPS: u8 = 2;
pub const FRIEND_PENDING: u8 = 3;

/// (v242) Invitation reçue dans le monde de construction d'un ami : de qui, le monde, sa
/// partie sur le relais s'il est ouvert (`open` ; sinon 0 : on ne peut pas encore y entrer).
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct WorldInvite {
    pub from: String,
    pub room: u64,
    pub name: String,
    pub open: bool,
}

/// (v242) Réponses à une invitation (`Request::InviteReply`).
pub const INVITE_ACCEPT: u8 = 0;
pub const INVITE_DECLINE: u8 = 1;
pub const INVITE_IGNORE: u8 = 2;

impl Response {
    /// Message poussé par le relais (pas une réponse à une requête).
    pub fn is_push(&self) -> bool {
        matches!(
            self,
            Response::PeerJoined { .. }
                | Response::RoomFamily { .. }
                | Response::PasseurTask { .. }
                | Response::TunnelWay { .. }
                | Response::PasseursKnown { .. }
                | Response::PasseurLink { .. }
                | Response::NetLogWanted { .. }
                | Response::FastGuest { .. }
                | Response::FastHost { .. }
                | Response::NearWay { .. }
                | Response::PartyInvite { .. }
                | Response::Invited { .. }
                | Response::InviteDeclined { .. }
                | Response::BuildMatch { .. }
                | Response::MatchPeer { .. }
                | Response::FriendAdded { .. }
                | Response::Party { .. }
                | Response::PartyGo { .. }
                | Response::SkinChanged { .. }
                | Response::PeerLeft { .. }
                | Response::RoomClosed
                | Response::Promoted { .. }
                | Response::GarantTask { .. }
                | Response::BackupIs { .. }
                | Response::Judge { .. }
                | Response::Voice { .. }
                | Response::HostChanged { .. }
                | Response::Kicked { .. }
                | Response::Slain { .. }
                | Response::SetGamemode { .. }
                | Response::BulkDone { .. }
                | Response::Probe { .. }
                | Response::SetTime { .. }
                | Response::SetWeather { .. }
                | Response::SeedLock { .. }
                | Response::Zeus { .. }
                | Response::BuildSpawn { .. }
                | Response::Arbitrate { .. }
                | Response::Evidence { .. }
                | Response::FromPeer { .. }
                | Response::FromHost { .. }
                | Response::Witness { .. }
                | Response::Zones { .. }
                | Response::FromZone { .. }
                | Response::BuildGarant { .. }
                | Response::ShardTask { .. }
                | Response::ShardPeers { .. }
                | Response::RootEdits { .. }
                | Response::Shards { .. }
                | Response::ShardTicket { .. }
                | Response::ProvinceTask { .. }
                | Response::ProvinceCopy { .. }
                | Response::ProvincePromote { .. }
                | Response::ProvinceSeed { .. }
                | Response::ProvinceLeased { .. }
                | Response::ProvinceArchived { .. }
                | Response::ProvinceMark { .. }
                | Response::ProvinceConfirmed { .. }
                | Response::ProvinceStop { .. }
                | Response::Provinces { .. }
                | Response::ProvinceSettings { .. }
                | Response::ProvinceBagLent { .. }
                | Response::ProvinceBagRecall { .. }
                | Response::ProvinceBulk { .. }
                | Response::ProvinceChildren { .. }
                | Response::ProvinceParent { .. }
                | Response::ProvinceNeighbours { .. }
                | Response::ProvinceSlay { .. }
                | Response::GarantCall { .. }
                // (Relais de secours et gardiens, v133 à v135 : poussés eux aussi ; une
                // requête en cours ne doit pas les prendre pour sa réponse.)
                | Response::StandbyTask { .. }
                | Response::Replica { .. }
                | Response::ReplicaBag { .. }
                | Response::ReplicaMode { .. }
                | Response::StandbyStored { .. }
                | Response::Beat { .. }
                | Response::WitnessTask { .. }
                | Response::Committee { .. }
                | Response::Released { .. }
                | Response::Paused { .. }
                | Response::Standby { .. }
                | Response::Audit { .. }
                | Response::WorldBeat { .. }
                | Response::VoiceFrom { .. }
                // (v352) Poussés à l'accueil, juste avant la réponse de la première requête
                // (v349, v350) : avant, cette requête les prenait pour sa réponse.
                | Response::WorldsForgotten { .. }
                | Response::RelayLevel { .. }
                // (v353) Les OP du serveur, à l'arrivée et quand ils changent.
                | Response::Ops { .. }
        )
    }
}

/// Lobby : inviter, accepter, refuser, quitter, exclure, promouvoir hôte.
pub const PARTY_INVITE: u8 = 0;
pub const PARTY_ACCEPT: u8 = 1;
pub const PARTY_DECLINE: u8 = 2;
pub const PARTY_LEAVE: u8 = 3;
pub const PARTY_KICK: u8 = 4;
pub const PARTY_PROMOTE: u8 = 5;
/// Joueurs au plus dans un lobby (une équipe de la plus grande carte). Pour lancer, le
/// lobby doit tenir dans une équipe de la carte choisie (la moitié de ses joueurs).
pub const PARTY_MAX: usize = FPS_MAX_PLAYERS as usize / 2;

/// (v318) La carte bouclée (`minelib_world::lap`), en chunks : passé `LAP_CHUNKS / 2` chunks
/// du centre (sur x ou sur z), on arrive à −`LAP_CHUNKS / 2`. Le même tour que
/// `minelib_world::lap::LAP_CHUNKS` (essai `the_net_and_the_world_share_one_map` du jeu). Les
/// zones (`ZONE`) la pavent exactement ; les régions, provinces et pays non (au bord, deux
/// morceaux de région voisins, un de chaque côté).
pub const LAP_CHUNKS: i64 = 134_217_720;
/// (v318) Le tour de la carte, en blocs.
pub const LAP_BLOCKS: i64 = LAP_CHUNKS * 16;
/// (v318) Une place est sur la carte à moins de tant de blocs du centre (sur x et sur z) ; un
/// peu plus loin (arrondi, place qui vient de passer la limite), elle reste vraisemblable :
/// `MAP_FAR`.
pub const MAP_HALF: f64 = (LAP_BLOCKS / 2) as f64;
/// (v318) Au-delà (en blocs, sur x ou sur z), une place reçue est absurde (un jeu modifié).
pub const MAP_FAR: f64 = MAP_HALF + 4096.0;

/// (v318) Le chunk `c` ramené sur la carte bouclée.
pub fn wrap_chunk(c: i64) -> i32 {
    let half = LAP_CHUNKS / 2;
    ((c + half).rem_euclid(LAP_CHUNKS) - half) as i32
}

/// (v318) Les chunks `c` (x, z) ramenés sur la carte bouclée.
pub fn wrap_chunks(c: [i64; 2]) -> [i32; 2] {
    [wrap_chunk(c[0]), wrap_chunk(c[1])]
}

/// (v318) L'écart le plus court (en chunks) de `b` à `a`, sur la carte bouclée : de part et
/// d'autre de la limite, deux voisins restent voisins.
pub fn chunk_gap(a: i32, b: i32) -> i32 {
    wrap_chunk(a as i64 - b as i64)
}

/// (v318) `a` et `b` (chunks) à `r` chunks au plus l'un de l'autre, sur x et sur z.
pub fn chunks_within(a: [i32; 2], b: [i32; 2], r: i32) -> bool {
    chunk_gap(a[0], b[0]).abs() <= r && chunk_gap(a[1], b[1]).abs() <= r
}

/// (v318) Le bloc `v` ramené sur la carte bouclée.
pub fn wrap_block(v: i64) -> i32 {
    let half = LAP_BLOCKS / 2;
    ((v + half).rem_euclid(LAP_BLOCKS) - half) as i32
}

/// (v318) La place `v` (blocs) ramenée sur la carte bouclée (0 si elle n'est pas un nombre).
pub fn wrap_place(v: f64) -> f64 {
    if !v.is_finite() {
        return 0.0;
    }
    let l = LAP_BLOCKS as f64;
    let w = v - l * ((v + MAP_HALF) / l).floor();
    if w >= MAP_HALF {
        w - l
    } else {
        w
    }
}

/// (v318) L'écart le plus court (en blocs) de `b` à `a`, sur la carte bouclée.
pub fn place_gap(a: f64, b: f64) -> f64 {
    wrap_place(a - b)
}

/// (v318) Le chunk de la place (x, z), sur la carte bouclée.
pub fn chunk_at(x: f64, z: f64) -> [i32; 2] {
    let c = |v: f64| wrap_chunk((wrap_place(v).floor() as i64).div_euclid(16));
    [c(x), c(z)]
}

/// (v318) Une place vraisemblable : des nombres, sur la carte (à `MAP_FAR` près), à une
/// hauteur possible.
pub fn sane_place(p: [f64; 3]) -> bool {
    p.iter().all(|v| v.is_finite())
        && p[0].abs() < MAP_FAR
        && p[2].abs() < MAP_FAR
        && p[1].abs() < 1.0e6
}

/// (v318) Les numéros des cases de `size` chunks (zones, régions…) des chunks `c − r` à
/// `c + r` d'un axe, ramenés sur la carte bouclée : chacune une fois, dans l'ordre où on les
/// traverse. Loin de la limite, c'est la suite des cases de `(c − r) / size` à
/// `(c + r) / size` ; à cheval sur elle, celles de chaque côté.
pub fn cells_around(c: i32, r: i32, size: i32) -> Around {
    cells_span(c as i64 - r as i64, c as i64 + r as i64, size)
}

/// (v318) Les numéros des cases de `size` chunks des chunks `lo` à `hi` (compris) d'un axe,
/// ramenés sur la carte bouclée (voir `cells_around`).
pub fn cells_span(lo: i64, hi: i64, size: i32) -> Around {
    let size = size.max(1);
    let half = LAP_CHUNKS / 2;
    if lo >= -half && hi < half {
        return Around::Range((lo as i32).div_euclid(size)..=(hi as i32).div_euclid(size));
    }
    let mut v: Vec<i32> = Vec::new();
    // (Jamais plus d'un tour de la carte.)
    for x in lo..=hi.min(lo + LAP_CHUNKS - 1) {
        let cell = wrap_chunk(x).div_euclid(size);
        if v.last() != Some(&cell) && !v.contains(&cell) {
            v.push(cell);
        }
    }
    Around::List(v.into_iter())
}

/// (v318) Le chunk `c` est-il entre `lo` et `hi` (compris, `hi` au plus un tour plus loin que
/// `lo`), sur la carte bouclée ?
pub fn chunk_between(c: i32, lo: i32, hi: i32) -> bool {
    (c as i64 - lo as i64).rem_euclid(LAP_CHUNKS) <= (hi as i64 - lo as i64)
}

/// (v318) Les cases d'un axe autour d'un chunk (voir `cells_around`).
pub enum Around {
    Range(std::ops::RangeInclusive<i32>),
    List(std::vec::IntoIter<i32>),
}

impl Iterator for Around {
    type Item = i32;
    fn next(&mut self) -> Option<i32> {
        match self {
            Around::Range(r) => r.next(),
            Around::List(l) => l.next(),
        }
    }
}

/// (v318) Les chunks à `r` chunks au plus de `c` (sur x et sur z), ramenés sur la carte
/// bouclée.
pub fn chunks_around(c: [i32; 2], r: i32) -> impl Iterator<Item = [i32; 2]> {
    cells_around(c[0], r, 1).flat_map(move |x| cells_around(c[1], r, 1).map(move |z| [x, z]))
}

/// Côté d'une zone de garant, en chunks.
pub const ZONE: i32 = 4;

const _: () = assert!(LAP_CHUNKS % ZONE as i64 == 0 && (LAP_CHUNKS / 2) % ZONE as i64 == 0);

/// (v318) Les zones des chunks à `r` chunks au plus de `c` (sur x et sur z), ramenées sur la
/// carte bouclée.
pub fn zones_around(c: [i32; 2], r: i32) -> impl Iterator<Item = [i32; 2]> {
    cells_around(c[0], r, ZONE)
        .flat_map(move |x| cells_around(c[1], r, ZONE).map(move |z| [x, z]))
}

/// Zone d'un chunk.
pub fn zone_of(chunk: [i32; 2]) -> [i32; 2] {
    [chunk[0].div_euclid(ZONE), chunk[1].div_euclid(ZONE)]
}

/// Côté d'une région (servie par son propre relais quand elle est peuplée), en chunks.
pub const REGION: i32 = 32;

pub fn region_of(chunk: [i32; 2]) -> [i32; 2] {
    [chunk[0].div_euclid(REGION), chunk[1].div_euclid(REGION)]
}

/// (v318) Les régions des chunks à `r` chunks au plus de `c` (sur x et sur z), ramenées sur
/// la carte bouclée.
pub fn regions_around(c: [i32; 2], r: i32) -> impl Iterator<Item = [i32; 2]> {
    cells_around(c[0], r, REGION)
        .flat_map(move |x| cells_around(c[1], r, REGION).map(move |z| [x, z]))
}

/// Ce que le relais de secours d'un monde doit savoir pour le reprendre.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct StandbyInfo {
    pub name: String,
    pub map: String,
    pub map_sig: [u8; 32],
    pub max_players: u32,
    /// Qui a créé le monde, et sa clé de serveur (sacs de survie, modes).
    pub creator: String,
    pub server: String,
    /// Pseudo du propriétaire du moment (celui qui enregistre le monde).
    pub owner: String,
}

/// Où joindre le relais de secours d'un monde.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct StandbyAt {
    /// Nœud iroh de son hôte (tunnel), adresse directe, clé du canal chiffré.
    pub node: [u8; 32],
    pub addr: String,
    pub key: [u8; 32],
    /// Le monde (son numéro chez le relais du monde), le pseudo de son hôte, et la clé
    /// des listes de gardiens du relais du monde : de quoi vérifier la preuve qu'il montre
    /// avant d'y reprendre la partie.
    pub room: u64,
    pub pseudo: String,
    pub root: [u8; 32],
}

/// Provinces (v138) : régions par côté d'une province. Le relais du monde confie une
/// province peuplée au relais d'un joueur (hors de cette province), sous bail.
pub const PROVINCE: i32 = 4;
/// Bail d'un relais de province : renouvelé toutes les `PROVINCE_RENEW_MS`, valable
/// `PROVINCE_LEASE_MS` à partir de l'envoi de la demande. Le relais du monde ne reprend
/// la province que `PROVINCE_MARGIN_MS` après la fin du dernier bail qu'il a donné : les
/// deux ne la servent jamais en même temps.
pub const PROVINCE_RENEW_MS: u64 = 300;
pub const PROVINCE_LEASE_MS: u64 = 1500;
pub const PROVINCE_MARGIN_MS: u64 = 250;

/// Province d'une région, pour des provinces de `size` régions de côté.
pub fn province_of(region: [i32; 2], size: i32) -> [i32; 2] {
    let size = size.max(1);
    [region[0].div_euclid(size), region[1].div_euclid(size)]
}

/// (v147) Un pays appelle des garants parmi ses joueurs : où le joindre, et la part de ses
/// joueurs appelés.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct GarantCall {
    pub at: ProvinceInfo,
    pub share: f32,
}

impl GarantCall {
    /// Ce joueur est-il appelé ? Tirage fixe d'après son pseudo (les mêmes joueurs d'un
    /// appel à l'autre).
    pub fn picks(&self, pseudo: &str) -> bool {
        let mut h: u32 = 0x811c_9dc5;
        for b in pseudo.to_ascii_lowercase().bytes() {
            h ^= b as u32;
            h = h.wrapping_mul(0x0100_0193);
        }
        (h as f64 / u32::MAX as f64) < self.share as f64
    }
}

/// Où joindre le relais d'une province (v138).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ProvinceInfo {
    pub province: [i32; 2],
    /// Régions par côté.
    pub size: i32,
    pub epoch: u64,
    /// Nœud iroh de son hôte (tunnel), adresse directe (réseau local), clé du canal.
    pub node: [u8; 32],
    pub addr: String,
    pub key: [u8; 32],
}

impl ProvinceInfo {
    /// La région `region` en fait partie.
    pub fn has(&self, region: [i32; 2]) -> bool {
        province_of(region, self.size) == self.province
    }

    /// (v143) Sa première région (coin nord-ouest).
    pub fn first_region(&self) -> [i32; 2] {
        let s = self.size.max(1);
        [self.province[0] * s, self.province[1] * s]
    }

    /// (v143) Toute la province `inner` (plus petite) en fait partie.
    pub fn contains(&self, inner: &ProvinceInfo) -> bool {
        inner.size < self.size
            && self.size % inner.size.max(1) == 0
            && self.has(inner.first_region())
    }

    /// Le même relais de province (même époque).
    pub fn same_relay(&self, other: &ProvinceInfo) -> bool {
        (
            self.province,
            self.size,
            self.epoch,
            self.node,
            &self.addr,
            self.key,
        ) == (
            other.province,
            other.size,
            other.epoch,
            other.node,
            &other.addr,
            other.key,
        )
    }
}

/// (v143) Pays : un relais de province qui confie lui-même ses provinces peuplées (de `size`
/// régions de côté, à partir de `from` joueurs).
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub struct Nest {
    pub size: i32,
    pub from: u32,
}

/// (v144) Ce que le relais de secours d'un pays doit savoir de chacune de ses provinces pour
/// la reprendre avec son hôte : où la joindre (servie) et à quelle époque, qui la tient, qui
/// tient son relais de secours, si sa copie est chez lui, quels sacs de survie elle tient.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ChildCopy {
    pub province: [i32; 2],
    pub epoch: u64,
    pub info: Option<ProvinceInfo>,
    pub host: String,
    pub standby: Option<String>,
    pub big: bool,
    pub bags: Vec<String>,
    /// Dernière demande de tout renvoyer qu'elle a reçue (la suivante sera plus grande).
    pub dump_n: u64,
}

/// (v143) Relais de pays → relais du monde : il lui faut un hôte pour sa province `province`
/// (`size` régions de côté) à l'époque `epoch` ; `follow` : pour son relais de secours (la
/// province servie, à suivre).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Want {
    pub province: [i32; 2],
    pub size: i32,
    pub epoch: u64,
    pub follow: Option<ProvinceInfo>,
}

/// Copie d'un sac de survie (v139) : pseudo, objets (code, nombre), crédits de minage.
pub type BagCopy = (String, Vec<(u32, u32)>, u32);

/// Réglages d'un serveur de construction qu'un relais de province doit connaître (v139) :
/// mode de jeu par défaut, OP, bannis, et modes donnés par un OP à des joueurs (pseudo,
/// mode) : c'est le mode qui décide si l'inventaire d'un joueur est tenu par le relais.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct ProvinceSettings {
    pub default_mode: Option<String>,
    pub ops: Vec<String>,
    pub bans: Vec<String>,
    pub modes: Vec<(String, String)>,
    /// (v146) Heure du serveur (heures, figée), quand un OP vient de la changer : la
    /// province la dit à ses joueurs (ceux qui ne sont plus connectés au relais du monde).
    pub time: Option<(f32, bool)>,
    /// (v229) Météo du serveur (temps, secondes qu'il lui reste, figée : comme dans
    /// `Response::SetWeather`), quand un OP vient de la changer.
    pub weather: Option<(u8, f32, bool)>,
    /// (v328) La graine du monde est déverrouillée (`SERVER_SEED` ; faux, par défaut : elle
    /// l'est) : la province le dit à ses joueurs quand ça change (ceux qui ne sont plus
    /// connectés au relais du monde).
    pub seed_open: bool,
}

/// Province d'un relais de région (dans `ShardTask`) : où la joindre, et le jeton qui
/// prouve que le relais du monde a confié la région à cet hôte.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ProvinceAt {
    pub info: ProvinceInfo,
    pub token: [u8; 32],
}

/// Jeton d'entrée de l'hôte d'un relais de région chez le relais de sa province (secret
/// partagé du monde).
pub fn province_token(
    secret: &[u8; 32],
    room: u64,
    region: [i32; 2],
    slot: u16,
    pseudo: &str,
    signer: &[u8; 32],
    epoch: u64,
) -> [u8; 32] {
    use hmac::Mac;
    let mut m = hmac::Hmac::<sha2::Sha256>::new_from_slice(secret).expect("clé");
    m.update(b"minelib/province/hote");
    m.update(&room.to_le_bytes());
    m.update(&region[0].to_le_bytes());
    m.update(&region[1].to_le_bytes());
    m.update(&slot.to_le_bytes());
    m.update(pseudo.to_ascii_lowercase().as_bytes());
    m.update(signer);
    m.update(&epoch.to_le_bytes());
    m.finalize().into_bytes().into()
}

/// (v141) Jeton du relais du monde qui fait d'un joueur (pseudo, clé de son compte) le
/// relais de secours de la province `province` à l'époque `epoch` (vérifié par le relais
/// de la province, qui a le secret du monde).
pub fn follow_token(
    secret: &[u8; 32],
    room: u64,
    province: [i32; 2],
    pseudo: &str,
    signer: &[u8; 32],
    epoch: u64,
) -> [u8; 32] {
    use hmac::Mac;
    let mut m = hmac::Hmac::<sha2::Sha256>::new_from_slice(secret).expect("clé");
    m.update(b"minelib/province/secours");
    m.update(&room.to_le_bytes());
    m.update(&province[0].to_le_bytes());
    m.update(&province[1].to_le_bytes());
    m.update(pseudo.to_ascii_lowercase().as_bytes());
    m.update(signer);
    m.update(&epoch.to_le_bytes());
    m.finalize().into_bytes().into()
}

/// (v143) Jeton du relais du monde qui fait d'un joueur (pseudo, clé de son compte) l'hôte de
/// la province `province` d'un pays (`size` régions de côté, époque `epoch`), ou de son
/// relais de secours (vérifié par le relais du pays, qui a le secret du monde).
#[allow(clippy::too_many_arguments)]
pub fn child_token(
    secret: &[u8; 32],
    room: u64,
    province: [i32; 2],
    size: i32,
    pseudo: &str,
    signer: &[u8; 32],
    epoch: u64,
    standby: bool,
) -> [u8; 32] {
    use hmac::Mac;
    let mut m = hmac::Hmac::<sha2::Sha256>::new_from_slice(secret).expect("clé");
    m.update(b"minelib/province/pays");
    m.update(&room.to_le_bytes());
    m.update(&province[0].to_le_bytes());
    m.update(&province[1].to_le_bytes());
    m.update(&size.to_le_bytes());
    m.update(pseudo.to_ascii_lowercase().as_bytes());
    m.update(signer);
    m.update(&epoch.to_le_bytes());
    m.update(&[standby as u8]);
    m.finalize().into_bytes().into()
}

/// Relais d'une région d'un monde.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ShardInfo {
    pub region: [i32; 2],
    /// Rang dans la région (plusieurs relais par région peuplée).
    pub slot: u16,
    pub node: [u8; 32],
    pub addr: String,
    pub key: [u8; 32],
    /// Clé du compte de l'hôte (il signe ce qu'il publie quand il est l'hôte principal
    /// d'une région souveraine).
    pub signer: [u8; 32],
    /// Époque de la région souveraine (0 : pas souveraine, les modifications vont au
    /// relais du monde).
    pub epoch: u64,
}

impl ShardInfo {
    /// Le même relais (son époque peut avoir changé : pas de quoi s'y reconnecter).
    pub fn same_relay(&self, other: &ShardInfo) -> bool {
        (
            self.region,
            self.slot,
            self.node,
            &self.addr,
            self.key,
            self.signer,
        ) == (
            other.region,
            other.slot,
            other.node,
            &other.addr,
            other.key,
            other.signer,
        )
    }
}

/// Époque d'une région souveraine (voir `crate::sovereign`), dite aux hôtes de la région.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Sov {
    pub epoch: u64,
    /// Rang (`ShardInfo::slot`) de l'hôte principal.
    pub primary: u16,
    /// Premier rang de l'époque.
    pub first: u64,
    /// Ce que le relais du monde a déjà archivé : rang suivant et empreinte. Un hôte qui
    /// arrive en cours d'époque vérifie à partir de là.
    pub base: u64,
    pub chain: [u8; 32],
    /// Date (ms) en dessous de laquelle une modification est périmée dans l'époque.
    pub floor_t: u64,
}

/// Nom sous lequel le relais de rang `slot` entre chez les autres relais de sa région
/// (jamais un pseudo de joueur : `#` n'y est pas permis).
pub fn shard_peer_name(slot: u16) -> String {
    format!("#relais{slot}")
}

/// Le relais de la région que prend le joueur `pseudo` parmi `list` : toujours le même
/// pour un joueur, les joueurs répartis entre les relais, et quand un relais s'en va seuls
/// ses joueurs changent (chacun garde le sien tant qu'il est là).
pub fn shard_for<'a>(list: &'a [ShardInfo], pseudo: &str) -> Option<&'a ShardInfo> {
    use sha2::Digest;
    list.iter().max_by_key(|i| {
        let mut h = sha2::Sha256::new();
        h.update(pseudo.to_ascii_lowercase().as_bytes());
        h.update(i.key);
        h.update(i.slot.to_le_bytes());
        let d: [u8; 32] = h.finalize().into();
        u64::from_le_bytes(d[..8].try_into().expect("8 octets"))
    })
}

/// (v155) Ce que signe le relais du monde (avec sa clé des certificats) dans un billet pour
/// les relais de région : le monde, le pseudo, la fin de validité. Les hôtes des régions le
/// vérifient avec la clé publique du relais du monde ; ils ne savent pas en faire.
pub fn ticket_msg(room: u64, pseudo: &str, expires: u64) -> Vec<u8> {
    let mut m = b"minelib/billet".to_vec();
    m.extend_from_slice(&room.to_le_bytes());
    m.extend_from_slice(pseudo.to_ascii_lowercase().as_bytes());
    m.push(0);
    m.extend_from_slice(&expires.to_le_bytes());
    m
}

/// (v155) Un billet signé par le relais du monde dont la clé publique est `root`.
pub fn ticket_ok(root: &[u8; 32], room: u64, pseudo: &str, expires: u64, sig: &[u8]) -> bool {
    use ed25519_dalek::Verifier;
    let Ok(key) = ed25519_dalek::VerifyingKey::from_bytes(root) else {
        return false;
    };
    let Ok(sig) = ed25519_dalek::Signature::from_slice(sig) else {
        return false;
    };
    key.verify(&ticket_msg(room, pseudo, expires), &sig).is_ok()
}

/// (v155) Clé d'une province (ou d'un pays) : dérivée de celle de son pays, ou du secret du
/// monde pour celles du relais du monde. Elle sert à vérifier les jetons de ceux qui y
/// entrent (son relais de secours, ses provinces, les relais de ses régions) ; seuls elle,
/// son pays (et ceux au-dessus) et le relais du monde savent en faire. Avant, chaque hôte
/// recevait le secret du monde, et pouvait faire les jetons de n'importe quelle province.
pub fn province_key(parent: &[u8; 32], room: u64, province: [i32; 2], size: i32) -> [u8; 32] {
    use hmac::Mac;
    let mut m = hmac::Hmac::<sha2::Sha256>::new_from_slice(parent).expect("clé");
    m.update(b"minelib/province/cle");
    m.update(&room.to_le_bytes());
    m.update(&province[0].to_le_bytes());
    m.update(&province[1].to_le_bytes());
    m.update(&size.to_le_bytes());
    m.finalize().into_bytes().into()
}

#[cfg(test)]
mod map_tests {
    use super::*;

    /// (v318) La carte bouclée : de part et d'autre de sa limite, les chunks, zones et régions
    /// voisins restent voisins ; loin d'elle, rien ne change.
    #[test]
    fn neighbourhoods_go_across_the_edge_of_the_map() {
        let h = (LAP_CHUNKS / 2) as i32;
        assert_eq!(h, 67_108_860);
        assert_eq!(wrap_chunk(h as i64), -h);
        assert_eq!(wrap_chunk(-(h as i64) - 1), h - 1);
        assert_eq!(chunk_gap(-h, h - 1), 1);
        assert_eq!(chunk_gap(h - 1, -h), -1);
        assert!(chunks_within([h - 1, 5], [-h, 5], 1));
        assert!(!chunks_within([h - 3, 5], [-h, 5], 1));
        let xs: Vec<i32> = cells_around(h - 2, 4, 1).collect();
        assert_eq!(xs, vec![h - 6, h - 5, h - 4, h - 3, h - 2, h - 1, -h, -h + 1, -h + 2]);
        // Les zones pavent la carte : celles de part et d'autre de la limite.
        let zs: Vec<i32> = cells_around(h - 1, 4, ZONE).collect();
        assert_eq!(zs, vec![(h - 5).div_euclid(ZONE), (h - 1).div_euclid(ZONE), -h / ZONE]);
        // Les régions non : les deux morceaux de région du bord.
        let rs: Vec<i32> = cells_around(h - 1, 16, REGION).collect();
        assert_eq!(rs, vec![region_of([h - 1, 0])[0], region_of([-h, 0])[0]]);
        assert_eq!(regions_around([h - 1, 0], 16).count(), 2 * 2);
        // Loin de la limite, comme avant.
        assert_eq!(cells_around(100, 16, REGION).collect::<Vec<_>>(), vec![2, 3]);
        assert_eq!(zones_around([0, 0], 12).count(), 7 * 7);
        // Places.
        let half = MAP_HALF;
        assert_eq!(chunk_at(half - 0.5, 0.0), [h - 1, 0]);
        assert_eq!(chunk_at(half + 0.5, -half), [-h, -h]);
        assert_eq!(wrap_place(half), -half);
        assert_eq!(place_gap(-half + 0.25, half - 0.25), 0.5);
        assert!(sane_place([half - 1.0, 70.0, -half]));
        assert!(!sane_place([2.0 * half, 70.0, 0.0]));
        assert!(!sane_place([f64::NAN, 70.0, 0.0]));
        // Une boîte à cheval sur la limite.
        assert!(chunk_between(-h, h - 2, h + 1));
        assert!(chunk_between(h - 1, h - 2, h + 1));
        assert!(!chunk_between(-h + 5, h - 2, h + 1));
        assert!(chunk_between(3, -2, 5) && !chunk_between(6, -2, 5));
    }
}

#[cfg(test)]
mod version_tests {
    #[test]
    fn reads_the_game_version_in_the_hello() {
        assert_eq!(super::client_version("minelib 0.1.0 v95"), 95);
        // (Dépôt) Le mot ajouté à la fin du bonjour ne change pas la version lue.
        assert_eq!(super::client_version("minelib 0.1.0 v370 niveau"), 370);
        assert_eq!(super::client_version("minelib-garant 0.1.0 v7"), 7);
        assert_eq!(super::client_version("minelib 0.1.0"), 0);
        assert_eq!(super::client_version("relais minelib 0.1.0"), 0);
    }
}

#[cfg(test)]
mod lookalike_tests {
    use super::*;

    /// (v271) « Je n'arrive pas à ajouter mon pote 1side » : il s'appelle « lside ». Les
    /// variantes d'un pseudo par ses lettres qui se ressemblent, et le message du relais qui
    /// propose la bonne (et que le jeu relit pour un bouton « Ajouter »).
    #[test]
    fn a_lookalike_pseudo_is_proposed() {
        let v = lookalikes("1side", 64);
        assert_eq!(v[0], "1side");
        assert!(v.contains(&"lside".to_string()), "{v:?}");
        assert!(v.contains(&"iside".to_string()));
        assert!(v.contains(&"lslde".to_string()));
        assert_eq!(lookalikes("Fox", 64), vec!["fox".to_string(), "f0x".to_string()]);
        assert!(lookalikes("1111111111111111", 256).len() <= 256);
        let m = unknown_player("1side", Some("lside"));
        assert_eq!(
            m,
            "Joueur « 1side » inconnu. Voulais-tu dire « lside » (un L minuscule, pas le chiffre 1) ?"
        );
        assert_eq!(suggested_player(&m), Some("lside"));
        assert_eq!(unknown_player("1side", None), "Joueur « 1side » inconnu.");
        assert_eq!(suggested_player("Joueur « 1side » inconnu."), None);
        let m = unknown_player("lnes", Some("Ines"));
        assert!(m.ends_with("« Ines » (un I majuscule, pas un L minuscule) ?"), "{m}");
    }
}

#[cfg(test)]
mod push_tests {
    use super::*;

    /// (v307) Ce que le relais envoie de lui-même pour les tunnels, les passeurs et les
    /// journaux n'est jamais pris pour la réponse à une demande en cours. (Les v301 et
    /// v304 l'avaient oublié : un jeu qui attendait une réponse recevait « réponse
    /// inattendue ».) (v352) Ni ce qu'il dit à l'accueil, juste avant la réponse de la
    /// première requête : les v349 et v350 l'avaient oublié à leur tour.
    #[test]
    fn what_the_relay_sends_on_its_own_is_never_taken_for_a_reply() {
        for r in [
            Response::TunnelWay {
                node: [1; 32],
                route: 2,
                host: false,
                own: false,
                passeurs: Vec::new(),
                turn: None,
            },
            Response::PasseursKnown { n: 1 },
            Response::PasseurLink {
                lot: 1,
                route: 1,
                seal: [0; 32],
                dir: 0,
                addr: [1, 2, 3, 4],
                port: 5,
            },
            Response::NetLogWanted { on: true },
            Response::PasseurTask {
                lot: 1,
                routes: Vec::new(),
            },
            Response::RelayLevel { level: RELAY_LEVEL },
            Response::WorldsForgotten { worlds: Vec::new() },
        ] {
            assert!(r.is_push(), "{r:?}");
        }
        assert!(!Response::MapSources { source: None }.is_push());
        assert!(!Response::MapsToKeep { list: Vec::new() }.is_push());
    }

    /// (Propriétaire) Un acte se vérifie avec la clé du propriétaire qui l'a signé, pour lui
    /// seul : une autre clé (même valable), un acte changé d'un octet, ou une clé que le jeu
    /// ne connaît pas, et c'est non. Le pseudo `CERTIFIER` reste le repli tant qu'aucune clé
    /// n'est inscrite dans le jeu.
    #[test]
    fn an_owner_act_is_verified_by_the_owner_key_only() {
        use ed25519_dalek::{Signer, SigningKey};
        let owner = SigningKey::from_bytes(&[77; 32]);
        let stranger = SigningKey::from_bytes(&[78; 32]);
        let pk = owner.verifying_key().to_bytes();
        let act = OwnerAct {
            relay: [1; 32],
            when: 1_795_900_000,
            nonce: [2; 16],
            what: OwnerWhat::Certify { sig: [3; 32], on: true },
        };
        let acte = postcard::to_allocvec(&act).unwrap();
        let sig = owner.sign(&owner_signed(&acte)).to_bytes().to_vec();
        assert!(!owner_verify(&pk, &acte, &sig), "clé pas encore connue du jeu");
        add_owner_key_for_tests(pk);
        assert!(owner_verify(&pk, &acte, &sig));
        let mut changed = acte.clone();
        *changed.last_mut().unwrap() ^= 1;
        assert!(!owner_verify(&pk, &changed, &sig));
        let other = stranger.sign(&owner_signed(&acte)).to_bytes().to_vec();
        assert!(!owner_verify(&pk, &acte, &other));
        assert!(!owner_verify(&stranger.verifying_key().to_bytes(), &acte, &other), "pas une clé du propriétaire");
        assert!(!owner_verify(&pk, &acte, &sig[..63]));
        // Ce que signe une clé de secours change avec chaque champ.
        let base = recovery_signed(&[1; 32], "Fox", &[2; 32], b"coffre", 10);
        assert_eq!(base, recovery_signed(&[1; 32], "fox", &[2; 32], b"coffre", 10));
        for other in [
            recovery_signed(&[9; 32], "Fox", &[2; 32], b"coffre", 10),
            recovery_signed(&[1; 32], "Fax", &[2; 32], b"coffre", 10),
            recovery_signed(&[1; 32], "Fox", &[3; 32], b"coffre", 10),
            recovery_signed(&[1; 32], "Fox", &[2; 32], b"coffrf", 10),
            recovery_signed(&[1; 32], "Fox", &[2; 32], b"coffre", 11),
        ] {
            assert_ne!(base, other);
        }
        // Aucune clé inscrite dans le jeu : le pseudo d'avant (et lui seul) certifie encore.
        assert_eq!(owner_by_pseudo(), OWNER_KEYS.is_empty());
        assert_eq!(can_certify("fox"), OWNER_KEYS.is_empty());
        assert!(!can_certify("Haumax"));
        // (v469) Les clés inscrites sont de vraies clés publiques Ed25519, et une fois l'une
        // d'elles inscrite, le pseudo ne certifie plus rien.
        for k in OWNER_KEYS {
            assert!(ed25519_dalek::VerifyingKey::from_bytes(k).is_ok(), "clé publique Ed25519");
            assert!(is_owner_key(k));
        }
        assert!(!OWNER_KEYS.is_empty(), "la clé du portable de Viendax est inscrite");
        assert!(!owner_by_pseudo() && !can_certify("Fox"));
    }
}