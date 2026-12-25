//! Standalone codec for 1.21.11's `playerdata/<uuid>.dat` files.
//!
//! The on-disk object is named NBT in a gzip member, not the nameless network NBT form.
//! File operations are blocking; call them only from an I/O worker, not a game tick.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use libdeflater::{CompressionLvl, Compressor, Decompressor};
use morecore_data::{AIR_ITEM, ITEMS, item_by_name};
#[cfg(test)]
use morecore_nbt::read_named;
use morecore_nbt::{Compound, List, ReadLimits, Tag, read_named_with_duplicates, write_named};
use morecore_protocol::packets::play::ItemStack;
use morecore_types::{GameMode, Identifier, ProtocolVersion};
use sha2::{Digest, Sha256};

use super::inventory::{Inventory, OFFHAND, SLOTS, window_slot};
use super::mining::tool::is_supported_pickaxe;
use super::vitals::Vitals;
use crate::profile::uuid_string;

const ORDINARY_START: usize = 9;
const DATA_VERSION: i32 = ProtocolVersion::CANONICAL.data_version();
const MAX_NBT_BYTES: usize = 16 * 1024 * 1024;
const MAX_FILE_BYTES: usize = MAX_NBT_BYTES + 1024 * 1024;
const EQUIPMENT: [(&str, usize); 5] = [
    ("head", 5),
    ("chest", 6),
    ("legs", 7),
    ("feet", 8),
    ("offhand", OFFHAND),
];
const NBT_LIMITS: ReadLimits = ReadLimits {
    max_depth: 128,
    max_bytes: MAX_NBT_BYTES * 4,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O: {0}")]
    Io(#[from] io::Error),
    #[error("NBT: {0}")]
    Nbt(#[from] morecore_nbt::NbtError),
    #[error("invalid playerdata field: {0}")]
    Invalid(&'static str),
    #[error("playerdata uses DataVersion {0}; expected {DATA_VERSION} (1.21.11)")]
    UnsupportedVersion(i64),
    #[error("playerdata is too large")]
    TooLarge,
    #[error("invalid gzip playerdata")]
    Gzip,
    #[error("trailing or concatenated gzip data")]
    TrailingGzip,
    #[error("playerdata UUID does not match the requested player")]
    WrongPlayer,
    #[error("playerdata contains duplicate NBT keys and cannot be round-tripped")]
    DuplicateNbtKeys,
    #[error("inventory has unknown or component-bearing items and cannot be changed safely")]
    UnsupportedInventory,
}

/// A named NBT document and the portion of it MoreCore can interpret.
///
/// Unknown top-level fields (e.g. advancements-related data, attributes and EnderItems) are
/// carried through unmodified. Inventory stacks with unmodeled components cannot be represented faithfully
/// by the live inventory today: consumers must check `inventory_supported()` before applying an
/// inventory. Encoding can still update player state while preserving such an untouched inventory.
#[derive(Clone, Debug)]
pub struct PlayerData {
    uuid: u128,
    pub position: [f64; 3],
    pub rotation: [f32; 2],
    pub game_mode: GameMode,
    pub dimension: String,
    pub inventory: Inventory,
    name: String,
    original: Arc<Compound>,
    slots_on_load: [Option<ItemStack>; SLOTS],
    opaque_inventory: bool,
    retained_duplicate_keys: bool,
    vitals_override: Option<Vitals>,
}

/// Presence-only counters for an offline profile preflight. Values are intentionally private
/// to the retained NBT: callers should not print an identity, equipment or item information.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InspectionFlags {
    pub duplicate_keys: bool,
    pub ender_items: bool,
    pub experience: bool,
    pub respawn: bool,
    pub abilities: bool,
    pub other_unmodeled: bool,
    pub invalid_opt_in_vitals: bool,
}

impl PlayerData {
    pub fn new(
        uuid: u128,
        position: [f64; 3],
        rotation: [f32; 2],
        game_mode: GameMode,
        dimension: impl Into<String>,
    ) -> Self {
        Self {
            uuid,
            position,
            rotation,
            game_mode,
            dimension: dimension.into(),
            inventory: Inventory::default(),
            name: String::new(),
            original: Arc::new(Compound::new()),
            slots_on_load: [None; SLOTS],
            opaque_inventory: false,
            retained_duplicate_keys: false,
            vitals_override: None,
        }
    }

    pub fn uuid(&self) -> u128 {
        self.uuid
    }

    pub fn inventory_supported(&self) -> bool {
        !self.opaque_inventory
    }

    /// Anonymous payload rule for offline staging of a freshly decoded profile.
    /// The caller still checks its filename, source metadata, budgets and destination.
    pub fn offline_staging_blocker(&self) -> Option<&'static str> {
        if self.retained_duplicate_keys {
            Some("duplicate NBT keys")
        } else if self.dimension != "minecraft:overworld" {
            Some("non-Overworld profile")
        } else if self.saved_vitals().is_err() {
            Some("invalid saved vitals")
        } else if self.retained_plain_main_inventory().is_none() {
            Some("no strict component-free inventory proof")
        } else {
            None
        }
    }

    /// Identify metadata groups outside the plain restore subset without exposing any values.
    pub fn inspection_flags(&self) -> InspectionFlags {
        let mut flags = InspectionFlags {
            duplicate_keys: self.retained_duplicate_keys,
            invalid_opt_in_vitals: self.saved_vitals().is_err(),
            ..InspectionFlags::default()
        };
        for (key, _) in self.original.iter() {
            match key {
                "DataVersion"
                | "UUID"
                | "Pos"
                | "Rotation"
                | "Dimension"
                | "playerGameType"
                | "SelectedItemSlot"
                | "Inventory"
                | "equipment"
                | "Health"
                | "foodLevel"
                | "foodSaturationLevel"
                | "foodExhaustionLevel" => {}
                "EnderItems" => flags.ender_items = true,
                "XpLevel" | "XpP" | "XpTotal" | "XpSeed" => flags.experience = true,
                "respawn" | "SpawnDimension" | "SpawnX" | "SpawnY" | "SpawnZ" | "SpawnAngle"
                | "SpawnForced" => flags.respawn = true,
                "abilities" => flags.abilities = true,
                _ => flags.other_unmodeled = true,
            }
        }
        flags
    }

    /// Attest an entire retained ordinary window from a freshly loaded,
    /// unchanged player document. A single unsafe slot revokes the whole proof;
    /// special equipment retains its normal untrusted restore semantics.
    pub fn retained_plain_main_inventory(&self) -> Option<[Option<ItemStack>; 36]> {
        self.retained_component_free_inventory()?;
        if !matches!(
            self.original.get("Inventory"),
            Some(Tag::List(List::Compound(_) | List::End))
        ) {
            return None;
        }
        let ordinary: [Option<ItemStack>; 36] =
            self.slots_on_load[ORDINARY_START..OFFHAND].try_into().ok()?;
        ordinary
            .iter()
            .flatten()
            .all(|&item| ordinary_restore_item(item))
            .then_some(ordinary)
    }

    fn retained_component_free_inventory(&self) -> Option<&[Compound]> {
        if self.opaque_inventory
            || self.retained_duplicate_keys
            || self.inventory.cursor().is_some()
            || slots(&self.inventory) != self.slots_on_load
            || self
                .slots_on_load
                .iter()
                .flatten()
                .any(|&item| !plain_stack(item))
        {
            return None;
        }
        let stored = match self.original.get("Inventory") {
            Some(Tag::List(List::Compound(entries))) => entries.as_slice(),
            Some(Tag::List(entries)) if entries.is_empty() => &[],
            _ => return None,
        };
        if stored.iter().any(|entry| !component_free(entry))
            || self.original.get_compound("equipment").is_some_and(|equipment| {
                equipment
                    .iter()
                    .any(|(_, tag)| !tag.as_compound().is_some_and(component_free))
            })
        {
            return None;
        }
        Some(stored)
    }

    /// Prepare a lossless update of main inventory slots 9–35 followed by
    /// hotbar slots 36–44. Requires an unchanged, non-opaque inventory and no
    /// held cursor. Leaves equipment and unchanged entries/provenance alone.
    /// True includes exact no-ops; false does not mutate this document.
    pub fn replace_plain_main_inventory(
        &mut self,
        expected: &[Option<ItemStack>; 36],
        updated: &[Option<ItemStack>; 36],
    ) -> bool {
        let Some(stored) = self.retained_component_free_inventory() else {
            return false;
        };
        if self.slots_on_load[ORDINARY_START..OFFHAND] != expected[..]
            || updated.iter().flatten().any(|&item| !plain_stack(item))
        {
            return false;
        }
        if updated == expected {
            return true;
        }

        // Rewrite only selected entries. Keep old numbered equipment and all
        // unchanged entries in their original positions and raw NBT form.
        let mut entries = Vec::with_capacity(stored.len().max(updated.iter().flatten().count()));
        let mut written = [false; 36];
        let make_entry = |index: i8, stack| {
            let mut entry = write_stack(stack).ok()?;
            entry.insert("Slot", index);
            Some(entry)
        };
        for entry in stored {
            let window = match entry.get("Slot") {
                Some(Tag::Byte(index @ 0..=35)) => {
                    window_slot(*index as usize).map(|window| (*index, window - ORDINARY_START))
                }
                _ => None,
            };
            let Some((index, ordinal)) = window else {
                entries.push(entry.clone());
                continue;
            };
            written[ordinal] = true;
            if expected[ordinal] == updated[ordinal] {
                entries.push(entry.clone());
            } else if let Some(stack) = updated[ordinal] {
                let Some(entry) = make_entry(index, stack) else {
                    return false;
                };
                entries.push(entry);
            }
        }
        for index in 0..36 {
            let Some(window) = window_slot(index) else {
                return false;
            };
            let ordinal = window - ORDINARY_START;
            if let Some(stack) = updated[ordinal].filter(|_| !written[ordinal]) {
                let Some(entry) = make_entry(index as i8, stack) else {
                    return false;
                };
                entries.push(entry);
            }
        }
        Arc::make_mut(&mut self.original).insert("Inventory", List::Compound(entries));
        for (ordinal, (&old, &new)) in expected.iter().zip(updated).enumerate() {
            if old != new {
                let window = ordinal + ORDINARY_START;
                self.inventory.set(window, new);
                self.slots_on_load[window] = new;
            }
        }
        true
    }

    /// Interpret standard Java vitals only on explicit opt-in. Passive playerdata
    /// consumers can continue to carry original values, even if they are malformed.
    pub(super) fn saved_vitals(&self) -> Result<Option<Vitals>, Error> {
        if let Some(vitals) = self.vitals_override {
            return Ok(Some(vitals));
        }
        let health = self.original.get("Health");
        let food = self.original.get("foodLevel");
        let saturation = self.original.get("foodSaturationLevel");
        let exhaustion = self.original.get("foodExhaustionLevel");
        if health.is_none() && food.is_none() && saturation.is_none() && exhaustion.is_none() {
            return Ok(None);
        }
        let Some(Tag::Float(health)) = health else {
            return Err(Error::Invalid("Health"));
        };
        let Some(Tag::Int(food)) = food else {
            return Err(Error::Invalid("foodLevel"));
        };
        let Some(Tag::Float(saturation)) = saturation else {
            return Err(Error::Invalid("foodSaturationLevel"));
        };
        let Some(Tag::Float(exhaustion)) = exhaustion else {
            return Err(Error::Invalid("foodExhaustionLevel"));
        };
        Vitals::from_saved(*health, *food, *saturation, *exhaustion)
            .map(Some)
            .ok_or(Error::Invalid("vitals values"))
    }

    /// Opt in to writing only the four vitals fields. A transient death state
    /// never replaces the last valid alive state in playerdata.
    pub(super) fn set_saved_vitals(&mut self, vitals: Vitals) {
        if vitals.is_alive() {
            self.vitals_override = Some(vitals);
        }
    }

    /// Decode the uncompressed, named NBT form.
    pub fn decode(mut bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_NBT_BYTES {
            return Err(Error::TooLarge);
        }
        let (name, original, retained_duplicate_keys) = read_named_with_duplicates(&mut bytes, NBT_LIMITS)?;
        if !bytes.is_empty() {
            return Err(Error::Invalid("trailing bytes after NBT"));
        }
        let Some(Tag::Int(data_version)) = original.get("DataVersion") else {
            return Err(Error::Invalid("DataVersion"));
        };
        if *data_version != DATA_VERSION {
            return Err(Error::UnsupportedVersion(i64::from(*data_version)));
        }
        let uuid = match original.get("UUID") {
            Some(Tag::IntArray(words)) if words.len() == 4 => words
                .iter()
                .fold(0u128, |id, &word| (id << 32) | u128::from(word as u32)),
            _ => return Err(Error::Invalid("UUID")),
        };
        let position = match original.get("Pos") {
            Some(Tag::List(List::Double(pos))) => {
                pos.as_slice().try_into().map_err(|_| Error::Invalid("Pos"))?
            }
            _ => return Err(Error::Invalid("Pos")),
        };
        let rotation = match original.get("Rotation") {
            Some(Tag::List(List::Float(rot))) => rot
                .as_slice()
                .try_into()
                .map_err(|_| Error::Invalid("Rotation"))?,
            _ => return Err(Error::Invalid("Rotation")),
        };
        let game_mode = match original.get("playerGameType") {
            Some(Tag::Int(id)) => GameMode::from_id(*id).ok_or(Error::Invalid("playerGameType"))?,
            None => GameMode::Survival,
            _ => return Err(Error::Invalid("playerGameType")),
        };
        let dimension = original
            .get_str("Dimension")
            .ok_or(Error::Invalid("Dimension"))?
            .to_owned();
        validate(&position, &rotation, &dimension)?;
        let (inventory, opaque_inventory) = read_inventory(&original)?;
        let slots_on_load = slots(&inventory);
        Ok(Self {
            uuid,
            position,
            rotation,
            game_mode,
            dimension,
            inventory,
            name,
            original: Arc::new(original),
            slots_on_load,
            opaque_inventory,
            retained_duplicate_keys,
            vitals_override: None,
        })
    }

    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        if self.retained_duplicate_keys {
            return Err(Error::DuplicateNbtKeys);
        }
        validate(&self.position, &self.rotation, &self.dimension)?;
        let mut root = self.original.as_ref().clone();
        let uuid = (0..4)
            .rev()
            .map(|word| (self.uuid >> (word * 32)) as i32)
            .collect();
        root.insert("DataVersion", DATA_VERSION);
        root.insert("UUID", Tag::IntArray(uuid));
        root.insert("Pos", List::Double(self.position.to_vec()));
        root.insert("Rotation", List::Float(self.rotation.to_vec()));
        let new_profile = self.original.is_empty();
        // Missing optional tags already decode to these defaults. Preserve
        // their absence on unrelated updates instead of altering the image.
        if new_profile || self.game_mode != GameMode::Survival || root.get("playerGameType").is_some() {
            root.insert("playerGameType", i32::from(self.game_mode.id()));
        }
        root.insert("Dimension", self.dimension.as_str());
        let selected = self.inventory.selected();
        if new_profile || selected != 0 || root.get("SelectedItemSlot").is_some() {
            root.insert("SelectedItemSlot", i32::from(selected));
        }
        let current = slots(&self.inventory);
        if current != self.slots_on_load || new_profile {
            if self.opaque_inventory {
                return Err(Error::UnsupportedInventory);
            }
            if new_profile {
                write_inventory(&mut root, &self.inventory)?;
            } else {
                write_changed_inventory(&mut root, &self.slots_on_load, &current)?;
            }
        }
        if let Some(vitals) = self.vitals_override {
            let wire = vitals.snapshot();
            root.insert("Health", Tag::Float(wire.health));
            root.insert("foodLevel", Tag::Int(wire.food));
            root.insert("foodSaturationLevel", Tag::Float(wire.saturation));
            root.insert("foodExhaustionLevel", Tag::Float(vitals.saved_exhaustion()));
        }
        let mut out = Vec::new();
        write_named(&mut out, &self.name, &root)?;
        if out.len() > MAX_NBT_BYTES {
            return Err(Error::TooLarge);
        }
        Ok(out)
    }

    pub fn decode_gzip(bytes: &[u8]) -> Result<Self, Error> {
        Self::decode(&decompress_gzip_image(bytes)?)
    }

    /// Offline migration requires an exact single gzip member, not only a
    /// valid first member. The live loader keeps its historical tolerance.
    pub fn decode_gzip_single_member(bytes: &[u8]) -> Result<Self, Error> {
        Self::decode(&decompress_gzip_image_impl(bytes, true)?)
    }

    pub fn encode_gzip(&self) -> Result<Vec<u8>, Error> {
        compress_gzip_image(&self.encode()?)
    }

    pub fn load(playerdata_dir: &Path, uuid: u128) -> Result<Option<Self>, Error> {
        Self::load_with_image(playerdata_dir, uuid).map(|existing| existing.map(|(parsed, _)| parsed))
    }

    pub(super) fn load_with_image(
        playerdata_dir: &Path,
        uuid: u128,
    ) -> Result<Option<(Self, Vec<u8>)>, Error> {
        Self::load_with_image_from(playerdata_dir, uuid, read_profile_bytes)
    }

    fn load_with_image_from(
        playerdata_dir: &Path,
        uuid: u128,
        read: impl FnOnce(&File, u64) -> io::Result<Vec<u8>>,
    ) -> Result<Option<(Self, Vec<u8>)>, Error> {
        Self::load_with_held_image_from(playerdata_dir, uuid, read)
            .map(|record| record.map(|(data, image, _)| (data, image)))
    }

    fn load_with_held_image_from(
        playerdata_dir: &Path,
        uuid: u128,
        read: impl FnOnce(&File, u64) -> io::Result<Vec<u8>>,
    ) -> Result<Option<(Self, Vec<u8>, File)>, Error> {
        if !regular_playerdata_path(playerdata_dir, true)? {
            return Ok(None);
        }
        let path = playerdata_dir.join(format!("{}.dat", uuid_string(uuid)));
        if !regular_playerdata_path(&path, false)? {
            return Ok(None);
        }
        let file = File::open(&path)?;
        let held = file.metadata()?;
        if !held.is_file() {
            return Err(Error::Invalid("playerdata file is not a regular file"));
        }
        let len = held.len();
        if len > MAX_FILE_BYTES as u64 {
            return Err(Error::TooLarge);
        }
        let bytes = read(&file, len)?;
        let after = file.metadata()?;
        let named = path.symlink_metadata()?;
        if bytes.len() as u64 != len || after.len() != len || !named.is_file() || named.len() != len {
            return Err(Error::Invalid("playerdata file changed while loading"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            if held.dev() != named.dev()
                || held.ino() != named.ino()
                || held.mtime() != after.mtime()
                || held.mtime_nsec() != after.mtime_nsec()
                || held.ctime() != after.ctime()
                || held.ctime_nsec() != after.ctime_nsec()
            {
                return Err(Error::Invalid("playerdata file changed while loading"));
            }
        }
        let image = decompress_gzip_image(&bytes)?;
        let data = Self::decode(&image)?;
        if data.retained_duplicate_keys {
            return Err(Error::DuplicateNbtKeys);
        }
        if data.uuid != uuid {
            return Err(Error::WrongPlayer);
        }
        Ok(Some((data, image, file)))
    }

    /// Keep a validated on-disk file intact only when the exact original
    /// decoded bytes match the entire new NBT image, including retained fields.
    pub(super) fn save_if_changed(&self, playerdata_dir: &Path) -> Result<(), Error> {
        self.save_if_changed_with_fence(playerdata_dir, sync_playerdata_directory)
    }

    fn save_if_changed_with_fence(
        &self,
        playerdata_dir: &Path,
        fence: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<(), Error> {
        let old = Self::load_with_held_image_from(playerdata_dir, self.uuid, read_profile_bytes)?
            .map(|(_, image, file)| (image, file));
        let image = self.encode()?;
        let synced_file = match old.filter(|(old, _)| old == &image) {
            Some((_, file)) => {
                // Equality alone says nothing about whether the visible file was flushed.
                // Sync the same handle we decoded, then confirm the profile it names.
                #[cfg(unix)]
                file.sync_all()?;
                Some(file)
            }
            None => self.replace_synced_image(playerdata_dir, &image)?,
        };
        // An identical snapshot may follow a rename whose directory sync failed.
        // Confirm durability without rewriting the existing file or its gzip header.
        fence(playerdata_dir)?;
        let current = Self::load_with_held_image_from(playerdata_dir, self.uuid, read_profile_bytes)?;
        let Some((_, current, file)) = current else {
            return Err(Error::Invalid(
                "playerdata changed before checkpoint confirmation",
            ));
        };
        if current != image {
            return Err(Error::Invalid(
                "playerdata changed before checkpoint confirmation",
            ));
        }
        #[cfg(unix)]
        if let Some(synced_file) = synced_file {
            use std::os::unix::fs::MetadataExt as _;
            let synced = synced_file.metadata()?;
            let named = file.metadata()?;
            if (synced.dev(), synced.ino()) != (named.dev(), named.ino()) {
                return Err(Error::Invalid(
                    "playerdata replaced before checkpoint confirmation",
                ));
            }
        }
        #[cfg(not(unix))]
        let _ = (synced_file, file);
        Ok(())
    }

    /// Save using a same-directory replacement. A write failure before rename leaves the old
    /// file intact. The caller must serialize saves for a single UUID and respect load errors;
    /// never create a fresh object to overwrite a file that failed to load.
    pub fn save(&self, playerdata_dir: &Path) -> Result<(), Error> {
        let _ = self.replace_synced_image(playerdata_dir, &self.encode()?)?;
        sync_playerdata_directory(playerdata_dir)?;
        Ok(())
    }

    fn replace_synced_image(&self, playerdata_dir: &Path, image: &[u8]) -> Result<Option<File>, Error> {
        let bytes = compress_gzip_image(image)?;
        if !regular_playerdata_path(playerdata_dir, true)? {
            // The managed world owns the parent; create only its profile directory.
            let directory = fs::DirBuilder::new();
            #[cfg(unix)]
            let directory = {
                use std::os::unix::fs::DirBuilderExt as _;
                let mut directory = directory;
                directory.mode(0o700);
                directory
            };
            directory.create(playerdata_dir)?;
        }
        let name = uuid_string(self.uuid);
        let path = playerdata_dir.join(format!("{name}.dat"));
        let exists = regular_playerdata_path(&path, false)?;
        #[cfg(unix)]
        if !exists {
            // Flush the parent entry before committing the first profile. Do this for every
            // new profile rather than only on mkdir, so a failed flush is retried on next save.
            let world = playerdata_dir
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            File::open(world)?.sync_all()?;
        }
        #[cfg(not(unix))]
        let _ = exists;
        let temp = playerdata_dir.join(format!(".{name}.{:016x}.tmp", rand::random::<u64>()));
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options.open(&temp)?;
        let result = (|| -> io::Result<Option<File>> {
            let written = file.write_all(&bytes).and_then(|()| file.sync_all());
            // Unix can retain the exact synced inode across rename for read-back.
            // Close before rename on other platforms as before.
            #[cfg(not(unix))]
            drop(file);
            written?;
            fs::rename(&temp, &path)?;
            #[cfg(unix)]
            let held = Some(file);
            #[cfg(not(unix))]
            let held = None;
            Ok(held)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result.map_err(Into::into)
    }
}

fn read_profile_bytes(file: &File, len: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(len + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn sync_playerdata_directory(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// Managed worlds own the parent path and serialize this worker's access. Check the
/// final component before opening it so links/nonregular paths are not read or
/// replaced as a normal save, and dangling links are not mistaken for missing data.
fn regular_playerdata_path(path: &Path, directory: bool) -> Result<bool, Error> {
    match fs::symlink_metadata(path) {
        Ok(meta) if (directory && meta.is_dir()) || (!directory && meta.is_file()) => Ok(true),
        Ok(_) => Err(Error::Invalid(if directory {
            "playerdata directory is not a real directory"
        } else {
            "playerdata file is not a regular file"
        })),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn decompress_gzip_image(bytes: &[u8]) -> Result<Vec<u8>, Error> {
    decompress_gzip_image_impl(bytes, false)
}

fn decompress_gzip_image_impl(bytes: &[u8], single_member: bool) -> Result<Vec<u8>, Error> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(Error::TooLarge);
    }
    if bytes.len() < 18 || !bytes.starts_with(&[0x1f, 0x8b, 8]) {
        return Err(Error::Gzip);
    }
    let mut footer = [0; 4];
    footer.copy_from_slice(&bytes[bytes.len() - 4..]);
    let size = u32::from_le_bytes(footer) as usize;
    if size > MAX_NBT_BYTES {
        return Err(Error::TooLarge);
    }
    if size == 0 {
        return Err(Error::Gzip);
    }
    let mut raw = vec![0; size];
    let mut decoder = Decompressor::new();
    // Libdeflate accepts a valid first member even with a suffix. If the
    // stream still succeeds with the last input byte removed, it is not exact.
    // Probe first, then decode again into the same allocation to keep valid bytes.
    if single_member
        && decoder
            .gzip_decompress(&bytes[..bytes.len() - 1], &mut raw)
            .is_ok()
    {
        return Err(Error::TrailingGzip);
    }
    let written = decoder
        .gzip_decompress(bytes, &mut raw)
        .map_err(|_| Error::Gzip)?;
    if written != size {
        return Err(Error::Gzip);
    }
    Ok(raw)
}

fn compress_gzip_image(nbt: &[u8]) -> Result<Vec<u8>, Error> {
    let mut compressor = Compressor::new(CompressionLvl::default());
    let mut out = vec![0; compressor.gzip_compress_bound(nbt.len())];
    let written = compressor.gzip_compress(nbt, &mut out).map_err(|_| Error::Gzip)?;
    out.truncate(written);
    Ok(out)
}

fn owned_playerdata_dir(dir: &Path) -> Result<PathBuf, Error> {
    if dir.as_os_str().is_empty() {
        return Err(Error::Invalid("empty playerdata directory"));
    }
    let absolute = if dir.is_absolute() {
        dir.to_owned()
    } else {
        std::env::current_dir()?.join(dir)
    };
    let mut checked = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::ParentDir => return Err(Error::Invalid("playerdata directory parent traversal")),
            Component::CurDir => continue,
            Component::Prefix(_) | Component::RootDir => checked.push(component.as_os_str()),
            Component::Normal(name) => {
                checked.push(name);
                if !fs::symlink_metadata(&checked)?.is_dir() {
                    return Err(Error::Invalid("playerdata directory is not a real directory"));
                }
            }
        }
    }
    Ok(checked)
}

fn read_inventory_image(path: &Path) -> Result<(File, Vec<u8>), Error> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() {
        return Err(Error::Invalid("playerdata participant is not a regular file"));
    }
    if meta.len() > MAX_FILE_BYTES as u64 {
        return Err(Error::TooLarge);
    }
    let mut compressed = Vec::with_capacity(meta.len() as usize);
    let file = File::open(path)?;
    (&file)
        .take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut compressed)?;
    Ok((file, decompress_gzip_image(&compressed)?))
}

fn decode_inventory_image(raw: &[u8], uuid: u128) -> Result<(PlayerData, [Option<ItemStack>; 36]), Error> {
    let mut data = PlayerData::decode(raw)?;
    if data.uuid() != uuid {
        return Err(Error::WrongPlayer);
    }
    let inventory = std::array::from_fn(|i| data.inventory.get(9 + i));
    if !data.replace_plain_main_inventory(&inventory, &inventory) {
        return Err(Error::UnsupportedInventory);
    }
    Ok((data, inventory))
}

/// Bounded, offset-independent observation of an already held participant.
/// No pathname opens or syncs; the caller checks the held file identity.
#[cfg(all(test, target_os = "linux"))]
pub(super) fn observe_inventory_handle(
    file: &File,
    uuid: u128,
    dimension: morecore_types::Dimension,
) -> Result<[u8; 32], Error> {
    Ok(Sha256::digest(read_inventory_handle_image(file, uuid, dimension)?).into())
}

#[cfg(all(test, target_os = "linux"))]
pub(super) fn read_inventory_handle_image(
    file: &File,
    uuid: u128,
    dimension: morecore_types::Dimension,
) -> Result<Vec<u8>, Error> {
    use std::os::unix::fs::FileExt as _;

    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(Error::Invalid("playerdata participant is not a regular file"));
    }
    let size = usize::try_from(meta.len()).map_err(|_| Error::TooLarge)?;
    if size > MAX_FILE_BYTES {
        return Err(Error::TooLarge);
    }
    let mut compressed = vec![0; size];
    file.read_exact_at(&mut compressed, 0)?;
    if file.read_at(&mut [0], meta.len())? != 0 || file.metadata()?.len() != meta.len() {
        return Err(Error::Invalid("playerdata changed while reading held file"));
    }
    let raw = decompress_gzip_image_impl(&compressed, true)?;
    let (data, _) = decode_inventory_image(&raw, uuid)?;
    if data.dimension != dimension.key() {
        return Err(Error::Invalid("playerdata dimension does not match the journal"));
    }
    Ok(raw)
}

/// Detached reproduction of the permitted inventory edit. It checks the
/// same normalization and retained-root constraints as the storage writer
/// without opening or publishing any participant.
#[cfg(test)]
pub(super) fn allowed_plain_main_inventory_postimage(
    raw: &[u8],
    uuid: u128,
    dimension: morecore_types::Dimension,
    expected: &[Option<ItemStack>; 36],
    updated: &[Option<ItemStack>; 36],
) -> Result<Vec<u8>, Error> {
    let (mut current, observed) = decode_inventory_image(raw, uuid)?;
    if current.dimension != dimension.key() || observed != *expected || current.encode()? != raw {
        return Err(Error::Invalid("exact player preimage not eligible"));
    }
    if expected == updated || !current.replace_plain_main_inventory(expected, updated) {
        return Err(Error::UnsupportedInventory);
    }
    let bytes = current.encode()?;
    let mut retained = Vec::new();
    write_named(&mut retained, &current.name, &current.original)?;
    if retained != bytes {
        return Err(Error::Invalid(
            "post image changes retained fields outside Inventory",
        ));
    }
    Ok(bytes)
}

/// Read the exact, decompressed on-disk bytes of a supported existing player
/// participant after syncing its file and directory. This makes an observed
/// post-image safe to use after a prior ambiguous rename. The caller must own
/// the trusted directory and serialize this with all writes. Symlink checks are
/// not a sandbox against concurrent changes by another process.
pub fn read_persisted_inventory_image(dir: &Path, uuid: u128) -> Result<Vec<u8>, Error> {
    read_persisted_inventory_image_with_fence(dir, uuid, sync_inventory_observation)
}

fn read_persisted_inventory_image_with_fence(
    dir: &Path,
    uuid: u128,
    fence: impl FnOnce(&File, &Path) -> Result<(), Error>,
) -> Result<Vec<u8>, Error> {
    let dir = owned_playerdata_dir(dir)?;
    let path = dir.join(format!("{}.dat", uuid_string(uuid)));
    let (file, raw) = read_inventory_image(&path)?;
    decode_inventory_image(&raw, uuid)?;
    fence(&file, &dir)?;

    // The durable observation names the profile synced above, not an
    // equal-looking file swapped into place during the storage fence.
    let (current_file, visible) = read_inventory_image(&path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let held = file.metadata()?;
        let current = current_file.metadata()?;
        if (held.dev(), held.ino()) != (current.dev(), current.ino()) {
            return Err(Error::Invalid(
                "playerdata participant replaced during durability fence",
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = current_file;
    if visible != raw {
        return Err(Error::Invalid(
            "playerdata participant changed during durability fence",
        ));
    }
    Ok(raw)
}

/// Under the same exclusive ownership lease, replace precisely a prepared plain
/// main inventory state. The expected digest is SHA-256 of exact decompressed bytes.
/// An error after rename is ambiguous: re-read under the lease before resuming.
/// This strict participant requires directory fsync and never falls back to the
/// ordinary best-effort save path.
pub fn replace_persisted_inventory_image(
    dir: &Path,
    uuid: u128,
    expected_digest: [u8; 32],
    image: &[u8],
) -> Result<(), Error> {
    let dir = owned_playerdata_dir(dir)?;
    let name = uuid_string(uuid);
    let path = dir.join(format!("{name}.dat"));
    let (_, raw) = read_inventory_image(&path)?;
    if <[u8; 32]>::from(Sha256::digest(&raw)) != expected_digest {
        return Err(Error::Invalid("stale playerdata participant image"));
    }
    let (mut current, expected) = decode_inventory_image(&raw, uuid)?;
    let (_, updated) = decode_inventory_image(image, uuid)?;
    if !current.replace_plain_main_inventory(&expected, &updated) || current.encode()? != image {
        return Err(Error::Invalid(
            "post image changes more than plain main inventory",
        ));
    }
    // Normal encode may insert optional vanilla defaults. Do not silently add
    // those or normalize another field during this narrow prepared replacement.
    let mut retained_post = Vec::new();
    write_named(&mut retained_post, &current.name, &current.original)?;
    if retained_post != image {
        return Err(Error::Invalid(
            "post image changes retained fields outside Inventory",
        ));
    }
    sync_replace_playerdata(&dir, &path, &name, &compress_gzip_image(image)?)
}

#[cfg(unix)]
fn sync_inventory_observation(file: &File, dir: &Path) -> Result<(), Error> {
    file.sync_all()?;
    File::open(dir)?.sync_all()?;
    Ok(())
}

#[cfg(not(unix))]
fn sync_inventory_observation(_: &File, _: &Path) -> Result<(), Error> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "durable playerdata observations require directory fsync",
    )
    .into())
}

#[cfg(unix)]
fn sync_replace_playerdata(dir: &Path, path: &Path, name: &str, bytes: &[u8]) -> Result<(), Error> {
    sync_replace_playerdata_with_fence(dir, path, name, bytes, File::sync_all)
}

#[cfg(unix)]
fn sync_replace_playerdata_with_fence(
    dir: &Path,
    path: &Path,
    name: &str,
    bytes: &[u8],
    fence: impl FnOnce(&File) -> io::Result<()>,
) -> Result<(), Error> {
    use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};

    // Discover filesystems without directory sync before we can replace the file.
    let directory = File::open(dir)?;
    directory.sync_all()?;
    let temp = dir.join(format!(".{name}.inventory.{:016x}.tmp", rand::random::<u64>()));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&temp)?;
    let publish = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&temp, path));
    if let Err(error) = publish {
        let _ = fs::remove_file(temp);
        return Err(error.into());
    }
    // A failed post-publication fence does not imply the old image survived.
    fence(&directory)?;
    let held = file.metadata()?;
    let named = fs::symlink_metadata(path)?;
    let held_dir = directory.metadata()?;
    let named_dir = fs::symlink_metadata(dir)?;
    if !named.is_file()
        || (held.dev(), held.ino()) != (named.dev(), named.ino())
        || !named_dir.is_dir()
        || (held_dir.dev(), held_dir.ino()) != (named_dir.dev(), named_dir.ino())
    {
        return Err(Error::Invalid(
            "published playerdata participant detached during durability fence",
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn sync_replace_playerdata(_: &Path, _: &Path, _: &str, _: &[u8]) -> Result<(), Error> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "durable playerdata replacement requires directory fsync",
    )
    .into())
}

pub(super) fn validate(position: &[f64; 3], rotation: &[f32; 2], dimension: &str) -> Result<(), Error> {
    if !position.iter().all(|x| x.is_finite())
        || position[0].abs() >= 3.0e7
        || position[1].abs() >= 2.0e7
        || position[2].abs() >= 3.0e7
    {
        return Err(Error::Invalid("Pos"));
    }
    if !rotation.iter().all(|x| x.is_finite()) {
        return Err(Error::Invalid("Rotation"));
    }
    if !Identifier::parse(dimension).is_ok_and(|id| id.as_str() == dimension && !id.path().is_empty()) {
        return Err(Error::Invalid("Dimension"));
    }
    Ok(())
}

fn plain_stack(item: ItemStack) -> bool {
    item.item != AIR_ITEM
        && item.damage == 0
        && ITEMS
            .get(usize::from(item.item))
            .is_some_and(|info| (1..=i32::from(info.max_stack)).contains(&item.count))
}

fn ordinary_restore_item(item: ItemStack) -> bool {
    let Some(info) = ITEMS.get(usize::from(item.item)) else {
        return false;
    };
    let name = info.name;
    ![
        "_pickaxe",
        "_sword",
        "_helmet",
        "_chestplate",
        "_leggings",
        "_boots",
    ]
    .iter()
    .any(|suffix| name.ends_with(suffix))
        && !matches!(name, "shield" | "bow" | "crossbow" | "trident" | "mace")
}

fn component_free(entry: &Compound) -> bool {
    match entry.get("components") {
        None => true,
        Some(Tag::Compound(components)) => components.is_empty(),
        _ => false,
    }
}

fn slots(inv: &Inventory) -> [Option<ItemStack>; SLOTS] {
    std::array::from_fn(|i| inv.get(i))
}

fn read_inventory(root: &Compound) -> Result<(Inventory, bool), Error> {
    let list: &[Compound] = match root.get("Inventory") {
        Some(Tag::List(List::Compound(items))) => items,
        Some(Tag::List(l)) if l.is_empty() => &[],
        None => &[],
        _ => return Err(Error::Invalid("Inventory")),
    };
    let mut inv = Inventory::default();
    let mut seen = [false; SLOTS];
    let mut opaque = false;
    let mut read_slot = |slot: usize, item: &Compound| -> Result<bool, Error> {
        if std::mem::replace(&mut seen[slot], true) {
            return Err(Error::Invalid("duplicate inventory slot"));
        }
        let stack = read_stack(item);
        inv.set_known(slot, stack);
        Ok(stack.is_none())
    };
    for entry in list {
        let Some(Tag::Byte(n)) = entry.get("Slot") else {
            opaque = true;
            continue;
        };
        let window = inventory_window_for_number(*n);
        if let Some(window) = window {
            opaque |= read_slot(window, entry)?;
        } else {
            opaque = true;
        }
    }
    if let Some(equipment) = root.get("equipment") {
        let Some(equipment) = equipment.as_compound() else {
            return Err(Error::Invalid("equipment"));
        };
        for (key, value) in equipment.iter() {
            if let Some((_, window)) = EQUIPMENT.iter().find(|(slot, _)| *slot == key) {
                opaque |= read_slot(
                    *window,
                    value.as_compound().ok_or(Error::Invalid("equipment slot"))?,
                )?;
            } else {
                opaque = true;
            }
        }
    }
    if let Some(tag) = root.get("SelectedItemSlot") {
        match tag {
            Tag::Int(n) if (0..9).contains(n) => inv.select(*n as u8),
            _ => return Err(Error::Invalid("SelectedItemSlot")),
        }
    }
    Ok((inv, opaque))
}

fn read_stack(item: &Compound) -> Option<ItemStack> {
    if item
        .iter()
        .any(|(key, _)| !matches!(key, "id" | "Slot" | "count" | "components"))
    {
        return None;
    }
    let id = item_by_name(item.get_str("id")?)?;
    let count = match item.get("count") {
        Some(Tag::Int(n)) if *n > 0 => *n,
        None => 1,
        _ => return None,
    };
    if id == AIR_ITEM {
        return None;
    }
    let stack = ItemStack::new(id, count);
    match item.get("components") {
        None => Some(stack),
        Some(Tag::Compound(components)) if components.is_empty() => Some(stack),
        Some(Tag::Compound(components)) if components.len() == 1 => {
            let Some(Tag::Int(damage)) = components.get("minecraft:damage") else {
                return None;
            };
            let stack = stack.with_damage(u16::try_from(*damage).ok()?);
            // Representable saved wear is not runtime provenance: read_slot uses set_known.
            is_supported_pickaxe(stack).then_some(stack)
        }
        _ => None,
    }
}

fn inventory_window_for_number(index: i8) -> Option<usize> {
    match index {
        0..=35 => window_slot(index as usize),
        // 1.21.5+ can still read equipment in the old numbered slots.
        100..=103 => Some(8 - (index as usize - 100)),
        -106 => Some(OFFHAND),
        _ => None,
    }
}

/// A normal inventory checkpoint must not normalize unrelated native entries,
/// count defaults, empty components or existing entry order.
fn write_changed_inventory(
    root: &mut Compound,
    before: &[Option<ItemStack>; SLOTS],
    after: &[Option<ItemStack>; SLOTS],
) -> Result<(), Error> {
    if after[..5].iter().any(Option::is_some) {
        return Err(Error::Invalid("crafting slots are not persisted"));
    }
    let source = match root.get("Inventory") {
        Some(Tag::List(List::Compound(items))) => items.as_slice(),
        Some(Tag::List(items)) if items.is_empty() => &[],
        None => &[],
        _ => return Err(Error::Invalid("Inventory")),
    };
    let mut entries = Vec::with_capacity(source.len());
    let mut touched_list = false;
    let mut written = [false; SLOTS];
    let write = |stack, index: i8| {
        let mut entry = write_stack(stack)?;
        entry.insert("Slot", index);
        Ok::<_, Error>(entry)
    };
    for entry in source {
        let Some(Tag::Byte(index)) = entry.get("Slot") else {
            return Err(Error::Invalid("Inventory slot"));
        };
        let window = inventory_window_for_number(*index).ok_or(Error::Invalid("Inventory slot"))?;
        written[window] = true;
        if before[window] == after[window] {
            entries.push(entry.clone());
        } else {
            touched_list = true;
            if let Some(stack) = after[window] {
                entries.push(write(stack, *index)?);
            }
        }
    }
    for index in 0..36 {
        let window = window_slot(index).ok_or(Error::Invalid("Inventory slot"))?;
        if let Some(stack) = after[window].filter(|_| !written[window]) {
            touched_list = true;
            entries.push(write(stack, index as i8)?);
        }
    }
    if touched_list {
        root.insert("Inventory", List::Compound(entries));
    }

    let changes_equipment = |window: usize| !written[window] && before[window] != after[window];
    if EQUIPMENT.iter().any(|&(_, window)| changes_equipment(window)) {
        let mut equipment = root.get_compound("equipment").cloned().unwrap_or_default();
        for (name, window) in EQUIPMENT {
            if changes_equipment(window) {
                if let Some(stack) = after[window] {
                    equipment.insert(name, write_stack(stack)?);
                } else {
                    equipment.remove(name);
                }
            }
        }
        if equipment.is_empty() {
            root.remove("equipment");
        } else {
            root.insert("equipment", equipment);
        }
    }
    Ok(())
}

fn write_inventory(root: &mut Compound, inv: &Inventory) -> Result<(), Error> {
    // Crafting result and input slots (0–4) are not part of playerdata.
    if (0..5).any(|window| inv.get(window).is_some()) {
        return Err(Error::Invalid("crafting slots are not persisted"));
    }
    let mut list = Vec::new();
    for index in 0..36 {
        let Some(window) = window_slot(index) else {
            continue;
        };
        if let Some(item) = inv.get(window) {
            let mut item = write_stack(item)?;
            item.insert("Slot", index as i8);
            list.push(item);
        }
    }
    root.insert("Inventory", List::Compound(list));
    let mut equipment = Compound::new();
    for (name, window) in EQUIPMENT {
        if let Some(item) = inv.get(window) {
            equipment.insert(name, write_stack(item)?);
        }
    }
    if equipment.is_empty() {
        root.remove("equipment");
    } else {
        root.insert("equipment", equipment);
    }
    Ok(())
}

fn write_stack(item: ItemStack) -> Result<Compound, Error> {
    let data = ITEMS
        .get(usize::from(item.item))
        .filter(|_| item.item != AIR_ITEM && item.count > 0)
        .ok_or(Error::Invalid("item stack"))?;
    let mut tag = Compound::new()
        .with("id", format!("minecraft:{}", data.name))
        .with("count", item.count);
    if item.damage != 0 {
        if !is_supported_pickaxe(item) {
            return Err(Error::Invalid("item damage"));
        }
        tag.insert(
            "components",
            Compound::new().with("minecraft:damage", i32::from(item.damage)),
        );
    }
    Ok(tag)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::parse_uuid;

    const PLAYER: u128 = 0x2654_e3c3_150d_3857_a426_0b14_1796_a4e0;

    fn sample() -> PlayerData {
        PlayerData::new(
            PLAYER,
            [1.5, -60.0, -31.25],
            [30.0, 10.0],
            GameMode::Creative,
            "minecraft:overworld",
        )
    }

    fn item(name: &str, count: i32) -> ItemStack {
        ItemStack::new(item_by_name(name).unwrap(), count)
    }

    fn nbt(player: &PlayerData) -> Compound {
        read_named(&mut player.encode().unwrap().as_slice(), NBT_LIMITS)
            .unwrap()
            .1
    }

    fn read_nbt(root: &Compound) -> Result<PlayerData, Error> {
        let mut bytes = Vec::new();
        write_named(&mut bytes, "", root).unwrap();
        PlayerData::decode(&bytes)
    }

    #[test]
    fn ordinary_inventory_checkpoint_preserves_unedited_native_entries_and_equipment() {
        let unchanged = Compound::new()
            .with("Slot", 9i8)
            .with("id", "minecraft:stone")
            .with("components", Compound::new());
        let legacy = Compound::new().with("Slot", 100i8).with("id", "minecraft:stone");
        let edited = Compound::new()
            .with("id", "minecraft:apple")
            .with("count", 2i32)
            .with("Slot", 0i8);
        let equipment = Compound::new().with("offhand", Compound::new().with("id", "minecraft:shield"));
        let mut root = nbt(&sample());
        root.insert(
            "Inventory",
            List::Compound(vec![unchanged.clone(), legacy.clone(), edited]),
        );
        root.insert("equipment", equipment.clone());
        let mut player = read_nbt(&root).unwrap();
        player
            .inventory
            .set(crate::game::inventory::HOTBAR_START, Some(item("apple", 6)));
        player
            .inventory
            .set(crate::game::inventory::HOTBAR_START + 1, Some(item("stone", 5)));
        let reopened = PlayerData::decode_gzip(&player.encode_gzip().unwrap()).unwrap();
        let actual = nbt(&reopened);
        let Some(Tag::List(List::Compound(entries))) = actual.get("Inventory") else {
            panic!("expected persisted inventory");
        };
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0], unchanged);
        assert_eq!(entries[1], legacy);
        assert_eq!(entries[2].get("Slot"), Some(&Tag::Byte(0)));
        assert_eq!(entries[2].get("count"), Some(&Tag::Int(6)));
        assert_eq!(entries[3].get("Slot"), Some(&Tag::Byte(1)));
        assert_eq!(entries[3].get("count"), Some(&Tag::Int(5)));
        assert_eq!(actual.get_compound("equipment"), Some(&equipment));
    }

    #[test]
    fn equipment_checkpoint_preserves_other_raw_slots_and_legacy_location() {
        let main = Compound::new().with("Slot", 0i8).with("id", "minecraft:apple");
        let boots = Compound::new().with("Slot", 100i8).with("id", "minecraft:stone");
        let head = Compound::new()
            .with("id", "minecraft:stone")
            .with("components", Compound::new());
        let inventory = List::Compound(vec![main.clone(), boots]);
        let equipment = Compound::new()
            .with("head", head.clone())
            .with("offhand", Compound::new().with("id", "minecraft:shield"));
        let mut root = nbt(&sample());
        root.insert("Inventory", inventory);
        root.insert("equipment", equipment);
        let mut player = read_nbt(&root).unwrap();
        player.inventory.set(8, Some(item("apple", 2)));
        player.inventory.set(OFFHAND, None);
        player.inventory.set(6, Some(item("stone", 1)));
        let reopened = PlayerData::decode_gzip(&player.encode_gzip().unwrap()).unwrap();
        let actual = nbt(&reopened);
        let Some(Tag::List(List::Compound(entries))) = actual.get("Inventory") else {
            panic!("expected persisted inventory");
        };
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0], main);
        assert_eq!(entries[1].get("Slot"), Some(&Tag::Byte(100)));
        assert_eq!(entries[1].get_str("id"), Some("minecraft:apple"));
        let equipment = actual.get_compound("equipment").unwrap();
        assert_eq!(equipment.get_compound("head"), Some(&head));
        assert!(equipment.get("offhand").is_none());
        assert!(equipment.get("feet").is_none());
        assert_eq!(
            equipment.get_compound("chest").unwrap().get_str("id"),
            Some("minecraft:stone")
        );
    }

    #[test]
    fn omitted_player_defaults_survive_unrelated_checkpoint_until_changed() {
        let mut root = nbt(&sample());
        root.remove("SelectedItemSlot");
        root.remove("playerGameType");
        let mut raw = Vec::new();
        write_named(&mut raw, "", &root).unwrap();
        let mut player = PlayerData::decode(&raw).unwrap();
        assert_eq!(player.game_mode, GameMode::Survival);
        assert_eq!(player.inventory.selected(), 0);
        assert_eq!(player.encode().unwrap(), raw);

        player.position[0] += 1.0;
        let mut saved = PlayerData::decode_gzip(&player.encode_gzip().unwrap()).unwrap();
        assert_eq!(saved.position, player.position);
        let retained = nbt(&saved);
        assert!(retained.get("SelectedItemSlot").is_none());
        assert!(retained.get("playerGameType").is_none());

        saved.game_mode = GameMode::Creative;
        saved.inventory.select(3);
        let modified = nbt(&saved);
        assert_eq!(modified.get("SelectedItemSlot"), Some(&Tag::Int(3)));
        assert_eq!(modified.get("playerGameType"), Some(&Tag::Int(1)));
    }

    #[test]
    fn prepared_main_inventory_update_preserves_raw_equipment_state_and_untouched_provenance() {
        let mut root = nbt(&sample());
        let hotbar = Compound::new()
            .with("Slot", Tag::Byte(0))
            .with("id", "minecraft:granite")
            .with("components", Compound::new());
        let old_main = Compound::new()
            .with("Slot", Tag::Byte(9))
            .with("id", "minecraft:stone")
            .with("count", Tag::Int(5));
        let legacy_boots = Compound::new()
            .with("Slot", Tag::Byte(100))
            .with("id", "minecraft:iron_boots")
            .with("components", Compound::new());
        let equipment = Compound::new().with(
            "offhand",
            Compound::new()
                .with("id", "minecraft:shield")
                .with("components", Compound::new()),
        );
        root.insert(
            "Inventory",
            List::Compound(vec![hotbar.clone(), legacy_boots.clone(), old_main]),
        );
        root.insert("equipment", equipment);
        root.insert("future", "untouched");
        let mut data = read_nbt(&root).unwrap();

        // Simulate inventory provenance on an unchanged tracked slot.
        data.inventory.set(36, None);
        assert!(data.inventory.insert_plain(item("granite", 1)).is_none());
        let token = data.inventory.plan_plain_drop(false).unwrap();
        let mut expected = [None; 36];
        expected[0] = Some(item("stone", 5));
        expected[27] = Some(item("granite", 1));
        let mut updated = expected;
        updated[0] = None;
        updated[35] = Some(item("dirt", 3));
        assert!(!data.replace_plain_main_inventory(&updated, &expected));
        let mut invalid = updated;
        invalid[0] = Some(item("stone", 65));
        assert!(!data.replace_plain_main_inventory(&expected, &invalid));
        assert!(data.replace_plain_main_inventory(&expected, &expected));
        assert_eq!(nbt(&data), root);
        assert!(data.replace_plain_main_inventory(&expected, &updated));
        assert_eq!(data.inventory.plan_plain_drop(false), Some(token));
        let added = Compound::new()
            .with("id", "minecraft:dirt")
            .with("count", Tag::Int(3))
            .with("Slot", Tag::Byte(8));
        root.insert("Inventory", List::Compound(vec![hotbar, legacy_boots, added]));
        assert_eq!(nbt(&data), root);
        let back = PlayerData::decode_gzip(&data.encode_gzip().unwrap()).unwrap();
        assert_eq!(slots(&back.inventory)[9..OFFHAND], updated[..]);
        assert_eq!(back.inventory.get(8), Some(item("iron_boots", 1)));
        assert_eq!(back.inventory.get(OFFHAND), Some(item("shield", 1)));
    }

    #[test]
    fn prepared_main_inventory_rejects_nonempty_components_duplicates_and_untracked_changes() {
        let empty = [None; 36];
        assert!(!sample().replace_plain_main_inventory(&empty, &empty));
        let mut root = nbt(&sample());
        let stack = Compound::new()
            .with("Slot", Tag::Byte(0))
            .with("id", "minecraft:wooden_pickaxe")
            .with("count", Tag::Int(1));
        let with_components = stack.clone().with(
            "components",
            Compound::new().with("minecraft:damage", Tag::Int(0)),
        );
        root.insert("Inventory", List::Compound(vec![with_components]));
        let mut data = read_nbt(&root).unwrap();
        let mut expected = empty;
        expected[27] = Some(item("wooden_pickaxe", 1));
        assert!(data.inventory_supported());
        assert!(data.retained_plain_main_inventory().is_none());
        assert!(!data.replace_plain_main_inventory(&expected, &empty));
        assert_eq!(nbt(&data), root);

        root.insert("Inventory", List::Compound(vec![stack]));
        let mut data = read_nbt(&root).unwrap();
        data.inventory.set(9, Some(item("stone", 2)));
        assert!(!data.replace_plain_main_inventory(&expected, &empty));

        let mut raw = Vec::new();
        write_named(&mut raw, "", &root).unwrap();
        let count = b"\x03\x00\x05count\x00\x00\x00\x01";
        let at = raw
            .windows(count.len())
            .position(|window| window == count)
            .unwrap();
        raw.splice(at..at, count.iter().copied());
        let mut data = PlayerData::decode(&raw).unwrap();
        assert!(data.inventory_supported());
        assert!(data.retained_plain_main_inventory().is_none());
        assert!(!data.replace_plain_main_inventory(&expected, &empty));
        assert!(matches!(data.encode(), Err(Error::DuplicateNbtKeys)));
    }

    #[test]
    fn saved_vitals_are_opt_in_and_have_exact_java_tags() {
        let mut player = sample();
        assert_eq!(player.saved_vitals().unwrap(), None);
        let before = nbt(&player);
        let vitals = Vitals::from_saved(13.25, 17, -0.0, 3.125).unwrap();
        player.set_saved_vitals(vitals);
        assert_eq!(player.saved_vitals().unwrap(), Some(vitals));

        let mut expected = before;
        expected.insert("Health", Tag::Float(13.25));
        expected.insert("foodLevel", Tag::Int(17));
        expected.insert("foodSaturationLevel", Tag::Float(-0.0));
        expected.insert("foodExhaustionLevel", Tag::Float(3.125));
        assert_eq!(nbt(&player), expected);
        let encoded = player.encode_gzip().unwrap();
        let mut loaded = PlayerData::decode_gzip(&encoded).unwrap();
        let read = loaded.saved_vitals().unwrap().unwrap();
        assert_eq!(read, vitals);
        assert_eq!(read.snapshot().saturation.to_bits(), (-0.0_f32).to_bits());
        loaded.rotation[0] += 1.0; // No vitals override: do not normalize the document.
        for key in [
            "Health",
            "foodLevel",
            "foodSaturationLevel",
            "foodExhaustionLevel",
        ] {
            assert_eq!(nbt(&loaded).get(key), expected.get(key));
        }

        let mut dead = vitals;
        dead.hurt_lethal(20.0);
        player.set_saved_vitals(dead);
        assert_eq!(player.saved_vitals().unwrap(), Some(vitals));
    }

    #[test]
    fn partial_wrong_type_and_out_of_bounds_vitals_remain_raw_without_opt_in() {
        let mut root = nbt(&sample());
        root.insert("Health", Tag::Float(0.0));
        let mut partial = read_nbt(&root).unwrap();
        assert!(matches!(partial.saved_vitals(), Err(Error::Invalid("foodLevel"))));
        partial.position[0] += 1.0;
        let passive = nbt(&partial);
        assert_eq!(passive.get("Health"), Some(&Tag::Float(0.0)));
        assert_eq!(passive.get("foodLevel"), None);

        root.insert("foodLevel", Tag::Short(20));
        root.insert("foodSaturationLevel", Tag::Float(5.5));
        root.insert("foodExhaustionLevel", Tag::Float(1.0));
        let mut wrong_type = read_nbt(&root).unwrap();
        assert!(matches!(
            wrong_type.saved_vitals(),
            Err(Error::Invalid("foodLevel"))
        ));
        wrong_type.inventory.set_known(36, Some(item("stone", 5)));
        let passive = nbt(&wrong_type);
        for key in [
            "Health",
            "foodLevel",
            "foodSaturationLevel",
            "foodExhaustionLevel",
        ] {
            assert_eq!(passive.get(key), root.get(key));
        }

        root.insert("foodLevel", Tag::Int(20));
        assert!(matches!(
            read_nbt(&root).unwrap().saved_vitals(),
            Err(Error::Invalid("vitals values"))
        ));
        let nan = f32::from_bits(0x7fc0_0421);
        root.insert("Health", Tag::Float(nan));
        let mut invalid = read_nbt(&root).unwrap();
        assert!(matches!(
            invalid.saved_vitals(),
            Err(Error::Invalid("vitals values"))
        ));
        invalid.position[2] += 12.0;
        let passive = nbt(&invalid);
        let Some(Tag::Float(saved_nan)) = passive.get("Health") else {
            panic!("raw Float changed type");
        };
        assert_eq!(saved_nan.to_bits(), nan.to_bits());
    }

    #[test]
    fn snapshot_clone_shares_the_immutable_nbt_template() {
        let mut root = nbt(&sample());
        root.insert("unmodeled", List::Byte(vec![7; 64 * 1024]));
        let loaded = read_nbt(&root).unwrap();
        let mut copy = loaded.clone();
        assert!(Arc::ptr_eq(&loaded.original, &copy.original));
        copy.position[0] += 12.0;
        assert_ne!(copy.position, loaded.position);
        assert!(Arc::ptr_eq(&loaded.original, &copy.original));
        assert_eq!(nbt(&copy).get("unmodeled"), root.get("unmodeled"));
    }

    #[test]
    fn canonical_named_nbt_and_gzip_round_trip() {
        let mut player = sample();
        player.inventory.select(8);
        player.inventory.set_known(44, Some(item("stone", 27)));
        player.inventory.set_known(9, Some(item("spruce_log", 12)));
        player.inventory.set_known(5, Some(item("iron_helmet", 1)));
        player.inventory.set_known(OFFHAND, Some(item("shield", 1)));

        let bytes = player.encode_gzip().unwrap();
        assert_eq!(&bytes[..3], &[0x1f, 0x8b, 8]);
        let back = PlayerData::decode_gzip(&bytes).unwrap();
        assert_eq!(back.uuid(), PLAYER);
        assert_eq!(back.position, player.position);
        assert_eq!(back.rotation, player.rotation);
        assert_eq!(back.game_mode, GameMode::Creative);
        assert_eq!(back.dimension, "minecraft:overworld");
        assert_eq!(slots(&back.inventory), slots(&player.inventory));
        assert_eq!(back.inventory.selected(), 8);
        assert!(back.inventory_supported());

        let root = nbt(&player);
        assert_eq!(root.get("DataVersion"), Some(&Tag::Int(4671)));
        assert_eq!(
            root.get("UUID"),
            Some(&Tag::IntArray(vec![643097539, 353187927, -1541010668, 395748576]))
        );
        assert_eq!(root.get("SelectedItemSlot"), Some(&Tag::Int(8)));
        let Some(Tag::List(List::Compound(inventory))) = root.get("Inventory") else {
            panic!("expected Inventory list");
        };
        assert_eq!(inventory.len(), 2);
        assert_eq!(inventory[0].get("Slot"), Some(&Tag::Byte(8)));
        assert_eq!(inventory[0].get_str("id"), Some("minecraft:stone"));
        assert_eq!(inventory[0].get("count"), Some(&Tag::Int(27)));
        assert_eq!(inventory[1].get("Slot"), Some(&Tag::Byte(9)));
        let equipment = root.get_compound("equipment").unwrap();
        assert_eq!(
            equipment.get_compound("offhand").unwrap().get_str("id"),
            Some("minecraft:shield")
        );
        assert_eq!(
            equipment.get_compound("head").unwrap().get_str("id"),
            Some("minecraft:iron_helmet")
        );
    }

    #[test]
    fn supported_pickaxe_wear_round_trips_without_granting_trust() {
        let mut player = sample();
        let worn = item("golden_pickaxe", 1).with_damage(31);
        player.inventory.set_known(36, Some(worn));
        player.inventory.set_known(37, Some(item("stone_pickaxe", 1)));
        let first = nbt(&player);
        let mut loaded = read_nbt(&first).unwrap();
        assert!(loaded.inventory_supported());
        assert_eq!(loaded.inventory.get(36), Some(worn));
        assert!(loaded.inventory.selected_pickaxe().is_none());
        loaded.inventory.set_known(38, Some(item("stone", 1)));
        let rewritten = nbt(&loaded);
        let Some(Tag::List(List::Compound(items))) = rewritten.get("Inventory") else {
            panic!("expected Inventory list")
        };
        let damage = Compound::new().with("minecraft:damage", 31i32);
        assert_eq!(items[0].get_compound("components"), Some(&damage));
        assert!(items[1].get("components").is_none());
        assert_eq!(read_nbt(&rewritten).unwrap().inventory.get(36), Some(worn));
    }

    #[test]
    fn rejects_noncanonical_pickaxe_components_and_invalid_wear() {
        let base = Compound::new()
            .with("id", "minecraft:golden_pickaxe")
            .with("count", 1i32);
        for components in [
            Compound::new().with("minecraft:damage", -1i32),
            Compound::new().with("minecraft:damage", 32i32),
            Compound::new().with("minecraft:damage", 65_536i32),
            Compound::new().with("minecraft:damage", 3i8),
            Compound::new().with("damage", 3i32),
            Compound::new()
                .with("minecraft:damage", 3i32)
                .with("minecraft:unbreakable", Compound::new()),
        ] {
            assert!(read_stack(&base.clone().with("components", components)).is_none());
        }
        assert!(
            read_stack(
                &base
                    .with("count", 2i32)
                    .with("components", Compound::new().with("minecraft:damage", 3i32))
            )
            .is_none()
        );
        assert!(write_stack(item("golden_pickaxe", 1).with_damage(32)).is_err());
        assert!(write_stack(item("shield", 1).with_damage(1)).is_err());
        assert!(write_stack(item("golden_pickaxe", 2).with_damage(1)).is_err());
    }

    #[test]
    fn keeps_unknown_metadata_and_never_replaces_unmodeled_stacks() {
        let mut root = nbt(&sample());
        let inventory_nbt = List::Compound(vec![
            Compound::new()
                .with("Slot", 0i8)
                .with("id", "minecraft:shield")
                .with("count", 1i32)
                .with("components", Compound::new().with("minecraft:damage", 37i32)),
        ]);
        root.insert("Inventory", inventory_nbt.clone());
        root.insert(
            "EnderItems",
            List::Compound(vec![Compound::new().with("arbitrary", 79i32)]),
        );
        root.insert("MoreCoreFixtureExtra", "keep 🪣");
        let mut player = read_nbt(&root).unwrap();
        assert!(!player.inventory_supported());
        player.position[0] = 100.0;
        player.inventory.select(5);
        let back = nbt(&player);
        assert_eq!(back.get("Inventory"), Some(&Tag::List(inventory_nbt)));
        assert_eq!(back.get("EnderItems"), root.get("EnderItems"));
        assert_eq!(back.get("MoreCoreFixtureExtra"), root.get("MoreCoreFixtureExtra"));
        assert_eq!(back.get("SelectedItemSlot"), Some(&Tag::Int(5)));
        player.inventory.set_known(36, Some(item("stone", 1)));
        assert!(matches!(player.encode(), Err(Error::UnsupportedInventory)));
    }

    #[test]
    fn reads_canonical_files_with_legacy_equipment_slot_numbers() {
        let mut root = nbt(&sample());
        root.insert(
            "Inventory",
            List::Compound(vec![
                Compound::new()
                    .with("Slot", 100i8)
                    .with("id", "minecraft:iron_boots"),
                Compound::new()
                    .with("Slot", 103i8)
                    .with("id", "minecraft:iron_helmet"),
                Compound::new()
                    .with("Slot", -106i8)
                    .with("id", "minecraft:shield"),
            ]),
        );
        let player = read_nbt(&root).unwrap();
        assert!(player.inventory_supported());
        assert_eq!(player.inventory.get(8), Some(item("iron_boots", 1)));
        assert_eq!(player.inventory.get(5), Some(item("iron_helmet", 1)));
        assert_eq!(player.inventory.get(OFFHAND), Some(item("shield", 1)));
    }

    #[test]
    fn offline_profile_gzip_rejects_suffix_and_extra_member_without_changing_live_decoder() {
        let data = sample();
        let gzip = data.encode_gzip().unwrap();
        let parsed = PlayerData::decode_gzip_single_member(&gzip).unwrap();
        assert_eq!(parsed.encode().unwrap(), data.encode().unwrap());

        let mut suffixed = gzip.clone();
        suffixed.extend_from_slice(b"ordinary external note");
        suffixed.extend_from_slice(&gzip[gzip.len() - 4..]);
        let concatenated = [gzip.as_slice(), gzip.as_slice()].concat();
        for bytes in [suffixed, concatenated] {
            let legacy = PlayerData::decode_gzip(&bytes).unwrap();
            assert_eq!(legacy.encode().unwrap(), parsed.encode().unwrap());
            assert!(matches!(
                PlayerData::decode_gzip_single_member(&bytes),
                Err(Error::TrailingGzip)
            ));
        }
        assert!(PlayerData::decode_gzip_single_member(&gzip[..gzip.len() - 1]).is_err());
    }

    #[test]
    fn rejects_version_malformed_nbt_gzip_and_oversize_footer() {
        let mut root = nbt(&sample());
        root.insert("DataVersion", ProtocolVersion::V1_21_4.data_version());
        assert!(matches!(read_nbt(&root), Err(Error::UnsupportedVersion(4189))));
        let mut invalid = sample();
        invalid.position[2] = f64::NAN;
        assert!(matches!(invalid.encode(), Err(Error::Invalid("Pos"))));
        let mut bytes = sample().encode().unwrap();
        bytes.push(0);
        assert!(matches!(
            PlayerData::decode(&bytes),
            Err(Error::Invalid("trailing bytes after NBT"))
        ));
        assert!(matches!(PlayerData::decode_gzip(&[]), Err(Error::Gzip)));
        let mut bytes = sample().encode_gzip().unwrap();
        let size_start = bytes.len() - 4;
        bytes[size_start..].copy_from_slice(&((MAX_NBT_BYTES + 1) as u32).to_le_bytes());
        assert!(matches!(PlayerData::decode_gzip(&bytes), Err(Error::TooLarge)));
    }

    #[cfg(unix)]
    #[test]
    fn durable_inventory_observation_refuses_detached_identical_profile() {
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "morecore-inventory-observe-{:016x}",
            rand::random::<u64>()
        ));
        fs::create_dir(&dir).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let data = sample();
        let uuid = data.uuid();
        let profile = dir.join(format!("{}.dat", uuid_string(uuid)));
        let detached = dir.join("old-profile.dat");
        let raw = data.encode().unwrap();
        let compressed = compress_gzip_image(&raw).unwrap();
        fs::write(&profile, &compressed).unwrap();

        let result = read_persisted_inventory_image_with_fence(&dir, uuid, |file, parent| {
            fs::rename(&profile, &detached)?;
            fs::write(&profile, &compressed)?;
            sync_inventory_observation(file, parent)
        });
        assert!(matches!(
            result,
            Err(Error::Invalid(
                "playerdata participant replaced during durability fence"
            ))
        ));
        assert_eq!(fs::read(&profile).unwrap(), compressed);
        assert_eq!(fs::read(&detached).unwrap(), compressed);
        assert_eq!(read_persisted_inventory_image(&dir, uuid).unwrap(), raw);
    }

    #[cfg(unix)]
    #[test]
    fn published_inventory_image_refuses_identical_replacement_at_final_fence() {
        let dir = std::env::temp_dir().join(format!(
            "morecore-inventory-publish-{:016x}",
            rand::random::<u64>()
        ));
        fs::create_dir(&dir).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let published = dir.join("profile.dat");
        let detached = dir.join("detached.dat");
        let bytes = b"identical data";
        let result = sync_replace_playerdata_with_fence(&dir, &published, "profile", bytes, |parent| {
            fs::rename(&published, &detached)?;
            fs::write(&published, bytes)?;
            parent.sync_all()
        });
        assert!(matches!(
            result,
            Err(Error::Invalid(
                "published playerdata participant detached during durability fence"
            ))
        ));
        assert_eq!(fs::read(&published).unwrap(), bytes);
        assert_eq!(fs::read(&detached).unwrap(), bytes);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn exact_persisted_inventory_image_rejects_stale_uuid_and_unrelated_mutations() {
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "morecore-exact-playerdata-{:016x}",
            rand::random::<u64>()
        ));
        fs::create_dir(&dir).unwrap();
        let data = sample();
        let uuid = data.uuid();
        let path = dir.join(format!("{}.dat", uuid_string(uuid)));
        let player_before = [None; 36];
        let mut player_after = player_before;
        player_after[35] = Some(item("stone", 7));

        let mut root = nbt(&data);
        root.insert("future", "kept");
        let mut pre = Vec::new();
        write_named(&mut pre, "native-root", &root).unwrap();
        fs::write(&path, compress_gzip_image(&pre).unwrap()).unwrap();
        assert_eq!(read_persisted_inventory_image(&dir, uuid).unwrap(), pre);
        let mut updated = PlayerData::decode(&pre).unwrap();
        assert!(updated.replace_plain_main_inventory(&player_before, &player_after));
        let post = updated.encode().unwrap();
        let digest = Sha256::digest(&pre).into();
        assert!(replace_persisted_inventory_image(&dir, uuid, [0; 32], &post).is_err());
        let mut foreign = updated.clone();
        foreign.uuid ^= 1;
        assert!(matches!(
            replace_persisted_inventory_image(&dir, uuid, digest, &foreign.encode().unwrap()),
            Err(Error::WrongPlayer)
        ));
        let mut unrelated = updated.clone();
        unrelated.position[0] += 1.0;
        assert!(replace_persisted_inventory_image(&dir, uuid, digest, &unrelated.encode().unwrap()).is_err());
        assert_eq!(read_persisted_inventory_image(&dir, uuid).unwrap(), pre);
        replace_persisted_inventory_image(&dir, uuid, digest, &post).unwrap();
        assert_eq!(read_persisted_inventory_image(&dir, uuid).unwrap(), post);
        assert!(replace_persisted_inventory_image(&dir, uuid, digest, &post).is_err());

        // A post-image from a different envelope cannot introduce an
        // optional slot tag that was absent from the actual pre-image.
        root.remove("SelectedItemSlot");
        let mut pre = Vec::new();
        write_named(&mut pre, "native-root", &root).unwrap();
        fs::write(&path, compress_gzip_image(&pre).unwrap()).unwrap();
        assert_eq!(read_persisted_inventory_image(&dir, uuid).unwrap(), pre);
        assert!(replace_persisted_inventory_image(&dir, uuid, Sha256::digest(&pre).into(), &post).is_err());
        assert_eq!(read_persisted_inventory_image(&dir, uuid).unwrap(), pre);

        // A symlink or missing participant is not an invitation to create a new save.
        let other = dir.join("other.dat");
        fs::rename(&path, &other).unwrap();
        assert!(read_persisted_inventory_image(&dir, uuid).is_err());
        std::os::unix::fs::symlink(&other, &path).unwrap();
        assert!(read_persisted_inventory_image(&dir, uuid).is_err());
        assert!(replace_persisted_inventory_image(&dir, uuid, Sha256::digest(&pre).into(), &post).is_err());
        assert_eq!(read_inventory_image(&other).unwrap().1, pre);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn ordinary_playerdata_never_reads_or_overwrites_linked_storage() {
        use std::os::unix::fs::symlink;

        let root = std::env::temp_dir().join(format!("morecore-playerdata-{:016x}", rand::random::<u64>()));
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        fs::create_dir(&root).unwrap();
        let _cleanup = Cleanup(root.clone());
        let ordinary = root.join("playerdata");
        let external = root.join("external");
        let player = sample();
        player.save(&external).unwrap();
        let name = format!("{}.dat", uuid_string(PLAYER));
        let target = external.join(&name);
        let bytes = fs::read(&target).unwrap();
        let path = ordinary.join(name);
        let try_profiles = || {
            assert!(matches!(
                PlayerData::load(&ordinary, PLAYER),
                Err(Error::Invalid(_))
            ));
            assert!(matches!(player.save(&ordinary), Err(Error::Invalid(_))));
            assert_eq!(fs::read(&target).unwrap(), bytes);
        };

        symlink(&external, &ordinary).unwrap();
        try_profiles();
        assert_eq!(fs::read_link(&ordinary).unwrap(), external);
        fs::remove_file(&ordinary).unwrap();
        fs::create_dir(&ordinary).unwrap();
        symlink(&target, &path).unwrap();
        try_profiles();
        assert_eq!(fs::read_link(&path).unwrap(), target);
        fs::remove_file(&path).unwrap();
        let missing = root.join("absent.dat");
        symlink(&missing, &path).unwrap();
        try_profiles();
        assert_eq!(fs::read_link(&path).unwrap(), missing);
        assert!(!missing.exists());
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        try_profiles();
        assert!(path.is_dir());
        assert_eq!(fs::read_dir(&ordinary).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn managed_profile_load_refuses_identical_replacement_during_read() {
        let dir = std::env::temp_dir().join(format!("morecore-player-read-{:016x}", rand::random::<u64>()));
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let player = sample();
        player.save_if_changed(&dir).unwrap();
        let path = dir.join(format!("{}.dat", uuid_string(PLAYER)));
        let detached = dir.join("detached.dat");
        let before = fs::read(&path).unwrap();
        let error = PlayerData::load_with_image_from(&dir, PLAYER, |file, _| {
            let mut bytes = Vec::new();
            let mut reader = file;
            reader.read_to_end(&mut bytes)?;
            fs::rename(&path, &detached)?;
            fs::write(&path, &bytes)?;
            Ok(bytes)
        })
        .unwrap_err();
        assert!(matches!(
            error,
            Error::Invalid("playerdata file changed while loading")
        ));
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(fs::read(&detached).unwrap(), before);
        assert_eq!(
            PlayerData::load(&dir, PLAYER).unwrap().unwrap().position,
            player.position
        );
    }

    #[cfg(unix)]
    #[test]
    fn profile_checkpoint_can_confirm_visible_replacement_without_rewriting() {
        use std::os::unix::fs::MetadataExt;

        let dir = std::env::temp_dir().join(format!("morecore-player-fence-{:016x}", rand::random::<u64>()));
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let mut player = sample();
        player.save_if_changed(&dir).unwrap();
        player.position[0] += 1.0;
        let error = player
            .save_if_changed_with_fence(&dir, |path| {
                assert_eq!(path, dir);
                assert_eq!(
                    PlayerData::load(path, PLAYER).unwrap().unwrap().position,
                    player.position
                );
                Err(io::Error::other("fixture directory fence failure"))
            })
            .unwrap_err();
        assert!(matches!(error, Error::Io(e) if e.to_string() == "fixture directory fence failure"));
        let path = dir.join(format!("{}.dat", uuid_string(PLAYER)));
        let replaced = fs::metadata(&path).unwrap();
        let image = fs::read(&path).unwrap();
        player
            .save_if_changed_with_fence(&dir, |dir_path| {
                assert_eq!(fs::metadata(&path)?.ino(), replaced.ino());
                sync_playerdata_directory(dir_path)
            })
            .unwrap();
        assert_eq!(fs::read(path).unwrap(), image);
    }

    #[cfg(unix)]
    #[test]
    fn unchanged_checkpoint_rejects_identical_replacement_of_synced_profile() {
        let dir = std::env::temp_dir().join(format!(
            "morecore-player-checkpoint-identity-{:016x}",
            rand::random::<u64>()
        ));
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let profile = dir.join(format!("{}.dat", uuid_string(PLAYER)));
        let retired = dir.join("retired.dat");
        let player = sample();
        player.save(&dir).unwrap();
        let image = fs::read(&profile).unwrap();

        let result = player.save_if_changed_with_fence(&dir, |path| {
            fs::rename(&profile, &retired)?;
            fs::write(&profile, &image)?;
            sync_playerdata_directory(path)
        });
        assert!(matches!(
            result,
            Err(Error::Invalid(
                "playerdata replaced before checkpoint confirmation"
            ))
        ));
        assert_eq!(fs::read(&retired).unwrap(), image);
        assert_eq!(fs::read(&profile).unwrap(), image);
        player.save_if_changed(&dir).unwrap();
        assert_eq!(fs::read(profile).unwrap(), image);
    }

    #[cfg(unix)]
    #[test]
    fn checkpoint_rejects_identical_replacement_of_newly_synced_profile() {
        let dir = std::env::temp_dir().join(format!(
            "morecore-player-checkpoint-new-inode-{:016x}",
            rand::random::<u64>()
        ));
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let profile = dir.join(format!("{}.dat", uuid_string(PLAYER)));
        let retired = dir.join("retired.dat");
        let player = sample();
        let result = player.save_if_changed_with_fence(&dir, |path| {
            let image = fs::read(&profile)?;
            fs::rename(&profile, &retired)?;
            fs::write(&profile, image)?;
            sync_playerdata_directory(path)
        });
        assert!(matches!(
            result,
            Err(Error::Invalid(
                "playerdata replaced before checkpoint confirmation"
            ))
        ));
        let image = fs::read(&profile).unwrap();
        assert_eq!(fs::read(&retired).unwrap(), image);
        player.save_if_changed(&dir).unwrap();
        assert_eq!(fs::read(profile).unwrap(), image);
    }

    #[test]
    fn checkpoint_rejects_foreign_player_image_after_directory_fence() {
        let dir = std::env::temp_dir().join(format!(
            "morecore-player-checkpoint-race-{:016x}",
            rand::random::<u64>()
        ));
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let profile = dir.join(format!("{}.dat", uuid_string(PLAYER)));

        for publish in [false, true] {
            let original = sample();
            original.save(&dir).unwrap();
            let original_bytes = fs::read(&profile).unwrap();
            let mut pending = original.clone();
            pending.position[0] += if publish { 1.0 } else { 0.0 };
            let mut foreign = original;
            foreign.position[0] += 2.0;
            let mut foreign_bytes = None;

            let result = pending.save_if_changed_with_fence(&dir, |path| {
                assert_eq!(
                    PlayerData::load(path, PLAYER).unwrap().unwrap().position,
                    pending.position
                );
                if !publish {
                    assert_eq!(fs::read(&profile)?, original_bytes);
                }
                foreign.save(path).unwrap();
                foreign_bytes = Some(fs::read(&profile)?);
                Ok(())
            });
            assert!(matches!(
                result,
                Err(Error::Invalid(
                    "playerdata changed before checkpoint confirmation"
                ))
            ));
            assert_eq!(fs::read(&profile).unwrap(), foreign_bytes.unwrap());
            assert_eq!(
                PlayerData::load(&dir, PLAYER).unwrap().unwrap().position,
                foreign.position
            );
        }
    }

    #[test]
    fn ambiguous_retained_player_nbt_is_not_loaded_or_checkpointed() {
        let dir = std::env::temp_dir().join(format!(
            "morecore-player-ambiguous-{:016x}",
            rand::random::<u64>()
        ));
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        fs::create_dir(&dir).unwrap();
        let _cleanup = Cleanup(dir.clone());
        let ordinary = sample();
        let path = dir.join(format!("{}.dat", uuid_string(PLAYER)));
        let fixture = nbt(&ordinary).with("Fixture", Tag::Byte(1));
        let mut raw = Vec::new();
        write_named(&mut raw, "", &fixture).unwrap();
        assert_eq!(raw.pop(), Some(0));
        let mut duplicate = Vec::new();
        write_named(&mut duplicate, "", &Compound::new().with("Fixture", Tag::Byte(2))).unwrap();
        raw.extend_from_slice(&duplicate[3..]); // append the named entry and root terminator.
        let compressed = compress_gzip_image(&raw).unwrap();
        fs::write(&path, &compressed).unwrap();

        // Offline inspection can still identify the ambiguous envelope, but cannot serialize it.
        let decoded = PlayerData::decode(&raw).unwrap();
        assert!(decoded.retained_duplicate_keys);
        assert!(matches!(decoded.encode(), Err(Error::DuplicateNbtKeys)));
        assert!(matches!(
            PlayerData::load(&dir, PLAYER),
            Err(Error::DuplicateNbtKeys)
        ));
        assert!(matches!(
            ordinary.save_if_changed(&dir),
            Err(Error::DuplicateNbtKeys)
        ));
        assert_eq!(fs::read(path).unwrap(), compressed);
    }

    struct VanillaPlayerFixture(PathBuf);

    impl Drop for VanillaPlayerFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn vanilla_player_fixture() -> (VanillaPlayerFixture, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("morecore-vanilla-player-{:016x}", rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        let cleanup = VanillaPlayerFixture(dir.clone());
        let path = dir.join(format!("{}.dat", uuid_string(PLAYER)));
        (cleanup, path)
    }

    fn run_vanilla_player_fixture(operation: &str, path: &Path) {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/PlayerDatInterop.java");
        let cp = std::env::var_os("MORECORE_VANILLA_CP").expect("set MORECORE_VANILLA_CP");
        let java = std::env::var_os("MORECORE_JAVA").unwrap_or_else(|| "java".into());
        let output = std::process::Command::new(&java)
            .current_dir(path.parent().unwrap())
            .arg("-XX:ActiveProcessorCount=2")
            .arg("--class-path")
            .arg(&cp)
            .arg(&fixture)
            .arg(operation)
            .arg(path)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "vanilla {operation} failed:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    #[ignore = "requires the local Mojang-mapped 1.21.11 classpath"]
    fn vanilla_player_dat_reopens_changed_hotbar_and_preserved_equipment() {
        let (fixture, path) = vanilla_player_fixture();
        let dir = &fixture.0;
        run_vanilla_player_fixture("write", &path);
        let mut player = PlayerData::load(dir, PLAYER).unwrap().unwrap();
        assert_eq!(player.position, [1.5, 64.0, -31.25]);
        assert_eq!(player.inventory.get(36), Some(item("stone", 12)));
        assert_eq!(player.inventory.get(OFFHAND), Some(item("shield", 1)));
        assert!(player.inventory_supported());
        let before = nbt(&player);
        let old_shield = before.get_compound("equipment").unwrap().get("offhand").unwrap();

        player.position[0] = -7.25;
        player.inventory.set_known(37, Some(item("apple", 6)));
        player.inventory.set_known(5, Some(item("iron_helmet", 1)));
        player.inventory.select(1);
        player.save_if_changed(dir).unwrap();
        let reopened = PlayerData::load(dir, PLAYER).unwrap().unwrap();
        assert_eq!(reopened.inventory.get(5), Some(item("iron_helmet", 1)));
        assert_eq!(
            nbt(&reopened).get_compound("equipment").unwrap().get("offhand"),
            Some(old_shield)
        );
        run_vanilla_player_fixture("verify", &path);
    }

    #[test]
    #[ignore = "requires the local Mojang-mapped 1.21.11 classpath"]
    fn vanilla_component_profile_survives_ordinary_position_checkpoint() {
        let (fixture, path) = vanilla_player_fixture();
        let dir = &fixture.0;
        run_vanilla_player_fixture("write-opaque", &path);
        let source = fs::read(&path).unwrap();
        let mut profile = PlayerData::load(dir, PLAYER).unwrap().unwrap();
        assert!(!profile.inventory_supported());
        assert_eq!(
            profile.offline_staging_blocker(),
            Some("no strict component-free inventory proof")
        );
        let before = nbt(&profile);
        let flags = profile.inspection_flags();
        assert!(flags.ender_items && flags.experience);
        let mut unsafe_edit = profile.clone();
        unsafe_edit.inventory.set_known(37, Some(item("apple", 6)));
        assert!(matches!(
            unsafe_edit.save_if_changed(dir),
            Err(Error::UnsupportedInventory)
        ));
        assert_eq!(fs::read(&path).unwrap(), source);

        profile.position[0] = -7.25;
        profile.inventory.select(2);
        profile.save_if_changed(dir).unwrap();
        let committed = fs::read(&path).unwrap();
        assert_ne!(committed, source);
        let reopened = PlayerData::load(dir, PLAYER).unwrap().unwrap();
        assert!(!reopened.inventory_supported());
        assert_eq!(reopened.position, [-7.25, 64.0, -31.25]);
        let after = nbt(&reopened);
        assert_eq!(after.get("SelectedItemSlot"), Some(&Tag::Int(2)));
        for key in [
            "Inventory",
            "equipment",
            "EnderItems",
            "XpLevel",
            "XpP",
            "FixtureRetained",
        ] {
            assert!(before.get(key).is_some(), "{key}");
            assert_eq!(after.get(key), before.get(key), "{key}");
        }
        run_vanilla_player_fixture("verify-opaque", &path);
        reopened.save_if_changed(dir).unwrap();
        assert_eq!(fs::read(&path).unwrap(), committed);
    }

    #[test]
    fn atomically_persists_by_uuid_and_rejects_mismatched_files() {
        let dir = std::env::temp_dir().join(format!("morecore-playerdata-{:016x}", rand::random::<u64>()));
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        assert!(PlayerData::load(&dir, PLAYER).unwrap().is_none());
        let path = dir.join("2654e3c3-150d-3857-a426-0b141796a4e0.dat");
        let mut player = sample();
        player.save(&dir).unwrap();
        assert!(path.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(fs::metadata(&dir).unwrap().permissions().mode() & 0o077, 0);
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
        }
        player.position[2] = 999.0;
        player.save(&dir).unwrap();
        let back = PlayerData::load(&dir, PLAYER).unwrap().unwrap();
        assert_eq!(back.position, player.position);
        let other_uuid = parse_uuid("00000000-0000-0000-0000-000000000001").unwrap();
        fs::copy(path, dir.join(format!("{}.dat", uuid_string(other_uuid)))).unwrap();
        assert!(matches!(
            PlayerData::load(&dir, other_uuid),
            Err(Error::WrongPlayer)
        ));
    }
}
