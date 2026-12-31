//! Recipes: what the crafting book, the furnaces and the stonecutter know.
//!
//! A Bedrock client only lets a player take a result out of a grid if it knows a recipe for it. Java tells the recipes that a
//! player has unlocked. For all others, such as fireworks, the client gets a recipe as soon as the server shows a result.
use super::Game;
use crate::data::Bedrock;
use crate::ids;
use crate::io::{Bad, Writer};
use crate::items::Stack;
use crate::java::{Java, JavaReader};
use crate::session::Session;
use std::collections::{HashMap, HashSet};

/// What can be used for one place of a recipe, by Java's numbers. Empty for a place that stays empty.
type Choice = Vec<i32>;
#[derive(Clone, Debug)]
struct Recipe {
    /// 0 if the places don't matter.
    width: usize,
    cells: Vec<Choice>,
    gives: Stack,
    /// Where it's made, in Bedrock's words.
    station: &'static str,
}
impl Recipe {
    /// If these items, laid out in a square, are this recipe.
    fn fits(&self, grid: &[i32]) -> bool {
        let side = if grid.len() == 9 { 3 } else { 2 };
        if self.width == 0 {
            let mut left: Vec<i32> = grid.iter().copied().filter(|i| *i != 0).collect();
            let take = |c: &Choice, left: &mut Vec<i32>| left.iter().position(|i| c.contains(i)).map(|i| left.swap_remove(i));
            return left.len() == self.cells.len() && self.cells.iter().all(|c| take(c, &mut left).is_some());
        }
        let (w, h) = (self.width, self.cells.len() / self.width);
        if w > side || h > side {
            return false;
        }
        let at = |x: usize, y: usize, mirrored: bool| self.cells.get(y * w + if mirrored { w - 1 - x } else { x });
        let same = |dx: usize, dy: usize, mirrored: bool| {
            (0..side * side).all(|i| {
                let (x, y) = (i % side, i / side);
                let inside = x >= dx && y >= dy && x < dx + w && y < dy + h;
                let choice = if inside { at(x - dx, y - dy, mirrored) } else { None };
                match choice.filter(|c| !c.is_empty()) {
                    Some(c) => c.contains(&grid[i]),
                    None => grid[i] == 0,
                }
            })
        };
        (0..=side - w).any(|dx| (0..=side - h).any(|dy| same(dx, dy, false) || same(dx, dy, true)))
    }
}
struct Cut {
    from: Choice,
    gives: Stack,
}
#[derive(Default)]
pub struct Recipes {
    /// By the numbers that the client uses. The number is Java's, if it's in Java's book.
    known: HashMap<u32, (Option<i32>, Recipe)>,
    /// The client's names of the recipes in Java's book.
    names: HashMap<i32, Vec<String>>,
    last: u32,
    cuts: Vec<Cut>,
    cut_numbers: HashMap<u32, usize>,
    /// Waits to be sent.
    shaped: Vec<Writer>,
    shapeless: Vec<Writer>,
    unlocked: Vec<String>,
    /// The first packet has some more in it.
    started: bool,
    told: HashSet<(Vec<i32>, i32)>,
}
/// Clients crash if they don't know anything for a furnace, says Geyser.
const COOKING: [(&str, &str); 12] = [
    ("raw_iron", "iron_ingot"),
    ("raw_gold", "gold_ingot"),
    ("raw_copper", "copper_ingot"),
    ("sand", "glass"),
    ("cobblestone", "stone"),
    ("clay_ball", "brick"),
    ("beef", "cooked_beef"),
    ("porkchop", "cooked_porkchop"),
    ("chicken", "cooked_chicken"),
    ("potato", "baked_potato"),
    ("kelp", "dried_kelp"),
    ("cactus", "green_dye"),
];
const UPGRADES: [&str; 13] =
    ["sword", "pickaxe", "axe", "shovel", "hoe", "spear", "helmet", "chestplate", "leggings", "boots", "horse_armor", "nautilus_armor", ""];
/// Metals and gems for armor: Java's name, the color of the text, the item.
const MATERIALS: [(&str, &str, &str); 11] = [
    ("quartz", "§h", "quartz"),
    ("iron", "§i", "iron_ingot"),
    ("netherite", "§j", "netherite_ingot"),
    ("redstone", "§m", "redstone"),
    ("copper", "§n", "copper_ingot"),
    ("gold", "§p", "gold_ingot"),
    ("emerald", "§q", "emerald"),
    ("diamond", "§s", "diamond"),
    ("lapis", "§t", "lapis_lazuli"),
    ("amethyst", "§u", "amethyst_shard"),
    ("resin", "§v", "resin_brick"),
];
/// Special recipes that the client has code for. These belong to the cartography table.
const SPECIAL: [u128; 4] = [
    0x8b36268c_1829_483c_a0f1_993b7156a8f2,
    0x442d85ed_8272_4543_a6f1_418f90ded05d,
    0x98c84b38_1085_46bd_b1ce_dd38c159e6cc,
    0x602234e4_cac1_4353_8bb7_b1ebff70024b,
];
/// So many versions of a recipe at most, one for each kind of wood for example.
const MOST: usize = 64;

/// What a "display" shows: all that is possible, and exactly what it is if it's only one thing.
fn display(java: &Java, r: &mut JavaReader, depth: u32) -> Result<(Choice, Stack), Bad> {
    if depth > 8 {
        return Err("a recipe that goes too deep");
    }
    let kind = r.varint()?;
    let one = |id: i32| (vec![id], Stack::new(id, 1));
    let inner = |r: &mut JavaReader| display(java, r, depth + 1);
    Ok(match Java::name(&java.slot_displays, kind) {
        "empty" | "any_fuel" => (vec![], Stack::default()),
        "item" => one(r.varint()?),
        "item_stack" => {
            let s = Stack::read_inside(java, r)?;
            (vec![s.id], s)
        }
        "tag" => (choice(java, r)?, Stack::default()),
        "with_any_potion" => inner(r)?,
        "only_with_component" => {
            let d = inner(r)?;
            r.varint()?;
            d
        }
        "dyed" => {
            inner(r)?;
            inner(r)?
        }
        "with_remainder" => {
            let d = inner(r)?;
            inner(r)?;
            d
        }
        "composite" => {
            let mut all = vec![];
            for _ in 0..r.count(1)? {
                all.extend(inner(r)?.0);
            }
            (all, Stack::default())
        }
        "smithing_trim" => {
            (inner(r)?, inner(r)?);
            if r.varint()? == 0 {
                return Err("a trim pattern without a number");
            }
            (vec![], Stack::default())
        }
        _ => return Err("an unknown way to show a slot"),
    })
}
/// A tag or a list of items.
fn choice(java: &Java, r: &mut JavaReader) -> Result<Choice, Bad> {
    match r.varint()? {
        0 => Ok(java.item_tags.get(r.id()?).cloned().unwrap_or_default()),
        n => (1..n).map(|_| r.varint()).collect(),
    }
}
/// How an ingredient is written: nothing, an item, or a tag that the client knows.
enum Part {
    Nothing,
    Item(String, u32),
    Tag(String),
}
/// Stands for every kind of the item.
const ANY: i32 = 32767;
/// Mojang's documentation describes another layout here, the one that clients use in their requests. CloudburstMC's library and
/// gophertunnel agree on this one, and servers that use them are known to work with real clients.
fn write_part(w: &mut Writer, p: &Part) {
    match p {
        Part::Nothing => _ = w.uvar(0).var(ANY).var(0),
        Part::Item(name, data) => _ = w.uvar(1).str("name").str(name).var(*data as i32).var(1),
        Part::Tag(name) => _ = w.uvar(1).str("item_tag").str(name).var(ANY).var(1),
    }
}
fn part(game: &Bedrock, id: i32) -> Part {
    let item = game.item(id);
    match game.name_of(item.id).filter(|_| item.id != 0) {
        Some(n) => Part::Item(format!("minecraft:{n}"), item.data),
        None => Part::Nothing,
    }
}
/// All that can be used at one place, in the client's words.
fn parts(java: &Java, game: &Bedrock, c: &Choice) -> Vec<Part> {
    if c.len() > 1 {
        let names = || {
            let mut l: Vec<&str> = c.iter().filter_map(|i| game.name_of(game.item(*i).id)).collect();
            l.sort_unstable();
            l
        };
        if let Some(t) = java.tables.tags.get(&names().join(" ")) {
            return vec![Part::Tag(t.clone())];
        }
    }
    if c.is_empty() { vec![Part::Nothing] } else { c.iter().map(|i| part(game, *i)).collect() }
}
fn requirement(w: &mut Writer) {
    // no condition, and an empty list of items that would unlock it
    w.bool(true).var(0).bool(true).uvar(0);
}

impl Game {
    fn next_recipe(&mut self) -> u32 {
        self.recipes.last += 1;
        self.recipes.last
    }
    /// Makes the client's recipes for one of ours and gives their names.
    fn add_recipe(&mut self, java: &Java, id: Option<i32>, r: &Recipe) -> Vec<String> {
        let game = self.data.clone();
        // the client doesn't want to know more about a result than what it is, or the book doesn't show it
        let gives = game.show(java, &r.gives);
        let all: Vec<Vec<Part>> = r.cells.iter().map(|c| parts(java, &game, c)).collect();
        let empty = |p: &Vec<Part>| matches!(p[..], [Part::Nothing]);
        if gives.id == 0 || all.iter().all(empty) {
            return vec![];
        }
        let versions = all.iter().map(Vec::len).max().unwrap_or(0).min(MOST);
        let mut names = vec![];
        for v in 0..versions {
            let number = self.next_recipe();
            let name = format!("gourd:{number}");
            let mut w = Writer::new();
            w.str(&name);
            if r.width > 0 {
                w.var(r.width as i32).var((r.cells.len() / r.width) as i32);
            }
            w.list(all.iter(), |w, p| write_part(w, p.get(v).unwrap_or(&p[0])));
            w.uvar(1);
            game.write_instance(&mut w, &gives);
            w.uuid(0x676f7572_0000_4000_8000_000000000000 | number as u128).str(r.station).var(0);
            if r.width > 0 {
                w.bool(true);
            }
            requirement(&mut w);
            w.uvar(number);
            if r.width > 0 { &mut self.recipes.shaped } else { &mut self.recipes.shapeless }.push(w);
            self.recipes.known.insert(number, (id, r.clone()));
            names.push(name);
        }
        names
    }
    pub fn recipe_packet(&mut self, s: &mut Session, name: &str, r: &mut JavaReader) -> Result<(), Bad> {
        let java = s.java.clone();
        match name {
            "recipe_book_add" => {
                for _ in 0..r.count(5)? {
                    let (id, kind) = (r.varint()?, r.varint()?);
                    let kind = Java::name(&java.recipe_displays, kind);
                    let list = |r: &mut JavaReader| (0..r.count(1)?).map(|_| Ok(display(&java, r, 0)?.0)).collect::<Result<Vec<_>, Bad>>();
                    let mut width = 0;
                    let cells = match kind {
                        "crafting_shaped" => {
                            width = r.varint()?.clamp(1, 3) as usize;
                            r.varint()?;
                            list(r)?
                        }
                        "crafting_shapeless" => list(r)?,
                        "furnace" => (vec![display(&java, r, 0)?.0], display(&java, r, 0)?).0,
                        "stonecutter" => vec![display(&java, r, 0)?.0],
                        "smithing" => (0..3).map(|_| Ok(display(&java, r, 0)?.0)).collect::<Result<_, Bad>>()?,
                        _ => return Err("an unknown kind of recipe"),
                    };
                    let gives = display(&java, r, 0)?.1;
                    let station = display(&java, r, 0)?.1;
                    if kind == "furnace" {
                        (r.varint()?, r.f32()?);
                    }
                    (r.varint()?, r.varint()?);
                    r.opt(|r| (0..r.count(1)?).map(|_| choice(&java, r)).collect::<Result<Vec<_>, _>>())?;
                    r.u8()?;
                    let station = match (kind, Java::name(&java.items, station.id)) {
                        ("furnace", "blast_furnace") => "blast_furnace",
                        ("furnace", "smoker" | "campfire") => "smoker",
                        ("furnace", _) => "furnace",
                        ("crafting_shaped" | "crafting_shapeless", _) => "crafting_table",
                        _ => continue,
                    };
                    if self.recipes.names.contains_key(&id) || width > 0 && cells.len() % width != 0 {
                        continue;
                    }
                    let names = self.add_recipe(&java, Some(id), &Recipe { width, cells, gives, station });
                    self.recipes.unlocked.extend(names.iter().cloned());
                    self.recipes.names.insert(id, names);
                }
                r.bool()?;
            }
            "recipe_book_remove" => {
                const REMOVE: u32 = 3;
                let mut gone = vec![];
                for _ in 0..r.count(1)? {
                    gone.extend(self.recipes.names.remove(&r.varint()?).unwrap_or_default());
                }
                if !gone.is_empty() {
                    let mut w = Writer::new();
                    w.u32(REMOVE).list(gone.iter(), |w, n| _ = w.str(n));
                    s.send(ids::UnlockedRecipes, &w);
                }
            }
            "update_recipes" => {
                for _ in 0..r.count(2)? {
                    r.id()?;
                    for _ in 0..r.count(1)? {
                        r.varint()?;
                    }
                }
                self.recipes.cuts.clear();
                for _ in 0..r.count(3)? {
                    let cut = Cut { from: choice(&java, r)?, gives: display(&java, r, 0)?.1 };
                    for from in &cut.from {
                        let r = Recipe { width: 0, cells: vec![vec![*from]], gives: cut.gives.clone(), station: "stonecutter" };
                        if !self.add_recipe(&java, None, &r).is_empty() {
                            self.recipes.cut_numbers.insert(self.recipes.last, self.recipes.cuts.len());
                        }
                    }
                    self.recipes.cuts.push(cut);
                }
            }
            _ => {}
        }
        Ok(())
    }
    /// Sends what is new. All at once, because clients are slow with it.
    pub fn recipe_tick(&mut self, s: &mut Session) {
        const FIRST: u32 = 1;
        const NEW: u32 = 2;
        if self.recipes.started && self.recipes.shaped.is_empty() && self.recipes.shapeless.is_empty() {
            return;
        }
        let java = s.java.clone();
        let first = !std::mem::replace(&mut self.recipes.started, true);
        if first {
            for (from, to) in COOKING {
                let gives = Stack::new(java.item(to), 1);
                self.add_recipe(&java, None, &Recipe { width: 0, cells: vec![vec![java.item(from)]], gives, station: "furnace" });
            }
            self.send_trims(s);
        }
        let mut w = Writer::new();
        for list in [std::mem::take(&mut self.recipes.shaped), std::mem::take(&mut self.recipes.shapeless)] {
            w.list(list.iter(), |w, r| _ = w.bytes(&r.0));
        }
        if first {
            let numbers: Vec<u32> = SPECIAL.iter().map(|_| self.next_recipe()).collect();
            w.list(SPECIAL.iter().zip(numbers), |w, (id, n)| _ = w.uuid(*id).uvar(n));
            w.uvar(0).uvar(0).uvar(0);
            self.write_smithing(&java, &mut w);
        } else {
            [0; 6].iter().for_each(|n| _ = w.uvar(*n));
        }
        // potions, two kinds, and materials
        w.uvar(0).uvar(0).uvar(0).bool(first);
        s.send(ids::CraftingData, &w);
        let new = std::mem::take(&mut self.recipes.unlocked);
        // an empty list crashes clients, says Geyser
        if !new.is_empty() {
            let mut w = Writer::new();
            w.u32(if first { FIRST } else { NEW }).list(new.iter(), |w, n| _ = w.str(n));
            s.send(ids::UnlockedRecipes, &w);
        }
    }
    fn write_smithing(&mut self, java: &Java, w: &mut Writer) {
        let game = self.data.clone();
        let name = |id: i32| match part(&game, id) {
            Part::Item(n, _) => Some(n),
            _ => None,
        };
        let known = |n: &String| java.items.contains(n);
        let kinds = UPGRADES.iter().filter(|k| !k.is_empty()).map(|k| (format!("diamond_{k}"), format!("netherite_{k}")));
        let kinds: Vec<_> = kinds.filter(|k| known(&k.0) && known(&k.1) && name(java.item(&k.0)).is_some()).collect();
        let first = self.recipes.last + 1;
        self.recipes.last += kinds.len() as u32 + 1;
        let mut n = first..;
        w.list(kinds.iter(), |w, (from, to)| {
            w.str(&format!("minecraft:smithing_{to}"));
            for i in ["netherite_upgrade_smithing_template", from, "netherite_ingot"] {
                write_part(w, &part(&game, java.item(i)));
            }
            game.write_instance(w, &game.show(java, &Stack::new(java.item(to), 1)));
            w.str("smithing_table").uvar(n.next().unwrap_or(0));
        });
        w.uvar(1).str("minecraft:smithing_armor_trim");
        for t in ["trim_templates", "trimmable_armors", "trim_materials"] {
            write_part(w, &Part::Tag(format!("minecraft:{t}")));
        }
        w.str("smithing_table").uvar(self.recipes.last);
    }
    /// How decorated armor looks.
    fn send_trims(&self, s: &mut Session) {
        let java = s.java.clone();
        let mut w = Writer::new();
        w.list(java.trims.1.iter(), |w, p| _ = w.str(&format!("minecraft:{p}_armor_trim_smithing_template")).str(p));
        let known: Vec<_> = MATERIALS.iter().filter(|m| java.trims.0.iter().any(|n| n == m.0)).collect();
        w.list(known.iter(), |w, m| _ = w.str(m.0).str(m.1).str(&format!("minecraft:{}", m.2)));
        s.send(ids::TrimData, &w);
    }
    /// The server shows a result. If the client can't know why, it's told now.
    pub fn explain(&mut self, s: &mut Session, grid: &[Stack], result: &Stack) {
        let items: Vec<i32> = grid.iter().map(|i| if i.is_empty() { 0 } else { i.id }).collect();
        if result.is_empty() || !matches!(items.len(), 4 | 9) || items.iter().all(|i| *i == 0) {
            return;
        }
        let known = |r: &Recipe| r.station == "crafting_table" && r.gives == *result && r.fits(&items);
        if self.recipes.known.values().any(|r| known(&r.1)) || self.recipes.told.len() > 1000 {
            return;
        }
        // a dyed thing is another result than the same thing in another color
        let key = (items.clone(), result.parts.iter().flat_map(|p| p.1.iter()).fold(result.id, |h, b| h.wrapping_mul(31).wrapping_add(*b as i32)));
        if !self.recipes.told.insert(key) {
            return;
        }
        s.debug(|| "explains a result with a new recipe".into());
        let java = s.java.clone();
        let width = if items.len() == 9 { 3 } else { 2 };
        let cells = items.iter().map(|i| if *i == 0 { vec![] } else { vec![*i] }).collect();
        self.add_recipe(&java, None, &Recipe { width, cells, gives: result.clone(), station: "crafting_table" });
        self.recipe_tick(s);
    }
}
impl Recipes {
    /// Java's number of a recipe, and what comes out.
    pub fn known(&self, n: u32) -> Option<(i32, Stack)> {
        self.known.get(&n).and_then(|(id, r)| Some(((*id)?, r.gives.clone())))
    }
    /// Which button of the stonecutter it is, and what comes out.
    pub fn cut(&self, n: u32, input: i32) -> Option<(i32, Stack)> {
        let chosen = *self.cut_numbers.get(&n)?;
        let button = self.cuts[..chosen].iter().filter(|c| c.from.contains(&input)).count();
        let c = self.cuts.get(chosen).filter(|c| c.from.contains(&input))?;
        Some((button as i32, c.gives.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grids() {
        let r = |width, cells: &[&[i32]]| Recipe { width, cells: cells.iter().map(|c| c.to_vec()).collect(), gives: Stack::new(9, 1), station: "" };
        // an axe: two of any planks, a stick below, turned both ways
        let axe = r(2, &[&[1, 2], &[1, 2], &[1, 2], &[5], &[], &[5]]);
        assert!(axe.fits(&[1, 2, 0, 1, 5, 0, 0, 5, 0]));
        assert!(axe.fits(&[0, 1, 1, 0, 5, 2, 0, 5, 0]), "mirrored and moved");
        assert!(!axe.fits(&[1, 2, 0, 1, 5, 0, 0, 5, 3]) && !axe.fits(&[1, 2, 5, 5]));
        let pie = r(0, &[&[1], &[2, 3], &[4]]);
        assert!(pie.fits(&[4, 0, 0, 0, 1, 0, 0, 0, 3]) && pie.fits(&[2, 4, 1, 0]));
        assert!(!pie.fits(&[4, 1, 0, 0]) && !pie.fits(&[4, 1, 2, 2]));
    }
}
