//! Chests, furnaces, anvils and all the other windows.
//!
//! Bedrock only opens a window that belongs to a block. If the player didn't click one, such as for the menu of a plugin, a
//! block is shown to that player for as long as the window is open.
use super::Game;
use super::looks::{self, Data, data};
use crate::host::Ms;
use crate::ids;
use crate::io::{Bad, Reader, Writer};
use crate::items::{ENCHANTMENTS, Stack};
use crate::java::{Java, JavaReader, JavaWriter};
use crate::nbt::Tag;
use crate::session::Session;
use std::collections::BTreeMap;

/// One of Java's kinds of windows.
pub struct Menu {
    pub name: &'static str,
    /// Bedrock's number for it.
    kind: u8,
    /// Its blocks end like this. The first one is used when there is no real one.
    blocks: &'static [&'static str],
    /// The slots by Java's order: the name that clients use for the slot, and its number.
    slots: &'static [(u8, u8)],
    /// The slots belong to the "user interface" and not to the window.
    ui: bool,
    /// Which of the slots shows what comes out.
    pub result: Option<u8>,
}
const fn menu(name: &'static str, kind: u8, blocks: &'static [&'static str], slots: &'static [(u8, u8)], ui: bool, result: u8) -> Menu {
    Menu { name, kind, blocks, slots, ui, result: if result == 255 { None } else { Some(result) } }
}
const NO: u8 = 255;
/// Chests have slots with the same number and this name.
const CHEST: &[(u8, u8)] = &[];
const GRID: &[(u8, u8)] = &[(14, 50), (13, 32), (13, 33), (13, 34), (13, 35), (13, 36), (13, 37), (13, 38), (13, 39), (13, 40)];
static MENUS: [Menu; 26] = [
    menu("generic_9x1", 0, &["chest"], CHEST, false, NO),
    menu("generic_9x2", 0, &["chest"], CHEST, false, NO),
    menu("generic_9x3", 0, &["chest", "barrel"], CHEST, false, NO),
    menu("generic_9x4", 0, &["chest"], CHEST, false, NO),
    menu("generic_9x5", 0, &["chest"], CHEST, false, NO),
    menu("generic_9x6", 0, &["chest"], CHEST, false, NO),
    menu("jukebox", 0, &["chest", "barrel"], CHEST, false, NO),
    menu("generic_3x3", 6, &["dispenser", "dropper"], CHEST, false, NO),
    menu("shulker_box", 0, &["shulker_box"], CHEST, false, NO),
    menu("hopper", 8, &["hopper"], CHEST, false, NO),
    menu("crafting", 1, &["crafting_table"], GRID, true, 0),
    menu("furnace", 2, &["furnace"], &[(25, 0), (24, 1), (26, 2)], false, NO),
    menu("blast_furnace", 27, &["blast_furnace"], &[(45, 0), (24, 1), (26, 2)], false, NO),
    menu("smoker", 28, &["smoker"], &[(46, 0), (24, 1), (26, 2)], false, NO),
    menu("brewing_stand", 4, &["brewing_stand"], &[(10, 1), (10, 2), (10, 3), (9, 0), (11, 4)], false, NO),
    menu("enchantment", 3, &["enchanting_table"], &[(22, 14), (23, 15)], true, NO),
    menu("anvil", 5, &["anvil"], &[(0, 1), (1, 2), (2, 50)], true, 2),
    menu("beacon", 13, &["beacon"], &[(8, 27)], true, NO),
    menu("grindstone", 26, &["grindstone"], &[(50, 16), (51, 17), (52, 50)], true, 2),
    menu("lectern", 25, &["lectern"], &[(7, 0)], false, NO),
    menu("loom", 24, &["loom"], &[(41, 9), (42, 10), (43, 11), (44, 50)], true, 3),
    menu("merchant", 15, &[], &[(47, 4), (48, 5), (49, 50)], true, 2),
    menu("smithing", 33, &["smithing_table"], &[(61, 53), (3, 51), (4, 52), (5, 50)], true, 3),
    menu("cartography_table", 30, &["cartography_table"], &[(55, 12), (56, 13), (57, 50)], true, 2),
    menu("stonecutter", 29, &["stonecutter"], &[(53, 3), (54, 50)], true, 1),
    menu("crafter_3x3", 36, &["crafter"], &[(7, 0), (7, 1), (7, 2), (7, 3), (7, 4), (7, 5), (7, 6), (7, 7), (7, 8), (62, 50)], false, NO),
];
const OWN: u8 = 0;
const OWN_KIND: u8 = 0xff;

/// How far the opening is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    /// The client has to close another window first.
    Closing(Ms),
    /// Until the client has drawn the block of the window.
    Drawing(Ms),
    /// Until the server has told what is for sale.
    Offers,
    Open,
}
/// Nobody waits longer than this for a client.
const PATIENCE: Ms = 1000;
pub struct Window {
    pub id: u8,
    pub menu: &'static Menu,
    title: String,
    stage: Stage,
    pub open: bool,
    /// The block that the client sees the window at.
    at: Option<[i32; 3]>,
    /// Blocks that only this client sees.
    fake: Vec<[i32; 3]>,
    /// Numbers from the server, such as how hot a furnace is.
    numbers: BTreeMap<i16, i16>,
    /// What the offers of a merchant give, and the packet that shows them.
    pub offers: Vec<Stack>,
    trades: Option<Writer>,
    trader: Option<u64>,
    /// The numbers that the client knows the three enchantments by.
    enchantments: [u32; 3],
    /// A number for each time they change.
    round: u32,
    /// The page of a lectern, in Java's way of counting.
    page: i32,
}
impl Window {
    /// The name and the number of a slot, and if it belongs to the user interface.
    pub fn slot(&self, i: u8) -> Option<(u8, u8, bool)> {
        if self.menu.slots.is_empty() {
            return Some((7, i, false));
        }
        self.menu.slots.get(i as usize).map(|s| (s.0, s.1, self.menu.ui))
    }
    /// The place where new things appear isn't a slot for the client.
    pub fn shows_result(&self, i: u8) -> bool {
        self.menu.slots.get(i as usize).is_some_and(|s| s.1 == 50)
    }
    pub fn enchantment(&self, net: u32) -> Option<i32> {
        self.enchantments.iter().position(|e| *e == net && net != 0).map(|i| i as i32)
    }
    /// Bedrock's chests have 27 or 54 slots.
    pub fn padding(&self) -> usize {
        match self.menu.name {
            "generic_9x1" => 18,
            "generic_9x2" => 9,
            "generic_9x4" => 18,
            "generic_9x5" => 9,
            _ => 0,
        }
    }
    fn double(&self) -> bool {
        matches!(self.menu.name, "generic_9x4" | "generic_9x5" | "generic_9x6")
    }
}

impl Game {
    /// The player's own window.
    pub fn open_own(&mut self, s: &mut Session) {
        if self.inventory.window.is_some() {
            return s.debug(|| "wants to see the inventory while another window is open".into());
        }
        self.inventory.shown = Some((OWN, OWN_KIND));
        let at = self.pos.map(|c| c.floor() as i32);
        s.send(ids::ContainerOpen, Writer::new().u8(OWN).u8(OWN_KIND).block(at).var64(-1));
    }
    pub fn window_packet(&mut self, s: &mut Session, name: &str, r: &mut JavaReader) -> Result<(), Bad> {
        let java = s.java.clone();
        match name {
            "open_screen" => {
                let (id, kind) = (r.varint()?, r.varint()?);
                let title = java.read_text(r)?;
                let name = Java::name(&java.menus, kind);
                let Some(menu) = MENUS.iter().find(|m| m.name == name) else {
                    s.debug(|| format!("no window for the menu {name:?}"));
                    s.to_java("container_close", JavaWriter::new().varint(id));
                    return Ok(());
                };
                s.debug(|| format!("opens window {id}: {name}, {title:?}"));
                self.leave_window(s);
                self.inventory.truth.own.clear();
                self.inventory.view.own.clear();
                let window = Window {
                    id: id as u8,
                    menu,
                    title: if title.is_empty() { " ".into() } else { title },
                    stage: Stage::Closing(s.now),
                    open: false,
                    at: None,
                    fake: vec![],
                    numbers: BTreeMap::new(),
                    offers: vec![],
                    trades: None,
                    trader: None,
                    enchantments: [0; 3],
                    round: 0,
                    page: 0,
                };
                self.inventory.window = Some(window);
                match self.inventory.shown {
                    // the client answers when it's closed
                    Some((id, kind)) => s.send(ids::ContainerClose, Writer::new().u8(id).u8(kind).bool(true)),
                    None => self.prepare(s),
                }
            }
            "container_close" => {
                r.varint()?;
                if self.inventory.window.is_some() {
                    self.leave_window(s);
                    self.compare(s);
                }
            }
            "container_set_data" => {
                let (id, key, value) = (r.varint()?, r.i16()?, r.i16()?);
                let Some(w) = self.inventory.window.as_mut().filter(|w| w.id as i32 == id) else { return Ok(()) };
                w.numbers.insert(key, value);
                if w.open {
                    self.number(s, key, value);
                }
            }
            "merchant_offers" => self.offers(s, r)?,
            "open_sign_editor" => {
                let (at, front) = (r.pos()?, r.varint()?);
                self.writing.sign = Some((at, front != 0));
                s.send(ids::OpenSign, Writer::new().block(at).bool(front != 0));
            }
            // clients open their books themselves
            _ => {}
        }
        Ok(())
    }
    /// For another dimension.
    pub fn forget_windows(&mut self, s: &mut Session) {
        self.leave_window(s);
        self.inventory.shown = None;
    }
    /// The window is gone for the server.
    fn leave_window(&mut self, s: &mut Session) {
        self.hurry(s);
        let Some(w) = self.inventory.window.take() else { return };
        if w.open {
            s.send(ids::ContainerClose, Writer::new().u8(w.id).u8(w.menu.kind).bool(true));
        }
        for at in &w.fake {
            self.resend_block(s, *at);
        }
        if let Some(t) = w.trader {
            s.send(ids::RemoveEntity, Writer::new().var64(t as i64));
        }
        self.inventory.truth.own.clear();
        self.inventory.view.own.clear();
    }
    /// The client closed a window, or says that it did what it was told.
    pub fn closes(&mut self, s: &mut Session, r: &mut Reader) -> Result<(), Bad> {
        let (id, kind, _) = (r.u8()?, r.u8()?, r.bool()?);
        s.debug(|| format!("closes window {id}"));
        self.hurry(s);
        let shown = self.inventory.shown.take();
        match &self.inventory.window {
            // 255: the client couldn't open it
            Some(w) if w.open && (w.id == id || id == 255) => {
                let id = w.id;
                s.to_java("container_close", JavaWriter::new().varint(id as i32));
                // the server hears it from the client, so it must not be told again
                if let Some(w) = &mut self.inventory.window {
                    w.open = false;
                }
                self.leave_window(s);
                self.wait_for_server(s);
            }
            None if shown == Some((OWN, OWN_KIND)) => {
                s.to_java("container_close", JavaWriter::new().varint(0));
                self.wait_for_server(s);
            }
            _ => {}
        }
        // an answer in any case: a client that doesn't get one doesn't open windows any more
        s.send(ids::ContainerClose, Writer::new().u8(id).u8(kind).bool(false));
        if self.inventory.window.as_ref().is_some_and(|w| matches!(w.stage, Stage::Closing(_))) {
            self.prepare(s);
        }
        Ok(())
    }
    pub fn window_tick(&mut self, s: &mut Session) {
        match self.inventory.window.as_ref().map(|w| w.stage) {
            Some(Stage::Closing(t)) if s.now > t + PATIENCE => {
                s.debug(|| "the client didn't close its window".into());
                self.inventory.shown = None;
                self.prepare(s);
            }
            Some(Stage::Drawing(t)) if s.now > t + PATIENCE => self.show_window(s),
            _ => {}
        }
    }
    /// The client has done everything that it was told before.
    pub fn latency_answer(&mut self, s: &mut Session) {
        if self.inventory.window.as_ref().is_some_and(|w| matches!(w.stage, Stage::Drawing(_))) {
            self.show_window(s);
        }
    }
    /// Finds a block for the window.
    fn prepare(&mut self, s: &mut Session) {
        let java = s.java.clone();
        let Some(w) = &self.inventory.window else { return };
        if w.menu.name == "merchant" {
            self.set_stage(Stage::Offers);
            return self.show_merchant(s);
        }
        let real = self.using.touched.take().filter(|at| {
            let near = (0..3).all(|i| (at[i] as f64 + 0.5 - self.pos[i]).abs() < 8.0);
            let fits = |b: &crate::java::State| {
                let double = b.get("type").is_some_and(|t| t != "single");
                w.menu.blocks.iter().any(|n| b.name.ends_with(n)) && double == w.double() && w.padding() == 0
            };
            near && java.state(self.block(*at)).is_some_and(fits)
        });
        if let Some(at) = real {
            if let Some(w) = &mut self.inventory.window {
                w.at = Some(at);
            }
            return self.show_window(s);
        }
        // above the head, or below the feet
        let feet = self.pos.map(|c| c.floor() as i32);
        let free = |y: i32| {
            let place = |dx: i32| self.tile_at([feet[0] + dx, y, feet[2]]);
            y >= self.dim.min && y < self.dim.min + self.dim.height && !place(0) && !(w.double() && place(1))
        };
        let Some(y) = [feet[1] + 2, feet[1] - 2].into_iter().find(|y| free(*y)) else {
            s.debug(|| "no place for the block of a window".into());
            let id = w.id;
            self.inventory.window = None;
            return s.to_java("container_close", JavaWriter::new().varint(id as i32));
        };
        let at = [feet[0], y, feet[2]];
        let block = w.menu.blocks[0];
        let state = java.states.iter().position(|b| b.name == block && b.get("type").is_none_or(|t| t == "single"));
        let show = self.data.block(state.unwrap_or(0) as i32);
        let title = w.title.clone();
        let mut fake = vec![at];
        if w.double() {
            fake.push([at[0] + 1, at[1], at[2]]);
        }
        for (i, p) in fake.iter().enumerate() {
            self.update_block(s, *p, show, 0);
            let id: String = block.split('_').map(|w| w[..1].to_uppercase() + &w[1..]).collect();
            let id = if block == "enchanting_table" { "EnchantTable".into() } else { id };
            let mut t =
                Tag::map().with("id", id).with("x", p[0]).with("y", p[1]).with("z", p[2]).with("CustomName", title.as_str()).with("isMovable", 1i8);
            if fake.len() == 2 {
                let other = fake[1 - i];
                t = t.with("pairx", other[0]).with("pairz", other[2]).with("pairlead", i as i8);
            }
            let mut out = Writer::new();
            t.write_network(out.block(*p));
            s.send(ids::BlockEntityData, &out);
        }
        s.send(ids::NetworkStackLatency, Writer::new().i64(s.now as i64).bool(true));
        if let Some(w) = &mut self.inventory.window {
            (w.at, w.fake, w.stage) = (Some(at), fake, Stage::Drawing(s.now));
        }
    }
    fn set_stage(&mut self, stage: Stage) {
        if let Some(w) = &mut self.inventory.window {
            w.stage = stage;
        }
    }
    /// The client may open the window now.
    fn show_window(&mut self, s: &mut Session) {
        let Some(w) = &mut self.inventory.window else { return };
        (w.stage, w.open) = (Stage::Open, true);
        let (id, kind, at) = (w.id, w.menu.kind, w.at.unwrap_or_default());
        let numbers: Vec<(i16, i16)> = w.numbers.iter().map(|n| (*n.0, *n.1)).collect();
        self.inventory.shown = Some((id, kind));
        if w.menu.name == "lectern" {
            self.lectern(s);
        }
        s.send(ids::ContainerOpen, Writer::new().u8(id).u8(kind).block(at).var64(-1));
        self.inventory.view.own = self.inventory.truth.own.clone();
        self.send_own(s);
        for (k, v) in numbers {
            self.number(s, k, v);
        }
        self.show_result(s);
    }
    fn number(&mut self, s: &mut Session, key: i16, value: i16) {
        let Some(w) = &mut self.inventory.window else { return };
        let (id, at) = (w.id, w.at.unwrap_or_default());
        let set = |s: &mut Session, key: i32, value: i32| s.send(ids::ContainerSetData, Writer::new().u8(id).var(key).var(value));
        let get = |k: i16| w.numbers.get(&k).copied().unwrap_or(0) as i32;
        let tile = |s: &mut Session, t: Tag| {
            let mut out = Writer::new();
            t.with("x", at[0]).with("y", at[1]).with("z", at[2]).write_network(out.block(at));
            s.send(ids::BlockEntityData, &out);
        };
        let v = value as i32;
        match (w.menu.name, key) {
            ("furnace" | "blast_furnace" | "smoker", 0..3) => set(s, [1, 2, 0][key as usize], v),
            ("brewing_stand", 0) => set(s, 0, v),
            ("brewing_stand", 1) => {
                set(s, 1, v);
                set(s, 2, 20);
            }
            ("crafter_3x3", 0..=9) => {
                let off = (0..9).filter(|i| get(*i) == 1).fold(0i16, |m, i| m | 1 << i);
                let t = Tag::map().with("id", "Crafter").with("crafting_ticks_remaining", get(9) * 10_000).with("disabled_slots", off);
                tile(s, t);
            }
            ("beacon", 1 | 2) => {
                // the server has the numbers one higher than the registry, like Bedrock
                let t = Tag::map().with("id", "Beacon").with("primary", get(1).max(0)).with("secondary", get(2).max(0));
                tile(s, t.with("isMovable", 1i8));
            }
            ("lectern", 0) => {
                w.page = v;
                self.lectern(s);
            }
            // the last number of an offer comes last
            ("enchantment", 7..=9) => self.enchant_options(s),
            _ => {}
        }
    }
    fn enchant_options(&mut self, s: &mut Session) {
        let Some(w) = &mut self.inventory.window else { return };
        w.round = w.round % 100_000 + 1;
        let mut out = Writer::new();
        out.uvar(3);
        for i in 0..3i16 {
            let get = |k: i16| w.numbers.get(&(k + i)).copied().unwrap_or(-1) as i32;
            let (cost, kind, level) = (get(0).max(0), get(4), get(7));
            let there = cost > 0 && level > 0;
            let net = if there { w.round * 4 + i as u32 } else { 0 };
            w.enchantments[i as usize] = net;
            let name = Java::name(&s.java.enchantments, kind);
            let id = ENCHANTMENTS.iter().position(|e| *e == name);
            out.uvar(cost as u32).i32(i as i32 + 16).uvar(0);
            match id {
                Some(id) if there => _ = out.uvar(1).u8(id as u8).u8(level as u8),
                _ => _ = out.uvar(0),
            }
            // what is written in the strange letters
            out.uvar(0).str(["gourd", "pumpkin", "melon"][i as usize]).uvar(net);
        }
        s.send(ids::PlayerEnchantOptions, &out);
    }

    // ---- merchants ----

    fn offers(&mut self, s: &mut Session, r: &mut JavaReader) -> Result<(), Bad> {
        let java = s.java.clone();
        let id = r.varint()?;
        let cost = |r: &mut JavaReader| -> Result<Stack, Bad> {
            let (id, count) = (r.varint()?, r.varint()?);
            if r.varint()? != 0 {
                return Err("an offer that asks for a special item");
            }
            Ok(Stack::new(id, count))
        };
        struct Offer {
            wants: Stack,
            also: Stack,
            gives: Stack,
            off: bool,
            /// uses, most uses, experience, special price
            n: [i32; 4],
            factor: f32,
            demand: i32,
        }
        let mut list = vec![];
        for _ in 0..r.count(10)? {
            let (wants, gives) = (cost(r)?, Stack::read(&java, r)?);
            let also = r.opt(cost)?.unwrap_or_default();
            let off = r.bool()?;
            let n = [r.i32()?, r.i32()?, r.i32()?, r.i32()?];
            list.push(Offer { wants, also, gives, off, n, factor: r.f32()?, demand: r.i32()? });
        }
        let (level, xp, progress, _) = (r.varint()?, r.varint()?, r.bool()?, r.bool()?);
        let Some(w) = self.inventory.window.as_mut().filter(|w| w.id as i32 == id) else { return Ok(()) };
        w.offers = list.iter().map(|o| o.gives.clone()).collect();
        let game = &self.data;
        let item = |i: &Stack, count: i32| {
            if i.is_empty() {
                return Tag::map();
            }
            let show = game.show(&java, i);
            let t = Tag::map().with("Count", count.clamp(0, 127) as i8).with("Damage", show.data as i16);
            let t = t.with("Name", format!("minecraft:{}", game.name_of(show.id).unwrap_or("air")));
            show.nbt.into_iter().fold(t, |t, n| t.with("tag", n))
        };
        let tier = (level - 1).max(0);
        let mut recipes: Vec<Tag> = vec![];
        for (o, i) in list.iter().zip(1..) {
            let uses = o.n[0].max(0);
            let price = o.wants.count + ((o.wants.count * o.demand) as f32 * o.factor).floor().max(0.0) as i32 + o.n[3];
            let t = Tag::map()
                .with("netId", i)
                .with("maxUses", if o.off { 0 } else { o.n[1].max(0) })
                .with("traderExp", o.n[2])
                .with("priceMultiplierA", o.factor)
                .with("priceMultiplierB", 0.0f32)
                .with("sell", item(&o.gives, o.gives.count))
                .with("buyCountA", o.wants.count)
                .with("buyCountB", o.also.count)
                .with("demand", o.demand)
                .with("tier", tier)
                .with("buyA", item(&o.wants, price.clamp(1, o.wants.max(&java).max(1))))
                .with("buyB", item(&o.also, o.also.count))
                .with("uses", uses)
                .with("rewardExp", 1i8);
            recipes.push(t);
        }
        if progress && level < 5 {
            // without a locked offer at the end, the client believes that everything is unlocked
            let zero = ["maxUses", "traderExp", "buyCountA", "buyCountB", "demand", "uses"];
            let t = zero.iter().fold(Tag::map(), |t, k| t.with(k, 0));
            recipes.push(t.with("priceMultiplierA", 0.0f32).with("priceMultiplierB", 0.0f32).with("tier", 5).with("rewardExp", 0i8));
        }
        let levels = [0, 10, 70, 150, 250].iter().zip(0..).map(|(n, i): (&i32, i32)| Tag::map().with(&i.to_string(), *n));
        let tag = Tag::map().with("Recipes", recipes).with("TierExpRequirements", levels.collect::<Vec<_>>());
        let (me, trader) = (super::bedrock_id(self.me), *w.trader.get_or_insert(TRADER));
        let mut out = Writer::new();
        out.u8(w.id).u8(w.menu.kind).var(0).var(level - 1).var64(trader as i64).var64(me as i64).str(&w.title).bool(true).bool(true);
        tag.write_network(&mut out);
        let fresh = w.trades.replace(out).is_none();
        if fresh {
            // the window asks somebody how good they are at their job, so somebody has to be there
            let at = [self.pos[0] as f32, self.pos[1] as f32 - 3.0, self.pos[2] as f32];
            let (tier, most) = if progress { (tier, 4) } else { (0, 0) };
            let looks = [(data::TRADE_TIER, tier), (data::TRADE_TIER + 1, most), (data::TRADE_TIER + 2, xp)];
            self.ghost(s, trader, "villager_v2", at, looks.into_iter().map(|(k, v)| (k, Data::Int(v))).collect());
            s.send(ids::SetEntityLink, Writer::new().var64(me as i64).var64(trader as i64).u8(2).bool(true).bool(false).f32(0.0));
        } else {
            let looks = BTreeMap::from([(data::TRADE_TIER, Data::Int(tier)), (data::TRADE_TIER + 2, Data::Int(xp))]);
            let mut out = Writer::new();
            looks::write(out.uvar64(trader), &looks);
            s.send(ids::SetEntityData, out.uvar(0).uvar(0).uvar64(0));
        }
        self.show_merchant(s);
        Ok(())
    }
    fn show_merchant(&mut self, s: &mut Session) {
        let Some(w) = self.inventory.window.as_mut().filter(|w| matches!(w.stage, Stage::Offers | Stage::Open)) else { return };
        let Some(t) = &w.trades else { return };
        let fresh = !w.open;
        s.send(ids::UpdateTrade, t);
        (w.stage, w.open) = (Stage::Open, true);
        self.inventory.shown = Some((w.id, w.menu.kind));
        if fresh {
            self.inventory.view.own = self.inventory.truth.own.clone();
            self.send_own(s);
        }
    }

    // ---- lecterns ----

    /// Shows the book of the open lectern, and the page.
    pub fn lectern(&mut self, s: &mut Session) {
        let Some(w) = self.inventory.window.as_ref().filter(|w| w.menu.name == "lectern") else { return };
        let at = w.at.unwrap_or_default();
        let book = self.inventory.truth.own.first().cloned().unwrap_or_default();
        let show = self.data.show(&s.java, &book);
        let nbt = show.nbt.unwrap_or(Tag::map());
        let pages = nbt.get("pages").map_or(0, |p| p.list().len()) as i32;
        let has = !book.is_empty();
        let mut t = Tag::map().with("id", "Lectern").with("x", at[0]).with("y", at[1]).with("z", at[2]).with("isMovable", 1i8).with("hasBook", has);
        if has {
            let name = format!("minecraft:{}", self.data.name_of(show.id).unwrap_or("written_book"));
            let item = Tag::map().with("Name", name).with("Count", 1i8).with("Damage", 0i16).with("WasPickedUp", 0i8).with("tag", nbt);
            t = t.with("book", item).with("page", w.page / 2 * 2).with("totalPages", pages.max(1));
        }
        let mut out = Writer::new();
        t.write_network(out.block(at));
        s.send(ids::BlockEntityData, &out);
    }
    /// The client turned a page of a lectern. It shows two pages at a time.
    pub fn turns_page(&mut self, s: &mut Session, r: &mut Reader) -> Result<(), Bad> {
        let (page, _, _) = (r.u8()? as i32, r.u8()?, r.block()?);
        let Some(w) = self.inventory.window.as_ref().filter(|w| w.menu.name == "lectern") else { return Ok(()) };
        let (now, id) = (w.page / 2, w.id as i32);
        // one page at a time
        for _ in 0..(page - now).signum().abs() * 2 {
            s.to_java("container_button_click", JavaWriter::new().varint(id).varint(if page > now { 2 } else { 1 }));
        }
        Ok(())
    }

    // ---- anvils and looms ----

    pub fn name_item(&mut self, s: &mut Session, name: &str) {
        if self.inventory.window.as_ref().is_some_and(|w| w.menu.name == "anvil") {
            let name: String = name.chars().take(50).collect();
            s.to_java("rename_item", JavaWriter::new().str(&name));
        }
    }
    /// Chooses a pattern by Bedrock's short name for it. What comes out isn't known yet, so it's guessed.
    pub fn weave(&mut self, s: &mut Session, pattern: &str) -> Result<Stack, Bad> {
        let w = self.inventory.window.as_ref().filter(|w| w.menu.name == "loom").ok_or("no loom is open")?;
        if self.inventory.view.get(super::inventory::Place::Own(2)).is_empty() {
            let i = crate::items::free_pattern(pattern).ok_or("no such pattern")?;
            s.to_java("container_button_click", JavaWriter::new().varint(w.id as i32).varint(i));
        }
        let mut banner = self.inventory.view.get(super::inventory::Place::Own(0)).clone();
        if banner.is_empty() {
            return Err("there is no banner");
        }
        banner.count = 1;
        Ok(banner)
    }
    /// If the server shows a result, the client may take it: it needs to see it only for recipes that it doesn't know.
    pub fn show_result(&mut self, s: &mut Session) {
        let result = self.result().clone();
        let w = self.inventory.window.as_ref();
        if w.is_none_or(|w| w.menu.name == "crafting" || w.menu.name == "smithing") {
            let grid: Vec<Stack> = match w {
                None => self.inventory.truth.me[1..5].to_vec(),
                Some(_) => self.inventory.truth.own.get(1..).unwrap_or(&[]).to_vec(),
            };
            let smithing = w.is_some_and(|w| w.menu.name == "smithing");
            if !smithing {
                self.explain(s, &grid, &result);
            }
        }
        if w_is(&self.inventory.window, "lectern") {
            self.lectern(s);
        }
    }
}
fn w_is(w: &Option<Window>, name: &str) -> bool {
    w.as_ref().is_some_and(|w| w.open && w.menu.name == name)
}
/// Somebody who isn't there, for trading. No Java entity has this number.
const TRADER: u64 = 1 << 40;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menus() {
        for m in &MENUS {
            assert!(m.result.is_none_or(|r| m.slots[r as usize].1 == 50), "{}", m.name);
            assert!(m.name == "merchant" || !m.blocks.is_empty());
        }
    }
}
