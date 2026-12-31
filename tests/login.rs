//! Who gets in, and who doesn't.
mod common;
use bedrock_client::account::{Account, b64, es384, now, public};
use bedrock_client::bytes::Out;
use bedrock_client::rak::{Rak, ping, pong};
use bedrock_client::{Client, Way, web};
use common::{Net, service};
use gourd_geyser::server::Do;
use serde_json::json;

const ALL: [u32; 5] = [2168, 2169, 2193, 2225, 2259];

#[test]
fn everyone_with_an_account() {
    let mut net = Net::new(|_| ());
    for (i, v) in ALL.into_iter().enumerate() {
        net.rak(Account::real(service(), &format!("Rak {v}"), 100 + i as u64), v);
        net.web(Account::real(service(), &format!("Web {v}"), 200 + i as u64), v).unwrap();
    }
    let mut all = net.joined(10);
    all.sort_by_key(|j| j.uuid);
    for (i, v) in ALL.into_iter().enumerate() {
        assert_eq!((all[i].name.clone(), all[i].uuid), (format!(".Rak_{v}"), 100 + i as u128));
        assert_eq!((all[i + 5].name.clone(), all[i + 5].uuid), (format!(".Web_{v}"), 200 + i as u128));
        assert_eq!(all[i].language, "de_de");
    }
}
#[test]
fn over_a_bad_network() {
    // a login with a big skin
    for i in 0..3 {
        let mut net = Net::new(|_| ());
        // the client's half of WebRTC waits up to a minute after some losses in a row, as it's usual
        net.trouble = if i == 0 { 8 } else { 15 };
        let mut a = Account::real(service(), &format!("Far{i}"), 1 + i);
        a.client["SkinData"] = json!("QUJD".repeat(100_000));
        if i == 0 {
            net.web(a, 2259).unwrap()
        } else {
            net.rak(a, 2193)
        };
        net.joined(1);
    }
}
#[test]
fn server_list() {
    let mut net = Net::new(|s| (s.name, s.world) = ("My;Server\n".into(), "Second".into()));
    net.server.set_players(3, 20);
    let from = "198.51.100.77:5".parse().unwrap();
    net.server.udp(0, from, &ping());
    let Some(Do::Udp(to, answer)) = net.server.take().into_iter().next() else { panic!() };
    let text = pong(&answer);
    let parts: Vec<&str> = text.split(';').collect();
    assert_eq!(to, from);
    assert_eq!(parts[..6], ["MCPE", "My Server ", "2193", "26.52", "3", "20"]);
    assert_eq!(parts[7..], ["Second", "Survival", "1", "19132", "19132", ""]);
    let (status, body) = net.http(from, "GET /v1/join HTTP/1.1\r\nHost: x\r\n\r\n");
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!((status, &v["players"], &v["maxPlayers"], &v["protocol"], &v["version"]), (200, &json!(3), &json!(20), &json!(2259), &json!("26.71")));
}
#[test]
fn versions() {
    let mut net = Net::new(|_| ());
    let real = || Account::real(service(), "Steve", 5);
    for (protocol, word) in [(0, "too old"), (1001, "too old"), (2170, "too old"), (2300, "doesn't know your new"), (u32::MAX, "doesn't know")] {
        let c = net.rak(real(), protocol);
        let text = net.refused(c);
        assert!(text.contains(word) && text.contains("26.71"), "{protocol}: {text}");
    }
}

/// Everything with which someone could try to be someone else. Every single one must be thrown out.
fn cheaters() -> Vec<(&'static str, Account)> {
    let s = service();
    let steal = |change: fn(&mut Account)| {
        let mut a = Account::real(s, "Victim", 77);
        change(&mut a);
        a
    };
    let own = |a: &Account, header: serde_json::Value| {
        let c = s.claims("Victim", 77, &a.key);
        let token = es384(&a.key, header, c.to_string().as_bytes());
        let mut a = a.clone();
        a.login = json!({ "AuthenticationType": 0, "Token": token, "Certificate": "" }).to_string();
        a.token = token;
        a
    };
    let any = Account::real(s, "Mallory", 666);
    // a token that is the JSON of a real one with the signature of another
    let mixed = {
        let (mut a, b) = (Account::real(s, "Mallory", 666), Account::real(s, "Victim", 77));
        let parts = |t: &str| t.split('.').map(str::to_owned).collect::<Vec<_>>();
        let (x, y) = (parts(&a.token), parts(&b.token));
        a.token = format!("{}.{}.{}", y[0], y[1], x[2]);
        a.login = json!({ "AuthenticationType": 0, "Token": a.token, "Certificate": "" }).to_string();
        a
    };
    let unsigned = {
        let mut a = any.clone();
        let c = s.claims("Victim", 77, &a.key);
        a.token = format!("{}.{}.", b64(br#"{"alg":"none"}"#), b64(c.to_string().as_bytes()));
        a.login = json!({ "AuthenticationType": 0, "Token": a.token, "Certificate": "" }).to_string();
        a
    };
    vec![
        ("no account", Account::pretender("Victim", json!({ "xid": "77" }))),
        ("no account, says it has one", {
            let mut a = Account::pretender(
                "Victim",
                json!({ "xid": "77", "iss": common::ISSUER, "sub": "x", "aud": "api://auth-minecraft-services/multiplayer" }),
            );
            a.login = a.login.replace("\"AuthenticationType\":2", "\"AuthenticationType\":0");
            a
        }),
        ("guest", steal(|a| a.login = a.login.replace("\"AuthenticationType\":0", "\"AuthenticationType\":1"))),
        ("signed by itself", own(&any, json!({ "alg": "ES384", "x5u": public(&any.key) }))),
        ("signed by itself, RS256", own(&any, json!({ "alg": "RS256", "kid": "one" }))),
        ("signed by itself, unknown key", own(&any, json!({ "alg": "RS256", "kid": "two" }))),
        ("not signed", unsigned),
        ("signature of another", mixed),
        ("another Microsoft", Account::real(&bedrock_client::account::Service::new(common::ISSUER), "Victim", 77)),
        ("too old", Account::with(s, |c| c["exp"] = json!(now() - 3600))),
        ("no end", Account::with(s, |c| drop(c.as_object_mut().unwrap().remove("exp")))),
        ("not yet", Account::with(s, |c| c["nbf"] = json!(now() + 3600))),
        ("for another game", Account::with(s, |c| c["aud"] = json!("api://other"))),
        ("no audience", Account::with(s, |c| drop(c.as_object_mut().unwrap().remove("aud")))),
        ("another issuer", Account::with(s, |c| c["iss"] = json!("https://evil.example/"))),
        ("no number", Account::with(s, |c| c["xid"] = json!(""))),
        ("number 0", Account::with(s, |c| c["xid"] = json!("0"))),
        ("a Java UUID as number", Account::with(s, |c| c["xid"] = json!("99999999999999999999999999"))),
        ("number as a number", Account::with(s, |c| c["xid"] = json!(77))),
        ("no key", Account::with(s, |c| drop(c.as_object_mut().unwrap().remove("cpk")))),
        ("broken key", Account::with(s, |c| c["cpk"] = json!("AAAA"))),
        ("client part signed with another key", steal(|a| a.client_key = Account::pretender("x", json!({})).key)),
        ("old login, one link", Account::old_pretender("Victim", "77", 1)),
        ("old login, three links", Account::old_pretender("Victim", "77", 3)),
        ("nothing", steal(|a| a.login = "{}".into())),
        ("not JSON", steal(|a| a.login = "hello".into())),
        ("empty chain", steal(|a| a.login = json!({ "AuthenticationType": 0, "Token": "", "Certificate": "{\"chain\":[]}" }).to_string())),
    ]
}
#[test]
fn cheaters_over_raknet() {
    for (what, a) in cheaters() {
        let mut net = Net::new(|_| ());
        println!("== {what}");
        let c = net.rak(a, 2193);
        net.refused(c);
        // the rest of the connection is dead, too
        net.clients[c].1.packs(4);
        (0..20).for_each(|_| net.step());
        assert!(!net.done.iter().any(|d| matches!(d, Do::Join(..))), "{what}");
    }
}
#[test]
fn cheaters_over_nethernet() {
    for (what, a) in cheaters() {
        let mut net = Net::new(|_| ());
        println!("== {what}");
        // some lies are only in the login packet; the offer takes what is in the token
        match net.web(a, 2259) {
            Err(status) => assert_eq!(status, 401, "{what}"),
            Ok(c) => drop(net.refused(c)),
        }
    }
}
#[test]
fn stolen_logins() {
    // Mallory got hold of Victim's login (another server's owner can), but doesn't have the key
    let victim = Account::real(service(), "Victim", 77);
    let mut mallory = Account::real(service(), "Mallory", 666);
    let own = mallory.clone();
    let text = victim.login.clone();
    let stolen = {
        let mut c = Client::rak(victim.clone(), 2193);
        c.auto = false;
        c.login_packet()
    };
    // over RakNet: the login is right, but the answer to the encryption can't be
    for trick in 0..4 {
        let mut net = Net::new(|_| ());
        let c = net.rak(mallory.clone(), 2193);
        net.clients[c].1.auto = false;
        net.clients[c].1.thief = true;
        net.until("settings", |n| !n.clients[c].1.inbox.is_empty());
        let client = &mut net.clients[c].1;
        client.start_compression();
        client.send(1, stolen.clone());
        match trick {
            // in the same message, before the server switches to encryption
            0 => {
                client.send(4, Out::default());
                client.packs(4);
            }
            // later, without encryption
            1 => {
                client.flush();
                client.send(4, Out::default());
            }
            // with a key made from the wrong secret
            2 => {}
            _ => {}
        }
        if trick >= 2 {
            net.until("handshake", |n| n.clients[c].1.seen.iter().any(|p| p.0 == 3));
            let client = &mut net.clients[c].1;
            let hello = bedrock_client::bytes::In::new(&client.seen.iter().find(|p| p.0 == 3).unwrap().1.clone()).text();
            if trick == 2 {
                client.handshake(&hello);
            }
            client.send(4, Out::default());
        }
        if trick == 0 {
            // the rest of that message is ignored, and the server goes on waiting for the proof
            let start = net.now();
            net.until("some time", |n| n.now() > start + 1500);
        } else {
            net.until("the end", |n| n.clients[c].1.is_closed());
        }
        assert!(!net.done.iter().any(|d| matches!(d, Do::Join(..))), "trick {trick}");
    }
    // over NetherNet: an offer of their own, but the login of another
    let mut net = Net::new(|_| ());
    mallory.login = text;
    mallory.client_key = victim.key.clone();
    let c = net.web(mallory, 2259).unwrap();
    net.refused(c);
    // an offer with the stolen token, signed with their own key
    let mut thief = own.clone();
    thief.token = victim.token.clone();
    assert_eq!(net.web(thief, 2259), Err(401));
    // an old offer of the victim with other fingerprints
    let at = "198.51.100.9:9".parse().unwrap();
    let Way::Web(w) = Client::web(at, victim, 2259).way else { unreachable!() };
    let Way::Web(w2) = Client::web(at, own, 2259).way else { unreachable!() };
    let print = |s: &str| s.lines().find(|l| l.starts_with("a=fingerprint")).unwrap().to_owned();
    let changed = w.offer.replace(&print(&w.offer), &print(&w2.offer));
    assert_eq!(net.post(at, &changed).0, 401);
    assert_eq!(net.post(at, &w.offer.replace("a=identity", "a=nothing")).0, 401);
    assert_eq!(net.post(at, &w.offer).0, 200);
}
#[test]
fn without_keys_nobody_gets_in() {
    let mut net = Net::new(|_| ());
    net.server.keys = None;
    let c = net.rak(Account::real(service(), "Steve", 5), 2193);
    assert!(net.refused(c).contains("can't reach Microsoft"));
    assert_eq!(net.web(Account::real(service(), "Steve", 5), 2259), Err(401));
}
#[test]
fn without_checks_nobody_gets_a_real_identity() {
    let mut net = Net::new(|s| s.verify = false);
    net.rak(Account::pretender("Victim", json!({ "xid": "77" })), 2193);
    net.web(Account::pretender("Other One", json!({ "xid": "78" })), 2259).unwrap();
    net.rak(Account::old_pretender("Third", "79", 1), 2193);
    // the real one is still known as such
    net.rak(Account::real(service(), "Victim", 77), 2193);
    let all = net.joined(4);
    for j in &all {
        assert!(j.name.starts_with('.'));
        let real = j.uuid == 77;
        assert!(real || j.uuid >> 76 & 15 == 8, "{j:?}");
    }
    assert_eq!(all.iter().filter(|j| j.uuid == 77).count(), 1);
    // both "Victim"s are online, but not under the same name
    let names: std::collections::HashSet<_> = all.iter().map(|j| &j.name).collect();
    assert_eq!(names.len(), 4);
}
#[test]
fn the_same_account_twice() {
    let mut net = Net::new(|_| ());
    let first = net.rak(Account::real(service(), "Steve", 5), 2193);
    net.joined(1);
    net.web(Account::real(service(), "Steve", 5), 2259).unwrap();
    assert_eq!(net.joined(2)[1].uuid, 5);
    net.until("the first is out", |n| n.clients[first].1.bye.is_some());
    assert!(net.done.iter().any(|d| matches!(d, Do::Leave(_))));
}
#[test]
fn the_server_keeps_its_key() {
    // clients remember it, so it has to be the same for everyone
    let mut net = Net::new(|_| ());
    let at = "198.51.100.9:9".parse().unwrap();
    let mut key = || {
        let Way::Web(w) = Client::web(at, Account::real(service(), "Steve", 5), 2259).way else { unreachable!() };
        web::server_key(&net.post(at, &w.offer).1)
    };
    assert_eq!(key(), key());
}
#[test]
fn a_game_on_the_same_computer() {
    // it doesn't look for WebRTC connections at 127.0.0.1, so it has to hear of an address in the network
    let mut net = Net::new(|_| ());
    let here = "192.168.0.5:50000".parse().unwrap();
    let Way::Web(w) = Client::web(here, Account::real(service(), "Steve", 5), 2259).way else { unreachable!() };
    let request = format!("POST /v1/join/1 HTTP/1.1\r\nHost: localhost:19132\r\nContent-Length: {}\r\n\r\n{}", w.offer.len(), w.offer);
    let told = |answer: (u16, String)| {
        assert_eq!(answer.0, 200);
        answer.1.contains(" 192.168.0.5 19132 typ host")
    };
    for from in ["127.0.0.1:9", "[::1]:9", "[::ffff:127.0.0.1]:9"] {
        assert!(told(net.http(from.parse().unwrap(), &request)), "{from}");
    }
    // the address of a game elsewhere isn't ours
    assert!(!told(net.http("198.51.100.9:9".parse().unwrap(), &request)));
}
#[test]
fn half_open_connections_cost_nothing() {
    let mut net = Net::new(|_| ());
    // a faked sender address can't answer with the cookie
    for i in 0..2000u16 {
        let mut r = Rak::default();
        r.tick();
        let from = std::net::SocketAddr::from(([198, 18, (i >> 8) as u8, i as u8], 1));
        r.out.iter().for_each(|d| net.server.udp(1, from, d));
    }
    assert_eq!(net.server.count(), 0);
    for d in net.server.take() {
        assert!(matches!(d, Do::Udp(..) | Do::Debug(_)));
    }
}
