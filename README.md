<p align="center"><img src="docs/images/gourd.svg" width="96" height="96" alt="The Gourd logo: an orange bottle gourd"></p>

<h1 align="center">Geyser for Gourd</h1>

<p align="center">Players with Minecraft <b>Bedrock Edition</b> (phones, tablets, consoles, Windows) can join your <a href="https://github.com/SoloHandCoder/gourd">Gourd</a> server<br>and play in the same world as Java players. They need nothing but their normal game.</p>

<p align="center">
  <a href="https://github.com/SoloHandCoder/gourd-geyser/releases/latest"><img src="https://img.shields.io/github/v/release/SoloHandCoder/gourd-geyser?label=version&color=d2691e" alt="Newest version"></a>
  <img src="https://img.shields.io/badge/Bedrock-26.40_to_26.71-3f7d2c" alt="Bedrock 26.40 to 26.71">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-555555" alt="License: MIT"></a>
</p>

<p align="center"><a href="https://github.com/SoloHandCoder/gourd-geyser/releases/latest"><b>Download</b></a> · <a href="#install">Install</a> · <a href="#join-with-a-phone">Join with a phone</a> · <a href="#it-doesnt-work">It doesn't work</a></p>

> [!WARNING]
> **No real phone or console has ever joined with this plugin.** Everything was built and tested without a Bedrock game: with a test client written from the descriptions of the protocol, and with other programs that read the same packets. The first real game, on Windows, showed a mistake that version 0.1.1 fixes. Expect that a real device shows more. [This list](#help-to-test-it) helps to find them.

![A Java player sees a Bedrock player called .Alex, and they greet each other in the chat](docs/images/java-and-bedrock.png)

<p align="center"><sub>What a Java player sees. <code>.Alex</code> is the test client, which joined like a phone with Bedrock 26.71.</sub></p>

**Bedrock 26.40 to 26.71 can join.** Others see which version fits.

## Install

**With the launcher** (Gourd 0.2.0 or newer): open **Plugins**, then **Discover plugins**, and click **Install** next to Geyser. Then go on with [friends over the internet](#friends-over-the-internet).

**By hand:**

1. Download `gourd_geyser.wasm` from the [release page](https://github.com/SoloHandCoder/gourd-geyser/releases/latest) and put it into the folder `plugins` of your server.
2. Add these lines at the end of `gourd.toml`:

   ```toml
   [plugins."Geyser"]
   listen = ["udp:19132", "tcp:19132"]
   connect = ["client.discovery.minecraft-services.net:443", "authorization.franchise.minecraft-services.net:443"]
   virtual_players = true
   ```

   This allows the plugin to take connections from Bedrock players, to ask Microsoft for the keys that prove who they are, and to bring them into the game.
3. Restart the server.

The log has to say both of these:

```
[Geyser] Bedrock players can join on port 19132 (UDP and TCP). Supported: 26.40 to 26.71
[Geyser] Xbox logins can be checked
```

### Friends over the internet

Open port **19132** in your firewall and your router, for **UDP and TCP**. Bedrock 26.60 and newer needs both. Without TCP, these games can't even ask for the server.

## Join with a phone

1. In Minecraft, sign in with your Microsoft account.
2. *Play*, *Servers*, *Add server*. Name: anything. Address: the address of the computer with the server, such as `192.168.0.5`, or `localhost` on the same computer. Port: `19132`.
3. Tap the server. Newer games ask whether you trust it, because it has no certificate from a company. This is normal.
4. Walk, break a block, say something. A Java player sees you as `.YourName`.

The game remembers the server's key, which is in `plugins/Geyser/server.key`. Keep this file, and don't give it to anyone.

On consoles, the game only shows a few big servers, and there is no *Add server*. The usual tricks for GeyserMC servers should work here, too, but none was tried.

## Names and safety

- A Bedrock player's name starts with a dot (`.Steve`), which no Java name can. Spaces become `_`. Their UUIDs can't belong to a Java account either. So nobody can take a Java player's name, things or operator rights by joining with Bedrock.
- `/op .Steve` makes the Bedrock player an operator, as usual.
- Normally only players whose Xbox account Microsoft confirms can join. If `online_mode` in `gourd.toml` is on, this can't be turned off.
- `require_xbox_login = false` (only without `online_mode`) lets everybody in under every *Bedrock* name, **also under the name of a Bedrock player you made an operator**. Use it only at home.

## What works

All of this was done by the test client on a real Gourd server ([how](docs/testing.md)):

- joining, the world with blocks, water and biomes, the nether and the end, dying and respawning
- walking, sneaking, sprinting, flying, riding; Java and Bedrock players see each other
- breaking and placing, dropping and picking up, eating, fighting, effects, health and hunger
- chat, commands (with suggestions for the first words), titles
- mobs with names, colors, armor and what they hold
- all windows: chests, furnaces, crafting (also with the recipe book), stonecutters, anvils, enchanting, villagers, and others
- the creative menu, signs, books, maps
- sounds, particles, tab list, scoreboard at the side, teams, boss bars

## What doesn't

- Java players' skins: Bedrock players see a simple figure in made-up colors. Java players see Bedrock players with one of the default skins.
- Things that Bedrock doesn't have: header and footer of the tab list, scoreboards below names, advancements, and blocks above the roof of the nether.
- New things of Java 26.4 that Bedrock doesn't have look like similar ones.
- Variants of animals that depend on the climate look normal.
- Resource packs, skulls of players with their skin, and custom models from plugins.
- Java's rules decide: fighting has Java's cooldown, and redstone works like in Java. The cracks in a block are only a guess.
- Accounts can't be linked: someone who plays Java and Bedrock is two players.
- Friends lists, Xbox invitations and Realms.

## Settings

In the launcher, click **Config** next to the plugin. Or change `plugins/Geyser/config.toml`, which the first start makes with an explanation for every setting, and run `/plugin reload Geyser`.

<details>
<summary><b>The most useful settings</b></summary>

| Setting | Normally | |
|---|---|---|
| `port` | `19132` | also change it in `gourd.toml` |
| `name`, `second_line` | `Gourd` | what the server list shows |
| `prefix` | `.` | in front of every Bedrock name |
| `view_distance` | `10` | chunks; lower is easier for old phones |
| `public_address` | empty | if players outside can ask for the server but not join, write your internet address here |
| `debug` | `false` | writes every step into the log |

</details>

## It doesn't work

| What you see | What to do |
|---|---|
| The server isn't in the list or can't be reached | Is the port open for UDP **and** TCP? Is the phone in the same network? Does the log say `Bedrock players can join`? |
| `not allowed to take connections` in the log | The lines in `gourd.toml` are missing or have another port. The log shows the right ones. |
| `can't get the keys for Xbox logins` | The server can't reach Microsoft. Until it can, nobody can join. |
| *Your Xbox account couldn't be checked* | Sign in to Minecraft on the phone. Is the clock of the server right? |
| Asking for the server works, joining doesn't | With `debug = true`, look for `told it to use UDP at`. If this isn't an address that the phone can reach, set `public_address`. |
| Code word *Door* (error 83) | The game reached the server, but its UDP packets don't arrive. Is the port open for UDP? With `localhost` on Windows, this was a mistake of version 0.1.0: update the plugin. |
| `can't be read` in the log | A mistake in this plugin. Please report the whole line. |

## Help to test it

You have a phone, a tablet or a console? Then you can help. Set `debug = true` in the settings, go through this list in order, and write down the first thing that doesn't work.

<details>
<summary><b>The list</b></summary>

1. The server appears in the list with its name and a number of players (not "Unable to connect").
2. You can join, and the loading screen goes away.
3. The world looks right: grass, trees, water. No black or missing pieces.
4. Walk, jump, sprint, sneak, swim. You aren't pulled back.
5. Break a block, pick it up, put it down again.
6. Chat in both directions, and `/help`.
7. Open the inventory, move something, make planks and a crafting table.
8. Open a chest and a furnace. Put things in, take them out, and look again with Java.
9. Hit a sheep and let a zombie hit you. Eat. Die, and respawn.
10. Go through a nether portal and back.
11. Creative mode: take something from the menu, fly.
12. Write on a sign.

</details>

If anything fails, send the log from the start of the server until the mistake, the version of the game (at the bottom of its first screen) and what kind of device it is.

**The log with `debug = true` contains names, Xbox numbers and internet addresses of players.** Send it to a person, don't put it on a public page. Turn it off again afterwards, because it gets big.

## For developers

- [How it works](docs/how-it-works.md), a guide through the source
- [What was tested and how](docs/testing.md)
- [What differs between the versions](docs/versions.md)

<details>
<summary><b>Build it yourself</b></summary>

You need [Rust](https://rustup.rs). The file `gourd_geyser.wasm` is in `target/wasm32-unknown-unknown/release` afterwards:

```bash
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
```

</details>

## More for Gourd

| Project | What it does |
|---|---|
| [Gourd](https://github.com/SoloHandCoder/gourd) | the Minecraft server itself, with its launcher |
| [Skript](https://github.com/SoloHandCoder/gourd-skript) | your own commands, menus and events in plain English |
| [Simple Voice Chat](https://github.com/SoloHandCoder/gourd-simple-voice-chat) | players hear who is near |
| [ViaVersion](https://github.com/SoloHandCoder/gourd-viaversion) | older versions of Minecraft can join |

## License and credits

[MIT](LICENSE). This is a new program and not made or supported by GeyserMC, but it would not exist without the work of others:

- The idea comes from [GeyserMC](https://geysermc.org), and so do the tables of what Java's things are called in Bedrock (MIT license).
- The layouts of Bedrock's packets were compared with [Protocol and Network](https://github.com/CloudburstMC) of CloudburstMC (Apache License 2.0). No code of theirs is part of this project.

[NOTICE](NOTICE) has the details.

Not an official Minecraft product. Not approved by or associated with Mojang or Microsoft.
