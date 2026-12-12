//! Configuration state (1.21.x): brand, feature flags, known packs, registries, tags.

use std::future::Future;
use std::sync::OnceLock;
use std::time::Duration;

use morecore_data::{SYNCED_REGISTRIES, TAGS_PACKET_BODY};
use morecore_protocol::frame::FrameEncoder;
use morecore_protocol::packets::config::{
    ConfigPacket, ConfigTags, CustomPayloadS2C, FeatureFlags, FinishConfiguration, RegistryData,
    SelectKnownPacksS2C,
};
use morecore_protocol::packets::{ClientInformation, KnownPack, encode};
use morecore_protocol::{Reader, Write};
use morecore_types::ProtocolVersion;

use super::conn::{Conn, ConnError};

const STEP_TIMEOUT: Duration = Duration::from_secs(30);
/// Optional configuration packets do not restart this overall deadline.
const CONFIGURATION_TIMEOUT: Duration = Duration::from_secs(60);
pub const BRAND: &str = "MoreCore";

/// What the client told us during configuration.
#[derive(Default)]
pub struct Configured {
    pub info: Option<ClientInformation>,
    pub brand: Option<String>,
}

/// Registry Data and Update Tags frames are identical for every client of a version, so they are
/// encoded and compressed once: `[version][client knows the core pack]`.
#[derive(Default)]
pub struct ConfigFrames {
    frames: [[OnceLock<Box<[u8]>>; 2]; ProtocolVersion::COUNT],
}

impl ConfigFrames {
    fn get(&self, v: ProtocolVersion, knows_core: bool, encoder: FrameEncoder) -> Result<&[u8], ConnError> {
        let cell = &self.frames[v.index()][usize::from(knows_core)];
        if let Some(f) = cell.get() {
            return Ok(f);
        }
        let mut out = Vec::new();
        for registry in SYNCED_REGISTRIES[v.index()] {
            let packet = encode(
                &RegistryData {
                    registry,
                    include_data: !knows_core,
                },
                v,
            )?;
            encoder.frame(&packet, &mut out);
        }
        let tags = encode(
            &ConfigTags {
                body: TAGS_PACKET_BODY[v.index()],
            },
            v,
        )?;
        encoder.frame(&tags, &mut out);
        Ok(cell.get_or_init(|| out.into_boxed_slice()))
    }
}

pub fn brand_payload() -> Vec<u8> {
    let mut data = Vec::with_capacity(BRAND.len() + 1);
    data.write_string(BRAND);
    data
}

fn read_brand(data: &[u8]) -> Option<String> {
    Reader::new(data).string(64).ok().map(|s| s.into_owned())
}

async fn next(conn: &mut Conn, v: ProtocolVersion) -> Result<ConfigPacket, ConnError> {
    let packet = conn.read_packet(STEP_TIMEOUT).await?;
    let mut r = Reader::new(&packet);
    let id = r.varint()?;
    Ok(ConfigPacket::decode(v, id, &mut r)?)
}

fn note(c: &mut Configured, p: ConfigPacket) {
    match p {
        ConfigPacket::ClientInformation(info) => c.info = Some(info),
        ConfigPacket::CustomPayload(p) if p.channel == "minecraft:brand" => c.brand = read_brand(&p.data),
        _ => {}
    }
}

async fn finish_configuration_within<T>(
    timeout: Duration,
    progress: impl Future<Output = Result<T, ConnError>>,
) -> Result<T, ConnError> {
    tokio::time::timeout(timeout, progress)
        .await
        .map_err(|_| ConnError::Timeout)?
}

/// Runs configuration until the client acknowledges Finish Configuration,
/// closing the connection if optional information keeps circulating without an ACK.
pub async fn configure(
    conn: &mut Conn,
    v: ProtocolVersion,
    cache: &ConfigFrames,
) -> Result<Configured, ConnError> {
    finish_configuration_within(CONFIGURATION_TIMEOUT, configure_inner(conn, v, cache)).await
}

async fn configure_inner(
    conn: &mut Conn,
    v: ProtocolVersion,
    cache: &ConfigFrames,
) -> Result<Configured, ConnError> {
    let mut c = Configured::default();
    let brand = brand_payload();
    conn.queue(
        &CustomPayloadS2C {
            channel: "minecraft:brand",
            data: &brand,
        },
        v,
    )?;
    conn.queue(
        &FeatureFlags {
            features: &["minecraft:vanilla"],
        },
        v,
    )?;
    let core = KnownPack::core(v);
    conn.queue(
        &SelectKnownPacksS2C {
            packs: vec![core.clone()],
        },
        v,
    )?;
    conn.flush().await?;

    let knows_core = loop {
        match next(conn, v).await? {
            ConfigPacket::SelectKnownPacks(p) => break p.packs.contains(&core),
            other => note(&mut c, other),
        }
    };
    let frames = cache.get(v, knows_core, conn.encoder)?;
    conn.queue_frames(frames);
    conn.queue(&FinishConfiguration, v)?;
    conn.flush().await?;

    loop {
        match next(conn, v).await? {
            ConfigPacket::FinishAck => break,
            other => note(&mut c, other),
        }
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn configuration_optional_updates_do_not_extend_the_finish_deadline() {
        use tokio::sync::mpsc;

        #[derive(Debug, PartialEq, Eq)]
        enum Update {
            ClientInformation,
            Finished,
        }

        let await_finish = |mut rx: mpsc::UnboundedReceiver<Update>| async move {
            let mut observed = 0;
            while let Some(update) = rx.recv().await {
                if update == Update::Finished {
                    return Ok(observed);
                }
                observed += 1;
            }
            Err(ConnError::Closed)
        };
        let (tx, rx) = mpsc::unbounded_channel();
        tx.send(Update::ClientInformation).unwrap();
        tx.send(Update::Finished).unwrap();
        assert_eq!(
            finish_configuration_within(Duration::from_secs(2), await_finish(rx))
                .await
                .unwrap(),
            1
        );

        let (tx, rx) = mpsc::unbounded_channel();
        tx.send(Update::ClientInformation).unwrap();
        let response = finish_configuration_within(Duration::from_millis(20), await_finish(rx)).await;
        assert!(matches!(response, Err(ConnError::Timeout)));
        assert!(tx.is_closed());
    }
}
