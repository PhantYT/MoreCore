//! Configuration state (1.20.2+).

use morecore_data::SyncedRegistry;
use morecore_data::packets::{ConfigurationC2S, ConfigurationS2C};
use morecore_text::Text;
use morecore_types::ProtocolVersion;

use super::{
    ClientInformation, Clientbound, CustomPayloadC2S, KeepAliveC2S, KnownPack, PongC2S, Serverbound,
    write_text,
};
use crate::codec::{MAX_STRING, Reader, Write};
use crate::error::{DecodeError, EncodeError};

/// Plugin message to the client (configuration or play state).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomPayloadS2C<'a> {
    pub channel: &'a str,
    pub data: &'a [u8],
}

impl Clientbound for CustomPayloadS2C<'_> {
    const NAME: &'static str = "custom_payload";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        ConfigurationS2C::CustomPayload.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_string_checked(self.channel, MAX_STRING)?;
        out.write_bytes(self.data);
        Ok(())
    }
}

/// Disconnect during configuration (NBT text).
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigDisconnect {
    pub reason: Text,
}

impl Clientbound for ConfigDisconnect {
    const NAME: &'static str = "config_disconnect";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        ConfigurationS2C::Disconnect.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        write_text(out, &self.reason, v)
    }
}

macro_rules! empty_clientbound {
    ($name:ident, $wire:literal, $variant:ident) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
        pub struct $name;

        impl Clientbound for $name {
            const NAME: &'static str = $wire;

            fn id(&self, v: ProtocolVersion) -> Option<i32> {
                ConfigurationS2C::$variant.id(v)
            }

            fn encode_body(&self, _: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
                Ok(())
            }
        }
    };
}

empty_clientbound!(FinishConfiguration, "finish_configuration", FinishConfiguration);
empty_clientbound!(ResetChat, "reset_chat", ResetChat);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfigKeepAlive {
    pub id: i64,
}

impl Clientbound for ConfigKeepAlive {
    const NAME: &'static str = "keep_alive";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        ConfigurationS2C::KeepAlive.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_i64(self.id);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfigPing {
    pub id: i32,
}

impl Clientbound for ConfigPing {
    const NAME: &'static str = "ping";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        ConfigurationS2C::Ping.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_i32(self.id);
        Ok(())
    }
}

/// Registry Data: all entries of one synced registry, from the generated tables.
#[derive(Clone, Copy, Debug)]
pub struct RegistryData {
    pub registry: &'static SyncedRegistry,
    /// `false` when the client confirmed the `minecraft:core` pack of its version: entries are then
    /// sent without data and the client uses its built-in copy.
    pub include_data: bool,
}

impl Clientbound for RegistryData {
    const NAME: &'static str = "registry_data";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        ConfigurationS2C::RegistryData.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_string(self.registry.id);
        out.write_varint(self.registry.entries.len() as i32);
        for e in self.registry.entries {
            out.write_string(e.key);
            out.write_bool(self.include_data);
            if self.include_data {
                // Nameless network NBT: compound tag type, then the stored compound body.
                out.write_u8(10);
                out.write_bytes(e.nbt_payload());
            }
        }
        Ok(())
    }
}

/// Update Enabled Features.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeatureFlags<'a> {
    pub features: &'a [&'a str],
}

impl Clientbound for FeatureFlags<'_> {
    const NAME: &'static str = "update_enabled_features";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        ConfigurationS2C::FeatureFlags.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_varint(self.features.len() as i32);
        for f in self.features {
            out.write_string(f);
        }
        Ok(())
    }
}

/// Update Tags with a pre-encoded body (`morecore_data::TAGS_PACKET_BODY`).
#[derive(Clone, Copy, Debug)]
pub struct ConfigTags {
    pub body: &'static [u8],
}

impl Clientbound for ConfigTags {
    const NAME: &'static str = "update_tags";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        ConfigurationS2C::Tags.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_bytes(self.body);
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectKnownPacksS2C {
    pub packs: Vec<KnownPack>,
}

fn write_packs(out: &mut Vec<u8>, packs: &[KnownPack]) -> Result<(), EncodeError> {
    out.write_varint(packs.len() as i32);
    for p in packs {
        out.write_string_checked(&p.namespace, MAX_STRING)?;
        out.write_string_checked(&p.id, MAX_STRING)?;
        out.write_string_checked(&p.version, MAX_STRING)?;
    }
    Ok(())
}

impl Clientbound for SelectKnownPacksS2C {
    const NAME: &'static str = "select_known_packs";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        ConfigurationS2C::SelectKnownPacks.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        write_packs(out, &self.packs)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectKnownPacksC2S {
    pub packs: Vec<KnownPack>,
}

impl Serverbound for SelectKnownPacksC2S {
    const NAME: &'static str = "select_known_packs";

    fn decode_body(r: &mut Reader<'_>, _: ProtocolVersion) -> Result<Self, DecodeError> {
        // Vanilla allows at most 64 packs.
        let n = r.len_prefix(64)?;
        let mut packs = Vec::with_capacity(n);
        for _ in 0..n {
            packs.push(KnownPack {
                namespace: r.string(MAX_STRING)?.into_owned(),
                id: r.string(MAX_STRING)?.into_owned(),
                version: r.string(MAX_STRING)?.into_owned(),
            });
        }
        Ok(Self { packs })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourcePackResponse {
    pub uuid: u128,
    /// 0 loaded, 1 declined, 2 failed download, 3 accepted, 4 downloaded, 5 invalid URL,
    /// 6 failed reload, 7 discarded.
    pub result: i32,
}

impl Serverbound for ResourcePackResponse {
    const NAME: &'static str = "resource_pack";

    fn decode_body(r: &mut Reader<'_>, _: ProtocolVersion) -> Result<Self, DecodeError> {
        Ok(Self {
            uuid: r.uuid()?,
            result: r.varint()?,
        })
    }
}

/// Serverbound configuration packets the server acts on; others decode as `Other`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigPacket {
    ClientInformation(ClientInformation),
    CustomPayload(CustomPayloadC2S),
    FinishAck,
    KeepAlive(KeepAliveC2S),
    Pong(PongC2S),
    ResourcePack(ResourcePackResponse),
    SelectKnownPacks(SelectKnownPacksC2S),
    Other(ConfigurationC2S),
}

impl ConfigPacket {
    pub fn decode(version: ProtocolVersion, id: i32, r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let kind = ConfigurationC2S::from_id(version, id).ok_or(DecodeError::UnknownPacket {
            state: "configuration",
            id,
        })?;
        let p = match kind {
            ConfigurationC2S::Settings => {
                Self::ClientInformation(ClientInformation::decode_body(r, version)?)
            }
            ConfigurationC2S::CustomPayload => {
                Self::CustomPayload(CustomPayloadC2S::decode_body(r, version)?)
            }
            ConfigurationC2S::FinishConfiguration => Self::FinishAck,
            ConfigurationC2S::KeepAlive => Self::KeepAlive(KeepAliveC2S::decode_body(r, version)?),
            ConfigurationC2S::Pong => Self::Pong(PongC2S::decode_body(r, version)?),
            ConfigurationC2S::ResourcePackReceive => {
                Self::ResourcePack(ResourcePackResponse::decode_body(r, version)?)
            }
            ConfigurationC2S::SelectKnownPacks => {
                Self::SelectKnownPacks(SelectKnownPacksC2S::decode_body(r, version)?)
            }
            other => {
                r.rest();
                Self::Other(other)
            }
        };
        r.finish()?;
        Ok(p)
    }
}
