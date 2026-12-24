//! What a client knows about the world, read from the server's packets. Every packet that is read here has to fit to the last
//! byte.
use crate::bytes::{In, Out};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    pub id: i32,
    pub count: u32,
    pub data: u32,
    pub net: Option<i64>,
    pub block: u32,
    /// The bytes behind it, with its name and enchantments.
    pub extra: Vec<u8>,
}
impl Item {
    pub fn read(r: &mut In) -> Self {
        let id = r.short() as i32;
        let count = r.short() as u32;
        let data = r.num() as u32;
        let net = r.maybe(|r| r.zig());
        let (block, extra) = (r.num() as u32, r.blob().to_vec());
        Self { id, count, data, net, block, extra }
    }
    fn instance(r: &mut In) -> Self {
        let id = r.zig() as i32;
        let count = r.short() as u32;
        let data = r.num() as u32;
        let (block, extra) = (r.zig() as u32, r.blob().to_vec());
        Self { id, count, data, net: None, block, extra }
    }
    pub fn write(&self, o: Out) -> Out {
        let o = o.raw(&(self.id as i16).to_le_bytes()).raw(&(self.count as u16).to_le_bytes()).num(self.data as u64);
        let o = match self.net {
            Some(n) => o.yes(true).zig(n),
            None => o.yes(false),
        };
        o.num(self.block as u64).blob(&self.extra)
    }
    pub fn has(&self, text: &str) -> bool {
        self.extra.windows(text.len()).any(|w| w == text.as_bytes())
    }
}
/// One entry of an entity's data.
#[derive(Clone, Debug, PartialEq)]
pub enum Fact {
    Number(i64),
    Float(f32),
    Text(String),
    Tag(Vec<u8>),
    Place([i64; 3]),
    Vector([f32; 3]),
}
#[derive(Clone, Debug, Default)]
pub struct Entity {
    pub kind: String,
    pub name: String,
    pub pos: [f32; 3],
    /// Pitch, yaw, head.
    pub turn: [f32; 3],
    pub item: Item,
    pub armor: Vec<Item>,
    pub facts: BTreeMap<u64, Fact>,
}
#[derive(Clone, Debug, Default)]
pub struct Chunk {
    pub sections: HashMap<i8, Vec<Vec<u32>>>,
    pub biomes: Vec<Vec<u32>>,
    /// Data of chests and others, as bytes.
    pub tiles: Vec<u8>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recipe {
    pub id: String,
    pub net: u64,
    pub result: Vec<Item>,
}
#[derive(Clone, Debug)]
pub struct Board {
    pub title: String,
    pub lines: BTreeMap<i64, (i32, String)>,
}
#[derive(Default)]
pub struct World {
    pub protocol: u32,
    pub me: u64,
    pub mode: i64,
    pub dimension: i64,
    pub dimensions_seen: Vec<i64>,
    /// The eyes' place.
    pub pos: [f32; 3],
    pub turn: [f32; 3],
    /// How often the server moved this player.
    pub moves: u32,
    pub radius: i64,
    pub chunks: HashMap<(i64, i64), Chunk>,
    pub changed: HashMap<[i64; 3], u32>,
    pub entities: HashMap<u64, Entity>,
    /// Name and size of the skin, by UUID.
    pub players: HashMap<u128, (String, usize)>,
    pub attributes: BTreeMap<String, f32>,
    pub status: Vec<i32>,
    /// Kind and text.
    pub texts: Vec<(u8, String)>,
    pub titles: Vec<(i64, String)>,
    pub sounds: Vec<String>,
    pub events: Vec<(i64, i64)>,
    pub particles: Vec<String>,
    /// Whose, and what.
    pub entity_events: Vec<(u64, u8)>,
    pub swings: Vec<(u64, u8)>,
    pub slots: HashMap<(u64, u64), Item>,
    /// Number, kind and place.
    pub window: Option<(u8, u8, [i64; 3])>,
    pub answers: Vec<(i64, u8)>,
    pub recipes: Vec<Recipe>,
    pub commands: Vec<String>,
    pub boards: HashMap<String, Board>,
    pub sidebar: Option<String>,
    pub bars: HashMap<i64, (String, f32)>,
    pub abilities: u32,
    pub time: i64,
    pub tiles: HashMap<[i64; 3], Vec<u8>>,
    pub effects: HashMap<i64, i64>,
    pub links: Vec<(i64, i64, u8)>,
    pub held: u8,
    pub signs: Vec<[i64; 3]>,
    pub forms: Vec<(u64, String)>,
    pub properties: HashMap<(u8, i64), i64>,
    pub maps: Vec<(i64, usize)>,
    pub died: bool,
    /// By name.
    pub items: HashMap<String, i32>,
    /// By number: the entries of the creative menu.
    pub creative: Vec<Item>,
    /// Which packets came, and how many.
    pub count: BTreeMap<u32, u32>,
}
fn place(r: &mut In) -> [i64; 3] {
    [r.zig(), r.zig(), r.zig()]
}
/// NBT with short numbers. Gives its bytes.
pub fn tag(r: &mut In) -> Vec<u8> {
    fn value(r: &mut In, kind: u8) {
        match kind {
            1 => _ = r.byte(),
            2 => _ = r.short(),
            3 => _ = r.zig(),
            4 => _ = r.zig(),
            5 => _ = r.float(),
            6 => _ = r.long(),
            7 => {
                let n = r.zig() as usize;
                r.raw(n);
            }
            8 => _ = r.text(),
            9 => {
                let k = r.byte();
                for _ in 0..r.zig() {
                    value(r, k);
                }
            }
            10 => loop {
                let k = r.byte();
                if k == 0 {
                    break;
                }
                r.text();
                value(r, k);
            },
            11 | 12 => {
                for _ in 0..r.zig() {
                    r.zig();
                }
            }
            k => panic!("NBT of kind {k}"),
        }
    }
    let from = r.at;
    r.is(In::byte, 10);
    r.text();
    value(r, 10);
    r.all[from..r.at].to_vec()
}
fn facts(r: &mut In) -> Vec<(u64, Fact)> {
    r.many(|r| {
        let key = r.num();
        let kind = r.num();
        r.is(In::byte, kind as u8);
        let fact = match kind {
            0 => Fact::Number(r.byte() as i8 as i64),
            1 => Fact::Number(r.short() as i64),
            2 | 7 => Fact::Number(r.zig()),
            3 => Fact::Float(r.float()),
            4 => Fact::Text(r.text()),
            5 => Fact::Tag(tag(r)),
            6 => Fact::Place(place(r)),
            8 => Fact::Vector(r.floats()),
            k => panic!("entity data of kind {k}"),
        };
        (key, fact)
    })
}
fn nothing_synched(r: &mut In) {
    r.is(In::num, 0);
    r.is(In::num, 0);
}
/// 4096 numbers, in the order of x, z, y.
fn storage(r: &mut In) -> Option<Vec<u32>> {
    let head = r.byte();
    if head == 255 {
        return None;
    }
    assert_eq!(head % 2, 1, "numbers for the network");
    let bits = (head / 2) as usize;
    if bits == 0 {
        return Some(vec![r.zig() as u32; 4096]);
    }
    assert!([1, 2, 3, 4, 5, 6, 8, 16].contains(&bits), "{bits} bits");
    let per = 32 / bits;
    let words: Vec<u32> = (0..4096_usize.div_ceil(per)).map(|_| r.int() as u32).collect();
    let n = r.zig();
    let palette: Vec<u32> = (0..n).map(|_| r.zig() as u32).collect();
    let mask = (1u64 << bits) as u32 - 1;
    Some((0..4096).map(|i| palette[(words[i / per] >> (i % per * bits) & mask) as usize]).collect())
}

impl World {
    /// Rows of the current dimension, and the lowest one.
    fn rows(&self) -> (i64, usize) {
        match self.dimension {
            0 => (-4, 24),
            1 => (0, 8),
            _ => (0, 16),
        }
    }
    /// The block at a place, `None` if its chunk isn't there.
    pub fn block(&self, [x, y, z]: [i64; 3], layer: usize) -> Option<u32> {
        if let Some(b) = self.changed.get(&[x, y, z]).filter(|_| layer == 0) {
            return Some(*b);
        }
        let c = self.chunks.get(&(x >> 4, z >> 4))?;
        let s = c.sections.get(&((y >> 4) as i8))?.get(layer)?;
        Some(s[((x & 15) << 8 | (z & 15) << 4 | y & 15) as usize])
    }
    pub fn feet(&self) -> [f32; 3] {
        [self.pos[0], self.pos[1] - 1.62, self.pos[2]]
    }
    pub fn slot(&self, window: u64, slot: u64) -> Item {
        self.slots.get(&(window, slot)).cloned().unwrap_or_default()
    }
    pub fn find(&self, kind: &str) -> Vec<(u64, &Entity)> {
        self.entities.iter().filter(|e| e.1.kind == kind).map(|e| (*e.0, e.1)).collect()
    }
    pub fn heard(&self, text: &str) -> bool {
        self.texts.iter().any(|t| t.1.contains(text))
    }

    pub fn take(&mut self, id: u32, body: &[u8]) {
        *self.count.entry(id).or_default() += 1;
        let r = &mut In::new(body);
        let v = self.protocol;
        match id {
            2 => self.status.push(r.big_int()),
            9 => {
                r.yes();
                let group = r.byte();
                let kind = r.byte();
                let own = [&[0u8, 5, 6][..], &[1, 7, 8], &[2, 3, 4]];
                assert!(own[group as usize].contains(&kind), "a text of kind {kind} in group {group}");
                let author = if group == 1 { r.text() + ": " } else { String::new() };
                let mut text = author + &r.text();
                assert!(!text.is_empty());
                if group == 2 {
                    for p in r.many(In::text) {
                        text = text + "|" + &p;
                    }
                    if v >= 2259 {
                        r.yes();
                    }
                }
                (r.text(), r.text());
                r.maybe(In::text);
                self.texts.push((kind, text));
            }
            10 => self.time = r.zig(),
            11 => self.start(r),
            12 => {
                r.raw(16);
                let name = r.text();
                let id = r.num();
                r.text();
                let pos = r.floats();
                let _speed: [f32; 3] = r.floats();
                let turn = r.floats();
                let item = Item::read(r);
                r.zig();
                let facts = facts(r).into_iter().collect();
                nothing_synched(r);
                assert_eq!(r.long() as u64, id);
                abilities(r);
                r.is(In::num, 0);
                if v >= 2225 {
                    r.is(In::yes, false);
                }
                (r.text(), r.int());
                assert!(self.players.values().any(|p| p.0 == name), "{name} has to be in the list before, for the skin");
                self.entities.insert(id, Entity { kind: "player".into(), name, pos, turn, item, armor: vec![], facts });
            }
            13 => {
                let unique = r.zig();
                let id = r.num();
                assert_eq!(unique as u64, id);
                let kind = r.text().trim_start_matches("minecraft:").to_owned();
                let pos = r.floats();
                let _speed: [f32; 3] = r.floats();
                let [pitch, yaw, head, _body] = r.floats();
                r.many(|r| (r.text(), r.floats::<3>()));
                let facts = facts(r).into_iter().collect();
                nothing_synched(r);
                r.is(In::num, 0);
                if v >= 2225 {
                    r.is(In::yes, false);
                }
                let e = Entity { kind, pos, turn: [pitch, yaw, head], facts, ..Entity::default() };
                assert!(self.entities.insert(id, e).is_none(), "entity {id} exists already");
            }
            14 => {
                let id = r.zig() as u64;
                assert!(self.entities.remove(&id).is_some(), "entity {id} doesn't exist");
            }
            15 => {
                r.zig();
                let id = r.num();
                let item = Item::read(r);
                assert!(item.id != 0 && item.net.is_some());
                let pos = r.floats();
                let _: [f32; 3] = r.floats();
                let facts = facts(r).into_iter().collect();
                r.yes();
                self.entities.insert(id, Entity { kind: "item".into(), pos, item, facts, ..Entity::default() });
            }
            17 => {
                let (item, who) = (r.num(), r.num());
                self.events.push((-17, item as i64));
                self.entity_events.push((who, 200));
            }
            18 => {
                let id = r.num();
                r.byte();
                let pos = r.floats();
                let turn = std::array::from_fn(|_| r.byte() as f32 * 360.0 / 256.0);
                let e = self.entities.get_mut(&id).unwrap_or_else(|| panic!("entity {id} moves but doesn't exist"));
                (e.pos, e.turn) = (pos, turn);
            }
            19 => {
                let id = r.num();
                let (pos, turn) = (r.floats(), r.floats());
                let how = r.byte();
                r.yes();
                r.num();
                assert_eq!(r.maybe(|r| (r.int(), r.int())).is_some(), how == 2);
                r.num();
                if id == self.me {
                    (self.pos, self.turn) = (pos, turn);
                    self.moves += 1;
                } else {
                    let e = self.entities.get_mut(&id).unwrap();
                    (e.pos, e.turn) = (pos, turn);
                }
            }
            21 => {
                let at = place(r);
                let block = r.num() as u32;
                r.num();
                if r.num() == 0 {
                    self.changed.insert(at, block);
                }
            }
            22 => {
                r.zig();
                let id = r.num();
                let pos = r.floats();
                r.zig();
                self.entities.insert(id, Entity { kind: "painting".into(), pos, name: r.text(), ..Entity::default() });
            }
            25 => {
                let kind = r.zig();
                let _: [f32; 3] = r.floats();
                self.events.push((kind, r.zig()));
            }
            26 => {
                place(r);
                self.events.push((-26, r.zig() * 1000 + r.zig()));
            }
            27 => {
                self.entity_events.push((r.num(), r.byte()));
                r.zig();
                r.maybe(In::floats::<3>);
            }
            28 => {
                let (who, what, effect, level) = (r.num(), r.byte(), r.zig(), r.zig());
                r.yes();
                (r.zig(), r.num(), r.yes());
                if who == self.me {
                    match what {
                        1 | 2 => _ = self.effects.insert(effect, level),
                        3 => _ = self.effects.remove(&effect),
                        n => panic!("effect event {n}"),
                    }
                }
            }
            29 => {
                let who = r.num();
                let list = r.many(|r| {
                    let [min, max, now, ..]: [f32; 6] = r.floats();
                    let name = r.text();
                    r.is(In::num, 0);
                    assert!(min <= now && now <= max, "{name} is {now}");
                    (name, now)
                });
                r.num();
                if who == self.me {
                    self.attributes.extend(list);
                }
            }
            31 => {
                let id = r.num();
                let item = Item::read(r);
                let (_, _, window) = (r.byte(), r.byte(), r.byte());
                if let Some(e) = self.entities.get_mut(&id).filter(|_| window == 0) {
                    e.item = item;
                }
            }
            32 => {
                let id = r.num();
                let armor = (0..5).map(|_| Item::read(r)).collect();
                self.entities.get_mut(&id).expect("armor needs an owner").armor = armor;
            }
            36 => {
                r.is(In::num, self.me);
                r.zig();
                (place(r), place(r), r.zig());
            }
            39 => {
                let id = r.num();
                let new = facts(r);
                nothing_synched(r);
                r.num();
                self.entities.get_mut(&id).unwrap_or_else(|| panic!("entity {id} changes but doesn't exist")).facts.extend(new);
            }
            40 => {
                r.num();
                let _: [f32; 3] = r.floats();
                r.num();
            }
            41 => {
                self.links.push((r.zig(), r.zig(), r.byte()));
                (r.yes(), r.yes(), r.float());
            }
            42 => _ = self.attributes.insert("minecraft:health".into(), r.zig() as f32),
            43 => {
                r.zig();
                (place(r), r.zig(), place(r));
            }
            44 => {
                let what = r.byte();
                self.swings.push((r.num(), what));
                r.float();
                r.maybe(In::text);
                if v >= 2225 {
                    r.byte();
                }
            }
            45 => {
                let pos = r.floats();
                assert_eq!((r.byte(), r.num()), (1, 0));
                self.pos = pos;
                self.died = false;
            }
            46 => {
                self.window = Some((r.byte(), r.byte(), place(r)));
                r.zig();
            }
            47 => {
                let id = r.byte();
                (r.byte(), r.yes());
                if self.window.is_some_and(|w| w.0 == id) {
                    self.window = None;
                }
            }
            48 => {
                self.held = r.num() as u8;
                (r.byte(), r.yes());
            }
            49 => {
                let window = r.num();
                let list = r.many(Item::read);
                r.byte();
                r.maybe(In::int);
                Item::read(r);
                for (i, item) in list.into_iter().enumerate() {
                    self.slots.insert((window, i as u64), item);
                }
            }
            50 => {
                let (window, slot) = (r.num(), r.num());
                r.maybe(|r| (r.byte(), r.maybe(In::int)));
                r.maybe(Item::read);
                self.slots.insert((window, slot), Item::read(r));
            }
            51 => {
                let window = r.byte();
                let key = r.zig();
                self.properties.insert((window, key), r.zig());
            }
            52 => self.recipes(r),
            56 => {
                let at = place(r);
                self.tiles.insert(at, tag(r));
            }
            58 => self.chunk(r),
            59 => _ = r.yes(),
            60 => _ = r.num(),
            61 => {
                self.dimension = r.zig();
                self.dimensions_seen.push(self.dimension);
                self.pos = r.floats();
                r.yes();
                r.maybe(In::int);
                self.chunks.clear();
                self.changed.clear();
                self.entities.retain(|id, _| *id == self.me);
            }
            62 => self.mode = r.zig(),
            63 => {
                r.many(|r| {
                    let add = r.num() == 1;
                    r.is(In::byte, !add as u8);
                    let who = u128::from_le_bytes(r.raw(16).try_into().unwrap());
                    if !add {
                        self.players.remove(&who);
                        return;
                    }
                    r.zig();
                    let name = r.text();
                    r.text();
                    if v >= 2225 {
                        r.text();
                    }
                    (r.text(), r.int());
                    let size = skin(r, v);
                    (r.yes(), r.yes(), r.yes(), r.int());
                    self.players.insert(who, (name, size));
                });
            }
            67 => {
                let id = r.zig();
                (r.byte(), r.yes(), place(r));
                r.maybe(|r| r.many(In::zig));
                r.maybe(In::byte);
                r.maybe(|r| {
                    r.many(|r| {
                        r.int();
                        r.maybe(In::zig);
                        r.maybe(place);
                    })
                });
                r.maybe(|r| r.many(|r| (r.raw(4), r.text(), r.int())));
                let size: [Option<i64>; 4] = std::array::from_fn(|_| r.maybe(In::zig));
                let pixels = r.maybe(|r| r.many(In::int).len()).unwrap_or(0);
                assert_eq!(size[0].unwrap_or(0) * size[1].unwrap_or(0), pixels as i64);
                self.maps.push((id, pixels));
            }
            70 => self.radius = r.zig(),
            72 => _ = rules(r),
            74 => {
                let (id, _who) = (r.zig(), if v < 2193 { r.zig() } else { 0 });
                let what = r.byte();
                let (title, _, part) = (r.text(), r.text(), r.float());
                (r.byte(), r.byte());
                let old = self.bars.get(&id).cloned();
                match what {
                    0 => _ = self.bars.insert(id, (title, part)),
                    2 => _ = self.bars.remove(&id).expect("a bar that isn't there"),
                    4 => _ = self.bars.insert(id, (old.unwrap().0, part)),
                    5 => _ = self.bars.insert(id, (title, old.unwrap().1)),
                    _ => {}
                }
            }
            75 => _ = (r.num(), r.zig()),
            76 => self.commands(r),
            80 => {
                (r.byte(), r.is(In::byte, 15), r.zig(), r.zig(), r.zig(), r.zig(), r.text(), r.yes(), r.yes());
                tag(r);
                self.count.entry(1080).and_modify(|n| *n += 1).or_insert(1);
            }
            85 => {
                let to = r.text();
                self.texts.push((99, format!("{to}:{}", r.short() as u16)));
                r.yes();
                if v >= 2259 {
                    r.maybe(In::text);
                }
            }
            86 => {
                self.sounds.push(r.text());
                place(r);
                let _: [f32; 2] = r.floats();
                if v < 2193 {
                    r.num();
                    r.maybe(In::long);
                } else {
                    (r.zig(), r.yes());
                    r.maybe(In::long);
                    r.maybe(In::float);
                }
                if v >= 2259 {
                    r.maybe(In::float);
                    r.maybe(In::num);
                }
            }
            87 => _ = (r.text(), r.yes(), r.yes()),
            88 => {
                let kind = r.zig();
                self.titles.push((kind, r.text()));
                (r.zig(), r.zig(), r.zig());
                (r.text(), r.text(), r.text());
            }
            100 => {
                self.forms.push((r.num(), r.text()));
            }
            106 => _ = self.boards.remove(&r.text()),
            107 => {
                let (slot, name, title) = (r.text(), r.text(), r.text());
                (r.text(), r.zig());
                if slot == "sidebar" {
                    self.sidebar = Some(name.clone()).filter(|n| !n.is_empty());
                }
                if !name.is_empty() {
                    self.boards.insert(name, Board { title, lines: BTreeMap::new() });
                }
            }
            108 => self.scores(r),
            115 => _ = (r.long(), r.yes()),
            118 => {
                r.byte();
                r.zig();
                let _: [f32; 3] = r.floats();
                self.particles.push(r.text());
                r.maybe(In::text);
            }
            119 => _ = tag(r),
            121 => {
                place(r);
                self.radius = r.num() as i64 / 16;
                r.is(In::int, 0);
            }
            122 | 198 => return,
            123 => {
                self.sounds.push(r.text());
                let _: [f32; 3] = r.floats();
                (r.zig(), r.text(), r.yes(), r.yes(), r.long());
                r.maybe(In::floats::<3>);
            }
            125 => _ = (r.byte(), r.byte(), place(r)),
            145 => {
                r.many(|r| (r.byte(), r.text(), Item::instance(r)));
                self.creative = r.many(|r| {
                    let n = r.num() as i64;
                    let i = Item::instance(r);
                    r.num();
                    Item { net: Some(n), ..i }
                });
            }
            146 => {
                r.many(|r| {
                    (r.byte(), r.int());
                    for _ in 0..3 {
                        r.many(|r| (r.byte(), r.byte()));
                    }
                    (r.text(), r.num())
                });
                self.count.entry(1146).and_modify(|n| *n += 1).or_insert(1);
            }
            148 => {
                r.many(|r| {
                    let result = r.byte();
                    let request = r.zig();
                    if v < 2193 {
                        r.is(In::yes, true);
                    }
                    r.maybe(|r| {
                        r.many(|r| {
                            r.byte();
                            r.maybe(In::int);
                            r.many(|r| {
                                (r.byte(), r.byte(), r.byte());
                                r.maybe(In::zig);
                                r.text();
                                r.maybe(In::text);
                                r.zig();
                            })
                        })
                    });
                    self.answers.push((request, result));
                });
            }
            158 => {
                (r.text(), r.text(), r.text(), r.int(), r.text(), r.float());
                r.many(In::num);
            }
            162 => {
                let list = r.many(|r| {
                    let (name, id) = (r.text(), r.short() as i32);
                    (r.yes(), r.zig(), tag(r));
                    (name.trim_start_matches("minecraft:").to_owned(), id)
                });
                self.items = list.into_iter().collect();
            }
            176 => _ = (r.text(), r.zig()),
            186 => _ = (r.text(), r.text()),
            187 => {
                assert_eq!(r.long() as u64, self.me);
                self.abilities = abilities(r);
            }
            188 => (0..5).for_each(|_| _ = r.yes()),
            189 => {
                let text = r.text();
                let more = r.many(In::text).join("|");
                self.texts.push((100, text + &more));
                self.died = true;
            }
            199 => _ = (r.int(), r.many(In::text)),
            302 => {
                assert!(self.me != 0, "no world yet");
                let n = r.many(|r| (r.text(), r.text())).len() + r.many(|r| (r.text(), r.text(), r.text())).len();
                assert!(n > 20);
            }
            303 => {
                self.signs.push(place(r));
                r.yes();
            }
            313 => _ = tag(r),
            337 => _ = (r.is(In::num, 0), r.is(In::num, 0), r.short()),
            n => panic!("a packet with the number {n}, which this client doesn't know"),
        }
        r.end();
    }
    fn start(&mut self, r: &mut In) {
        let v = self.protocol;
        r.zig();
        self.me = r.num();
        self.mode = r.zig();
        self.pos = r.floats();
        let _: [f32; 2] = r.floats();
        r.long();
        r.short();
        r.text();
        self.dimension = r.zig();
        (r.zig(), r.zig(), r.yes(), r.zig(), place(r), r.yes(), r.zig(), r.yes(), r.yes());
        if v >= 2225 {
            r.byte();
        }
        (r.zig(), r.num(), r.yes(), r.text(), r.float(), r.float(), r.yes(), r.yes(), r.yes(), r.zig(), r.zig());
        r.is(In::yes, true);
        r.yes();
        rules(r);
        for _ in 0..r.int() {
            (r.text(), r.yes());
        }
        (r.yes(), r.yes(), r.yes(), r.byte(), r.int());
        for _ in 0..10 {
            r.is(In::yes, false);
        }
        (r.text(), r.int(), r.int(), r.yes(), r.text(), r.text());
        r.maybe(In::yes);
        (r.byte(), r.yes(), r.zig(), r.yes());
        (r.text(), r.text(), r.text(), r.yes(), r.zig(), r.yes(), r.long(), r.zig());
        r.many(|r| (r.text(), tag(r)));
        r.text();
        r.is(In::yes, true);
        r.text();
        tag(r);
        r.long();
        r.raw(16);
        r.is(In::yes, false);
        r.is(In::yes, false);
        r.yes();
        r.is(In::yes, false);
        (r.text(), r.text(), r.text(), r.text());
        self.entities.insert(self.me, Entity { kind: "me".into(), ..Entity::default() });
    }
    fn chunk(&mut self, r: &mut In) {
        let at = (r.zig(), r.zig());
        r.is(In::zig, self.dimension);
        let count = r.num();
        r.maybe(In::zig);
        r.is(In::yes, false);
        r.is(In::num, 0);
        let data = r.blob();
        if self.protocol >= 2225 {
            r.yes();
        }
        let (low, rows) = self.rows();
        let d = &mut In::new(data);
        let mut c = Chunk::default();
        for i in 0..count {
            d.is(In::byte, 9);
            let layers = d.byte();
            let y = d.byte() as i8;
            assert_eq!(y as i64, low + i as i64);
            c.sections.insert(y, (0..layers).map(|_| storage(d).unwrap()).collect());
        }
        for i in 0..rows {
            let s = storage(d);
            c.biomes.push(s.unwrap_or_else(|| c.biomes[i - 1].clone()));
        }
        // nobody lives on the border
        d.is(In::byte, 0);
        while d.at < data.len() {
            c.tiles.extend(tag(d));
        }
        self.changed.retain(|p, _| (p[0] >> 4, p[2] >> 4) != at);
        self.chunks.insert(at, c);
    }
    fn recipes(&mut self, r: &mut In) {
        fn ingredient(r: &mut In) {
            if r.num() == 0 {
                r.is(In::zig, 32767);
            } else {
                let kind = r.text();
                assert!(["name", "item_tag"].contains(&kind.as_str()), "an ingredient of kind {kind}");
                (r.text(), r.zig());
            }
            assert!(r.zig() < 2);
        }
        fn unlocking(r: &mut In) {
            r.maybe(|r| {
                r.zig();
                r.maybe(|r| r.many(ingredient));
            });
        }
        let mut all = r.many(|r| {
            let id = r.text();
            let (w, h) = (r.zig(), r.zig());
            assert_eq!(r.many(ingredient).len() as i64, w * h);
            let result = r.many(Item::instance);
            r.raw(16);
            (r.text(), r.zig(), r.yes());
            unlocking(r);
            Recipe { id, net: r.num(), result }
        });
        all.extend(r.many(|r| {
            let id = r.text();
            r.many(ingredient);
            let result = r.many(Item::instance);
            r.raw(16);
            (r.text(), r.zig());
            unlocking(r);
            Recipe { id, net: r.num(), result }
        }));
        r.many(|r| (r.raw(16), r.num()));
        for _ in 0..3 {
            r.is(In::num, 0);
        }
        all.extend(r.many(|r| {
            let id = r.text();
            (0..3).for_each(|_| ingredient(r));
            let result = vec![Item::instance(r)];
            r.text();
            Recipe { id, net: r.num(), result }
        }));
        all.extend(r.many(|r| {
            let id = r.text();
            (0..3).for_each(|_| ingredient(r));
            r.text();
            Recipe { id, net: r.num(), result: vec![] }
        }));
        r.many(|r| (0..6).for_each(|_| _ = r.zig()));
        r.many(|r| (0..3).for_each(|_| _ = r.zig()));
        r.many(|r| (r.zig(), r.many(|r| (r.zig(), r.zig()))));
        if r.yes() {
            self.recipes.clear();
        }
        self.recipes.extend(all);
    }
    fn commands(&mut self, r: &mut In) {
        let values = r.many(In::text).len();
        r.is(In::num, 0);
        r.many(In::text);
        let enums = r.many(|r| (r.text(), r.many(|r| assert!((r.int() as usize) < values)))).len();
        r.is(In::num, 0);
        self.commands = r.many(|r| {
            let name = r.text();
            (r.text(), r.short());
            r.is(In::text, "any".into());
            let alias = r.int();
            assert!(alias < enums as i32);
            r.is(In::num, 0);
            r.many(|r| {
                r.yes();
                r.many(|r| {
                    (r.text(), r.int(), r.yes(), r.byte());
                })
            });
            name
        });
        r.is(In::num, 0);
        r.is(In::num, 0);
    }
    fn scores(&mut self, r: &mut In) {
        // clients from 26.44 on say so with another version text
        let late = self.protocol >= 2169;
        let list = r.many(|r| {
            let kind = r.num();
            let _word = r.text();
            let line = r.zig();
            if kind == 0 {
                if late {
                    r.is(In::yes, true);
                }
                return (r.maybe(In::text).unwrap_or_default(), line, None);
            }
            let board = r.text();
            let score = r.int();
            let name = if kind == 3 { r.text() } else { r.zig().to_string() };
            (board, line, Some((score, name)))
        });
        for (board, line, what) in list {
            let Some(b) = self.boards.get_mut(&board) else { panic!("there is no board {board}") };
            match what {
                Some(w) => _ = b.lines.insert(line, w),
                None => _ = b.lines.remove(&line),
            }
        }
    }
}
fn rules(r: &mut In) -> usize {
    r.many(|r| {
        (r.text(), r.yes());
        match r.num() {
            1 => _ = r.yes(),
            2 | 3 => _ = r.int(),
            k => panic!("a rule of kind {k}"),
        }
    })
    .len()
}
fn abilities(r: &mut In) -> u32 {
    (r.byte(), r.byte());
    let layers = r.many(|r| {
        (r.short(), r.int());
        let on = r.int() as u32;
        let _: [f32; 3] = r.floats();
        on
    });
    layers[0]
}
/// Gives the size of the picture.
fn skin(r: &mut In, v: u32) -> usize {
    let picture = |r: &mut In| {
        let (w, h) = (r.int(), r.int());
        let n = r.blob().len();
        assert_eq!((w * h * 4) as usize, n);
        n
    };
    assert!(!r.text().is_empty());
    if v < 2225 {
        r.text();
    }
    assert!(r.text().contains("geometry"));
    let size = picture(r);
    assert!(size > 0);
    r.is(In::num, 0);
    picture(r);
    for _ in 0..5 {
        r.text();
    }
    (r.byte(), r.int());
    r.is(In::num, 0);
    r.is(In::num, 0);
    (0..5).for_each(|_| _ = r.yes());
    assert!(["true", "false"].contains(&r.text().as_str()));
    r.text();
    size
}
