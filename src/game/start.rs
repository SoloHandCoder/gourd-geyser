//! Entering the world, other dimensions, and what is true for the whole world: time, weather, difficulty, game mode.
use super::{Dimension, Game};
use crate::io::{Bad, Writer};
use crate::java::{JavaReader, JavaWriter};
use crate::session::Session;
use crate::{ids, versions};

/// The view of a player is this far above the feet, and Bedrock talks about the view.
pub const EYES: f32 = 1.62001;
const SPECTATOR: i32 = 3;

/// A game rule: name and value.
pub enum Rule {
    Yes(&'static str, bool),
    Number(&'static str, i32),
}
fn rules(w: &mut Writer, list: &[Rule]) {
    w.list(list.iter(), |w, r| match r {
        Rule::Yes(n, v) => _ = w.str(n).bool(false).uvar(1).bool(*v),
        Rule::Number(n, v) => _ = w.str(n).bool(false).uvar(2).i32(*v),
    });
}
/// Java's game modes are survival, creative, adventure, spectator.
fn mode(java: i32) -> i32 {
    match java {
        // a survival player that can look only
        SPECTATOR => 3,
        m => m.clamp(0, 2),
    }
}
/// The part that "Login" and "Respawn" of Java have in common.
struct Spawn {
    dimension: String,
    mode: i32,
}
fn spawn(r: &mut JavaReader) -> Result<Spawn, Bad> {
    r.varint()?;
    let s = Spawn { dimension: r.id()?.into(), mode: r.varint()? };
    // the game mode before, a flat world
    (r.varint()?, r.bool()?);
    if r.bool()? {
        (r.id()?, r.pos()?);
    }
    (r.varint()?, r.varint()?);
    Ok(s)
}

impl Game {
    pub fn login(&mut self, s: &mut Session, r: &mut JavaReader) -> Result<(), Bad> {
        self.me = r.i32()?;
        r.bool()?;
        for _ in 0..r.count(1)? {
            r.id()?;
        }
        r.varint()?;
        self.view_distance = r.varint()?.clamp(2, 64);
        (r.varint()?, r.bool()?);
        let death_screen = r.bool()?;
        r.bool()?;
        let spawn = spawn(r)?;
        self.dim = Dimension::of(&spawn.dimension);
        self.mode = spawn.mode;
        // empty lists: Bedrock wants them before the world
        s.send(ids::JigsawStructureData, &Writer(JIGSAW.to_vec()));
        s.send(ids::VoxelShapes, &Writer(vec![0; 4]));
        self.start_game(s);
        self.entered = true;
        s.send(ids::ItemComponent, &self.data.item_packet);
        self.reset_player(s);
        self.send_empty_chunk(s, 0, 0);
        s.send(ids::BiomeDefinitionList, &self.data.biome_packet);
        s.send(ids::AvailableEntityIdentifiers, &self.data.entity_packet);
        let mut w = Writer::new();
        w.list(["first_person", "free", "third_person", "third_person_front"].iter(), |w, name| {
            // 16 settings that stay as they are; hear what the player hears, see the player's effects; two more
            w.str(&format!("minecraft:{name}")).str("").bytes(&[0; 16]).bytes(&[1, 1, 1, 1, 0, 0]);
            if s.protocol >= versions::V26_50 {
                w.bytes(&[0, 0]);
            }
        });
        s.send(ids::CameraPresets, &w);
        s.send(ids::CreativeContent, &self.data.creative_packet);
        s.send(ids::PlayStatus, Writer::new().i32_be(3));
        s.send(ids::SetCommandsEnabled, Writer::new().bool(true));
        self.send_attributes(s);
        let mut w = Writer::new();
        rules(
            &mut w,
            &[
                Rule::Yes("naturalregeneration", false),
                Rule::Yes("keepinventory", true),
                Rule::Number("spawnradius", 0),
                Rule::Yes("recipesunlock", true),
                Rule::Yes("locatorBar", true),
                Rule::Yes("doimmediaterespawn", !death_screen),
            ],
        );
        s.send(ids::GameRulesChanged, &w);
        if self.mode == SPECTATOR {
            self.set_mode(s, SPECTATOR);
        }
        Ok(())
    }
    fn start_game(&self, s: &mut Session) {
        let mut w = Writer::new();
        let me = self.id(self.me);
        w.var64(me as i64).uvar64(me).var(if self.mode == SPECTATOR { 0 } else { mode(self.mode) });
        // somewhere, until Java says where; looking somewhere
        w.vec3([0.0, 69.0, 0.0]).vec2([1.0, 1.0]);
        // seed, no biome of its own, dimension, a world without borders, survival, not hardcore, easy, spawn, no achievements
        w.i64(-1).i16(0).str("").var(self.dim.id).var(1).var(0).bool(false).var(1).block([0; 3]).bool(true);
        // not made for or in the editor
        w.var(0).bool(false).bool(false);
        if s.protocol >= versions::V26_60 {
            w.u8(0);
        }
        // day cycle, no education features, no rain
        w.var(-1).uvar(0).bool(false).str("").f32(0.0).f32(0.0);
        // several players, everyone may join, commands, no required packs, no rules yet
        w.bool(false).bool(true).bool(true).var(4).var(4).bool(true).bool(false).uvar(0);
        let experiments = ["data_driven_items", "upcoming_creator_features", "experimental_molang_features"];
        w.u32(experiments.len() as u32);
        experiments.iter().for_each(|e| _ = w.str(e).bool(true));
        // was experimental before, no bonus chest, no map, permission: member, how far things happen
        w.bool(true).bool(false).bool(false).u8(1).i32(4);
        for locked in [false; 10] {
            w.bool(locked);
        }
        // any version, no limits, no links, no forced experiments, everyone may chat and interact
        w.str("*").i32(0).i32(0).bool(false).str("").str("").bool(false).u8(0).bool(false).var(0).bool(false);
        w.str(&s.settings.name).str(&s.settings.name).str("00000000-0000-0000-0000-000000000000").bool(false);
        // the server decides which blocks break; time; enchantments
        w.var(0).bool(true).i64(-1).var(0);
        w.bytes(&self.data.block_properties.0);
        // the server decides about the inventory
        w.str("").bool(true).str("Gourd");
        crate::nbt::Tag::map().write_network(&mut w);
        w.i64(0).uuid(u128::from_be_bytes(crate::host::random())).bool(false).bool(false).bool(false).bool(false);
        w.str("").str("").str("").str("");
        s.send(ids::StartGame, &w);
    }

    pub fn respawn(&mut self, s: &mut Session, r: &mut JavaReader) -> Result<(), Bad> {
        let spawn = spawn(r)?;
        let to = Dimension::of(&spawn.dimension);
        self.forget_windows(s);
        self.forget_bars(s);
        self.forget_entities(s);
        self.reset_player(s);
        if spawn.mode != self.mode {
            self.set_mode(s, spawn.mode);
        }
        self.chunks.clear();
        for (on, event) in [(&mut self.rain, 3003), (&mut self.thunder, 3004)] {
            if std::mem::take(on) > 0.0 {
                s.send(ids::LevelEvent, Writer::new().var(event).vec3([0.0; 3]).var(0));
            }
        }
        if to.id == self.dim.id {
            // the client only leaves its old chunks behind if the dimension is another one
            let other = Dimension::of(if to.id == 0 { "the_nether" } else { "overworld" });
            self.change_dimension(s, other);
        }
        self.change_dimension(s, to);
        Ok(())
    }
    fn change_dimension(&mut self, s: &mut Session, to: Dimension) {
        s.debug(|| format!("changes to dimension {}", to.id));
        self.dim = to;
        self.spawned = false;
        let place = [0.0, 32767.0, 0.0];
        s.send(ids::ChangeDimension, Writer::new().var(self.dim.id).vec3(place).bool(true).bool(false));
        s.send(ids::StopSound, Writer::new().str("").bool(true).bool(false));
        // tells the client that the new dimension is there; without this it waits forever
        let me = self.id(self.me);
        s.send(ids::PlayerAction, Writer::new().uvar64(me).var(14).block([0; 3]).block([0; 3]).var(0));
        let (x, z) = ((self.pos[0].floor() as i32) >> 4, (self.pos[2].floor() as i32) >> 4);
        for dx in -3..=3 {
            for dz in -3..=3 {
                self.send_empty_chunk(s, x + dx, z + dz);
                self.update_block(s, [(x + dx) << 4, 80, (z + dz) << 4], self.data.air, 0);
            }
        }
    }

    /// Java puts the player somewhere.
    pub fn position(&mut self, s: &mut Session, r: &mut JavaReader) -> Result<(), Bad> {
        let id = r.varint()?;
        let (to, speed) = (r.vec3()?, r.vec3()?);
        let (yaw, pitch, flags) = (r.f32()?, r.f32()?, r.i32()?);
        let part = |flag: i32, new: f64, old: f64| if flags & 1 << flag != 0 { new + old } else { new };
        let pos = [0, 1, 2].map(|i| part(i as i32, to[i], self.pos[i]));
        if pos.iter().any(|c| !c.is_finite() || c.abs() > 4e7) {
            return Err("a place far outside of the world");
        }
        self.pos = pos;
        self.yaw = part(3, yaw as f64, self.yaw as f64) as f32;
        self.pitch = (part(4, pitch as f64, self.pitch as f64) as f32).clamp(-90.0, 90.0);
        let me = self.id(self.me);
        let first = !std::mem::replace(&mut self.spawned, true);
        if first {
            s.debug(|| format!("spawns at {pos:.1?}"));
            s.send(ids::Respawn, Writer::new().vec3(self.view()).u8(1).uvar64(0));
        }
        self.move_client(s, if first { 1 } else { 2 });
        if first || self.around != self.chunk() {
            self.publish(s);
        }
        let speed = [0, 1, 2].map(|i| part(i as i32 + 5, speed[i], 0.0) as f32);
        if speed != [0.0; 3] {
            s.send(ids::SetEntityMotion, Writer::new().uvar64(me).vec3(speed).uvar64(0));
        }
        // Java waits until the client says that it is there
        self.teleport = Some((id, 0));
        if first {
            self.confirm(s);
            if self.initialized {
                s.to_java("player_loaded", JavaWriter::new());
            }
        }
        Ok(())
    }
    /// Where the eyes are.
    pub fn view(&self) -> [f32; 3] {
        [self.pos[0] as f32, self.pos[1] as f32 + EYES, self.pos[2] as f32]
    }
    /// Tells the client where it is. 1: after a respawn, 2: a teleport.
    pub fn move_client(&self, s: &mut Session, how: u8) {
        let mut w = Writer::new();
        w.uvar64(self.id(self.me)).vec3(self.view()).vec3([self.pitch, self.yaw, self.yaw]).u8(how).bool(self.on_ground).uvar64(0);
        w.opt(Some(()).filter(|_| how == 2), |w, _| _ = w.i32(4).i32(0)).uvar64(0);
        s.send(ids::MovePlayer, &w);
    }
    /// Says that a teleport is done.
    pub fn confirm(&mut self, s: &mut Session) {
        let Some((id, _)) = self.teleport.take() else { return };
        s.to_java("accept_teleportation", JavaWriter::new().varint(id));
        let [x, y, z] = self.pos;
        let w = JavaWriter::new().f64(x).f64(y).f64(z).f32(self.yaw).f32(self.pitch);
        s.to_java("move_player_pos_rot", w.u8(0));
        self.sent = (self.pos, self.yaw, self.pitch, false);
    }
    pub fn chunk(&self) -> (i32, i32) {
        ((self.pos[0].floor() as i32) >> 4, (self.pos[2].floor() as i32) >> 4)
    }
    /// Tells the client which chunks it should keep.
    pub fn publish(&mut self, s: &mut Session) {
        self.around = self.chunk();
        let radius = (((self.view_distance + 1) as f32 * std::f32::consts::SQRT_2).ceil() as u32) << 4;
        let at = self.pos.map(|c| c.floor() as i32);
        s.send(ids::NetworkChunkPublisherUpdate, Writer::new().block(at).uvar(radius).u32(0));
    }

    // ---- the world ----

    pub fn time(&mut self, s: &mut Session, r: &mut JavaReader) -> Result<(), Bad> {
        r.i64()?;
        let mut day = None;
        for i in 0..r.count(4)? {
            let (_, time, _part, rate) = (r.varint()?, r.varlong()?, r.f32()?, r.f32()?);
            if i == 0 {
                day = Some((time, rate));
            }
        }
        if let Some((time, rate)) = day {
            s.send(ids::SetTime, Writer::new().var((time % (24000 * 1000)) as i32));
            // otherwise the client's sun would run on by itself
            let runs = rate != 0.0;
            if self.runs != Some(runs) {
                self.runs = Some(runs);
                self.rule(s, Rule::Yes("dodaylightcycle", runs));
            }
        }
        Ok(())
    }
    pub fn rule(&self, s: &mut Session, rule: Rule) {
        let mut w = Writer::new();
        rules(&mut w, &[rule]);
        s.send(ids::GameRulesChanged, &w);
    }
    pub fn set_mode(&mut self, s: &mut Session, to: i32) {
        self.mode = to;
        s.send(ids::SetPlayerGameType, Writer::new().var(mode(to)));
        self.send_abilities(s);
    }
    pub fn game_event(&mut self, s: &mut Session, r: &mut JavaReader) -> Result<(), Bad> {
        let (kind, value) = (r.u8()?, r.f32()?);
        let weather = |s: &mut Session, event: i32, strength: f32| {
            s.send(ids::LevelEvent, Writer::new().var(event).vec3([0.0; 3]).var((strength * 65535.0) as i32));
        };
        let me = self.id(self.me);
        match kind {
            0 => {
                let text = s.java.texts.get("block.minecraft.spawn.not_valid").cloned().unwrap_or_default();
                self.say(s, &text);
            }
            1 | 2 | 7 => {
                let now = [1.0, 0.0].get(kind as usize - 1).copied().unwrap_or(value).clamp(0.0, 1.0);
                match (self.rain > 0.0, now > 0.0) {
                    (false, true) => weather(s, 3001, now),
                    (true, false) => weather(s, 3003, 0.0),
                    _ => {}
                }
                self.rain = now;
            }
            8 => {
                let now = value.clamp(0.0, 1.0);
                match (self.thunder > 0.0, now > 0.0) {
                    (false, true) => weather(s, 3002, now),
                    (true, false) => weather(s, 3004, 0.0),
                    _ => {}
                }
                self.thunder = now;
            }
            3 => {
                self.set_mode(s, value as i32);
                if self.mode == SPECTATOR {
                    self.move_client(s, 2);
                }
                self.update_grid(s);
            }
            // the end of the game: seen before, or the credits
            4 if value == 0.0 => s.to_java("client_command", JavaWriter::new().varint(0)),
            4 => s.send(ids::ShowCredits, Writer::new().uvar64(me).var(0)),
            6 => self.play(s, "random.orb", self.pos, 0.5, 0.5),
            10 => s.send(ids::EntityEvent, Writer::new().uvar64(me).u8(35).var(0).bool(false)),
            11 => self.rule(s, Rule::Yes("doimmediaterespawn", value != 0.0)),
            _ => {}
        }
        Ok(())
    }
}
/// Five empty lists of structures.
const JIGSAW: &[u8] = b"\x0a\0\x09\x0aprocessors\x0a\0\x09\x0etemplate_pools\x0a\0\x09\x07jigsaws\x0a\0\x09\x0estructure_sets\x0a\0\0";
