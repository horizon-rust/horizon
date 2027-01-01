//! Rules shared by gameplay and client systems without depending on the game loop or renderer.
#![forbid(unsafe_code)]

use horizon_client_core::{component_codec, nbt_path, scoreboard, snbt, text};
use horizon_command as command;
use horizon_items::items;

pub mod bed_geometry;
pub mod block_pattern;
pub mod cauldron;
pub mod cushion;
pub mod data_cmd;
pub mod gossip;
pub mod legacy_combat;
pub mod nether_portal;
pub mod pick_item;
pub mod powder_snow;
pub mod raid;
pub mod scoreboard_cmd;
