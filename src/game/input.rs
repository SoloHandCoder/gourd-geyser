//! What the player does with keys, fingers and sticks: moving, sneaking, flying.
use super::Game;
use super::looks::flag;
use super::start::EYES;
use crate::io::{Bad, Reader, Writer};
use crate::java::JavaWriter;
use crate::session::Session;
use crate::{ids, versions};

/// Bits of the list in "PlayerAuthInput".
mod key {
    macro_rules! keys {
        ($($name:ident = $n:literal)*) => { $(pub const $name: u32 = $n;)* };
    }
    keys! {
        JUMPING = 6 UP = 10 DOWN = 11 LEFT = 12 RIGHT = 13 START_SPRINTING = 25 STOP_SPRINTING = 26 START_SNEAKING = 27
        STOP_SNEAKING = 28 START_SWIMMING = 29 STOP_SWIMMING = 30 START_GLIDING = 32 STOP_GLIDING = 33 TELEPORTED = 37
        MISSED_SWING = 39 START_CRAWLING = 40 STOP_CRAWLING = 41 START_FLYING = 42 STOP_FLYING = 43 IN_VEHICLE = 45 PADDLE_LEFT = 46
        PADDLE_RIGHT = 47 HORIZONTAL_COLLISION = 49 VERTICAL_COLLISION = 50 SWAP_HANDS = 65
    }
}
#[derive(Debug, Default)]
pub struct Input {
    sneaking: bool,
    sprinting: bool,
    swimming: bool,
    crawling: bool,
    pub riding: bool,
    /// The keys that Java knows about.
    keys: u8,
    /// How fast the player moved up or down in the tick before.
    fell: f32,
    /// Packets since the last one that said where the player is.
    quiet: u32,
    /// How long the jump key is held on an animal.
    jumping: u32,
    touch: bool,
}
impl Input {
    /// If the player does one of these things.
    pub fn does(&self, f: u32) -> bool {
        match f {
            flag::SNEAKING => self.sneaking,
            flag::SPRINTING => self.sprinting,
            flag::SWIMMING => self.swimming,
            _ => self.crawling,
        }
    }
    pub fn size(&self) -> (f32, f32) {
        (
            0.6,
            if self.swimming || self.crawling {
                0.6
            } else if self.sneaking {
                1.5
            } else {
                1.8
            },
        )
    }
}
/// Bedrock counts in short numbers. 0.3 must not become 0.30000001, or the player would be inside of the wall.
fn exact(c: f32) -> f64 {
    c.to_string().parse().unwrap_or(c as f64)
}
/// The height of the feet. The floor is always at a multiple of 1/16, no matter how the number was rounded on the way.
fn feet(y: f32, on_ground: bool) -> f64 {
    let y = y as f64 - EYES as f64;
    let step = (y * 16.0).round() / 16.0;
    if (y - step).abs() < if on_ground { 0.002 } else { 0.0002 } { step } else { (y * 10000.0).round() / 10000.0 }
}

impl Game {
    pub fn moved(&mut self, s: &mut Session, r: &mut Reader) -> Result<(), Bad> {
        let old = s.protocol < versions::V26_50;
        let ([pitch, yaw], pos, _, head) = (r.vec2()?, r.vec3()?, r.vec2()?, r.f32()?);
        if old {
            r.bool()?;
        }
        let mut keys = 0u128;
        for _ in 0..r.count(1)? {
            keys |= 1 << (r.var()?.clamp(0, 127));
        }
        let on = |k: u32| keys >> k & 1 == 1;
        self.input.touch = r.uvar()? == 2;
        (r.uvar()?, r.var()?, r.vec2()?, r.uvar64()?);
        let delta = r.vec3()?;
        // each of these can be there or not; before 26.50 that was said twice
        let there = |r: &mut Reader| -> Result<bool, Bad> { if old && !r.bool()? { Ok(false) } else { r.bool() } };
        if there(r)? {
            self.item_use_in_input(s, r)?;
        }
        if there(r)? {
            self.stack_request(s, r)?;
        }
        let mut digging = vec![];
        if there(r)? {
            for _ in 0..r.count(5)?.min(100) {
                digging.push((r.var()?, r.block()?, r.var()?));
            }
        }
        let turned = if there(r)? { Some(r.vec2()?) } else { None };
        if there(r)? {
            r.var64()?;
        }
        if ![pitch, yaw, head].iter().chain(&pos).chain(&delta).all(|n| n.is_finite()) || pos.iter().any(|c| c.abs() > 4e7) {
            return Err("it moves to nowhere");
        }
        self.keys(s, keys);
        for (action, at, face) in digging {
            self.dig_action(s, action, at, face);
        }
        if !self.spawned {
            return Ok(());
        }
        let on_ground = on(key::VERTICAL_COLLISION) && self.input.fell < 0.0 && !self.input.riding && self.mode != 3;
        self.input.fell = delta[1];
        let to = [exact(pos[0]), feet(pos[1], on_ground), exact(pos[2])];
        if let Some((_, tries)) = &mut self.teleport {
            let near = (0..3).map(|i| (to[i] - self.pos[i]).powi(2)).sum::<f64>() < 4.0;
            if near || on(key::TELEPORTED) {
                self.confirm(s);
            } else {
                *tries += 1;
                if *tries % 40 == 0 {
                    s.debug(|| "didn't go where it was sent, so it's sent again".into());
                    self.move_client(s, 2);
                }
                return Ok(());
            }
        }
        // sideways in the bed isn't a direction to look at
        if self.entities.all.get(&self.me).is_some_and(|e| e.bed.is_some()) {
            return Ok(());
        }
        // Java counts on, Bedrock starts again after a full turn
        let yaw = self.yaw + (yaw - self.yaw + 180.0).rem_euclid(360.0) - 180.0;
        if let Some((vehicle, kind)) = self.vehicle(&s.java.clone()) {
            if on(key::IN_VEHICLE) {
                self.drive(s, vehicle, kind, pos, turned, keys);
            }
            self.turn(s, yaw, pitch, false);
            s.to_java("client_tick_end", JavaWriter::new());
            return Ok(());
        }
        let far = (0..3).map(|i| (to[i] - self.pos[i]).powi(2)).sum::<f64>();
        if far > 300.0 {
            s.debug(|| format!("moved from {:.1?} to {to:.1?} at once, which is refused", self.pos));
            self.move_client(s, 2);
            return Ok(());
        }
        self.input.quiet += 1;
        let flags = on_ground as u8 | (on(key::HORIZONTAL_COLLISION) as u8) << 1;
        if far > 4e-8 || self.input.quiet >= 20 {
            self.input.quiet = 0;
            (self.pos, self.on_ground) = (to, on_ground);
            let w = JavaWriter::new().f64(to[0]).f64(to[1]).f64(to[2]);
            if (yaw, pitch) != (self.yaw, self.pitch) {
                (self.yaw, self.pitch) = (yaw, pitch);
                s.to_java("move_player_pos_rot", w.f32(yaw).f32(pitch).u8(flags));
            } else {
                s.to_java("move_player_pos", w.u8(flags));
            }
            if self.around != self.chunk() {
                self.publish(s);
            }
        } else if !self.turn(s, yaw, pitch, on_ground) && on_ground != self.on_ground {
            s.to_java("move_player_status_only", JavaWriter::new().u8(flags));
        }
        self.on_ground = on_ground;
        s.to_java("client_tick_end", JavaWriter::new());
        Ok(())
    }
    /// Tells Java where the player looks, if that is new.
    fn turn(&mut self, s: &mut Session, yaw: f32, pitch: f32, on_ground: bool) -> bool {
        let new = (yaw, pitch) != (self.yaw, self.pitch);
        if new {
            (self.yaw, self.pitch) = (yaw, pitch);
            s.to_java("move_player_rot", JavaWriter::new().f32(yaw).f32(pitch).u8(on_ground as u8));
        }
        new
    }
    fn command_java(&self, s: &mut Session, action: i32, data: i32) {
        s.to_java("player_command", JavaWriter::new().varint(self.me).varint(action).varint(data));
    }
    fn keys(&mut self, s: &mut Session, keys: u128) {
        let on = |k: u32| keys >> k & 1 == 1;
        let i = &mut self.input;
        // both can come at once, and then nothing changes
        let change = |now: &mut bool, start: u32, stop: u32| {
            let new = if on(start) == on(stop) { *now } else { on(start) };
            std::mem::replace(now, new) != new
        };
        let mut changed = change(&mut i.sneaking, key::START_SNEAKING, key::STOP_SNEAKING);
        changed |= change(&mut i.swimming, key::START_SWIMMING, key::STOP_SWIMMING);
        changed |= change(&mut i.crawling, key::START_CRAWLING, key::STOP_CRAWLING);
        let sprint = change(&mut i.sprinting, key::START_SPRINTING, key::STOP_SPRINTING);
        let now = [(key::UP, 1), (key::DOWN, 2), (key::LEFT, 4), (key::RIGHT, 8), (key::JUMPING, 16)];
        let pressed = now.iter().filter(|k| on(k.0)).map(|k| k.1).sum::<u8>() | (i.sneaking as u8) << 5 | (i.sprinting as u8) << 6;
        if pressed != i.keys {
            i.keys = pressed;
            s.to_java("player_input", JavaWriter::new().u8(pressed));
        }
        let (sprinting, touch) = (i.sprinting, i.touch);
        if sprint {
            self.command_java(s, if sprinting { 1 } else { 2 }, 0);
        }
        if changed || sprint {
            self.entities.touch(self.me);
        }
        if on(key::START_FLYING) && !on(key::STOP_FLYING) || on(key::STOP_FLYING) && self.body.flying {
            let fly = on(key::START_FLYING);
            if fly && !self.body.may_fly || self.mode == 3 {
                self.send_abilities(s);
            } else {
                self.body.flying = fly;
                s.to_java("player_abilities", JavaWriter::new().u8((fly as u8) << 1));
            }
        }
        if on(key::START_GLIDING) && !on(key::STOP_GLIDING) {
            self.command_java(s, 6, 0);
        }
        if on(key::MISSED_SWING) {
            s.to_java("punch", JavaWriter::new());
            if touch {
                self.animate(s, self.me, 1, 0.0, 0);
            }
        }
        if on(key::SWAP_HANDS) {
            self.dig_packet(s, super::blocks::act::SWAP_HANDS, [0; 3], 0);
        }
    }
    /// The client moves what it rides: boats and animals with a saddle.
    fn drive(&mut self, s: &mut Session, id: i32, kind: &crate::tables::Kind, pos: [f32; 3], turned: Option<[f32; 2]>, keys: u128) {
        let on = |k: u32| keys >> k & 1 == 1;
        let Some([pitch, yaw]) = turned.filter(|t| t.iter().all(|a| a.is_finite())) else { return };
        let Some(e) = self.entities.all.get_mut(&id) else { return };
        if e.riders.first() != Some(&self.me) {
            return;
        }
        let to = [exact(pos[0]), exact(pos[1] - kind.offset), exact(pos[2])];
        if (0..3).map(|i| (to[i] - e.pos[i]).powi(2)).sum::<f64>() > 100.0 {
            return;
        }
        let yaw = if kind.is_boat() { yaw - 90.0 } else { yaw };
        let falls = to[1] < e.pos[1] - 1e-3;
        (e.pos, e.yaw, e.pitch, e.head) = (to, yaw, pitch, yaw);
        self.pos = to;
        let w = JavaWriter::new().f64(to[0]).f64(to[1]).f64(to[2]).f32(yaw).f32(pitch).bool(!falls);
        s.to_java("move_vehicle", w);
        if kind.is_boat() {
            // Bedrock names the side of the paddle, Java the side it turns to
            let (left, right) = (on(key::UP) || on(key::PADDLE_RIGHT), on(key::UP) || on(key::PADDLE_LEFT));
            s.to_java("paddle_boat", JavaWriter::new().bool(left).bool(right));
        } else if on(key::JUMPING) {
            self.input.jumping += 1;
        } else if self.input.jumping > 0 {
            let n = std::mem::take(&mut self.input.jumping) as f32;
            let strength = if n < 10.0 { n * 0.1 } else { 0.8 + 2.0 / (n - 9.0) * 0.1 };
            self.command_java(s, 3, (strength * 100.0) as i32);
        }
        if self.around != self.chunk() {
            self.publish(s);
        }
    }
    /// The few actions that still have a packet of their own.
    pub fn player_action(&mut self, s: &mut Session, action: i32) -> Result<(), Bad> {
        match action {
            // stop sleeping
            6 => self.command_java(s, 0, 0),
            // respawned
            7 => {
                self.entity_event(s, self.me, 18, 0);
                self.send_attributes(s);
            }
            // arrived in another dimension
            14 => {
                s.send(ids::PlayStatus, Writer::new().i32_be(3));
                self.send_attributes(s);
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_stay_out_of_walls() {
        assert_eq!(exact(-15.7), -15.7);
        assert_eq!(feet(64.0 + EYES, true), 64.0);
        assert_eq!(feet(70.9375 + EYES + 0.0004, true), 70.9375);
        assert!((feet(70.42 + EYES, false) - 70.42).abs() < 2e-4);
    }
}
