//! SpaceMaster as a library, so MasterSuite can show it in a tab. The SpaceMaster program is src/main.rs.
pub mod demo;
pub mod engine;
pub mod guard;
pub mod media;
pub mod rules;
pub mod scan;
pub mod theme;
pub mod ui;
pub mod update;
pub mod win;
pub mod zip;

pub use ui::{App, SuiteAsk};
/// The app's logo (PNG).
pub const LOGO_PNG: &[u8] = include_bytes!("../assets/logo.png");
