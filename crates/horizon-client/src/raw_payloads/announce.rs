//! A client's `minecraft:register`: the raw channels it receives on, announced after the join
//! so a Paper server sends on them (`Player.sendPluginMessage` skips an unannounced channel).
use super::Local;

/// The channel Bukkit and Paper read a client's plugin-channel registrations from.
pub const REGISTER_CHANNEL: &str = "minecraft:register";
/// `Messenger.MAX_CHANNEL_SIZE`: Paper ends the connection over a longer announced channel.
const CHANNEL_LIMIT: usize = 64;
/// `CraftPlayer.addChannel` refuses the 129th channel and Paper then ends the connection.
const COUNT_LIMIT: usize = 128;

/// The body of `minecraft:register` for the raw channels `local` receives on: the ids, sorted,
/// separated by NUL bytes. `None` when it receives on none, so a client without raw receivers
/// sends nothing. A channel Paper would refuse, longer than 64 bytes or past the 128th, is left
/// out (and logged) rather than ending the connection.
pub fn registration(local: &Local) -> Option<Vec<u8>> {
    let mut announced = Vec::new();
    for channel in local.raw_receiving_channels() {
        if channel.len() > CHANNEL_LIMIT {
            log::warn!(
                "Not announcing raw channel {channel}: plugin channels are at most {CHANNEL_LIMIT} bytes"
            );
        } else if announced.len() == COUNT_LIMIT {
            log::warn!(
                "Not announcing raw channel {channel}: at most {COUNT_LIMIT} channels are announced"
            );
        } else {
            announced.push(channel);
        }
    }
    (!announced.is_empty()).then(|| announced.join("\0").into_bytes())
}
