//! Everything that is written: chat, commands, titles, signs and books.
use super::Game;
use crate::ids;
use crate::io::{Bad, Reader, Writer};
use crate::java::{Java, JavaReader, JavaWriter};
use crate::nbt::Tag;
use crate::session::Session;

#[derive(Default)]
pub struct Writing {
    /// The sign that the client may write on, and if it's the front.
    pub sign: Option<([i32; 3], bool)>,
    /// The book that is being written, by its slot.
    book: Option<(u8, Vec<String>)>,
}
/// Bedrock's kinds of texts, with the group they are in.
const RAW: (u8, u8) = (0, 0);
const CLEAR: i32 = 0;
const RESET: i32 = 1;
const TITLE: i32 = 2;
const SUBTITLE: i32 = 3;
const ACTION_BAR: i32 = 4;
const TIMES: i32 = 5;

fn title(s: &mut Session, kind: i32, text: &str, [fade_in, stay, fade_out]: [i32; 3]) {
    // an empty title isn't shown, and then the line below it isn't either
    let text = if text.is_empty() && matches!(kind, TITLE | SUBTITLE | ACTION_BAR) { " " } else { text };
    s.send(ids::SetTitle, Writer::new().var(kind).str(text).var(fade_in).var(stay).var(fade_out).str("").str("").str(""));
}
/// Java's names of commands and the words that can come next. `None` if it can't be read.
fn command_names(java: &Java, r: &mut JavaReader) -> Result<Vec<(String, Vec<String>)>, Bad> {
    struct Node {
        children: Vec<i32>,
        next: Option<i32>,
        word: Option<String>,
    }
    let mut nodes = vec![];
    for _ in 0..r.count(2)? {
        let flags = r.u8()?;
        let children = (0..r.count(1)?).map(|_| r.varint()).collect::<Result<_, _>>()?;
        let next = if flags & 8 != 0 { Some(r.varint()?) } else { None };
        let mut word = None;
        match flags & 3 {
            1 => word = Some(r.str()?.to_owned()),
            2 => {
                r.str()?;
                let kind = r.varint()?;
                let bounds = |r: &mut JavaReader, size: usize| -> Result<(), Bad> {
                    let n = r.u8()?;
                    r.take((n & 1) as usize * size + (n >> 1 & 1) as usize * size).map(|_| ())
                };
                match Java::name(&java.arguments, kind) {
                    "integer" | "float" | "time" => bounds(r, 4)?,
                    "double" | "long" => bounds(r, 8)?,
                    "entity" | "score_holder" | "vec3" | "vec2" => _ = r.u8()?,
                    "resource" | "resource_or_tag" | "resource_selector" => _ = r.str()?,
                    "slot_source" | "loot_table" | "loot_modifier" | "loot_predicate" | "context_int_provider" | "context_float_provider" => {
                        r.varint()?;
                    }
                    "" => return Err("an unknown kind of argument"),
                    _ => {}
                }
            }
            _ => {}
        }
        if flags & 16 != 0 {
            r.varint()?;
        }
        nodes.push(Node { children, next, word });
    }
    let root = r.varint()?;
    if r.left() > 0 {
        return Err("an unknown kind of argument");
    }
    let node = |i: i32| nodes.get(i as usize);
    let words = |n: &Node| -> Vec<String> { n.children.iter().filter_map(|c| node(*c)?.word.clone()).collect() };
    let list = node(root).map_or(&[][..], |n| &n.children);
    Ok(list.iter().filter_map(|c| node(*c)).filter_map(|n| Some((n.word.clone()?, words(n.next.and_then(node).unwrap_or(n))))).collect())
}
/// Tells the client which commands there are. Everything after the first two words is just text to it.
fn write_commands(list: &[(String, Vec<String>)]) -> Writer {
    const VALID: u32 = 0x100000;
    const ENUM: u32 = 0x200000;
    const ANY_TEXT: u32 = 70;
    let mut values: Vec<&String> = vec![];
    let mut enums: Vec<(String, Vec<u32>)> = vec![];
    let mut numbers = std::collections::HashMap::new();
    for (name, words) in list.iter().filter(|c| !c.1.is_empty()) {
        let mut l = vec![];
        for w in words {
            l.push(*numbers.entry(w).or_insert_with(|| (values.push(w), values.len() as u32 - 1).1));
        }
        enums.push((format!("{name}_words"), l));
    }
    let mut w = Writer::new();
    w.list(values.iter(), |w, v| _ = w.str(v)).uvar(0).uvar(0);
    w.list(enums.iter(), |w, (n, l)| _ = w.str(n).list(l.iter(), |w, i| _ = w.u32(*i)));
    w.uvar(0);
    let mut next = 0..;
    w.list(list.iter(), |w, (name, words)| {
        w.str(&name.to_lowercase()).str("").u16(0).str("any").i32(-1).uvar(0);
        let text = |w: &mut Writer| _ = w.str("more").u32(VALID | ANY_TEXT).bool(true).u8(0);
        w.uvar(1 + !words.is_empty() as u32);
        if !words.is_empty() {
            w.bool(false).uvar(2).str("what").u32(VALID | ENUM | next.next().unwrap_or(0)).bool(false).u8(0);
            text(w);
        }
        w.bool(false).uvar(1);
        text(w);
    });
    w.uvar(0).uvar(0);
    w
}

impl Game {
    /// A line in the chat.
    pub fn say(&mut self, s: &mut Session, text: &str) {
        let mut w = Writer::new();
        // clients don't like empty messages
        w.bool(false).u8(RAW.0).u8(RAW.1).str(if text.is_empty() { " " } else { text }).str("").str("").bool(false);
        s.send(ids::Text, &w);
    }
    pub fn text(&mut self, s: &mut Session, name: &str, r: &mut JavaReader) -> Result<(), Bad> {
        let java = s.java.clone();
        const STAY: [i32; 3] = [-1; 3];
        match name {
            "system_chat" => {
                let (text, above_hotbar) = (java.read_text(r)?, r.bool()?);
                if above_hotbar { title(s, ACTION_BAR, &text, STAY) } else { self.say(s, &text) }
            }
            // chat of players comes as a text from the server, too: Gourd doesn't sign it
            "player_chat" | "disguised_chat" => {}
            "set_title_text" => title(s, TITLE, &java.read_text(r)?, STAY),
            "set_subtitle_text" => title(s, SUBTITLE, &java.read_text(r)?, STAY),
            "set_action_bar_text" => title(s, ACTION_BAR, &java.read_text(r)?, STAY),
            "set_titles_animation" => title(s, TIMES, "", [r.i32()?, r.i32()?, r.i32()?]),
            "clear_titles" => {
                let all = r.bool()?;
                title(s, CLEAR, "", STAY);
                if all {
                    title(s, RESET, "", STAY);
                }
            }
            "set_objective" | "set_display_objective" | "set_score" | "reset_score" | "set_player_team" => self.board(s, name, r)?,
            "boss_event" => self.boss_bar(s, r)?,
            "commands" => match command_names(&java, r) {
                Ok(list) => {
                    s.debug(|| format!("{} commands", list.len()));
                    s.send(ids::AvailableCommands, &write_commands(&list));
                }
                Err(e) => s.debug(|| format!("can't read the commands: {e}")),
            },
            "player_combat_kill" => {
                r.varint()?;
                let text = java.read_text(r)?.replace('%', "%%");
                s.send(ids::DeathInfo, Writer::new().str(&text).uvar(0));
            }
            // Bedrock has no text above and below the list of players, and no advancements
            _ => {}
        }
        Ok(())
    }
    /// The player wrote something.
    pub fn said(&mut self, s: &mut Session, r: &mut Reader) -> Result<(), Bad> {
        const CHAT: u8 = 1;
        r.bool()?;
        let (group, kind) = (r.u8()?, r.u8()?);
        if (group, kind) != (1, CHAT) {
            return Ok(());
        }
        r.str()?;
        let text = r.str()?;
        self.speak(s, &text);
        Ok(())
    }
    fn speak(&mut self, s: &mut Session, text: &str) {
        // what Java's server doesn't take makes it end the connection
        let clean: String = text.chars().filter(|c| !c.is_control() && *c != '§').collect();
        let clean = clean.trim();
        if let Some(c) = clean.strip_prefix('/') {
            return s.to_java("chat_command", JavaWriter::new().str(c));
        }
        let mut units = 0;
        let cut: String = clean.chars().take_while(|c| (units += c.len_utf16(), units <= 256).1).collect();
        if !cut.is_empty() {
            // unsigned
            let mut w = JavaWriter::new().str(&cut).i64(0).i64(0).bool(false).varint(0);
            w.0.extend([0; 4]);
            s.to_java("chat", w);
        }
    }
    pub fn command(&mut self, s: &mut Session, r: &mut Reader) -> Result<(), Bad> {
        let text = r.str()?;
        self.speak(s, &format!("/{}", text.trim_start_matches('/')));
        Ok(())
    }
    /// Forms aren't used yet.
    pub fn form_answer(&mut self, s: &mut Session, r: &mut Reader) -> Result<(), Bad> {
        let n = r.uvar()?;
        s.debug(|| format!("answers form {n}, which it wasn't asked"));
        Ok(())
    }
    /// An operator chose another mode in the settings of the client.
    pub fn wants_ability(&mut self, s: &mut Session, id: u16, r: &mut Reader) -> Result<(), Bad> {
        if id == ids::SetPlayerGameType {
            let mode = match r.var()? {
                0 => "survival",
                1 => "creative",
                2 => "adventure",
                6 => "spectator",
                _ => return Ok(()),
            };
            s.to_java("chat_command", JavaWriter::new().str(&format!("gamemode {mode}")));
        }
        Ok(())
    }

    // ---- signs and books ----

    pub fn sign_text(&mut self, s: &mut Session, r: &mut Reader) -> Result<(), Bad> {
        let (at, t) = (r.block()?, Tag::read_network(r)?);
        let Some((_, front)) = self.writing.sign.take_if(|w| w.0 == at) else {
            s.debug(|| format!("writes on a sign at {at:?} without being asked"));
            self.send_tile(s, at);
            return Ok(());
        };
        let text = t.get(if front { "FrontText" } else { "BackText" }).and_then(|t| t.str("Text")).unwrap_or("");
        let width = if self.is_hanging_sign(s, at) { 60 } else { 90 };
        let lines = super::tiles::wrap(text, width);
        let w = lines.iter().fold(JavaWriter::new().pos(at), |w, l| w.str(l));
        s.to_java("sign_update", w.varint(front as i32));
        Ok(())
    }
    fn is_hanging_sign(&self, s: &Session, at: [i32; 3]) -> bool {
        s.java.state(self.block(at)).is_some_and(|b| b.name.ends_with("hanging_sign"))
    }
    pub fn book_edit(&mut self, s: &mut Session, r: &mut Reader) -> Result<(), Bad> {
        const PAGES: usize = 100;
        let (_, what) = (r.var()?, r.uvar()?);
        let slot = self.inventory.held as u8;
        if self.writing.book.as_ref().is_none_or(|b| b.0 != slot) {
            let held = self.held();
            let pages = held.part(&s.java, "writable_book_content").map_or(&[][..], Tag::list);
            self.writing.book = Some((slot, pages.iter().map(|p| p.str("raw").unwrap_or("").to_owned()).collect()));
        }
        let Some((_, pages)) = &mut self.writing.book else { return Ok(()) };
        let clean = |t: String| t.chars().filter(|c| *c != '§').take(1024).collect::<String>();
        let mut name = None;
        match what {
            0 | 1 => {
                let (n, text) = (r.var()?, clean(r.str()?));
                let Some(n) = usize::try_from(n).ok().filter(|n| *n < PAGES) else { return Ok(()) };
                if pages.len() <= n {
                    pages.resize(n + 1, String::new());
                }
                if what == 0 { pages[n] = text } else { pages.insert(n, text) }
            }
            2 => {
                let n = r.var()? as usize;
                if n < pages.len() {
                    pages.remove(n);
                }
            }
            3 => {
                let (a, b) = (r.var()? as usize, r.var()? as usize);
                if a < pages.len() && b < pages.len() {
                    pages.swap(a, b);
                }
            }
            4 => name = Some(r.str()?.chars().filter(|c| *c != '§').take(15).collect::<String>()),
            _ => return Err("an unknown change of a book"),
        }
        pages.truncate(PAGES);
        let mut w = JavaWriter::new().varint(slot as i32).varint(pages.len() as i32);
        for p in pages.iter() {
            w = w.str(p);
        }
        w = w.bool(name.is_some());
        if let Some(n) = name {
            w = w.str(&n);
            self.writing.book = None;
        }
        s.to_java("edit_book", w);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands() {
        let mut java = Java::default();
        java.arguments = ["integer", "word"].map(str::to_owned).to_vec();
        // root -> give -> (all, <count: integer from 1>), g -> give
        let mut w = JavaWriter::new().varint(5);
        w.0.extend([0, 2, 1, 4]);
        let mut w = JavaWriter(w.0);
        w.0.extend([1, 2, 2, 3]);
        w = w.str("give");
        w.0.extend([5, 0]);
        w = w.str("all");
        w.0.extend([2, 0]);
        w = w.str("count").varint(0);
        w.0.extend([1, 0, 0, 0, 1]);
        w.0.extend([9, 0, 1]);
        w = w.str("g").varint(0);
        let list = command_names(&java, &mut JavaReader(&w.0)).unwrap();
        let all = vec!["all".to_owned()];
        assert_eq!(list, [("give".to_owned(), all.clone()), ("g".to_owned(), all)]);
        let bytes = write_commands(&list).0;
        // the word is there once, though both commands use it
        assert_eq!(bytes[..7], [1, 3, b'a', b'l', b'l', 0, 0]);
        assert!(command_names(&java, &mut JavaReader(&w.0[..w.0.len() - 1])).is_err());
    }
}
