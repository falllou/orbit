//! A page for the phone on the same private network: files, text and a remote control.
//!
//! Nothing listens until the user turns it on. `server` holds what the network can reach, `win`
//! what it does to the PC, and the panel where a phone is accepted or removed.

mod cert;
mod http;
mod server;
#[cfg(windows)]
mod win;

#[cfg(windows)]
pub use server::Event;
#[cfg(windows)]
pub use win::{Phone, probe};
