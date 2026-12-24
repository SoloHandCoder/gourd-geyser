//! Lets Minecraft Bedrock Edition players join a Gourd server.
//!
//! [`server::Server`] is all of it without the plugin around it: bytes and the time go in, things to do come out. The module
//! `plugin` connects that with Gourd. `docs/how-it-works.md` is a guide through the modules.
pub mod auth;
pub mod data;
pub mod game;
pub mod host;
pub mod ids;
pub mod io;
pub mod items;
pub mod java;
pub mod names;
pub mod nbt;
pub mod nethernet;
#[cfg(target_arch = "wasm32")]
mod plugin;
pub mod raknet;
pub mod server;
pub mod session;
pub mod tables;
pub mod text;
pub mod versions;
pub mod wire;
