//! Encoding a packet once per protocol version for many receivers (NET-5).

use std::sync::Arc;

use morecore_protocol::frame::FrameEncoder;
use morecore_protocol::packets::{Clientbound, encode};
use morecore_types::ProtocolVersion;

/// Frames of one packet, built lazily for each version that needs them.
pub struct Frames<'a, P: Clientbound> {
    packet: &'a P,
    encoder: FrameEncoder,
    frames: [Option<Option<Arc<[u8]>>>; ProtocolVersion::COUNT],
}

impl<'a, P: Clientbound> Frames<'a, P> {
    pub fn new(packet: &'a P, encoder: FrameEncoder) -> Self {
        Self {
            packet,
            encoder,
            frames: Default::default(),
        }
    }

    /// The frame for `v`, or `None` if the packet cannot be encoded for it.
    pub fn get(&mut self, v: ProtocolVersion) -> Option<&Arc<[u8]>> {
        let (packet, encoder) = (self.packet, self.encoder);
        self.frames[v.index()]
            .get_or_insert_with(|| match encode(packet, v) {
                Ok(bytes) => Some(Arc::from(encoder.frame_to_vec(&bytes))),
                Err(e) => {
                    tracing::debug!("cannot encode {} for {v}: {e}", P::NAME);
                    None
                }
            })
            .as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use morecore_protocol::packets::play::KeepAliveS2C;

    #[test]
    fn encodes_once_per_version() {
        let p = KeepAliveS2C { id: 5 };
        let mut f = Frames::new(&p, FrameEncoder::new(Some(256), 4));
        let a = Arc::clone(f.get(ProtocolVersion::V1_16_5).unwrap());
        let b = Arc::clone(f.get(ProtocolVersion::V1_16_5).unwrap());
        assert!(Arc::ptr_eq(&a, &b));
        let c = f.get(ProtocolVersion::V1_21_11).unwrap();
        assert_ne!(a[2], c[2], "different packet ids");
    }
}
