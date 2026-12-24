//! Names and UUIDs of Bedrock players, chosen so that they can never be those of a Java player.
use crate::auth::Identity;
use sha2::{Digest, Sha256};

pub const DEFAULT_PREFIX: &str = ".";
const MAX_NAME: usize = 16;

/// The server refuses these because they'd be hard to write in commands.
fn usable(c: char) -> bool {
    c.is_ascii_graphic() && !"@\"'\\/".contains(c)
}
/// A prefix that makes all names different from Java names, which have only letters, digits and `_`.
pub fn good_prefix(p: &str) -> bool {
    (1..=6).contains(&p.len()) && p.chars().all(usable) && p.chars().any(|c| !c.is_ascii_alphanumeric() && c != '_')
}
/// The name in the game. `taken` says whether someone else who is online has it.
pub fn name(prefix: &str, real: &str, uuid: u128, taken: impl Fn(&str) -> bool) -> String {
    let plain: String = real.trim().chars().map(|c| if usable(c) { c } else { '_' }).take(MAX_NAME - prefix.len()).collect();
    let name = format!("{prefix}{plain}");
    if !plain.is_empty() && !taken(&name) {
        return name;
    }
    let end = format!("~{:04x}", Sha256::digest(uuid.to_be_bytes())[..2].iter().fold(0, |n, b| n << 8 | *b as u32));
    let keep: String = plain.chars().take(MAX_NAME - prefix.len() - end.len()).collect();
    format!("{prefix}{keep}{end}")
}
/// Verified players have the number of their Xbox account behind 64 zero bits, as GeyserMC's Floodgate does it. Java
/// accounts have version 4 and players without an account version 3, so neither can ever get such a UUID. Someone who wasn't
/// verified gets one of another kind (version 8) from the name, so they can't get what belongs to a verified player.
pub fn uuid(who: &Identity) -> u128 {
    match who.xuid {
        Some(x) => x as u128,
        None => {
            let h = Sha256::new().chain_update("unverified Bedrock player ").chain_update(who.name.to_lowercase()).finalize();
            let n = h[..16].iter().fold(0u128, |n, b| n << 8 | *b as u128);
            n & !(0xf << 76 | 3 << 62) | 8 << 76 | 2 << 62
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::Secret;

    #[test]
    fn no_name_is_a_java_name() {
        for bad in ["", "a", "BE_", "x1", "@", "..... ..", "\n", "ü", "/", "toolong."] {
            assert!(!good_prefix(bad), "{bad:?}");
        }
        for prefix in [".", "*", "BE-"] {
            assert!(good_prefix(prefix));
            for real in ["Steve", "", "a b", "Notch\n", "§4Admin", "@a", "12345678901234567890", "日本", "../../x"] {
                for taken in [false, true] {
                    let n = name(prefix, real, 5, |_| taken);
                    assert!((2..=16).contains(&n.len()) && n.starts_with(prefix) && n.chars().all(usable), "{n:?}");
                }
            }
        }
        assert_eq!(name(".", "Cool Player", 5, |_| false), ".Cool_Player");
        assert_ne!(name(".", "Cool Player", 5, |_| true), name(".", "Cool Player", 6, |_| true));
    }
    #[test]
    fn no_uuid_is_a_java_uuid() {
        let key = Secret::new().public();
        let version = |u: u128| (u >> 76) & 15;
        let real = uuid(&Identity { name: "Steve".into(), xuid: Some(2535400000000000), key });
        let claimed = uuid(&Identity { name: "Steve".into(), xuid: None, key });
        assert_eq!((real, version(real), version(claimed), claimed >> 62 & 3), (2535400000000000, 0, 8, 2));
        assert_eq!(claimed, uuid(&Identity { name: "sTEVE".into(), xuid: None, key }));
    }
}
