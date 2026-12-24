//! The versions of Bedrock Edition that can join. See `docs/versions.md` for what differs.

pub const V26_40: u32 = 2168;
pub const V26_50: u32 = 2193;
pub const V26_60: u32 = 2225;
pub const V26_70: u32 = 2259;

/// Protocol number and what players call it.
pub const SUPPORTED: [(u32, &str); 5] =
    [(V26_40, "26.40 to 26.44"), (2169, "26.45"), (V26_50, "26.50 to 26.52"), (V26_60, "26.60 to 26.66"), (V26_70, "26.70 and 26.71")];
/// What the server list says. Clients choose the way to connect by their own version, so each way has its own newest one.
pub const NEWEST: (u32, &str) = (V26_70, "26.71");
pub const NEWEST_RAKNET: (u32, &str) = (V26_50, "26.52");

pub fn name(protocol: u32) -> Option<&'static str> {
    SUPPORTED.iter().find(|v| v.0 == protocol).map(|v| v.1)
}
/// What to tell someone whose version isn't supported. Kept short because phones cut long texts off.
pub fn refusal(protocol: u32) -> Option<String> {
    if name(protocol).is_some() {
        None
    } else if protocol > NEWEST.0 {
        Some("This server doesn't know your new Minecraft version yet. It supports Bedrock 26.40 to 26.71.".into())
    } else {
        Some("Your Minecraft is too old for this server. Please update it to 26.71 (26.40 or newer works).".into())
    }
}
