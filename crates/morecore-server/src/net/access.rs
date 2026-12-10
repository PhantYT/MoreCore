//! Startup-loaded, vanilla-compatible login lists. Logins do not perform filesystem I/O.

use std::{
    fs,
    net::IpAddr,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use morecore_text::Text;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, de::DeserializeOwned};

use crate::profile::parse_uuid;

#[derive(Default)]
pub struct AccessLists {
    whitelist: FxHashSet<u128>,
    players: FxHashMap<u128, Ban>,
    ips: FxHashMap<IpAddr, Ban>,
}

#[derive(Deserialize)]
struct ProfileEntry {
    uuid: String,
}

#[derive(Deserialize)]
struct ProfileBan {
    #[serde(flatten)]
    profile: ProfileEntry,
    #[serde(flatten)]
    ban: FileBan,
}

#[derive(Deserialize)]
struct IpBan {
    ip: IpAddr,
    #[serde(flatten)]
    ban: FileBan,
}

#[derive(Deserialize)]
struct FileBan {
    reason: Option<String>,
    expires: Option<String>,
}

struct Ban {
    expires: Option<i64>,
    reason: String,
}

impl TryFrom<FileBan> for Ban {
    type Error = String;

    fn try_from(value: FileBan) -> Result<Self, Self::Error> {
        let expires = match value.expires.as_deref() {
            None | Some("forever") => None,
            Some(stamp) => Some(parse_expiry(stamp).ok_or("invalid expiration date")?),
        };
        Ok(Self {
            expires,
            reason: value.reason.unwrap_or_else(|| "Banned by an operator.".into()),
        })
    }
}

/// Vanilla JSON timestamp: yyyy-MM-dd HH:mm:ss ±HHMM.
fn parse_expiry(stamp: &str) -> Option<i64> {
    let b = stamp.as_bytes();
    if b.len() != 25
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b' '
        || b[13] != b':'
        || b[16] != b':'
        || b[19] != b' '
        || !matches!(b[20], b'+' | b'-')
    {
        return None;
    }
    let digits = |a, z| {
        b.get(a..z).and_then(|part: &[u8]| {
            part.iter().try_fold(0i64, |x, &c| {
                c.is_ascii_digit().then(|| x * 10 + i64::from(c - b'0'))
            })
        })
    };
    let year = digits(0, 4)?;
    let month = digits(5, 7)?;
    let day = digits(8, 10)?;
    let (h, m, s) = (digits(11, 13)?, digits(14, 16)?, digits(17, 19)?);
    let (zh, zm) = (digits(21, 23)?, digits(23, 25)?);
    let leap = |y| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let months = [
        31,
        28 + i64::from(leap(year)),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if year < 1
        || !(1..=12).contains(&month)
        || !(1..=months[month as usize - 1]).contains(&day)
        || h > 23
        || m > 59
        || s > 59
        || zh > 23
        || zm > 59
    {
        return None;
    }
    let years = |y: i64| {
        let n = y - 1;
        n * 365 + n / 4 - n / 100 + n / 400
    };
    let days = years(year) - years(1970) + months[..month as usize - 1].iter().sum::<i64>() + day - 1;
    let offset = (zh * 60 + zm) * if b[20] == b'+' { 60 } else { -60 };
    Some(days * 86400 + (h * 60 + m) * 60 + s - offset)
}

fn read<T: DeserializeOwned>(dir: &Path, file: &str) -> Result<Vec<T>, String> {
    let path = dir.join(file);
    match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

impl AccessLists {
    pub fn load(dir: &Path) -> Result<Self, String> {
        let mut out = Self::default();
        for entry in read::<ProfileEntry>(dir, "whitelist.json")? {
            out.whitelist
                .insert(parse_uuid(&entry.uuid).ok_or("whitelist.json: invalid UUID")?);
        }
        for entry in read::<ProfileBan>(dir, "banned-players.json")? {
            let uuid = parse_uuid(&entry.profile.uuid).ok_or("banned-players.json: invalid UUID")?;
            out.players.insert(
                uuid,
                Ban::try_from(entry.ban).map_err(|e| format!("banned-players.json: {e}"))?,
            );
        }
        for entry in read::<IpBan>(dir, "banned-ips.json")? {
            out.ips.insert(
                entry.ip.to_canonical(),
                Ban::try_from(entry.ban).map_err(|e| format!("banned-ips.json: {e}"))?,
            );
        }
        Ok(out)
    }

    pub(super) fn ip_denial(&self, address: IpAddr) -> Option<Text> {
        Self::ban_reason(
            self.ips.get(&address.to_canonical())?,
            "multiplayer.disconnect.banned_ip.reason",
        )
    }

    pub(super) fn player_denial(
        &self,
        uuid: u128,
        address: IpAddr,
        whitelist_enabled: bool,
        is_op: bool,
    ) -> Option<Text> {
        if let Some(reason) = self
            .players
            .get(&uuid)
            .and_then(|b| Self::ban_reason(b, "multiplayer.disconnect.banned.reason"))
        {
            return Some(reason);
        }
        if let Some(reason) = self.ip_denial(address) {
            return Some(reason);
        }
        (whitelist_enabled && !is_op && !self.whitelist.contains(&uuid))
            .then(|| Text::translatable("multiplayer.disconnect.not_whitelisted", Vec::new()))
    }

    fn ban_reason(ban: &Ban, key: &str) -> Option<Text> {
        let active = ban.expires.is_none_or(|expires| {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            expires > now
        });
        active.then(|| Text::translatable(key, vec![Text::literal(&ban.reason)]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_offsets_and_leap_dates() {
        assert_eq!(parse_expiry("1970-01-01 03:00:00 +0300"), Some(0));
        assert_eq!(parse_expiry("1969-12-31 19:00:00 -0500"), Some(0));
        assert_eq!(parse_expiry("2000-02-29 00:00:00 +0000"), Some(951_782_400));
        assert_eq!(parse_expiry("1900-02-29 00:00:00 +0000"), None);
        assert_eq!(parse_expiry("2024-12-10 01:23:45 +0060"), None);
        assert_eq!(parse_expiry("2024-12-10 01:23:45 +💥"), None);
    }
}
