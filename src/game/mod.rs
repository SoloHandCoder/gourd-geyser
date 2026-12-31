//! The game itself: Java's packets become Bedrock's and the other way round.
//!
//! The server talks to a Bedrock player as if it was a Java player. [`Game`] remembers what such a client would know, as far
//! as it's needed to translate.
mod blocks;
mod boards;
mod chat;
mod effects;
mod entities;
mod input;
mod inventory;
mod looks;
mod maps;
mod players;
mod recipes;
mod start;
mod tiles;
mod use_item;
mod windows;
mod world;

pub use players::{Skin, Skins};

use crate::data::Bedrock;
use crate::host::Ms;
use crate::ids;
use crate::io::{Bad, Reader, Writer};
use crate::java::{Java, JavaReader, JavaWriter};
use crate::session::Session;
use std::collections::HashMap;
use std::rc::Rc;

/// One of the three dimensions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dimension {
    /// Bedrock's number for it.
    pub id: i32,
    pub min: i32,
    /// How many blocks Bedrock and Java have above each other. Bedrock's Nether is lower.
    pub height: i32,
    pub java_height: i32,
}
impl Dimension {
    fn of(name: &str) -> Self {
        let (id, min, height, java_height) = match name {
            "the_nether" => (1, 0, 128, 256),
            "the_end" => (2, 0, 256, 256),
            _ => (0, -64, 384, 384),
        };
        Self { id, min, height, java_height }
    }
}
fn bedrock_id(java: i32) -> u64 {
    java as u32 as u64 + 1
}
/// How long one tick of the game takes.
pub const TICK: Ms = 50;

pub struct Game {
    pub data: Rc<Bedrock>,
    /// The player's number in Java.
    pub me: i32,
    pub dim: Dimension,
    pub mode: i32,
    pub view_distance: i32,
    chunks: HashMap<(i32, i32), world::Chunk>,
    /// The chunk that was the middle when the client was told which chunks to keep.
    around: (i32, i32),
    /// The client has loaded the world.
    /// If the client knows which world it enters. Nothing may come before that.
    entered: bool,
    initialized: bool,
    /// Java said where the player is in this dimension.
    spawned: bool,
    /// A teleport the client didn't confirm yet: Java's number and how many times the client moved since.
    teleport: Option<(i32, u32)>,
    pos: [f64; 3],
    yaw: f32,
    pitch: f32,
    on_ground: bool,
    /// What Java knows: place, yaw, pitch, on the ground.
    sent: ([f64; 3], f32, f32, bool),
    rain: f32,
    thunder: f32,
    /// If the sun moves.
    runs: Option<bool>,
    ticked: Ms,
    input: input::Input,
    dig: blocks::Dig,
    entities: entities::Entities,
    players: players::Players,
    inventory: inventory::Inventory,
    recipes: recipes::Recipes,
    maps: maps::Maps,
    records: effects::Records,
    boards: boards::Boards,
    writing: chat::Writing,
    body: entities::Body,
    /// Fluids and food in use: when the use of an item started.
    using: use_item::Using,
}

impl Game {
    pub fn new(data: Rc<Bedrock>) -> Self {
        Self {
            data,
            me: 0,
            dim: Dimension::of("overworld"),
            mode: 0,
            view_distance: 8,
            chunks: HashMap::new(),
            around: (i32::MAX, 0),
            entered: false,
            initialized: false,
            spawned: false,
            teleport: None,
            pos: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            on_ground: false,
            sent: Default::default(),
            rain: 0.0,
            thunder: 0.0,
            runs: None,
            ticked: 0,
            input: Default::default(),
            dig: Default::default(),
            entities: Default::default(),
            players: Default::default(),
            inventory: Default::default(),
            recipes: Default::default(),
            maps: Default::default(),
            records: Default::default(),
            boards: Default::default(),
            writing: Default::default(),
            body: Default::default(),
            using: Default::default(),
        }
    }
    /// Bedrock's number for an entity: Java's, but never 0, because that means "none".
    pub fn id(&self, java: i32) -> u64 {
        bedrock_id(java)
    }
    pub fn java_id(&self, id: u64) -> i32 {
        id.wrapping_sub(1) as u32 as i32
    }

    /// A packet from the server.
    pub fn java(&mut self, s: &mut Session, name: &str, data: &[u8]) -> Result<(), Bad> {
        let r = &mut JavaReader(data);
        match name {
            "login" => self.login(s, r)?,
            "respawn" => self.respawn(s, r)?,
            "player_position" => self.position(s, r)?,
            "keep_alive" => {
                let k = r.i64()?;
                s.to_java("keep_alive", JavaWriter::new().i64(k));
            }
            "ping" => {
                let k = r.i32()?;
                s.to_java("pong", JavaWriter::new().i32(k));
            }
            "disconnect" => {
                let text = s.java.clone().read_text(r)?;
                s.game_over(&text);
            }
            "chunk_batch_finished" => s.to_java("chunk_batch_received", JavaWriter::new().f32(20.0)),
            "level_chunk_with_light" => self.level_chunk(s, r)?,
            "forget_level_chunk" => {
                let at = r.i64()?;
                self.chunks.remove(&(at as i32, (at >> 32) as i32));
            }
            "block_update" => {
                let (pos, state) = (r.pos()?, r.varint()?);
                self.set_block(s, pos, state);
            }
            "section_blocks_update" => self.section_update(s, r)?,
            "block_entity_data" => self.tile_update(s, r)?,
            "block_event" => self.block_event(s, r)?,
            "block_destruction" => self.cracks_of_others(s, r)?,
            "set_chunk_cache_radius" => {
                self.view_distance = r.varint()?.clamp(2, 64);
                s.send(ids::ChunkRadiusUpdated, Writer::new().var(self.view_distance));
                if self.spawned {
                    self.publish(s);
                }
            }
            "set_time" => self.time(s, r)?,
            "game_event" => self.game_event(s, r)?,
            "change_difficulty" => {
                let d = r.varint()?;
                s.send(ids::SetDifficulty, Writer::new().uvar(d.clamp(0, 3) as u32));
            }
            "set_default_spawn_position" => {
                let (_, pos) = (r.id()?, r.pos()?);
                s.send(ids::SetSpawnPosition, Writer::new().var(1).block(pos).var(0).block(pos));
            }
            "player_abilities" => self.abilities(s, r)?,
            "transfer" => {
                let (host, port) = (r.str()?.to_owned(), r.varint()?);
                let mut w = Writer::new();
                w.str(&host).u16(port as u16).bool(false);
                if s.protocol >= crate::versions::V26_70 {
                    w.bool(false);
                }
                s.send(ids::Transfer, &w);
            }
            "sound" | "sound_entity" | "stop_sound" | "level_event" | "level_particles" | "explode" => self.effect(s, name, r)?,
            "system_chat"
            | "player_chat"
            | "disguised_chat"
            | "set_title_text"
            | "set_subtitle_text"
            | "set_action_bar_text"
            | "set_titles_animation"
            | "clear_titles"
            | "set_objective"
            | "set_display_objective"
            | "set_score"
            | "reset_score"
            | "set_player_team"
            | "boss_event"
            | "commands"
            | "tab_list"
            | "player_combat_kill"
            | "update_advancements" => self.text(s, name, r)?,
            "player_info_update" | "player_info_remove" => self.player_list(s, name, r)?,
            "set_health" | "set_experience" | "update_attributes" | "update_mob_effect" | "remove_mob_effect" => self.condition(s, name, r)?,
            "container_set_content"
            | "container_set_slot"
            | "container_set_data"
            | "set_cursor_item"
            | "set_player_inventory"
            | "set_held_slot"
            | "open_screen"
            | "mount_screen_open"
            | "container_close"
            | "merchant_offers"
            | "cooldown"
            | "open_book"
            | "open_sign_editor"
            | "block_changed_ack"
            | "map_item_data"
            | "pong_response" => self.window(s, name, r)?,
            "recipe_book_add" | "recipe_book_remove" | "update_recipes" => self.recipe_packet(s, name, r)?,
            _ => self.entity(s, name, r)?,
        }
        Ok(())
    }

    /// A packet from the client.
    pub fn bedrock(&mut self, s: &mut Session, id: u16, data: &[u8]) -> Result<(), Bad> {
        if !self.entered {
            return Ok(());
        }
        let r = &mut Reader(data);
        match id {
            ids::RequestChunkRadius => {
                let n = r.var()?;
                s.debug(|| format!("wants to see {n} chunks far, gets {}", self.view_distance));
                s.send(ids::ChunkRadiusUpdated, Writer::new().var(self.view_distance));
            }
            ids::SetLocalPlayerAsInitialized => {
                if !std::mem::replace(&mut self.initialized, true) {
                    s.debug(|| "has loaded the world".into());
                    if self.spawned {
                        s.to_java("player_loaded", JavaWriter::new());
                    }
                }
            }
            ids::PlayerAuthInput => self.moved(s, r)?,
            ids::PlayerAction => {
                let _who = r.uvar64()?;
                let action = r.var()?;
                self.player_action(s, action)?;
            }
            ids::Respawn => {
                let (_, state) = (r.vec3()?, r.u8()?);
                if state == 2 {
                    s.to_java("client_command", JavaWriter::new().varint(0));
                }
            }
            ids::ShowCredits => s.to_java("client_command", JavaWriter::new().varint(0)),
            ids::NetworkStackLatency => {
                let (time, wants) = (r.i64()?, r.bool()?);
                if wants {
                    s.send(ids::NetworkStackLatency, Writer::new().i64(time).bool(false));
                } else {
                    self.latency_answer(s);
                }
            }
            ids::Text => self.said(s, r)?,
            ids::CommandRequest => self.command(s, r)?,
            ids::ModalFormResponse => self.form_answer(s, r)?,
            ids::InventoryTransaction => self.transaction(s, r)?,
            ids::ItemStackRequest => self.stack_requests(s, r)?,
            ids::MobEquipment => self.selects(s, r)?,
            ids::ContainerClose => self.closes(s, r)?,
            ids::MapInfoRequest => self.wants_map(s, r)?,
            ids::LecternUpdate => self.turns_page(s, r)?,
            ids::Interact => self.interact(s, r)?,
            ids::Animate => self.swings(s, r)?,
            ids::BlockPickRequest | ids::EntityPickRequest => self.pick(s, id, r)?,
            ids::BlockEntityData => self.sign_text(s, r)?,
            ids::BookEdit => self.book_edit(s, r)?,
            ids::EntityEvent => self.chosen(s, r)?,
            ids::SetPlayerGameType | ids::RequestAbility => self.wants_ability(s, id, r)?,
            _ => {}
        }
        Ok(())
    }

    /// Has to be called often.
    pub fn work(&mut self, s: &mut Session) {
        if !self.entered || s.now < self.ticked + TICK {
            return;
        }
        // behind by a tick at most, so that nothing is made up for after a pause
        self.ticked = (self.ticked + TICK).max(s.now.saturating_sub(TICK));
        self.dig_tick(s);
        self.entity_tick(s);
        self.recipe_tick(s);
        self.inventory_tick(s);
        self.board_tick(s);
    }
    /// For the log: a kind of block by Java's number of the state.
    pub fn state_name(java: &Java, n: i32) -> &str {
        java.state(n).map_or("?", |s| &s.name)
    }
}
