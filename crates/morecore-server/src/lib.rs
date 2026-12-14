//! MoreCore server: configuration, player login (direct, Velocity, BungeeCord), the network layer
//! and the game loop.

pub mod auth;
pub mod config;
pub mod game;
pub mod net;
pub mod offline_nether_batch;
pub mod paper_preflight;
pub mod plugin_block_data;
pub mod plugin_block_place;
pub mod plugin_block_view;
pub mod plugin_coordination;
pub mod plugin_event_interest;
pub mod plugin_gate;
pub mod plugin_host_scope;
pub mod plugin_parking;
pub mod plugin_preflight;
pub mod profile;
