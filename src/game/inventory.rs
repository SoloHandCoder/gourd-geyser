//! What the player carries, and what is in an open window.
//!
//! A Bedrock client says "move 3 from here to there" and shows the result at once. Java's server wants mouse clicks. So every
//! request is played on [`Inventory::view`], which is what the client believes to have, and sent to the server as clicks. When
//! the server is done with all of them (it answers a ping then), what it says is compared with that, and the client gets what
//! differs. So whatever the plugin or the client did wrong, the server's inventory is what counts in the end.
use super::Game;
use super::blocks::act;
use super::windows::Window;
use crate::host::Ms;
use crate::io::{Bad, Reader, Writer};
use crate::items::{Shown, Stack};
use crate::java::{JavaReader, JavaWriter};
use crate::session::Session;
use crate::{ids, versions};
use std::collections::{HashMap, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    /// The player's own, by Java's numbers: 0 result, 1 crafting, 5 armor, 9 pack, 36 hotbar, 45 other hand.
    Me(u8),
    /// A slot of the open window.
    Own(u8),
    Cursor,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Slots {
    pub me: Vec<Stack>,
    pub own: Vec<Stack>,
    pub cursor: Stack,
}
impl Default for Slots {
    fn default() -> Self {
        Self { me: vec![Stack::default(); 46], own: vec![], cursor: Stack::default() }
    }
}
static NOTHING: Stack = Stack { id: 0, count: 0, parts: vec![], removed: vec![] };
impl Slots {
    pub fn get(&self, p: Place) -> &Stack {
        match p {
            Place::Me(i) => self.me.get(i as usize).unwrap_or(&NOTHING),
            Place::Own(i) => self.own.get(i as usize).unwrap_or(&NOTHING),
            Place::Cursor => &self.cursor,
        }
    }
    pub fn put(&mut self, p: Place, s: Stack) {
        let slot = match p {
            Place::Me(i) => self.me.get_mut(i as usize),
            Place::Own(i) => self.own.get_mut(i as usize),
            Place::Cursor => Some(&mut self.cursor),
        };
        if let Some(slot) = slot {
            *slot = if s.is_empty() { Stack::default() } else { s };
        }
    }
    fn places(&self) -> impl Iterator<Item = Place> + use<> {
        let own = self.own.len() as u8;
        (0..46).map(Place::Me).chain((0..own).map(Place::Own)).chain([Place::Cursor])
    }
}
#[derive(Default)]
pub struct Inventory {
    /// What the server said last.
    pub truth: Slots,
    /// What the client believes.
    pub view: Slots,
    /// The client talks about stacks by numbers.
    nets: HashMap<Place, i32>,
    last_net: i32,
    /// The number of the chosen slot of the hotbar.
    pub held: usize,
    pub window: Option<Window>,
    /// The client shows a window with this number and kind.
    pub shown: Option<(u8, u8)>,
    /// Java counts changes: for the player's own window, and for the other one.
    states: (i32, i32),
    ping: i64,
    /// The server hasn't seen everything yet. Until it answers this ping, what it says is about the past.
    waiting: Option<i64>,
    answered: bool,
    /// Requests that need to know what the server makes of the ones before.
    later: VecDeque<Request>,
    /// Clicks on blocks that the server hasn't answered yet.
    clicks: Vec<(i32, [i32; 3], i32)>,
    /// Those that the server has worked on. What changed comes a moment later.
    settled: Vec<(i32, [i32; 3], i32)>,
    /// Where the player may just have put a block.
    placed: Vec<([i32; 3], Ms)>,
}
/// A slot the way a client names it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ref {
    name: u8,
    more: Option<u32>,
    slot: u8,
    net: i32,
}
#[derive(Clone, Debug, PartialEq)]
enum Action {
    Move(i32, Ref, Ref),
    Swap(Ref, Ref),
    Drop(i32, Ref),
    Destroy(i32, Ref),
    Consume(i32, Ref),
    /// A recipe, how many times, and if the ingredients come from the inventory instead of the grid.
    Recipe(u32, i32, bool),
    Creative(u32),
    Rename(i32),
    Loom(String),
    Beacon(i32, i32),
    /// Makes something from what is in the window.
    Make,
    Nothing,
}
fn read_ref(r: &mut Reader) -> Result<Ref, Bad> {
    let name = r.u8()?;
    let more = if r.bool()? { Some(r.u32()?) } else { None };
    Ok(Ref { name, more, slot: r.u8()?, net: r.i32()? })
}
/// How an ingredient is described: nothing, by name, by a formula, by a tag.
fn read_descriptor(r: &mut Reader) -> Result<(), Bad> {
    let kind = r.uvar()?;
    r.u8()?;
    match kind {
        0 => {}
        1 => _ = (r.blob()?, r.var()?),
        2 => _ = (r.blob()?, r.i16()?),
        3 => _ = r.blob()?,
        _ => return Err("an unknown ingredient"),
    }
    r.u16()?;
    Ok(())
}
fn read_action(r: &mut Reader, protocol: u32) -> Result<Action, Bad> {
    let kind = r.uvar()?;
    r.u8()?;
    // one kind was put in between
    let kind = if protocol >= versions::V26_60 {
        kind
    } else if kind >= 16 {
        kind + 1
    } else {
        kind
    };
    Ok(match kind {
        0 | 1 => Action::Move(r.u8()? as i32, read_ref(r)?, read_ref(r)?),
        2 => Action::Swap(read_ref(r)?, read_ref(r)?),
        3 => {
            let a = Action::Drop(r.u8()? as i32, read_ref(r)?);
            r.bool()?;
            a
        }
        4 => Action::Destroy(r.u8()? as i32, read_ref(r)?),
        5 => Action::Consume(r.u8()? as i32, read_ref(r)?),
        6 => (r.u8()?, Action::Nothing).1,
        7 => Action::Nothing,
        8 => Action::Beacon(r.var()?, r.var()?),
        9 => (r.var()?, r.var()?, r.i32()?, Action::Nothing).3,
        10 => Action::Recipe(r.uvar()?, r.u8()? as i32, false),
        11 => {
            let a = Action::Recipe(r.uvar()?, r.u8()? as i32, true);
            for _ in 0..r.count(4)?.min(100) {
                read_descriptor(r)?;
            }
            a
        }
        12 => (Action::Creative(r.uvar()?), r.u8()?).0,
        13 => (r.uvar()?, Action::Rename(r.i32()?)).1,
        14 => (r.uvar()?, r.u8()?, r.var()?, Action::Make).3,
        15 => (Action::Loom(r.str()?), r.u8()?).0,
        16 => (r.blob()?, r.u8()?, Action::Make).2,
        17 => Action::Nothing,
        18 => {
            // what the client believes that comes out: items without a number of their own
            for _ in 0..r.count(5)?.min(100) {
                (r.var()?, r.u16()?, r.uvar()?, r.var()?, r.blob()?);
            }
            r.u8()?;
            Action::Nothing
        }
        _ => return Err("an unknown action in the inventory"),
    })
}
struct Request {
    id: i32,
    actions: Vec<Action>,
    texts: Vec<String>,
}
fn read_request(r: &mut Reader, protocol: u32) -> Result<Request, Bad> {
    let id = r.var()?;
    let n = r.count(2)?;
    if n > 100 {
        return Err("too many actions");
    }
    let actions = (0..n).map(|_| read_action(r, protocol)).collect::<Result<_, _>>()?;
    let texts = (0..r.count(1)?).map(|_| r.str()).collect::<Result<_, _>>()?;
    r.i32()?;
    Ok(Request { id, actions, texts })
}
/// The names of slots that hold a result: it's not there before it is taken.
const RESULTS: [u8; 9] = [2, 5, 14, 33, 44, 49, 52, 54, 57];
const CREATED: u8 = 60;
/// Something is being made while a request is worked on.
#[derive(Default)]
struct Made {
    item: Stack,
    /// Java's number of the recipe that has to be laid out before every single time.
    recipe: Option<i32>,
    /// Taken by the server's cursor, but not given to the client yet.
    left: i32,
    creative: bool,
    /// So many there can be, if that is known.
    most: Option<i32>,
}

impl Game {
    pub fn held(&self) -> &Stack {
        self.inventory.truth.get(Place::Me(36 + self.inventory.held as u8))
    }
    pub fn off_hand(&self) -> &Stack {
        self.inventory.truth.get(Place::Me(45))
    }
    /// Chooses a slot of the hotbar.
    pub fn hold(&mut self, s: &mut Session, slot: i32) {
        if (0..9).contains(&slot) && self.inventory.held != slot as usize {
            self.inventory.held = slot as usize;
            s.to_java("set_carried_item", JavaWriter::new().u16(slot as u16));
        }
    }
    pub fn selects(&mut self, s: &mut Session, r: &mut Reader) -> Result<(), Bad> {
        r.uvar64()?;
        super::use_item::read_item(r)?;
        let (slot, _, window) = (r.u8()?, r.u8()?, r.u8()?);
        if window == 0 {
            self.hold(s, slot as i32);
        }
        Ok(())
    }

    // ---- to the client ----

    fn net(&mut self, p: Place) -> i32 {
        let i = &mut self.inventory;
        let last = &mut i.last_net;
        *i.nets.entry(p).or_insert_with(|| {
            *last = *last % 1_000_000_000 + 1;
            *last
        })
    }
    /// Remembers what the client believes. A new kind of item gets a new number.
    fn believe(&mut self, p: Place, now: Stack) {
        if !self.inventory.view.get(p).same(&now) {
            self.inventory.nets.remove(&p);
        }
        self.inventory.view.put(p, now);
    }
    fn write_slot(&mut self, s: &Session, p: Place, w: &mut Writer) {
        let net = self.net(p);
        let shown: Shown = self.data.show(&s.java, self.inventory.view.get(p));
        self.data.write_item(w, &shown, net);
    }
    /// Tells the client what is in one slot.
    fn send_slot(&mut self, s: &mut Session, p: Place) {
        let mut w = Writer::new();
        let (container, slot) = match p {
            Place::Me(i @ 1..5) => (124, i + 27),
            Place::Me(i @ 5..9) => (120, i - 5),
            Place::Me(i @ 9..36) => (0, i),
            Place::Me(i @ 36..45) => (0, i - 36),
            Place::Me(45) => return self.send_list(s, 119, &[Place::Me(45)]),
            Place::Me(_) => return,
            Place::Cursor => (124, 0),
            Place::Own(i) => match self.inventory.window.as_ref().filter(|w| w.open).and_then(|w| Some((w, w.slot(i)?))) {
                None => return,
                Some((w, _)) if w.shows_result(i) => return,
                Some((w, (_, n, ui))) => (if ui { 124 } else { w.id as u32 }, n),
            },
        };
        w.uvar(container).uvar(slot as u32).bool(false).bool(false);
        self.write_slot(s, p, &mut w);
        s.send(ids::InventorySlot, &w);
    }
    fn send_list(&mut self, s: &mut Session, container: u32, places: &[Place]) {
        let mut w = Writer::new();
        w.uvar(container).uvar(places.len() as u32);
        for p in places {
            self.write_slot(s, *p, &mut w);
        }
        w.u8(0).bool(false);
        self.data.write_item(&mut w, &Shown::default(), 0);
        s.send(ids::InventoryContent, &w);
    }
    /// Tells the client everything that it carries.
    pub fn send_inventory(&mut self, s: &mut Session) {
        for p in self.inventory.view.places() {
            let now = self.inventory.truth.get(p).clone();
            self.believe(p, now);
        }
        let pack: Vec<Place> = (36..45).chain(9..36).map(Place::Me).collect();
        self.send_list(s, 0, &pack);
        self.send_list(s, 120, &[5, 6, 7, 8].map(Place::Me));
        self.send_list(s, 119, &[Place::Me(45)]);
        for p in [1, 2, 3, 4].map(Place::Me) {
            self.send_slot(s, p);
        }
        self.send_slot(s, Place::Cursor);
        self.send_own(s);
    }
    /// The content of the open window.
    pub fn send_own(&mut self, s: &mut Session) {
        let Some(w) = self.inventory.window.as_ref().filter(|w| w.open) else { return };
        let n = self.inventory.view.own.len() as u8;
        let (id, ui) = (w.id, w.slot(0).is_some_and(|x| x.2));
        if ui {
            (0..n).for_each(|i| self.send_slot(s, Place::Own(i)));
            return;
        }
        // Bedrock's order
        let mut order: Vec<(u8, u8)> = (0..n).filter_map(|i| Some((w.slot(i)?.1, i))).filter(|o| !w.shows_result(o.1)).collect();
        order.sort_unstable();
        let padding = (0..w.padding()).map(|_| Place::Own(255));
        let places: Vec<Place> = order.into_iter().map(|o| Place::Own(o.1)).chain(padding).collect();
        self.send_list(s, id as u32, &places);
    }
    /// Gives the client what it doesn't have right, if the server has seen all of its wishes.
    pub fn compare(&mut self, s: &mut Session) {
        if self.inventory.waiting.is_some() {
            return;
        }
        if self.inventory.truth.own.len() != self.inventory.view.own.len() {
            self.inventory.view.own = self.inventory.truth.own.clone();
            self.inventory.nets.retain(|p, _| !matches!(p, Place::Own(_)));
            self.send_own(s);
        }
        for p in self.inventory.view.places() {
            if self.inventory.truth.get(p) != self.inventory.view.get(p) {
                let now = self.inventory.truth.get(p).clone();
                self.believe(p, now);
                self.send_slot(s, p);
            }
        }
        self.show_result(s);
    }
    pub fn resend_held(&mut self, s: &mut Session) {
        self.send_slot(s, Place::Me(36 + self.inventory.held as u8));
    }
    /// The client was told about its own things in another mode of the game.
    pub fn update_grid(&mut self, s: &mut Session) {
        [1, 2, 3, 4].map(Place::Me).into_iter().for_each(|p| self.send_slot(s, p));
    }
    pub fn inventory_tick(&mut self, s: &mut Session) {
        // the client has already used up the item and drawn the block
        let done = std::mem::take(&mut self.inventory.settled);
        for (_, at, face) in &done {
            self.resend_block(s, *at);
            if *face >= 0 {
                self.resend_block(s, super::use_item::beside(*at, *face));
            }
        }
        if done.iter().any(|d| d.2 >= 0) {
            self.resend_held(s);
        }
        if std::mem::take(&mut self.inventory.answered) {
            self.compare(s);
        }
        while self.inventory.waiting.is_none()
            && let Some(q) = self.inventory.later.pop_front()
        {
            self.answer(s, &q);
        }
        self.window_tick(s);
    }
    /// Does what was put off, whatever the server says.
    pub fn hurry(&mut self, s: &mut Session) {
        for q in std::mem::take(&mut self.inventory.later) {
            self.answer(s, &q);
        }
    }

    // ---- from the server ----

    /// Which slot the server means.
    fn place(&self, window: i32, slot: i32) -> Option<Place> {
        let slot = u8::try_from(slot).ok()?;
        if window == 0 {
            return (slot < 46).then_some(Place::Me(slot));
        }
        let w = self.inventory.window.as_ref().filter(|w| w.id as i32 == window)?;
        let own = self.inventory.truth.own.len() as u8;
        if w.menu.name == "crafter_3x3" {
            return match slot {
                0..9 => Some(Place::Own(slot)),
                9..45 => Some(Place::Me(slot)),
                45 => Some(Place::Own(9)),
                _ => None,
            };
        }
        if slot < own { Some(Place::Own(slot)) } else { Some(slot - own + 9).filter(|s| *s < 45).map(Place::Me) }
    }
    /// The other way round.
    fn java_slot(&self, p: Place) -> Option<i16> {
        let Some(w) = &self.inventory.window else {
            return if let Place::Me(i) = p { Some(i as i16) } else { None };
        };
        let own = self.inventory.truth.own.len() as i16;
        let crafter = w.menu.name == "crafter_3x3";
        match p {
            Place::Own(9) if crafter => Some(45),
            Place::Own(i) => Some(i as i16),
            Place::Me(i @ 9..45) => Some(if crafter { i as i16 } else { own + i as i16 - 9 }),
            _ => None,
        }
    }
    pub fn window(&mut self, s: &mut Session, name: &str, r: &mut JavaReader) -> Result<(), Bad> {
        let java = s.java.clone();
        match name {
            "container_set_content" => {
                let (window, state) = (r.varint()?, r.varint()?);
                let list = (0..r.count(1)?).map(|_| Stack::read(&java, r)).collect::<Result<Vec<_>, _>>()?;
                let cursor = Stack::read(&java, r)?;
                if window == 0 {
                    self.inventory.states.0 = state;
                } else {
                    let Some(w) = self.inventory.window.as_ref().filter(|w| w.id as i32 == window) else { return Ok(()) };
                    self.inventory.states.1 = state;
                    let crafter = w.menu.name == "crafter_3x3";
                    // the slots of the player come last, and a book on a lectern is alone
                    let own = if crafter {
                        10
                    } else if list.len() < 37 {
                        list.len()
                    } else {
                        list.len() - 36
                    };
                    self.inventory.truth.own.resize(own, Stack::default());
                }
                for (i, item) in list.into_iter().enumerate() {
                    if let Some(p) = self.place(window, i as i32) {
                        self.inventory.truth.put(p, item);
                    }
                }
                if self.mode != 1 {
                    self.inventory.truth.cursor = cursor;
                }
                self.compare(s);
            }
            "container_set_slot" => {
                let (window, state, slot) = (r.varint()?, r.varint()?, r.i16()?);
                let item = Stack::read(&java, r)?;
                if window == 0 {
                    self.inventory.states.0 = state
                } else {
                    self.inventory.states.1 = state
                }
                if let Some(p) = self.place(window, slot as i32) {
                    self.inventory.truth.put(p, item);
                    self.compare(s);
                }
            }
            "set_player_inventory" => {
                let (slot, item) = (r.varint()?, Stack::read(&java, r)?);
                let place = match slot {
                    0..9 => slot + 36,
                    9..36 => slot,
                    36..40 => 44 - slot,
                    40 => 45,
                    _ => return Ok(()),
                };
                self.inventory.truth.put(Place::Me(place as u8), item);
                self.compare(s);
            }
            "set_cursor_item" => {
                self.inventory.truth.cursor = Stack::read(&java, r)?;
                self.compare(s);
            }
            "pong_response" => {
                if self.inventory.waiting == Some(r.i64()?) {
                    // what changed may come right after this, so the rest happens in the next tick
                    self.inventory.waiting = None;
                    self.inventory.answered = true;
                }
            }
            "set_held_slot" => {
                let slot = r.varint()?;
                if (0..9).contains(&slot) {
                    self.inventory.held = slot as usize;
                    s.send(ids::PlayerHotbar, Writer::new().uvar(slot as u32).u8(0).bool(true));
                }
            }
            "block_changed_ack" => {
                let n = r.varint()?;
                let clicks = std::mem::take(&mut self.inventory.clicks);
                let (done, rest): (Vec<_>, _) = clicks.into_iter().partition(|c| c.0 <= n);
                self.inventory.clicks = rest;
                self.inventory.settled.extend(done);
            }
            "cooldown" => {
                let (group, ticks) = (r.id()?, r.varint()?);
                s.send(ids::PlayerStartItemCooldown, Writer::new().str(group).var(ticks));
            }
            "map_item_data" => self.map(s, r)?,
            _ => self.window_packet(s, name, r)?,
        }
        Ok(())
    }
    /// The player clicked a block, so the client has to be told what became of it.
    pub fn asked_for(&mut self, now: Ms, at: [i32; 3], face: i32) {
        if self.inventory.clicks.len() < 100 {
            self.inventory.clicks.push((self.dig.sequence, at, face));
            self.inventory.placed.retain(|p| now < p.1 + 2000);
            self.inventory.placed.extend([(at, now), (super::use_item::beside(at, face), now)]);
        }
    }
    /// The player broke a block, or believes so.
    pub fn broke(&mut self, at: [i32; 3]) {
        if self.inventory.clicks.len() < 100 {
            self.inventory.clicks.push((self.dig.sequence, at, -1));
        }
    }
    /// If the player clicked there a moment ago. True only once.
    pub fn placed_here(&mut self, now: Ms, at: [i32; 3]) -> bool {
        let before = self.inventory.placed.len();
        self.inventory.placed.retain(|p| p.0 != at || now >= p.1 + 2000);
        self.inventory.placed.len() < before
    }

    // ---- wishes of the client ----

    /// The drop button without an open inventory.
    pub fn drop_from_hotbar(&mut self, s: &mut Session, slot: usize, all: bool) {
        if slot == self.inventory.held {
            self.dig_packet(s, if all { act::DROP_ALL } else { act::DROP_ONE }, [0; 3], 0);
        } else if slot < 9 {
            self.click_slot(s, Place::Me(36 + slot as u8), all as i8, 4);
        }
        self.wait_for_server(s);
        // the client did it already; if the server refuses, it gets it back
        let p = Place::Me(36 + slot.min(8) as u8);
        let mut rest = self.inventory.view.get(p).clone();
        rest.take(if all { i32::MAX } else { 1 });
        self.believe(p, rest);
    }
    pub fn click_slot(&mut self, s: &mut Session, p: Place, button: i8, input: i32) {
        if let Some(slot) = self.java_slot(p) {
            self.click_number(s, slot, button, input);
        }
    }
    fn click_number(&mut self, s: &mut Session, slot: i16, button: i8, input: i32) {
        let i = &self.inventory;
        let (window, state) = i.window.as_ref().map_or((0, i.states.0), |w| (w.id as i32, i.states.1));
        // without saying what should come out: then the server says what did
        let w = JavaWriter::new().varint(window).varint(state).i16(slot).i8(button).varint(input).varint(0).bool(false);
        s.to_java("container_click", w);
    }
    pub fn wait_for_server(&mut self, s: &mut Session) {
        self.inventory.ping += 1;
        self.inventory.waiting = Some(self.inventory.ping);
        s.to_java("ping_request", JavaWriter::new().i64(self.inventory.ping));
    }
    pub fn stack_requests(&mut self, s: &mut Session, r: &mut Reader) -> Result<(), Bad> {
        for _ in 0..r.count(4)?.min(100) {
            self.stack_request(s, r)?;
        }
        Ok(())
    }
    pub fn stack_request(&mut self, s: &mut Session, r: &mut Reader) -> Result<(), Bad> {
        let q = read_request(r, s.protocol)?;
        for a in &q.actions {
            if let Action::Rename(i) = a
                && let Some(name) = usize::try_from(*i).ok().and_then(|i| q.texts.get(i))
                && self.mode != 3
            {
                self.name_item(s, name);
                self.wait_for_server(s);
            }
        }
        if self.inventory.later.len() < 100 && (!self.inventory.later.is_empty() || self.inventory.waiting.is_some() && self.needs_result(&q)) {
            self.inventory.later.push_back(q);
        } else {
            self.answer(s, &q);
        }
        Ok(())
    }
    /// If it takes something that only the server knows.
    fn needs_result(&self, q: &Request) -> bool {
        let menu = self.inventory.window.as_ref().map_or("", |w| w.menu.name);
        q.actions.iter().any(|a| match a {
            Action::Make | Action::Rename(_) => true,
            Action::Recipe(_, _, from_pack) => !from_pack && !matches!(menu, "merchant" | "enchantment" | "stonecutter"),
            _ => false,
        })
    }
    fn answer(&mut self, s: &mut Session, q: &Request) {
        let before = self.inventory.view.clone();
        let mut touched: Vec<(Place, Ref)> = vec![];
        let result = if self.mode == 3 { Err("a spectator") } else { self.carry_out(s, q, &mut touched) };
        self.wait_for_server(s);
        let mut w = Writer::new();
        w.uvar(1).u8(result.is_err() as u8).var(q.id);
        if s.protocol < versions::V26_50 {
            w.bool(true);
        }
        if let Err(why) = result {
            s.debug(|| format!("the request {:?} is refused: {why}", q.actions));
            w.bool(false);
            s.send(ids::ItemStackResponse, &w);
            // the client goes back to what was before, and the server may have done a part
            self.inventory.view = before;
            return;
        }
        w.bool(true);
        let mut groups: Vec<(u8, Option<u32>)> = vec![];
        for (_, t) in &touched {
            if !groups.contains(&(t.name, t.more)) {
                groups.push((t.name, t.more));
            }
        }
        w.uvar(groups.len() as u32);
        for g in groups {
            w.u8(g.0).opt(g.1, |w, m| _ = w.u32(m));
            let mut slots: Vec<(Place, u8)> = vec![];
            for (p, t) in touched.iter().filter(|(_, t)| (t.name, t.more) == g) {
                if !slots.contains(&(*p, t.slot)) {
                    slots.push((*p, t.slot));
                }
            }
            w.uvar(slots.len() as u32);
            for (p, slot) in slots {
                let net = self.net(p);
                let item = self.inventory.view.get(p);
                let damage = item.part(&s.java, "damage").and_then(|d| d.number()).unwrap_or(0.0) as i32;
                let count = item.count.clamp(0, 255) as u8;
                w.u8(slot).u8(slot).u8(count);
                if s.protocol < versions::V26_50 {
                    w.bool(true);
                }
                w.opt(Some(net).filter(|_| count > 0), |w, n| _ = w.var(n));
                w.str("").bool(false).var(damage);
            }
        }
        s.send(ids::ItemStackResponse, &w);
    }
    /// The slot that the client means. `None` is where new things appear.
    fn find(&self, r: Ref) -> Result<Option<Place>, Bad> {
        const NO: Bad = "there is no such slot";
        let window = self.inventory.window.as_ref();
        Ok(Some(match (r.name, r.slot) {
            (CREATED, _) => return Ok(None),
            (n, _) if RESULTS.contains(&n) => return Ok(None),
            (12 | 28 | 29, n @ 0..9) => Place::Me(n + 36),
            (12 | 28 | 29, n @ 9..36) => Place::Me(n),
            (6, n @ 0..4) if window.is_none() => Place::Me(n + 5),
            (34, _) if window.is_none() => Place::Me(45),
            (59, _) => Place::Cursor,
            (13, n @ 28..32) if window.is_none() => Place::Me(n - 27),
            (name, slot) => {
                let w = window.filter(|w| w.open).ok_or(NO)?;
                // chests, barrels and boxes only differ by name
                let same = |a: u8| a == name || matches!(a, 7 | 30 | 58) && matches!(name, 7 | 30 | 58);
                let i = (0..self.inventory.truth.own.len() as u8).find(|i| w.slot(*i).is_some_and(|x| same(x.0) && x.1 == slot));
                Place::Own(i.ok_or(NO)?)
            }
        }))
    }
    /// The same, and makes sure that the client talks about what is there.
    fn checked(&self, r: Ref) -> Result<Option<Place>, Bad> {
        let p = self.find(r)?;
        // numbers below 0 stand for what an earlier request made
        if let Some(p) = p.filter(|_| r.net > 0)
            && self.inventory.nets.get(&p).is_some_and(|n| *n != r.net)
        {
            return Err("the client talks about an item that isn't there any more");
        }
        Ok(p)
    }
    /// An empty slot of the pack to put something down for a moment.
    fn free_slot(&self, not: Option<Place>) -> Result<Place, Bad> {
        let mut all = (9..45).map(Place::Me).filter(|p| Some(*p) != not);
        all.find(|p| self.inventory.view.get(*p).is_empty()).ok_or("there is no room")
    }
    fn carry_out(&mut self, s: &mut Session, q: &Request, touched: &mut Vec<(Place, Ref)>) -> Result<(), Bad> {
        // in creative mode the client says what is in its slots, and nobody asks where it comes from
        let creative = self.mode == 1 && self.inventory.window.is_none();
        let mut made: Option<Made> = None;
        let mut used: Vec<Place> = vec![];
        let new = |item: Stack| Some(Made { item, ..Made::default() });
        for a in &q.actions {
            match a {
                Action::Nothing => {}
                Action::Creative(n) => {
                    if self.mode != 1 {
                        return Err("not in creative mode");
                    }
                    let id = self.data.creative.get(*n as usize).copied().flatten().ok_or("no such item in Java")?;
                    let count = s.java.tables.max_stack(id);
                    made = Some(Made { item: Stack::new(id, count), creative: true, ..Made::default() });
                }
                Action::Recipe(n, times, from_pack) => made = self.start_recipe(s, *n, *times, *from_pack)?,
                Action::Loom(pattern) => made = new(self.weave(s, pattern)?),
                // the server knows the name already
                Action::Make | Action::Rename(_) => made = new(self.result().clone()),
                Action::Beacon(a, b) => {
                    let w = [*a, *b].iter().fold(JavaWriter::new(), |w, e| if *e == 0 { w.bool(false) } else { w.bool(true).varint(e - 1) });
                    s.to_java("set_beacon", w);
                }
                Action::Consume(n, from) => {
                    if let Some(p) = self.find(*from)? {
                        let mut rest = self.inventory.view.get(p).clone();
                        rest.take(*n);
                        self.believe(p, rest);
                        touched.push((p, *from));
                    }
                }
                Action::Move(n, from, to) => {
                    let target = self.checked(*to)?.ok_or("nothing can be put there")?;
                    match self.checked(*from)? {
                        Some(p) => {
                            if creative {
                                self.move_freely(p, target, *n)?
                            } else {
                                self.move_items(s, p, target, *n)?
                            }
                            used.extend([p, target]);
                            touched.push((p, *from));
                        }
                        None => {
                            let m = made.as_mut().ok_or("nothing was made")?;
                            self.take_made(s, m, target, *n)?;
                            used.push(target);
                        }
                    }
                    touched.push((target, *to));
                }
                Action::Swap(a, b) => {
                    let (Some(p), Some(q)) = (self.checked(*a)?, self.checked(*b)?) else { return Err("a result can't be swapped") };
                    let (x, y) = (self.inventory.view.get(p).clone(), self.inventory.view.get(q).clone());
                    if !creative {
                        self.swap_clicks(s, p, q)?;
                    }
                    self.believe(p, y);
                    self.believe(q, x);
                    used.extend([p, q]);
                    touched.extend([(p, *a), (q, *b)]);
                }
                Action::Drop(n, from) => match self.checked(*from)? {
                    Some(p) => {
                        let mut rest = self.inventory.view.get(p).clone();
                        let all = *n >= rest.count;
                        let gone = rest.take(*n);
                        if creative {
                            s.to_java("set_creative_mode_slot", gone.write_creative(JavaWriter::new().i16(-1)));
                        } else if p == Place::Cursor {
                            let times = if all { 1 } else { gone.count };
                            (0..times).for_each(|_| self.click_number(s, -999, !all as i8, 0));
                        } else if !self.inventory.view.cursor.is_empty() {
                            return Err("the hand isn't empty");
                        } else {
                            let times = if all { 1 } else { gone.count };
                            (0..times).for_each(|_| self.click_slot(s, p, all as i8, 4));
                        }
                        self.believe(p, rest);
                        used.push(p);
                        touched.push((p, *from));
                    }
                    None => {
                        let m = made.as_ref().ok_or("nothing was made")?;
                        if m.creative {
                            let gone = Stack { count: *n, ..m.item.clone() };
                            s.to_java("set_creative_mode_slot", gone.write_creative(JavaWriter::new().i16(-1)));
                        } else {
                            let slot = self.result_place().ok_or("nothing was made")?;
                            self.click_slot(s, slot, 1, 4);
                        }
                    }
                },
                Action::Destroy(n, from) => {
                    let p = self.checked(*from)?.ok_or("nothing was made")?;
                    // a beacon eats its payment
                    if !creative && from.name != 8 {
                        return Err("only possible in creative mode");
                    }
                    let mut rest = self.inventory.view.get(p).clone();
                    rest.take(*n);
                    self.believe(p, rest);
                    used.push(p);
                    touched.push((p, *from));
                }
            }
        }
        if creative {
            used.sort_unstable_by_key(|p| if let Place::Me(i) = p { *i } else { 255 });
            used.dedup();
            for p in used {
                let now = self.inventory.view.get(p).clone();
                if let Place::Me(i) = p {
                    s.to_java("set_creative_mode_slot", now.write_creative(JavaWriter::new().i16(i as i16)));
                }
                self.inventory.truth.put(p, now);
            }
        }
        Ok(())
    }
    /// Moves items in what the client believes. Fails if they don't fit.
    fn move_freely(&mut self, from: Place, to: Place, n: i32) -> Result<(), Bad> {
        let mut a = self.inventory.view.get(from).clone();
        let b = self.inventory.view.get(to).clone();
        if n <= 0 || n > a.count || from == to {
            return Err("there aren't that many");
        }
        if !b.is_empty() && !a.same(&b) {
            return Err("something else is there");
        }
        let part = a.take(n);
        self.believe(to, Stack { count: b.count + n, ..part });
        self.believe(from, a);
        Ok(())
    }
    fn move_items(&mut self, s: &mut Session, from: Place, to: Place, n: i32) -> Result<(), Bad> {
        let (a, b) = (self.inventory.view.get(from).clone(), self.inventory.view.get(to).clone());
        let carried = self.inventory.view.cursor.clone();
        let mut around = None;
        if from != Place::Cursor && !carried.is_empty() {
            around = Some(self.free_slot(Some(to))?);
        }
        self.move_freely(from, to, n)?;
        let max = a.max(&s.java);
        if b.count + n > max {
            return Err("more than fits in one place");
        }
        let left = |g: &mut Self, s: &mut Session, p: Place| g.click_slot(s, p, 0, 0);
        let right = |g: &mut Self, s: &mut Session, p: Place, n: i32| (0..n).for_each(|_| g.click_slot(s, p, 1, 0));
        if from == Place::Cursor {
            if n == a.count {
                left(self, s, to)
            } else {
                right(self, s, to, n)
            }
            return Ok(());
        }
        if let Some(p) = around {
            left(self, s, p);
        }
        // pick up the right number
        let rest = if n == a.count {
            left(self, s, from);
            0
        } else if n == (a.count + 1) / 2 {
            right(self, s, from, 1);
            0
        } else {
            left(self, s, from);
            a.count - n
        };
        if to == Place::Cursor {
            right(self, s, from, rest);
            if let Some(p) = around {
                // together with what was carried before
                left(self, s, p);
                left(self, s, p);
            }
            return Ok(());
        }
        if rest == 0 {
            left(self, s, to);
        } else {
            right(self, s, to, n);
            left(self, s, from);
        }
        if let Some(p) = around {
            left(self, s, p);
        }
        Ok(())
    }
    fn swap_clicks(&mut self, s: &mut Session, a: Place, b: Place) -> Result<(), Bad> {
        match (a, b) {
            (Place::Cursor, p) | (p, Place::Cursor) => self.click_slot(s, p, 0, 0),
            // number keys
            (p, Place::Me(n @ 36..45)) | (Place::Me(n @ 36..45), p) => self.click_slot(s, p, n as i8 - 36, 2),
            (p, Place::Me(45)) | (Place::Me(45), p) => self.click_slot(s, p, 40, 2),
            _ if self.inventory.view.cursor.is_empty() => {
                [a, b, a].into_iter().for_each(|p| self.click_slot(s, p, 0, 0));
            }
            _ => return Err("the hand isn't empty"),
        }
        Ok(())
    }
    /// Where the open window (or the player's own) shows what comes out.
    pub fn result_place(&self) -> Option<Place> {
        match &self.inventory.window {
            None => Some(Place::Me(0)),
            Some(w) => w.menu.result.map(Place::Own),
        }
    }
    pub fn result(&self) -> &Stack {
        self.result_place().map_or(&NOTHING, |p| self.inventory.truth.get(p))
    }
    /// Takes `n` of what was made and puts them somewhere.
    fn take_made(&mut self, s: &mut Session, m: &mut Made, to: Place, mut n: i32) -> Result<(), Bad> {
        let there = self.inventory.view.get(to).clone();
        if n <= 0 || m.item.is_empty() {
            return Err("nothing was made");
        }
        if let Some(most) = &mut m.most {
            *most -= n;
            if *most < 0 {
                return Err("there isn't enough for so many");
            }
        }
        if !there.is_empty() && !there.same(&m.item) {
            return Err("something else is there");
        }
        if there.count + n > m.item.max(&s.java) {
            return Err("more than fits in one place");
        }
        self.believe(to, Stack { count: there.count + n, ..m.item.clone() });
        if m.creative {
            return Ok(());
        }
        let slot = self.result_place().ok_or("nothing was made")?;
        let carried = to != Place::Cursor && m.left == 0 && !self.inventory.view.cursor.is_empty();
        let around = if carried { Some(self.free_slot(Some(to))?) } else { None };
        if let Some(p) = around {
            self.click_slot(s, p, 0, 0);
        }
        while n > 0 {
            if m.left == 0 {
                if let Some(id) = m.recipe {
                    let window = self.inventory.window.as_ref().map_or(0, |w| w.id as i32);
                    s.to_java("place_recipe", JavaWriter::new().varint(window).varint(id).bool(false));
                }
                self.click_slot(s, slot, 0, 0);
                m.left = m.item.count.max(1);
            }
            let k = n.min(m.left);
            if to != Place::Cursor {
                if k == m.left {
                    self.click_slot(s, to, 0, 0);
                } else {
                    (0..k).for_each(|_| self.click_slot(s, to, 1, 0));
                }
            }
            m.left -= k;
            n -= k;
        }
        if let Some(p) = around.filter(|_| m.left == 0) {
            self.click_slot(s, p, 0, 0);
        }
        Ok(())
    }
    /// The client chose a recipe or an offer.
    fn start_recipe(&mut self, s: &mut Session, n: u32, times: i32, from_pack: bool) -> Result<Option<Made>, Bad> {
        let menu = self.inventory.window.as_ref().map_or("", |w| w.menu.name);
        let window = self.inventory.window.as_ref().map_or(0, |w| w.id as i32);
        let _ = times;
        match menu {
            "merchant" => {
                let i = n.checked_sub(1).ok_or("no such offer")?;
                let gives = self.inventory.window.as_ref().and_then(|w| w.offers.get(i as usize)).ok_or("no such offer")?.clone();
                s.to_java("select_trade", JavaWriter::new().varint(i as i32));
                Ok(Some(Made { item: gives, ..Made::default() }))
            }
            "enchantment" => {
                let i = self.inventory.window.as_ref().and_then(|w| w.enchantment(n)).ok_or("no such offer")?;
                s.to_java("container_button_click", JavaWriter::new().varint(window).varint(i));
                // the same item with something new
                Ok(Some(Made { item: self.inventory.view.get(Place::Own(0)).clone(), creative: true, ..Made::default() }))
            }
            "stonecutter" => {
                let input = self.inventory.view.get(Place::Own(0)).id;
                let (i, item) = self.recipes.cut(n, input).ok_or("no such recipe")?;
                s.to_java("container_button_click", JavaWriter::new().varint(window).varint(i));
                Ok(Some(Made { item, ..Made::default() }))
            }
            _ if from_pack => {
                let (recipe, item) = self.recipes.known(n).ok_or("no such recipe")?;
                Ok(Some(Made { item, recipe: Some(recipe), ..Made::default() }))
            }
            _ => {
                let grid = match menu {
                    "" => 1..5,
                    "crafting" => 1..10,
                    _ => 0..0,
                };
                let place = |i| if menu.is_empty() { Place::Me(i) } else { Place::Own(i) };
                let least = grid.map(|i| self.inventory.view.get(place(i)).count).filter(|n| *n > 0).min();
                let item = self.result().clone();
                Ok(Some(Made { most: least.map(|n| n * item.count), item, ..Made::default() }))
            }
        }
    }
    /// A villager's offer, chosen in the old way.
    pub fn chosen(&mut self, s: &mut Session, r: &mut Reader) -> Result<(), Bad> {
        const TRADE: u8 = 62;
        let (_, what, data) = (r.uvar64()?, r.u8()?, r.var()?);
        if what == TRADE && data >= 0 {
            s.to_java("select_trade", JavaWriter::new().varint(data));
        }
        Ok(())
    }
}
