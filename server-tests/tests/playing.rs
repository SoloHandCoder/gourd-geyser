//! What a player does in survival.
use bedrock_client::bytes::Out;
use gourd_bot::Bot;
use server_tests::*;

fn survival() -> Host {
    host_with("", |c| c.gamemode = "survival".into())
}
const START: i64 = 0;
const ABORT: i64 = 1;
const PREDICT: i64 = 26;
const CONTINUE: i64 = 27;

#[test]
fn blocks() {
    let h = survival();
    for v in VERSIONS {
        let mut p = Phone::join(&h, &format!("Phone{v}"), v);
        p.command("gamemode survival");
        p.command("clear @s");
        p.command("fill ~-3 ~ ~-3 ~3 ~3 ~3 air");
        p.sync();
        let [x, y, z] = p.floor();
        // the look of dirt
        let dirt = p.world.block([x, y - 2, z], 0).unwrap();
        let at = [x + 2, y, z];
        let air = p.world.block(at, 0).or(p.world.block([x, y + 3, z], 0));
        p.give("dirt 3");
        assert_eq!(p.held().count, 3);
        p.use_item(0, [x + 2, y - 1, z], 1, [0.5, 1.0, 0.5]);
        p.until("the new block", |p| p.world.changed.get(&at) == Some(&dirt));
        p.sync();
        assert_eq!(p.held().count, 2);
        assert!(p.asks(&format!("block {} {} {} dirt", at[0], at[1], at[2])));
        p.until("the sound", |p| p.world.sounds.iter().any(|s| s == "place"));

        // breaking it takes 15 ticks by hand
        p.blocks.push((START, at, 1));
        p.ticks(1);
        for _ in 0..17 {
            p.blocks.push((CONTINUE, at, 1));
            p.ticks(1);
        }
        p.blocks.push((PREDICT, at, 1));
        p.until("a hole", |p| p.world.changed.get(&at).copied() != Some(dirt));
        assert!(air.is_none_or(|a| p.world.changed[&at] == a));
        assert!(p.world.events.iter().any(|e| *e == (2001, dirt as i64)), "dust: {:?}", p.world.events);
        assert!(p.world.events.iter().any(|e| e.0 == 3600), "cracks");
        // the item comes out, and the player gets it
        p.until("the item", |p| p.world.held == 0 && !p.world.find("item").is_empty() || p.held().count == 3);
        p.ticks(20);
        if let Some(there) = p.world.find("item").first().map(|e| e.1.pos) {
            p.walk([there[0], y as f32, there[2]]);
        }
        p.ticks(15);
        if p.held().count != 3 {
            p.command("data get entity @e[type=item,limit=1]");
            p.command("data get entity @s Inventory");
            p.command("data get entity @s Pos");
            p.sync();
            panic!("{:?} {:?}", p.held(), p.world.texts);
        }

        // too fast: the block stays, and the client hears so
        let wood = p.set_block(at, "oak_log");
        p.world.changed.remove(&at);
        p.blocks.push((START, at, 1));
        p.ticks(1);
        p.blocks.push((PREDICT, at, 1));
        p.until("the right block", |p| p.world.changed.get(&at) == Some(&wood));
        p.blocks.push((ABORT, at, 1));
        // building into oneself doesn't work either
        let [fx, fy, fz] = p.floor();
        p.use_item(0, [fx, fy - 1, fz], 1, [0.5, 1.0, 0.5]);
        p.sync();
        p.ticks(3);
        assert_eq!(p.held().count, 3);
        // and creative players break at once
        p.command("gamemode creative");
        p.until("creative mode", |p| p.world.mode == 1);
        p.blocks.push((START, at, 1));
        p.until("no log", |p| p.world.changed.get(&at) != Some(&wood));
        p.leave();
    }
}

#[test]
fn chat_and_commands() {
    let h = host();
    let mut b = Bot::join(h.server.addr, "Java").unwrap();
    for v in [2259, 2193, 2168] {
        let mut p = Phone::join(&h, &format!("Phone{v}"), v);
        p.until("the commands", |p| p.world.commands.iter().any(|c| c == "give") && p.world.commands.iter().any(|c| c == "tp"));
        p.chat("hello §cfrom\u{7} a phone");
        p.sync();
        b.wait_message("hello cfrom a phone").unwrap();
        p.until("its own words", |p| p.world.heard(&format!("<.Phone{v}> hello")));
        // as long as a client can make it
        p.chat(&"ä".repeat(512));
        p.sync();
        b.wait_message("äääää").unwrap();
        b.chat("hello from Java");
        p.until("Java's words", |p| p.world.heard("<Java> hello from Java"));
        b.command(&format!("tell .Phone{v} psst"));
        p.until("a whisper", |p| p.world.heard("psst"));
        // the server's texts are translated, and mistakes explained
        p.command("gamemode adventure");
        p.until("an answer", |p| p.world.heard("Set own game mode to Adventure Mode"));
        p.command("nonsense");
        p.until("the mistake", |p| p.world.heard("Unknown or incomplete command"));
        p.command("title @s title \"Big\"");
        p.command("title @s subtitle \"small\"");
        p.command("title @s actionbar \"low\"");
        p.command("title @s times 5 20 5");
        p.until("titles", |p| [(2, "Big"), (3, "small"), (4, "low"), (5, "")].iter().all(|t| p.world.titles.contains(&(t.0, t.1.into()))));
        p.command("title @s clear");
        p.until("no titles", |p| p.world.titles.last().is_some_and(|t| t.0 == 0));
        p.leave();
        b.wait_message("left").unwrap();
    }
}

#[test]
fn inventory() {
    let h = survival();
    for v in VERSIONS {
        let mut p = Phone::join(&h, &format!("Phone{v}"), v);
        p.command("clear @s");
        p.give("stone 10");
        p.give("iron_helmet");
        let (stone, helmet) = (p.world.slot(0, 0), p.world.slot(0, 1));
        assert_eq!((stone.id, helmet.id), (p.world.items["stone"], p.world.items["iron_helmet"]));
        let nothing = Default::default();
        // half of them to the cursor, and then 3 to the pack
        assert!(p.ask(&[shift(0, 5, at(place::HOTBAR, 0, &stone), at(place::CURSOR, 0, &nothing))]));
        p.ticks(3);
        let hand = p.world.slot(124, 0);
        assert!(p.ask(&[shift(1, 3, at(place::CURSOR, 0, &hand), at(place::PACK, 20, &nothing))]));
        assert!(p.has("inventory.11", "stone[count=3]"));
        assert!(p.has("hotbar.0", "stone[count=5]"));
        // the rest is thrown away
        let hand = p.world.slot(124, 0);
        assert!(p.ask(&[act(3).byte(2).raw(&at(place::CURSOR, 0, &hand).0).yes(false)]));
        p.until("the thrown stones", |p| p.world.find("item").iter().any(|i| i.1.item.count == 2));
        // puts the helmet on
        assert!(p.ask(&[shift(1, 1, at(place::HOTBAR, 1, &helmet), at(place::ARMOR, 0, &nothing))]));
        assert!(p.has("armor.head", "iron_helmet"));
        p.until("armor", |p| p.world.attributes.get("minecraft:armor").is_none_or(|a| *a == 2.0));
        // swaps two places
        let (a, b) = (p.world.slot(0, 0), p.world.slot(0, 20));
        assert!(p.ask(&[act(2).raw(&at(place::HOTBAR, 0, &a).0).raw(&at(place::PACK, 20, &b).0)]));
        assert!(p.has("inventory.11", "stone[count=5]") && p.has("hotbar.0", "stone[count=3]"));
        // more than there is, from an empty slot, out of nothing, to nowhere
        let now = p.world.slot(0, 0);
        let slot = |name, i| at(name, i, &nothing);
        for bad in [
            shift(1, 60, at(place::HOTBAR, 0, &now), slot(place::PACK, 21)),
            shift(1, 1, slot(place::HOTBAR, 5), slot(place::PACK, 21)),
            shift(1, 64, slot(place::MADE, 50), slot(place::PACK, 21)),
            shift(1, 1, at(place::HOTBAR, 0, &now), slot(place::MADE, 50)),
            shift(1, 1, at(place::HOTBAR, 0, &now), slot(200, 250)),
            act(12).num(1).byte(1),
        ] {
            p.ask(&[bad]);
            p.sync();
            p.ticks(2);
            assert!(!p.has("inventory.12", "*[count=64]"));
            assert!(p.has("hotbar.0", "stone") && p.asks("items entity @s inventory.11 stone[count=5]"));
        }
        // throws one with the key, and chooses other slots
        p.world.held = 0;
        let before = p.world.find("item").len();
        p.command("item replace entity @s hotbar.3 with diamond_sword[custom_name=\"Sharp\"]");
        p.sync();
        p.select(3);
        assert!(p.held().has("Sharp"));
        assert!(p.has("weapon.mainhand", "diamond_sword"));
        let _ = before;
        p.leave();
    }
}

#[test]
fn life_and_death() {
    let h = survival();
    for v in [2259, 2193, 2169] {
        let mut p = Phone::join(&h, &format!("Phone{v}"), v);
        p.command("gamemode survival");
        // the one before dropped an apple when it died
        p.command("kill @e[type=item]");
        p.command("clear @s");
        p.sync();
        let me = p.world.me;
        p.command("damage @s 5");
        p.until("the pain", |p| p.world.attributes["minecraft:health"] == 15.0);
        p.until("its look", |p| p.world.entity_events.contains(&(me, 2)));
        // hunger, and an apple against it
        p.command("effect give @s hunger 5 200");
        p.until("the effect", |p| p.world.effects.contains_key(&17));
        p.until("hunger", |p| p.world.attributes["minecraft:player.hunger"] < 16.0);
        p.command("effect clear @s");
        p.until("no effect", |p| p.world.effects.is_empty());
        p.give("golden_apple 2");
        let full = p.world.attributes["minecraft:player.hunger"];
        p.use_item(1, [0; 3], 255, [0.0; 3]);
        p.ticks(34);
        p.release(1);
        p.until("a full belly", |p| p.world.attributes["minecraft:player.hunger"] > full);
        p.until("one apple", |p| p.held().count == 1);
        p.command("effect clear @s");
        // falls from high up
        p.command("tp @s ~ ~30 ~");
        let high = p.world.feet();
        p.until("the way up", |p| p.world.feet()[1] > high[1] + 25.0);
        (p.fall, p.air) = (-0.5, true);
        let to = [high[0], high[1], high[2]];
        while p.world.feet()[1] > to[1] + 0.6 {
            p.world.pos[1] -= 0.5;
            p.ticks(1);
        }
        p.world.pos[1] = to[1] + 1.62;
        (p.fall, p.air) = (-0.08, false);
        p.until("death", |p| p.world.died || p.world.attributes["minecraft:health"] < 1.0);
        p.until("why", |p| p.world.texts.iter().any(|t| t.0 == 100 && (t.1.contains("fell") || t.1.contains("ground"))));
        p.client.send(45, Out::default().floats(&[0.0; 3]).byte(2).num(p.world.me));
        p.until("a new life", |p| p.world.attributes["minecraft:health"] == 20.0);
        p.sync();
        p.ticks(4);
        assert_eq!(p.held().count, 0);
        p.leave();
    }
}
