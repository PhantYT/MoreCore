//! Startup-loaded, vanilla-compatible login lists. Logins do not perform filesystem I/O.

use std::{
    fs::{self, OpenOptions},
    io::Write as _,
    net::IpAddr,
    path::Path,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use arc_swap::ArcSwap;
use crossbeam_channel::{Sender, TrySendError};
use morecore_text::Text;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    config::properties::Properties,
    game::{GameEvent, commands::Source},
    profile::{parse_uuid, uuid_string},
};

#[derive(Clone, Default)]
struct AccessLists {
    enabled: bool,
    whitelist: FxHashMap<u128, String>,
    players: FxHashMap<u128, (String, Ban)>,
    ips: FxHashMap<IpAddr, Ban>,
}

#[derive(Deserialize, Serialize)]
struct ProfileEntry {
    uuid: String,
    #[serde(default)]
    name: String,
}

impl ProfileEntry {
    fn new(uuid: u128, name: String) -> Self {
        Self {
            uuid: uuid_string(uuid),
            name,
        }
    }
}

#[derive(Deserialize, Serialize)]
struct ProfileBan {
    #[serde(flatten)]
    profile: ProfileEntry,
    #[serde(flatten)]
    ban: FileBan,
}

#[derive(Deserialize, Serialize)]
struct IpBan {
    ip: IpAddr,
    #[serde(flatten)]
    ban: FileBan,
}

#[derive(Clone, Deserialize, Serialize)]
struct FileBan {
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    expires: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    created: Option<String>,
}

#[derive(Clone)]
struct Ban {
    expires: Option<i64>,
    file: FileBan,
}

impl TryFrom<FileBan> for Ban {
    type Error = String;

    fn try_from(file: FileBan) -> Result<Self, Self::Error> {
        let expires = match file.expires.as_deref() {
            None | Some("forever") => None,
            Some(stamp) => Some(parse_expiry(stamp).ok_or("invalid expiration date")?),
        };
        Ok(Self { expires, file })
    }
}

impl Ban {
    fn permanent(reason: String, source: String) -> Self {
        Self {
            expires: None,
            file: FileBan {
                reason: Some(reason),
                expires: Some("forever".into()),
                source: Some(source),
                created: None,
            },
        }
    }

    fn active(&self, now: i64) -> bool {
        self.expires.is_none_or(|expires| expires > now)
    }

    fn reason(&self) -> &str {
        self.file.reason.as_deref().unwrap_or("Banned by an operator.")
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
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
    fn load(dir: &Path, enabled: bool) -> Result<Self, String> {
        let mut out = Self {
            enabled,
            ..Self::default()
        };
        for entry in read::<ProfileEntry>(dir, "whitelist.json")? {
            let uuid = parse_uuid(&entry.uuid).ok_or("whitelist.json: invalid UUID")?;
            out.whitelist.insert(
                uuid,
                if entry.name.is_empty() {
                    entry.uuid
                } else {
                    entry.name
                },
            );
        }
        for entry in read::<ProfileBan>(dir, "banned-players.json")? {
            let uuid = parse_uuid(&entry.profile.uuid).ok_or("banned-players.json: invalid UUID")?;
            let ban = Ban::try_from(entry.ban).map_err(|e| format!("banned-players.json: {e}"))?;
            let name = if entry.profile.name.is_empty() {
                entry.profile.uuid
            } else {
                entry.profile.name
            };
            out.players.insert(uuid, (name, ban));
        }
        for entry in read::<IpBan>(dir, "banned-ips.json")? {
            out.ips.insert(
                entry.ip.to_canonical(),
                Ban::try_from(entry.ban).map_err(|e| format!("banned-ips.json: {e}"))?,
            );
        }
        Ok(out)
    }

    fn ip_denial(&self, address: IpAddr) -> Option<Text> {
        Self::ban_reason(
            self.ips.get(&address.to_canonical())?,
            "multiplayer.disconnect.banned_ip.reason",
        )
    }

    fn player_denial(&self, uuid: u128, address: IpAddr, apply_whitelist: bool, is_op: bool) -> Option<Text> {
        if let Some(reason) = self
            .players
            .get(&uuid)
            .and_then(|(_, b)| Self::ban_reason(b, "multiplayer.disconnect.banned.reason"))
        {
            return Some(reason);
        }
        if let Some(reason) = self.ip_denial(address) {
            return Some(reason);
        }
        (self.enabled && apply_whitelist && !is_op && !self.whitelist.contains_key(&uuid))
            .then(|| Text::translatable("multiplayer.disconnect.not_whitelisted", Vec::new()))
    }

    fn ban_reason(ban: &Ban, key: &str) -> Option<Text> {
        ban.active(now())
            .then(|| Text::translatable(key, vec![Text::literal(ban.reason())]))
    }

    fn save_whitelist(&self, dir: &Path) -> Result<(), String> {
        let mut rows: Vec<_> = self
            .whitelist
            .iter()
            .map(|(&id, name)| ProfileEntry::new(id, name.clone()))
            .collect();
        rows.sort_unstable_by(|a, b| a.uuid.cmp(&b.uuid));
        save_json(dir, "whitelist.json", &rows)
    }

    fn save_players(&self, dir: &Path) -> Result<(), String> {
        let mut rows: Vec<_> = self
            .players
            .iter()
            .map(|(&id, (name, ban))| ProfileBan {
                profile: ProfileEntry::new(id, name.clone()),
                ban: ban.file.clone(),
            })
            .collect();
        rows.sort_unstable_by(|a, b| a.profile.uuid.cmp(&b.profile.uuid));
        save_json(dir, "banned-players.json", &rows)
    }

    fn save_ips(&self, dir: &Path) -> Result<(), String> {
        let mut rows: Vec<_> = self
            .ips
            .iter()
            .map(|(&ip, ban)| IpBan {
                ip,
                ban: ban.file.clone(),
            })
            .collect();
        rows.sort_unstable_by_key(|row| row.ip);
        save_json(dir, "banned-ips.json", &rows)
    }

    /// Apply to a private copy. Publish only after a successful write/reload.
    fn apply(&mut self, dir: &Path, command: AccessCommand) -> Result<String, String> {
        use AccessCommand::*;
        match command {
            Enable(enabled) => {
                let file = dir.join("server.properties");
                let existing = fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
                let mut props = Properties::parse(&existing);
                props.set("white-list", if enabled { "true" } else { "false" });
                atomic_write(dir, "server.properties", props.to_file_string().as_bytes())?;
                self.enabled = enabled;
                Ok(if enabled {
                    "Whitelist enabled."
                } else {
                    "Whitelist disabled."
                }
                .into())
            }
            Reload => {
                *self = Self::load(dir, self.enabled)?;
                Ok("Access lists reloaded.".into())
            }
            ListWhitelist => Ok(list("Whitelist", self.whitelist.values().cloned())),
            AddWhitelist { uuid, name } => {
                self.whitelist.insert(uuid, name.clone());
                self.save_whitelist(dir)?;
                Ok(format!("Added {name} to the whitelist."))
            }
            RemoveWhitelist(target) => {
                let uuid = unique_id(
                    self.whitelist.iter().map(|(&id, name)| (id, name.as_str())),
                    &target,
                )?;
                let name = self.whitelist.remove(&uuid).unwrap_or_default();
                self.save_whitelist(dir)?;
                Ok(format!("Removed {name} from the whitelist."))
            }
            BanPlayer {
                uuid,
                name,
                reason,
                by,
            } => {
                self.players
                    .insert(uuid, (name.clone(), Ban::permanent(reason, by)));
                self.save_players(dir)?;
                Ok(format!("Banned {name}."))
            }
            PardonPlayer(target) => {
                let uuid = unique_id(
                    self.players.iter().map(|(&id, (name, _))| (id, name.as_str())),
                    &target,
                )?;
                let (name, _) = self.players.remove(&uuid).expect("matched ban entry");
                self.save_players(dir)?;
                Ok(format!("Pardoned {name}."))
            }
            BanIp { ip, reason, by } => {
                let ip = ip.to_canonical();
                self.ips.insert(ip, Ban::permanent(reason, by));
                self.save_ips(dir)?;
                Ok(format!("Banned IP {ip}."))
            }
            PardonIp(ip) => {
                let ip = ip.to_canonical();
                if self.ips.remove(&ip).is_none() {
                    return Err("That IP is not banned.".into());
                }
                self.save_ips(dir)?;
                Ok(format!("Pardoned IP {ip}."))
            }
            ListBans { players, ips } => {
                let time = now();
                Ok(list(
                    "Active bans",
                    self.players
                        .values()
                        .filter(move |(_, b)| players && b.active(time))
                        .map(|(name, _)| name.clone())
                        .chain(
                            self.ips
                                .iter()
                                .filter(move |(_, b)| ips && b.active(time))
                                .map(|(ip, _)| ip.to_string()),
                        ),
                ))
            }
        }
    }
}

fn list(title: &str, values: impl Iterator<Item = String>) -> String {
    let mut entries: Vec<_> = values.collect();
    entries.sort_unstable();
    let more = if entries.len() > 50 { ", …" } else { "" };
    format!(
        "{title} ({}): {}{more}",
        entries.len(),
        entries.into_iter().take(50).collect::<Vec<_>>().join(", ")
    )
}

fn unique_id<'a>(entries: impl Iterator<Item = (u128, &'a str)>, target: &str) -> Result<u128, String> {
    let uuid = parse_uuid(target);
    let mut found = entries
        .filter(|(id, name)| uuid.map_or_else(|| name.eq_ignore_ascii_case(target), |uuid| uuid == *id));
    let first = found.next().ok_or("No matching entry.")?;
    if found.next().is_some() {
        return Err("Several entries match. Specify the UUID.".into());
    }
    Ok(first.0)
}

fn save_json(dir: &Path, file: &str, value: &impl Serialize) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    atomic_write(dir, file, &bytes)
}

fn atomic_write(dir: &Path, file: &str, bytes: &[u8]) -> Result<(), String> {
    let target = dir.join(file);
    let temp = dir.join(format!(".{file}.{:016x}.tmp", rand::random::<u64>()));
    let attempt = || -> std::io::Result<()> {
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut writer = options.open(&temp)?;
        #[cfg(unix)]
        if let Ok(metadata) = fs::symlink_metadata(&target) {
            if metadata.is_file() {
                writer.set_permissions(metadata.permissions())?;
            }
        }
        writer.write_all(bytes)?;
        writer.sync_all()?;
        drop(writer);
        fs::rename(&temp, &target)?;
        #[cfg(unix)]
        if let Err(e) = fs::File::open(dir).and_then(|d| d.sync_all()) {
            tracing::warn!("access list replaced, but cannot flush {}: {e}", dir.display());
        }
        Ok(())
    };
    attempt().map_err(|e| {
        if e.kind() != std::io::ErrorKind::AlreadyExists {
            let _ = fs::remove_file(&temp);
        }
        format!("{}: {e}", target.display())
    })
}

pub(crate) enum AccessCommand {
    Enable(bool),
    Reload,
    ListWhitelist,
    AddWhitelist {
        uuid: u128,
        name: String,
    },
    RemoveWhitelist(String),
    BanPlayer {
        uuid: u128,
        name: String,
        reason: String,
        by: String,
    },
    PardonPlayer(String),
    BanIp {
        ip: IpAddr,
        reason: String,
        by: String,
    },
    PardonIp(IpAddr),
    ListBans {
        players: bool,
        ips: bool,
    },
}

pub struct AccessResult {
    pub(crate) source: Source,
    pub(crate) result: Result<String, String>,
    pub(crate) recheck: bool,
}

/// A single disk writer avoids out-of-order saves. Logins read an immutable snapshot.
pub struct AccessControl {
    state: Arc<ArcSwap<AccessLists>>,
    queue: Option<Sender<(Source, AccessCommand)>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl AccessControl {
    pub fn start(dir: &Path, enabled: bool, events: Sender<GameEvent>) -> Result<Self, String> {
        let state = Arc::new(ArcSwap::from_pointee(AccessLists::load(dir, enabled)?));
        let snapshot = Arc::clone(&state);
        let dir = dir.to_path_buf();
        let (queue, rx) = crossbeam_channel::bounded(64);
        let worker = std::thread::Builder::new()
            .name("access-lists".into())
            .spawn(move || {
                while let Ok((source, command)) = rx.recv() {
                    let change = !matches!(
                        command,
                        AccessCommand::ListWhitelist | AccessCommand::ListBans { .. }
                    );
                    let mut next = (*snapshot.load_full()).clone();
                    let result = next.apply(&dir, command);
                    let recheck = change && result.is_ok();
                    if recheck {
                        snapshot.store(Arc::new(next));
                    }
                    if events
                        .send(GameEvent::Access(Box::new(AccessResult {
                            source,
                            result,
                            recheck,
                        })))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .map_err(|e| format!("cannot start access list writer: {e}"))?;
        Ok(Self {
            state,
            queue: Some(queue),
            worker: Some(worker),
        })
    }

    pub(crate) fn queue(&self, source: Source, command: AccessCommand) -> Result<(), &'static str> {
        self.queue
            .as_ref()
            .expect("writer active")
            .try_send((source, command))
            .map_err(|e| match e {
                TrySendError::Full(_) => "Access list writer is busy. Try again.",
                TrySendError::Disconnected(_) => "Access list writer is not available.",
            })
    }

    pub(super) fn ip_denial(&self, address: IpAddr) -> Option<Text> {
        self.state.load().ip_denial(address)
    }

    pub(super) fn player_denial(
        &self,
        uuid: u128,
        address: IpAddr,
        apply_whitelist: bool,
        is_op: bool,
    ) -> Option<Text> {
        self.state
            .load()
            .player_denial(uuid, address, apply_whitelist, is_op)
    }
}

impl Drop for AccessControl {
    fn drop(&mut self) {
        self.queue.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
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
