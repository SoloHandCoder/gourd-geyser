//! Mobs, windows, and all that can be heard or read.
use bedrock_client::bytes::Out;
use bedrock_client::world::{Fact, Item};
use server_tests::*;

fn phone(h: &Host, v: u32) -> Phone {
    let mut p = Phone::join(h, &format!("Phone{v}"), v);
    p.command("clear @s");
    p.command("gamerule spawn_mobs false");
    p.command("fill ~-4 ~ ~-4 ~4 ~6 ~4 air");
    p.sync();
    // changed blocks come after the answer
    p.ticks(3);
    p
}
/// All kinds of entities at once, in every version: whatever the server sends has to fit to the last byte.
#[test]
fn all_entities() {
    let h = host();
    let kinds: Vec<&str> = gourd_data::registry("entity_type").iter().map(|k| k.as_ref()).collect();
    for v in VERSIONS {
        let mut p = phone(&h, v);
        let mut here = 0;
        for k in &kinds {
            if ["player", "fishing_bobber", "lightning_bolt", "ender_dragon", "wither"].contains(k) {
                continue;
            }
            let before: Vec<u64> = p.world.entities.keys().copied().collect();
            p.command(&format!("summon {k} ~2 ~1 ~2 {{NoAI:1b,NoGravity:1b,Tags:[\"x\"],CustomName:\"Bob\"}}"));
            p.sync();
            let new = |p: &Phone| p.world.entities.keys().any(|e| !before.contains(e));
            for _ in 0..10 {
                if !new(&p) {
                    p.ticks(1);
                }
            }
            here += new(&p) as u32;
            p.command("effect give @e[tag=x] glowing 5");
            p.command("damage @e[tag=x,limit=1] 1");
            p.command("tp @e[tag=x] ~-2 ~2 ~ 50 20");
            p.ticks(2);
            p.command("kill @e[type=!player]");
            p.sync();
        }
        // also what they dropped, and small slimes
        let left = |p: &Phone| p.world.entities.values().filter(|e| e.kind != "me" && e.kind != "player").cloned().collect::<Vec<_>>();
        for _ in 0..20 {
            p.command("kill @e[type=!player]");
            p.ticks(10);
        }
        assert!(left(&p).is_empty(), "{:?}", left(&p));
        // things that hang on walls or are only for Java don't show up without more
        assert!(here > kinds.len() as u32 * 3 / 4, "{here} of {}", kinds.len());
        p.leave();
    }
}

#[test]
fn mobs() {
    let h = host_with("", |c| c.gamemode = "survival".into());
    for v in [2259, 2168] {
        let mut p = phone(&h, v);
        p.command("summon sheep ~2 ~ ~ {NoAI:1b,Color:14b,CustomName:\"Dolly\"}");
        p.until("a sheep", |p| !p.world.find("sheep").is_empty());
        let (id, sheep) = p.world.find("sheep")[0];
        let mut facts = sheep.facts.clone();
        assert_eq!(facts.remove(&3), Some(Fact::Number(14)), "the color of its wool");
        assert_eq!(facts.remove(&4), Some(Fact::Text("Dolly".into())));
        // dyes, shears and hits
        p.give("shears");
        p.use_on(id, 0);
        p.until("wool", |p| !p.world.find("item").is_empty());
        p.until("a bare sheep", |p| matches!(p.world.entities[&id].facts.get(&0), Some(Fact::Number(f)) if f >> 31 & 1 == 1));
        p.use_on(id, 1);
        p.until("the hit", |p| p.world.entity_events.contains(&(id, 2)));
        p.command("kill @e[type=sheep]");
        p.until("its death", |p| p.world.entity_events.contains(&(id, 3)));
        p.until("nothing", |p| !p.world.entities.contains_key(&id));
        // rides a pig, and gets off
        p.command("summon pig ~1 ~ ~ {NoAI:1b,equipment:{saddle:{id:\"saddle\",count:1}}}");
        p.until("a pig", |p| !p.world.find("pig").is_empty());
        let pig = p.world.find("pig")[0].0;
        p.command("item replace entity @s weapon.mainhand with air");
        p.sync();
        p.ticks(2);
        p.use_on(pig, 0);
        let me = p.world.me as i64;
        p.until("the ride", |p| p.world.links.iter().any(|l| l.0 == pig as i64 && l.1 == me && l.2 != 0));
        p.keys.push(key::START_SNEAKING);
        p.until("the end of it", |p| p.world.links.last().is_some_and(|l| l.1 == me && l.2 == 0));
        p.keys.push(key::STOP_SNEAKING);
        p.command("kill @e[type=pig]");
        // armor and what is in the hand
        p.command("summon zombie ~2 ~ ~ {NoAI:1b,equipment:{mainhand:{id:\"iron_sword\",count:1},head:{id:\"iron_helmet\",count:1}}}");
        p.until("a zombie", |p| p.world.find("zombie").first().is_some_and(|z| z.1.armor.len() == 5 && z.1.item.id != 0));
        let z = p.world.find("zombie")[0].1.clone();
        assert_eq!((z.item.id, z.armor[0].id), (p.world.items["iron_sword"], p.world.items["iron_helmet"]));
        p.command("kill @e[type=zombie]");
        p.sync();
        p.leave();
    }
}

#[test]
fn chests_and_furnaces() {
    let h = host_with("", |c| c.gamemode = "survival".into());
    let nothing = Item::default();
    for v in VERSIONS {
        let mut p = phone(&h, v);
        let [x, y, z] = p.floor();
        let at_block = [x + 2, y, z];
        p.set_block(at_block, "chest");
        p.command(&format!("item replace block {} {} {} container.4 with diamond 7", x + 2, y, z));
        let w = p.open(at_block);
        assert_eq!(p.world.window, Some((w, 0, at_block)), "clicked {at_block:?}, stands at {:?}", p.world.pos);
        let gem = p.world.slot(w as u64, 4);
        assert_eq!((gem.id, gem.count), (p.world.items["diamond"], 7));
        assert!(p.ask(&[shift(0, 3, at(place::WINDOW, 4, &gem), at(place::HOTBAR, 2, &nothing))]));
        p.close_it();
        assert!(p.has("hotbar.2", "diamond[count=3]"));
        assert!(p.asks(&format!("items block {} {} {} container.4 diamond[count=4]", x + 2, y, z)));
        // a big one
        p.set_block(at_block, "chest[facing=north,type=left]");
        p.set_block([x + 3, y, z], "chest[facing=north,type=right]");
        p.command(&format!("data merge block {} {} {} {{Items:[{{id:\"emerald\",count:1,Slot:26b}}]}}", x + 2, y, z));
        p.command(&format!("item replace block {} {} {} container.26 with diamond", x + 3, y, z));
        p.sync();
        let w = p.open(at_block) as u64;
        let both = [p.world.slot(w, 26).id, p.world.slot(w, 53).id];
        assert!(both.contains(&p.world.items["emerald"]) && both.contains(&p.world.items["diamond"]), "{:?}", p.world.slots.iter().filter(|s| s.1.id != 0).collect::<Vec<_>>());
        p.close_it();
        p.set_block([x + 3, y, z], "air");

        p.set_block(at_block, "furnace");
        p.give("raw_iron 2");
        p.give("coal 2");
        let (iron, coal) = (p.world.slot(0, 0), p.world.slot(0, 1));
        let w = p.open(at_block);
        assert_eq!(p.world.window.unwrap().1, 2);
        assert!(p.ask(&[shift(1, 1, at(place::HOTBAR, 0, &iron), at(25, 0, &nothing))]));
        assert!(p.ask(&[shift(1, 1, at(place::HOTBAR, 1, &coal), at(24, 1, &nothing))]));
        p.until("fire", |p| p.world.properties.get(&(w, 1)).is_some_and(|n| *n > 0));
        p.until("an ingot", |p| p.world.slot(w as u64, 2).id == p.world.items["iron_ingot"]);
        let ingot = p.world.slot(w as u64, 2);
        assert!(p.ask(&[shift(0, 1, at(26, 2, &ingot), at(place::HOTBAR, 5, &nothing))]));
        p.close_it();
        assert!(p.has("hotbar.5", "iron_ingot"));
        p.leave();
    }
}

/// Opens the window of every block that has one, in all versions.
#[test]
fn all_windows() {
    let h = host_with("", |c| c.gamemode = "survival".into());
    for v in VERSIONS {
        let mut p = phone(&h, v);
        let [x, y, z] = p.floor();
        let there = [x + 2, y, z];
        for (block, kind) in [
            ("barrel", 0), ("dispenser", 6), ("dropper", 7), ("shulker_box", 0), ("hopper", 8), ("crafting_table", 1), ("blast_furnace", 27),
            ("smoker", 28), ("brewing_stand", 4), ("enchanting_table", 3), ("anvil", 5), ("beacon", 13), ("grindstone", 26), ("loom", 24),
            ("smithing_table", 33), ("cartography_table", 30), ("stonecutter", 29), ("crafter", 36), ("ender_chest", 0),
        ] {
            p.set_block(there, block);
            p.open(there);
            let is = p.world.window.unwrap().1;
            assert!(is == kind || (block, is) == ("dropper", 6), "{block} opens as {is}");
            p.close_it();
            p.set_block(there, "air");
        }
        p.leave();
    }
}

#[test]
fn crafting() {
    let h = host_with("", |c| c.gamemode = "survival".into());
    let nothing = Item::default();
    for v in VERSIONS {
        let mut p = phone(&h, v);
        p.command("recipe give @s *");
        p.sync();
        p.give("oak_log 3");
        let log = p.world.slot(0, 0);
        let find = |p: &Phone, of: &str, count: u32| {
            let id = p.world.items[of];
            let r = p.world.recipes.iter().find(|r| r.result.first().is_some_and(|i| i.id == id && i.count == count));
            r.unwrap_or_else(|| panic!("no recipe for {of} in {}", p.world.recipes.len())).net
        };
        // puts a log into the grid of the inventory and takes planks out
        assert!(p.ask(&[shift(1, 2, at(place::HOTBAR, 0, &log), at(place::GRID, 28, &nothing))]));
        let planks = find(&p, "oak_planks", 4);
        let grid = at(place::GRID, 28, &nothing);
        assert!(p.ask(&[
            act(10).num(planks).byte(1),
            act(5).byte(1).raw(&grid.0),
            shift(0, 4, at(place::MADE, 50, &nothing), at(place::HOTBAR, 1, &nothing)),
        ]));
        assert!(p.has("hotbar.1", "oak_planks[count=4]"));
        // more than the recipe gives
        assert!(!p.ask(&[act(10).num(planks).byte(1), shift(0, 64, at(place::MADE, 50, &nothing), at(place::HOTBAR, 3, &nothing))]));
        p.sync();
        // with the book at a table
        let [x, y, z] = p.floor();
        let table = [x + 2, y, z];
        p.set_block(table, "crafting_table");
        p.command("clear @s");
        p.give("oak_planks 20");
        p.open(table);
        let chest = find(&p, "chest", 1);
        assert!(p.ask(&[
            act(11).num(chest).byte(1).num(0),
            act(5).byte(8).raw(&at(place::HOTBAR, 0, &p.world.slot(0, 0)).0),
            shift(0, 1, at(place::MADE, 50, &nothing), at(place::HOTBAR, 4, &nothing)),
        ]));
        p.close_it();
        assert!(p.has("hotbar.4", "chest"), "{:?}", p.world.slots);
        assert!(p.has("hotbar.0", "oak_planks[count=12]"));
        p.leave();
    }
}

#[test]
fn workshops() {
    let h = host_with("", |c| c.gamemode = "survival".into());
    let nothing = Item::default();
    for v in [2259, 2193, 2168] {
        let mut p = phone(&h, v);
        p.command("xp set @s 30 levels");
        let [x, y, z] = p.floor();
        let there = [x + 2, y, z];
        // a stonecutter
        p.set_block(there, "stonecutter");
        p.give("stone 5");
        p.open(there);
        let stone = p.world.slot(0, 0);
        assert!(p.ask(&[shift(1, 5, at(place::HOTBAR, 0, &stone), at(53, 3, &nothing))]));
        p.ticks(3);
        let id = p.world.items["stone_brick_slab"];
        let stone_id = p.world.items["stone"];
        let _ = stone_id;
        let all: Vec<u64> = p.world.recipes.iter().filter(|r| r.result.first().is_some_and(|i| i.id == id && i.count == 2)).map(|r| r.net).collect();
        assert!(!all.is_empty());
        let made = all.iter().any(|n| {
            p.ask(&[
                act(10).num(*n).byte(1),
                act(5).byte(1).raw(&at(53, 3, &nothing).0),
                shift(0, 2, at(place::MADE, 50, &nothing), at(place::HOTBAR, 1, &nothing)),
            ])
        });
        assert!(made);
        p.close_it();
        assert!(p.has("hotbar.1", "stone_brick_slab[count=2]"));
        // an anvil gives names
        p.command("clear @s");
        p.set_block(there, "anvil");
        p.give("diamond_sword");
        p.open(there);
        let sword = p.world.slot(0, 0);
        assert!(p.ask(&[shift(1, 1, at(place::HOTBAR, 0, &sword), at(0, 1, &nothing))]));
        p.ticks(3);
        let o = Out::default().num(1).zig(-501).num(3);
        let o = o.raw(&act(13).num(0).int(0).0).raw(&act(5).byte(1).raw(&at(0, 1, &nothing).0).0);
        let o = o.raw(&shift(0, 1, at(place::MADE, 50, &nothing), at(place::HOTBAR, 3, &nothing)).0);
        p.client.send(147, o.num(1).text("Excalibur").int(0));
        p.until("the sword", |p| p.world.answers.iter().any(|a| a.0 == -501));
        p.close_it();
        assert!(p.has("hotbar.3", "diamond_sword[custom_name=\"Excalibur\"]"));
        // an enchanting table
        p.command("clear @s");
        p.set_block(there, "enchanting_table");
        p.give("diamond_sword");
        p.give("lapis_lazuli 10");
        p.open(there);
        let (sword, lapis) = (p.world.slot(0, 0), p.world.slot(0, 1));
        let before = p.world.count.get(&1146).copied().unwrap_or(0);
        assert!(p.ask(&[shift(1, 1, at(place::HOTBAR, 0, &sword), at(22, 14, &nothing))]));
        assert!(p.ask(&[shift(1, 10, at(place::HOTBAR, 1, &lapis), at(23, 15, &nothing))]));
        p.until("offers", |p| p.world.count.get(&1146).copied().unwrap_or(0) > before);
        p.close_it();
        // a villager
        p.command("clear @s");
        p.set_block(there, "air");
        p.give("emerald 5");
        p.command("summon villager ~2 ~ ~ {NoAI:1b,VillagerData:{profession:\"farmer\",level:2,type:\"plains\"},Offers:{Recipes:[{buy:{id:\"emerald\",count:2},sell:{id:\"bread\",count:6},maxUses:9}]}}");
        p.until("a villager", |p| !p.world.find("villager_v2").is_empty());
        let id = p.world.find("villager_v2")[0].0;
        p.use_on(id, 0);
        p.until("the offers", |p| p.world.count.contains_key(&1080));
        p.ticks(2);
        let gem = p.world.slot(0, 0);
        assert!(p.ask(&[shift(1, 2, at(place::HOTBAR, 0, &gem), at(47, 4, &nothing))]));
        p.ticks(3);
        assert!(p.ask(&[
            act(10).num(1).byte(1),
            act(5).byte(2).raw(&at(47, 4, &nothing).0),
            shift(0, 6, at(place::MADE, 50, &nothing), at(place::HOTBAR, 4, &nothing)),
        ]));
        p.sync();
        assert!(p.has("hotbar.4", "bread[count=6]"));
        p.command("kill @e[type=villager]");
        p.sync();
        p.leave();
    }
}

#[test]
fn creative_menu() {
    let h = host();
    let nothing = Item::default();
    for v in VERSIONS {
        let mut p = phone(&h, v);
        assert!(p.world.creative.len() > 1000);
        let id = p.world.items["diamond_block"];
        let n = p.world.creative.iter().find(|i| i.id == id).unwrap().net.unwrap() as u64;
        assert!(p.ask(&[act(12).num(n).byte(1), shift(0, 64, at(place::MADE, 50, &nothing), at(place::HOTBAR, 0, &nothing))]));
        assert!(p.has("hotbar.0", "diamond_block[count=64]"));
        let there = p.world.slot(0, 0);
        assert!(p.ask(&[act(4).byte(64).raw(&at(place::HOTBAR, 0, &there).0)]));
        assert!(!p.has("hotbar.0", "diamond_block"));
        // flies
        p.keys.push(key::START_FLYING);
        p.ticks(2);
        assert_ne!(p.world.abilities, 0);
        p.leave();
    }
}

#[test]
fn signs() {
    let h = host();
    for v in [2259, 2193, 2168] {
        let mut p = phone(&h, v);
        p.give("oak_sign");
        let [x, y, z] = p.floor();
        p.use_item(0, [x + 2, y - 1, z], 1, [0.5, 1.0, 0.5]);
        let sign = [x + 2, y, z];
        p.until("the editor", |p| p.world.signs.contains(&sign));
        // {FrontText: {Text: "…"}}
        let text = |o: Out, name: &str, t: &str| o.byte(10).text(name).byte(8).text("Text").text(t).byte(0);
        let o = Out::default().zig(sign[0]).zig(sign[1]).zig(sign[2]).byte(10).text("");
        let o = text(text(o, "FrontText", "Hello\nfrom my phone, which writes long lines"), "BackText", "").byte(0);
        p.client.send(56, o);
        p.until("the text", |p| p.world.tiles.get(&sign).is_some_and(|t| t.windows(12).any(|w| w == b"from my phon")));
        let want = &format!("block {} {} {} oak_sign{{front_text:{{messages:[\"Hello\",\"from my phone,\",\"which writes long\",\"lines\"]}}}}", x + 2, y, z);
        if !p.asks(want) {
            p.command(&format!("data get block {} {} {}", x + 2, y, z));
            p.sync();
            panic!("{:?}", p.world.texts);
        }
        p.command(&format!("data merge block {} {} {} {{front_text:{{color:\"red\",messages:[\"a\",{{text:\"b\",bold:true}},\"\",\"\"]}}}}", x + 2, y, z));
        p.until("another text", |p| p.world.tiles.get(&sign).is_some_and(|t| !t.windows(5).any(|w| w == b"Hello")));
        p.leave();
    }
}

#[test]
fn sounds_and_particles() {
    let h = host();
    let particles: Vec<&str> = gourd_data::registry("particle_type").iter().map(|k| k.as_ref()).collect();
    for v in [2259, 2193, 2169] {
        let mut p = phone(&h, v);
        p.command("playsound entity.cow.ambient master @s");
        p.until("a cow", |p| p.world.sounds.iter().any(|s| s == "mob.cow.say"));
        p.command("stopsound @s");
        for k in &particles {
            p.command(&format!("particle {k} ~ ~1 ~ 0.1 0.1 0.1 0 3"));
        }
        for k in ["dust{color:[1,0,0],scale:1}", "block{block_state:\"stone\"}", "item{item:\"apple\"}"] {
            p.command(&format!("particle {k} ~ ~1 ~ 0.1 0.1 0.1 0 3"));
        }
        p.sync();
        p.ticks(3);
        let events = p.world.events.iter().filter(|e| e.0 & 0x4000 != 0).count();
        assert!(p.world.particles.len() + events > 60, "{} and {events}", p.world.particles.len());
        // an explosion
        p.command("gamemode creative");
        p.command("summon tnt ~5 ~3 ~5 {fuse:1}");
        p.until("a bang", |p| p.world.sounds.iter().any(|s| s.contains("explode")) && p.world.events.iter().any(|e| e.0 == 2025));
        p.leave();
    }
}

#[test]
fn boards_and_bars() {
    let h = host();
    for v in VERSIONS {
        let mut p = phone(&h, v);
        p.command("scoreboard objectives remove points");
        p.command("scoreboard objectives add points dummy \"Points\"");
        p.command("scoreboard objectives setdisplay sidebar points");
        p.command("scoreboard players set Anna points 5");
        p.command("scoreboard players set Bert points 9");
        let lines = |p: &Phone| p.world.boards.values().next().map(|b| b.lines.values().cloned().collect::<Vec<_>>()).unwrap_or_default();
        p.until("the points", |p| lines(p) == [(9, "Bert".into()), (5, "Anna".into())]);
        assert_eq!(p.world.boards.values().next().unwrap().title, "Points");
        p.command("team add reds");
        p.command("team modify reds color red");
        p.command("team modify reds prefix \"[R] \"");
        p.command("team join reds Anna");
        p.command("scoreboard players set Anna points 10");
        p.until("the team", |p| lines(p)[0] == (10, "[R] §cAnna§r".into()));
        p.command("scoreboard players reset Bert points");
        p.until("one line", |p| lines(p).len() == 1);
        p.command("scoreboard objectives setdisplay sidebar");
        p.until("no board", |p| p.world.boards.is_empty());
        p.command("team remove reds");

        p.command("bossbar add x:y \"Fight 100%\"");
        p.command("bossbar set x:y players @s");
        p.until("the bar", |p| p.world.bars.len() == 1);
        p.command("bossbar set x:y value 50");
        p.command("bossbar set x:y color red");
        p.command("bossbar set x:y name \"Hard fight\"");
        p.until("half of it", |p| p.world.bars.values().next().is_some_and(|b| *b == ("Hard fight".into(), 0.5)));
        // it's still there in another world
        p.command("execute in the_nether run tp @s ~ 100 ~");
        p.until("the bar in the nether", |p| p.world.dimension == 1 && p.world.bars.len() == 1 && !p.world.find("creeper").is_empty());
        p.command("bossbar remove x:y");
        p.until("no bar", |p| p.world.bars.is_empty());
        p.leave();
    }
}
