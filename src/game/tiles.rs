//! What Bedrock wants to know about chests, signs, beds and other blocks besides their state.
use crate::data::Bedrock;
use crate::items::COLORS;
use crate::java::{Java, State};
use crate::nbt::Tag;

/// Blocks without such data in Java that need some in Bedrock.
pub fn only_in_bedrock(s: &State) -> bool {
    let n = s.name.as_str();
    n.starts_with("potted_") || n == "flower_pot" || n.ends_with("_bed") || n.ends_with("cauldron") || matches!(n, "piston" | "sticky_piston")
}
/// The names of the colors of signs, as numbers.
fn sign_color(name: &str) -> i32 {
    let rgb = match COLORS.iter().position(|c| *c == name) {
        Some(15) | None => 0,
        Some(i) => {
            const RGB: [i32; 15] = [
                16383998, 16351261, 13061821, 3847130, 16701501, 8439583, 15961002, 4673362, 10329495, 1481884, 8991416, 3949738, 8606770,
                6192150, 11546150,
            ];
            RGB[i]
        }
    };
    rgb | 0xFFu32.wrapping_shl(24) as i32
}
/// Cuts a line off where Java would, counting letters as 6 pixels wide except for the narrow ones.
fn cut(line: &str, width: u32) -> String {
    let (mut out, mut used, mut code) = (String::new(), 0, false);
    for c in line.chars() {
        if code || c == '§' {
            code = !code;
        } else {
            used += match c {
                'i' | '!' | ',' | '.' | '\'' | ':' | ';' | '|' => 2,
                'l' | '`' => 3,
                'I' | 't' | ' ' | '[' | ']' | '"' => 4,
                'f' | 'k' | '(' | ')' | '<' | '>' | '{' | '}' | '*' => 5,
                '@' | '~' => 7,
                c if c.is_ascii() => 6,
                _ => 9,
            };
        }
        if used > width {
            break;
        }
        out.push(c);
    }
    out
}
/// Four lines for a sign. What is too long for a line goes on in the next one, as the client shows it.
pub fn wrap(text: &str, width: u32) -> [String; 4] {
    let clean: String = text.chars().filter(|c| *c == '\n' || !c.is_control()).filter(|c| *c != '§').collect();
    let mut out: [String; 4] = Default::default();
    let mut n = 0;
    for line in clean.split('\n') {
        let mut rest = line;
        while n < 4 {
            let mut part = cut(rest, width);
            // rather between two words
            if part.len() < rest.len()
                && let Some(space) = part.rfind(' ').filter(|i| *i > 0)
            {
                part.truncate(space + 1);
            }
            rest = &rest[part.len()..];
            out[n] = part.trim_end().into();
            n += 1;
            if rest.is_empty() || part.is_empty() {
                break;
            }
        }
    }
    out
}
fn sign_side(java: &Java, t: Option<&Tag>, width: u32) -> Tag {
    let empty = Tag::map();
    let t = t.unwrap_or(&empty);
    let lines: Vec<String> = t.get("messages").map_or(&[][..], Tag::list).iter().map(|l| cut(&java.show(l), width)).collect();
    Tag::map()
        .with("Text", lines.join("\n").trim_end_matches('\n'))
        .with("SignTextColor", sign_color(t.str("color").unwrap_or("black")))
        .with("IgnoreLighting", t.int("has_glowing_text") as i8)
}
/// An item the way it is saved, for blocks that show items.
pub fn item(java: &Java, game: &Bedrock, t: &Tag) -> Tag {
    let id = t.str("id").unwrap_or("").trim_start_matches("minecraft:");
    let item = game.item(java.item(id));
    let name = game.name_of(item.id).filter(|_| item.id != 0).map_or(String::new(), |n| format!("minecraft:{n}"));
    let count = if name.is_empty() { 0 } else { t.int("count").clamp(1, 64) };
    Tag::map().with("Name", name).with("Count", count as i8).with("Damage", item.data as i16).with("WasPickedUp", 0i8)
}
fn face(s: &State) -> i8 {
    ["down", "up", "north", "south", "west", "east"].iter().position(|f| s.is("facing", f)).unwrap_or(1) as i8
}

/// `kind` is Java's name for the kind of data, empty if Java has none for this block.
pub fn tag(java: &Java, game: &Bedrock, s: &State, [x, y, z]: [i32; 3], kind: &str, nbt: Option<&Tag>) -> Option<Tag> {
    let empty = Tag::map();
    let n = nbt.unwrap_or(&empty);
    let name = s.name.as_str();
    let id = match kind {
        "" if name.ends_with("_bed") => "Bed".into(),
        "" if name.ends_with("cauldron") => "Cauldron".into(),
        "" if name.ends_with("piston") => "PistonArm".into(),
        "" => "FlowerPot".into(),
        "enchanting_table" => "EnchantTable".into(),
        "jigsaw" => "JigsawBlock".into(),
        "piston" => return None,
        "trapped_chest" => "Chest".into(),
        "potent_sulfur" => "PotentSulfurBlock".into(),
        k => k.split('_').map(|w| w[..1].to_uppercase() + &w[1..]).collect::<String>(),
    };
    let mut t = Tag::map().with("x", x).with("y", y).with("z", z).with("id", id.as_str());
    let color = |suffix: &str| COLORS.iter().position(|c| name.strip_suffix(suffix) == Some(c)).unwrap_or(0) as i32;
    match id.as_str() {
        "Bed" => t.set("color", color("_bed") as i8),
        "Sign" | "HangingSign" => {
            let width = if id == "Sign" { 90 } else { 60 };
            t.set("FrontText", sign_side(java, n.get("front_text"), width));
            t.set("BackText", sign_side(java, n.get("back_text"), width));
            t.set("IsWaxed", n.int("is_waxed") as i8);
        }
        "Chest" => {
            let left = match s.get("type") {
                Some("left") => true,
                Some("right") => false,
                _ => return Some(t),
            };
            let d = if left { 1 } else { -1 };
            let (dx, dz) = match s.get("facing") {
                Some("east") => (0, d),
                Some("west") => (0, -d),
                Some("south") => (-d, 0),
                _ => (d, 0),
            };
            t.set("pairx", x + dx);
            t.set("pairz", z + dz);
            if !left {
                t.set("pairlead", 1);
            }
        }
        "Banner" => {
            let base = name.strip_suffix("_wall_banner").or(name.strip_suffix("_banner")).unwrap_or("white");
            t.set("Base", 15 - COLORS.iter().position(|c| *c == base).unwrap_or(0) as i32);
            if let Some(p) = n.get("patterns").filter(|p| !p.list().is_empty()) {
                t.set("Patterns", java.patterns(p));
            }
        }
        "Skull" => {
            if let Some(r) = s.get("rotation").and_then(|r| r.parse::<f32>().ok()) {
                t.set("Rotation", r * 22.5);
            }
            t.set("MouthMoving", s.is("powered", "true"));
        }
        "ShulkerBox" => t.set("facing", face(s)),
        "Campfire" => {
            for i in n.get("Items").map_or(&[][..], Tag::list) {
                t.set(&format!("Item{}", i.int("Slot") + 1), item(java, game, i));
            }
        }
        "Shelf" => {
            let mut all = vec![item(java, game, &empty); 3];
            for i in n.get("Items").map_or(&[][..], Tag::list) {
                if let Some(slot) = all.get_mut(i.int("Slot") as usize) {
                    *slot = item(java, game, i);
                }
            }
            t.set("Items", all);
        }
        "MobSpawner" => {
            for k in ["MaxNearbyEntities", "RequiredPlayerRange", "SpawnCount", "MaxSpawnDelay", "Delay", "SpawnRange", "MinSpawnDelay"] {
                if let Some(v) = n.get(k) {
                    t.set(k, v.clone());
                }
            }
            let mob = n.get("SpawnData").and_then(|d| d.get("entity")).and_then(|e| e.str("id")).unwrap_or("");
            let mob = mob.trim_start_matches("minecraft:");
            if let Some(k) = java.tables.kinds.iter().find(|k| k.name == mob) {
                t.set("EntityIdentifier", format!("minecraft:{}", k.bedrock));
                t.set("DisplayEntityWidth", k.width);
                t.set("DisplayEntityHeight", k.height);
                t.set("DisplayEntityScale", 1.0f32);
            }
            t.set("isMovable", 1i8);
        }
        "EndGateway" => {
            t.set("Age", n.int("Age"));
            let exit = n.get("exit_portal").or_else(|| n.get("ExitPortal"));
            let exit = match exit {
                Some(Tag::Ints(l)) if l.len() == 3 => l.clone(),
                _ => vec![0; 3],
            };
            t.set("ExitPortal", exit.into_iter().map(Tag::Int).collect::<Vec<_>>());
        }
        "Lectern" => {
            let has = s.is("has_book", "true");
            t.set("isMovable", 1i8);
            t.set("hasBook", has);
            if has {
                let book = n.get("Book").unwrap_or(&empty);
                let page = |p: &Tag| Tag::map().with("photoname", "").with("text", java.show(p.get("raw").unwrap_or(p)));
                let parts = book.get("components");
                let written = parts.and_then(|c| c.get("minecraft:written_book_content").or_else(|| c.get("minecraft:writable_book_content")));
                let mut pages: Vec<Tag> = written.and_then(|w| w.get("pages")).map_or(&[][..], Tag::list).iter().take(50).map(page).collect();
                if pages.is_empty() {
                    pages.push(Tag::map().with("photoname", "").with("text", ""));
                }
                t.set("totalPages", pages.len() as i32);
                t.set("page", n.int("Page") / 2 * 2);
                t.set(
                    "book",
                    Tag::map()
                        .with("Name", "minecraft:written_book")
                        .with("Count", 1i8)
                        .with("Damage", 0i16)
                        .with("WasPickedUp", 0i8)
                        .with("tag", Tag::map().with("pages", pages).with("author", "").with("title", "").with("generation", 0i32)),
                );
            }
        }
        "DecoratedPot" => {
            let sherds = n.get("sherds");
            let of = |side: &str| -> Tag {
                let one = sherds.and_then(|s| s.get(side)).and_then(|i| i.str("id").or(i.text())).unwrap_or("minecraft:brick");
                one.into()
            };
            t.set("sherds", ["back", "left", "right", "front"].map(of).to_vec());
        }
        "Cauldron" => {
            t.set("isMovable", 0i8);
            t.set("PotionId", -1i16);
            t.set("PotionType", -1i16);
            t.set("Items", Tag::List(vec![]));
        }
        "PistonArm" => {
            let out = s.is("extended", "true");
            for k in ["Progress", "LastProgress"] {
                t.set(k, out as u8 as f32);
            }
            for k in ["NewState", "State"] {
                t.set(k, out as i8 * 2);
            }
            t.set("Sticky", name == "sticky_piston");
            t.set("isMovable", 0i8);
        }
        "FlowerPot" => {
            t.set("isMovable", 1i8);
            if let Some(plant) = name.strip_prefix("potted_") {
                let plant = match plant {
                    "azalea_bush" => "azalea",
                    "flowering_azalea_bush" => "flowering_azalea",
                    "bamboo" => "bamboo_sapling",
                    "dead_bush" => "deadbush",
                    p => p,
                };
                let states = match plant {
                    p if p.ends_with("_sapling") => Tag::map().with("age_bit", 0i8),
                    "cactus" => Tag::map().with("age", 0),
                    "mangrove_propagule" => Tag::map().with("hanging", 0i8).with("propagule_stage", 0),
                    _ => Tag::map(),
                };
                // the version of the game that these names are from: 1.21.60
                t.set("PlantBlock", Tag::map().with("name", format!("minecraft:{plant}")).with("states", states).with("version", 18168865));
            }
        }
        _ => {}
    }
    Some(t)
}
