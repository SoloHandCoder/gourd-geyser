# How it works

For the server, a Bedrock player is a *virtual player*: Gourd sends the packets that a Java player would get, and the plugin answers
with those that a Java player would send. The plugin translates between the two.

```
phone ──UDP/TCP── server.rs ── session/ ── game/ ──Java packets── Gourd
                  │                        
                  ├ raknet.rs    up to 26.52
                  └ nethernet/   from 26.60
```

| Where | What |
|---|---|
| `plugin.rs` | settings, permissions, sockets. The only part that knows Gourd |
| `server.rs` | everything without sockets: data and the time go in, a list of things to do comes out. That's what the tests use |
| `raknet.rs`, `nethernet/` | the two ways to connect |
| `wire.rs` | many packets in one message, compression, encryption |
| `auth.rs`, `names.rs` | who somebody is, and which name and UUID they get |
| `session/` | one player from the first packet on; `login.rs` until they may play |
| `game/` | the translation, one file for each subject |
| `data.rs`, `data/`, `tables.rs` | what things are called in Bedrock. Made by `tools/make_data.py` |

## Rules

- Nothing that comes in may crash the plugin. Readers return `Err` with a reason, and the packet is skipped and named in the debug log.
- Java's things are looked up by name and never by a fixed number, so that new Java versions work.
- The server decides everything. If the client did something that the server refuses, it's told how things are.
- For windows the plugin remembers two states: what the server says, and what the client believes. After every request it asks the server
  for a sign of life. When this comes, all differences are sent to the client. A request that takes something out of a crafting grid
  waits for the same sign, because only the server knows what comes out.
- Limits: connections per address, packets and bytes per second, sizes of everything before it's unpacked. Before a login is
  checked, a connection costs almost nothing.
