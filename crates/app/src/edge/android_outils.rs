//! (v502) Ce que le navigateur des écrans d'Android (`android.rs`) calcule sans Android : les
//! touches du jeu en codes d'Android, les images d'Android en images d'Edge. À part pour être
//! essayé sur PC (`android.rs` ne se compile que pour Android).

use super::proto;

/// Une touche nommée par le jeu (`proto::key_event`) : son code d'Android et ses touches de
/// modification (`KeyEvent.META_…`).
pub fn touche(nom: &str) -> Option<(i32, i32)> {
    let t = proto::key_event(nom)?;
    let code = match t.vk {
        0x08 => 67,                         // KEYCODE_DEL (retour arrière)
        0x09 => 61,                         // KEYCODE_TAB
        0x0D => 66,                         // KEYCODE_ENTER
        0x1B => 111,                        // KEYCODE_ESCAPE
        0x20 => 62,                         // KEYCODE_SPACE
        0x23 => 123,                        // KEYCODE_MOVE_END
        0x24 => 122,                        // KEYCODE_MOVE_HOME
        0x25 => 21,                         // KEYCODE_DPAD_LEFT
        0x26 => 19,                         // KEYCODE_DPAD_UP
        0x27 => 22,                         // KEYCODE_DPAD_RIGHT
        0x28 => 20,                         // KEYCODE_DPAD_DOWN
        0x2E => 112,                        // KEYCODE_FORWARD_DEL
        v @ 0x30..=0x39 => 7 + (v - 0x30),  // KEYCODE_0 …
        v @ 0x41..=0x5A => 29 + (v - 0x41), // KEYCODE_A …
        _ => return None,
    };
    let mut meta = 0;
    if t.modifiers & 2 != 0 {
        meta |= 0x1000 | 0x2000; // META_CTRL_ON | META_CTRL_LEFT_ON
    }
    if t.modifiers & 8 != 0 {
        meta |= 0x1 | 0x40; // META_SHIFT_ON | META_SHIFT_LEFT_ON
    }
    Some((code, meta))
}

/// Une image de `w` × `h` dont chaque ligne fait `pas` octets tient-elle dans `taille` octets ?
/// (La dernière ligne peut être plus courte que `pas`.)
pub fn image_valable(w: usize, h: usize, pas: usize, taille: usize) -> bool {
    let ligne = w.saturating_mul(4);
    w > 0
        && h > 0
        && w <= 4096
        && h <= 4096
        && pas >= ligne
        && pas
            .checked_mul(h - 1)
            .and_then(|x| x.checked_add(ligne))
            .is_some_and(|n| n <= taille)
}

/// Les pixels RGBA (`pas` octets par ligne) en BGRA serrés, comme les images d'Edge.
pub fn bgra(src: &[u8], w: usize, h: usize, pas: usize) -> Vec<u8> {
    let ligne = w * 4;
    let mut px = vec![0u8; ligne * h];
    for (y, dst) in px.chunks_exact_mut(ligne).enumerate() {
        let s = &src[y * pas..y * pas + ligne];
        for (d, s) in dst.chunks_exact_mut(4).zip(s.chunks_exact(4)) {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = s[3];
        }
    }
    px
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Les touches du jeu ont leur code d'Android, avec Ctrl et Maj ; une touche inconnue n'en a
    /// pas.
    #[test]
    fn les_touches_ont_leur_code_d_android() {
        assert_eq!(touche("enter"), Some((66, 0)));
        assert_eq!(touche("back"), Some((67, 0)));
        assert_eq!(touche("char:k"), Some((29 + 10, 0)));
        assert_eq!(touche("char:5"), Some((12, 0)));
        assert_eq!(touche("space"), Some((62, 0)));
        assert_eq!(touche("ctrl+a"), Some((29, 0x3000)));
        assert_eq!(touche("shift+left"), Some((21, 0x41)));
        assert_eq!(touche("ctrl+shift+right"), Some((22, 0x3041)));
        assert_eq!(touche("escape"), Some((111, 0)));
        assert_eq!(touche("inconnue"), None);
    }

    /// Une image valable tient dans son tampon (la dernière ligne sans sa marge) ; une image qui
    /// en sortirait est refusée ; les couleurs passent de RGBA à BGRA, sans la marge des lignes.
    #[test]
    fn les_images_d_android_deviennent_celles_d_edge() {
        assert!(image_valable(2, 2, 8, 16));
        assert!(image_valable(2, 2, 12, 12 + 8));
        assert!(!image_valable(2, 2, 12, 12 + 7));
        assert!(!image_valable(2, 2, 4, 16));
        assert!(!image_valable(0, 2, 8, 16));
        assert!(!image_valable(5000, 1, 20000, 20000));
        let src = [
            1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 0, 0, // ligne 1 + marge
            9, 10, 11, 12, 13, 14, 15, 16, // ligne 2
        ];
        assert!(image_valable(2, 2, 12, src.len()));
        assert_eq!(
            bgra(&src, 2, 2, 12),
            vec![3, 2, 1, 4, 7, 6, 5, 8, 11, 10, 9, 12, 15, 14, 13, 16]
        );
    }
}
