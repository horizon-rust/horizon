//! A clean-room implementation of the Minecraft 1.12.2 and Forge 1.12 wire
//! handshake. These packet formats must not be mixed with the 26.3 protocol.
use crate::buf::{Reader, Writer};

pub const GAME_VERSION: &str = "1.12.2";
pub const PROTOCOL_VERSION: i32 = 340;
pub const FORGE_HANDSHAKE_PROTOCOL: u8 = 2;
pub const FORGE_CHANNEL: &str = "FML|HS";
pub const FORGE_CHANNEL_REGISTER: &str = "REGISTER";
pub const FORGE_HOST_MARKER: &str = "\0FML\0";
const MAX_MODS: usize = 4096;
const MAX_MOD_ID_CHARS: usize = 256;
const MAX_MOD_VERSION_CHARS: usize = 1024;
const MAX_ENCRYPTION_FIELD: usize = 1024 * 1024;
const MAX_PLUGIN_MESSAGE: usize = 0x7f_ffff;
const MAX_MULTIPART_MESSAGE: usize = 64 * 1024 * 1024;
const MAX_REGISTRY_ENTRIES: usize = 1_000_000;
const MAX_FORGE_STRING_BYTES: usize = 0x1f_ffff;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Intent {
    Status = 1,
    Login = 2,
}

impl TryFrom<i32> for Intent {
    type Error = crate::Error;

    fn try_from(value: i32) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::Status),
            2 => Ok(Self::Login),
            _ => Err(crate::Error::new(format!(
                "unsupported 1.12.2 handshake intent {value}"
            ))),
        }
    }
}

/// Serverbound 0x00 handshake body, including the packet id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Handshake {
    pub protocol: i32,
    pub host: String,
    pub port: u16,
    pub intent: Intent,
}

impl Handshake {
    pub fn for_server(host: &str, port: u16, intent: Intent, forge: bool) -> Self {
        let mut host = host.to_owned();
        if forge && !host.ends_with(FORGE_HOST_MARKER) {
            host.push_str(FORGE_HOST_MARKER);
        }
        Self {
            protocol: PROTOCOL_VERSION,
            host,
            port,
            intent,
        }
    }

    pub fn encode_body(&self) -> Vec<u8> {
        let mut out = Writer::new();
        out.varint(0); // Handshake packet id in protocol 340.
        out.varint(self.protocol);
        out.string(&self.host);
        out.u16(self.port);
        out.varint(self.intent as i32);
        out.data
    }

    pub fn decode_body(body: &[u8]) -> crate::Result<Self> {
        let mut input = Reader::new(body);
        let id = input.varint()?;
        if id != 0 {
            return Err(crate::Error::new(format!(
                "expected 1.12.2 handshake packet 0, got {id}"
            )));
        }
        let packet = Self {
            protocol: input.varint()?,
            host: input.string(255)?,
            port: input.u16()?,
            intent: input.varint()?.try_into()?,
        };
        if input.remaining() != 0 {
            return Err(crate::Error::new(format!(
                "1.12.2 handshake has {} trailing bytes",
                input.remaining()
            )));
        }
        Ok(packet)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModVersion {
    pub id: String,
    pub version: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistryData {
    pub has_more: bool,
    pub name: String,
    pub ids: Vec<(String, i32)>,
    pub dummied: Vec<String>,
    pub overrides: Vec<(String, String)>,
}

/// A message carried on Forge's legacy `FML|HS` plugin channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForgeHandshake {
    ServerHello { dimension: i32 },
    ClientHello,
    ModList(Vec<ModVersion>),
    RegistryData(RegistryData),
    Acknowledgement { phase: u8 },
    Reset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ForgeClientPhase {
    ServerHello,
    ServerModList,
    RegistryData,
    ServerAck3,
    ServerAck4,
    Complete,
}

/// Progress from one server message in Forge's FML handshake. Registry data is
/// surfaced to the game layer; this protocol crate does not mutate registries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ForgeHandshakeProgress {
    pub outbound: Vec<ForgeHandshake>,
    pub server_mods: Option<Vec<ModVersion>>,
    pub registry: Option<RegistryData>,
    pub complete: bool,
}

/// Client side of Forge 1.12's server login handshake.
pub struct ForgeClientHandshake {
    phase: ForgeClientPhase,
    local_mods: Vec<ModVersion>,
    registry_count: usize,
}

impl ForgeClientHandshake {
    pub fn new(local_mods: Vec<ModVersion>) -> crate::Result<Self> {
        if local_mods.len() > MAX_MODS {
            return Err(crate::Error::new("Forge local mod list is too large"));
        }
        // Validate bounds with the real wire codec before this state can emit it.
        ForgeHandshake::ModList(local_mods.clone()).encode()?;
        Ok(Self {
            phase: ForgeClientPhase::ServerHello,
            local_mods,
            registry_count: 0,
        })
    }

    pub fn receive(&mut self, message: ForgeHandshake) -> crate::Result<ForgeHandshakeProgress> {
        let mut progress = ForgeHandshakeProgress::default();
        match (self.phase, message) {
            (ForgeClientPhase::ServerHello, ForgeHandshake::ServerHello { .. }) => {
                self.phase = ForgeClientPhase::ServerModList;
                progress.outbound.push(ForgeHandshake::ClientHello);
                progress
                    .outbound
                    .push(ForgeHandshake::ModList(self.local_mods.clone()));
            }
            (ForgeClientPhase::ServerModList, ForgeHandshake::ModList(mods)) => {
                self.phase = ForgeClientPhase::RegistryData;
                progress.server_mods = Some(mods);
                progress
                    .outbound
                    .push(ForgeHandshake::Acknowledgement { phase: 2 });
            }
            (ForgeClientPhase::RegistryData, ForgeHandshake::RegistryData(registry)) => {
                self.registry_count += 1;
                let more = registry.has_more;
                progress.registry = Some(registry);
                if !more {
                    self.phase = ForgeClientPhase::ServerAck3;
                    progress
                        .outbound
                        .push(ForgeHandshake::Acknowledgement { phase: 3 });
                }
            }
            (ForgeClientPhase::ServerAck3, ForgeHandshake::Acknowledgement { phase: 3 }) => {
                self.phase = ForgeClientPhase::ServerAck4;
                progress
                    .outbound
                    .push(ForgeHandshake::Acknowledgement { phase: 4 });
            }
            (ForgeClientPhase::ServerAck4, ForgeHandshake::Acknowledgement { phase: 4 }) => {
                self.phase = ForgeClientPhase::Complete;
                progress
                    .outbound
                    .push(ForgeHandshake::Acknowledgement { phase: 5 });
                progress.complete = true;
            }
            (phase, ForgeHandshake::Reset) if phase != ForgeClientPhase::Complete => {
                self.phase = ForgeClientPhase::ServerHello;
                self.registry_count = 0;
            }
            (ForgeClientPhase::Complete, _) => {
                return Err(crate::Error::new(
                    "received a Forge handshake message after completion",
                ));
            }
            (phase, message) => {
                return Err(crate::Error::new(format!(
                    "unexpected Forge handshake message {message:?} in phase {phase:?}"
                )));
            }
        }
        Ok(progress)
    }

    pub fn is_complete(&self) -> bool {
        self.phase == ForgeClientPhase::Complete
    }

    pub fn registry_count(&self) -> usize {
        self.registry_count
    }
}

impl ForgeHandshake {
    /// Encode the channel payload. The caller wraps this in a 1.12.2 plugin
    /// message packet for `FML|HS`.
    pub fn encode(&self) -> crate::Result<Vec<u8>> {
        let mut out = Writer::new();
        match self {
            Self::ServerHello { dimension } => {
                out.u8(0);
                out.u8(FORGE_HANDSHAKE_PROTOCOL);
                out.i32(*dimension);
            }
            Self::ClientHello => {
                out.u8(1);
                out.u8(FORGE_HANDSHAKE_PROTOCOL);
            }
            Self::ModList(mods) => {
                if mods.len() > MAX_MODS {
                    return Err(crate::Error::new(format!(
                        "Forge mod list has {} entries; maximum is {MAX_MODS}",
                        mods.len()
                    )));
                }
                out.u8(2);
                out.varint(mods.len() as i32);
                for item in mods {
                    if item.id.encode_utf16().count() > MAX_MOD_ID_CHARS
                        || item.version.encode_utf16().count() > MAX_MOD_VERSION_CHARS
                    {
                        return Err(crate::Error::new("Forge mod id or version is too long"));
                    }
                    out.string(&item.id);
                    out.string(&item.version);
                }
            }
            Self::RegistryData(registry) => {
                validate_registry_data(registry)?;
                out.u8(3);
                out.bool(registry.has_more);
                write_forge_string(&mut out, &registry.name)?;
                write_forge_count(&mut out, registry.ids.len())?;
                for (name, id) in &registry.ids {
                    write_forge_string(&mut out, name)?;
                    write_forge_varint(&mut out, *id)?;
                }
                write_forge_count(&mut out, registry.dummied.len())?;
                for name in &registry.dummied {
                    write_forge_string(&mut out, name)?;
                }
                write_forge_count(&mut out, registry.overrides.len())?;
                for (name, target) in &registry.overrides {
                    write_forge_string(&mut out, name)?;
                    write_forge_string(&mut out, target)?;
                }
                if out.data.len() > MAX_MULTIPART_MESSAGE {
                    return Err(crate::Error::new("Forge registry snapshot exceeds 64 MiB"));
                }
            }
            Self::Acknowledgement { phase } => {
                out.u8(0xff);
                out.u8(*phase);
            }
            Self::Reset => out.u8(0xfe),
        }
        Ok(out.data)
    }

    pub fn decode(payload: &[u8]) -> crate::Result<Self> {
        let mut input = Reader::new(payload);
        let message = match input.u8()? {
            0 => {
                let protocol = input.u8()?;
                if protocol == 0 || protocol > FORGE_HANDSHAKE_PROTOCOL {
                    return Err(crate::Error::new(format!(
                        "unsupported Forge handshake protocol {protocol}"
                    )));
                }
                let dimension = if protocol > 1 { input.i32()? } else { 0 };
                Self::ServerHello { dimension }
            }
            1 => {
                let protocol = input.u8()?;
                if protocol != FORGE_HANDSHAKE_PROTOCOL {
                    return Err(crate::Error::new(format!(
                        "unsupported Forge handshake protocol {protocol}"
                    )));
                }
                Self::ClientHello
            }
            2 => {
                let count = input.count(MAX_MODS)?;
                let mut mods = Vec::with_capacity(input.initial_capacity(count));
                for _ in 0..count {
                    mods.push(ModVersion {
                        id: input.string(MAX_MOD_ID_CHARS)?,
                        version: input.string(MAX_MOD_VERSION_CHARS)?,
                    });
                }
                Self::ModList(mods)
            }
            3 => {
                let has_more = input.bool()?;
                let name = read_forge_string(&mut input)?;
                let id_count = read_forge_count(&mut input)?;
                let mut ids = Vec::with_capacity(input.initial_capacity(id_count));
                for _ in 0..id_count {
                    ids.push((
                        read_forge_string(&mut input)?,
                        read_forge_varint(&mut input)?,
                    ));
                }
                let dummy_count = read_forge_count(&mut input)?;
                let mut dummied = Vec::with_capacity(input.initial_capacity(dummy_count));
                for _ in 0..dummy_count {
                    dummied.push(read_forge_string(&mut input)?);
                }
                let override_count = read_forge_count(&mut input)?;
                let mut overrides = Vec::with_capacity(input.initial_capacity(override_count));
                for _ in 0..override_count {
                    overrides.push((
                        read_forge_string(&mut input)?,
                        read_forge_string(&mut input)?,
                    ));
                }
                let registry = RegistryData {
                    has_more,
                    name,
                    ids,
                    dummied,
                    overrides,
                };
                validate_registry_data(&registry)?;
                Self::RegistryData(registry)
            }
            0xff => Self::Acknowledgement { phase: input.u8()? },
            0xfe => Self::Reset,
            discriminator => {
                return Err(crate::Error::new(format!(
                    "unknown Forge handshake discriminator {discriminator}"
                )));
            }
        };
        if input.remaining() != 0 {
            return Err(crate::Error::new(format!(
                "Forge handshake message has {} trailing bytes",
                input.remaining()
            )));
        }
        Ok(message)
    }
}

fn validate_registry_data(data: &RegistryData) -> crate::Result<()> {
    if data.name.is_empty()
        || data.name.len() > 32767
        || data.ids.len() > MAX_REGISTRY_ENTRIES
        || data.dummied.len() > MAX_REGISTRY_ENTRIES
        || data.overrides.len() > MAX_REGISTRY_ENTRIES
    {
        return Err(crate::Error::new("invalid Forge registry snapshot bounds"));
    }
    for (name, id) in &data.ids {
        if name.is_empty() || name.len() > 32767 || *id < 0 || *id as usize > MAX_FORGE_STRING_BYTES
        {
            return Err(crate::Error::new("invalid Forge registry id entry"));
        }
    }
    if data
        .dummied
        .iter()
        .any(|name| name.is_empty() || name.len() > 32767)
        || data.overrides.iter().any(|(name, target)| {
            name.is_empty() || target.is_empty() || name.len() > 32767 || target.len() > 32767
        })
    {
        return Err(crate::Error::new("invalid Forge registry remapping entry"));
    }
    Ok(())
}

fn write_forge_count(out: &mut Writer, count: usize) -> crate::Result<()> {
    if count > MAX_REGISTRY_ENTRIES {
        return Err(crate::Error::new("Forge registry entry count is too large"));
    }
    write_forge_varint(out, count as i32)
}

fn read_forge_count(input: &mut Reader<'_>) -> crate::Result<usize> {
    let count = read_forge_varint(input)?;
    let count = usize::try_from(count)
        .map_err(|_| crate::Error::new("negative Forge registry entry count"))?;
    if count > MAX_REGISTRY_ENTRIES {
        return Err(crate::Error::new("Forge registry entry count is too large"));
    }
    Ok(count)
}

fn write_forge_varint(out: &mut Writer, value: i32) -> crate::Result<()> {
    if !(0..=MAX_FORGE_STRING_BYTES as i32).contains(&value) {
        return Err(crate::Error::new("Forge 3-byte VarInt is out of range"));
    }
    out.varint(value);
    Ok(())
}

fn read_forge_varint(input: &mut Reader<'_>) -> crate::Result<i32> {
    let mut value = 0u32;
    for index in 0..3 {
        let byte = input.u8()?;
        value |= u32::from(byte & 0x7f) << (index * 7);
        if byte & 0x80 == 0 {
            return Ok(value as i32);
        }
    }
    Err(crate::Error::new("Forge 3-byte VarInt is too big"))
}

fn write_forge_string(out: &mut Writer, value: &str) -> crate::Result<()> {
    if value.len() > MAX_FORGE_STRING_BYTES {
        return Err(crate::Error::new("Forge UTF-8 string is too long"));
    }
    write_forge_varint(out, value.len() as i32)?;
    out.bytes(value.as_bytes());
    Ok(())
}

fn read_forge_string(input: &mut Reader<'_>) -> crate::Result<String> {
    let len = usize::try_from(read_forge_varint(input)?).expect("nonnegative validated");
    if len > 32767 {
        return Err(crate::Error::new("Forge registry string is too long"));
    }
    let bytes = input.bytes(len)?;
    String::from_utf8(bytes.to_vec()).map_err(|_| crate::Error::new("Forge string is not UTF-8"))
}

/// Clientbound packets in the 1.12.2 login state. Bodies include their
/// VarInt packet id, but not the outer length/compression frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoginClientbound {
    Disconnect {
        reason_json: String,
    },
    EncryptionRequest {
        server_id: String,
        public_key: Vec<u8>,
        verify_token: Vec<u8>,
    },
    Success {
        uuid: String,
        username: String,
    },
    SetCompression {
        threshold: i32,
    },
}

impl LoginClientbound {
    pub fn encode_body(&self) -> crate::Result<Vec<u8>> {
        let mut out = Writer::new();
        match self {
            Self::Disconnect { reason_json } => {
                out.varint(0);
                out.string(reason_json);
            }
            Self::EncryptionRequest {
                server_id,
                public_key,
                verify_token,
            } => {
                if server_id.encode_utf16().count() > 20 {
                    return Err(crate::Error::new(
                        "1.12.2 server id is longer than 20 chars",
                    ));
                }
                out.varint(1);
                out.string(server_id);
                out.byte_array(public_key);
                out.byte_array(verify_token);
            }
            Self::Success { uuid, username } => {
                if uuid.encode_utf16().count() > 36 || username.encode_utf16().count() > 16 {
                    return Err(crate::Error::new("1.12.2 login profile field is too long"));
                }
                out.varint(2);
                out.string(uuid);
                out.string(username);
            }
            Self::SetCompression { threshold } => {
                if *threshold < 0 {
                    return Err(crate::Error::new("negative 1.12.2 compression threshold"));
                }
                out.varint(3);
                out.varint(*threshold);
            }
        }
        Ok(out.data)
    }

    pub fn decode_body(body: &[u8]) -> crate::Result<Self> {
        let mut input = Reader::new(body);
        let packet = match input.varint()? {
            0 => Self::Disconnect {
                reason_json: input.string(32767)?,
            },
            1 => Self::EncryptionRequest {
                server_id: input.string(20)?,
                public_key: input.byte_array(MAX_ENCRYPTION_FIELD)?,
                verify_token: input.byte_array(MAX_ENCRYPTION_FIELD)?,
            },
            2 => Self::Success {
                uuid: input.string(36)?,
                username: input.string(16)?,
            },
            3 => {
                let threshold = input.varint()?;
                if threshold < 0 {
                    return Err(crate::Error::new("negative 1.12.2 compression threshold"));
                }
                Self::SetCompression { threshold }
            }
            id => {
                return Err(crate::Error::new(format!(
                    "unknown 1.12.2 login packet {id}"
                )));
            }
        };
        if input.remaining() != 0 {
            return Err(crate::Error::new(format!(
                "1.12.2 clientbound login packet has {} trailing bytes",
                input.remaining()
            )));
        }
        Ok(packet)
    }
}

/// Serverbound packets in the 1.12.2 login state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoginServerbound {
    Start {
        username: String,
    },
    EncryptionResponse {
        shared_secret: Vec<u8>,
        verify_token: Vec<u8>,
    },
}

impl LoginServerbound {
    pub fn encode_body(&self) -> crate::Result<Vec<u8>> {
        let mut out = Writer::new();
        match self {
            Self::Start { username } => {
                if username.encode_utf16().count() > 16 {
                    return Err(crate::Error::new("1.12.2 username is longer than 16 chars"));
                }
                out.varint(0);
                out.string(username);
            }
            Self::EncryptionResponse {
                shared_secret,
                verify_token,
            } => {
                out.varint(1);
                out.byte_array(shared_secret);
                out.byte_array(verify_token);
            }
        }
        Ok(out.data)
    }

    pub fn decode_body(body: &[u8]) -> crate::Result<Self> {
        let mut input = Reader::new(body);
        let packet = match input.varint()? {
            0 => Self::Start {
                username: input.string(16)?,
            },
            1 => Self::EncryptionResponse {
                shared_secret: input.byte_array(MAX_ENCRYPTION_FIELD)?,
                verify_token: input.byte_array(MAX_ENCRYPTION_FIELD)?,
            },
            id => {
                return Err(crate::Error::new(format!(
                    "unknown 1.12.2 login packet {id}"
                )));
            }
        };
        if input.remaining() != 0 {
            return Err(crate::Error::new(format!(
                "1.12.2 serverbound login packet has {} trailing bytes",
                input.remaining()
            )));
        }
        Ok(packet)
    }
}

/// The play-state custom payload packet. The 1.12.2 serverbound packet uses
/// the enclosing packet length for its payload; Forge's clientbound patch
/// inserts a VarShort payload length after the channel name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginMessage {
    pub channel: String,
    pub data: Vec<u8>,
}

impl PluginMessage {
    pub const CLIENTBOUND_ID: i32 = 0x18;
    pub const SERVERBOUND_ID: i32 = 0x09;

    pub fn encode_serverbound(&self) -> crate::Result<Vec<u8>> {
        validate_plugin_message(self)?;
        let mut out = Writer::new();
        out.varint(Self::SERVERBOUND_ID);
        out.string(&self.channel);
        out.bytes(&self.data);
        Ok(out.data)
    }

    pub fn decode_serverbound(body: &[u8]) -> crate::Result<Self> {
        let mut input = Reader::new(body);
        expect_packet_id(
            &mut input,
            Self::SERVERBOUND_ID,
            "serverbound plugin message",
        )?;
        let packet = Self {
            channel: input.string(20)?,
            data: input.rest().to_vec(),
        };
        validate_plugin_message(&packet)?;
        Ok(packet)
    }

    /// Encode the Forge 1.12.2 patched clientbound custom-payload packet.
    pub fn encode_clientbound(&self) -> crate::Result<Vec<u8>> {
        validate_plugin_message(self)?;
        let mut out = Writer::new();
        out.varint(Self::CLIENTBOUND_ID);
        out.string(&self.channel);
        write_varshort(&mut out, self.data.len())?;
        out.bytes(&self.data);
        Ok(out.data)
    }

    pub fn decode_clientbound(body: &[u8]) -> crate::Result<Self> {
        let mut input = Reader::new(body);
        expect_packet_id(
            &mut input,
            Self::CLIENTBOUND_ID,
            "clientbound plugin message",
        )?;
        let channel = input.string(20)?;
        let payload_length = read_varshort(&mut input)?;
        if payload_length > MAX_PLUGIN_MESSAGE {
            return Err(crate::Error::new(format!(
                "1.12.2 plugin payload is {payload_length} bytes; maximum is {MAX_PLUGIN_MESSAGE}"
            )));
        }
        let data = input.bytes(payload_length)?.to_vec();
        if input.remaining() != 0 {
            return Err(crate::Error::new(format!(
                "1.12.2 clientbound plugin packet has {} trailing bytes",
                input.remaining()
            )));
        }
        let packet = Self { channel, data };
        validate_plugin_message(&packet)?;
        Ok(packet)
    }
}

fn validate_plugin_message(packet: &PluginMessage) -> crate::Result<()> {
    if packet.channel.encode_utf16().count() > 20 {
        return Err(crate::Error::new(
            "1.12.2 plugin channel is longer than 20 chars",
        ));
    }
    if packet.data.len() > MAX_PLUGIN_MESSAGE {
        return Err(crate::Error::new(format!(
            "1.12.2 plugin payload is {} bytes; maximum is {MAX_PLUGIN_MESSAGE}",
            packet.data.len()
        )));
    }
    Ok(())
}

fn expect_packet_id(input: &mut Reader<'_>, expected: i32, name: &str) -> crate::Result<()> {
    let id = input.varint()?;
    if id == expected {
        Ok(())
    } else {
        Err(crate::Error::new(format!(
            "expected 1.12.2 {name} packet {expected:#x}, got {id:#x}"
        )))
    }
}

/// Forge's extended unsigned short: 15 low bits, followed by an optional
/// high byte when bit 15 is set.
pub fn read_varshort(input: &mut Reader<'_>) -> crate::Result<usize> {
    let low = input.u16()?;
    if low & 0x8000 == 0 {
        Ok(usize::from(low))
    } else {
        let high = input.u8()?;
        Ok((usize::from(high) << 15) | usize::from(low & 0x7fff))
    }
}

pub fn write_varshort(output: &mut Writer, value: usize) -> crate::Result<()> {
    const MAX: usize = 0x7f_ffff;
    if value > MAX {
        return Err(crate::Error::new(format!(
            "VarShort value {value} exceeds {MAX}"
        )));
    }
    let high = value >> 15;
    let low = (value & 0x7fff) as u16;
    output.u16(if high == 0 { low } else { low | 0x8000 });
    if high != 0 {
        output.u8(high as u8);
    }
    Ok(())
}

/// Encode/decode the legacy `REGISTER` channel list. Forge separates channel
/// names with NUL bytes in UTF-8, without a count or terminator.
pub fn encode_registered_channels(channels: &[String]) -> crate::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    for (index, channel) in channels.iter().enumerate() {
        if channel.is_empty()
            || channel.as_bytes().contains(&0)
            || channel.encode_utf16().count() > 20
        {
            return Err(crate::Error::new(format!(
                "invalid legacy plugin channel {channel:?}"
            )));
        }
        if index != 0 {
            bytes.push(0);
        }
        bytes.extend_from_slice(channel.as_bytes());
    }
    if bytes.len() > MAX_PLUGIN_MESSAGE {
        return Err(crate::Error::new("REGISTER channel list is too large"));
    }
    Ok(bytes)
}

pub fn decode_registered_channels(payload: &[u8]) -> crate::Result<Vec<String>> {
    if payload.len() > MAX_PLUGIN_MESSAGE {
        return Err(crate::Error::new("REGISTER channel list is too large"));
    }
    if payload.is_empty() {
        return Ok(Vec::new());
    }
    payload
        .split(|byte| *byte == 0)
        .map(|part| {
            let channel = std::str::from_utf8(part)
                .map_err(|_| crate::Error::new("REGISTER channel is not UTF-8"))?;
            if channel.is_empty() || channel.encode_utf16().count() > 20 {
                return Err(crate::Error::new(format!(
                    "invalid legacy plugin channel {channel:?}"
                )));
            }
            Ok(channel.to_owned())
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MultipartStart {
    pub channel: String,
    pub part_count: u8,
    pub total_length: usize,
}

impl MultipartStart {
    pub fn decode(payload: &[u8]) -> crate::Result<Self> {
        let mut input = Reader::new(payload);
        let start = Self {
            channel: input.string(20)?,
            part_count: input.u8()?,
            total_length: usize::try_from(input.i32()?)
                .map_err(|_| crate::Error::new("negative Forge multipart length"))?,
        };
        if input.remaining() != 0 {
            return Err(crate::Error::new(format!(
                "Forge multipart preamble has {} trailing bytes",
                input.remaining()
            )));
        }
        if start.channel.is_empty() || start.part_count == 0 || start.total_length == 0 {
            return Err(crate::Error::new("invalid Forge multipart preamble"));
        }
        if start.total_length > MAX_MULTIPART_MESSAGE {
            return Err(crate::Error::new(format!(
                "Forge multipart payload is {} bytes; maximum is {MAX_MULTIPART_MESSAGE}",
                start.total_length
            )));
        }
        Ok(start)
    }
}

/// Reassembles the ordered continuation packets that follow an `FML|MP`
/// preamble. The caller dispatches the completed payload to its named channel.
pub struct MultipartAssembler {
    start: MultipartStart,
    next_part: u8,
    data: Vec<u8>,
}

impl MultipartAssembler {
    pub fn new(start: MultipartStart) -> crate::Result<Self> {
        if start.channel.is_empty()
            || start.part_count == 0
            || start.total_length == 0
            || start.total_length > MAX_MULTIPART_MESSAGE
        {
            return Err(crate::Error::new("invalid Forge multipart bounds"));
        }
        Ok(Self {
            data: Vec::with_capacity(start.total_length),
            start,
            next_part: 0,
        })
    }

    pub fn push(&mut self, payload: &[u8]) -> crate::Result<Option<(String, Vec<u8>)>> {
        if self.next_part >= self.start.part_count {
            return Err(crate::Error::new(
                "received a Forge multipart continuation after completion",
            ));
        }
        let Some((&index, chunk)) = payload.split_first() else {
            return Err(crate::Error::new("empty Forge multipart continuation"));
        };
        if index != self.next_part {
            return Err(crate::Error::new(format!(
                "Forge multipart expected part {}, got {index}",
                self.next_part
            )));
        }
        if self.data.len().saturating_add(chunk.len()) > self.start.total_length {
            return Err(crate::Error::new(
                "Forge multipart exceeds announced length",
            ));
        }
        self.data.extend_from_slice(chunk);
        self.next_part += 1;
        if self.next_part == self.start.part_count {
            if self.data.len() != self.start.total_length {
                return Err(crate::Error::new(format!(
                    "Forge multipart ended at {} bytes; expected {}",
                    self.data.len(),
                    self.start.total_length
                )));
            }
            return Ok(Some((
                self.start.channel.clone(),
                std::mem::take(&mut self.data),
            )));
        }
        Ok(None)
    }

    pub fn remaining_parts(&self) -> u8 {
        self.start.part_count - self.next_part
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forge_handshake_uses_legacy_protocol_and_address_marker() {
        let packet = Handshake::for_server("localhost", 25565, Intent::Login, true);
        assert_eq!(packet.protocol, 340);
        assert_eq!(packet.host, "localhost\0FML\0");
        assert_eq!(
            Handshake::decode_body(&packet.encode_body()).unwrap(),
            packet
        );
    }

    #[test]
    fn vanilla_legacy_handshake_does_not_add_forge_marker() {
        let packet = Handshake::for_server("localhost", 25565, Intent::Status, false);
        assert_eq!(packet.host, "localhost");
        assert_eq!(
            Handshake::decode_body(&packet.encode_body()).unwrap(),
            packet
        );
    }

    #[test]
    fn forge_handshake_messages_round_trip() {
        let messages = [
            ForgeHandshake::ServerHello { dimension: -1 },
            ForgeHandshake::ClientHello,
            ForgeHandshake::ModList(vec![ModVersion {
                id: "gregtech".into(),
                version: "1.12.2-2.8.10".into(),
            }]),
            ForgeHandshake::Acknowledgement { phase: 3 },
            ForgeHandshake::Reset,
        ];
        for message in messages {
            assert_eq!(
                ForgeHandshake::decode(&message.encode().unwrap()).unwrap(),
                message
            );
        }
    }

    #[test]
    fn forge_registry_snapshot_round_trips_all_sections() {
        let message = ForgeHandshake::RegistryData(RegistryData {
            has_more: true,
            name: "minecraft:blocks".into(),
            ids: vec![
                ("minecraft:stone".into(), 1),
                ("gregtech:machine".into(), 4096),
            ],
            dummied: vec!["oldmod:removed_block".into()],
            overrides: vec![("oldmod:old_name".into(), "newmod:new_name".into())],
        });
        let wire = message.encode().unwrap();
        assert_eq!(wire[0], 3);
        assert_eq!(ForgeHandshake::decode(&wire).unwrap(), message);
    }

    #[test]
    fn forge_registry_snapshot_rejects_unbounded_counts_and_ids() {
        // discriminator, hasMore, registry name length+name, then an
        // out-of-range three-byte count (2^21).
        assert!(ForgeHandshake::decode(&[3, 0, 1, b'x', 0x80, 0x80, 0x80, 0x01]).is_err());
        let invalid = ForgeHandshake::RegistryData(RegistryData {
            has_more: false,
            name: "minecraft:blocks".into(),
            ids: vec![("minecraft:stone".into(), -1)],
            dummied: Vec::new(),
            overrides: Vec::new(),
        });
        assert!(invalid.encode().is_err());
    }

    #[test]
    fn forge_client_handshake_enforces_server_phase_order() {
        let local_mods = vec![ModVersion {
            id: "fml".into(),
            version: "8.0.99.99".into(),
        }];
        let mut client = ForgeClientHandshake::new(local_mods.clone()).unwrap();

        let hello = client
            .receive(ForgeHandshake::ServerHello { dimension: 0 })
            .unwrap();
        assert_eq!(
            hello.outbound,
            [
                ForgeHandshake::ClientHello,
                ForgeHandshake::ModList(local_mods)
            ]
        );
        let mods = vec![ModVersion {
            id: "gregtech".into(),
            version: "2.8.10".into(),
        }];
        let server_mods = client
            .receive(ForgeHandshake::ModList(mods.clone()))
            .unwrap();
        assert_eq!(server_mods.server_mods, Some(mods));
        assert_eq!(
            server_mods.outbound,
            [ForgeHandshake::Acknowledgement { phase: 2 }]
        );

        let registry = RegistryData {
            has_more: true,
            name: "minecraft:blocks".into(),
            ids: Vec::new(),
            dummied: Vec::new(),
            overrides: Vec::new(),
        };
        assert_eq!(
            client
                .receive(ForgeHandshake::RegistryData(registry.clone()))
                .unwrap()
                .registry,
            Some(registry)
        );
        let final_registry = RegistryData {
            has_more: false,
            name: "minecraft:items".into(),
            ids: Vec::new(),
            dummied: Vec::new(),
            overrides: Vec::new(),
        };
        let final_snapshot = client
            .receive(ForgeHandshake::RegistryData(final_registry))
            .unwrap();
        assert_eq!(
            final_snapshot.outbound,
            [ForgeHandshake::Acknowledgement { phase: 3 }]
        );
        assert_eq!(client.registry_count(), 2);

        assert_eq!(
            client
                .receive(ForgeHandshake::Acknowledgement { phase: 3 })
                .unwrap()
                .outbound,
            [ForgeHandshake::Acknowledgement { phase: 4 }]
        );
        let complete = client
            .receive(ForgeHandshake::Acknowledgement { phase: 4 })
            .unwrap();
        assert!(complete.complete);
        assert_eq!(
            complete.outbound,
            [ForgeHandshake::Acknowledgement { phase: 5 }]
        );
        assert!(client.is_complete());
    }

    #[test]
    fn forge_client_handshake_rejects_out_of_order_messages() {
        let mut client = ForgeClientHandshake::new(Vec::new()).unwrap();
        assert!(
            client
                .receive(ForgeHandshake::Acknowledgement { phase: 2 })
                .is_err()
        );
        assert!(
            client
                .receive(ForgeHandshake::ServerHello { dimension: 0 })
                .is_ok()
        );
        assert!(
            client
                .receive(ForgeHandshake::RegistryData(RegistryData {
                    has_more: false,
                    name: "minecraft:items".into(),
                    ids: Vec::new(),
                    dummied: Vec::new(),
                    overrides: Vec::new(),
                }))
                .is_err()
        );
    }

    #[test]
    fn legacy_decoders_reject_wrong_protocol_shapes() {
        assert!(Handshake::decode_body(&[1]).is_err());
        assert!(Handshake::decode_body(&[0, 0, 0]).is_err());
        assert!(ForgeHandshake::decode(&[1, 1]).is_err());
        assert!(ForgeHandshake::decode(&[3]).is_err());
    }

    #[test]
    fn login_start_matches_protocol_340_wire_shape() {
        let packet = LoginServerbound::Start {
            username: "Alex".into(),
        };
        let body = packet.encode_body().unwrap();
        assert_eq!(body, [0, 4, b'A', b'l', b'e', b'x']);
        assert_eq!(LoginServerbound::decode_body(&body).unwrap(), packet);
    }

    #[test]
    fn legacy_login_packets_round_trip() {
        let clientbound = [
            LoginClientbound::Disconnect {
                reason_json: r#"{"text":"bye"}"#.into(),
            },
            LoginClientbound::EncryptionRequest {
                server_id: String::new(),
                public_key: vec![1, 2, 3],
                verify_token: vec![4, 5],
            },
            LoginClientbound::Success {
                uuid: "00000000-0000-0000-0000-000000000000".into(),
                username: "Alex".into(),
            },
            LoginClientbound::SetCompression { threshold: 256 },
        ];
        for packet in clientbound {
            assert_eq!(
                LoginClientbound::decode_body(&packet.encode_body().unwrap()).unwrap(),
                packet
            );
        }
        let response = LoginServerbound::EncryptionResponse {
            shared_secret: vec![7; 16],
            verify_token: vec![8; 4],
        };
        assert_eq!(
            LoginServerbound::decode_body(&response.encode_body().unwrap()).unwrap(),
            response
        );
    }

    #[test]
    fn login_codecs_reject_unknown_ids_and_invalid_lengths() {
        assert!(LoginClientbound::decode_body(&[4]).is_err());
        assert!(LoginServerbound::decode_body(&[2]).is_err());
        assert!(LoginClientbound::decode_body(&[3, 0xff, 0xff, 0xff, 0xff, 0x0f]).is_err());
        assert!(
            LoginServerbound::Start {
                username: "x".repeat(17)
            }
            .encode_body()
            .is_err()
        );
    }

    #[test]
    fn varshort_covers_legacy_payload_length_boundaries() {
        for value in [0, 1, 0x7fff, 0x8000, 0x123456, 0x7f_ffff] {
            let mut out = Writer::new();
            write_varshort(&mut out, value).unwrap();
            assert_eq!(read_varshort(&mut Reader::new(&out.data)).unwrap(), value);
        }
        assert!(write_varshort(&mut Writer::new(), 0x80_0000).is_err());
    }

    #[test]
    fn play_plugin_payloads_round_trip_with_directional_layouts() {
        let message = PluginMessage {
            channel: "FML|HS".into(),
            data: vec![0, 2, 0xff],
        };
        assert_eq!(
            PluginMessage::decode_serverbound(&message.encode_serverbound().unwrap()).unwrap(),
            message
        );
        assert_eq!(
            PluginMessage::decode_clientbound(&message.encode_clientbound().unwrap()).unwrap(),
            message
        );
        assert_eq!(
            message.encode_clientbound().unwrap(),
            [
                0x18, 6, b'F', b'M', b'L', b'|', b'H', b'S', 0, 3, 0, 2, 0xff
            ]
        );
        assert!(PluginMessage::decode_clientbound(&[0x18, 1, b'x', 0x80]).is_err());
    }

    #[test]
    fn forge_channel_registration_round_trips_nul_separated_names() {
        let channels = ["FML|HS", "FML", "FML|MP", "FORGE"]
            .map(str::to_owned)
            .to_vec();
        let bytes = encode_registered_channels(&channels).unwrap();
        assert_eq!(bytes, b"FML|HS\0FML\0FML|MP\0FORGE");
        assert_eq!(decode_registered_channels(&bytes).unwrap(), channels);
        assert!(decode_registered_channels(b"FML\0").is_err());
        assert!(decode_registered_channels(b"bad\xffchannel").is_err());
    }

    #[test]
    fn multipart_assembly_checks_order_and_exact_payload_length() {
        let mut assembler = MultipartAssembler::new(MultipartStart {
            channel: "FML|HS".into(),
            part_count: 2,
            total_length: 5,
        })
        .unwrap();
        assert!(assembler.push(&[1, b'x']).is_err());

        let mut assembler = MultipartAssembler::new(MultipartStart {
            channel: "FML|HS".into(),
            part_count: 2,
            total_length: 5,
        })
        .unwrap();
        assert_eq!(assembler.push(&[0, b'a', b'b']), Ok(None));
        assert_eq!(
            assembler.push(&[1, b'c', b'd', b'e']).unwrap(),
            Some(("FML|HS".into(), b"abcde".to_vec()))
        );
        assert!(assembler.push(&[2]).is_err());
    }
}
