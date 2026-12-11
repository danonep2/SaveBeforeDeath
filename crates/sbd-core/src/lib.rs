//! Núcleo do SaveBeforeDeath, sem interface.
//!
//! Usado pelo app (a raiz do repositório, com a interface nsh) e pelo CLI
//! `sbdeath` (`crates/sbdeath`). Os dois abrem o mesmo banco SQLite e seguem as
//! mesmas regras, então podem rodar ao mesmo tempo.

pub mod autostart;
pub mod db;
pub mod git;
pub mod i18n;
pub mod paths;
pub mod remote;
pub mod service;
pub mod store;
