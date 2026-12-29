//! tokendealer knows what each coding-assistant subscription has left, keeps
//! work and private apart, and hands tasks to the official command-line
//! clients.
//!
//! The library is split along three seams:
//!
//! - **What is true on this machine**: [`config`], [`paths`], [`git`],
//!   [`store`], [`time`].
//! - **What follows from it**: [`profile`] decides which profile a directory or
//!   session belongs to, [`quota`] and [`rank`] decide which pot to use next,
//!   [`dealer`] turns a hook event into a decision, and [`budget`] decides how
//!   fast a pot may be used up.
//! - **How each client is spoken to**: [`clients`] holds one adapter per
//!   client; [`exec`] decides what may be handed to a client and [`process`]
//!   starts it; [`install`] writes its hook files; [`setup`] finds the clients
//!   on a machine and writes a first configuration.
//!
//! Nothing in here talks to a network, and nothing stores the text of a prompt.

pub mod budget;
pub mod cli;
pub mod clients;
pub mod commandline;
pub mod config;
pub mod dealer;
pub mod doctor;
pub mod error;
pub mod exec;
pub mod git;
pub mod glob;
pub mod install;
pub mod offload;
pub mod paths;
pub mod process;
pub mod profile;
pub mod project;
pub mod quota;
pub mod rank;
pub mod render;
pub mod setup;
pub mod store;
pub mod time;

pub use error::{Error, Result};
