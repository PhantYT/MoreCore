//! Startup-loaded, vanilla-compatible login lists. Logins do not perform filesystem I/O.

use std::{
    fs::{self, OpenOptions},
    io::{Read as _, Write as _},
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
    game::{GameEvent, commands::Source, ops::Ops},
    profile::{GameProfile, is_valid_name, parse_uuid, uuid_string},
};

#[derive(Clone, Default)]
struct AccessLists {
    enabled: bool,
    whitelist: FxHashMap<u128, String>,
    players: FxHashMap<u128, (String, Ban)>,
    ips: FxHashMap<IpAddr, Ban>,
    ops: Arc<Ops>,
    admin_profiles: Arc<AdminProfiles>,
    whitelist_hints: Arc<AccessHints>,
    banned_hints: Arc<AccessHints>,
}

/// Only operator-target commands consult these snapshots. No IPs, reasons or usercache entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AccessTargetHints {
    Whitelist,
    BannedPlayers,
}

const MAX_ACCESS_HINT_SCAN: usize = 256;

#[derive(Default)]
struct AccessHints(Vec<AccessHint>);

struct AccessHint {
    key: String,
    value: String,
    expires: Option<i64>,
}

impl AccessHints {
    /// Build on startup or the access worker; no full ACL traversal or sorting runs on the tick.
    fn build<'a>(entries: impl Iterator<Item = (u128, &'a str, Option<i64>)>) -> Self {
        let eligible_name = |name: &str| {
            (1..=16).contains(&name.len()) && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        };
        let entries: Vec<_> = entries.collect();
        let mut counts = FxHashMap::<String, usize>::default();
        for &(_, name, _) in &entries {
            if eligible_name(name) {
                *counts.entry(name.to_ascii_lowercase()).or_default() += 1;
            }
        }
        let mut hints = Vec::with_capacity(entries.len());
        for (uuid, name, expires) in entries {
            let key = name.to_ascii_lowercase();
            // The edit resolves an exact case-insensitive name against all records, even expired
            // ones. Never suggest ambiguous text or an unsafe token; a UUID still selects one row.
            if counts.get(&key) == Some(&1) {
                hints.push(AccessHint {
                    key,
                    value: name.to_owned(),
                    expires,
                });
            } else {
                let value = uuid_string(uuid);
                hints.push(AccessHint {
                    key: value.clone(),
                    value,
                    expires,
                });
            }
        }
        hints.sort_unstable_by(|a, b| a.key.cmp(&b.key));
        Self(hints)
    }

    fn matching(&self, prefix: &str, time: i64, limit: usize) -> Vec<String> {
        if prefix.len() > 36
            || !prefix
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        {
            return Vec::new();
        }
        let lower = prefix.to_ascii_lowercase();
        let begin = self.0.partition_point(|entry| entry.key < lower);
        self.0[begin..]
            .iter()
            .take(MAX_ACCESS_HINT_SCAN)
            .take_while(|entry| entry.key.starts_with(&lower))
            .filter(|entry| entry.expires.is_none_or(|expires| expires > time))
            .take(limit)
            .map(|entry| entry.value.clone())
            .collect()
    }
}

const USER_CACHE_LIMIT: u64 = 1024 * 1024;

#[derive(Default)]
struct AdminProfiles(FxHashMap<String, Option<CachedProfile>>);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UserCacheRow {
    name: String,
    uuid: String,
    expires_on: String,
}

struct CachedProfile {
    profile: GameProfile,
    expires: i64,
}

fn parse_cached_uuid(uuid: &str) -> Option<u128> {
    let bytes = uuid.as_bytes();
    let valid = match bytes.len() {
        32 => bytes.iter().all(u8::is_ascii_hexdigit),
        36 => bytes.iter().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        }),
        _ => false,
    };
    valid.then(|| parse_uuid(uuid)).flatten().filter(|&id| id != 0)
}

impl AdminProfiles {
    /// Read only a bounded local vanilla cache at startup or access-list reload.
    fn load(dir: &Path) -> Self {
        let path = dir.join("usercache.json");
        let read = || -> Result<Self, Box<dyn std::error::Error>> {
            let metadata = match fs::metadata(&path) {
                Ok(metadata) => metadata,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
                Err(e) => return Err(e.into()),
            };
            if !metadata.is_file() || metadata.len() > USER_CACHE_LIMIT {
                return Err("not a regular file of at most 1 MiB".into());
            }
            let mut bytes = Vec::new();
            fs::File::open(&path)?
                .take(USER_CACHE_LIMIT + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() as u64 > USER_CACHE_LIMIT {
                return Err("file exceeded 1 MiB while reading".into());
            }
            Ok(Self::parse(&bytes, now())?)
        };
        read().unwrap_or_else(|e| {
            tracing::warn!("ignoring {} for admin commands: {e}", path.display());
            Self::default()
        })
    }

    fn parse(bytes: &[u8], time: i64) -> Result<Self, serde_json::Error> {
        let rows: Vec<serde_json::Value> = serde_json::from_slice(bytes)?;
        let mut entries = FxHashMap::<_, Option<CachedProfile>>::default();
        for row in rows {
            let Ok(row) = serde_json::from_value::<UserCacheRow>(row) else {
                continue;
            };
            let (Some(uuid), Some(expires)) = (parse_cached_uuid(&row.uuid), parse_expiry(&row.expires_on))
            else {
                continue;
            };
            if !is_valid_name(&row.name) || expires <= time {
                continue;
            }
            let key = row.name.to_ascii_lowercase();
            let next = CachedProfile {
                profile: GameProfile {
                    uuid,
                    name: row.name,
                    properties: Vec::new(),
                },
                expires,
            };
            match entries.entry(key) {
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(Some(next));
                }
                std::collections::hash_map::Entry::Occupied(mut slot) => {
                    if let Some(old) = slot.get_mut() {
                        if old.profile.uuid != next.profile.uuid {
                            // A name collision is ambiguous, regardless of row order or age.
                            *slot.get_mut() = None;
                        } else if next.expires > old.expires
                            || (next.expires == old.expires && next.profile.name < old.profile.name)
                        {
                            *old = next;
                        }
                    }
                }
            }
        }
        Ok(Self(entries))
    }

    fn find(&self, name: &str, time: i64) -> Option<GameProfile> {
        let entry = self.0.get(&name.to_ascii_lowercase())?.as_ref()?;
        (entry.expires > time).then(|| entry.profile.clone())
    }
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
            admin_profiles: Arc::new(AdminProfiles::load(dir)),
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
        out.refresh_whitelist_hints();
        out.refresh_banned_hints();
        Ok(out)
    }

    fn refresh_whitelist_hints(&mut self) {
        self.whitelist_hints = Arc::new(AccessHints::build(
            self.whitelist
                .iter()
                .map(|(&uuid, name)| (uuid, name.as_str(), None)),
        ));
    }

    fn refresh_banned_hints(&mut self) {
        self.banned_hints = Arc::new(AccessHints::build(
            self.players
                .iter()
                .map(|(&uuid, (name, ban))| (uuid, name.as_str(), ban.expires)),
        ));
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
            SetOperator { uuid, name, level } => {
                let ops = Arc::make_mut(&mut self.ops);
                ops.set(uuid, &name, level);
                let bytes = ops.encode().map_err(|e| e.to_string())?;
                atomic_write(dir, "ops.json", &bytes)?;
                Ok(name)
            }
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
                let mut next = Self::load(dir, self.enabled)?;
                next.ops = Arc::clone(&self.ops);
                *self = next;
                Ok("Access lists reloaded.".into())
            }
            ListWhitelist => Ok(list("Whitelist", self.whitelist.values().cloned())),
            AddWhitelist { uuid, name } => {
                self.whitelist.insert(uuid, name.clone());
                self.save_whitelist(dir)?;
                self.refresh_whitelist_hints();
                Ok(format!("Added {name} to the whitelist."))
            }
            RemoveWhitelist { target, fallback } => {
                let uuid = unique_id(
                    self.whitelist.iter().map(|(&id, name)| (id, name.as_str())),
                    &target,
                    fallback,
                )?;
                let name = self.whitelist.remove(&uuid).unwrap_or_default();
                self.save_whitelist(dir)?;
                self.refresh_whitelist_hints();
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
                self.refresh_banned_hints();
                Ok(format!("Banned {name}."))
            }
            PardonPlayer { target, fallback } => {
                let uuid = unique_id(
                    self.players.iter().map(|(&id, (name, _))| (id, name.as_str())),
                    &target,
                    fallback,
                )?;
                let (name, _) = self.players.remove(&uuid).expect("matched ban entry");
                self.save_players(dir)?;
                self.refresh_banned_hints();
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

fn unique_id<'a>(
    entries: impl Iterator<Item = (u128, &'a str)>,
    target: &str,
    fallback: Option<u128>,
) -> Result<u128, String> {
    let explicit = parse_uuid(target);
    let mut matched = None;
    let mut fallback_exists = false;
    for (uuid, name) in entries {
        fallback_exists |= fallback == Some(uuid);
        if explicit.map_or_else(|| name.eq_ignore_ascii_case(target), |explicit| explicit == uuid)
            && matched.replace(uuid).is_some()
        {
            return Err("Several entries match. Specify the UUID.".into());
        }
    }
    matched
        .or(fallback.filter(|_| fallback_exists && explicit.is_none()))
        .ok_or_else(|| "No matching entry.".into())
}

fn save_json(dir: &Path, file: &str, value: &impl Serialize) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    atomic_write(dir, file, &bytes)
}

fn ordinary_access_target(path: &Path) -> std::io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(Some(metadata)),
        Ok(_) => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "access list target must be an ordinary file",
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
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
        let metadata = ordinary_access_target(&target)?;
        #[cfg(unix)]
        if let Some(metadata) = metadata {
            writer.set_permissions(metadata.permissions())?;
        }
        #[cfg(not(unix))]
        let _ = metadata;
        writer.write_all(bytes)?;
        writer.sync_all()?;
        drop(writer);
        // Recheck the named entry after the staging write before replacement.
        let _ = ordinary_access_target(&target)?;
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
    SetOperator {
        uuid: u128,
        name: String,
        level: Option<u8>,
    },
    Enable(bool),
    Reload,
    ListWhitelist,
    AddWhitelist {
        uuid: u128,
        name: String,
    },
    RemoveWhitelist {
        target: String,
        fallback: Option<u128>,
    },
    BanPlayer {
        uuid: u128,
        name: String,
        reason: String,
        by: String,
    },
    PardonPlayer {
        target: String,
        fallback: Option<u128>,
    },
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
    pub(crate) operator: Option<(u128, bool)>,
}

/// A single disk writer avoids out-of-order saves. Logins read an immutable snapshot.
pub struct AccessControl {
    state: Arc<ArcSwap<AccessLists>>,
    queue: Option<Sender<(Source, AccessCommand)>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl AccessControl {
    pub fn start(dir: &Path, enabled: bool, events: Sender<GameEvent>) -> Result<Self, String> {
        let mut initial = AccessLists::load(dir, enabled)?;
        initial.ops = Arc::new(Ops::load(dir));
        let state = Arc::new(ArcSwap::from_pointee(initial));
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
                    let operator = match &command {
                        AccessCommand::SetOperator { uuid, level, .. } => Some((*uuid, level.is_some())),
                        _ => None,
                    };
                    let mut next = (*snapshot.load_full()).clone();
                    let result = next.apply(&dir, command);
                    let changed = change && result.is_ok();
                    if changed {
                        snapshot.store(Arc::new(next));
                    }
                    if let Err(error) = &result {
                        if operator.is_some() {
                            // Even if a stop command prevents the game from consuming a completion.
                            tracing::warn!("operator change was not saved: {error}");
                        }
                    }
                    // If the game has already stopped, drain the rest of the accepted writes.
                    let _ = events.send(GameEvent::Access(Box::new(AccessResult {
                        source,
                        result,
                        recheck: changed && operator.is_none(),
                        operator: operator.filter(|_| changed),
                    })));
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

    /// Identity hint for explicit admin commands only; never consulted by login or privilege checks.
    pub(crate) fn cached_admin_profile(&self, name: &str) -> Option<GameProfile> {
        if !is_valid_name(name) {
            return None;
        }
        self.state.load().admin_profiles.find(name, now())
    }

    pub(crate) fn operator_target_hints(
        &self,
        target: AccessTargetHints,
        prefix: &str,
        limit: usize,
    ) -> Vec<String> {
        let state = self.state.load();
        let hints = match target {
            AccessTargetHints::Whitelist => &state.whitelist_hints,
            AccessTargetHints::BannedPlayers => &state.banned_hints,
        };
        hints.matching(prefix, now(), limit)
    }

    pub(crate) fn operator_level(&self, uuid: u128) -> u8 {
        self.state.load().ops.level(uuid)
    }

    pub(crate) fn player_limit_reached(&self, uuid: u128, online: usize, limit: u32) -> bool {
        self.state.load().ops.player_limit_reached(uuid, online, limit)
    }

    pub(crate) fn has_operators(&self) -> bool {
        !self.state.load().ops.is_empty()
    }

    pub(super) fn ip_denial(&self, address: IpAddr) -> Option<Text> {
        self.state.load().ip_denial(address)
    }

    pub(super) fn player_denial(&self, uuid: u128, address: IpAddr, apply_whitelist: bool) -> Option<Text> {
        let state = self.state.load();
        let is_op = apply_whitelist && state.ops.level(uuid) > 0;
        state.player_denial(uuid, address, apply_whitelist, is_op)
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

    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("morecore-ops-{:016x}", rand::random::<u64>()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn set_operator(access: &AccessControl, uuid: u128, level: Option<u8>) {
        access
            .queue(
                Source::Console,
                AccessCommand::SetOperator {
                    uuid,
                    name: format!("Op{uuid}"),
                    level,
                },
            )
            .unwrap();
    }

    fn done(rx: &crossbeam_channel::Receiver<GameEvent>) -> AccessResult {
        let GameEvent::Access(result) = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap() else {
            panic!("expected access completion");
        };
        *result
    }

    #[test]
    fn operator_changes_commit_in_order_and_keep_vanilla_fields() {
        let dir = TempDir::new();
        let file = dir.0.join("ops.json");
        fs::write(
            &file,
            format!(
                r#"[{{"uuid":"{}","name":"Existing","level":4,"bypassesPlayerLimit":true}}]"#,
                uuid_string(17),
            ),
        )
        .unwrap();
        let (tx, rx) = crossbeam_channel::unbounded();
        let access = AccessControl::start(&dir.0, true, tx).unwrap();
        let ip = IpAddr::from([127, 0, 0, 1]);
        assert!(access.has_operators());
        assert_eq!(access.operator_level(17), 4);
        assert!(access.player_denial(9, ip, true).is_some());
        set_operator(&access, 9, Some(2));
        let grant = done(&rx);
        assert_eq!(grant.result, Ok("Op9".into()));
        assert_eq!(grant.operator, Some((9, true)));
        assert!(!grant.recheck);
        assert_eq!(access.operator_level(9), 2);
        assert!(access.player_denial(9, ip, true).is_none());
        let persisted = Ops::load(&dir.0);
        assert_eq!(persisted.level(9), 2);

        set_operator(&access, 9, None);
        access.queue(Source::Console, AccessCommand::Reload).unwrap();
        set_operator(&access, 10, Some(3));
        assert_eq!(done(&rx).operator, Some((9, false)));
        assert_eq!(done(&rx).result, Ok("Access lists reloaded.".into()));
        assert_eq!(done(&rx).operator, Some((10, true)));
        assert!(access.player_denial(9, ip, true).is_some());
        assert!(access.player_denial(10, ip, true).is_none());
        assert_eq!(access.operator_level(17), 4);
        let rows: Vec<serde_json::Value> = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["bypassesPlayerLimit"], true);
        assert_eq!(rows[1]["bypassesPlayerLimit"], false);
        assert_eq!(rows[1]["level"], 3);
    }

    #[cfg(unix)]
    #[test]
    fn operator_save_refuses_link_without_changing_live_permissions() {
        use std::os::unix::fs::symlink;

        let dir = TempDir::new();
        let (tx, rx) = crossbeam_channel::unbounded();
        let access = AccessControl::start(&dir.0, false, tx).unwrap();
        set_operator(&access, 9, Some(3));
        assert!(done(&rx).result.is_ok());

        let file = dir.0.join("ops.json");
        let saved = dir.0.join("original-ops.json");
        let before = fs::read(&file).unwrap();
        fs::rename(&file, &saved).unwrap();
        symlink(&saved, &file).unwrap();
        set_operator(&access, 9, None);
        let failure = done(&rx);
        assert!(
            failure
                .result
                .unwrap_err()
                .contains("target must be an ordinary file")
        );
        assert_eq!(failure.operator, None);
        assert_eq!(access.operator_level(9), 3);
        assert_eq!(fs::read_link(&file).unwrap(), saved);
        assert_eq!(fs::read(&saved).unwrap(), before);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);

        fs::remove_file(&file).unwrap();
        fs::rename(&saved, &file).unwrap();
        set_operator(&access, 9, None);
        assert!(done(&rx).result.is_ok());
        assert_eq!(access.operator_level(9), 0);
        assert_eq!(Ops::load(&dir.0).level(9), 0);
    }

    #[test]
    fn operator_write_failure_does_not_change_live_permissions() {
        let dir = TempDir::new();
        let (tx, rx) = crossbeam_channel::unbounded();
        let access = AccessControl::start(&dir.0, false, tx).unwrap();
        set_operator(&access, 9, Some(3));
        assert!(done(&rx).result.is_ok());

        let file = dir.0.join("ops.json");
        fs::rename(&file, dir.0.join("old-ops.json")).unwrap();
        fs::create_dir(&file).unwrap();
        set_operator(&access, 9, None);
        set_operator(&access, 10, Some(4));
        for _ in 0..2 {
            let failure = done(&rx);
            assert!(failure.result.unwrap_err().contains("ops.json"));
            assert_eq!(failure.operator, None);
            assert!(!failure.recheck);
        }
        assert_eq!(access.operator_level(9), 3);
        assert_eq!(access.operator_level(10), 0);
        assert!(
            fs::read_dir(&dir.0).unwrap().all(|e| !e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".tmp"))
        );
        fs::remove_dir(file).unwrap();
        set_operator(&access, 11, Some(1));
        assert!(done(&rx).result.is_ok());
        let persisted = Ops::load(&dir.0);
        assert_eq!(persisted.level(9), 3);
        assert_eq!(persisted.level(10), 0);
        assert_eq!(persisted.level(11), 1);
    }

    #[test]
    fn accepted_operator_writes_drain_on_shutdown_without_game_receiver() {
        let dir = TempDir::new();
        let (tx, rx) = crossbeam_channel::unbounded();
        let access = AccessControl::start(&dir.0, false, tx).unwrap();
        drop(rx);
        set_operator(&access, 9, Some(3));
        set_operator(&access, 9, None);
        set_operator(&access, 10, Some(4));
        drop(access);
        let persisted = Ops::load(&dir.0);
        assert_eq!(persisted.level(9), 0);
        assert_eq!(persisted.level(10), 4);
    }

    #[test]
    fn operator_hints_are_safe_prefix_tokens_and_filter_expiration() {
        let hints = AccessHints::build(
            [
                (1, "BannedCase", None),
                (2, "BannedSoon", Some(100)),
                (3, "BanDuplicate", None),
                (4, "BANDUPLICATE", Some(1)),
                (5, "invalid target", None),
            ]
            .into_iter(),
        );
        assert_eq!(hints.matching("BAN", 99, 100), ["BannedCase", "BannedSoon"]);
        assert_eq!(hints.matching("ban", 100, 100), ["BannedCase"]);
        assert_eq!(hints.matching("ba", 99, 1), ["BannedCase"]);
        assert!(hints.matching("bad target", 2, 100).is_empty());
        assert_eq!(hints.matching("000", 100, 100), [uuid_string(3), uuid_string(5)],);
    }

    #[test]
    fn operator_hint_query_scans_at_most_the_bounded_prefix_window() {
        let entries: Vec<_> = (0..=MAX_ACCESS_HINT_SCAN)
            .map(|index| {
                (
                    format!("x{index:04}"),
                    (index < MAX_ACCESS_HINT_SCAN).then_some(1),
                )
            })
            .collect();
        let hints = AccessHints::build(
            entries
                .iter()
                .enumerate()
                .map(|(i, (name, expires))| (i as u128 + 1, name.as_str(), *expires)),
        );
        assert!(hints.matching("x", 1, 100).is_empty());
        assert_eq!(
            hints.matching(&entries[MAX_ACCESS_HINT_SCAN].0, 1, 100),
            [entries[MAX_ACCESS_HINT_SCAN].0.as_str()]
        );
    }

    #[test]
    fn operator_hints_follow_committed_access_writer_snapshots() {
        let dir = TempDir::new();
        let (tx, rx) = crossbeam_channel::unbounded();
        let access = AccessControl::start(&dir.0, false, tx).unwrap();
        let queue = |command| {
            access.queue(Source::Console, command).unwrap();
            assert!(done(&rx).result.is_ok());
        };
        queue(AccessCommand::AddWhitelist {
            uuid: 8,
            name: "AllowedOffline".into(),
        });
        assert_eq!(
            access.operator_target_hints(AccessTargetHints::Whitelist, "allowed", 100),
            ["AllowedOffline"]
        );
        queue(AccessCommand::BanPlayer {
            uuid: 9,
            name: "BannedOffline".into(),
            reason: "secret reason".into(),
            by: "operator".into(),
        });
        assert_eq!(
            access.operator_target_hints(AccessTargetHints::BannedPlayers, "banned", 100),
            ["BannedOffline"]
        );
        queue(AccessCommand::PardonPlayer {
            target: "BannedOffline".into(),
            fallback: None,
        });
        queue(AccessCommand::RemoveWhitelist {
            target: "AllowedOffline".into(),
            fallback: None,
        });
        assert!(
            access
                .operator_target_hints(AccessTargetHints::Whitelist, "", 100)
                .is_empty()
        );
        assert!(
            access
                .operator_target_hints(AccessTargetHints::BannedPlayers, "", 100)
                .is_empty()
        );
    }

    #[test]
    fn usercache_skips_bad_and_expired_rows_and_resolves_unambiguous_names() {
        let bytes = serde_json::to_vec(&serde_json::json!([
            {"name":"CaseName","uuid":uuid_string(1),"expiresOn":"2030-01-01 03:00:00 +0300"},
            {"name":"casename","uuid":uuid_string(1),"expiresOn":"2030-01-02 00:00:00 +0000"},
            {"name":"Old","uuid":uuid_string(2),"expiresOn":"1970-01-01 00:00:00 +0000"},
            {"name":"bad name","uuid":uuid_string(3),"expiresOn":"2030-01-01 00:00:00 +0000"},
            {"name":"BadTime","uuid":uuid_string(3),"expiresOn":"2030-02-31 00:00:00 +0000"},
            {"name":"Clash","uuid":uuid_string(4),"expiresOn":"2030-01-01 00:00:00 +0000"},
            {"name":"CLASH","uuid":uuid_string(5),"expiresOn":"2030-01-02 00:00:00 +0000"},
            {"name":"BadUuid","uuid":"bad","expiresOn":"2030-01-01 00:00:00 +0000"},
            {"name":"EmptyUuid","uuid":uuid_string(0),"expiresOn":"2030-01-01 00:00:00 +0000"},
            {"name":"WrongDashes","uuid":"0-0000000-0000-0000-0000-000000000001","expiresOn":"2030-01-01 00:00:00 +0000"},
            {"name":"MissingExpiry","uuid":uuid_string(7)},
            false
        ]))
        .unwrap();
        let cache = AdminProfiles::parse(&bytes, 0).unwrap();
        let profile = cache.find("CASENaMe", 0).unwrap();
        assert_eq!((profile.uuid, profile.name.as_str()), (1, "casename"));
        assert!(profile.properties.is_empty());
        for miss in [
            "Old",
            "bad name",
            "BadTime",
            "Clash",
            "BadUuid",
            "EmptyUuid",
            "WrongDashes",
            "MissingExpiry",
        ] {
            assert!(cache.find(miss, 0).is_none(), "{miss}");
        }
        let expiry = parse_expiry("2030-01-02 00:00:00 +0000").unwrap();
        assert!(cache.find("CaseName", expiry - 1).is_some());
        assert!(cache.find("CaseName", expiry).is_none());
    }

    #[test]
    fn usercache_is_read_only_bounded_and_never_grants_login_or_op() {
        let dir = TempDir::new();
        let file = dir.0.join("usercache.json");
        let row = |uuid| {
            format!(
                r#"[{{"name":"Cached","uuid":"{}","expiresOn":"2099-01-01 00:00:00 +0000"}}]"#,
                uuid_string(uuid)
            )
        };
        fs::write(&file, row(81)).unwrap();
        let (tx, rx) = crossbeam_channel::unbounded();
        let access = AccessControl::start(&dir.0, true, tx).unwrap();
        assert_eq!(access.cached_admin_profile("cACheD").unwrap().uuid, 81);
        assert!(
            access
                .player_denial(81, IpAddr::from([127, 0, 0, 1]), true)
                .is_some()
        );
        assert_eq!(access.operator_level(81), 0);
        let reload = || {
            access.queue(Source::Console, AccessCommand::Reload).unwrap();
            assert!(done(&rx).result.is_ok());
        };
        fs::write(&file, row(82)).unwrap();
        reload();
        assert_eq!(access.cached_admin_profile("Cached").unwrap().uuid, 82);
        assert_eq!(fs::read_to_string(&file).unwrap(), row(82));

        fs::OpenOptions::new()
            .write(true)
            .open(&file)
            .unwrap()
            .set_len(USER_CACHE_LIMIT + 1)
            .unwrap();
        reload();
        assert!(access.cached_admin_profile("Cached").is_none());
        assert_eq!(fs::metadata(&file).unwrap().len(), USER_CACHE_LIMIT + 1);
    }

    #[test]
    fn access_list_matches_exact_entries_before_explicit_name_fallback() {
        let entries = [(1, "Matched"), (2, "OldName")];
        assert_eq!(unique_id(entries.into_iter(), "matcheD", Some(2)).unwrap(), 1);
        assert_eq!(unique_id(entries.into_iter(), "NewName", Some(2)).unwrap(), 2);
        assert!(unique_id(entries.into_iter(), "NewName", Some(3)).is_err());
        assert!(unique_id(entries.into_iter(), &uuid_string(5), Some(2)).is_err());
        let ambiguous = [(1, "Matched"), (2, "MATCHED")];
        assert!(unique_id(ambiguous.into_iter(), "matched", Some(2)).is_err());
    }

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
