//! Networking related utilities

// (minelib) Copie locale (voir MINELIB.md) : Cargo montre les avertissements d'une copie locale,
// pas ceux d'un paquet de crates.io. netwatch 0.19.3 appelle une méthode dépréciée de noq-udp
// (`UdpSocketState::send`) : son avertissement, celui de l'original, est tu ici.
#![allow(deprecated)]

pub mod interfaces;
pub mod ip;
mod ip_family;
pub mod netmon;
#[cfg(not(wasm_browser))]
mod udp;

pub use self::ip_family::IpFamily;
#[cfg(not(wasm_browser))]
pub use self::udp::{UdpSender, UdpSocket};
