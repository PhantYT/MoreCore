//! CLI entry for the intentionally limited, read-only vanilla flat terrain importer.

use std::path::Path;

pub(crate) fn import_world(source: &Path, destination: &Path) -> Result<String, String> {
    morecore_server::game::persistent_level::import_flat_overworld(source, destination)
}

pub(crate) fn import_pregen(source: &Path, destination: &Path) -> Result<String, String> {
    morecore_server::game::persistent_level::import_pregen_overworld(source, destination)
}

pub(crate) fn import_dimension_at_spawn(
    source: &Path,
    destination: &Path,
    dimension: &str,
    spawn: [i32; 3],
) -> Result<String, String> {
    morecore_server::game::persistent_level::import_pregen_dimension(source, destination, dimension, spawn)
}

pub(crate) fn import_group(
    source: &Path,
    destination: &Path,
    overworld_spawn: Option<[i32; 3]>,
    nether_spawn: [i32; 3],
    end_spawn: [i32; 3],
) -> Result<String, String> {
    morecore_server::game::persistent_level::import_pregen_group_at_spawns(
        source,
        destination,
        overworld_spawn,
        nether_spawn,
        end_spawn,
    )
}

pub(crate) fn check_spawn(source: &Path, dimension: &str, spawn: [i32; 3]) -> Result<String, String> {
    morecore_server::game::persistent_level::check_pregen_spawn(source, dimension, spawn)
}

pub(crate) fn check_saved_spawn(source: &Path) -> Result<String, String> {
    morecore_server::game::persistent_level::check_pregen_saved_spawn(source)
}

pub(crate) fn find_spawn_column(source: &Path, dimension: &str, x: i32, z: i32) -> Result<String, String> {
    morecore_server::game::persistent_level::find_pregen_spawn_column(source, dimension, x, z)
}

pub(crate) fn find_spawn_near(source: &Path, dimension: &str, coords: [i32; 3]) -> Result<String, String> {
    morecore_server::game::persistent_level::find_pregen_spawn_near(source, dimension, coords)
}

pub(crate) fn find_spawn_nearby(source: &Path, dimension: &str, coords: [i32; 3]) -> Result<String, String> {
    morecore_server::game::persistent_level::find_pregen_spawn_nearby(source, dimension, coords)
}
