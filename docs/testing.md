# What was tested, and what wasn't

**No real Bedrock client has played yet.** One on Windows got as far as the answer to its offer (version 0.1.0, by `localhost`). None can run
where this was made. What follows makes mistakes less likely, but it
can't replace a phone.

## The test client

`client/` is a Bedrock client that was written from the descriptions of the packets. It shares no code with the plugin, checks every
packet to the last byte, and stops at everything it doesn't expect. Still, the same person wrote both, so both can share a wrong idea.
That's why there are other checks below.

| Test | What it does |
|---|---|
| `tests/login.rs` | connects over RakNet and NetherNet, also with lost packets; leaves thousands of connections half open; uses every false login we could think of |
| `tests/fuzz.rs` | random and damaged packets, HTTP and game data. `FUZZ_SECONDS=600` for longer |
| `server-tests/tests/joining.rs` | a real Gourd server with the real plugin, in all five protocols; compares blocks and biomes of a generated world with the server |
| `server-tests/tests/identity.rs` | with `online_mode`, only confirmed players get in; a Bedrock player called like an operator isn't one |
| `server-tests/tests/playing.rs` | blocks, chat, commands, inventory, health, hunger, death |
| `server-tests/tests/living.rs` | nearly every kind of entity, all windows, crafting, signs, sounds, every particle, scoreboard, boss bars |
| `server-tests/tests/garbage.rs` | logged-in players send about 20,000 damaged packets; everybody else can go on playing |

```
cargo test --workspace
cd server-tests && cargo test
```

## Other people's programs

- **Mojang's own description** of protocol 2259 (JSON schemas): `tools/check_packets.py` reads what the plugin and the test client
  send. All of it fits, about 5,400 packets of 77 kinds, after correcting mistakes in the description (below).
- **CloudburstMC's library**, which servers and Geyser use with real clients: its reader takes all packets of all five protocols,
  about 25,000, and writes the same ones again except for the order of entity data.
- **aiortc** and **Chromium** (the WebRTC code that Mojang uses is Chromium's) connect to our NetherNet and send megabytes in both
  directions: `tools/check_aiortc.py`, `tools/check_chromium.mjs`. The workflow *Connection test* does the first one on real Windows, where
  `localhost` needs care: a program there can't send from its address in the network to `127.0.0.1`.

These programs check the *form* of packets. They don't say if a game shows the right thing for them.

## Where the descriptions disagree

- `CraftingData`: Mojang describes ingredients like in client requests. CloudburstMC and gophertunnel both write them in another
  way. We follow the two libraries. If a phone crashes while joining, look here first.
- `CameraPresets`: described as one preset, really a list.
- `ItemStackNetIdVariant`: described as a number without saying how it's written.

## Only checked by reading

No test could show if these are right:

- **Microsoft's real login service.** Its address wasn't reachable. The tests use a made-up service that answers as described.
- the question whether to trust the server, and what the game does with the key
- the server list of a real game, and the search for servers in the home network
- what blocks, items, mobs, windows, sounds and particles look and sound like: we know that the numbers exist, and that they come from
  Geyser's tables
- movement in water, on ladders, with elytra, in boats and on horses, where Bedrock's physics differ from Java's
- which windows a game opens and closes by itself, and when
- how fast old phones are with it
