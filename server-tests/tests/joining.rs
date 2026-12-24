//! Entering the world, and what is there.
use gourd_bot::Bot;
use server_tests::*;

#[test]
fn all_versions_enter() {
    let h = host();
    let mut phones: Vec<Phone> = VERSIONS.iter().map(|v| Phone::join(&h, &format!("Phone {v}"), *v)).collect();
    for p in &mut phones {
        // the flat world: bedrock, dirt, grass at -61
        let ground = [0, 1, 2, 3, 4].map(|i| p.world.block([3, -64 + i, 5], 0).unwrap());
        assert_ne!(ground[0], ground[1]);
        assert_eq!(ground[1], ground[2]);
        assert_ne!(ground[2], ground[3]);
        assert!((p.world.feet()[1] + 60.0).abs() < 0.001);
        // they see each other
        p.until("the others", |p| p.world.find("player").len() == 4);
        assert_eq!(p.world.players.len(), 5);
        assert!(p.world.players.values().all(|n| n.0.starts_with(".Phone")));
    }
    // and one walks
    let me = phones[0].world.me;
    let from = phones[0].world.feet();
    phones[0].walk([from[0] + 2.0, from[1], from[2] + 1.0]);
    for p in &mut phones[1..] {
        p.until("the walker", |p| (p.world.entities[&me].pos[0] - from[0] - 2.0).abs() < 0.05);
        assert!((p.world.entities[&me].pos[1] - from[1] - 1.62).abs() < 0.01);
    }
}

#[test]
fn java_and_bedrock_see_each_other() {
    let h = host();
    let mut b = Bot::join(h.server.addr, "Java").unwrap();
    let mut p = Phone::join(&h, "Phone", 2259);
    p.until("the Java player", |p| p.world.find("player").len() == 1);
    let id = p.world.find("player")[0].0;
    assert_eq!(p.world.entities[&id].name, "Java");
    let from = b.pos;
    b.move_to([from[0] + 1.0, from[1], from[2]], true);
    p.until("Java's step", |p| (p.world.entities[&id].pos[0] - from[0] as f32 - 1.0).abs() < 0.01);
    // blocks that Java changes
    let at = [from[0] as i64 + 3, -60, from[2] as i64 + 3];
    let air = p.world.block(at, 0).or(Some(0)).unwrap();
    b.command(&format!("setblock {} {} {} oak_stairs[facing=west,half=top,waterlogged=true]", at[0], at[1], at[2]));
    p.until("the stairs", |p| p.world.changed.get(&at).is_some_and(|b| *b != air));
    // the server moves the player
    b.command("tp .Phone 1000.5 80 -2000.5 90 20");
    p.until("the new place", |p| p.world.feet()[0] == 1000.5);
    assert_eq!(p.world.turn, [20.0, 90.0, 90.0]);
    p.until("the chunks there", |p| p.world.chunks.contains_key(&(62, -126)));
    drop(p);
    b.wait_message("left").unwrap();
}

#[test]
fn dimensions_and_dying() {
    let h = host_with("", |c| c.gamemode = "survival".into());
    for v in [2259, 2168] {
        let mut p = Phone::join(&h, "Phone", v);
        p.sync();
        for (name, id) in [("the_nether", 1), ("the_end", 2), ("overworld", 0)] {
            p.command(&format!("execute in {name} run tp @s 8 100 8"));
            p.until(name, |p| p.world.dimension == id && p.world.feet()[1] < 100.1 && p.world.chunks.get(&(0, 0)).is_some_and(|c| !c.biomes.is_empty()));
            p.ticks(5);
        }
        p.command("kill @s");
        p.until("death", |p| p.world.attributes["minecraft:health"] == 0.0);
        let dimensions = p.world.dimensions_seen.len();
        // "respawn" on the screen
        let o = bedrock_client::bytes::Out::default().floats(&[0.0; 3]).byte(2).num(p.world.me);
        p.client.send(45, o);
        p.until("a new life", |p| p.world.attributes["minecraft:health"] == 20.0);
        // the same dimension has to be a new one for the client
        p.until("another place", |p| p.world.dimensions_seen.len() == dimensions + 2);
        p.sync();
        assert_eq!(p.world.dimension, 0);
    }
}
/// A world like players have it, with caves, water and many biomes, compared with what the server knows.
#[test]
fn a_real_world() {
    let h = host_with("view_distance = 6", |c| {
        c.world_type = "normal".into();
        c.gamemode = "creative".into();
    });
    // Bedrock's numbers
    let known = [
        ("ocean", 0), ("plains", 1), ("desert", 2), ("forest", 4), ("taiga", 5), ("swamp", 6), ("river", 7), ("nether_wastes", 8), ("the_end", 9),
        ("beach", 16), ("jungle", 21), ("deep_ocean", 24), ("birch_forest", 27), ("dark_forest", 29), ("savanna", 35), ("deep_dark", 190),
        ("dripstone_caves", 188), ("lush_caves", 187), ("crimson_forest", 179), ("warped_forest", 180), ("soul_sand_valley", 178),
    ];
    for v in VERSIONS {
        let mut p = Phone::join(&h, &format!("Phone{v}"), v);
        for (number, dimension) in ["overworld", "the_nether", "the_end"].into_iter().enumerate() {
            p.command(&format!("execute in {dimension} run tp @s 8 100 8"));
            p.keys.push(key::START_FLYING);
            let all = |p: &Phone| (-1..=1).all(|x| (-1..=1).all(|z| p.world.chunks.get(&(x, z)).is_some_and(|c| !c.biomes.is_empty())));
            p.until("the chunks", |p| p.world.dimension == number as i64 && p.world.feet()[0] == 8.5 && all(p));
            // first come empty ones, so that the client can leave its waiting screen
            while ![[-9, -9], [-9, 25], [25, -9], [25, 25], [8, 8]].iter().all(|[x, z]| p.asks(&format!("loaded {x} 60 {z}"))) {
                p.ticks(5);
            }
            p.ticks(40);
            let air = p.set_block([8, 110, 8], "stone");
            let air = (p.set_block([8, 110, 8], "air"), air).0;
            let (mut right, mut solid) = (0, 0);
            for i in 0..40i64 {
                let [x, z] = [i * 7 % 40 - 14, i * 13 % 40 - 14];
                let y = 5 + i * 11 % 85;
                let is_air = p.world.block([x, y, z], 0).is_none_or(|b| b == air);
                solid += !is_air as u32;
                assert_eq!(p.asks(&format!("block {x} {y} {z} #air")), is_air, "{v} {dimension} {x} {y} {z}");
                let low = if dimension == "overworld" { -64 } else { 0 };
                let c = &p.world.chunks[&(x >> 4, z >> 4)];
                let biome = c.biomes[((y - low) >> 4) as usize][((x & 15) << 8 | (z & 15) << 4 | y & 15) as usize];
                if let Some((name, _)) = known.iter().find(|k| k.1 == biome) {
                    right += 1;
                    assert!(p.asks(&format!("biome {x} {y} {z} {name}")), "{v} {dimension} {x} {y} {z} isn't {name}");
                }
            }
            println!("{v} {dimension}: {solid} of 40 are blocks, {right} biomes compared");
            assert!(dimension == "the_end" || solid > 5);
        }
        p.leave();
    }
}
