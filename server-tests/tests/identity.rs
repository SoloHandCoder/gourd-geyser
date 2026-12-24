//! Nobody can be somebody else, on a real server.
use bedrock_client::account::Account;
use serde_json::json;
use server_tests::*;
use std::net::SocketAddr;

/// Steve is an operator, by both of the UUIDs that a Java player with this name can have.
fn with_operator(c: &mut gourd_server::Config) {
    let both = ["5627dd98-e6be-3c21-b8a8-e92344183641", "8667ba71-b85a-4004-af54-457a9734eed7"];
    let ops = both.map(|id| json!({ "uuid": id, "name": "Steve", "level": 4, "bypassesPlayerLimit": true }));
    // next to the plugins, which are deleted afterwards
    c.world_dir = std::path::Path::new(&c.plugin_dir).join("world").to_string_lossy().into_owned();
    std::fs::create_dir_all(&c.world_dir).unwrap();
    std::fs::write(std::path::Path::new(&c.world_dir).join("ops.json"), json!(ops).to_string()).unwrap();
    c.default_op_level = 0;
    c.gamemode = "survival".into();
}
/// Whether the server obeys.
fn is_operator(p: &mut Phone) -> bool {
    p.command("gamemode creative");
    p.command("me is done");
    p.until("an answer", |p| p.world.heard("is done"));
    p.world.mode == 1
}

#[test]
fn online_mode_lets_nobody_unconfirmed_in() {
    // the owner made a mistake in the plugin's settings, which must not matter
    let h = host_with("require_xbox_login = false", |c| {
        with_operator(c);
        c.online_mode = true;
    });
    let mut steve = Phone::join(&h, "Steve", 2259);
    assert!(steve.world.players.values().any(|p| p.0 == ".Steve"), "{:?}", steve.world.players);
    assert!(!is_operator(&mut steve), "a Bedrock player called Steve isn't the operator Steve");
    let server = SocketAddr::from(([127, 0, 0, 1], h.port));
    for claims in [json!({}), json!({ "xid": "2535400000000001" }), json!({ "xname": "Steve" }), json!({ "identity": "8667ba71-b85a-4004-af54-457a9734eed7" })] {
        assert_eq!(Phone::try_connect(server, Account::pretender("Steve", claims.clone()), 2259).err(), Some(401), "{claims}");
        let mut p = Phone::try_connect(server, Account::pretender("Steve", claims), 2193).unwrap();
        println!("told: {}", p.farewell());
        assert!(p.world.count.get(&11).is_none(), "the game started");
    }
    let mut p = Phone::try_connect(server, Account::old_pretender("Steve", "2535400000000001", 3), 2193).unwrap();
    p.farewell();
    // nobody but the real one was ever there
    steve.sync_by_chat();
    assert_eq!(steve.world.players.len(), 1, "{:?}", steve.world.players);
    assert!(!steve.world.texts.iter().any(|t| t.1.contains("joined") && !t.1.contains(".Steve joined")), "{:?}", steve.world.texts);
}

#[test]
fn unchecked_players_are_nobody_else() {
    let h = host_with("require_xbox_login = false", with_operator);
    let mut p = Phone::connect(&h, Account::pretender("Steve", json!({ "xid": "2535400000000001" })), 2193);
    p.enter();
    assert!(!is_operator(&mut p));
    // what it says about its account isn't used, so everybody has the UUID of a guest
    assert!(p.world.players.keys().all(|id| id >> 76 & 15 == 8), "{:?}", p.world.players);
    // a Java player with this name is another player
    let mut java = gourd_bot::Bot::join(h.server.addr, "Steve").unwrap();
    java.command("gamemode creative");
    java.wait_message("Creative").unwrap();
    p.sync_by_chat();
    assert_eq!(p.world.players.len(), 2, "{:?}", p.world.players);
}
