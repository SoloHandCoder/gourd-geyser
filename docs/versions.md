# Versions

| Bedrock | Protocol | Connects over |
|---|---|---|
| 26.40 to 26.44 | 2168 | RakNet |
| 26.45 | 2169 | RakNet |
| 26.50 to 26.52 | 2193 | RakNet |
| 26.60 to 26.66 | 2225 | NetherNet |
| 26.70, 26.71 | 2259 | NetherNet |

**Clients from 26.60 on don't connect over RakNet any more.** They ask over HTTP on TCP and then play over WebRTC on UDP, both on the
same port. That's why the plugin needs TCP and UDP.

## What differs

Versions before | Difference
---|---
26.44 | `SetScore` has one more byte only in 26.44. The protocol number is the same as before, so the client's version text decides.
26.50 | Optional parts of the player's input, of item transactions and of stack responses say twice whether they are there.
26.50 | A click doesn't say which hand it was. `PlaySound` and the camera are shorter.
26.60 | Entity data, chunks and the start of the game have a few fields less, and skins one more. One kind of stack request didn't exist yet, so the later ones have lower numbers.
26.70 | `NetworkSettings`, `Transfer` and `PlaySound` are shorter.

In the source, all of this is behind `versions::V26_…`.

## A new version comes out

1. Compare the new packets in [CloudburstMC/Protocol](https://github.com/CloudburstMC/Protocol) with the newest supported ones.
2. If blocks or items changed, run `tools/make_data.py` with new sources (its first lines explain them).
3. Add the number to `src/versions.rs` and the differences where they belong.
4. Add the number to `VERSIONS` in `server-tests/src/lib.rs`, and teach the client in `client/` the differences, **from the
   description and not from this plugin's source**.
