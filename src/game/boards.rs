//! Scoreboards, teams, and bars at the top of the screen.
use super::Game;
use super::looks::{Data, data};
use crate::ids;
use crate::io::{Bad, Writer};
use crate::java::JavaReader;
use crate::session::Session;
use crate::versions;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Default)]
struct Team {
    before: String,
    after: String,
    /// The number of the color, as in `§a`.
    color: Option<i32>,
    members: HashSet<String>,
}
#[derive(Clone, Debug)]
struct Bar {
    id: u64,
    title: String,
    part: f32,
    color: i32,
    style: i32,
}
#[derive(Default)]
struct Objective {
    title: String,
    /// The value, and another text for the name.
    scores: BTreeMap<String, (i32, Option<String>)>,
}
#[derive(Default)]
pub struct Boards {
    teams: HashMap<String, Team>,
    objectives: HashMap<String, Objective>,
    /// What is on the side.
    side: Option<String>,
    changed: bool,
    /// The title that the client shows, and the lines by their number.
    shown: Option<(String, BTreeMap<i64, (i32, String)>)>,
    bars: HashMap<u128, Bar>,
    last_bar: u64,
    bars_again: bool,
}
const SIDE: &str = "gourd";
/// As many lines as fit.
const LINES: usize = 15;

impl Boards {
    fn team(&self, name: &str) -> Option<&Team> {
        self.teams.values().find(|t| t.members.contains(name))
    }
    /// A name with what its team puts around it.
    pub fn decorated(&self, name: &str) -> String {
        let Some(t) = self.team(name) else { return name.into() };
        let color = t.color.map_or(String::new(), |c| format!("§{:x}", c & 15));
        let end = if t.before.is_empty() && color.is_empty() { "" } else { "§r" };
        format!("{}{color}{name}{end}{}", t.before, t.after)
    }
    /// The lines on the side as they should be, the first one on top.
    fn lines(&self) -> Vec<(i32, String)> {
        let Some(o) = self.side.as_ref().and_then(|s| self.objectives.get(s)) else { return vec![] };
        // Java hides names that start like this
        let mut all: Vec<_> = o.scores.iter().filter(|(k, _)| !k.starts_with('#')).collect();
        all.sort_by(|a, b| b.1.0.cmp(&a.1.0).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
        let mut used = HashSet::new();
        let line = |(name, (value, text)): (&String, &(i32, Option<String>))| {
            let mut t = text.clone().unwrap_or_else(|| self.decorated(name));
            // two equal lines would be one for Bedrock, and an empty one nothing
            if t.is_empty() {
                t.push(' ');
            }
            while !used.insert(t.clone()) {
                t += "§r";
            }
            (*value, t)
        };
        all.into_iter().take(LINES).map(line).collect()
    }
}
/// How numbers look, which Bedrock can't change.
fn format(r: &mut JavaReader, java: &crate::java::Java) -> Result<(), Bad> {
    const BLANK: i32 = 0;
    r.opt(|r| match r.varint()? {
        BLANK => Ok(()),
        _ => java.read_text(r).map(|_| ()),
    })?;
    Ok(())
}

impl Game {
    pub fn board(&mut self, s: &mut Session, name: &str, r: &mut JavaReader) -> Result<(), Bad> {
        let java = s.java.clone();
        match name {
            "set_objective" => {
                let (id, method) = (r.str()?.to_owned(), r.u8()?);
                if method == 1 {
                    self.boards.objectives.remove(&id);
                } else {
                    let title = java.read_text(r)?;
                    r.varint()?;
                    format(r, &java)?;
                    self.boards.objectives.entry(id).or_default().title = title;
                }
            }
            "set_display_objective" => {
                const SIDEBAR: i32 = 1;
                let (slot, id) = (r.varint()?, r.str()?);
                if slot == SIDEBAR {
                    self.boards.side = Some(id.to_owned()).filter(|i| !i.is_empty());
                }
            }
            "set_score" => {
                let (owner, id, value) = (r.str()?.to_owned(), r.str()?, r.varint()?);
                let text = r.opt(|r| java.read_text(r))?;
                format(r, &java)?;
                if let Some(o) = self.boards.objectives.get_mut(id) {
                    o.scores.insert(owner, (value, text));
                }
            }
            "reset_score" => {
                let owner = r.str()?;
                let one = r.opt(|r| Ok(r.str()?.to_owned()))?;
                for (id, o) in &mut self.boards.objectives {
                    if one.as_ref().is_none_or(|n| n == id) {
                        o.scores.remove(owner);
                    }
                }
            }
            "set_player_team" => {
                let (id, method) = (r.str()?.to_owned(), r.u8()?);
                const REMOVE: u8 = 1;
                const JOIN: u8 = 3;
                const LEAVE: u8 = 4;
                if method == REMOVE {
                    let gone = self.boards.teams.remove(&id).unwrap_or_default();
                    self.boards.changed = true;
                    self.rename(s, &gone.members.into_iter().collect::<Vec<_>>());
                    return Ok(());
                }
                let mut team = self.boards.teams.remove(&id).unwrap_or_default();
                let mut names: Vec<String> = vec![];
                if matches!(method, 0 | 2) {
                    let _title = java.read_text(r)?;
                    (team.before, team.after) = (java.read_text(r)?, java.read_text(r)?);
                    (r.varint()?, r.varint()?);
                    team.color = r.opt(|r| r.varint())?;
                    r.u8()?;
                    names.extend(team.members.iter().cloned());
                }
                if matches!(method, 0 | JOIN | LEAVE) {
                    for _ in 0..r.count(1)? {
                        let name = r.str()?.to_owned();
                        if method == LEAVE {
                            team.members.remove(&name);
                        } else {
                            self.boards.teams.values_mut().for_each(|t| _ = t.members.remove(&name));
                            team.members.insert(name.clone());
                        }
                        names.push(name);
                    }
                }
                self.boards.teams.insert(id, team);
                self.rename(s, &names);
            }
            _ => {}
        }
        self.boards.changed = true;
        Ok(())
    }
    /// Sends what changed on the side. Once a tick, because plugins often write everything again.
    pub fn board_tick(&mut self, s: &mut Session) {
        if self.spawned && std::mem::take(&mut self.boards.bars_again) {
            self.boards.bars.values().for_each(|b| self.bar(s, b, 0));
        }
        if !std::mem::take(&mut self.boards.changed) {
            return;
        }
        let title = self.boards.side.as_ref().and_then(|i| self.boards.objectives.get(i)).map(|o| o.title.clone());
        let lines = self.boards.lines();
        // Java shows nothing at all if there are no lines
        let Some(title) = title.filter(|_| !lines.is_empty()) else {
            if self.boards.shown.take().is_some() {
                s.send(ids::RemoveObjective, Writer::new().str(SIDE));
            }
            return;
        };
        if self.boards.shown.as_ref().is_none_or(|b| b.0 != title) {
            if self.boards.shown.is_some() {
                s.send(ids::RemoveObjective, Writer::new().str(SIDE));
            }
            const DOWN: i32 = 1;
            s.send(ids::SetDisplayObjective, Writer::new().str("sidebar").str(SIDE).str(&title).str("dummy").var(DOWN));
            self.boards.shown = Some((title, BTreeMap::new()));
        }
        let Some((_, old)) = &mut self.boards.shown else { return };
        let new: BTreeMap<i64, (i32, String)> = lines.into_iter().zip(1..).map(|(l, i)| (i, l)).collect();
        const REMOVE: u32 = 0;
        const TEXT: u32 = 3;
        let gone: Vec<i64> = old.iter().filter(|(i, l)| new.get(i) != Some(l)).map(|l| *l.0).collect();
        if !gone.is_empty() {
            let mut w = Writer::new();
            // since 26.44 there is one more byte
            let late = s.protocol > versions::V26_40 || s.client.is_at_least(26, 44);
            w.list(gone.iter(), |w, i| {
                w.uvar(REMOVE).str("remove").var64(*i);
                if late {
                    w.bool(true);
                }
                w.bool(true).str(SIDE);
            });
            s.send(ids::SetScore, &w);
        }
        let fresh: Vec<_> = new.iter().filter(|(i, l)| old.get(i) != Some(l)).collect();
        if !fresh.is_empty() {
            let mut w = Writer::new();
            w.list(fresh.iter(), |w, (i, (value, text))| {
                w.uvar(TEXT).str("changefakeplayer").var64(**i).str(SIDE).i32(*value).str(text);
            });
            s.send(ids::SetScore, &w);
        }
        *old = new;
    }

    // ---- bars ----

    pub fn boss_bar(&mut self, s: &mut Session, r: &mut JavaReader) -> Result<(), Bad> {
        let java = s.java.clone();
        let (who, what) = (r.u128()?, r.varint()?);
        // what to say about it: 0 it's new, 2 it's gone, 4 the part, 5 the text, 7 the look
        let event = match what {
            0 => {
                let (title, part, color, style) = (java.read_text(r)?, r.f32()?, r.varint()?, r.varint()?);
                self.boards.last_bar += 1;
                let id = BARS + self.boards.last_bar;
                if let Some(old) = self.boards.bars.insert(who, Bar { id, title, part, color, style }) {
                    self.bar(s, &old, 2);
                }
                0
            }
            1 => {
                if let Some(b) = self.boards.bars.remove(&who) {
                    self.bar(s, &b, 2);
                }
                return Ok(());
            }
            _ => {
                let Some(b) = self.boards.bars.get_mut(&who) else { return Ok(()) };
                match what {
                    2 => (b.part = r.f32()?, 4).1,
                    3 => (b.title = java.read_text(r)?, 5).1,
                    4 => ((b.color, b.style) = (r.varint()?, r.varint()?), 7).1,
                    _ => return Ok(()),
                }
            }
        };
        if let Some(b) = self.boards.bars.get(&who).cloned() {
            self.bar(s, &b, event);
        }
        Ok(())
    }
    fn bar(&self, s: &mut Session, b: &Bar, event: u8) {
        const NEW: u8 = 0;
        const GONE: u8 = 2;
        if event == NEW {
            // Bedrock wants to know whose health it is
            let at = [self.pos[0] as f32, self.pos[1] as f32 - 10.0, self.pos[2] as f32];
            self.ghost(s, b.id, "creeper", at, BTreeMap::new());
        }
        let color = [0, 1, 2, 3, 4, 5, 7].get(b.color as usize).copied().unwrap_or(5);
        let title: String = b.title.replace('%', "%%").chars().take(256).collect();
        let part = if b.part.is_finite() { b.part.clamp(0.0, 1.0) } else { 1.0 };
        let mut w = Writer::new();
        w.var64(b.id as i64);
        if s.protocol < versions::V26_50 {
            w.var64(self.id(self.me) as i64);
        }
        w.u8(event).str(&title).str(&title).f32(part).u8(color).u8(b.style.clamp(0, 4) as u8);
        s.send(ids::BossEvent, &w);
        if event == GONE {
            s.send(ids::RemoveEntity, Writer::new().var64(b.id as i64));
        }
    }
    /// The client forgets the entities of a dimension, and the bars with them.
    pub fn forget_bars(&mut self, s: &mut Session) {
        for b in self.boards.bars.values() {
            self.bar(s, b, 2);
        }
        self.boards.bars_again = !self.boards.bars.is_empty();
    }
    /// An entity that nobody sees, for things that need one.
    pub fn ghost(&self, s: &mut Session, id: u64, kind: &str, at: [f32; 3], mut looks: BTreeMap<u32, Data>) {
        [data::SCALE, data::WIDTH, data::HEIGHT].into_iter().for_each(|k| _ = looks.insert(k, Data::Float(0.0)));
        let mut w = Writer::new();
        w.var64(id as i64).uvar64(id).str(&format!("minecraft:{kind}")).vec3(at).vec3([0.0; 3]).vec2([0.0; 2]).f32(0.0).f32(0.0).uvar(0);
        super::looks::write(&mut w, &looks);
        w.uvar(0).uvar(0).uvar(0);
        if s.protocol >= versions::V26_60 {
            w.bool(false);
        }
        s.send(ids::AddEntity, &w);
    }
}
/// No Java entity has such a number.
const BARS: u64 = 1 << 41;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sides() {
        let mut b = Boards::default();
        let mut o = Objective::default();
        for (name, value, text) in [("zoe", 5, None), ("Adam", 5, None), ("#hidden", 9, None), ("a", 7, Some("")), ("b", 6, Some(""))] {
            o.scores.insert(name.into(), (value, text.map(str::to_owned)));
        }
        b.objectives.insert("x".into(), o);
        b.side = Some("x".into());
        let members = HashSet::from(["zoe".to_owned()]);
        b.teams.insert("t".into(), Team { before: "[".into(), after: "]".into(), color: Some(12), members });
        let l = |v, t: &str| (v, t.to_owned());
        assert_eq!(b.lines(), [l(7, " "), l(6, " §r"), l(5, "Adam"), l(5, "[§czoe§r]")]);
    }
}
