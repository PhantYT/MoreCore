//! Optional, listener-wide HAProxy PROXY v1/v2 preamble (before Minecraft framing).
//! The caller must enforce trust using the actual TCP peer before calling the parser.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use tokio::io::{AsyncRead, AsyncReadExt};

const TEXT_MAX: usize = 107;
const BINARY_MAGIC: &[u8; 12] = b"\r\n\r\n\0\r\nQUIT\n";

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid or unsupported PROXY header")
}

/// Reads precisely one preamble, without consuming the first byte of the Minecraft handshake.
/// `None` retains the TCP peer address for LOCAL/UNKNOWN health-check connections.
pub(super) async fn read_header(stream: &mut (impl AsyncRead + Unpin)) -> io::Result<Option<SocketAddr>> {
    match stream.read_u8().await? {
        b'P' => text_header(stream).await,
        b'\r' => binary_header(stream).await,
        _ => Err(invalid()),
    }
}

async fn text_header(stream: &mut (impl AsyncRead + Unpin)) -> io::Result<Option<SocketAddr>> {
    let mut line = [0; TEXT_MAX];
    line[0] = b'P';
    for i in 1..line.len() {
        line[i] = stream.read_u8().await?;
        if line[i] == b'\n' {
            let input = std::str::from_utf8(&line[..=i]).map_err(|_| invalid())?;
            let body = input
                .strip_prefix("PROXY ")
                .and_then(|s| s.strip_suffix("\r\n"))
                .ok_or_else(invalid)?;
            let mut fields = body.split(' ');
            let family = fields.next().ok_or_else(invalid)?;
            if family == "UNKNOWN" {
                return Ok(None);
            }
            if !matches!(family, "TCP4" | "TCP6") {
                return Err(invalid());
            }
            let mut ip = || {
                fields
                    .next()
                    .and_then(|s| s.parse::<IpAddr>().ok())
                    .ok_or_else(invalid)
            };
            let from = ip()?;
            let to = ip()?;
            if from.is_ipv4() != (family == "TCP4") || to.is_ipv4() != from.is_ipv4() {
                return Err(invalid());
            }
            let mut port = || {
                fields
                    .next()
                    .and_then(|s| s.parse::<u16>().ok())
                    .ok_or_else(invalid)
            };
            let from_port = port()?;
            let _to_port = port()?;
            if fields.next().is_some() {
                return Err(invalid());
            }
            return Ok(Some(SocketAddr::new(from, from_port)));
        }
    }
    Err(invalid())
}

async fn binary_header(stream: &mut (impl AsyncRead + Unpin)) -> io::Result<Option<SocketAddr>> {
    let mut h = [0; 16];
    h[0] = b'\r';
    stream.read_exact(&mut h[1..]).await?;
    if &h[..12] != BINARY_MAGIC {
        return Err(invalid());
    }
    let size = usize::from(u16::from_be_bytes([h[14], h[15]]));
    let address_bytes = match (h[12], h[13]) {
        (0x20, _) | (0x21, 0x00) => 0, // LOCAL or unspecified
        (0x21, 0x11) => 12,            // TCP over IPv4
        (0x21, 0x21) => 36,            // TCP over IPv6
        _ => return Err(invalid()),
    };
    if size < address_bytes {
        return Err(invalid());
    }

    let mut addr = [0; 36];
    stream.read_exact(&mut addr[..address_bytes]).await?;
    let source = match address_bytes {
        12 => Some(SocketAddr::new(
            Ipv4Addr::new(addr[0], addr[1], addr[2], addr[3]).into(),
            u16::from_be_bytes([addr[8], addr[9]]),
        )),
        36 => {
            let mut src = [0; 16];
            src.copy_from_slice(&addr[..16]);
            Some(SocketAddr::new(
                Ipv6Addr::from(src).into(),
                u16::from_be_bytes([addr[32], addr[33]]),
            ))
        }
        _ => None,
    };
    // Discard optional TLVs with constant memory; the caller sets a single timeout for the whole header.
    let mut excess = size - address_bytes;
    let mut discard = [0; 512];
    while excess != 0 {
        let n = excess.min(discard.len());
        stream.read_exact(&mut discard[..n]).await?;
        excess -= n;
    }
    Ok(source)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn v1_preserves_game_bytes_and_supports_both_families() {
        for (frame, from) in [
            (
                &b"PROXY TCP4 192.0.2.1 192.0.2.2 12345 25565\r\nM"[..],
                Some("192.0.2.1:12345"),
            ),
            (
                &b"PROXY TCP6 2001:db8::1 2001:db8::2 12345 25565\r\nM"[..],
                Some("[2001:db8::1]:12345"),
            ),
            (&b"PROXY UNKNOWN\r\nM"[..], None),
        ] {
            let mut input = frame;
            assert_eq!(
                read_header(&mut input).await.unwrap(),
                from.map(|a| a.parse().unwrap())
            );
            assert_eq!(input, b"M");
        }
    }

    #[tokio::test]
    async fn v2_supports_tcp_and_consumes_optional_fields() {
        let mut frame = BINARY_MAGIC.to_vec();
        frame.extend([
            0x21, 0x11, 0, 15, 192, 0, 2, 1, 192, 0, 2, 2, 48, 57, 99, 221, 4, 0, 0, b'M',
        ]);
        let mut input = frame.as_slice();
        assert_eq!(
            read_header(&mut input).await.unwrap(),
            Some("192.0.2.1:12345".parse().unwrap())
        );
        assert_eq!(input, b"M");

        let mut frame = BINARY_MAGIC.to_vec();
        frame.extend([0x21, 0x21, 0, 36]);
        frame.extend("2001:db8::1".parse::<Ipv6Addr>().unwrap().octets());
        frame.extend("2001:db8::2".parse::<Ipv6Addr>().unwrap().octets());
        frame.extend([48, 57, 99, 221, b'M']);
        let mut input = frame.as_slice();
        assert_eq!(
            read_header(&mut input).await.unwrap(),
            Some("[2001:db8::1]:12345".parse().unwrap())
        );
        assert_eq!(input, b"M");
    }

    #[tokio::test]
    async fn v2_local_retains_tcp_peer() {
        let mut frame = BINARY_MAGIC.to_vec();
        frame.extend([0x20, 0, 0, 0, b'M']);
        let mut input = frame.as_slice();
        assert_eq!(read_header(&mut input).await.unwrap(), None);
        assert_eq!(input, b"M");
    }
}
