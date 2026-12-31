//! Java's texts are trees with colors, styles and keys to translate. Bedrock's are plain, with `§` codes.
use crate::io::Bad;
use crate::java::{Java, JavaReader};
use crate::nbt::Tag;
use std::fmt::Write;

const COLORS: [(&str, u32); 16] = [
    ("black", 0x000000),
    ("dark_blue", 0x0000AA),
    ("dark_green", 0x00AA00),
    ("dark_aqua", 0x00AAAA),
    ("dark_red", 0xAA0000),
    ("dark_purple", 0xAA00AA),
    ("gold", 0xFFAA00),
    ("gray", 0xAAAAAA),
    ("dark_gray", 0x555555),
    ("blue", 0x5555FF),
    ("green", 0x55FF55),
    ("aqua", 0x55FFFF),
    ("red", 0xFF5555),
    ("light_purple", 0xFF55FF),
    ("yellow", 0xFFFF55),
    ("white", 0xFFFFFF),
];
#[derive(Clone, Copy, Default, PartialEq)]
struct Style {
    color: Option<u8>,
    bold: bool,
    italic: bool,
    hidden: bool,
}
impl Style {
    fn inside(mut self, t: &Tag) -> Self {
        if let Some(c) = t.str("color") {
            self.color = match c.strip_prefix('#').and_then(|h| u32::from_str_radix(h, 16).ok()) {
                Some(rgb) => {
                    let far = |c: u32| [16, 8, 0].map(|s| ((c >> s & 255) as i32 - (rgb >> s & 255) as i32).pow(2)).iter().sum::<i32>();
                    (0..16).min_by_key(|i| far(COLORS[*i as usize].1))
                }
                None => COLORS.iter().position(|n| n.0 == c).map(|i| i as u8),
            };
        }
        for (key, flag) in [("bold", &mut self.bold), ("italic", &mut self.italic), ("obfuscated", &mut self.hidden)] {
            if let Some(v) = t.num(key) {
                *flag = v != 0.0;
            }
        }
        self
    }
    fn codes(self) -> String {
        let mut s = String::from("§r");
        if let Some(c) = self.color {
            let _ = write!(s, "§{c:x}");
        }
        for (on, code) in [(self.bold, "§l"), (self.italic, "§o"), (self.hidden, "§k")] {
            if on {
                s += code;
            }
        }
        s
    }
}
/// Longer texts are cut off: nobody could read them, and a few bytes can stand for endless text.
const LONGEST: usize = 30_000;
struct Out<'a> {
    java: &'a Java,
    text: String,
    now: Style,
}
impl Out<'_> {
    fn put(&mut self, s: &str, style: Style) {
        if s.is_empty() || self.text.len() > LONGEST {
            return;
        }
        if style != self.now {
            self.text += &style.codes();
            self.now = style;
        }
        self.text += s;
    }
    fn tag(&mut self, t: &Tag, style: Style, depth: u32) {
        if depth > 40 || self.text.len() > LONGEST {
            return;
        }
        match t {
            Tag::Text(s) => self.put(s, style),
            Tag::List(l) => {
                let style = l.first().map_or(style, |f| style.inside(f));
                l.iter().for_each(|t| self.tag(t, style, depth + 1));
            }
            Tag::Map(_) => {
                let style = style.inside(t);
                if let Some(s) = t.str("text").or_else(|| t.str("")) {
                    self.put(s, style);
                } else if let Some(key) = t.str("translate") {
                    let with = t.get("with").map_or(&[][..], Tag::list);
                    self.translate(key, t.str("fallback"), with, style, depth);
                } else if let Some(key) = t.str("keybind") {
                    self.put(key.rsplit('.').next().unwrap_or(key), style);
                } else if let Some(s) = t.get("score").and_then(|s| s.str("value")).or_else(|| t.str("selector")) {
                    self.put(s, style);
                }
                t.get("extra").map_or(&[][..], Tag::list).iter().for_each(|t| self.tag(t, style, depth + 1));
            }
            Tag::Byte(b) => self.put(if *b != 0 { "true" } else { "false" }, style),
            t => {
                if let Some(n) = t.number() {
                    self.put(&n.to_string(), style);
                }
            }
        }
    }
    /// `%s` is the next value, `%2$s` the second, `%%` a percent sign.
    fn translate(&mut self, key: &str, fallback: Option<&str>, with: &[Tag], style: Style, depth: u32) {
        let java = self.java;
        let mut rest = java.texts.get(key).map(String::as_str).or(fallback).unwrap_or(key);
        let mut next = 0;
        while let Some((before, after)) = rest.split_once('%') {
            self.put(before, style);
            let digits = after.len() - after.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            let (which, tail) = match after[digits..].strip_prefix("$s") {
                Some(tail) if digits > 0 => (after[..digits].parse::<usize>().ok().and_then(|n| n.checked_sub(1)), tail),
                _ if after.starts_with(['s', 'd']) => (
                    Some({
                        next += 1;
                        next - 1
                    }),
                    &after[1..],
                ),
                _ => {
                    self.put("%", style);
                    (None, after.strip_prefix('%').unwrap_or(after))
                }
            };
            if let Some(t) = which.and_then(|i| with.get(i)) {
                self.tag(t, style, depth + 1);
            }
            rest = tail;
        }
        self.put(rest, style);
    }
}
impl Java {
    pub fn show(&self, t: &Tag) -> String {
        let mut o = Out { java: self, text: String::new(), now: Style::default() };
        o.tag(t, Style::default(), 0);
        o.text
    }
    pub fn read_text(&self, r: &mut JavaReader) -> Result<String, Bad> {
        Ok(Tag::read_java(r)?.map_or(String::new(), |t| self.show(&t)))
    }
}
/// Without colors and styles.
pub fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '§' { chars.next().map_or((), |_| ()) } else { out.push(c) }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_and_translations() {
        let texts = [("joined", "%s joined"), ("odd", "100%% %2$s %1$s%")].map(|(a, b)| (a.to_owned(), b.to_owned()));
        let java = Java::new(&|_| vec![], vec![], texts.into());
        let t = Tag::map().with("translate", "joined").with("color", "yellow").with("with", vec!["Bob".into()]);
        assert_eq!(java.show(&t), "§r§eBob joined");
        assert_eq!(java.show(&Tag::map().with("translate", "odd").with("with", vec!["a".into(), "b".into()])), "100% b a%");
        let parts = vec!["x".into(), Tag::map().with("text", "y").with("bold", true).with("color", "#fe5554"), Tag::map().with("text", "z")];
        assert_eq!(java.show(&Tag::map().with("text", "").with("extra", parts)), "x§r§c§ly§rz");
        assert_eq!(plain("§r§c§ly§rz§"), "yz");
        // a text that contains itself again and again
        let mut t = Tag::from("aaaaaaaaaa");
        for _ in 0..39 {
            t = Tag::List(vec![t.clone(), t.clone()]);
            if let Tag::List(l) = &t
                && l.len() > 40
            {
                break;
            }
            if java.show(&t).len() > 5000 {
                break;
            }
        }
        assert!(java.show(&Tag::List(vec![t.clone(); 40])).len() < LONGEST + 100);
    }
}
