//! Built-in commands (console and players) and the command tree sent to clients.
//!
//! Players only see and may run commands allowed by their operator level, like vanilla: a command
//! above the level is reported as unknown.

use morecore_protocol::packets::commands::{CommandTree, Parser, StringKind};
use morecore_protocol::packets::play::{
    CommandSuggestions, GameEvent, InitializeWorldBorder, LookAnchor, LookAtEntity, PlayerAbilities,
    PlayerInfoUpdate, SetPlayerRotation, game_event, player_info,
};
use morecore_text::{ClickEvent, NamedColor, Text};
use morecore_types::{BlockPos, ChunkPos, Dimension, GameMode, ProtocolVersion};

use super::{Game, PlayerId, info_entry, join};
use crate::{
    config::ProxyMode,
    net::access::{AccessCommand, AccessResult, AccessTargetHints},
    profile::{GameProfile, is_valid_name, parse_uuid, uuid_string},
};

/// Who runs a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Console,
    /// Stable across region topology changes.
    Player(PlayerId),
}

struct Command {
    names: &'static [&'static str],
    level: u8,
    usage: &'static str,
}

const DAY_RULES: &[&str] = &["doDaylightCycle", "advance_time", "minecraft:advance_time"];
const WEATHER_RULES: &[&str] = &["doWeatherCycle", "advance_weather", "minecraft:advance_weather"];
const DATA_GET_FIELDS: &[&str] = &[
    "Pos",
    "Rotation",
    "SelectedItemSlot",
    "playerGameType",
    "Health",
    "Air",
    "foodLevel",
    "foodSaturationLevel",
    "foodExhaustionLevel",
    "XpTotal",
    "XpP",
    "XpLevel",
];
const BLOCK_DATA_GET_FIELDS: &[&str] = &["x", "y", "z"];
const TELEPORT_USAGE: &str = "/tp <x y z> [yaw pitch] | /tp <player> <target|x y z [yaw pitch|facing x y z|facing entity player [feet|eyes]]>";
const PREGEN_MIN_RADIUS: u32 = 1;
const PREGEN_MAX_RADIUS: u32 = 64;

const COMMANDS: &[Command] = &[
    Command {
        names: &["help", "?"],
        level: 0,
        usage: "/help [command]",
    },
    Command {
        names: &["list"],
        level: 0,
        usage: "/list [uuids]",
    },
    Command {
        names: &["version"],
        level: 0,
        usage: "/version",
    },
    Command {
        names: &["plugins", "pl"],
        level: 2,
        usage: "/plugins",
    },
    Command {
        names: &["tps", "mspt"],
        level: 0,
        usage: "/tps",
    },
    Command {
        names: &["me"],
        level: 0,
        usage: "/me <action>",
    },
    Command {
        names: &["msg", "tell", "w"],
        level: 0,
        usage: "/msg <player> <message>",
    },
    Command {
        names: &["teammsg", "tm"],
        level: 0,
        usage: "/teammsg <message>",
    },
    Command {
        names: &["gamemode"],
        level: 2,
        usage: "/gamemode <mode> [player]",
    },
    Command {
        names: &["defaultgamemode"],
        level: 2,
        usage: "/defaultgamemode <survival|creative|adventure|spectator>",
    },
    Command {
        names: &["tp", "teleport"],
        level: 2,
        usage: TELEPORT_USAGE,
    },
    Command {
        names: &["rotate"],
        level: 2,
        usage: "/rotate <online player|@s> <yaw pitch|facing x y z|facing entity player [feet|eyes]>",
    },
    Command {
        names: &["say"],
        level: 2,
        usage: "/say <message>",
    },
    Command {
        names: &["random"],
        level: 2,
        usage: "/random value|roll <min..max>",
    },
    Command {
        names: &["gamerule"],
        level: 2,
        usage: "/gamerule <doDaylightCycle|doWeatherCycle> [true|false]",
    },
    Command {
        names: &["spawnpoint"],
        level: 2,
        usage: "/spawnpoint [<online player|@s> [<x y z> [<yaw> [<pitch>]]]]",
    },
    Command {
        names: &["setworldspawn"],
        level: 2,
        usage: "/setworldspawn [<x y z> [<yaw> [<pitch>]]]",
    },
    Command {
        names: &["data"],
        level: 2,
        usage: "/data get <entity <online player|@s> <supported path>|block x y z <x|y|z>> [scale]",
    },
    Command {
        names: &["execute"],
        level: 2,
        usage: "/execute <if|unless> <block x y z id|blocks x1 y1 z1 x2 y2 z2 x y z all|masked|biome x y z id|dimension id|loaded x y z|entity player|data entity player path|data block x y z path|items entity player slot id|items block x y z slot id|score holder objective ...>",
    },
    Command {
        names: &["weather"],
        level: 2,
        usage: "/weather <clear|rain|thunder> [seconds|duration t/s/d]",
    },
    Command {
        names: &["tag"],
        level: 2,
        usage: "/tag <online player|@s> <add name|remove name|list>",
    },
    Command {
        names: &["team"],
        level: 2,
        usage: "/team <add id [JSON] | remove id | list | join id [holder|@s] | leave [holder|@s] | modify id field value>",
    },
    Command {
        names: &["scoreboard"],
        level: 2,
        usage: "/scoreboard <objectives ... | players list [holder] | players reset holder [objective] | players set|get|add|remove holder objective [score] | players operation target objective op source objective>",
    },
    Command {
        names: &["trigger"],
        level: 0,
        usage: "/trigger <objective> [add|set <signed 32-bit value>]",
    },
    Command {
        names: &["bossbar"],
        level: 2,
        usage: "/bossbar <add id JSON | remove id | list | get id field | set id field ...>",
    },
    Command {
        names: &["title"],
        level: 2,
        usage: "/title <player|@a|@s> <title|subtitle|actionbar|clear|reset|times> ...",
    },
    Command {
        names: &["kill"],
        level: 2,
        usage: "/kill [online Survival/Adventure player|@s] (experimental death)",
    },
    Command {
        names: &["clear"],
        level: 2,
        usage: "/clear <online player|@s> <cobblestone|dirt|glass|oak_log|stick|stone|torch> [exact count 0..64]",
    },
    Command {
        names: &["give"],
        level: 2,
        usage: "/give <online player|@s> <cobblestone|dirt|glass|oak_log|stick|stone|torch> [count 1..64]",
    },
    Command {
        names: &["clone"],
        level: 2,
        usage: "/clone <x1 y1 z1> <x2 y2 z2> <x y z> [replace|masked|filtered block] [normal] (up to 64 cells)",
    },
    Command {
        names: &["fill"],
        level: 2,
        usage: "/fill <x1 y1 z1> <x2 y2 z2> <plain block> [replace [<plain filter>]|keep|outline|hollow] (up to 64 cells)",
    },
    Command {
        names: &["setblock"],
        level: 2,
        usage: "/setblock <x y z> <air|andesite|cobblestone|diorite|dirt|glass|granite|stone> [replace|keep]",
    },
    Command {
        names: &["particle"],
        level: 2,
        usage: "/particle <crit|flame|happy_villager|heart|note|smoke> [x y z [dx dy dz speed count [normal|force [player|@a|@s]]]]",
    },
    Command {
        names: &["playsound"],
        level: 2,
        usage: "/playsound <sound> <source> <player|@a|@s> [x y z [volume [pitch [minVolume]]]]",
    },
    Command {
        names: &["stopsound"],
        level: 2,
        usage: "/stopsound <player|@a|@s> [source [sound] | * <sound>]",
    },
    Command {
        names: &["tellraw"],
        level: 2,
        usage: "/tellraw <player|@a|@s> <JSON text>",
    },
    Command {
        names: &["seed"],
        level: 2,
        usage: "/seed",
    },
    Command {
        names: &["experience", "xp"],
        level: 2,
        usage: "/experience query <player|@s> <points|levels> | /experience add <player|@s> <amount> [points|levels] | /experience set <player|@s> <amount> [points|levels]",
    },
    Command {
        names: &["difficulty"],
        level: 2,
        usage: "/difficulty [peaceful|easy|normal|hard]",
    },
    Command {
        names: &["worldborder"],
        level: 2,
        usage: "/worldborder get | /worldborder warning [distance|time [value]]",
    },
    Command {
        names: &["time"],
        level: 2,
        usage: "/time set <day|noon|night|midnight|duration> | /time add <duration> | /time query <day|daytime|gametime>",
    },
    Command {
        names: &["kick"],
        level: 3,
        usage: "/kick <player|@s> [reason]",
    },
    Command {
        names: &["whitelist"],
        level: 3,
        usage: "/whitelist <on|off|list|reload|add NAME_OR_UUID [name]|remove NAME_OR_UUID>",
    },
    Command {
        names: &["ban"],
        level: 3,
        usage: "/ban <player|uuid> [reason]",
    },
    Command {
        names: &["ban-ip"],
        level: 3,
        usage: "/ban-ip <address|online player> [reason]",
    },
    Command {
        names: &["pardon"],
        level: 3,
        usage: "/pardon <name|uuid>",
    },
    Command {
        names: &["pardon-ip"],
        level: 3,
        usage: "/pardon-ip <address>",
    },
    Command {
        names: &["banlist"],
        level: 3,
        usage: "/banlist [players|ips]",
    },
    Command {
        names: &["morecore"],
        level: 3,
        usage: "/morecore pregen <radius|at <chunk-x> <chunk-z> <radius>|audit [at <chunk-x> <chunk-z>] <radius>|status|cancel> | /morecore dimension <overworld|nether|end> [player] | /morecore test-item <plain block> [count] | /morecore test-chicken <spawn [cow]|remove|step north|south|west|east|wander on|off|avoid|climb|follow|navigate|lure|tether|peck on|off|glow on|off|spar on|off|flee> | /morecore test-stand <spawn|remove|arms on|off|baseplate on|off> | /morecore test-pickaxe <item> | /morecore test-hoe <item> | /morecore storage | /morecore version | /morecore regions | /morecore threads | /morecore stats [queues]",
    },
    Command {
        names: &["op"],
        level: 3,
        usage: "/op <player>",
    },
    Command {
        names: &["deop"],
        level: 3,
        usage: "/deop <player>",
    },
    Command {
        names: &["save-all"],
        level: 4,
        usage: "/save-all",
    },
    Command {
        names: &["stop"],
        level: 4,
        usage: "/stop",
    },
];

/// Custom MoreCore commands are not advertised in the vanilla namespace.
fn has_vanilla_namespace(label: &str) -> bool {
    !matches!(label, "tps" | "mspt" | "morecore" | "version" | "plugins" | "pl")
}

fn audited_player_command<'a>(label: &'a str, line: &'a str) -> &'a str {
    match label {
        // Preserve the fact that a chat command was used without putting its
        // recipient or private message text in the server command audit.
        "msg" | "tell" | "w" | "teammsg" | "tm" => label,
        _ => line,
    }
}

/// Preserve established aliases, but do not add a Mojang namespace for Paper diagnostics.
fn command_label(label: &str) -> &str {
    match label.strip_prefix("minecraft:") {
        Some(unqualified) if !matches!(unqualified, "plugins" | "pl") => unqualified,
        _ => label,
    }
}

/// Command tree for a player with operator `level`.
pub fn tree_for(level: u8) -> CommandTree {
    let mut t = CommandTree::new();
    let word = Parser::String(StringKind::Word);
    let greedy = Parser::String(StringKind::Greedy);
    for cmd in COMMANDS.iter().filter(|c| c.level <= level) {
        for &name in cmd.names.iter().filter(|n| **n != "?") {
            match cmd.names[0] {
                "help" => {
                    let root = t.literal(0, name, true);
                    t.server_argument(root, "command", greedy, true);
                }
                "list" => {
                    let root = t.literal(0, name, true);
                    t.literal(root, "uuids", true);
                }
                "tps" | "version" | "plugins" | "save-all" | "seed" | "stop" => {
                    t.literal(0, name, true);
                }
                "teammsg" => {
                    let root = t.literal(0, name, false);
                    t.argument(root, "message", Parser::Message, true);
                }
                "me" | "say" => {
                    let n = t.literal(0, name, false);
                    t.argument(n, "message", greedy, true);
                }
                "random" => {
                    let root = t.literal(0, name, false);
                    for mode in ["value", "roll"] {
                        let branch = t.literal(root, mode, false);
                        t.argument(branch, "range", word, true);
                    }
                }
                "kill" => {
                    let root = t.literal(0, name, true);
                    t.server_argument(root, "target", word, true);
                }
                "clear" | "give" => {
                    let root = t.literal(0, name, false);
                    let target = t.server_argument(root, "target", word, false);
                    let give = cmd.names[0] == "give";
                    let item = t.server_argument(target, "item", Parser::ResourceLocation, true);
                    t.argument(
                        item,
                        "count",
                        Parser::Integer {
                            min: Some(i32::from(give)),
                            max: Some(64),
                        },
                        true,
                    );
                }
                "clone" => {
                    let root = t.literal(0, name, false);
                    let begin = t.argument(root, "begin", Parser::BlockPos, false);
                    let end = t.argument(begin, "end", Parser::BlockPos, false);
                    let dest = t.argument(end, "destination", Parser::BlockPos, true);
                    for mode in ["replace", "masked"] {
                        let mode = t.literal(dest, mode, true);
                        t.literal(mode, "normal", true);
                    }
                    let filtered = t.literal(dest, "filtered", false);
                    let block = t.server_argument(filtered, "block", Parser::ResourceLocation, true);
                    t.literal(block, "normal", true);
                }
                "fill" => {
                    let root = t.literal(0, name, false);
                    let from = t.argument(root, "from", Parser::BlockPos, false);
                    let to = t.argument(from, "to", Parser::BlockPos, false);
                    let block = t.server_argument(to, "block", Parser::ResourceLocation, true);
                    let replace = t.literal(block, "replace", true);
                    t.server_argument(replace, "filter", Parser::BlockPredicate, true);
                    t.literal(block, "keep", true);
                    t.literal(block, "outline", true);
                    t.literal(block, "hollow", true);
                }
                "setblock" => {
                    let root = t.literal(0, name, false);
                    let pos = t.argument(root, "pos", Parser::BlockPos, false);
                    let block = t.server_argument(pos, "block", Parser::ResourceLocation, true);
                    t.literal(block, "replace", true);
                    t.literal(block, "keep", true);
                }
                "data" => {
                    let root = t.literal(0, name, false);
                    let get = t.literal(root, "get", false);
                    let entity = t.literal(get, "entity", false);
                    let target = t.server_argument(entity, "target", word, false);
                    let path = t.server_argument(target, "path", word, true);
                    t.argument(path, "scale", Parser::Double, true);
                    let block = t.literal(get, "block", false);
                    let pos = t.argument(block, "pos", Parser::BlockPos, false);
                    let path = t.server_argument(pos, "path", word, true);
                    t.argument(path, "scale", Parser::Double, true);
                }
                "execute" => {
                    let root = t.literal(0, name, false);
                    for condition in ["if", "unless"] {
                        let branch = t.literal(root, condition, false);
                        let block = t.literal(branch, "block", false);
                        let pos = t.argument(block, "pos", Parser::BlockPos, false);
                        t.server_argument(pos, "predicate", Parser::BlockPredicate, true);
                        let blocks = t.literal(branch, "blocks", false);
                        let low = t.argument(blocks, "start", Parser::BlockPos, false);
                        let high = t.argument(low, "end", Parser::BlockPos, false);
                        let dest = t.argument(high, "destination", Parser::BlockPos, false);
                        t.literal(dest, "all", true);
                        t.literal(dest, "masked", true);
                        let biome = t.literal(branch, "biome", false);
                        let pos = t.argument(biome, "pos", Parser::BlockPos, false);
                        t.server_argument(pos, "id", Parser::ResourceLocation, true);
                        let dimension = t.literal(branch, "dimension", false);
                        t.server_argument(dimension, "id", Parser::ResourceLocation, true);
                        let loaded = t.literal(branch, "loaded", false);
                        t.argument(loaded, "pos", Parser::BlockPos, true);
                        let entity = t.literal(branch, "entity", false);
                        t.server_argument(
                            entity,
                            "target",
                            Parser::Entity {
                                single: false,
                                players_only: true,
                            },
                            true,
                        );
                        let data = t.literal(branch, "data", false);
                        let entity_data = t.literal(data, "entity", false);
                        let target = t.server_argument(entity_data, "target", word, false);
                        t.server_argument(target, "path", word, true);
                        let block_data = t.literal(data, "block", false);
                        let pos = t.argument(block_data, "pos", Parser::BlockPos, false);
                        t.server_argument(pos, "path", word, true);
                        let items = t.literal(branch, "items", false);
                        let block = t.literal(items, "block", false);
                        let pos = t.argument(block, "pos", Parser::BlockPos, false);
                        let slot = t.server_argument(pos, "slot", word, false);
                        t.argument(slot, "id", Parser::ResourceLocation, true);
                        let entity = t.literal(items, "entity", false);
                        let target = t.server_argument(entity, "target", word, false);
                        for slot in item_condition_slot_names() {
                            let slot = t.literal(target, &slot, false);
                            t.argument(slot, "id", Parser::ResourceLocation, true);
                        }
                        let score = t.literal(branch, "score", false);
                        let named_holder = t.argument(score, "holder", word, false);
                        let self_holder = t.literal(score, "@s", false);
                        for holder in [named_holder, self_holder] {
                            let objective = t.argument(holder, "objective", word, false);
                            let matches = t.literal(objective, "matches", false);
                            t.argument(matches, "range", word, true);
                            for op in SCORE_COMPARISONS {
                                let op = t.literal(objective, op, false);
                                let named = t.argument(op, "compareHolder", word, false);
                                let own = t.literal(op, "@s", false);
                                for compare_holder in [named, own] {
                                    t.argument(compare_holder, "compareObjective", word, true);
                                }
                            }
                        }
                    }
                }
                "particle" => {
                    let root = t.literal(0, name, false);
                    let kind = t.server_argument(root, "particle", Parser::ResourceLocation, true);
                    let pos = t.argument(kind, "pos", Parser::Vec3, true);
                    let delta = t.argument(pos, "delta", Parser::Vec3, false);
                    let speed = t.argument(
                        delta,
                        "speed",
                        Parser::Float {
                            min: Some(0),
                            max: Some(PlainParticle::MAX_SPEED),
                        },
                        false,
                    );
                    let count = t.argument(
                        speed,
                        "count",
                        Parser::Integer {
                            min: Some(0),
                            max: Some(PlainParticle::MAX_COUNT),
                        },
                        true,
                    );
                    for mode in ["normal", "force"] {
                        let mode = t.literal(count, mode, true);
                        t.server_argument(mode, "viewers", word, true);
                    }
                }
                "playsound" => {
                    let root = t.literal(0, name, false);
                    let sound = t.server_argument(root, "sound", Parser::ResourceLocation, false);
                    for (category, _) in SOUND_CATEGORIES {
                        let source = t.literal(sound, category, false);
                        let targets = t.server_argument(source, "targets", word, true);
                        let position = t.argument(targets, "pos", Parser::Vec3, true);
                        let mut node = position;
                        for (label, max) in [("volume", 4), ("pitch", 2), ("minVolume", 1)] {
                            node = t.argument(
                                node,
                                label,
                                Parser::Float {
                                    min: Some(0),
                                    max: Some(max),
                                },
                                true,
                            );
                        }
                    }
                }
                "stopsound" => {
                    let root = t.literal(0, name, false);
                    let target = t.server_argument(root, "targets", word, true);
                    for (category, _) in SOUND_CATEGORIES {
                        let source = t.literal(target, category, true);
                        t.argument(source, "sound", greedy, true);
                    }
                    let any = t.literal(target, "*", false);
                    t.argument(any, "sound", greedy, true);
                }
                "experience" => {
                    let root = t.literal(0, name, false);
                    let query = t.literal(root, "query", false);
                    let target = t.server_argument(query, "target", word, false);
                    for kind in ["points", "levels"] {
                        t.literal(target, kind, true);
                    }
                    let add = t.literal(root, "add", false);
                    let target = t.server_argument(add, "target", word, false);
                    let amount = t.argument(
                        target,
                        "amount",
                        Parser::Integer {
                            min: Some(-64),
                            max: Some(64),
                        },
                        true,
                    );
                    t.literal(amount, "points", true);
                    t.literal(amount, "levels", true);
                    let set = t.literal(root, "set", false);
                    let target = t.server_argument(set, "target", word, false);
                    let amount = t.argument(
                        target,
                        "amount",
                        Parser::Integer {
                            min: Some(0),
                            max: None,
                        },
                        true,
                    );
                    t.literal(amount, "points", true);
                    t.literal(amount, "levels", true);
                }
                "difficulty" => {
                    let root = t.literal(0, name, true);
                    for value in DIFFICULTIES {
                        t.literal(root, value, true);
                    }
                }
                "gamerule" => {
                    let root = t.literal(0, name, false);
                    for name in DAY_RULES.iter().chain(WEATHER_RULES) {
                        let rule = t.literal(root, name, true);
                        t.argument(rule, "value", Parser::Bool, true);
                    }
                }
                "spawnpoint" => {
                    let root = t.literal(0, name, true);
                    let target = t.server_argument(root, "target", word, true);
                    let pos = t.argument(target, "pos", Parser::BlockPos, true);
                    let yaw = t.argument(pos, "yaw", Parser::Float { min: None, max: None }, true);
                    t.argument(yaw, "pitch", Parser::Float { min: None, max: None }, true);
                }
                "setworldspawn" => {
                    let root = t.literal(0, name, true);
                    let pos = t.argument(root, "pos", Parser::BlockPos, true);
                    let yaw = t.argument(pos, "yaw", Parser::Float { min: None, max: None }, true);
                    t.argument(yaw, "pitch", Parser::Float { min: None, max: None }, true);
                }
                "weather" => {
                    let root = t.literal(0, name, false);
                    for kind in super::weather::NAMES {
                        let mode = t.literal(root, kind, true);
                        t.argument(mode, "duration", word, true);
                    }
                }
                "tag" => {
                    let root = t.literal(0, name, false);
                    let target = t.server_argument(root, "target", word, false);
                    t.literal(target, "list", true);
                    for action in ["add", "remove"] {
                        let action = t.literal(target, action, false);
                        t.argument(action, "name", word, true);
                    }
                }
                "team" => {
                    let root = t.literal(0, name, false);
                    let add = t.literal(root, "add", false);
                    let id = t.argument(add, "team", word, true);
                    t.argument(id, "displayName", greedy, true);
                    let remove = t.literal(root, "remove", false);
                    t.argument(remove, "team", word, true);
                    let join = t.literal(root, "join", false);
                    let id = t.argument(join, "team", word, true);
                    t.argument(id, "holder", word, true);
                    t.literal(id, "@s", true);
                    let leave = t.literal(root, "leave", true);
                    t.argument(leave, "holder", word, true);
                    t.literal(leave, "@s", true);
                    let modify = t.literal(root, "modify", false);
                    let id = t.argument(modify, "team", word, false);
                    for field in ["displayName", "prefix", "suffix"] {
                        let setter = t.literal(id, field, false);
                        t.argument(setter, "text", greedy, true);
                    }
                    let color = t.literal(id, "color", false);
                    for (name, _) in super::team::COLORS {
                        t.literal(color, name, true);
                    }
                    let visibility = t.literal(id, "nametagVisibility", false);
                    for (name, _) in super::team::NAMETAG_VISIBILITY {
                        t.literal(visibility, name, true);
                    }
                    let collision = t.literal(id, "collisionRule", false);
                    for (name, _) in super::team::COLLISION_RULES {
                        t.literal(collision, name, true);
                    }
                    let friendly = t.literal(id, "friendlyFire", false);
                    t.argument(friendly, "allowed", Parser::Bool, true);
                    let invisible = t.literal(id, "seeFriendlyInvisibles", false);
                    t.argument(invisible, "allowed", Parser::Bool, true);
                    let list = t.literal(root, "list", true);
                    t.argument(list, "team", word, true);
                    let empty = t.literal(root, "empty", false);
                    t.argument(empty, "team", word, true);
                }
                "trigger" => {
                    let root = t.literal(0, name, false);
                    let objective = t.server_argument(root, "objective", word, true);
                    for action in ["add", "set"] {
                        let action = t.literal(objective, action, false);
                        t.argument(action, "value", Parser::Integer { min: None, max: None }, true);
                    }
                }
                "scoreboard" => {
                    let root = t.literal(0, name, false);
                    let players = t.literal(root, "players", false);
                    let list = t.literal(players, "list", true);
                    t.argument(list, "holder", word, true);
                    for action in ["set", "get", "reset", "add", "remove"] {
                        let action_node = t.literal(players, action, false);
                        let holder = t.argument(action_node, "holder", word, action == "reset");
                        let takes_score = matches!(action, "set" | "add" | "remove");
                        let objective = t.argument(holder, "objective", word, !takes_score);
                        if takes_score {
                            let min = (action != "set").then_some(0);
                            t.argument(objective, "score", Parser::Integer { min, max: None }, true);
                        }
                    }
                    let enable = t.literal(players, "enable", false);
                    let holder = t.server_argument(enable, "target", word, false);
                    t.argument(holder, "objective", word, true);
                    let display = t.literal(players, "display", false);
                    let name = t.literal(display, "name", false);
                    let holder = t.argument(name, "holder", word, false);
                    let objective = t.argument(holder, "objective", word, true);
                    t.argument(objective, "name", greedy, true);
                    let format = t.literal(players, "numberformat", false);
                    let holder = t.argument(format, "holder", word, false);
                    let objective = t.argument(holder, "objective", word, true);
                    t.literal(objective, "blank", true);
                    let fixed = t.literal(objective, "fixed", false);
                    t.argument(fixed, "contents", greedy, true);
                    let styled = t.literal(objective, "styled", false);
                    t.argument(styled, "style", greedy, true);
                    let operation = t.literal(players, "operation", false);
                    let holder = t.argument(operation, "target", word, false);
                    let objective = t.argument(holder, "targetObjective", word, false);
                    for (symbol, _) in super::scoreboard::OPERATIONS {
                        let symbol = t.literal(objective, symbol, false);
                        let holder = t.argument(symbol, "source", word, false);
                        t.argument(holder, "sourceObjective", word, true);
                    }
                    let objectives = t.literal(root, "objectives", false);
                    let add = t.literal(objectives, "add", false);
                    let objective = t.argument(add, "objective", word, false);
                    for criterion in ["dummy", "trigger"] {
                        let criterion = t.literal(objective, criterion, true);
                        t.argument(criterion, "displayName", greedy, true);
                    }
                    let remove = t.literal(objectives, "remove", false);
                    t.argument(remove, "objective", word, true);
                    let modify = t.literal(objectives, "modify", false);
                    let objective = t.argument(modify, "objective", word, false);
                    let display_name = t.literal(objective, "displayname", false);
                    t.argument(display_name, "displayName", greedy, true);
                    let render = t.literal(objective, "rendertype", false);
                    for kind in ["integer", "hearts"] {
                        t.literal(render, kind, true);
                    }
                    let format = t.literal(objective, "numberformat", true);
                    t.literal(format, "blank", true);
                    let fixed = t.literal(format, "fixed", false);
                    t.argument(fixed, "contents", greedy, true);
                    let styled = t.literal(format, "styled", false);
                    t.argument(styled, "style", greedy, true);
                    t.literal(objectives, "list", true);
                    let set = t.literal(objectives, "setdisplay", false);
                    for slot in score_slot_names() {
                        let slot = t.literal(set, slot, true);
                        t.argument(slot, "objective", word, true);
                    }
                }
                "bossbar" => {
                    let root = t.literal(0, name, false);
                    let add = t.literal(root, "add", false);
                    let identifier = t.argument(add, "id", Parser::ResourceLocation, false);
                    t.argument(identifier, "title", greedy, true);
                    let remove = t.literal(root, "remove", false);
                    t.argument(remove, "id", Parser::ResourceLocation, true);
                    t.literal(root, "list", true);
                    let get = t.literal(root, "get", false);
                    let get_id = t.argument(get, "id", Parser::ResourceLocation, false);
                    for query in super::bossbar::QUERIES {
                        t.literal(get_id, query, true);
                    }
                    let set = t.literal(root, "set", false);
                    let identifier = t.argument(set, "id", Parser::ResourceLocation, false);
                    let players = t.literal(identifier, "players", true);
                    t.server_argument(
                        players,
                        "targets",
                        Parser::Entity {
                            single: false,
                            players_only: true,
                        },
                        true,
                    );
                    let title = t.literal(identifier, "name", false);
                    t.argument(title, "text", greedy, true);
                    for (field, min) in [("value", 0), ("max", 1)] {
                        let setter = t.literal(identifier, field, false);
                        t.argument(
                            setter,
                            "amount",
                            Parser::Integer {
                                min: Some(min),
                                max: None,
                            },
                            true,
                        );
                    }
                    let color = t.literal(identifier, "color", false);
                    for (name, _) in super::bossbar::COLORS {
                        t.literal(color, name, true);
                    }
                    let style = t.literal(identifier, "style", false);
                    for (name, _) in super::bossbar::STYLES {
                        t.literal(style, name, true);
                    }
                    let visible = t.literal(identifier, "visible", false);
                    t.literal(visible, "true", true);
                    t.literal(visible, "false", true);
                }
                "title" => {
                    let n = t.literal(0, name, false);
                    let target = t.server_argument(n, "targets", word, false);
                    for action in ["title", "subtitle", "actionbar"] {
                        let mode = t.literal(target, action, false);
                        t.argument(mode, "message", greedy, true);
                    }
                    t.literal(target, "clear", true);
                    t.literal(target, "reset", true);
                    let times = t.literal(target, "times", false);
                    let fade_in = t.server_argument(times, "fadeIn", word, false);
                    let stay = t.server_argument(fade_in, "stay", word, false);
                    t.server_argument(stay, "fadeOut", word, true);
                }
                "msg" | "tellraw" => {
                    let n = t.literal(0, name, false);
                    let target = t.server_argument(n, "targets", word, false);
                    t.argument(target, "message", greedy, true);
                }
                "defaultgamemode" => {
                    let root = t.literal(0, name, false);
                    for mode in ["survival", "creative", "adventure", "spectator"] {
                        t.literal(root, mode, true);
                    }
                }
                "gamemode" => {
                    let n = t.literal(0, name, false);
                    for mode in ["survival", "creative", "adventure", "spectator"] {
                        let m = t.literal(n, mode, true);
                        t.server_argument(m, "target", word, true);
                    }
                }
                "tp" => {
                    let n = t.literal(0, name, false);
                    let location = t.argument(n, "location", Parser::Vec3, true);
                    t.argument(location, "rotation", Parser::Rotation, true);
                    let target = t.server_argument(n, "destination", word, true);
                    t.server_argument(target, "to", word, true);
                    let target_location = t.argument(target, "targetLocation", Parser::Vec3, true);
                    t.argument(target_location, "targetRotation", Parser::Rotation, true);
                    let facing = t.literal(target_location, "facing", false);
                    t.argument(facing, "facingLocation", Parser::Vec3, true);
                    let entity = t.literal(facing, "entity", false);
                    let watched = t.server_argument(entity, "watched", word, true);
                    for anchor in ["feet", "eyes"] {
                        t.literal(watched, anchor, true);
                    }
                }
                "rotate" => {
                    let root = t.literal(0, name, false);
                    let target = t.server_argument(root, "target", word, false);
                    t.argument(target, "rotation", Parser::Rotation, true);
                    let facing = t.literal(target, "facing", false);
                    t.argument(facing, "location", Parser::Vec3, true);
                    let entity = t.literal(facing, "entity", false);
                    let watched = t.server_argument(entity, "watched", word, true);
                    for anchor in ["feet", "eyes"] {
                        t.literal(watched, anchor, true);
                    }
                }
                "worldborder" => {
                    let root = t.literal(0, name, false);
                    t.literal(root, "get", true);
                    let warning = t.literal(root, "warning", true);
                    for (name, max) in BORDER_WARNING_LIMITS {
                        let kind = t.literal(warning, name, true);
                        t.argument(
                            kind,
                            "value",
                            Parser::Integer {
                                min: Some(0),
                                max: Some(max),
                            },
                            true,
                        );
                    }
                }
                "time" => {
                    let n = t.literal(0, name, false);
                    let set = t.literal(n, "set", false);
                    for (preset, _) in TIME_PRESETS {
                        t.literal(set, preset, true);
                    }
                    t.argument(set, "time", word, true);
                    let query = t.literal(n, "query", false);
                    for value in TIME_QUERIES {
                        t.literal(query, value, true);
                    }
                    let add = t.literal(n, "add", false);
                    t.argument(add, "time", word, true);
                }
                "kick" | "ban" => {
                    let n = t.literal(0, name, false);
                    let target = t.server_argument(n, "targets", word, true);
                    t.argument(target, "reason", greedy, true);
                }
                "ban-ip" | "pardon-ip" => {
                    let n = t.literal(0, name, false);
                    t.server_argument(n, "address", greedy, true);
                }
                "whitelist" => {
                    let n = t.literal(0, name, false);
                    for action in ["on", "off", "list", "reload"] {
                        t.literal(n, action, true);
                    }
                    for action in ["add", "remove"] {
                        let a = t.literal(n, action, false);
                        let target = t.server_argument(a, "target", word, true);
                        if action == "add" {
                            t.argument(target, "name", word, true);
                        }
                    }
                }
                "banlist" => {
                    let n = t.literal(0, name, true);
                    t.literal(n, "players", true);
                    t.literal(n, "ips", true);
                }
                "morecore" => {
                    let root = t.literal(0, name, false);
                    t.literal(root, "storage", true);
                    t.literal(root, "version", true);
                    t.literal(root, "regions", true);
                    t.literal(root, "threads", true);
                    let stats = t.literal(root, "stats", true);
                    t.literal(stats, "queues", true);
                    let vital = t.literal(root, "test-vitals", false);
                    for name in ["damage", "heal", "exhaust"] {
                        let action = t.literal(vital, name, false);
                        t.argument(action, "amount", word, true);
                    }
                    let gear = t.literal(root, "test-gear", false);
                    t.server_argument(gear, "item", word, true);
                    let stand = t.literal(root, "test-stand", false);
                    t.literal(stand, "spawn", true);
                    t.literal(stand, "remove", true);
                    for part in ["arms", "baseplate"] {
                        let part = t.literal(stand, part, false);
                        t.literal(part, "on", true);
                        t.literal(part, "off", true);
                    }
                    let passive = t.literal(root, "test-chicken", false);
                    let spawn = t.literal(passive, "spawn", true);
                    t.literal(spawn, "cow", true);
                    t.literal(passive, "remove", true);
                    let wander = t.literal(passive, "wander", false);
                    t.literal(wander, "on", true);
                    t.literal(wander, "off", true);
                    t.literal(wander, "navigate", true);
                    t.literal(wander, "lure", true);
                    t.literal(wander, "tether", true);
                    let step = t.literal(passive, "step", false);
                    for &direction in super::passive_fixture::STEP_NAMES {
                        t.literal(step, direction, true);
                    }
                    let pickaxe = t.literal(root, "test-pickaxe", false);
                    t.server_argument(pickaxe, "pickaxe", word, true);
                    let hoe = t.literal(root, "test-hoe", false);
                    t.server_argument(hoe, "hoe", word, true);
                    let fixture = t.literal(root, "test-item", false);
                    let name = t.server_argument(fixture, "block", word, true);
                    t.argument(
                        name,
                        "count",
                        Parser::Integer {
                            min: Some(1),
                            max: Some(64),
                        },
                        true,
                    );
                    let dimension = t.literal(root, "dimension", false);
                    for name in DIMENSION_NAMES {
                        let target = t.literal(dimension, name, true);
                        t.server_argument(target, "player", word, true);
                    }
                    let pregen = t.literal(root, "pregen", false);
                    t.literal(pregen, "status", true);
                    t.literal(pregen, "cancel", true);
                    let audit = t.literal(pregen, "audit", false);
                    let audit_at = t.literal(audit, "at", false);
                    let x = t.argument(
                        audit_at,
                        "chunk-x",
                        Parser::Integer { min: None, max: None },
                        false,
                    );
                    let z = t.argument(x, "chunk-z", Parser::Integer { min: None, max: None }, false);
                    for parent in [audit, z] {
                        t.argument(
                            parent,
                            "radius",
                            Parser::Integer {
                                min: Some(PREGEN_MIN_RADIUS as i32),
                                max: Some(PREGEN_MAX_RADIUS as i32),
                            },
                            true,
                        );
                    }
                    let at = t.literal(pregen, "at", false);
                    let x = t.argument(at, "chunk-x", Parser::Integer { min: None, max: None }, false);
                    let z = t.argument(x, "chunk-z", Parser::Integer { min: None, max: None }, false);
                    t.argument(
                        z,
                        "radius",
                        Parser::Integer {
                            min: Some(PREGEN_MIN_RADIUS as i32),
                            max: Some(PREGEN_MAX_RADIUS as i32),
                        },
                        true,
                    );
                    t.argument(
                        pregen,
                        "radius",
                        Parser::Integer {
                            min: Some(PREGEN_MIN_RADIUS as i32),
                            max: Some(PREGEN_MAX_RADIUS as i32),
                        },
                        true,
                    );
                }
                "op" | "deop" | "pardon" => {
                    let n = t.literal(0, name, false);
                    t.server_argument(n, "targets", word, true);
                }
                _ => {}
            }
        }
    }
    // Alias nodes reuse the exact child graph and executability of the permission-filtered
    // unqualified roots. Duplicating only a root avoids cloning expensive subtrees.
    for index in t.nodes[0].children.clone() {
        let node = &t.nodes[index as usize];
        let morecore_protocol::packets::commands::NodeKind::Literal(name) = &node.kind else {
            continue;
        };
        if !has_vanilla_namespace(name) {
            continue;
        }
        let name = format!("minecraft:{name}");
        let children = node.children.clone();
        let executable = node.executable;
        let alias = t.literal(0, &name, executable);
        t.nodes[alias as usize].children = children;
    }
    t
}

pub(super) const FOOD_FIXTURE_NAMES: &[&str] = &[
    "apple",
    "bread",
    "carrot",
    "cooked_beef",
    "baked_potato",
    "beetroot",
    "potato",
    "cooked_porkchop",
    "pumpkin_pie",
    "chicken",
    "cooked_chicken",
    "cooked_rabbit",
    "cod",
    "salmon",
    "kelp",
    "tropical_fish",
    "cooked_mutton",
    "cooked_cod",
    "cooked_salmon",
    "cookie",
    "glow_berries",
    "melon_slice",
    "mushroom_stew",
    "rabbit_stew",
    "beetroot_soup",
    "golden_carrot",
    "dried_kelp",
    "honey_bottle",
    "chorus_fruit",
    "beef",
    "porkchop",
    "mutton",
    "rabbit",
];
pub(super) const TEST_ITEM_NAMES: &[&str] = &["stone", "cobblestone", "granite", "diorite", "andesite"];
pub(super) const CRAFTING_FIXTURE_NAMES: &[&str] = &[
    "bamboo",
    "cobbled_deepslate",
    "polished_blackstone_bricks",
    "deepslate_bricks",
    "deepslate_tiles",
    "basalt",
    "oak_wood",
    "stripped_oak_log",
    "stripped_oak_wood",
    "spruce_wood",
    "stripped_spruce_log",
    "stripped_spruce_wood",
    "birch_wood",
    "stripped_birch_log",
    "stripped_birch_wood",
    "jungle_wood",
    "stripped_jungle_log",
    "stripped_jungle_wood",
    "acacia_wood",
    "stripped_acacia_log",
    "stripped_acacia_wood",
    "dark_oak_wood",
    "stripped_dark_oak_log",
    "stripped_dark_oak_wood",
    "mangrove_log",
    "mangrove_wood",
    "stripped_mangrove_log",
    "stripped_mangrove_wood",
    "cherry_log",
    "cherry_wood",
    "stripped_cherry_log",
    "stripped_cherry_wood",
    "pale_oak_log",
    "pale_oak_wood",
    "stripped_pale_oak_log",
    "stripped_pale_oak_wood",
    "sea_pickle",
    "chorus_fruit",
    "coal_ore",
    "lapis_ore",
    "redstone_ore",
    "emerald_ore",
    "diamond_ore",
    "deepslate_coal_ore",
    "deepslate_lapis_ore",
    "deepslate_redstone_ore",
    "deepslate_emerald_ore",
    "deepslate_diamond_ore",
    "nether_quartz_ore",
    "ancient_debris",
    "mangrove_planks",
    "cherry_planks",
    "pale_oak_planks",
    "bamboo_planks",
    "nether_gold_ore",
    "deepslate_gold_ore",
    "raw_gold",
    "bone_meal",
    "dried_kelp",
    "emerald",
    "lapis_lazuli",
    "red_terracotta",
    "blue_terracotta",
    "terracotta",
    "red_dye",
    "blue_dye",
    "green_dye",
    "white_dye",
    "quartz_block",
    "smooth_quartz",
    "nether_bricks",
    "red_nether_bricks",
    "sandstone",
    "tuff",
    "polished_tuff",
    "tuff_bricks",
    "red_sandstone",
    "stone_bricks",
    "vine",
    "carved_pumpkin",
    "torch",
    "nether_star",
    "ender_pearl",
    "obsidian",
    "crying_obsidian",
    "glowstone",
    "diamond",
    "iron_block",
    "book",
    "glass",
    "quartz",
    "smooth_stone",
    "oak_planks",
    "birch_planks",
    "blackstone",
    "polished_blackstone",
    "hopper",
    "furnace",
    "tnt",
    "chest",
    "stone_pressure_plate",
    "redstone_torch",
    "glowstone_dust",
    "dirt",
    "gravel",
    "nether_brick",
    "netherrack",
    "nether_wart",
    "oak_log",
    "spruce_log",
    "birch_log",
    "jungle_log",
    "acacia_log",
    "dark_oak_log",
    "coal",
    "charcoal",
    "string",
    "sand",
    "red_sand",
    "brick",
    "sugar_cane",
    "wheat",
    "sponge",
    "cactus",
    "paper",
    "leather",
    "iron_ingot",
    "iron_ore",
    "deepslate_iron_ore",
    "raw_iron",
    "copper_ingot",
    "raw_copper",
    "cut_copper",
    "waxed_exposed_cut_copper",
    "copper_block",
    "waxed_exposed_copper",
    "gold_ingot",
    "gold_nugget",
    "flint",
    "pumpkin",
    "egg",
    "white_wool",
    "red_wool",
    "blue_wool",
    "snowball",
    "resin_brick",
    "honeycomb",
    "bone",
    "bone_block",
    "melon_slice",
    "bowl",
    "brown_mushroom",
    "red_mushroom",
    "blaze_powder",
    "gunpowder",
    "blaze_rod",
    "popped_chorus_fruit",
    "soul_torch",
    "soul_sand",
    "soul_soil",
    "stick",
    "ladder",
    "redstone",
    "piston",
    "slime_ball",
    "spider_eye",
    "sugar",
    "beetroot",
    "cocoa_beans",
    "netherite_scrap",
    "netherite_block",
    "prismarine_shard",
    "prismarine_crystals",
    "black_dye",
    "ice",
    "packed_ice",
    "amethyst_shard",
    "ink_sac",
    "glow_ink_sac",
    "wither_rose",
    "cornflower",
    "dandelion",
    "sunflower",
    "blue_orchid",
    "lilac",
    "peony",
    "rose_bush",
    "orange_tulip",
    "lily_of_the_valley",
];
const TEST_HOES: &[&str] = &[
    "wooden_hoe",
    "golden_hoe",
    "stone_hoe",
    "copper_hoe",
    "iron_hoe",
    "diamond_hoe",
    "netherite_hoe",
];

const TEST_PICKAXES: &[&str] = &[
    "copper_pickaxe",
    "wooden_pickaxe",
    "stone_pickaxe",
    "iron_pickaxe",
    "golden_pickaxe",
    "diamond_pickaxe",
    "netherite_pickaxe",
];
const MAX_SUGGESTIONS: usize = 100;
const DIMENSION_NAMES: &[&str] = &["overworld", "nether", "end"];

fn replacement_range(text: &str) -> (usize, i32, i32) {
    // Command text sent by Minecraft may include the slash. Keep the replacement after it.
    let first = usize::from(text.starts_with('/'));
    let last = text.rfind(char::is_whitespace).map_or(first, |idx| {
        idx + text[idx..].chars().next().expect("whitespace").len_utf8()
    });
    let utf16 = |s: &str| s.encode_utf16().count() as i32;
    (last, utf16(&text[..last]), utf16(&text[last..]))
}

fn options<'a>(
    level: u8,
    prefix: &[&str],
    player_names: impl FnOnce() -> Vec<&'a str>,
    operator_targets: impl FnOnce(AccessTargetHints) -> Vec<String>,
) -> Vec<String> {
    let Some((command, args)) = prefix.split_first() else {
        return COMMANDS
            .iter()
            .filter(|cmd| cmd.level <= level)
            .flat_map(|cmd| cmd.names)
            .filter(|name| **name != "?")
            .map(|name| (*name).to_owned())
            .collect();
    };
    let command = command.to_ascii_lowercase();
    let command = command_label(&command);
    let Some(cmd) = COMMANDS
        .iter()
        .find(|c| c.level <= level && c.names.contains(&command))
    else {
        return Vec::new();
    };
    let candidates: &[&str] = match (cmd.names[0], args) {
        ("help", []) => {
            return COMMANDS
                .iter()
                .filter(|command| command.level <= level)
                .flat_map(|command| command.names.iter().copied())
                .map(str::to_owned)
                .collect();
        }
        ("gamemode" | "defaultgamemode", []) => &["survival", "creative", "adventure", "spectator"],
        ("list", []) => &["uuids"],
        ("worldborder", []) => &["get", "warning"],
        ("worldborder", ["warning"]) => &["distance", "time"],
        ("time", []) => &["set", "add", "query"],
        ("time", ["query"]) => &TIME_QUERIES,
        ("time", ["set"]) => {
            return TIME_PRESETS
                .into_iter()
                .map(|(name, _)| name.to_owned())
                .collect();
        }
        ("whitelist", []) => &["on", "off", "list", "reload", "add", "remove"],
        ("morecore", []) => &[
            "pregen",
            "dimension",
            "storage",
            "version",
            "regions",
            "threads",
            "stats",
            "test-item",
            "test-chicken",
            "test-stand",
            "test-pickaxe",
            "test-hoe",
        ],
        ("morecore", ["test-stand"]) => &["spawn", "remove", "arms", "baseplate"],
        ("morecore", ["test-stand", "arms" | "baseplate"]) => &["on", "off"],
        ("morecore", ["test-chicken"]) => &["spawn", "remove", "step", "wander", "peck", "glow", "spar"],
        ("morecore", ["test-chicken", "peck" | "glow"]) => &["on", "off"],
        ("morecore", ["test-chicken", "spar"]) => &["on", "off", "flee"],
        ("morecore", ["test-chicken", "wander"]) => &[
            "on", "off", "avoid", "climb", "follow", "navigate", "lure", "tether",
        ],
        ("morecore", ["test-chicken", "spawn"]) => &["cow"],
        ("morecore", ["test-chicken", "step"]) => super::passive_fixture::STEP_NAMES,
        ("morecore", ["stats"]) => &["queues"],
        ("morecore", ["test-pickaxe"]) => TEST_PICKAXES,
        ("morecore", ["test-hoe"]) => TEST_HOES,
        ("morecore", ["test-item"]) => TEST_ITEM_NAMES,
        ("morecore", ["dimension"]) => DIMENSION_NAMES,
        ("morecore", ["dimension", name]) if DIMENSION_NAMES.contains(name) => {
            return player_names().into_iter().map(str::to_owned).collect();
        }
        ("morecore", ["pregen"]) => &["status", "cancel", "at", "audit"],
        ("morecore", ["pregen", "audit"]) => &["at"],
        ("banlist", []) => &["players", "ips"],
        ("gamemode", [mode]) if GameMode::from_name(mode).is_some() => {
            return player_names()
                .into_iter()
                .chain(["@s"])
                .map(str::to_owned)
                .collect();
        }
        ("random", []) => &["roll", "value"],
        ("experience", []) => &["add", "query", "set"],
        ("experience", ["query" | "add" | "set"]) => {
            return player_names()
                .into_iter()
                .chain(["@s"])
                .map(str::to_owned)
                .collect();
        }
        ("experience", ["query", _]) => &["points", "levels"],
        ("experience", ["add" | "set", _, _]) => &["points", "levels"],
        ("difficulty", []) => DIFFICULTIES,
        ("gamerule", []) => {
            return DAY_RULES
                .iter()
                .chain(WEATHER_RULES)
                .map(|name| (*name).to_owned())
                .collect();
        }
        ("gamerule", [name]) if DAY_RULES.contains(name) || WEATHER_RULES.contains(name) => {
            &["false", "true"]
        }
        ("data", []) => &["get"],
        ("data", ["get"]) => &["block", "entity"],
        ("data", ["get", "block", _, _, _]) => BLOCK_DATA_GET_FIELDS,
        ("data", ["get", "entity"]) => {
            return player_names()
                .into_iter()
                .chain(["@s"])
                .map(str::to_owned)
                .collect();
        }
        ("data", ["get", "entity", _]) => DATA_GET_FIELDS,
        ("execute", []) => &["if", "unless"],
        ("execute", ["if" | "unless"]) => &[
            "biome",
            "block",
            "blocks",
            "data",
            "dimension",
            "entity",
            "items",
            "loaded",
            "score",
        ],
        ("execute", ["if" | "unless", "score", _, _]) => &["<", "<=", "=", ">", ">=", "matches"],
        ("execute", ["if" | "unless", "data" | "items"]) => &["block", "entity"],
        ("execute", ["if" | "unless", "data", "entity"]) => {
            return player_names()
                .into_iter()
                .chain(["@s"])
                .map(str::to_owned)
                .collect();
        }
        ("execute", ["if" | "unless", "data", "entity", _]) => {
            return DATA_GET_FIELDS
                .iter()
                .copied()
                .chain(["Pos[]", "Rotation[]", "Tags", "Tags[]"])
                .map(str::to_owned)
                .collect();
        }
        ("execute", ["if" | "unless", "data", "block", _, _, _]) => BLOCK_DATA_GET_FIELDS,
        ("execute", ["if" | "unless", "items", "block", _, _, _]) => {
            return (0..super::chest_storage::CHEST_SLOTS)
                .map(|slot| format!("container.{slot}"))
                .collect();
        }
        ("execute", ["if" | "unless", "items", "entity", _]) => {
            return item_condition_slot_names().collect();
        }
        ("execute", ["if" | "unless", "entity"]) => {
            return player_names()
                .into_iter()
                .chain(["@s", "@a", "@s[tag=", "@a[tag="])
                .map(str::to_owned)
                .collect();
        }
        ("execute", ["if" | "unless", "items", "entity"]) => {
            return player_names()
                .into_iter()
                .chain(["@s"])
                .map(str::to_owned)
                .collect();
        }
        ("execute", ["if" | "unless", "block", _, _, _]) => SAFE_COMMAND_BLOCKS,
        ("execute", ["if" | "unless", "blocks", _, _, _, _, _, _, _, _, _]) => &["all", "masked"],
        ("execute", ["if" | "unless", "biome", _, _, _]) => &morecore_data::BIOMES,
        ("execute", ["if" | "unless", "dimension"]) => {
            return Dimension::ALL
                .iter()
                .map(|world| world.key().to_owned())
                .collect();
        }
        ("clone", [_, _, _, _, _, _, _, _, _]) => &["replace", "masked", "filtered"],
        ("clone", [_, _, _, _, _, _, _, _, _, "replace" | "masked"]) => &["normal"],
        ("clone", [_, _, _, _, _, _, _, _, _, "filtered"]) => SAFE_COMMAND_BLOCKS,
        ("clone", [_, _, _, _, _, _, _, _, _, "filtered", _]) => &["normal"],
        ("weather", []) => super::weather::NAMES,
        ("tag", []) => {
            return player_names()
                .into_iter()
                .chain(["@s"])
                .map(str::to_owned)
                .collect();
        }
        ("tag", [_]) => &["add", "remove", "list"],
        ("team", []) => &["add", "remove", "list", "join", "leave", "modify", "empty"],
        ("team", ["modify", _]) => &[
            "displayName",
            "prefix",
            "suffix",
            "color",
            "nametagVisibility",
            "collisionRule",
            "friendlyFire",
            "seeFriendlyInvisibles",
        ],
        ("team", ["modify", _, "seeFriendlyInvisibles" | "friendlyFire"]) => &["false", "true"],
        ("team", ["modify", _, "color"]) => {
            return super::team::COLORS
                .iter()
                .map(|(name, _)| (*name).to_owned())
                .collect();
        }
        ("team", ["modify", _, "nametagVisibility"]) => {
            return super::team::NAMETAG_VISIBILITY
                .iter()
                .map(|(name, _)| (*name).to_owned())
                .collect();
        }
        ("team", ["modify", _, "collisionRule"]) => {
            return super::team::COLLISION_RULES
                .iter()
                .map(|(name, _)| (*name).to_owned())
                .collect();
        }
        ("scoreboard", []) => &["objectives", "players"],
        ("scoreboard", ["players"]) => &[
            "set",
            "get",
            "reset",
            "add",
            "remove",
            "list",
            "operation",
            "numberformat",
            "display",
            "enable",
        ],
        ("scoreboard", ["players", "display"]) => &["name"],
        ("scoreboard", ["players", "get" | "list"]) => {
            return player_names()
                .into_iter()
                .chain(["@s"])
                .map(str::to_owned)
                .collect();
        }
        ("scoreboard", ["players", "enable"]) => {
            return player_names()
                .into_iter()
                .chain(["@s"])
                .map(str::to_owned)
                .collect();
        }
        ("trigger", [_]) => &["add", "set"],
        ("scoreboard", ["players", "numberformat", _, _]) => &["blank", "fixed", "styled"],
        ("scoreboard", ["objectives"]) => &["add", "remove", "list", "modify", "setdisplay"],
        ("scoreboard", ["objectives", "modify", _]) => &["displayname", "numberformat", "rendertype"],
        ("scoreboard", ["objectives", "modify", _, "numberformat"]) => &["blank", "fixed", "styled"],
        ("scoreboard", ["objectives", "modify", _, "rendertype"]) => &["integer", "hearts"],
        ("scoreboard", ["objectives", "add", _]) => &["dummy", "trigger"],
        ("scoreboard", ["objectives", "setdisplay"]) => {
            return score_slot_names().map(str::to_owned).collect();
        }
        ("bossbar", []) => &["add", "remove", "list", "get", "set"],
        ("bossbar", ["get", _]) => super::bossbar::QUERIES,
        ("bossbar", ["set", _]) => &["players", "name", "value", "max", "color", "style", "visible"],
        ("bossbar", ["set", _, "color"]) => {
            return super::bossbar::COLORS
                .iter()
                .map(|(name, _)| (*name).to_owned())
                .collect();
        }
        ("bossbar", ["set", _, "style"]) => {
            return super::bossbar::STYLES
                .iter()
                .map(|(name, _)| (*name).to_owned())
                .collect();
        }
        ("bossbar", ["set", _, "visible"]) => &["true", "false"],
        ("bossbar", ["set", _, "players"]) => {
            return player_names()
                .into_iter()
                .chain(["@a", "@a[tag=", "@s", "@s[tag="])
                .map(str::to_owned)
                .collect();
        }
        ("title", [_]) => &["title", "subtitle", "actionbar", "clear", "reset", "times"],
        ("kill" | "clear" | "give", []) => {
            return player_names()
                .into_iter()
                .chain(["@s"])
                .map(str::to_owned)
                .collect();
        }
        ("clear" | "give", [_]) => SAFE_COMMAND_ITEMS,
        ("setblock", [_, _, _]) | ("fill", [_, _, _, _, _, _]) => SAFE_COMMAND_BLOCKS,
        ("setblock", [_, _, _, _]) => &["replace", "keep"],
        ("fill", [_, _, _, _, _, _, _]) => &["replace", "keep", "outline", "hollow"],
        ("fill", [_, _, _, _, _, _, _, "replace"]) => SAFE_COMMAND_BLOCKS,
        ("particle", [_, _, _, _, _, _, _, _, _]) => &["force", "normal"],
        ("particle", [_, _, _, _, _, _, _, _, _, "normal" | "force"]) => {
            return player_names()
                .into_iter()
                .chain(["@a", "@s"])
                .map(str::to_owned)
                .collect();
        }
        ("particle", []) => {
            return PlainParticleKind::ALL
                .into_iter()
                .map(|kind| kind.name().to_owned())
                .collect();
        }
        ("playsound", [_]) => {
            return SOUND_CATEGORIES
                .iter()
                .map(|(name, _)| (*name).to_owned())
                .collect();
        }
        ("playsound", [_, source]) if sound_category(source).is_some() => {
            return player_names()
                .into_iter()
                .chain(["@a", "@s"])
                .map(str::to_owned)
                .collect();
        }
        ("stopsound", [_]) => {
            return SOUND_CATEGORIES
                .iter()
                .map(|(name, _)| *name)
                .chain(["*"])
                .map(str::to_owned)
                .collect();
        }
        ("rotate", []) => {
            return player_names()
                .into_iter()
                .chain(["@s"])
                .map(str::to_owned)
                .collect();
        }
        ("rotate", [_]) => &["facing"],
        ("rotate", [_, "facing"]) | ("tp", [_, _, _, _, "facing"]) => &["entity"],
        ("rotate", [_, "facing", "entity"]) | ("tp", [_, _, _, _, "facing", "entity"]) => {
            return player_names()
                .into_iter()
                .chain(["@s"])
                .map(str::to_owned)
                .collect();
        }
        ("rotate", [_, "facing", "entity", _]) | ("tp", [_, _, _, _, "facing", "entity", _]) => {
            &["feet", "eyes"]
        }
        ("title" | "tellraw" | "stopsound", []) => {
            return player_names()
                .into_iter()
                .chain(["@a", "@s"])
                .map(str::to_owned)
                .collect();
        }
        ("kick", []) => {
            return player_names()
                .into_iter()
                .chain(["@s"])
                .map(str::to_owned)
                .collect();
        }
        ("pardon", []) => return operator_targets(AccessTargetHints::BannedPlayers),
        ("whitelist", ["remove"]) => return operator_targets(AccessTargetHints::Whitelist),
        ("tp", [target, _, _, _]) if is_valid_name(target) || *target == "@s" => &["facing"],
        ("tp", []) => {
            return player_names()
                .into_iter()
                .chain(["@s"])
                .map(str::to_owned)
                .collect();
        }
        ("tp", [who]) => {
            let names = player_names();
            if *who != "@s" && !names.iter().any(|name| name.eq_ignore_ascii_case(who)) {
                return Vec::new();
            }
            return names.into_iter().chain(["@s"]).map(str::to_owned).collect();
        }
        ("msg" | "op" | "deop" | "ban" | "ban-ip", []) | ("whitelist", ["add"]) => {
            return player_names().into_iter().map(str::to_owned).collect();
        }
        _ => &[],
    };
    candidates.iter().map(|name| (*name).to_owned()).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PregenRequest {
    Start(u32, Option<ChunkPos>),
    Audit(u32, Option<ChunkPos>),
    Status,
    Cancel,
}

fn parse_pregen(args: &[&str]) -> Option<PregenRequest> {
    let parse_radius = |radius: &str| {
        if !radius.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let radius = radius.parse::<u32>().ok()?;
        (PREGEN_MIN_RADIUS..=PREGEN_MAX_RADIUS)
            .contains(&radius)
            .then_some(radius)
    };
    let parse_coord = |coord: &str| {
        let digits = coord.strip_prefix('-').unwrap_or(coord);
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        coord.parse::<i32>().ok()
    };
    match args {
        ["pregen", "status"] => Some(PregenRequest::Status),
        ["pregen", "cancel"] => Some(PregenRequest::Cancel),
        ["pregen", "audit", radius] => Some(PregenRequest::Audit(parse_radius(radius)?, None)),
        ["pregen", "audit", "at", x, z, radius] => Some(PregenRequest::Audit(
            parse_radius(radius)?,
            Some(ChunkPos::new(parse_coord(x)?, parse_coord(z)?)),
        )),
        ["pregen", "at", x, z, radius] => Some(PregenRequest::Start(
            parse_radius(radius)?,
            Some(ChunkPos::new(parse_coord(x)?, parse_coord(z)?)),
        )),
        ["pregen", radius] => Some(PregenRequest::Start(parse_radius(radius)?, None)),
        _ => None,
    }
}

fn parse_test_item<'a>(args: &[&'a str]) -> Option<(&'a str, i32)> {
    let (name, count) = match args {
        ["test-item", name] => (*name, 1),
        ["test-item", name, count] => (*name, count.parse().ok()?),
        _ => return None,
    };
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    ((TEST_ITEM_NAMES.contains(&name)
        || CRAFTING_FIXTURE_NAMES.contains(&name)
        || FOOD_FIXTURE_NAMES.contains(&name)
        || matches!(name, "bone_meal" | "wet_sponge"))
        && (1..=64).contains(&count))
    .then_some((name, count))
}

fn parse_dimension<'a>(args: &[&'a str]) -> Option<(Dimension, Option<&'a str>)> {
    let (name, target) = match args {
        ["dimension", name] => (*name, None),
        ["dimension", name, target] => (*name, Some(*target)),
        _ => return None,
    };
    DIMENSION_NAMES.contains(&name).then_some(())?;
    Some((name.parse().ok()?, target))
}

pub(super) fn suggest(g: &Game, player: PlayerId, transaction_id: i32, text: &str) -> CommandSuggestions {
    let (begin, start, length) = replacement_range(text);
    let prior = &text[..begin];
    let tokens: Vec<_> = prior
        .strip_prefix('/')
        .unwrap_or(prior)
        .split_ascii_whitespace()
        .collect();
    let typed = &text[begin..];
    let lower = typed.to_ascii_lowercase();
    let namespaced = tokens.is_empty() && lower.starts_with("minecraft:");
    let denied_text = text.chars().any(|c| c.is_control() && c != '\t');
    let mut matches: Vec<_> = if denied_text {
        Vec::new()
    } else {
        let candidates = if matches!(tokens.as_slice(), [name] if command_label(&name.to_ascii_lowercase()) == "trigger")
        {
            g.scoreboard
                .enabled_triggers(g.player(player).name())
                .map(str::to_owned)
                .collect()
        } else {
            options(
                g.player(player).op_level,
                &tokens,
                || g.players().map(|p| p.name()).collect(),
                |target| {
                    g.net
                        .access
                        .operator_target_hints(target, &lower, MAX_SUGGESTIONS)
                },
            )
        };
        candidates
            .into_iter()
            .filter(|option| !namespaced || has_vanilla_namespace(option))
            .map(|option| {
                if namespaced {
                    format!("minecraft:{option}")
                } else {
                    option
                }
            })
            .filter(|option| option.to_ascii_lowercase().starts_with(&lower))
            .collect()
    };
    matches.sort_unstable_by_key(|name| name.to_ascii_lowercase());
    matches.dedup();
    matches.truncate(MAX_SUGGESTIONS);
    CommandSuggestions {
        transaction_id,
        start,
        length,
        matches,
    }
}

fn reply(g: &mut Game, src: Source, text: Text) {
    match src {
        Source::Console => tracing::info!("{}", text.to_plain()),
        Source::Player(i) => g.send_message(i, text),
    }
}

fn pinned_vault_version(version: ProtocolVersion) -> bool {
    matches!(
        version,
        ProtocolVersion::V1_16_5 | ProtocolVersion::V1_21_4 | ProtocolVersion::V1_21_11
    )
}

fn pinned_vault_player_allowed(session: Option<(ProtocolVersion, u8, u8)>) -> bool {
    session.is_some_and(|(version, session_level, current_level)| {
        pinned_vault_version(version) && session_level >= 2 && current_level >= 2
    })
}

pub(super) fn pinned_vault_reply(g: &mut Game, src: Source, response: Option<String>) {
    if g.stopping {
        return;
    }
    if let Source::Player(i) = src {
        let session = g.index.contains_key(&i).then(|| {
            let player = g.player(i);
            let current = g.net.access.operator_level(player.profile.uuid);
            (player.version, player.op_level, current)
        });
        if !pinned_vault_player_allowed(session) {
            return;
        }
    }
    if let Some(text) = response {
        reply(g, src, Text::literal(text));
    } else {
        error(g, src, Text::literal("Pinned Vault did not answer."));
    }
}

fn parse_tellraw(input: &str) -> Option<Text> {
    use serde_json::Value;

    fn component(value: Value, depth: u8, budget: &mut usize) -> Option<Text> {
        if depth > 8 || *budget == 0 {
            return None;
        }
        *budget -= 1;
        fn literal(value: String) -> Option<Text> {
            // JSON escapes cannot be used to inject a second command or control character.
            (!value.chars().any(|c| c.is_control() && c != '\n')).then(|| Text::literal(value))
        }
        match value {
            Value::String(value) => literal(value),
            Value::Array(children) => {
                if children.len() > *budget {
                    return None;
                }
                let mut children = children.into_iter();
                // Minecraft uses the first component as the parent, including its style and any
                // preexisting children. Following entries are appended, not emitted separately.
                let mut text = component(children.next()?, depth + 1, budget)?;
                for child in children {
                    text.extra.push(component(child, depth + 1, budget)?);
                }
                Some(text)
            }
            Value::Object(mut object) => {
                let mut text = match object.remove("text")? {
                    Value::String(value) => literal(value)?,
                    _ => return None,
                };
                for (key, value) in object {
                    match key.as_str() {
                        "color" => text.style.color = Some(morecore_text::Color::parse(value.as_str()?)?),
                        "font" => {
                            let name = value.as_str()?;
                            if name.len() > 128 {
                                return None;
                            }
                            let font = morecore_types::Identifier::parse(name).ok()?;
                            if font.path().is_empty() {
                                return None;
                            }
                            text.style.font = Some(font.to_string());
                        }
                        "bold" => text.style.bold = Some(value.as_bool()?),
                        "italic" => text.style.italic = Some(value.as_bool()?),
                        "underlined" => text.style.underlined = Some(value.as_bool()?),
                        "strikethrough" => text.style.strikethrough = Some(value.as_bool()?),
                        "obfuscated" => text.style.obfuscated = Some(value.as_bool()?),
                        "extra" => {
                            let Value::Array(children) = value else {
                                return None;
                            };
                            if children.len() > *budget {
                                return None;
                            }
                            for child in children {
                                text.extra.push(component(child, depth + 1, budget)?);
                            }
                        }
                        // Selectors, dynamic content and interaction events are not supported.
                        _ => return None,
                    }
                }
                Some(text)
            }
            _ => None,
        }
    }

    if input.len() > 4096 {
        return None;
    }
    component(serde_json::from_str(input).ok()?, 0, &mut 64)
}

fn score_slot_names() -> impl Iterator<Item = &'static str> {
    morecore_protocol::packets::scoreboard::ScoreSlot::NAMED
        .into_iter()
        .map(|(_, key)| key)
        .chain(["belowName"])
}

fn valid_team_message(message: &str) -> bool {
    !message.is_empty()
        && message.encode_utf16().take(257).count() <= 256
        && !message.chars().any(|c| c == '§' || c.is_control())
}

fn team_message(g: &mut Game, src: Source, message: &str) {
    if !valid_team_message(message) {
        error(
            g,
            src,
            Text::literal("Expected a plain team message of 1–256 characters."),
        );
        return;
    }
    let Source::Player(sender) = src else {
        error(g, src, tr("commands.teammsg.failed.noteam", Vec::new()));
        return;
    };
    let from = g.player(sender);
    let Some((id, title)) = g.teams.chat_context(from.name()) else {
        error(g, src, tr("commands.teammsg.failed.noteam", Vec::new()));
        return;
    };
    // Team ids, not labels, determine audiences. Dispatch is synchronous
    // with team mutations; no stale membership survives to the next tick.
    let recipients: Vec<_> = g
        .players()
        .filter(|player| {
            player.id != sender
                && g.teams
                    .chat_context(player.name())
                    .is_some_and(|(other, _)| other == id)
        })
        .map(|player| player.id)
        .collect();
    let parts = vec![
        Text::literal("[")
            .append(title.clone())
            .append(Text::literal("]")),
        from.display_name(),
        Text::literal(message),
    ];
    let incoming = tr("chat.type.team.text", parts.clone());
    for id in recipients {
        g.send_message(id, incoming.clone());
    }
    reply(g, src, tr("chat.type.team.sent", parts));
}

fn team_command(g: &mut Game, src: Source, args: &[&str], rest: &str) {
    use super::team::{COLORS, Cosmetic, Error as TeamError, NAMETAG_VISIBILITY, Wire};
    let fail = |g: &mut Game, message: &'static str| error(g, src, Text::literal(message));
    let events = match args {
        ["list"] => {
            let ids: Vec<_> = g.teams.ids().collect();
            let text = if ids.is_empty() {
                "No teams.".to_owned()
            } else {
                format!("Teams: {}", ids.join(", "))
            };
            reply(g, src, Text::literal(text));
            return;
        }
        ["list", id] => {
            match g.teams.members(id) {
                Ok(members) if members.is_empty() => {
                    reply(g, src, Text::literal(format!("Team {id} has no members.")));
                }
                Ok(members) => reply(
                    g,
                    src,
                    Text::literal(format!(
                        "Team {id} members ({}): {}",
                        members.len(),
                        members.join(", ")
                    )),
                ),
                Err(_) => fail(g, "No such team."),
            }
            return;
        }
        ["empty", id] => g.teams.empty(id).map(|event| event.into_iter().collect()),
        ["add", id, title @ ..] => {
            let title = if title.is_empty() {
                Text::literal(*id)
            } else {
                let tail = rest["add".len()..].trim_start();
                let Some(title) = parse_tellraw(tail[id.len()..].trim_start()) else {
                    fail(g, "Expected a supported JSON display name.");
                    return;
                };
                title
            };
            g.teams.create(id, title).map(|event| vec![event])
        }
        ["modify", id, field @ ("displayName" | "prefix" | "suffix"), _, ..] => {
            let tail = rest["modify".len()..].trim_start();
            let tail = tail[id.len()..].trim_start();
            let Some(text) = parse_tellraw(tail[field.len()..].trim_start()) else {
                fail(g, "Expected a supported JSON display name.");
                return;
            };
            let text = Box::new(text);
            let cosmetic = match *field {
                "displayName" => Cosmetic::Title(text),
                "prefix" => Cosmetic::Prefix(text),
                _ => Cosmetic::Suffix(text),
            };
            g.teams
                .modify(id, cosmetic)
                .map(|event| event.into_iter().collect())
        }
        ["modify", id, "color", name] => {
            let Some((_, color)) = COLORS.iter().find(|(candidate, _)| candidate == name) else {
                fail(g, "Expected a supported named team color.");
                return;
            };
            g.teams
                .modify(id, Cosmetic::Color(*color))
                .map(|event| event.into_iter().collect())
        }
        ["modify", id, "nametagVisibility", name] => {
            let Some((_, visibility)) = NAMETAG_VISIBILITY.iter().find(|(candidate, _)| candidate == name)
            else {
                fail(
                    g,
                    "Expected nametagVisibility always, never, hideForOtherTeams, or hideForOwnTeam.",
                );
                return;
            };
            g.teams
                .modify(id, Cosmetic::Visibility(*visibility))
                .map(|event| event.into_iter().collect())
        }
        ["modify", id, "collisionRule", name] => {
            let Some((_, rule)) = super::team::COLLISION_RULES
                .iter()
                .find(|(candidate, _)| candidate == name)
            else {
                fail(
                    g,
                    "Expected collisionRule always, never, pushOtherTeams, or pushOwnTeam.",
                );
                return;
            };
            g.teams
                .modify(id, Cosmetic::Collision(*rule))
                .map(|event| event.into_iter().collect())
        }
        ["modify", id, "friendlyFire", allowed] => {
            let Ok(allowed) = allowed.parse::<bool>() else {
                fail(g, "Expected friendlyFire true or false.");
                return;
            };
            g.teams
                .modify(id, Cosmetic::FriendlyFire(allowed))
                .map(|event| event.into_iter().collect())
        }
        ["modify", id, "seeFriendlyInvisibles", allowed] => {
            let Ok(allowed) = allowed.parse::<bool>() else {
                fail(g, "Expected seeFriendlyInvisibles true or false.");
                return;
            };
            g.teams
                .modify(id, Cosmetic::SeeFriendlyInvisible(allowed))
                .map(|event| event.into_iter().collect())
        }
        ["remove", id] => g.teams.remove(id).map(|event| vec![event]),
        ["join", id] | ["join", id, "@s"] => {
            let Some(player) = exact_player_target(g, src, "@s").filter(|&id| !g.player(id).removed) else {
                fail(g, "Expected a live player for @s.");
                return;
            };
            let name = g.player(player).name().to_owned();
            g.teams.join(id, &name)
        }
        ["leave"] | ["leave", "@s"] => {
            let Some(player) = exact_player_target(g, src, "@s").filter(|&id| !g.player(id).removed) else {
                fail(g, "Expected a live player for @s.");
                return;
            };
            let name = g.player(player).name().to_owned();
            g.teams.leave(&name).map(|event| vec![event])
        }
        ["join", id, holder] => g.teams.join(id, holder),
        ["leave", holder] => g.teams.leave(holder).map(|event| vec![event]),
        _ => {
            fail(
                g,
                "Usage: /team <add id [JSON] | remove id | list [id] | empty id | join id [holder|@s] | leave [holder|@s] | modify id field value>.",
            );
            return;
        }
    };
    match events {
        Ok(events) => {
            for event in &events {
                g.broadcast(&Wire(event));
            }
            reply(g, src, Text::literal("Team updated."));
        }
        Err(err) => fail(
            g,
            match err {
                TeamError::InvalidName => "Expected a bounded literal team or holder name, not a selector.",
                TeamError::AlreadyExists => "That team already exists.",
                TeamError::TooManyTeams => "Team capacity reached (32).",
                TeamError::UnknownTeam => "No such team.",
                TeamError::TooManyMembers => "Team member capacity reached (64).",
                TeamError::Unassigned => "That member is not assigned to a team.",
            },
        ),
    }
}

fn plain_scoreboard_text(raw: &str) -> Option<Text> {
    use serde_json::Value;
    if raw.len() > 1024 {
        return None;
    }
    let literal = match serde_json::from_str::<Value>(raw).ok()? {
        Value::String(text) => text,
        Value::Object(mut object) if object.len() == 1 => match object.remove("text")? {
            Value::String(text) => text,
            _ => return None,
        },
        _ => return None,
    };
    (literal.encode_utf16().count() <= 64 && !literal.chars().any(char::is_control))
        .then(|| Text::literal(literal))
}

fn parse_score_number_style(input: &str) -> Option<morecore_protocol::packets::scoreboard::ScoreNumberStyle> {
    use morecore_protocol::packets::scoreboard::ScoreNumberStyle;
    use serde_json::Value;

    if input.len() > 512 {
        return None;
    }
    let Value::Object(object) = serde_json::from_str(input).ok()? else {
        return None;
    };
    let mut style = ScoreNumberStyle::default();
    for (field, value) in object {
        match field.as_str() {
            "color" => {
                let name = value.as_str()?;
                if name
                    .strip_prefix('#')
                    .is_some_and(|hex| !hex.bytes().all(|c| c.is_ascii_hexdigit()))
                {
                    return None;
                }
                style.color = Some(morecore_text::Color::parse(name)?);
            }
            "bold" => style.bold = Some(value.as_bool()?),
            "italic" => style.italic = Some(value.as_bool()?),
            "underlined" => style.underlined = Some(value.as_bool()?),
            "strikethrough" => style.strikethrough = Some(value.as_bool()?),
            "obfuscated" => style.obfuscated = Some(value.as_bool()?),
            _ => return None,
        }
    }
    Some(style)
}

fn parse_trigger<'a>(args: &[&'a str]) -> Option<(&'a str, super::scoreboard::TriggerChange)> {
    use super::scoreboard::TriggerChange;

    match args {
        [objective] => Some((objective, TriggerChange::Add(1))),
        [objective, "add", value] => Some((objective, TriggerChange::Add(value.parse().ok()?))),
        [objective, "set", value] => Some((objective, TriggerChange::Set(value.parse().ok()?))),
        _ => None,
    }
}

fn trigger_command(g: &mut Game, src: Source, args: &[&str]) {
    use super::scoreboard::{Error, TriggerChange, Wire};

    let Source::Player(id) = src else {
        error(g, src, tr("permissions.requires.player", Vec::new()));
        return;
    };
    let Some((objective, change)) = parse_trigger(args) else {
        error(
            g,
            src,
            Text::literal("Expected /trigger <objective> [add|set <signed 32-bit value>]."),
        );
        return;
    };
    let holder = g.player(id).name().to_owned();
    match g.scoreboard.activate_trigger(objective, &holder, change) {
        Ok(events) => {
            for event in &events {
                g.broadcast(&Wire(event));
            }
            let mut args_text = vec![Text::literal(objective)];
            let key = if args.len() == 1 {
                "commands.trigger.simple.success"
            } else {
                match change {
                    TriggerChange::Add(value) => {
                        args_text.push(Text::literal(value.to_string()));
                        "commands.trigger.add.success"
                    }
                    TriggerChange::Set(value) => {
                        args_text.push(Text::literal(value.to_string()));
                        "commands.trigger.set.success"
                    }
                }
            };
            reply(g, src, tr(key, args_text));
        }
        Err(Error::TriggerNotEnabled) => error(g, src, tr("commands.trigger.failed.unprimed", Vec::new())),
        Err(_) => error(g, src, tr("commands.trigger.failed.invalid", Vec::new())),
    }
}

fn scoreboard_command(g: &mut Game, src: Source, args: &[&str], rest: &str) {
    use super::scoreboard::{Error as ScoreError, NumberFormat, OPERATIONS, Wire};
    use morecore_protocol::packets::scoreboard::{ScoreRender, ScoreSlot};

    let fail = |g: &mut Game, message: &'static str| error(g, src, Text::literal(message));
    // Only the two read operations below resolve @s. Named holders (including
    // offline and fake entries) and all mutation paths keep their old semantics.
    let read_holder = |g: &Game, holder: &str| {
        if holder == "@s" {
            exact_player_target(g, src, holder)
                .filter(|&id| !g.player(id).removed)
                .map(|id| g.player(id).name().to_owned())
        } else {
            Some(holder.to_owned())
        }
    };
    let events = match args {
        ["players", "list"] => {
            const MAX_LISTED_HOLDERS: usize = 64;
            let holders = g.scoreboard.holders();
            let count = holders.len();
            let message = if count == 0 {
                "No scoreboard holders.".to_owned()
            } else {
                let shown = holders
                    .into_iter()
                    .take(MAX_LISTED_HOLDERS)
                    .collect::<Vec<_>>()
                    .join(", ");
                if count > MAX_LISTED_HOLDERS {
                    format!("Scoreboard holders ({count}, showing first {MAX_LISTED_HOLDERS}): {shown}")
                } else {
                    format!("Scoreboard holders ({count}): {shown}")
                }
            };
            reply(g, src, Text::literal(message));
            return;
        }
        ["players", "list", holder] => {
            let Some(holder) = read_holder(g, holder) else {
                fail(g, "Expected a live player for @s.");
                return;
            };
            let Ok(scores) = g.scoreboard.holder_scores(&holder) else {
                fail(g, "Expected one literal scoreboard holder, not a selector.");
                return;
            };
            let message = if scores.is_empty() {
                format!("No scoreboard scores for {holder}.")
            } else {
                let scores = scores
                    .into_iter()
                    .map(|(objective, value)| format!("{objective}={value}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("Scoreboard scores for {holder}: {scores}")
            };
            reply(g, src, Text::literal(message));
            return;
        }
        ["players", "set", holder, objective, raw] => {
            let Ok(value) = raw.parse::<i32>() else {
                fail(g, "Expected a signed 32-bit scoreboard score.");
                return;
            };
            g.scoreboard.set_score(objective, holder, value)
        }
        ["players", action @ ("add" | "remove"), holder, objective, raw] => {
            let Ok(amount) = raw.parse::<i32>() else {
                fail(g, "Expected a nonnegative 32-bit scoreboard amount.");
                return;
            };
            if amount < 0 {
                fail(g, "Expected a nonnegative 32-bit scoreboard amount.");
                return;
            }
            let delta = if *action == "add" { amount } else { -amount };
            g.scoreboard.add_to_score(objective, holder, delta)
        }
        [
            "players",
            "operation",
            target,
            target_objective,
            symbol,
            source,
            source_objective,
        ] => {
            let Some((_, operation)) = OPERATIONS.into_iter().find(|&(key, _)| key == *symbol) else {
                fail(
                    g,
                    "Expected scoreboard operation =, +=, -=, *=, /=, %=, <, >, or ><.",
                );
                return;
            };
            g.scoreboard
                .operate(target_objective, target, operation, source_objective, source)
        }
        ["players", "display", "name", holder, objective] => {
            g.scoreboard.set_row_name(objective, holder, None)
        }
        ["players", "display", "name", holder, objective, _, ..] => {
            let mut tail = rest;
            for token in ["players", "display", "name", holder, objective] {
                tail = tail[token.len()..].trim_start();
            }
            let Some(name) = plain_scoreboard_text(tail) else {
                fail(
                    g,
                    "Expected display name with one plain JSON string or text object, up to 64 UTF-16 units.",
                );
                return;
            };
            g.scoreboard.set_row_name(objective, holder, Some(name))
        }
        ["players", "display", ..] => {
            fail(
                g,
                "Expected players display name <holder> <objective> [plain JSON text].",
            );
            return;
        }
        ["players", "numberformat", holder, objective] => {
            g.scoreboard
                .set_row_format(objective, holder, NumberFormat::Default)
        }
        ["players", "numberformat", holder, objective, "blank"] => {
            g.scoreboard
                .set_row_format(objective, holder, NumberFormat::Blank)
        }
        ["players", "numberformat", holder, objective, "fixed", _, ..] => {
            let mut tail = rest;
            for token in ["players", "numberformat", holder, objective, "fixed"] {
                tail = tail[token.len()..].trim_start();
            }
            let Some(contents) = plain_scoreboard_text(tail) else {
                fail(
                    g,
                    "Expected fixed numberformat with one plain JSON string or text object, up to 64 UTF-16 units.",
                );
                return;
            };
            g.scoreboard
                .set_row_format(objective, holder, NumberFormat::Fixed(Box::new(contents)))
        }
        ["players", "numberformat", holder, objective, "styled", _, ..] => {
            let mut tail = rest;
            for token in ["players", "numberformat", holder, objective, "styled"] {
                tail = tail[token.len()..].trim_start();
            }
            let Some(style) = parse_score_number_style(tail) else {
                fail(
                    g,
                    "Expected styled numberformat with a bounded JSON object containing only color and boolean decorations.",
                );
                return;
            };
            g.scoreboard
                .set_row_format(objective, holder, NumberFormat::Styled(style))
        }
        ["players", "numberformat", ..] => {
            fail(
                g,
                "Expected players numberformat <holder> <objective> [blank|fixed <plain JSON text>|styled <style object>]. Modern clients only render the override.",
            );
            return;
        }
        ["players", "reset", holder] => g.scoreboard.reset_holder(holder),
        ["players", "reset", holder, objective] => g.scoreboard.reset_score(objective, holder),
        ["players", "enable", target, objective] => {
            let Some(id) = exact_player_target(g, src, target).filter(|&id| !g.player(id).removed) else {
                fail(g, "Expected one online trigger target or @s.");
                return;
            };
            let holder = g.player(id).name().to_owned();
            g.scoreboard.enable_trigger(objective, &holder)
        }
        ["players", "get", holder, objective] => {
            let Some(holder) = read_holder(g, holder) else {
                fail(g, "Expected a live player for @s.");
                return;
            };
            match g.scoreboard.get_score(objective, &holder) {
                Ok(value) => reply(g, src, Text::literal(format!("Scoreboard score: {value}"))),
                Err(ScoreError::InvalidHolder) => {
                    fail(g, "Expected one literal scoreboard holder, not a selector.")
                }
                Err(ScoreError::MissingScore) => fail(g, "No such scoreboard score."),
                Err(ScoreError::NotFound) => fail(g, "No such scoreboard objective."),
                Err(_) => unreachable!("read returns only validation or missing errors"),
            }
            return;
        }

        ["objectives", "list"] => {
            let ids: Vec<_> = g.scoreboard.ids().collect();
            let message = if ids.is_empty() {
                "No scoreboard objectives.".to_owned()
            } else {
                format!("Scoreboard objectives: {}", ids.join(", "))
            };
            reply(g, src, Text::literal(message));
            return;
        }
        [
            "objectives",
            "add",
            name,
            criterion @ ("dummy" | "trigger"),
            text @ ..,
        ] => {
            let title = if text.is_empty() {
                Text::literal(*name)
            } else {
                let tail = rest["objectives".len()..].trim_start();
                let tail = tail["add".len()..].trim_start();
                let tail = tail[name.len()..].trim_start();
                let Some(title) = parse_tellraw(tail[criterion.len()..].trim_start()) else {
                    fail(g, "Expected a supported JSON display name.");
                    return;
                };
                title
            };
            let created = if *criterion == "trigger" {
                g.scoreboard.create_trigger(name, title)
            } else {
                g.scoreboard.create(name, title)
            };
            match created {
                Ok(()) => reply(
                    g,
                    src,
                    Text::literal("Added scoreboard objective (not displayed)."),
                ),
                Err(ScoreError::InvalidName) => fail(g, "Expected an objective name of 1–16 characters."),
                Err(ScoreError::Exists) => fail(g, "That scoreboard objective already exists."),
                Err(ScoreError::TooManyObjectives) => fail(g, "Scoreboard objective capacity reached."),
                Err(_) => unreachable!("creation does not look up scores"),
            }
            return;
        }
        ["objectives", "modify", name, "displayname", _, ..] => {
            let tail = rest["objectives".len()..].trim_start();
            let tail = tail["modify".len()..].trim_start();
            let tail = tail[name.len()..].trim_start();
            let Some(title) = parse_tellraw(tail["displayname".len()..].trim_start()) else {
                fail(g, "Expected a supported JSON display name.");
                return;
            };
            g.scoreboard.modify(name, Some(title), None)
        }
        ["objectives", "modify", name, "rendertype", raw] => {
            let render = match *raw {
                "integer" => ScoreRender::Integer,
                "hearts" => ScoreRender::Hearts,
                _ => {
                    fail(g, "Expected scoreboard render type integer or hearts.");
                    return;
                }
            };
            g.scoreboard.modify(name, None, Some(render))
        }
        ["objectives", "modify", name, "numberformat"] => {
            g.scoreboard.set_number_format(name, NumberFormat::Default)
        }
        ["objectives", "modify", name, "numberformat", "blank"] => {
            g.scoreboard.set_number_format(name, NumberFormat::Blank)
        }
        ["objectives", "modify", name, "numberformat", "fixed", _, ..] => {
            let mut tail = rest;
            for token in ["objectives", "modify", name, "numberformat", "fixed"] {
                tail = tail[token.len()..].trim_start();
            }
            let Some(contents) = plain_scoreboard_text(tail) else {
                fail(
                    g,
                    "Expected fixed numberformat with one plain JSON string or text object, up to 64 UTF-16 units.",
                );
                return;
            };
            g.scoreboard
                .set_number_format(name, NumberFormat::Fixed(Box::new(contents)))
        }
        ["objectives", "modify", name, "numberformat", "styled", _, ..] => {
            let mut tail = rest;
            for token in ["objectives", "modify", name, "numberformat", "styled"] {
                tail = tail[token.len()..].trim_start();
            }
            let Some(style) = parse_score_number_style(tail) else {
                fail(
                    g,
                    "Expected styled numberformat with a bounded JSON object containing only color and boolean decorations.",
                );
                return;
            };
            g.scoreboard.set_number_format(name, NumberFormat::Styled(style))
        }
        ["objectives", "modify", _, "numberformat", ..] => {
            fail(
                g,
                "Expected numberformat blank, fixed with plain JSON text, styled with a style object, or no mode to restore the default. Supported by 1.21+ clients.",
            );
            return;
        }
        ["objectives", "remove", name] => g.scoreboard.remove(name),
        ["objectives", "setdisplay", slot, objective @ ..] if objective.len() <= 1 => {
            let Some(slot) = ScoreSlot::from_name(slot) else {
                fail(
                    g,
                    "Expected scoreboard slot list, sidebar, below_name, or sidebar.team.<color>.",
                );
                return;
            };
            g.scoreboard.display(slot, objective.first().copied())
        }
        _ => {
            fail(
                g,
                "Usage: /scoreboard <objectives ... | players list [holder] | players reset holder [objective] | players set|get|add|remove holder objective [score] | players operation target objective op source objective>.",
            );
            return;
        }
    };
    match events {
        Ok(events) => {
            for event in &events {
                g.broadcast(&Wire(event));
            }
            reply(g, src, Text::literal("Scoreboard updated."));
        }
        Err(ScoreError::NotFound) => fail(g, "No such scoreboard objective."),
        Err(ScoreError::InvalidHolder) => fail(g, "Expected one literal scoreboard holder, not a selector."),
        Err(ScoreError::TooManyHolders) => fail(g, "Scoreboard holder capacity reached (64)."),
        Err(ScoreError::MissingScore) => fail(g, "No such scoreboard score."),
        Err(ScoreError::DivisionByZero) => fail(g, "Cannot divide a scoreboard score by zero."),
        Err(ScoreError::InvalidTrigger) => fail(g, "Expected a trigger scoreboard objective."),
        Err(_) => unreachable!("update returns only existence, arithmetic or bounds errors"),
    }
}

fn format_boss_audience(mut names: Vec<&str>) -> String {
    names.sort_unstable();
    let mut message = format!("Boss bar assigned players: {}", names.len());
    if !names.is_empty() {
        message.push_str(" (");
        message.push_str(&names.join(", "));
        message.push(')');
    }
    message
}

fn bossbar_command(g: &mut Game, src: Source, args: &[&str], rest: &str) {
    use super::bossbar::{COLORS, Error as BarError, STYLES, Update};
    use morecore_protocol::packets::boss::{BossEvent, BossFlags, BossOperation};
    use morecore_types::Identifier;

    let parse_id = |id: &str| (id.len() <= 64).then(|| Identifier::parse(id).ok()).flatten();
    let fail = |g: &mut Game, message: &'static str| error(g, src, Text::literal(message));
    if let [
        "set",
        raw_id,
        field @ ("name" | "value" | "max" | "color" | "style"),
        tail @ ..,
    ] = args
    {
        let Some(id) = parse_id(raw_id) else {
            fail(g, "Expected a namespaced boss bar ID up to 64 bytes.");
            return;
        };
        let update = match *field {
            "name" if !tail.is_empty() => {
                let rest = rest["set".len()..].trim_start();
                let rest = rest[raw_id.len()..].trim_start();
                let Some(title) = parse_tellraw(rest["name".len()..].trim_start()) else {
                    fail(g, "Expected a supported JSON text component.");
                    return;
                };
                g.boss_bars.set_title(&id, title)
            }
            "value" | "max" if tail.len() == 1 => {
                let Ok(value) = tail[0].parse::<u32>() else {
                    fail(g, "Expected an integer in the boss bar value range.");
                    return;
                };
                g.boss_bars.set_progress_bound(&id, value, *field == "max")
            }
            "color" if tail.len() == 1 => {
                let Some((_, color)) = COLORS.iter().find(|(name, _)| *name == tail[0]) else {
                    fail(g, "Expected a supported boss bar color.");
                    return;
                };
                g.boss_bars.set_style(&id, Some(*color), None)
            }
            "style" if tail.len() == 1 => {
                let Some((_, overlay)) = STYLES.iter().find(|(name, _)| *name == tail[0]) else {
                    fail(g, "Expected a supported boss bar style.");
                    return;
                };
                g.boss_bars.set_style(&id, None, Some(*overlay))
            }
            _ => {
                fail(g, "Expected a supported boss bar update.");
                return;
            }
        };
        let update = match update {
            Ok(update) => update,
            Err(BarError::InvalidValue) => {
                fail(g, "Expected value 0..2147483647 or max 1..2147483647.");
                return;
            }
            Err(BarError::NotFound) => {
                fail(g, "No such boss bar.");
                return;
            }
            Err(_) => unreachable!("updates return only existence or value errors"),
        };
        let send = |g: &mut Game, viewers: Vec<PlayerId>, packet: BossEvent<'_>| {
            for id in viewers {
                if g.index.contains_key(&id) && !g.player(id).removed {
                    g.player_mut(id).conn.send(&packet);
                }
            }
        };
        match update {
            Some(Update::Title { uuid, viewers, title }) => {
                send(
                    g,
                    viewers,
                    BossEvent {
                        uuid,
                        operation: BossOperation::UpdateTitle(&title),
                    },
                );
            }
            Some(Update::Progress {
                uuid,
                viewers,
                progress,
            }) => {
                send(
                    g,
                    viewers,
                    BossEvent {
                        uuid,
                        operation: BossOperation::UpdateProgress(progress),
                    },
                );
            }
            Some(Update::Style {
                uuid,
                viewers,
                color,
                overlay,
            }) => {
                send(
                    g,
                    viewers,
                    BossEvent {
                        uuid,
                        operation: BossOperation::UpdateStyle { color, overlay },
                    },
                );
            }
            None => {}
        }
        reply(g, src, Text::literal("Boss bar display updated."));
        return;
    }
    let changes = match args {
        ["get", raw_id, query] => {
            let Some(id) = parse_id(raw_id) else {
                fail(g, "Expected a namespaced boss bar ID up to 64 bytes.");
                return;
            };
            let Ok(summary) = g.boss_bars.summary(&id) else {
                fail(g, "No such boss bar.");
                return;
            };
            let response = match *query {
                "value" => format!("Boss bar value: {}", summary.value),
                "max" => format!("Boss bar max: {}", summary.maximum),
                "visible" => format!("Boss bar visible: {}", summary.visible),
                "players" => {
                    let mut names = Vec::with_capacity(summary.assigned);
                    if let Some(viewers) = g.boss_bars.viewer_ids(&id) {
                        names.extend(
                            viewers
                                .filter(|viewer| g.index.contains_key(viewer))
                                .map(|viewer| g.player(viewer))
                                .filter(|player| !player.removed)
                                .map(super::player::Player::name),
                        );
                    }
                    format_boss_audience(names)
                }
                _ => {
                    fail(g, "Expected value, max, visible, or players.");
                    return;
                }
            };
            reply(g, src, Text::literal(response));
            return;
        }
        ["set", raw_id, "visible", value] => {
            let Some(id) = parse_id(raw_id) else {
                fail(g, "Expected a namespaced boss bar ID up to 64 bytes.");
                return;
            };
            let Ok(visible) = value.parse::<bool>() else {
                fail(g, "Expected visible true or false.");
                return;
            };
            g.boss_bars.set_visible(&id, visible)
        }

        ["list"] => {
            let ids: Vec<_> = g.boss_bars.ids().map(Identifier::as_str).collect();
            let message = if ids.is_empty() {
                "No boss bars.".to_owned()
            } else {
                format!("Boss bars: {}", ids.join(", "))
            };
            reply(g, src, Text::literal(message));
            return;
        }
        ["add", raw_id, _, ..] => {
            let Some(id) = parse_id(raw_id) else {
                fail(g, "Expected a namespaced boss bar ID up to 64 bytes.");
                return;
            };
            let tail = rest["add".len()..].trim_start();
            let Some(title) = parse_tellraw(tail[raw_id.len()..].trim_start()) else {
                fail(g, "Expected a supported JSON text component.");
                return;
            };
            match g.boss_bars.create(id, title) {
                Ok(()) => reply(g, src, Text::literal("Created boss bar (no viewers assigned).")),
                Err(BarError::AlreadyExists) => fail(g, "That boss bar already exists."),
                Err(BarError::TooManyBars | BarError::IdSpaceExhausted) => {
                    fail(g, "Boss bar capacity reached.")
                }
                Err(_) => unreachable!("creation returns only capacity or duplicate errors"),
            }
            return;
        }
        ["remove", raw_id] => {
            let Some(id) = parse_id(raw_id) else {
                fail(g, "Expected a namespaced boss bar ID up to 64 bytes.");
                return;
            };
            g.boss_bars.remove(&id)
        }
        ["set", raw_id, "players", targets @ ..] if targets.len() <= 1 => {
            let Some(id) = parse_id(raw_id) else {
                fail(g, "Expected a namespaced boss bar ID up to 64 bytes.");
                return;
            };
            let viewers: Vec<PlayerId> = match targets.first().map(|target| parse_entity_probe(target)) {
                None => Vec::new(),
                Some(Some(EntityProbe::Selector { all: true, tag })) => g
                    .players()
                    .filter(|p| !p.removed && session_tag_matches(p.tags.values(), tag))
                    .take(super::bossbar::MAX_RECIPIENTS + 1)
                    .map(|p| p.id)
                    .collect(),
                Some(Some(EntityProbe::Selector { all: false, tag })) => match src {
                    Source::Player(id) => {
                        let p = g.player(id);
                        (!p.removed && session_tag_matches(p.tags.values(), tag))
                            .then_some(id)
                            .into_iter()
                            .collect()
                    }
                    Source::Console => {
                        fail(g, "Expected an online player, @a, or player-only @s.");
                        return;
                    }
                },
                Some(Some(EntityProbe::Exact(name))) => {
                    match g.find_player(name).filter(|&id| !g.player(id).removed) {
                        Some(id) => vec![id],
                        None => {
                            fail(g, "No such online boss bar viewer.");
                            return;
                        }
                    }
                }
                Some(None) => {
                    fail(
                        g,
                        "Expected an online player, @a, or player-only @s, with optional [tag=name].",
                    );
                    return;
                }
            };
            g.boss_bars.assign(&id, viewers)
        }
        _ => {
            fail(
                g,
                "Usage: /bossbar <add id JSON | remove id | list | get id field | set id field ...>.",
            );
            return;
        }
    };
    let changes = match changes {
        Ok(changes) => changes,
        Err(BarError::NotFound) => {
            fail(g, "No such boss bar.");
            return;
        }
        Err(BarError::TooManyViewers) => {
            fail(g, "More than 256 viewers would match; no viewers changed.");
            return;
        }
        Err(_) => unreachable!("recipient actions return only existence or capacity errors"),
    };
    let remove = BossEvent {
        uuid: changes.uuid,
        operation: BossOperation::Remove,
    };
    for player in changes.remove {
        if g.index.contains_key(&player) && !g.player(player).removed {
            g.player_mut(player).conn.send(&remove);
        }
    }
    if let Some(title) = changes.title {
        let add = BossEvent {
            uuid: changes.uuid,
            operation: BossOperation::Add {
                title: &title,
                progress: changes.progress,
                color: changes.color,
                overlay: changes.overlay,
                flags: BossFlags::default(),
            },
        };
        for player in changes.add {
            if g.index.contains_key(&player) && !g.player(player).removed {
                g.player_mut(player).conn.send(&add);
            }
        }
    }
    let reply_text = match args {
        ["remove", ..] => "Removed boss bar.",
        ["set", _, "visible", _] => "Boss bar visibility updated.",
        _ => "Boss bar viewers updated.",
    };
    reply(g, src, Text::literal(reply_text));
}

const DIFFICULTIES: &[&str] = &["peaceful", "easy", "normal", "hard"];

fn difficulty_name(id: u8) -> Text {
    let name = DIFFICULTIES[usize::from(id)];
    tr(&format!("options.difficulty.{name}"), Vec::new())
}

fn difficulty_query(id: u8) -> Text {
    tr("commands.difficulty.query", vec![difficulty_name(id)])
}

fn error(g: &mut Game, src: Source, text: Text) {
    reply(g, src, text.color(NamedColor::Red));
}

pub(super) fn access_done(g: &mut Game, done: AccessResult) {
    // A disconnected requester does not cancel the change; the target may also have rejoined.
    if let Some((uuid, _)) = done.operator {
        // If a later write has already committed, do not publish an older level to the client.
        let level = g.net.access.operator_level(uuid);
        let target = g.players().find(|p| p.profile.uuid == uuid).map(|p| p.id);
        if let Some(target) = target {
            let p = g.player_mut(target);
            p.op_level = level;
            p.conn.send(&join::op_level_event(p.entity_id, level));
            p.conn.send(&tree_for(level));
        }
    }
    if matches!(done.source, Source::Player(id) if !g.index.contains_key(&id)) {
        return;
    }
    match done.result {
        Ok(name) if done.operator.is_some() => {
            let key = if done.operator.is_some_and(|(_, granted)| granted) {
                "commands.op.success"
            } else {
                "commands.deop.success"
            };
            reply(g, done.source, tr(key, vec![Text::literal(name)]));
        }
        Ok(message) => reply(g, done.source, Text::literal(message)),
        Err(message) => error(g, done.source, Text::literal(message)),
    }
}

fn access_profile(g: &Game, name: &str) -> Option<GameProfile> {
    if let Some(uuid) = parse_uuid(name) {
        return Some(GameProfile {
            uuid,
            name: uuid_string(uuid),
            properties: Vec::new(),
        });
    }
    if let Some(id) = g.find_player(name) {
        return Some(g.player(id).profile.clone());
    }
    if !g.config.online_mode && g.config.proxy == ProxyMode::None {
        return is_valid_name(name).then(|| GameProfile::offline(name));
    }
    cached_access_profile(g, name)
}

fn cached_access_profile(g: &Game, name: &str) -> Option<GameProfile> {
    (g.config.online_mode || g.config.proxy != ProxyMode::None)
        .then(|| g.net.access.cached_admin_profile(name))
        .flatten()
}

fn access_removal_fallback(g: &Game, name: &str) -> Option<u128> {
    if !g.config.online_mode && g.config.proxy == ProxyMode::None {
        return None;
    }
    access_profile(g, name).map(|p| p.uuid)
}

fn access_command(
    g: &Game,
    source: Source,
    name: &str,
    args: &[&str],
    rest: &str,
) -> Result<Option<AccessCommand>, &'static str> {
    use AccessCommand::*;
    let profile = |name| {
        access_profile(g, name)
            .ok_or("Unknown player. Use the UUID or connect the player; no unexpired cache entry matched.")
    };
    let with_reason = |target: &str| {
        let reason = rest[target.len()..].trim();
        if reason.is_empty() {
            "Banned by an operator.".into()
        } else {
            reason.chars().take(256).collect()
        }
    };
    Ok(Some(match (name, args) {
        ("whitelist", ["on"]) => Enable(true),
        ("whitelist", ["off"]) => Enable(false),
        ("whitelist", ["reload"]) => Reload,
        ("whitelist", ["list"]) => ListWhitelist,
        ("whitelist", ["add", target]) => {
            let p = profile(target)?;
            AddWhitelist {
                uuid: p.uuid,
                name: p.name,
            }
        }
        ("whitelist", ["add", target, name]) => {
            let uuid = parse_uuid(target).ok_or("Use a UUID when supplying a name.")?;
            if !is_valid_name(name) {
                return Err("Invalid Minecraft name.");
            }
            AddWhitelist {
                uuid,
                name: (*name).into(),
            }
        }
        ("whitelist", ["remove", target]) => RemoveWhitelist {
            target: (*target).into(),
            fallback: access_removal_fallback(g, target),
        },
        ("ban", [target, ..]) => {
            let p = profile(target)?;
            BanPlayer {
                uuid: p.uuid,
                name: p.name,
                reason: with_reason(target),
                by: source_name(g, source),
            }
        }
        ("ban-ip", [target, ..]) => {
            let ip = target
                .parse()
                .ok()
                .or_else(|| g.find_player(target).map(|id| g.player(id).address))
                .ok_or("Enter an IP address or the name of a connected player.")?;
            BanIp {
                ip,
                reason: with_reason(target),
                by: source_name(g, source),
            }
        }
        ("pardon", [target]) => PardonPlayer {
            target: (*target).into(),
            fallback: access_removal_fallback(g, target),
        },
        ("pardon-ip", [target]) => PardonIp(target.parse().map_err(|_| "Invalid IP address.")?),
        ("banlist", []) => ListBans {
            players: true,
            ips: true,
        },
        ("banlist", ["players"]) => ListBans {
            players: true,
            ips: false,
        },
        ("banlist", ["ips"]) => ListBans {
            players: false,
            ips: true,
        },
        _ => return Ok(None),
    }))
}

use morecore_protocol::packets::play::{PlainParticle, PlainParticleKind, SoundCategory};

// Keep the console's Overworld origin when loaded; a standalone Nether or
// End has no such world and must use its configured dimension instead.
fn console_origin_dimension(g: &Game) -> Dimension {
    if g.worlds[Dimension::Overworld as usize].is_some() {
        Dimension::Overworld
    } else {
        g.config.dimension
    }
}

fn command_source_position(g: &Game, src: Source) -> (Dimension, [f64; 3]) {
    match src {
        Source::Player(id) => (g.dimension_of(id), g.player(id).pos),
        Source::Console => {
            let dimension = console_origin_dimension(g);
            let spawn = g.world_for(dimension).spawn;
            (
                dimension,
                [
                    f64::from(spawn.x) + 0.5,
                    f64::from(spawn.y),
                    f64::from(spawn.z) + 0.5,
                ],
            )
        }
    }
}

const SAFE_COMMAND_BLOCKS: &[&str] = &[
    "air",
    "andesite",
    "cobblestone",
    "diorite",
    "dirt",
    "glass",
    "granite",
    "stone",
];

fn plain_command_block(name: &str) -> Option<morecore_data::BlockState> {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    if !SAFE_COMMAND_BLOCKS.contains(&name) {
        return None;
    }
    morecore_data::BlockState::default_of(name)
}

fn parse_block_coordinate(raw: &str, origin: f64) -> Option<i32> {
    let (relative, value) = raw.strip_prefix('~').map_or((false, raw), |value| (true, value));
    if !value.bytes().all(|c| c.is_ascii_digit() || c == b'-') {
        return None;
    }
    let value = if relative && value.is_empty() {
        0
    } else {
        value.parse::<i32>().ok()?
    };
    if relative {
        let block = origin.floor();
        // Float-to-integer casts saturate and map NaN to zero. A missing or
        // out-of-domain source must not resolve to an unrelated block.
        if !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&block) {
            return None;
        }
        (block as i32).checked_add(value)
    } else {
        Some(value)
    }
}

const SAFE_COMMAND_ITEMS: &[&str] = &[
    "cobblestone",
    "dirt",
    "glass",
    "oak_log",
    "stick",
    "stone",
    "torch",
];

fn plain_command_item(name: &str) -> Option<u16> {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    if !SAFE_COMMAND_ITEMS.contains(&name) {
        return None;
    }
    let item = morecore_data::item_by_name(name)?;
    (morecore_data::ITEMS[usize::from(item)].max_stack >= 64
        && morecore_types::ProtocolVersion::ALL.into_iter().all(|version| {
            let client_id = morecore_data::remap::item(version, item);
            !morecore_data::remap::item_substituted(version, item)
                && morecore_data::remap::item_from(version, i32::from(client_id)) == Some(item)
        }))
    .then_some(item)
}

const BORDER_WARNING_LIMITS: [(&str, i32); 2] = [("distance", 29_999_984), ("time", 86_400)];

/// Read the same fields as native login and dimension-change snapshots.
fn read_border_warning(g: &mut Game, src: Source, kind: Option<&str>) {
    let dimension = match src {
        Source::Console => console_origin_dimension(g),
        Source::Player(id) => g.dimension_of(id),
    };
    if g.worlds[dimension as usize].is_none() {
        error(g, src, Text::literal("World is unavailable."));
        return;
    }
    let border = g.border_for(dimension);
    let response = match kind {
        None => format!(
            "Border warnings: distance {} blocks, time {} seconds.",
            border.warning_blocks, border.warning_time
        ),
        Some("distance") => format!("Border warning distance: {} blocks.", border.warning_blocks),
        Some("time") => format!("Border warning time: {} seconds.", border.warning_time),
        _ => {
            error(g, src, Text::literal("Expected warning distance or time."));
            return;
        }
    };
    reply(g, src, Text::literal(response));
}

fn border_warning_command(g: &mut Game, src: Source, kind: &str, value: &str) {
    use morecore_protocol::packets::play::WorldBorderWarning;
    if g.config.persistent_world {
        error(
            g,
            src,
            Text::literal("Border warnings can be changed only in volatile worlds."),
        );
        return;
    }
    if g.worlds[Dimension::Overworld as usize].is_none()
        || matches!(src, Source::Player(id) if g.dimension_of(id) != Dimension::Overworld)
    {
        error(
            g,
            src,
            Text::literal("Border warnings can be changed only in the Overworld."),
        );
        return;
    }
    let parsed = BORDER_WARNING_LIMITS
        .into_iter()
        .find(|&(name, _)| name == kind)
        .and_then(|(_, max)| value.parse::<i32>().ok().filter(|v| (0..=max).contains(v)));
    let Some(value) = parsed else {
        error(
            g,
            src,
            Text::literal("Expected warning distance 0..29999984 or time 0..86400."),
        );
        return;
    };
    let packet = if kind == "distance" {
        WorldBorderWarning::Distance(value)
    } else {
        WorldBorderWarning::Time(value)
    };
    let changed = g.update_border_warning(packet);
    if kind == "distance" && matches!(src, Source::Player(_)) {
        let feedback = border_warning_distance_feedback(value, changed);
        if changed {
            reply(g, src, feedback);
        } else {
            error(g, src, feedback);
        }
    } else {
        reply(
            g,
            src,
            Text::literal(if changed {
                "Border warning updated."
            } else {
                "Border warning unchanged."
            }),
        );
    }
}

fn border_warning_distance_feedback(value: i32, changed: bool) -> Text {
    if changed {
        tr(
            "commands.worldborder.warning.distance.success",
            vec![Text::literal(value.to_string())],
        )
    } else {
        tr("commands.worldborder.warning.distance.failed", Vec::new())
    }
}

fn check_overworld_weather(g: &mut Game, src: Source) -> bool {
    if !g.config.experimental_weather {
        error(g, src, Text::literal("Experimental weather is disabled."));
        return false;
    }
    if g.worlds[Dimension::Overworld as usize].is_none()
        || matches!(src, Source::Player(id) if g.dimension_of(id) != Dimension::Overworld)
    {
        error(
            g,
            src,
            Text::literal("Weather is available only in the Overworld."),
        );
        return false;
    }
    true
}

fn weather_cycle_rule(g: &mut Game, src: Source, args: &[&str]) {
    if !check_overworld_weather(g, src) {
        return;
    }
    match args {
        [_] => {}
        [_, "true" | "false"] => g.weather.set_advancing(args[1] == "true", g.tick),
        _ => {
            error(g, src, Text::literal("Expected true or false."));
            return;
        }
    }
    reply(
        g,
        src,
        Text::literal(format!("Weather advancement: {}", g.weather.advancing())),
    );
}

fn weather_command(g: &mut Game, src: Source, args: &[&str]) {
    use super::weather::{DEFAULT_TICKS, Kind};
    if !check_overworld_weather(g, src) {
        return;
    }
    let parsed = match args {
        [kind] => Kind::parse(kind).map(|kind| (kind, DEFAULT_TICKS)),
        [kind, duration] => Kind::parse(kind).zip(weather_duration(duration)),
        _ => None,
    };
    let Some((kind, ticks)) = parsed else {
        error(
            g,
            src,
            Text::literal(
                "Expected clear, rain, or thunder and 1–3600 whole seconds or a t/s/d duration of 1–72000 ticks.",
            ),
        );
        return;
    };
    if g.weather.set(kind, g.tick, ticks) {
        g.send_overworld_weather();
    }
    reply(g, src, weather_success(kind, matches!(src, Source::Player(_))));
}

fn weather_success(kind: super::weather::Kind, player: bool) -> Text {
    use super::weather::Kind;
    if !player {
        return Text::literal("Weather updated.");
    }
    let key = match kind {
        Kind::Clear => "commands.weather.set.clear",
        Kind::Rain => "commands.weather.set.rain",
        Kind::Thunder => "commands.weather.set.thunder",
    };
    Text::translatable(key, Vec::new())
}

fn kill_command(g: &mut Game, src: Source, args: &[&str]) {
    if !g.config.experimental_death {
        error(
            g,
            src,
            Text::literal("Experimental death is disabled in this world."),
        );
        return;
    }
    let name = match args {
        [] => "@s",
        [name] => *name,
        _ => {
            error(g, src, Text::literal("Expected one exact online player or @s."));
            return;
        }
    };
    let Some(target) = exact_player_target(g, src, name) else {
        error(g, src, tr("argument.entity.notfound.player", Vec::new()));
        return;
    };
    let player = g.player_mut(target);
    if !inventory_command_available(player)
        || !matches!(player.game_mode, GameMode::Survival | GameMode::Adventure)
    {
        error(
            g,
            src,
            Text::literal("The target must be an active living Survival or Adventure player."),
        );
        return;
    }
    if !player.apply_hurt(20.0, true, "Killed by a server command.") {
        error(
            g,
            src,
            Text::literal("The target could not enter the death state."),
        );
        return;
    }
    let name = player.profile.name.clone();
    reply(
        g,
        src,
        tr("commands.kill.success.single", vec![Text::literal(name)]),
    );
}

fn inventory_command_available(player: &super::player::Player) -> bool {
    !player.removed
        && player.vitals.is_alive()
        && player.awaiting_teleport.is_none()
        && !player.dimension_switch_pending
        && player.open_chest.is_none()
        && player.inventory.cursor().is_none()
        && player.rejected_inventory_action.is_none()
}

fn game_mode_target_name<'a>(args: &[&'a str]) -> Option<&'a str> {
    match args {
        [_] => Some("@s"),
        [_, target] => Some(*target),
        _ => None,
    }
}

fn exact_player_target(g: &Game, src: Source, name: &str) -> Option<PlayerId> {
    match (name, src) {
        ("@s", Source::Player(id)) => Some(id),
        (name, _) if !name.starts_with('@') => g.find_player(name),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PlayerDataField {
    Position(Option<usize>),
    Rotation(Option<usize>),
    SelectedSlot,
    GameType,
    Health,
    Air,
    Food,
    Saturation,
    Exhaustion,
    ExperienceTotal,
    ExperienceProgress,
    ExperienceLevel,
}

impl PlayerDataField {
    fn parse(path: &str) -> Option<Self> {
        let (field, index) = match path.split_once('[') {
            Some((field, index)) => {
                let index = index.strip_suffix(']')?;
                if !index.bytes().all(|c| c.is_ascii_digit() || c == b'-') {
                    return None;
                }
                (field, Some(index.parse::<i8>().ok()?))
            }
            None => (path, None),
        };
        let within = |len: i8| match index {
            None => Some(None),
            Some(i) => {
                let i = if i < 0 { len + i } else { i };
                (0..len).contains(&i).then_some(Some(i as usize))
            }
        };
        match (field, index) {
            ("Pos", _) => Some(Self::Position(within(3)?)),
            ("Rotation", _) => Some(Self::Rotation(within(2)?)),
            ("SelectedItemSlot", None) => Some(Self::SelectedSlot),
            ("playerGameType", None) => Some(Self::GameType),
            ("Health", None) => Some(Self::Health),
            ("Air", None) => Some(Self::Air),
            ("foodLevel", None) => Some(Self::Food),
            ("foodSaturationLevel", None) => Some(Self::Saturation),
            ("foodExhaustionLevel", None) => Some(Self::Exhaustion),
            ("XpTotal", None) => Some(Self::ExperienceTotal),
            ("XpP", None) => Some(Self::ExperienceProgress),
            ("XpLevel", None) => Some(Self::ExperienceLevel),
            _ => None,
        }
    }

    fn scalar(self, player: &super::player::Player) -> Option<f64> {
        Some(match self {
            Self::Position(Some(i)) => player.pos[i],
            Self::Rotation(Some(i)) => f64::from([player.yaw, player.pitch][i]),
            Self::SelectedSlot => f64::from(player.inventory.selected()),
            Self::GameType => f64::from(player.game_mode.id()),
            Self::Health => f64::from(player.vitals.snapshot().health),
            Self::Air => f64::from(player.vitals.air_supply()),
            Self::Food => f64::from(player.vitals.snapshot().food),
            Self::Saturation => f64::from(player.vitals.snapshot().saturation),
            Self::Exhaustion => f64::from(player.vitals.saved_exhaustion()),
            Self::ExperienceTotal => f64::from(player.experience.packet().total),
            Self::ExperienceProgress => f64::from(player.experience.packet().progress),
            Self::ExperienceLevel => f64::from(player.experience.packet().level),
            Self::Position(None) | Self::Rotation(None) => return None,
        })
    }

    fn print(self, player: &super::player::Player) -> String {
        match self {
            Self::Position(index) => print_data_vector(player.pos, index, "d"),
            Self::Rotation(index) => print_data_vector([player.yaw, player.pitch], index, "f"),
            Self::SelectedSlot => player.inventory.selected().to_string(),
            Self::GameType => player.game_mode.id().to_string(),
            Self::Health => print_data_decimal(player.vitals.snapshot().health, "f"),
            Self::Air => format!("{}s", player.vitals.air_supply()),
            Self::Food => player.vitals.snapshot().food.to_string(),
            Self::Saturation => print_data_decimal(player.vitals.snapshot().saturation, "f"),
            Self::Exhaustion => print_data_decimal(player.vitals.saved_exhaustion(), "f"),
            Self::ExperienceTotal => player.experience.packet().total.to_string(),
            Self::ExperienceProgress => print_data_decimal(player.experience.packet().progress, "f"),
            Self::ExperienceLevel => player.experience.packet().level.to_string(),
        }
    }
}

fn print_data_decimal(value: impl std::fmt::Display, suffix: &str) -> String {
    let mut value = value.to_string();
    if !value.contains('.') {
        value.push_str(".0");
    }
    value.push_str(suffix);
    value
}

fn print_data_vector<T: std::fmt::Display, const N: usize>(
    values: [T; N],
    index: Option<usize>,
    suffix: &str,
) -> String {
    if let Some(index) = index {
        return print_data_decimal(&values[index], suffix);
    }
    let parts: Vec<_> = values
        .into_iter()
        .map(|value| print_data_decimal(value, suffix))
        .collect();
    format!("[{}]", parts.join(", "))
}

fn data_scale(value: f64, scale: &str) -> Option<(f64, i32)> {
    // Match Brigadier's decimal token alphabet. Bound the resulting integer
    // rather than inheriting Java's surprising saturation/wrap on overflow.
    if !scale
        .bytes()
        .all(|c| c.is_ascii_digit() || c == b'.' || c == b'-')
    {
        return None;
    }
    let scale = scale.parse::<f64>().ok()?;
    if !scale.is_finite() {
        return None;
    }
    let result = (value * scale).floor();
    (f64::from(i32::MIN)..=f64::from(i32::MAX))
        .contains(&result)
        .then_some((scale, result as i32))
}

fn block_data_axis(path: &str) -> Option<usize> {
    BLOCK_DATA_GET_FIELDS.iter().position(|&axis| axis == path)
}

fn loaded_single_chest(g: &Game, dimension: Dimension, pos: BlockPos) -> Option<&super::region::Region> {
    use super::regions::SectionPos;
    let world = g.worlds[dimension as usize].as_ref()?;
    let owner = world.regions.owner_of(SectionPos::of(pos.chunk()))?;
    let region = world.regions.get(owner)?;
    let state = region.chunks.loaded_terrain_block(pos)?;
    (state.block().name == "chest" && state.get("type") == Some("single")).then_some(region)
}

fn data_block_query(g: &mut Game, src: Source, args: &[&str]) {
    let [x, y, z, path, tail @ ..] = args else {
        error(
            g,
            src,
            Text::literal("Expected /data get block <x y z> <x|y|z> [scale]."),
        );
        return;
    };
    let Some(axis) = block_data_axis(path) else {
        error(
            g,
            src,
            Text::literal("Unsupported block data path; choose x, y, or z."),
        );
        return;
    };
    let (dimension, origin) = command_source_position(g, src);
    let Some(pos) = command_block_position([x, y, z], origin).filter(|&p| command_block_in_border(p)) else {
        error(g, src, Text::literal("Invalid block data coordinates."));
        return;
    };
    if loaded_single_chest(g, dimension, pos).is_none() {
        error(
            g,
            src,
            Text::literal("Block data query requires a loaded ordinary single chest."),
        );
        return;
    }
    // These are the authoritative location fields, never NBT or container storage.
    let coords = [pos.x, pos.y, pos.z];
    let coordinate_text = coords.map(|value| Text::literal(value.to_string()));
    match tail {
        [] => {
            let mut parts = coordinate_text.to_vec();
            parts.push(Text::literal(coords[axis].to_string()));
            reply(g, src, tr("commands.data.block.query", parts));
        }
        [scale] => {
            let Some((scale, result)) = data_scale(f64::from(coords[axis]), scale) else {
                error(
                    g,
                    src,
                    Text::literal("Expected finite decimal scale with a signed 32-bit result."),
                );
                return;
            };
            let mut parts = vec![Text::literal((*path).to_owned())];
            parts.extend(coordinate_text);
            parts.push(Text::literal(format!("{scale:.2}")));
            parts.push(Text::literal(result.to_string()));
            reply(g, src, tr("commands.data.block.get", parts));
        }
        _ => error(g, src, Text::literal("Expected at most one scale.")),
    }
}

fn data_command(g: &mut Game, src: Source, args: &[&str]) {
    if let ["get", "block", rest @ ..] = args {
        data_block_query(g, src, rest);
        return;
    }
    let ["get", "entity", target, path, tail @ ..] = args else {
        error(
            g,
            src,
            Text::literal("Only /data get entity and /data get block queries are available."),
        );
        return;
    };
    let Some(field) = PlayerDataField::parse(path) else {
        error(
            g,
            src,
            Text::literal(
                "Unsupported player data path; choose Pos, Rotation, SelectedItemSlot, playerGameType, Health, Air, foodLevel, foodSaturationLevel, foodExhaustionLevel, XpLevel, XpP, or XpTotal.",
            ),
        );
        return;
    };
    let Some(id) = exact_player_target(g, src, target).filter(|&id| !g.player(id).removed) else {
        error(g, src, Text::literal("Expected one online player or @s."));
        return;
    };
    // Read the authoritative session values, never disk NBT, private tags, or full inventory.
    let player = g.player(id);
    let name = Text::literal(player.name().to_owned());
    match tail {
        [] => {
            let value = Text::literal(field.print(player));
            reply(g, src, tr("commands.data.entity.query", vec![name, value]));
        }
        [scale] => {
            let Some(value) = field.scalar(player) else {
                error(
                    g,
                    src,
                    Text::literal("A scale requires a numeric player data path."),
                );
                return;
            };
            let Some((scale, result)) = data_scale(value, scale) else {
                error(
                    g,
                    src,
                    Text::literal("Expected finite decimal scale with a signed 32-bit result."),
                );
                return;
            };
            reply(
                g,
                src,
                tr(
                    "commands.data.entity.get",
                    vec![
                        Text::literal((*path).to_owned()),
                        name,
                        Text::literal(format!("{scale:.2}")),
                        Text::literal(result.to_string()),
                    ],
                ),
            );
        }
        _ => error(g, src, Text::literal("Expected at most one scale.")),
    }
}

fn tag_command(g: &mut Game, src: Source, args: &[&str]) {
    let Some(target) = args.first().and_then(|name| exact_player_target(g, src, name)) else {
        error(g, src, Text::literal("Expected one online player or @s."));
        return;
    };
    let tags = &mut g.player_mut(target).tags;
    let edit = match args {
        [_, "list"] => {
            let result = if tags.values().is_empty() {
                "No tags.".to_owned()
            } else {
                format!("Tags: {}", tags.values().join(", "))
            };
            reply(g, src, Text::literal(result));
            return;
        }
        [_, "add", name] => tags.add(name).map(|()| format!("Tag added: {name}")),
        [_, "remove", name] => tags.remove(name).map(|()| format!("Tag removed: {name}")),
        _ => {
            error(g, src, Text::literal("Expected tag add, remove, or list."));
            return;
        }
    };
    use super::player_tags::Error;
    match edit {
        Ok(result) => reply(g, src, Text::literal(result)),
        Err(cause) => error(
            g,
            src,
            Text::literal(match cause {
                Error::Invalid => "Invalid tag. Use 1–32 ASCII letters, digits, or _ . + -.",
                Error::Existing => "Tag already present.",
                Error::Missing => "Tag not present.",
                Error::Full => "Tag limit reached (32).",
            }),
        ),
    }
}

fn clear_command(g: &mut Game, src: Source, args: &[&str]) {
    let (target, item, count) = match args {
        [target, item] => (*target, *item, None),
        [target, item, count] => {
            let Some(count) = count
                .bytes()
                .all(|c| c.is_ascii_digit())
                .then(|| count.parse::<i32>().ok())
                .flatten()
                .filter(|n| (0..=64).contains(n))
            else {
                error(g, src, Text::literal("Expected an item count from 0 to 64."));
                return;
            };
            (*target, *item, Some(count))
        }
        _ => {
            error(
                g,
                src,
                Text::literal("Expected an online player, a plain item and optional exact count 0..64."),
            );
            return;
        }
    };
    let Some(item) = plain_command_item(item) else {
        error(g, src, Text::literal("Expected a supported plain item."));
        return;
    };
    let Some(target) = exact_player_target(g, src, target) else {
        error(g, src, tr("argument.entity.notfound.player", Vec::new()));
        return;
    };
    let player = g.player_mut(target);
    let result = if inventory_command_available(player) {
        player.inventory.clear_plain(item, count)
    } else {
        Err("The player inventory is temporarily unavailable.")
    };
    match result {
        Ok(actual) => {
            if count != Some(0) {
                player.cancel_mining();
                player.cancel_eating();
            }
            let name = player.profile.name.clone();
            let key = if count == Some(0) {
                "commands.clear.test.single"
            } else {
                "commands.clear.success.single"
            };
            reply(
                g,
                src,
                tr(key, vec![Text::literal(actual.to_string()), Text::literal(name)]),
            );
        }
        Err(message) => error(g, src, Text::literal(message)),
    }
}

fn give_plain_command_item(
    g: &mut Game,
    target: PlayerId,
    item: u16,
    count: i32,
) -> Result<(), &'static str> {
    let player = g.player_mut(target);
    if !inventory_command_available(player) {
        return Err("The player inventory is temporarily unavailable.");
    }
    if !player
        .inventory
        .insert_plain_exact(morecore_protocol::packets::play::ItemStack::new(item, count))
    {
        return Err("Not enough inventory space; nothing was given.");
    }
    player.cancel_mining();
    player.cancel_eating();
    Ok(())
}

fn give_command(g: &mut Game, src: Source, args: &[&str]) {
    let (target, item_name, count) = match args {
        [target, item] => (*target, *item, Some(1)),
        [target, item, count] => (
            *target,
            *item,
            count
                .bytes()
                .all(|c| c.is_ascii_digit())
                .then(|| count.parse::<i32>().ok())
                .flatten()
                .filter(|n| (1..=64).contains(n)),
        ),
        _ => {
            error(
                g,
                src,
                Text::literal("Expected an online player, a plain item and optional count 1..64."),
            );
            return;
        }
    };
    let Some(count) = count else {
        error(g, src, Text::literal("Expected an item count from 1 to 64."));
        return;
    };
    let Some(item) = plain_command_item(item_name) else {
        error(g, src, Text::literal("Expected a supported plain item."));
        return;
    };
    let Some(target) = exact_player_target(g, src, target) else {
        error(g, src, tr("argument.entity.notfound.player", Vec::new()));
        return;
    };
    match give_plain_command_item(g, target, item, count) {
        Ok(()) => {
            let name = g.player(target).profile.name.clone();
            let item = format!("minecraft:{}", morecore_data::ITEMS[usize::from(item)].name);
            reply(
                g,
                src,
                tr(
                    "commands.give.success.single",
                    vec![
                        Text::literal(count.to_string()),
                        Text::literal(item),
                        Text::literal(name),
                    ],
                ),
            );
        }
        Err(message) => error(g, src, Text::literal(message)),
    }
}

const FILL_LIMIT: i64 = 64;

fn command_block_position(raw: [&str; 3], origin: [f64; 3]) -> Option<morecore_types::BlockPos> {
    let [x, y, z] = std::array::from_fn(|axis| parse_block_coordinate(raw[axis], origin[axis]));
    Some(morecore_types::BlockPos::new(x?, y?, z?))
}

fn command_block_in_border(pos: morecore_types::BlockPos) -> bool {
    pos.x.unsigned_abs() < 30_000_000 && pos.z.unsigned_abs() < 30_000_000
}

fn fill_positions(
    a: morecore_types::BlockPos,
    b: morecore_types::BlockPos,
) -> Option<Vec<morecore_types::BlockPos>> {
    let (a, b) = ([a.x, a.y, a.z], [b.x, b.y, b.z]);
    let min: [i32; 3] = std::array::from_fn(|i| a[i].min(b[i]));
    let max: [i32; 3] = std::array::from_fn(|i| a[i].max(b[i]));
    let cells = (0..3).try_fold(1i64, |cells, i| {
        let span = i64::from(max[i]) - i64::from(min[i]) + 1;
        let cells = cells.checked_mul(span)?;
        (cells <= FILL_LIMIT).then_some(cells)
    })?;
    let mut positions = Vec::with_capacity(cells as usize);
    for x in min[0]..=max[0] {
        for y in min[1]..=max[1] {
            for z in min[2]..=max[2] {
                positions.push(morecore_types::BlockPos::new(x, y, z));
            }
        }
    }
    Some(positions)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FillMode {
    Replace,
    Filtered(morecore_data::BlockState),
    Keep,
    Outline,
    Hollow,
}

fn fill_boundary(
    pos: morecore_types::BlockPos,
    min: morecore_types::BlockPos,
    max: morecore_types::BlockPos,
) -> bool {
    pos.x == min.x || pos.x == max.x || pos.y == min.y || pos.y == max.y || pos.z == min.z || pos.z == max.z
}

fn change_plain_command_volume(
    g: &mut Game,
    dimension: Dimension,
    positions: &[morecore_types::BlockPos],
    new: morecore_data::BlockState,
    mode: FillMode,
) -> Result<usize, &'static str> {
    let world = g.worlds[dimension as usize]
        .as_mut()
        .ok_or("World is unavailable.")?;
    let (min_y, max_y) = (world.info.min_y(), world.info.max_y());
    let owner = positions
        .first()
        .and_then(|pos| {
            world
                .regions
                .owner_of(super::regions::SectionPos::of(pos.chunk()))
        })
        .ok_or("Fill requires loaded chunks within one writable region.")?;
    if positions.iter().any(|pos| {
        world
            .regions
            .owner_of(super::regions::SectionPos::of(pos.chunk()))
            != Some(owner)
    }) {
        return Err("Fill requires loaded chunks within one writable region.");
    }
    let region = world
        .regions
        .get_mut(owner)
        .ok_or("Fill region is unavailable.")?;
    let ctx = super::Shared {
        config: &g.config,
        world: &world.info,
        tick: g.tick,
        encoder: g.encoder,
        has_ops: g.net.access.has_operators(),
        ground_drop_id: None,
    };
    let mut changes = Vec::with_capacity(positions.len());
    // The ordered inclusive cuboid always starts and ends at opposite corners.
    let low = positions[0];
    let high = *positions.last().expect("fill volume is nonempty");
    // Fully validate every location before the first write. The global phase owns the region
    // throughout, and the raw edit routine independently preflights the entire changeset.
    for &pos in positions {
        if !(min_y..=max_y).contains(&pos.y) {
            return Err("Fill position is outside this world's build height.");
        }
        let old = region
            .chunks
            .block(pos)
            .ok_or("Fill requires loaded chunks within one writable region.")?;
        let boundary = fill_boundary(pos, low, high);
        let new = match mode {
            FillMode::Keep if !old.is_air() => continue,
            FillMode::Filtered(filter) if old != filter => continue,
            FillMode::Outline if !boundary => continue,
            FillMode::Hollow if !boundary => morecore_data::BlockState::AIR,
            _ => new,
        };
        if plain_command_block(old.block().name) != Some(old) {
            return Err("Fill encountered a non-plain existing block; nothing changed.");
        }
        if !region.chunks.can_edit_block(pos, g.config.pregen_only) || !region.can_change_block(pos, &ctx) {
            return Err("Fill requires loaded chunks within one writable region.");
        }
        if old != new {
            changes.push((pos, new));
        }
    }
    if changes.is_empty() {
        return Err("No block was changed.");
    }
    if !region.change_blocks(&ctx, &changes, None) {
        return Err("Fill requires loaded chunks within one writable region.");
    }
    debug_assert!(
        changes
            .iter()
            .all(|(pos, state)| region.chunks.block(*pos) == Some(*state))
    );
    Ok(changes.len())
}

fn fill_command(g: &mut Game, src: Source, args: &[&str]) {
    let (from, to, block, mode) = match args {
        [a, b, c, x, y, z, block, "replace", filter] => {
            let Some(filter) = plain_command_block(filter) else {
                error(
                    g,
                    src,
                    Text::literal(
                        "Expected an exact plain replacement filter; no block tags, properties, or NBT.",
                    ),
                );
                return;
            };
            ([*a, *b, *c], [*x, *y, *z], block, FillMode::Filtered(filter))
        }
        [
            a,
            b,
            c,
            x,
            y,
            z,
            block,
            mode @ ("replace" | "keep" | "outline" | "hollow"),
        ] => {
            let mode = match *mode {
                "keep" => FillMode::Keep,
                "outline" => FillMode::Outline,
                "hollow" => FillMode::Hollow,
                _ => FillMode::Replace,
            };
            ([*a, *b, *c], [*x, *y, *z], block, mode)
        }
        [a, b, c, x, y, z, block] => ([*a, *b, *c], [*x, *y, *z], block, FillMode::Replace),
        _ => {
            error(
                g,
                src,
                Text::literal(
                    "Expected two positions, a plain block and optional replace, keep, outline, or hollow.",
                ),
            );
            return;
        }
    };
    let (dimension, origin) = command_source_position(g, src);
    let (Some(a), Some(b)) = (
        command_block_position(from, origin),
        command_block_position(to, origin),
    ) else {
        error(
            g,
            src,
            Text::literal("Expected two integer or ~ block coordinates."),
        );
        return;
    };
    if !command_block_in_border(a) || !command_block_in_border(b) {
        error(g, src, Text::literal("Fill position is outside the world."));
        return;
    }
    let Some(positions) = fill_positions(a, b) else {
        error(g, src, Text::literal("Fill is limited to 64 cells."));
        return;
    };
    let Some(state) = plain_command_block(block) else {
        error(g, src, Text::literal("Expected a supported plain block."));
        return;
    };
    match change_plain_command_volume(g, dimension, &positions, state, mode) {
        Ok(count) => reply(
            g,
            src,
            tr("commands.fill.success", vec![Text::literal(count.to_string())]),
        ),
        Err(message) => error(g, src, Text::literal(message)),
    }
}

fn score_range(raw: &str) -> Option<std::ops::RangeInclusive<i32>> {
    let parse = |value: &str| {
        let digits = value.strip_prefix('-').unwrap_or(value);
        (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| value.parse::<i32>().ok())
            .flatten()
    };
    let (low, high) = if let Some((low, high)) = raw.split_once("..") {
        match (low, high) {
            ("", "") => return None,
            ("", high) => (i32::MIN, parse(high)?),
            (low, "") => (parse(low)?, i32::MAX),
            (low, high) => (parse(low)?, parse(high)?),
        }
    } else {
        let exact = parse(raw)?;
        (exact, exact)
    };
    (low <= high).then_some(low..=high)
}

const SCORE_COMPARISONS: [&str; 5] = ["<", "<=", "=", ">", ">="];

fn score_comparison(op: &str, lhs: i32, rhs: i32) -> Option<bool> {
    Some(match op {
        "<" => lhs < rhs,
        "<=" => lhs <= rhs,
        "=" => lhs == rhs,
        ">" => lhs > rhs,
        ">=" => lhs >= rhs,
        _ => return None,
    })
}

fn execute_score(g: &mut Game, src: Source, args: &[&str]) {
    use super::scoreboard::Error;
    let read = |holder: &str, objective: &str| {
        let holder = if holder == "@s" {
            let id = exact_player_target(g, src, holder)
                .filter(|&id| !g.player(id).removed)
                .ok_or("Expected a live player for @s.")?;
            g.player(id).name()
        } else {
            holder
        };
        match g.scoreboard.get_score(objective, holder) {
            Ok(value) => Ok(Some(value)),
            Err(Error::MissingScore) => Ok(None),
            Err(Error::NotFound) => Err("No such scoreboard objective."),
            Err(_) => Err("Expected one literal scoreboard holder, not a selector."),
        }
    };
    let run = || -> Result<(bool, bool), &'static str> {
        let [
            condition @ ("if" | "unless"),
            "score",
            holder,
            objective,
            tail @ ..,
        ] = args
        else {
            return Err(
                "Expected if/unless score <holder> <objective> matches <range> or <operator> <holder> <objective>.",
            );
        };
        let matched = match tail {
            ["matches", raw] => {
                let range = score_range(raw).ok_or("Expected an ordered signed 32-bit score or range.")?;
                read(holder, objective)?.is_some_and(|value| range.contains(&value))
            }
            [op, compare_holder, compare_objective] if SCORE_COMPARISONS.contains(op) => {
                // Both operands must be valid even when one has no score.
                let lhs = read(holder, objective)?;
                let rhs = read(compare_holder, compare_objective)?;
                lhs.zip(rhs)
                    .and_then(|(lhs, rhs)| score_comparison(op, lhs, rhs))
                    .unwrap_or(false)
            }
            _ => return Err("Expected matches <range> or <operator> <holder> <objective>."),
        };
        Ok((matched, *condition == "if"))
    };
    match run() {
        Ok((matched, expected)) if matched == expected => {
            reply(g, src, tr("commands.execute.conditional.pass", Vec::new()));
        }
        Ok(_) => error(g, src, tr("commands.execute.conditional.fail", Vec::new())),
        Err(message) => error(g, src, Text::literal(message)),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum EntityProbe<'a> {
    Exact(&'a str),
    Selector { all: bool, tag: Option<(&'a str, bool)> },
}

fn parse_entity_probe(raw: &str) -> Option<EntityProbe<'_>> {
    if !raw.starts_with('@') && !raw.contains(['[', ']']) && is_valid_name(raw) {
        return Some(EntityProbe::Exact(raw));
    }
    let (selector, tag) = if let Some((selector, options)) = raw.split_once('[') {
        let condition = options.strip_suffix(']')?.strip_prefix("tag=")?;
        let (tag, present) = condition
            .strip_prefix('!')
            .map_or((condition, true), |tag| (tag, false));
        if !super::player_tags::valid_tag_name(tag) {
            return None;
        }
        (selector, Some((tag, present)))
    } else {
        (raw, None)
    };
    let all = match selector {
        "@a" => true,
        "@s" => false,
        _ => return None,
    };
    Some(EntityProbe::Selector { all, tag })
}

fn session_tag_matches(tags: &[String], tag: Option<(&str, bool)>) -> bool {
    tag.is_none_or(|(name, present)| tags.binary_search_by(|tag| tag.as_str().cmp(name)).is_ok() == present)
}

/// Probe exact names, @s or @a and their optional single session tag. Unsupported selectors are
/// errors, not an empty match, so malformed expressions cannot satisfy `unless`.
fn execute_online_player(g: &mut Game, src: Source, args: &[&str]) {
    let [condition @ ("if" | "unless"), "entity", target] = *args else {
        error(
            g,
            src,
            Text::literal("Expected if/unless entity <online player|@s|@a> with optional selector tag."),
        );
        return;
    };
    let Some(probe) = parse_entity_probe(target) else {
        error(
            g,
            src,
            Text::literal("Expected an exact player name, @s or @a with optional [tag=name]."),
        );
        return;
    };
    let test = |p: &super::player::Player, tag: Option<(&str, bool)>| {
        !p.removed && session_tag_matches(p.tags.values(), tag)
    };
    let count = match probe {
        EntityProbe::Exact(name) => {
            usize::from(g.find_player(name).is_some_and(|id| test(g.player(id), None)))
        }
        EntityProbe::Selector { all: true, tag } => g.players().filter(|p| test(p, tag)).count(),
        EntityProbe::Selector { all: false, tag } => {
            usize::from(matches!(src, Source::Player(id) if test(g.player(id), tag)))
        }
    };
    match (condition, count) {
        ("if", 0) => error(g, src, tr("commands.execute.conditional.fail", Vec::new())),
        ("unless", 0) => reply(g, src, tr("commands.execute.conditional.pass", Vec::new())),
        ("if", n) => reply(
            g,
            src,
            tr(
                "commands.execute.conditional.pass_count",
                vec![Text::literal(n.to_string())],
            ),
        ),
        (_, n) => error(
            g,
            src,
            tr(
                "commands.execute.conditional.fail_count",
                vec![Text::literal(n.to_string())],
            ),
        ),
    }
}

fn loaded_condition_position(args: &[&str], origin: [f64; 3]) -> Option<(bool, morecore_types::BlockPos)> {
    let [condition @ ("if" | "unless"), "loaded", x, y, z] = *args else {
        return None;
    };
    let pos = command_block_position([x, y, z], origin).filter(|&p| command_block_in_border(p))?;
    Some((condition == "if", pos))
}

/// Probe the source dimension's existing terrain ownership. Do not generate or open a chunk.
/// MoreCore has no vanilla entity-ticking ticket levels, so readable terrain is the criterion.
fn execute_loaded(g: &mut Game, src: Source, args: &[&str]) {
    use super::regions::SectionPos;
    let (dimension, origin) = command_source_position(g, src);
    let Some((expected, pos)) = loaded_condition_position(args, origin) else {
        error(
            g,
            src,
            Text::literal("Expected if/unless loaded <x y z> within the world border."),
        );
        return;
    };
    let loaded = g.worlds[dimension as usize]
        .as_ref()
        .and_then(|world| {
            let owner = world.regions.owner_of(SectionPos::of(pos.chunk()))?;
            // This is a column query: Y is not used, and a placeholder is not loaded terrain.
            let probe = morecore_types::BlockPos::new(pos.x, world.info.min_y(), pos.z);
            world.regions.get(owner)?.chunks.loaded_terrain_block(probe)
        })
        .is_some();
    if loaded == expected {
        reply(g, src, tr("commands.execute.conditional.pass", Vec::new()));
    } else {
        error(g, src, tr("commands.execute.conditional.fail", Vec::new()));
    }
}

use morecore_protocol::packets::play::EquipmentSlot;

const ITEM_CONDITION_SLOTS: [(&str, EquipmentSlot); 6] = [
    ("weapon.mainhand", EquipmentSlot::MainHand),
    ("weapon.offhand", EquipmentSlot::OffHand),
    ("armor.feet", EquipmentSlot::Feet),
    ("armor.legs", EquipmentSlot::Legs),
    ("armor.chest", EquipmentSlot::Chest),
    ("armor.head", EquipmentSlot::Head),
];

fn item_condition_slot(name: &str) -> Option<EquipmentSlot> {
    ITEM_CONDITION_SLOTS
        .iter()
        .find(|&(key, _)| *key == name)
        .map(|&(_, slot)| slot)
}

fn item_condition_slot_names() -> impl Iterator<Item = String> {
    ITEM_CONDITION_SLOTS
        .into_iter()
        .map(|(name, _)| name.to_owned())
        .chain((0..9).map(|slot| format!("hotbar.{slot}")))
        .chain((0..27).map(|slot| format!("inventory.{slot}")))
}

fn item_condition_indexed_slot(name: &str) -> Option<usize> {
    let (band, digits) = name.split_once('.')?;
    let (offset, limit) = match band {
        "hotbar" => (0, 9),
        "inventory" => (9, 27),
        _ => return None,
    };
    if digits.is_empty()
        || (digits.len() > 1 && digits.starts_with('0'))
        || !digits.bytes().all(|v| v.is_ascii_digit())
    {
        return None;
    }
    let index = digits.parse::<usize>().ok().filter(|&v| v < limit)?;
    super::inventory::window_slot(index + offset)
}

fn item_condition_count(stack: Option<morecore_protocol::packets::play::ItemStack>, id: u16) -> i32 {
    stack
        .filter(|s| s.item == id && s.count > 0)
        .map_or(0, |s| s.count)
}

fn item_condition_container_slot(name: &str) -> Option<usize> {
    let digits = name.strip_prefix("container.")?;
    if digits.is_empty()
        || (digits.len() > 1 && digits.starts_with('0'))
        || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let slot = digits.parse::<usize>().ok()?;
    (slot < super::chest_storage::CHEST_SLOTS).then_some(slot)
}

/// Count matches in known in-memory scalar/list fields only. An out-of-range list
/// index is a valid probe with zero matches, unlike arbitrary unsupported paths.
fn player_data_path_matches(path: &str, tag_count: usize) -> Option<i32> {
    let list_len = |name| match name {
        "Pos" => Some(3),
        "Rotation" => Some(2),
        "Tags" => i32::try_from(tag_count).ok(),
        _ => None,
    };
    if let Some((name, suffix)) = path.split_once('[') {
        let len = list_len(name)?;
        let index = suffix.strip_suffix(']')?;
        if index.is_empty() {
            return Some(len);
        }
        let digits = index.strip_prefix('-').unwrap_or(index);
        if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let index = index.parse::<i32>().ok()?;
        return Some(i32::from((-len..len).contains(&index)));
    }
    if path == "Tags" {
        return Some(i32::from(tag_count != 0));
    }
    PlayerDataField::parse(path).map(|_| 1)
}

fn execute_data(g: &mut Game, src: Source, args: &[&str]) {
    let (condition, count) = match *args {
        [condition @ ("if" | "unless"), "data", "entity", target, path] => {
            let Some(id) = exact_player_target(g, src, target).filter(|&id| !g.player(id).removed) else {
                error(g, src, Text::literal("Expected one online player or @s."));
                return;
            };
            let Some(count) = player_data_path_matches(path, g.player(id).tags.values().len()) else {
                error(g, src, Text::literal("Unsupported player data condition path."));
                return;
            };
            (condition, count)
        }
        [condition @ ("if" | "unless"), "data", "block", x, y, z, path] => {
            if block_data_axis(path).is_none() {
                error(
                    g,
                    src,
                    Text::literal("Unsupported block data condition path; choose x, y, or z."),
                );
                return;
            }
            let (dimension, origin) = command_source_position(g, src);
            let Some(pos) = command_block_position([x, y, z], origin).filter(|&p| command_block_in_border(p))
            else {
                error(g, src, Text::literal("Invalid block data coordinates."));
                return;
            };
            if loaded_single_chest(g, dimension, pos).is_none() {
                error(
                    g,
                    src,
                    Text::literal("Block data condition requires a loaded ordinary single chest."),
                );
                return;
            }
            (condition, 1)
        }
        _ => {
            error(
                g,
                src,
                Text::literal("Expected if/unless data <entity <player|@s> <path>|block x y z <x|y|z>>."),
            );
            return;
        }
    };
    reply_counted_condition(g, src, condition, count);
}

fn execute_items_block(g: &mut Game, src: Source, args: &[&str]) {
    let [
        condition @ ("if" | "unless"),
        "items",
        "block",
        x,
        y,
        z,
        slot,
        item,
    ] = *args
    else {
        error(
            g,
            src,
            Text::literal("Expected if/unless items block <x y z> <container slot> <item id>."),
        );
        return;
    };
    let Some(slot) = item_condition_container_slot(slot) else {
        error(
            g,
            src,
            Text::literal("Expected one exact chest slot from container.0 to container.26."),
        );
        return;
    };
    let Some(item) = morecore_data::item_by_name(item).filter(|&id| id != morecore_data::AIR_ITEM) else {
        error(
            g,
            src,
            Text::literal("Expected a known item id without a tag or components."),
        );
        return;
    };
    if !g.config.experimental_chests
        || !g.config.experimental_chest_transfer
        || g.config.persistent_world
        || g.config.pregen_only
    {
        error(
            g,
            src,
            Text::literal("Block item test requires experimental chest transfer in a volatile world."),
        );
        return;
    }
    let (dimension, origin) = command_source_position(g, src);
    let Some(pos) = command_block_position([x, y, z], origin).filter(|&pos| command_block_in_border(pos))
    else {
        error(g, src, Text::literal("Invalid block item test coordinates."));
        return;
    };
    let Some(region) = loaded_single_chest(g, dimension, pos) else {
        error(
            g,
            src,
            Text::literal("Block item test requires a loaded ordinary single chest."),
        );
        return;
    };
    // An empty experimental chest deliberately has no entry in the storage map.
    let count = item_condition_count(region.chests.get(&pos).and_then(|chest| chest.get(slot)), item);
    reply_counted_condition(g, src, condition, count);
}

fn execute_items(g: &mut Game, src: Source, args: &[&str]) {
    if args.get(2) == Some(&"block") {
        execute_items_block(g, src, args);
        return;
    }
    let [condition @ ("if" | "unless"), "items", "entity", name, slot, item] = *args else {
        error(
            g,
            src,
            Text::literal(
                "Expected if/unless items entity <player> <equipment|hotbar.N|inventory.N slot> <item id>, or items block <x y z> <container slot> <item id>.",
            ),
        );
        return;
    };
    if name != "@s" && (name.starts_with('@') || !is_valid_name(name)) {
        error(g, src, Text::literal("Expected an exact player name or @s."));
        return;
    }
    let equipment = item_condition_slot(slot);
    let indexed = item_condition_indexed_slot(slot);
    if equipment.is_none() && indexed.is_none() {
        error(
            g,
            src,
            Text::literal("Expected one exact equipment, hotbar, or main inventory slot."),
        );
        return;
    }
    let Some(item) = morecore_data::item_by_name(item).filter(|&id| id != morecore_data::AIR_ITEM) else {
        error(
            g,
            src,
            Text::literal("Expected a known item id without a tag or components."),
        );
        return;
    };
    let Some(target) = exact_player_target(g, src, name).filter(|&id| !g.player(id).removed) else {
        error(g, src, tr("argument.entity.notfound.player", Vec::new()));
        return;
    };
    let inventory = &g.player(target).inventory;
    let stack = if let Some(slot) = equipment {
        inventory.equipment(slot)
    } else {
        indexed.and_then(|slot| inventory.get(slot))
    };
    let count = item_condition_count(stack, item);
    reply_counted_condition(g, src, condition, count);
}

fn reply_counted_condition(g: &mut Game, src: Source, condition: &str, count: i32) {
    match (condition, count) {
        ("if", 0) => error(g, src, tr("commands.execute.conditional.fail", Vec::new())),
        ("unless", 0) => reply(g, src, tr("commands.execute.conditional.pass", Vec::new())),
        ("if", n) => reply(
            g,
            src,
            tr(
                "commands.execute.conditional.pass_count",
                vec![Text::literal(n.to_string())],
            ),
        ),
        (_, n) => error(
            g,
            src,
            tr(
                "commands.execute.conditional.fail_count",
                vec![Text::literal(n.to_string())],
            ),
        ),
    }
}

fn dimension_condition_id(args: &[&str]) -> Option<(bool, Dimension)> {
    let [condition @ ("if" | "unless"), "dimension", name] = *args else {
        return None;
    };
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    let dimension = match name {
        "overworld" => Dimension::Overworld,
        "the_nether" => Dimension::Nether,
        "the_end" => Dimension::End,
        _ => return None,
    };
    Some((condition == "if", dimension))
}

fn execute_dimension(g: &mut Game, src: Source, args: &[&str]) {
    let Some((expected, want)) = dimension_condition_id(args) else {
        error(
            g,
            src,
            Text::literal("Expected if/unless dimension <built-in dimension id>."),
        );
        return;
    };
    let actual = match src {
        Source::Player(id) => g.dimension_of(id),
        Source::Console => console_origin_dimension(g),
    };
    if (actual == want) == expected {
        reply(g, src, tr("commands.execute.conditional.pass", Vec::new()));
    } else {
        error(g, src, tr("commands.execute.conditional.fail", Vec::new()));
    }
}

/// Compare the stored biome cell; never generate terrain or treat unavailable terrain as a mismatch.
fn execute_biome(g: &mut Game, src: Source, args: &[&str]) {
    use super::regions::SectionPos;
    let [condition @ ("if" | "unless"), "biome", x, y, z, name] = *args else {
        error(
            g,
            src,
            Text::literal("Expected if/unless biome <x y z> <biome id>."),
        );
        return;
    };
    let (dimension, origin) = command_source_position(g, src);
    let Some(pos) = command_block_position([x, y, z], origin).filter(|&p| command_block_in_border(p)) else {
        error(
            g,
            src,
            Text::literal("Biome test position is outside the world or invalid."),
        );
        return;
    };
    let Some(want) = morecore_data::biome_by_name(name) else {
        error(g, src, Text::literal("Expected a known biome id without a tag."));
        return;
    };
    let Some(actual) = g.worlds[dimension as usize].as_ref().and_then(|world| {
        let owner = world.regions.owner_of(SectionPos::of(pos.chunk()))?;
        world.regions.get(owner)?.chunks.loaded_terrain_biome(pos)
    }) else {
        error(
            g,
            src,
            Text::literal("Biome test requires loaded terrain within the build height."),
        );
        return;
    };
    if (actual == want) == (condition == "if") {
        reply(g, src, tr("commands.execute.conditional.pass", Vec::new()));
    } else {
        error(g, src, tr("commands.execute.conditional.fail", Vec::new()));
    }
}

const MAX_BLOCK_TEST_PROPERTIES: usize = 8;

enum BlockTestKind {
    State(morecore_data::BlockState),
    Tag(&'static [u16]),
}

struct BlockTest<'a> {
    kind: BlockTestKind,
    properties: [Option<(&'a str, &'a str)>; MAX_BLOCK_TEST_PROPERTIES],
}

fn parse_block_test(input: &str) -> Option<BlockTest<'_>> {
    let (name, props) = if let Some((name, tail)) = input.split_once('[') {
        (name, Some(tail.strip_suffix(']')?))
    } else {
        (input, None)
    };
    let kind = if let Some(tag) = name.strip_prefix('#') {
        BlockTestKind::Tag(morecore_data::block_tag(tag)?)
    } else {
        BlockTestKind::State(morecore_data::BlockState::default_of(
            name.strip_prefix("minecraft:").unwrap_or(name),
        )?)
    };
    let token = |value: &str| {
        !value.is_empty()
            && value.len() <= 64
            && value
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    };
    let mut properties = [None; MAX_BLOCK_TEST_PROPERTIES];
    if let Some(props) = props.filter(|props| !props.is_empty()) {
        for (i, prop) in props.split(',').enumerate() {
            if i == MAX_BLOCK_TEST_PROPERTIES {
                return None;
            }
            let (key, value) = prop.split_once('=')?;
            let valid = match kind {
                BlockTestKind::Tag(_) => token(key) && token(value),
                BlockTestKind::State(base) => base.with(key, value).is_some(),
            };
            if !valid
                || properties[..i]
                    .iter()
                    .flatten()
                    .any(|&(existing, _)| existing == key)
            {
                return None;
            }
            properties[i] = Some((key, value));
        }
    }
    Some(BlockTest { kind, properties })
}

impl BlockTest<'_> {
    fn matches(&self, observed: morecore_data::BlockState) -> bool {
        if !observed.is_valid() {
            return false;
        }
        let member = match self.kind {
            BlockTestKind::Tag(ids) => ids.binary_search(&observed.block_id()).is_ok(),
            BlockTestKind::State(base) => observed.block_id() == base.block_id(),
        };
        member
            && self
                .properties
                .iter()
                .flatten()
                .all(|&(key, value)| observed.get(key) == Some(value))
    }
}

/// A terminal condition is observational, even when false. Do not use the eager block getter:
/// an unavailable chunk is not an observation of air (or of any other block).
fn execute_block(g: &mut Game, src: Source, args: &[&str]) {
    use super::regions::SectionPos;
    let [condition @ ("if" | "unless"), "block", x, y, z, name] = *args else {
        error(
            g,
            src,
            Text::literal("Expected if/unless block <x y z> <block id or #tag>."),
        );
        return;
    };
    let (dimension, origin) = command_source_position(g, src);
    let Some(pos) = command_block_position([x, y, z], origin).filter(|&p| command_block_in_border(p)) else {
        error(
            g,
            src,
            Text::literal("Block test position is outside the world or invalid."),
        );
        return;
    };
    let Some(want) = parse_block_test(name) else {
        error(
            g,
            src,
            Text::literal(
                "Expected a known block id or #tag with up to eight exact properties. NBT is not supported.",
            ),
        );
        return;
    };
    let Some(actual) = g.worlds[dimension as usize].as_ref().and_then(|world| {
        if !(world.info.min_y()..=world.info.max_y()).contains(&pos.y) {
            return None;
        }
        let owner = world.regions.owner_of(SectionPos::of(pos.chunk()))?;
        world.regions.get(owner)?.chunks.loaded_terrain_block(pos)
    }) else {
        error(
            g,
            src,
            Text::literal("Block test requires loaded terrain within the build height."),
        );
        return;
    };
    let matched = want.matches(actual);
    if matched == (condition == "if") {
        reply(g, src, tr("commands.execute.conditional.pass", Vec::new()));
    } else {
        error(g, src, tr("commands.execute.conditional.fail", Vec::new()));
    }
}

const BLOCK_TEST_UNAVAILABLE: &str = "Volume test requires loaded terrain within the build height.";
const BLOCK_TEST_NON_PLAIN: &str = "Volume test encountered a block outside the supported plain palette.";

fn volume_match_count(
    pairs: &[(BlockPos, BlockPos)],
    masked: bool,
    block: impl Fn(BlockPos) -> Option<morecore_data::BlockState>,
) -> Result<Option<usize>, &'static str> {
    let mut matched = true;
    let mut count = 0;
    for &(source, destination) in pairs {
        // Check both volumes for availability, even in masked cells or after a mismatch.
        let a = block(source).ok_or(BLOCK_TEST_UNAVAILABLE)?;
        let b = block(destination).ok_or(BLOCK_TEST_UNAVAILABLE)?;
        if !a.is_valid() || !b.is_valid() {
            return Err(BLOCK_TEST_NON_PLAIN);
        }
        if masked && a.is_air() {
            continue;
        }
        // Block entity data isn't compared. Exclude all but the audited plain palette rather
        // than reporting a false match for, e.g., two chests with different contents.
        if plain_command_block(a.block().name) != Some(a) || plain_command_block(b.block().name) != Some(b) {
            return Err(BLOCK_TEST_NON_PLAIN);
        }
        matched &= a == b;
        count += 1;
    }
    Ok(matched.then_some(count))
}

fn execute_blocks(g: &mut Game, src: Source, args: &[&str]) {
    use super::regions::SectionPos;
    let [
        condition @ ("if" | "unless"),
        "blocks",
        ax,
        ay,
        az,
        bx,
        by,
        bz,
        dx,
        dy,
        dz,
        mode @ ("all" | "masked"),
    ] = *args
    else {
        error(
            g,
            src,
            Text::literal("Expected if/unless blocks <start> <end> <destination> <all|masked>."),
        );
        return;
    };
    let (dimension, origin) = command_source_position(g, src);
    let pos = |xyz| command_block_position(xyz, origin);
    let (Some(a), Some(b), Some(d)) = (pos([ax, ay, az]), pos([bx, by, bz]), pos([dx, dy, dz])) else {
        error(g, src, Text::literal("Invalid volume test coordinates."));
        return;
    };
    let Some(cells) = fill_positions(a, b) else {
        error(g, src, Text::literal("Volume test is limited to 64 cells."));
        return;
    };
    let low = cells[0]; // Same minimum corner for either source argument order.
    let pairs = cells
        .into_iter()
        .map(|from| {
            let at = |v, min, origin| i32::try_from(i64::from(v) - i64::from(min) + i64::from(origin)).ok();
            let to = BlockPos::new(
                at(from.x, low.x, d.x)?,
                at(from.y, low.y, d.y)?,
                at(from.z, low.z, d.z)?,
            );
            (command_block_in_border(from) && command_block_in_border(to)).then_some((from, to))
        })
        .collect::<Option<Vec<_>>>();
    let Some(pairs) = pairs else {
        error(g, src, Text::literal("Volume test is outside the world border."));
        return;
    };
    let result = volume_match_count(&pairs, mode == "masked", |pos| {
        let world = g.worlds[dimension as usize].as_ref()?;
        if !(world.info.min_y()..=world.info.max_y()).contains(&pos.y) {
            return None;
        }
        let owner = world.regions.owner_of(SectionPos::of(pos.chunk()))?;
        world.regions.get(owner)?.chunks.loaded_terrain_block(pos)
    });
    let count_text = |n: usize| vec![Text::literal(n.to_string())];
    match (result, condition) {
        (Ok(Some(n)), "if") => reply(
            g,
            src,
            tr("commands.execute.conditional.pass_count", count_text(n)),
        ),
        (Ok(Some(n)), _) => error(
            g,
            src,
            tr("commands.execute.conditional.fail_count", count_text(n)),
        ),
        (Ok(None), "if") => error(g, src, tr("commands.execute.conditional.fail", Vec::new())),
        (Ok(None), _) => reply(g, src, tr("commands.execute.conditional.pass", Vec::new())),
        (Err(reason), _) => error(g, src, Text::literal(reason)),
    }
}

fn clone_positions(
    low: BlockPos,
    high: BlockPos,
    base: BlockPos,
) -> Result<Vec<(BlockPos, BlockPos)>, &'static str> {
    let source = fill_positions(low, high).ok_or("Clone is limited to 64 cells.")?;
    let first = source[0]; // fill_positions emits low corner first.
    source
        .iter()
        .map(|&from| {
            let translated = |c: i32, initial: i32, base: i32| {
                i32::try_from(i64::from(c) - i64::from(initial) + i64::from(base)).ok()
            };
            let to = translated(from.x, first.x, base.x)
                .zip(translated(from.y, first.y, base.y))
                .zip(translated(from.z, first.z, base.z))
                .map(|((x, y), z)| BlockPos::new(x, y, z))
                .filter(|&p| command_block_in_border(p))
                .ok_or("Clone destination is outside the world.")?;
            if !command_block_in_border(from) {
                return Err("Clone source is outside the world.");
            }
            if source.contains(&to) {
                return Err("Clone source and destination may not overlap.");
            }
            Ok((from, to))
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CloneFilter {
    Replace,
    Masked,
    Exact(morecore_data::BlockState),
}

impl CloneFilter {
    fn parse(args: &[&str]) -> Option<Self> {
        match args {
            [] | ["replace"] | ["replace", "normal"] => Some(Self::Replace),
            ["masked"] | ["masked", "normal"] => Some(Self::Masked),
            ["filtered", block] | ["filtered", block, "normal"] => {
                plain_command_block(block).map(Self::Exact)
            }
            _ => None,
        }
    }

    fn includes(self, source: morecore_data::BlockState) -> bool {
        match self {
            Self::Replace => true,
            Self::Masked => !source.is_air(),
            Self::Exact(block) => source == block,
        }
    }
}

fn clone_plain_volume(
    g: &mut Game,
    dimension: Dimension,
    pairs: &[(BlockPos, BlockPos)],
    filter: CloneFilter,
) -> Result<usize, &'static str> {
    use super::regions::SectionPos;
    const UNAVAILABLE: &str = "Clone requires loaded chunks within one writable region.";
    let world = g.worlds[dimension as usize]
        .as_mut()
        .ok_or("World is unavailable.")?;
    let min_y = world.info.min_y();
    let max_y = world.info.max_y();
    let mut positions = pairs.iter().flat_map(|&(from, to)| [from, to]);
    let first = positions.next().ok_or(UNAVAILABLE)?;
    let owner = world
        .regions
        .owner_of(SectionPos::of(first.chunk()))
        .ok_or(UNAVAILABLE)?;
    for pos in std::iter::once(first).chain(positions) {
        if !(min_y..=max_y).contains(&pos.y) {
            return Err("Clone position is outside this world's build height.");
        }
        if world.regions.owner_of(SectionPos::of(pos.chunk())) != Some(owner) {
            return Err(UNAVAILABLE);
        }
    }

    let region = world.regions.get_mut(owner).ok_or(UNAVAILABLE)?;
    let ctx = super::Shared {
        config: &g.config,
        world: &world.info,
        tick: g.tick,
        encoder: g.encoder,
        has_ops: g.net.access.has_operators(),
        ground_drop_id: None,
    };
    let mut changes = Vec::with_capacity(pairs.len());
    for &(from, to) in pairs {
        let new = region.chunks.loaded_terrain_block(from).ok_or(UNAVAILABLE)?;
        let old = region.chunks.loaded_terrain_block(to).ok_or(UNAVAILABLE)?;
        if !new.is_valid() || !old.is_valid() {
            return Err("Clone encountered a non-plain block; nothing changed.");
        }
        // Availability is checked even for masked cells, but their existing blocks are untouched.
        if !filter.includes(new) {
            continue;
        }
        if plain_command_block(new.block().name) != Some(new)
            || plain_command_block(old.block().name) != Some(old)
        {
            return Err("Clone encountered a non-plain block; nothing changed.");
        }
        if !region.chunks.can_edit_block(to, g.config.pregen_only) || !region.can_change_block(to, &ctx) {
            return Err(UNAVAILABLE);
        }
        if old != new {
            changes.push((to, new));
        }
    }
    if changes.is_empty() {
        return Err("No block was changed.");
    }
    if !region.change_blocks(&ctx, &changes, None) {
        return Err(UNAVAILABLE);
    }
    Ok(changes.len())
}

fn clone_command(g: &mut Game, src: Source, args: &[&str]) {
    const USAGE: &str = "Expected three positions and optional replace, masked, or filtered <plain block>, optionally followed by normal.";
    let [a, b, c, d, e, f, x, y, z, tail @ ..] = args else {
        error(g, src, Text::literal(USAGE));
        return;
    };
    let Some(filter) = CloneFilter::parse(tail) else {
        error(g, src, Text::literal(USAGE));
        return;
    };
    let (dimension, origin) = command_source_position(g, src);
    let (Some(a), Some(b), Some(target)) = (
        command_block_position([a, b, c], origin),
        command_block_position([d, e, f], origin),
        command_block_position([x, y, z], origin),
    ) else {
        error(
            g,
            src,
            Text::literal("Expected three integer or ~ block coordinates."),
        );
        return;
    };
    match clone_positions(a, b, target).and_then(|pairs| clone_plain_volume(g, dimension, &pairs, filter)) {
        Ok(count) => reply(
            g,
            src,
            tr("commands.clone.success", vec![Text::literal(count.to_string())]),
        ),
        Err(message) => error(g, src, Text::literal(message)),
    }
}

fn setblock_removes_known_wall_torch_backing(
    old: morecore_data::BlockState,
    new: morecore_data::BlockState,
) -> bool {
    old.is_valid()
        && new.is_valid()
        && matches!(old.block().name, "stone" | "dirt")
        && (new.is_air() || new.block().name == "glass")
}

fn change_plain_command_block(
    g: &mut Game,
    dimension: Dimension,
    pos: morecore_types::BlockPos,
    new: morecore_data::BlockState,
    keep: bool,
) -> Result<(), &'static str> {
    let world = g.worlds[dimension as usize]
        .as_mut()
        .ok_or("World is unavailable.")?;
    if !(world.info.min_y()..=world.info.max_y()).contains(&pos.y) {
        return Err("Block position is outside this world's build height.");
    }
    let owner = world
        .regions
        .owner_of(super::regions::SectionPos::of(pos.chunk()))
        .ok_or("Block is not in a loaded, writable chunk.")?;
    let region = world
        .regions
        .get_mut(owner)
        .ok_or("Block's region is unavailable.")?;
    let old = region
        .chunks
        .block(pos)
        .ok_or("Block is not in a loaded, writable chunk.")?;
    if plain_command_block(old.block().name) != Some(old) {
        return Err("Existing block is not safe for this plain-block command.");
    }
    if keep && !old.is_air() {
        return Err("Keep mode requires an air block.");
    }
    if old == new {
        return Err("No block was changed.");
    }
    let ctx = super::Shared {
        config: &g.config,
        world: &world.info,
        tick: g.tick,
        encoder: g.encoder,
        has_ops: g.net.access.has_operators(),
        ground_drop_id: None,
    };
    let mut changes = vec![(pos, new)];
    // The operator's one-cell /setblock edit includes at most four exact
    // attached wall torches. Do not follow anything across a chunk boundary.
    if ctx.config.experimental_setblock_wall_torch_loss && setblock_removes_known_wall_torch_backing(old, new)
    {
        use morecore_types::Direction;

        for face in [
            Direction::North,
            Direction::South,
            Direction::West,
            Direction::East,
        ] {
            let neighbor = pos.relative(face);
            if neighbor.chunk() == pos.chunk()
                && region.chunks.can_edit_block(neighbor, g.config.pregen_only)
                && region
                    .chunks
                    .loaded_terrain_block(neighbor)
                    .is_some_and(|s| super::block::wall_torch_uses_face(s, face))
            {
                changes.push((neighbor, morecore_data::BlockState::AIR));
            }
        }
    }
    if !region.chunks.can_edit_block(pos, g.config.pregen_only)
        || !region.change_blocks(&ctx, &changes, None)
        || region.chunks.block(pos) != Some(new)
    {
        return Err("Block is not in a loaded, writable chunk.");
    }
    Ok(())
}

fn setblock_command(g: &mut Game, src: Source, args: &[&str]) {
    let (raw, block, keep) = match args {
        [x, y, z, block] | [x, y, z, block, "replace"] => ([*x, *y, *z], block, false),
        [x, y, z, block, "keep"] => ([*x, *y, *z], block, true),
        _ => {
            error(
                g,
                src,
                Text::literal("Expected position, a plain block and optional replace or keep."),
            );
            return;
        }
    };
    let (dimension, origin) = command_source_position(g, src);
    let Some(pos) = command_block_position(raw, origin) else {
        error(
            g,
            src,
            Text::literal("Expected three integer or ~ block coordinates."),
        );
        return;
    };
    if !command_block_in_border(pos) {
        error(g, src, Text::literal("Block position is outside the world."));
        return;
    }
    let Some(state) = plain_command_block(block) else {
        error(g, src, Text::literal("Expected a supported plain block."));
        return;
    };
    let (x, y, z) = (pos.x, pos.y, pos.z);
    match change_plain_command_block(g, dimension, pos, state, keep) {
        Ok(()) => reply(
            g,
            src,
            tr(
                "commands.setblock.success",
                [x, y, z]
                    .into_iter()
                    .map(|n| Text::literal(n.to_string()))
                    .collect(),
            ),
        ),
        Err(message) => error(g, src, Text::literal(message)),
    }
}

fn particle_reaches(pos: [f64; 3], viewer: [f64; 3], long_distance: bool) -> bool {
    let radius = if long_distance { 512.0 } else { 32.0 };
    pos.into_iter()
        .zip(viewer)
        .map(|(particle, viewer)| (particle - (viewer.floor() + 0.5)).powi(2))
        .sum::<f64>()
        < radius * radius
}

fn parse_particle_options(kind: PlainParticleKind, origin: [f64; 3], args: &[&str]) -> Option<PlainParticle> {
    let mut packet = PlainParticle {
        kind,
        long_distance: false,
        pos: origin,
        delta: [0.0; 3],
        speed: 0.0,
        count: 0,
    };
    if args.is_empty() {
        return Some(packet);
    }
    let [_, _, _, options @ ..] = args else {
        return None;
    };
    packet.pos = parse_sound_options(origin, &args[..3])?.source;
    if options.is_empty() {
        return Some(packet);
    }
    let [dx, dy, dz, speed, count] = options else {
        return None;
    };
    let number = |raw: &str, min, max| {
        if !raw
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'.' | b'-'))
        {
            return None;
        }
        let value = raw.parse::<f32>().ok()?;
        (min..=max).contains(&value).then_some(value)
    };
    for (delta, raw) in packet.delta.iter_mut().zip([dx, dy, dz]) {
        *delta = number(raw, -PlainParticle::MAX_DELTA, PlainParticle::MAX_DELTA)?;
    }
    packet.speed = number(speed, 0.0, PlainParticle::MAX_SPEED as f32)?;
    if !count.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    packet.count = count.parse().ok()?;
    (0..=PlainParticle::MAX_COUNT)
        .contains(&packet.count)
        .then_some(packet)
}

fn particle_command(g: &mut Game, src: Source, name: &str, args: &[&str]) {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    let Some(kind) = PlainParticleKind::ALL
        .into_iter()
        .find(|kind| kind.name() == name)
    else {
        error(g, src, Text::literal("Expected a supported plain particle."));
        return;
    };
    let (dimension, origin) = command_source_position(g, src);
    let (args, long_distance, viewer) = match args.get(8..) {
        None | Some([]) => (args, false, "@a"),
        Some([mode @ ("normal" | "force")]) => (&args[..8], *mode == "force", "@a"),
        Some([mode @ ("normal" | "force"), viewer]) => (&args[..8], *mode == "force", *viewer),
        _ => {
            error(
                g,
                src,
                Text::literal("Expected count 0..32 with optional normal|force [viewer]."),
            );
            return;
        }
    };
    let Some(mut packet) = parse_particle_options(kind, origin, args) else {
        error(
            g,
            src,
            Text::literal(
                "Expected three absolute or ~ coordinates and optional spread ±4, speed 0..2, count 0..32.",
            ),
        );
        return;
    };
    packet.long_distance = long_distance;
    let viewer_id = match (viewer, src) {
        ("@a", _) => None,
        ("@s", Source::Player(id)) => Some(id),
        (name, _) if !name.starts_with('@') => g.find_player(name),
        _ => None,
    };
    if viewer != "@a" && viewer_id.is_none() {
        error(g, src, tr("argument.entity.notfound.player", Vec::new()));
        return;
    }
    let targets: Vec<_> = g
        .players()
        .filter(|player| {
            viewer_id.is_none_or(|id| id == player.id)
                && dimension == g.dimension_of(player.id)
                && particle_reaches(packet.pos, player.pos, packet.long_distance)
        })
        .map(|player| player.id)
        .collect();
    if targets.is_empty() {
        error(g, src, tr("commands.particle.failed", Vec::new()));
        return;
    }
    for target in targets {
        g.player_mut(target).conn.send(&packet);
    }
    reply(
        g,
        src,
        tr(
            "commands.particle.success",
            vec![Text::literal(format!("minecraft:{name}"))],
        ),
    );
}

const SOUND_CATEGORIES: [(&str, SoundCategory); 10] = [
    ("master", SoundCategory::Master),
    ("music", SoundCategory::Music),
    ("record", SoundCategory::Record),
    ("weather", SoundCategory::Weather),
    ("block", SoundCategory::Block),
    ("hostile", SoundCategory::Hostile),
    ("neutral", SoundCategory::Neutral),
    ("player", SoundCategory::Player),
    ("ambient", SoundCategory::Ambient),
    ("voice", SoundCategory::Voice),
];

fn sound_category(name: &str) -> Option<SoundCategory> {
    SOUND_CATEGORIES.iter().find(|(n, _)| *n == name).map(|(_, c)| *c)
}

fn common_command_sound(value: &str) -> Option<morecore_types::Identifier> {
    if value.len() > 256 {
        return None;
    }
    let id = morecore_types::Identifier::parse(value).ok()?;
    (id.is_vanilla()
        && !id.path().is_empty()
        && morecore_types::ProtocolVersion::ALL
            .into_iter()
            .all(|version| morecore_data::registry::id(version, "sound_event", id.as_str()).is_some()))
    .then_some(id)
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SoundOptions {
    source: [f64; 3],
    volume: f32,
    pitch: f32,
    minimum: f32,
}

fn parse_sound_options(origin: [f64; 3], args: &[&str]) -> Option<SoundOptions> {
    let mut options = SoundOptions {
        source: origin,
        volume: 1.0,
        pitch: 1.0,
        minimum: 0.0,
    };
    if args.is_empty() {
        return Some(options);
    }
    let [x, y, z, tail @ ..] = args else {
        return None;
    };
    if tail.len() > 3 {
        return None;
    }
    for (axis, coordinate) in [x, y, z].into_iter().enumerate() {
        let value = parse_coord(coordinate, origin[axis])?;
        // Vec3 centers absolute integers horizontally, never relative values or Y.
        let center = axis != 1 && !coordinate.starts_with('~') && !coordinate.contains('.');
        options.source[axis] = value + if center { 0.5 } else { 0.0 };
    }
    if options.source[0].abs() >= 3.0e7
        || options.source[2].abs() >= 3.0e7
        || options.source[1].abs() >= 2.0e7
    {
        return None;
    }
    for ((slot, max), value) in [
        (&mut options.volume, 4.0),
        (&mut options.pitch, 2.0),
        (&mut options.minimum, 1.0),
    ]
    .into_iter()
    .zip(tail)
    {
        if !value
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'.' | b'-'))
        {
            return None;
        }
        let parsed = value.parse::<f32>().ok()?;
        if !(0.0..=max).contains(&parsed) {
            return None;
        }
        *slot = parsed;
    }
    Some(options)
}

/// The source and gain for one listener. An exact tie uses the original source.
fn command_sound_delivery(options: SoundOptions, listener: [f64; 3]) -> Option<([f64; 3], f32)> {
    let delta = std::array::from_fn::<_, 3, _>(|axis| options.source[axis] - listener[axis]);
    let distance_squared = delta.iter().map(|value| value.powi(2)).sum::<f64>();
    let range = f64::from(options.volume.max(1.0)) * 16.0;
    if distance_squared <= range * range {
        Some((options.source, options.volume))
    } else if options.minimum > 0.0 {
        let factor = 2.0 / distance_squared.sqrt();
        Some((
            std::array::from_fn(|axis| listener[axis] + delta[axis] * factor),
            options.minimum,
        ))
    } else {
        None
    }
}

fn playsound_feedback(sound: &morecore_types::Identifier, recipients: usize, first_player: &str) -> Text {
    let (key, target) = if recipients == 1 {
        ("commands.playsound.success.single", first_player.to_owned())
    } else {
        ("commands.playsound.success.multiple", recipients.to_string())
    };
    tr(key, vec![Text::literal(sound.to_string()), Text::literal(target)])
}

fn play_sound_command(g: &mut Game, src: Source, sound: &str, category: &str, target: &str, args: &[&str]) {
    use morecore_protocol::packets::play::CommandSound;
    let (Some(sound), Some(category)) = (common_command_sound(sound), sound_category(category)) else {
        error(
            g,
            src,
            Text::literal("Expected a sound and source shared by all supported Minecraft versions."),
        );
        return;
    };
    let (dimension, pos) = command_source_position(g, src);
    let Some(options) = parse_sound_options(pos, args) else {
        error(
            g,
            src,
            Text::literal("Expected absolute or ~ coordinates, volume 0..4, pitch 0..2, minVolume 0..1."),
        );
        return;
    };
    let single = match (target, src) {
        ("@a", _) => None,
        ("@s", Source::Player(id)) => Some(id),
        (name, _) if !name.starts_with('@') => g.find_player(name),
        _ => None,
    };
    if target != "@a" && single.is_none() {
        error(g, src, tr("argument.entity.notfound.player", Vec::new()));
        return;
    }
    let recipients: Vec<_> = g
        .players()
        .filter(|player| single.is_none_or(|id| id == player.id) && dimension == g.dimension_of(player.id))
        .filter_map(|player| {
            command_sound_delivery(options, player.pos).map(|(pos, volume)| (player.id, pos, volume))
        })
        .collect();
    let Some(&(first, _, _)) = recipients.first() else {
        error(g, src, tr("commands.playsound.failed", Vec::new()));
        return;
    };
    let feedback = playsound_feedback(&sound, recipients.len(), g.player(first).name());
    let seed = g.tick.rotate_left(21) as i64;
    for (id, pos, volume) in recipients {
        g.player_mut(id).conn.send(&CommandSound {
            category,
            sound: &sound,
            pos,
            volume,
            pitch: options.pitch,
            seed,
        });
    }
    reply(g, src, feedback);
}

fn parse_stop_sound(args: &[&str]) -> Option<(Option<SoundCategory>, Option<morecore_types::Identifier>)> {
    let sound = |id: &str| {
        if id.len() > 256 {
            return None;
        }
        morecore_types::Identifier::parse(id)
            .ok()
            .filter(|id| !id.path().is_empty())
    };
    Some(match args {
        [] => (None, None),
        ["*", id] => (None, Some(sound(id)?)),
        [name] => (Some(sound_category(name)?), None),
        [name, id] => (Some(sound_category(name)?), Some(sound(id)?)),
        _ => return None,
    })
}

fn stopsound_feedback(category: Option<SoundCategory>, sound: Option<&morecore_types::Identifier>) -> Text {
    let source = category.and_then(|category| {
        SOUND_CATEGORIES
            .iter()
            .find(|(_, value)| *value == category)
            .map(|(name, _)| *name)
    });
    match (source, sound) {
        (Some(source), Some(sound)) => tr(
            "commands.stopsound.success.source.sound",
            vec![Text::literal(sound.to_string()), Text::literal(source)],
        ),
        (Some(source), None) => tr(
            "commands.stopsound.success.source.any",
            vec![Text::literal(source)],
        ),
        (None, Some(sound)) => tr(
            "commands.stopsound.success.sourceless.sound",
            vec![Text::literal(sound.to_string())],
        ),
        (None, None) => tr("commands.stopsound.success.sourceless.any", Vec::new()),
    }
}

/// Parse nonnegative ticks, seconds or days, capped to an hour per phase.
fn title_time(value: &str) -> Option<i32> {
    if value.starts_with('+') {
        return None;
    }
    let ticks = decimal_tick_duration(value)?;
    (ticks <= 72_000).then_some(ticks as i32)
}

/// Parse exact nonnegative durations, with named times allowed only for set.
fn clock_time(raw: &str, allow_preset: bool) -> Option<i64> {
    if allow_preset {
        if let Some((_, ticks)) = TIME_PRESETS.into_iter().find(|&(name, _)| name == raw) {
            return Some(ticks);
        }
    }
    // Preserve all previously accepted nonnegative integer ticks, including leading plus.
    if let Ok(value) = raw.parse::<i64>() {
        return (value >= 0).then_some(value);
    }
    decimal_tick_duration(raw)
}

/// Weather historically used whole seconds without a suffix; explicit units
/// use the same decimal-to-tick conversion as the command clock.
fn weather_duration(raw: &str) -> Option<u32> {
    let ticks = if matches!(raw.as_bytes().last(), Some(b't' | b's' | b'd')) {
        u32::try_from(decimal_tick_duration(raw)?).ok()?
    } else {
        raw.parse::<u32>().ok()?.checked_mul(20)?
    };
    (1..=super::weather::MAX_TICKS).contains(&ticks).then_some(ticks)
}

fn decimal_tick_duration(raw: &str) -> Option<i64> {
    let raw = raw.strip_prefix('+').unwrap_or(raw);
    let (number, factor) = match raw.as_bytes().last() {
        Some(b't') => (&raw[..raw.len() - 1], 1),
        Some(b's') => (&raw[..raw.len() - 1], 20),
        Some(b'd') => (&raw[..raw.len() - 1], 24_000),
        _ => (raw, 1),
    };
    let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
    // The fractional term stays in u128 (18 decimal places * at most 24,000).
    if (whole.is_empty() && fraction.is_empty())
        || fraction.len() > 18
        || !whole.bytes().chain(fraction.bytes()).all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let whole = if whole.is_empty() {
        0
    } else {
        whole.parse::<i64>().ok()?
    };
    let ticks = whole.checked_mul(factor)?;
    if fraction.is_empty() {
        return Some(ticks);
    }
    let denominator = 10u128.pow(fraction.len() as u32);
    let numerator = fraction.parse::<u128>().ok()? * (factor as u128);
    ticks.checked_add(((numerator + denominator / 2) / denominator) as i64)
}

const TIME_PRESETS: [(&str, i64); 4] = [
    ("day", 1000),
    ("noon", 6000),
    ("night", 13000),
    ("midnight", 18000),
];

const TIME_QUERIES: [&str; 3] = ["day", "daytime", "gametime"];

const TICKS_PER_DAY: i64 = 24_000;

fn displayed_day_time(day_time: i64) -> i64 {
    // Java command feedback uses signed remainder for imported negative DayTime.
    day_time % TICKS_PER_DAY
}

fn query_time(kind: &str, day_time: i64, age: i64) -> Option<i64> {
    const WRAP: i64 = i32::MAX as i64;
    // Java uses truncating division and signed remainder, also for negative saved DayTime.
    match kind {
        "day" => Some((day_time / TICKS_PER_DAY) % WRAP),
        "daytime" => Some(displayed_day_time(day_time)),
        "gametime" => Some(age % WRAP),
        _ => None,
    }
}

fn random_value_range(raw: &str) -> Option<std::ops::RangeInclusive<i32>> {
    let (min, max) = raw.split_once("..")?;
    let min = min.parse::<i32>().ok()?;
    let max = max.parse::<i32>().ok()?;
    (min <= max).then_some(min..=max)
}

fn random_roll_range(raw: &str) -> Option<std::ops::RangeInclusive<i32>> {
    let range = random_value_range(raw)?;
    // Vanilla requires at least two results and uses a signed bound for the
    // inclusive draw. Work in i64 so hostile endpoints cannot overflow.
    let width = i64::from(*range.end()) - i64::from(*range.start());
    (0 < width && width < i64::from(i32::MAX)).then_some(range)
}

fn random_value(range: std::ops::RangeInclusive<i32>) -> i32 {
    use rand::Rng;

    // Sampling in i64 preserves the full signed i32 domain without width overflow.
    rand::thread_rng().gen_range(i64::from(*range.start())..=i64::from(*range.end())) as i32
}

fn version_text() -> Text {
    let clients: Vec<_> = morecore_types::ProtocolVersion::ALL
        .iter()
        .map(|v| v.name())
        .collect();
    Text::literal(format!(
        "MoreCore {} | Minecraft Java: {}",
        env!("CARGO_PKG_VERSION"),
        clients.join(", ")
    ))
}

fn tr(key: &str, args: Vec<Text>) -> Text {
    Text::translatable(key, args)
}

/// Keep plain console output stable, and give players the vanilla copyable seed.
fn seed_success(seed: i64, player: bool) -> Text {
    let seed = seed.to_string();
    let argument = if player {
        let copyable = Text::literal(seed.clone())
            .color(NamedColor::Green)
            .click(ClickEvent::CopyToClipboard(seed.clone()))
            .hover_text(tr("chat.copy.click", Vec::new()))
            .insertion(seed);
        tr("chat.square_brackets", vec![copyable])
    } else {
        Text::literal(seed)
    };
    tr("commands.seed.success", vec![argument])
}

fn source_name(g: &Game, src: Source) -> String {
    match src {
        Source::Console => "Server".into(),
        Source::Player(i) => g.player(i).profile.name.clone(),
    }
}

/// Runs a command line (without the leading `/`).
pub fn run(g: &mut Game, src: Source, line: &str) {
    run_measured(g, src, line, &mut None);
}

pub(super) fn run_measured(
    g: &mut Game,
    src: Source,
    line: &str,
    stamp: &mut Option<super::command_timing::Stamp>,
) {
    let line = line.trim().trim_start_matches('/');
    if line.is_empty() {
        return;
    }
    let level = match src {
        Source::Console => 4,
        Source::Player(i) => g.player(i).op_level,
    };
    let mut parts = line.splitn(2, ' ');
    let label = parts.next().unwrap_or_default().to_ascii_lowercase();
    let label = command_label(&label);
    if let Source::Player(i) = src {
        let audit = audited_player_command(label, line);
        tracing::info!("{} issued server command: /{audit}", g.player(i).profile.name);
    }
    let rest = parts.next().unwrap_or("").trim();
    let args: Vec<&str> = rest.split_whitespace().collect();
    #[cfg(test)]
    if let Some(capture) = &g.owned_command_ingress
        && let Source::Player(i) = src
        && let Some(label) = match label {
            "vault-info" => Some(super::OwnedFixtureLabel::Info),
            "vault-report" => Some(super::OwnedFixtureLabel::Report),
            _ => None,
        }
        && args.is_empty()
    {
        let player = g.player(i);
        let current = g.net.access.operator_level(player.profile.uuid);
        let operator = pinned_vault_player_allowed(Some((player.version, level, current)));
        capture
            .try_send(super::OwnedFixtureIngress {
                label,
                id: i,
                uuid: player.profile.uuid,
                operator,
            })
            .expect("fixture command capture capacity");
    }
    // A fixed local console route, never exposed in a player's command tree.
    if src == Source::Console && label == "morecore" && args.as_slice() == ["owned-java-ping"] {
        if let Err(message) = g.request_owned_java_ping() {
            error(g, src, Text::literal(message));
        }
        return;
    }
    if src == Source::Console && label == "morecore" && args.as_slice() == ["owned-forced-registry"] {
        if let Err(message) = g.request_owned_forced_registry() {
            error(g, src, Text::literal(message));
        }
        return;
    }
    // Give the local console a useful readiness diagnostic, but don't
    // advertise the absent route to clients or start a worker.
    if label == "vault-info" && src == Source::Console && !g.pinned_vault_active() {
        error(g, src, Text::literal("Pinned local Vault is not active."));
        return;
    }
    if label == "vault-info"
        && g.pinned_vault_active()
        && (src == Source::Console
            || matches!(src, Source::Player(i) if pinned_vault_version(g.player(i).version)))
    {
        let allowed = match src {
            Source::Console => true,
            Source::Player(i) => {
                let player = g.player(i);
                let current = g.net.access.operator_level(player.profile.uuid);
                pinned_vault_player_allowed(Some((player.version, level, current)))
            }
        };
        if !allowed {
            error(
                g,
                src,
                Text::literal("You do not have permission for Vault info."),
            );
        } else if !args.is_empty() {
            error(g, src, Text::literal("Usage: /vault-info"));
        } else {
            // Fixed anonymous host metric. No identities or account data cross to Java.
            let online = u16::try_from(g.index.len()).ok();
            if !online.is_some_and(|online| {
                g.pinned_vault
                    .as_ref()
                    .is_some_and(|route| (route.send)(src, online))
            }) {
                error(g, src, Text::literal("Pinned Vault is busy or unavailable."));
            }
        }
        return;
    }
    let Some(cmd) = COMMANDS.iter().find(|c| c.names.contains(&label)) else {
        error(g, src, tr("command.unknown.command", Vec::new()));
        return;
    };
    if cmd.level > level {
        error(g, src, tr("command.unknown.command", Vec::new()));
        return;
    }
    match cmd.names[0] {
        "help" if !args.is_empty() => {
            let [requested] = args.as_slice() else {
                error(g, src, tr("commands.help.failed", Vec::new()));
                return;
            };
            let requested = requested
                .strip_prefix('/')
                .unwrap_or(requested)
                .to_ascii_lowercase();
            let requested = command_label(&requested);
            let Some(details) = COMMANDS
                .iter()
                .find(|c| c.level <= level && c.names.contains(&requested))
            else {
                error(g, src, tr("commands.help.failed", Vec::new()));
                return;
            };
            reply(g, src, Text::literal(details.usage));
        }
        "help" => {
            let lines: Vec<&str> = COMMANDS
                .iter()
                .filter(|c| c.level <= level)
                .map(|c| c.usage)
                .collect();
            reply(g, src, Text::literal(lines.join("\n")));
        }
        "list" if matches!(args.as_slice(), [] | ["uuids"]) => {
            let with_uuids = !args.is_empty();
            let names: Vec<String> = g
                .players()
                .map(|p| {
                    let profile = &p.profile;
                    if with_uuids {
                        format!("{} ({})", profile.name, crate::profile::uuid_string(profile.uuid))
                    } else {
                        profile.name.clone()
                    }
                })
                .collect();
            let text = tr(
                "commands.list.players",
                vec![
                    Text::literal(names.len().to_string()),
                    Text::literal(g.config.max_players.to_string()),
                    Text::literal(names.join(", ")),
                ],
            );
            reply(g, src, text);
        }
        "version" if args.is_empty() => reply(g, src, version_text()),
        "random" => match args.as_slice() {
            ["roll", raw] => match random_roll_range(raw) {
                Some(range) => {
                    let source = source_name(g, src);
                    let (min, max) = (*range.start(), *range.end());
                    let result = random_value(range);
                    // Use a literal also understood by the pre-/random client.
                    g.broadcast_message(Text::literal(format!(
                        "{source} rolled {result} (from {min} to {max})"
                    )));
                }
                None => error(
                    g,
                    src,
                    Text::literal("Expected an ordered roll range of 2 to 2147483647 values."),
                ),
            },
            ["value", raw] => match random_value_range(raw) {
                Some(range) => reply(
                    g,
                    src,
                    Text::literal(format!("Random value: {}", random_value(range))),
                ),
                None => error(
                    g,
                    src,
                    Text::literal("Expected an ordered signed 32-bit range min..max."),
                ),
            },
            _ => error(g, src, Text::literal(format!("Usage: {}", cmd.usage))),
        },
        "plugins" if args.is_empty() => reply(
            g,
            src,
            Text::literal(if g.pinned_vault_active() {
                "Loaded plugins (1): Vault 1.7.3-b131 (pinned local profile only)."
            } else if g.owned_java_fixture_active() {
                "Loaded plugins (0). Owned Java lifecycle fixture active: OwnedLifecycle (not Bukkit)."
            } else {
                "Loaded plugins (0). The Java/Paper plugin bridge is not implemented."
            }),
        ),
        "tps" => {
            let (avg, max) = g.stats.mspt();
            let (completed, samples) = g.stats.window_coverage();
            let (chunks, bytes) = g.chunk_stats();
            let [p50, p95, p99] = g.stats.mspt_percentiles();
            let (regions, workers, longest) = g.region_stats();
            let text = format!(
                "TPS: {:.1}, MSPT: {avg:.2} ms average, {max:.2} ms max (rolling ticks); players: {}, chunks: {} ({} KiB); regions: {regions}, tick workers: {workers}, slowest region: {longest:.2} ms; p50: {p50:.2} ms, p95: {p95:.2} ms, p99: {p99:.2} ms; completed ticks: {completed}, MSPT samples: {samples}",
                g.stats.tps(),
                g.players().count(),
                chunks,
                bytes / 1024
            );
            reply(g, src, Text::literal(text).color(NamedColor::Gold));
        }
        "teammsg" => team_message(g, src, rest),
        "me" if !rest.is_empty() => {
            let text = tr(
                "chat.type.emote",
                vec![Text::literal(source_name(g, src)), Text::literal(rest)],
            );
            g.broadcast_message(text);
        }
        "say" if !rest.is_empty() => {
            let text = tr(
                "chat.type.announcement",
                vec![Text::literal(source_name(g, src)), Text::literal(rest)],
            );
            g.broadcast_message(text);
        }
        "title" if args.len() >= 2 && args[1] != "actionbar" => {
            use morecore_protocol::packets::play::TitleDisplay;
            let target = args[0];
            let action = args[1];
            let packet = match (action, &args[2..]) {
                ("clear" | "reset", []) => Some(TitleDisplay::Clear {
                    reset: action == "reset",
                }),
                ("times", [a, b, c]) => match (title_time(a), title_time(b), title_time(c)) {
                    (Some(fade_in), Some(stay), Some(fade_out)) => Some(TitleDisplay::Times {
                        fade_in,
                        stay,
                        fade_out,
                    }),
                    _ => None,
                },
                ("title" | "subtitle", [_, ..]) => {
                    let message = rest[target.len()..].trim_start()[action.len()..].trim();
                    parse_tellraw(message).map(if action == "title" {
                        TitleDisplay::Title
                    } else {
                        TitleDisplay::Subtitle
                    })
                }
                _ => None,
            };
            let Some(packet) = packet else {
                error(
                    g,
                    src,
                    Text::literal(
                        "Expected title/subtitle JSON, clear, reset, or three durations of at most one hour.",
                    ),
                );
                return;
            };
            let recipient = match (target, src) {
                ("@a", _) => {
                    g.broadcast(&packet);
                    return;
                }
                ("@s", Source::Player(id)) => Some(id),
                ("@s", Source::Console) => None,
                (name, _) if !name.starts_with('@') => g.find_player(name),
                _ => None,
            };
            if let Some(id) = recipient {
                g.player_mut(id).conn.send(&packet);
            } else {
                error(g, src, tr("argument.entity.notfound.player", Vec::new()));
            }
        }
        "title" if args.len() >= 3 && args[1] == "actionbar" => {
            let target = args[0];
            let message = rest[target.len()..].trim_start()["actionbar".len()..].trim();
            let Some(content) = parse_tellraw(message) else {
                error(g, src, Text::literal("Expected a supported JSON text component."));
                return;
            };
            let packet = morecore_protocol::packets::play::ActionBar { content };
            let recipient = match (target, src) {
                ("@a", _) => {
                    g.broadcast(&packet);
                    return;
                }
                ("@s", Source::Player(id)) => Some(id),
                ("@s", Source::Console) => None,
                (name, _) if !name.starts_with('@') => g.find_player(name),
                _ => None,
            };
            if let Some(id) = recipient {
                g.player_mut(id).conn.send(&packet);
            } else {
                error(g, src, tr("argument.entity.notfound.player", Vec::new()));
            }
        }
        "gamerule" if args.first().is_some_and(|name| WEATHER_RULES.contains(name)) => {
            weather_cycle_rule(g, src, &args);
        }
        "gamerule" => {
            if !args.first().is_some_and(|name| DAY_RULES.contains(name)) {
                error(
                    g,
                    src,
                    Text::literal("Only day-cycle and weather-cycle rules are supported."),
                );
                return;
            }
            match args.as_slice() {
                [_] => {}
                [_, "true" | "false"] if !g.config.persistent_world && !g.config.pregen_only => {
                    g.set_day_time_advancing(args[1] == "true");
                }
                [_, "true" | "false"] => {
                    error(
                        g,
                        src,
                        Text::literal("Changing the day cycle requires volatile worlds."),
                    );
                    return;
                }
                _ => {
                    error(g, src, Text::literal("Expected true or false."));
                    return;
                }
            }
            reply(
                g,
                src,
                Text::literal(format!("Time advancement: {}", g.advance_day_time)),
            );
        }
        "spawnpoint" => {
            if matches!(src, Source::Player(id) if g.dimension_of(id) != Dimension::Overworld) {
                error(
                    g,
                    src,
                    Text::literal("Personal spawn can only be set in the Overworld."),
                );
                return;
            }
            let (target, raw, rotation) =
                match personal_spawn_arguments(&args, matches!(src, Source::Player(_))) {
                    Ok(plan) => plan,
                    Err(Some(reason)) => {
                        error(g, src, Text::literal(reason));
                        return;
                    }
                    Err(None) => {
                        error(g, src, Text::literal(cmd.usage));
                        return;
                    }
                };
            let Some(player) = exact_player_target(g, src, target).filter(|&id| !g.player(id).removed) else {
                error(g, src, Text::literal("Expected one online player or @s."));
                return;
            };
            if g.dimension_of(player) != Dimension::Overworld {
                error(
                    g,
                    src,
                    Text::literal("The selected player is not in the Overworld."),
                );
                return;
            }
            let origin = match src {
                Source::Player(id) => g.player(id).pos,
                Source::Console => {
                    let pos = g.world_for(Dimension::Overworld).spawn;
                    [f64::from(pos.x) + 0.5, f64::from(pos.y), f64::from(pos.z) + 0.5]
                }
            };
            let Some(pos) = command_block_position(raw, origin) else {
                error(
                    g,
                    src,
                    Text::literal("Expected three integer or ~ block coordinates."),
                );
                return;
            };
            match g.set_personal_spawn(player, pos, rotation) {
                Ok(()) => reply(g, src, Text::literal("Personal spawn updated for this session.")),
                Err(reason) => error(g, src, Text::literal(reason)),
            }
        }
        "setworldspawn" => {
            if matches!(src, Source::Player(id) if g.dimension_of(id) != Dimension::Overworld) {
                error(
                    g,
                    src,
                    Text::literal("World spawn can only be set in the Overworld."),
                );
                return;
            }
            let (raw, yaw, pitch) = match args.as_slice() {
                [] => (["~"; 3], None, None),
                [x, y, z] => ([*x, *y, *z], None, None),
                [x, y, z, yaw] | [x, y, z, yaw, _] => {
                    let Some(yaw) = world_spawn_yaw(yaw) else {
                        error(
                            g,
                            src,
                            Text::literal("Expected an absolute spawn yaw between -180 and 180."),
                        );
                        return;
                    };
                    let pitch = if let Some(raw) = args.get(4) {
                        let Some(pitch) = world_spawn_pitch(raw) else {
                            error(
                                g,
                                src,
                                Text::literal("Expected an absolute spawn pitch between -90 and 90."),
                            );
                            return;
                        };
                        Some(pitch)
                    } else {
                        None
                    };
                    ([*x, *y, *z], Some(yaw), pitch)
                }
                _ => {
                    error(g, src, Text::literal(cmd.usage));
                    return;
                }
            };
            let origin = match src {
                Source::Player(id) => g.player(id).pos,
                Source::Console => {
                    let Some(world) = &g.worlds[Dimension::Overworld as usize] else {
                        error(g, src, Text::literal("The Overworld is not available."));
                        return;
                    };
                    let pos = world.info.spawn;
                    [f64::from(pos.x) + 0.5, f64::from(pos.y), f64::from(pos.z) + 0.5]
                }
            };
            let Some(pos) = command_block_position(raw, origin) else {
                error(
                    g,
                    src,
                    Text::literal("Expected three integer or ~ block coordinates."),
                );
                return;
            };
            match g.set_overworld_spawn(pos, yaw, pitch) {
                Ok(changed) => reply(
                    g,
                    src,
                    Text::literal(if changed {
                        "World spawn updated."
                    } else {
                        "World spawn unchanged."
                    }),
                ),
                Err(reason) => error(g, src, Text::literal(reason)),
            }
        }
        "weather" => weather_command(g, src, &args),
        "kill" => kill_command(g, src, &args),
        "clear" => clear_command(g, src, &args),
        "give" => give_command(g, src, &args),
        "clone" => clone_command(g, src, &args),
        "data" => data_command(g, src, &args),
        "execute" => match args.get(1).copied() {
            Some("biome") => execute_biome(g, src, &args),
            Some("blocks") => execute_blocks(g, src, &args),
            Some("data") => execute_data(g, src, &args),
            Some("dimension") => execute_dimension(g, src, &args),
            Some("entity") => execute_online_player(g, src, &args),
            Some("items") => execute_items(g, src, &args),
            Some("loaded") => execute_loaded(g, src, &args),
            Some("score") => execute_score(g, src, &args),
            _ => execute_block(g, src, &args),
        },
        "fill" => fill_command(g, src, &args),
        "setblock" => setblock_command(g, src, &args),
        "tag" => tag_command(g, src, &args),
        "team" => team_command(g, src, &args, rest),
        "scoreboard" => scoreboard_command(g, src, &args, rest),
        "trigger" => trigger_command(g, src, &args),
        "bossbar" => bossbar_command(g, src, &args, rest),
        "particle" if !args.is_empty() => particle_command(g, src, args[0], &args[1..]),
        "playsound" if args.len() >= 3 => play_sound_command(g, src, args[0], args[1], args[2], &args[3..]),
        "stopsound" if !args.is_empty() => {
            let Some((category, sound)) = parse_stop_sound(&args[1..]) else {
                error(
                    g,
                    src,
                    Text::literal("Expected a sound category or * with a sound identifier."),
                );
                return;
            };
            let packet = morecore_protocol::packets::play::StopSound {
                category,
                sound: sound.as_ref(),
            };
            let recipient = match (args[0], src) {
                ("@a", _) => {
                    if g.players().next().is_none() {
                        error(g, src, tr("argument.entity.notfound.player", Vec::new()));
                        return;
                    }
                    g.broadcast(&packet);
                    reply(g, src, stopsound_feedback(category, sound.as_ref()));
                    return;
                }
                ("@s", Source::Player(id)) => Some(id),
                ("@s", Source::Console) => None,
                (name, _) if !name.starts_with('@') => g.find_player(name),
                _ => None,
            };
            if let Some(id) = recipient {
                g.player_mut(id).conn.send(&packet);
                reply(g, src, stopsound_feedback(category, sound.as_ref()));
            } else {
                error(g, src, tr("argument.entity.notfound.player", Vec::new()));
            }
        }
        "tellraw" if args.len() >= 2 => {
            let target = args[0];
            let message = rest[target.len()..].trim();
            let Some(text) = parse_tellraw(message) else {
                error(g, src, Text::literal("Expected a supported JSON text component."));
                return;
            };
            let recipient = match (target, src) {
                ("@a", _) => {
                    g.broadcast(&morecore_protocol::packets::play::SystemChat {
                        content: text,
                        overlay: false,
                    });
                    return;
                }
                ("@s", Source::Player(id)) => Some(id),
                ("@s", Source::Console) => None,
                (name, _) if !name.starts_with('@') => g.find_player(name),
                _ => None,
            };
            if let Some(id) = recipient {
                g.send_message(id, text);
            } else {
                error(g, src, tr("argument.entity.notfound.player", Vec::new()));
            }
        }
        "msg" if args.len() >= 2 => {
            let Some(t) = g.find_player(args[0]) else {
                error(g, src, tr("argument.entity.notfound.player", Vec::new()));
                return;
            };
            let message = rest[args[0].len()..].trim();
            let from = Text::literal(source_name(g, src));
            let to = Text::literal(g.player(t).profile.name.clone());
            let incoming = tr(
                "commands.message.display.incoming",
                vec![from, Text::literal(message)],
            )
            .color(NamedColor::Gray)
            .italic(true);
            g.send_message(t, incoming);
            let outgoing = tr(
                "commands.message.display.outgoing",
                vec![to, Text::literal(message)],
            )
            .color(NamedColor::Gray)
            .italic(true);
            reply(g, src, outgoing);
        }
        "defaultgamemode" => {
            let [raw @ ("survival" | "creative" | "adventure" | "spectator")] = args.as_slice() else {
                error(g, src, Text::literal(cmd.usage));
                return;
            };
            if g.config.persistent_world || g.config.pregen_only || g.config.hardcore {
                error(
                    g,
                    src,
                    Text::literal("Changing default game mode requires a volatile non-hardcore world."),
                );
                return;
            }
            let mode = GameMode::from_name(raw).expect("known game mode literal");
            g.join_game_mode = mode;
            reply(
                g,
                src,
                tr(
                    "commands.defaultgamemode.success",
                    vec![tr(&format!("gameMode.{}", mode.name()), Vec::new())],
                ),
            );
        }
        "gamemode" if !args.is_empty() => {
            let Some(mode) = GameMode::from_name(args[0]) else {
                error(g, src, Text::literal(format!("Unknown game mode: {}", args[0])));
                return;
            };
            let Some(target_name) = game_mode_target_name(&args) else {
                error(g, src, Text::literal("Usage: /gamemode <mode> [player]"));
                return;
            };
            let target = exact_player_target(g, src, target_name);
            let Some(t) = target else {
                error(g, src, tr("argument.entity.notfound.player", Vec::new()));
                return;
            };
            set_game_mode(g, t, mode);
            let mode_text = tr(&format!("gameMode.{}", mode.name()), Vec::new());
            if src == Source::Player(t) {
                reply(g, src, tr("commands.gamemode.success.self", vec![mode_text]));
            } else {
                let name = Text::literal(g.player(t).profile.name.clone());
                reply(
                    g,
                    src,
                    tr("commands.gamemode.success.other", vec![name, mode_text]),
                );
            }
        }
        "rotate" => rotate_command(g, src, &args),
        "tp" => teleport_command(g, src, &args, stamp),
        "seed" if args.is_empty() => {
            let dimension = match src {
                Source::Console => console_origin_dimension(g),
                Source::Player(player) => g.dimension_of(player),
            };
            if let Some(seed) = g.world_seed(dimension) {
                reply(g, src, seed_success(seed, matches!(src, Source::Player(_))));
            } else {
                error(g, src, Text::literal("World seed is not available."));
            }
        }
        "experience" => {
            let change = match args.as_slice() {
                [action @ ("add" | "set"), target, amount]
                | [action @ ("add" | "set"), target, amount, "points"] => {
                    Some((*action, target, amount, false))
                }
                [action @ ("add" | "set"), target, amount, "levels"] => Some((*action, target, amount, true)),
                _ => None,
            };
            if let Some((action, target, amount, levels)) = change {
                if g.config.persistent_world || g.config.pregen_only {
                    error(
                        g,
                        src,
                        Text::literal(if action == "set" {
                            "Experience changes require a volatile world."
                        } else {
                            "Experience awards require a volatile world."
                        }),
                    );
                    return;
                }
                let Ok(amount) = amount.parse::<i32>() else {
                    let message = if action == "set" {
                        "Expected a nonnegative experience amount."
                    } else if levels {
                        "Expected 1–64 experience levels (positive or negative)."
                    } else {
                        "Expected 1–64 experience points (positive or negative)."
                    };
                    error(g, src, Text::literal(message));
                    return;
                };
                let Some(id) = exact_player_target(g, src, target).filter(|&id| !g.player(id).removed) else {
                    error(g, src, tr("argument.entity.notfound.player", Vec::new()));
                    return;
                };
                let selected = g.player_mut(id);
                let update = if action == "set" {
                    if levels {
                        selected.experience.set_level(amount)
                    } else {
                        selected.experience.set_points(amount)
                    }
                } else if levels {
                    selected.experience.add_levels(amount)
                } else {
                    selected.experience.add_points(amount)
                };
                match update {
                    Ok(update) => {
                        selected.conn.send(&update);
                        let name = selected.name().to_owned();
                        reply(
                            g,
                            src,
                            tr(
                                match (action, levels) {
                                    ("set", true) => "commands.experience.set.levels.success.single",
                                    ("set", false) => "commands.experience.set.points.success.single",
                                    (_, true) => "commands.experience.add.levels.success.single",
                                    (_, false) => "commands.experience.add.points.success.single",
                                },
                                vec![Text::literal(amount.to_string()), Text::literal(name)],
                            ),
                        );
                    }
                    Err(reason) => error(g, src, Text::literal(reason)),
                }
                return;
            }
            let ["query", target, kind @ ("points" | "levels")] = args.as_slice() else {
                error(g, src, Text::literal(cmd.usage));
                return;
            };
            let Some(id) = exact_player_target(g, src, target).filter(|&id| !g.player(id).removed) else {
                error(g, src, tr("argument.entity.notfound.player", Vec::new()));
                return;
            };
            let player = g.player(id);
            let (key, value) = match *kind {
                "points" => (
                    "commands.experience.query.points",
                    player.experience.query_points(),
                ),
                _ => (
                    "commands.experience.query.levels",
                    player.experience.query_level(),
                ),
            };
            reply(
                g,
                src,
                tr(
                    key,
                    vec![Text::literal(player.name()), Text::literal(value.to_string())],
                ),
            );
        }
        "difficulty" if args.is_empty() => reply(g, src, difficulty_query(g.difficulty)),
        "difficulty" if args.len() == 1 => {
            let Some(difficulty) = DIFFICULTIES.iter().position(|name| *name == args[0]) else {
                error(g, src, Text::literal("Expected peaceful, easy, normal, or hard."));
                return;
            };
            if g.config.persistent_world || g.config.pregen_only || g.config.hardcore {
                error(
                    g,
                    src,
                    Text::literal("Live difficulty changes require a volatile non-hardcore world."),
                );
                return;
            }
            let difficulty = difficulty as u8;
            let name = difficulty_name(difficulty);
            if g.difficulty == difficulty {
                error(g, src, tr("commands.difficulty.failure", vec![name]));
                return;
            }
            g.difficulty = difficulty;
            g.broadcast(&morecore_protocol::packets::play::ChangeDifficulty {
                difficulty,
                locked: false,
            });
            reply(g, src, tr("commands.difficulty.success", vec![name]));
        }
        "worldborder" if args.as_slice() == ["warning"] => read_border_warning(g, src, None),
        "worldborder" if matches!(args.as_slice(), ["warning", _]) => {
            read_border_warning(g, src, Some(args[1]));
        }
        "worldborder" if matches!(args.as_slice(), ["warning", _, _]) => {
            border_warning_command(g, src, args[1], args[2]);
        }
        "worldborder" if args.as_slice() == ["get"] => {
            // Every dimension initializes the same static border at join and dimension changes.
            // Report the diameter clients actually receive, not optional imported NBT metadata.
            let diameter = InitializeWorldBorder::DEFAULT.new_diameter;
            reply(
                g,
                src,
                tr(
                    "commands.worldborder.get",
                    vec![Text::literal(format!("{diameter:.0}"))],
                ),
            );
        }
        "time" if args.len() == 2 => {
            let dimension = match src {
                Source::Console => g.config.dimension,
                Source::Player(player) => g.dimension_of(player),
            };
            if args[0] == "query" {
                let world = g.world_for(dimension);
                match query_time(args[1], world.day_time, world.age) {
                    Some(value) => reply(
                        g,
                        src,
                        tr("commands.time.query", vec![Text::literal(value.to_string())]),
                    ),
                    None => error(g, src, Text::literal(cmd.usage)),
                }
                return;
            }
            let is_add = match args[0] {
                "set" => false,
                "add" => true,
                _ => {
                    error(g, src, Text::literal(cmd.usage));
                    return;
                }
            };
            let Some(value) = clock_time(args[1], !is_add) else {
                error(
                    g,
                    src,
                    Text::literal(if is_add {
                        "Expected a nonnegative duration in ticks, t, s, or d."
                    } else {
                        "Expected day/noon/night/midnight or a nonnegative duration in ticks, t, s, or d."
                    }),
                );
                return;
            };
            let shown = displayed_day_time(g.set_time(dimension, is_add, value));
            reply(
                g,
                src,
                tr("commands.time.set", vec![Text::literal(shown.to_string())]),
            );
        }
        "kick" if !args.is_empty() => {
            let Some(t) = exact_player_target(g, src, args[0]) else {
                error(g, src, tr("argument.entity.notfound.player", Vec::new()));
                return;
            };
            let reason_text = rest[args[0].len()..].trim();
            let reason = if reason_text.is_empty() {
                tr("multiplayer.disconnect.kicked", Vec::new())
            } else {
                Text::literal(reason_text)
            };
            let name = Text::literal(g.player(t).profile.name.clone());
            let shown = reason.clone();
            // Reply first if the target is the source.
            reply(g, src, tr("commands.kick.success", vec![name, shown]));
            g.kick(t, reason);
        }
        "whitelist" | "ban" | "ban-ip" | "pardon" | "pardon-ip" | "banlist" => {
            let result = access_command(g, src, cmd.names[0], &args, rest);
            match result {
                Ok(Some(request)) => {
                    if let Err(message) = g.net.access.queue(src, request) {
                        error(g, src, Text::literal(message));
                    }
                }
                Ok(None) => error(g, src, Text::literal(format!("Usage: {}", cmd.usage))),
                Err(message) => error(g, src, Text::literal(message)),
            }
        }
        "morecore" if args.first() == Some(&"test-vitals") => {
            let Source::Player(player) = src else {
                error(
                    g,
                    src,
                    Text::literal("The vitals fixture requires an in-game operator."),
                );
                return;
            };
            let ["test-vitals", kind, value] = args.as_slice() else {
                error(
                    g,
                    src,
                    Text::literal("Usage: /morecore test-vitals <damage|heal|exhaust> <amount>"),
                );
                return;
            };
            let Ok(value) = value.parse::<f32>() else {
                error(g, src, Text::literal("Invalid vitals amount."));
                return;
            };
            match g.change_test_vitals(player, kind, value) {
                Ok(true) => reply(g, src, Text::literal("Vitals changed.")),
                Ok(false) => reply(g, src, Text::literal("No visible vitals change.")),
                Err(message) => error(g, src, Text::literal(message)),
            }
        }
        "morecore" if args.first() == Some(&"test-gear") => {
            let Source::Player(player) = src else {
                error(
                    g,
                    src,
                    Text::literal("The combat gear fixture requires an in-game operator."),
                );
                return;
            };
            let ["test-gear", name] = args.as_slice() else {
                error(
                    g,
                    src,
                    Text::literal(
                        "Usage: /morecore test-gear <wooden_sword|stone_sword|iron_sword|leather, chainmail, iron or diamond armor piece>",
                    ),
                );
                return;
            };
            let name = name.strip_prefix("minecraft:").unwrap_or(name);
            match g.issue_test_combat_gear(player, name) {
                Ok(()) => reply(g, src, Text::literal("Issued a trusted combat gear fixture.")),
                Err(message) => error(g, src, Text::literal(message)),
            }
        }
        "morecore" if args.first() == Some(&"test-pickaxe") => {
            let Source::Player(player) = src else {
                error(
                    g,
                    src,
                    Text::literal("The pickaxe fixture requires an in-game operator."),
                );
                return;
            };
            let name = match args.as_slice() {
                ["test-pickaxe", name] => name.strip_prefix("minecraft:").unwrap_or(name),
                _ => "",
            };
            if !TEST_PICKAXES.contains(&name) {
                error(
                    g,
                    src,
                    Text::literal("Usage: /morecore test-pickaxe <ordinary pickaxe>"),
                );
                return;
            }
            match g.issue_test_pickaxe(player, name) {
                Ok(()) => reply(
                    g,
                    src,
                    Text::literal("Issued a trusted test pickaxe into the selected slot."),
                ),
                Err(message) => error(g, src, Text::literal(message)),
            }
        }
        "morecore" if args.first() == Some(&"test-hoe") => {
            let Source::Player(player) = src else {
                error(
                    g,
                    src,
                    Text::literal("The hoe fixture requires an in-game operator."),
                );
                return;
            };
            let name = match args.as_slice() {
                ["test-hoe", name] => name.strip_prefix("minecraft:").unwrap_or(name),
                _ => "",
            };
            if !TEST_HOES.contains(&name) {
                error(g, src, Text::literal("Usage: /morecore test-hoe <ordinary hoe>"));
                return;
            }
            match g.issue_test_hoe(player, name) {
                Ok(()) => reply(
                    g,
                    src,
                    Text::literal("Issued a trusted test hoe into the selected slot."),
                ),
                Err(message) => error(g, src, Text::literal(message)),
            }
        }
        "morecore" if args.first() == Some(&"test-stand") => {
            let Source::Player(player) = src else {
                error(
                    g,
                    src,
                    Text::literal("The armor stand fixture requires an in-game operator."),
                );
                return;
            };
            match args.as_slice() {
                ["test-stand", "spawn"] => match g.spawn_test_stand(player) {
                    Ok(id) => reply(g, src, Text::literal(format!("Spawned static armor stand {id}."))),
                    Err(message) => error(g, src, Text::literal(message)),
                },
                [
                    "test-stand",
                    part @ ("arms" | "baseplate"),
                    value @ ("on" | "off"),
                ] => {
                    let enabled = *value == "on";
                    if g.set_test_stand_flag(player, *part == "arms", enabled) {
                        reply(
                            g,
                            src,
                            Text::literal(match (*part, enabled) {
                                ("arms", true) => "Your static armor stand now shows its arms.",
                                ("arms", false) => "Your static armor stand now hides its arms.",
                                (_, true) => "Your static armor stand now shows its base plate.",
                                (_, false) => "Your static armor stand now hides its base plate.",
                            }),
                        );
                    } else {
                        error(g, src, Text::literal("No static armor stand belongs to you."));
                    }
                }
                ["test-stand", "remove"] if g.remove_test_stand(player) => {
                    reply(g, src, Text::literal("Removed your static armor stand."));
                }
                ["test-stand", "remove"] => {
                    error(g, src, Text::literal("No static armor stand belongs to you."))
                }
                _ => error(
                    g,
                    src,
                    Text::literal("Usage: /morecore test-stand <spawn|remove|arms on|off|baseplate on|off>"),
                ),
            }
        }
        "morecore" if args.first() == Some(&"test-regional-chicken") => match (src, args.as_slice()) {
            (Source::Player(player), ["test-regional-chicken", "spawn"]) => {
                match g.spawn_regional_chicken(player) {
                    Ok(id) => reply(
                        g,
                        src,
                        Text::literal(format!("Spawned stationary regional chicken {id}.")),
                    ),
                    Err(message) => error(g, src, Text::literal(message)),
                }
            }
            (Source::Player(player), ["test-regional-chicken", "remove", wire]) => {
                match wire.parse::<i32>().ok().filter(|id| *id > 0) {
                    Some(id) => match g.remove_regional_chicken(player, id) {
                        Ok(()) => reply(
                            g,
                            src,
                            Text::literal(format!("Removed stationary regional chicken {id}.")),
                        ),
                        Err(message) => error(g, src, Text::literal(message)),
                    },
                    None => error(g, src, Text::literal("Expected a positive regional chicken ID.")),
                }
            }
            (Source::Player(player), ["test-regional-chicken", "approach", wire]) => {
                match wire.parse::<i32>().ok().filter(|id| *id > 0) {
                    Some(id) => match g.approach_regional_chicken(player, id) {
                        Ok(()) => reply(
                            g,
                            src,
                            Text::literal("Queued one regional chicken approach step."),
                        ),
                        Err(message) => error(g, src, Text::literal(message)),
                    },
                    None => error(g, src, Text::literal("Expected a positive regional chicken ID.")),
                }
            }
            (_, ["test-regional-chicken", "spawn"] | ["test-regional-chicken", "remove" | "approach", _]) => {
                error(
                    g,
                    src,
                    Text::literal("This command requires an in-game operator."),
                )
            }
            _ => error(
                g,
                src,
                Text::literal("Usage: /morecore test-regional-chicken <spawn|remove ID|approach ID>"),
            ),
        },
        "morecore" if args.first() == Some(&"test-chicken") => match args.as_slice() {
            ["test-chicken", "spawn"] | ["test-chicken", "spawn", "cow"] => {
                let species = if args.last() == Some(&"cow") {
                    super::passive_fixture::Species::Cow
                } else {
                    super::passive_fixture::Species::Chicken
                };
                let Source::Player(player) = src else {
                    error(
                        g,
                        src,
                        Text::literal("Spawning a passive fixture requires an in-game operator."),
                    );
                    return;
                };
                match g.spawn_test_passive(player, species) {
                    Ok(id) => reply(
                        g,
                        src,
                        Text::literal(format!("Spawned passive {} {id}.", species.name())),
                    ),
                    Err(message) => error(g, src, Text::literal(message)),
                }
            }
            [
                "test-chicken",
                "wander",
                toggle @ ("on" | "off" | "avoid" | "climb" | "follow" | "navigate" | "lure" | "tether"),
            ] => match g.set_test_chicken_wandering(toggle) {
                Ok(()) => reply(
                    g,
                    src,
                    Text::literal(format!("Passive chicken wandering: {toggle}.")),
                ),
                Err(message) => error(g, src, Text::literal(message)),
            },
            ["test-chicken", "spar", toggle @ ("on" | "off" | "flee")] => {
                match g.set_test_chicken_sparring(*toggle != "off", *toggle == "flee") {
                    Ok(()) => reply(
                        g,
                        src,
                        Text::literal(format!("Passive chicken sparring: {toggle}.")),
                    ),
                    Err(message) => error(g, src, Text::literal(message)),
                }
            }
            ["test-chicken", "glow", toggle @ ("on" | "off")] => {
                match g.set_test_chicken_glowing(*toggle == "on") {
                    Ok(()) => reply(g, src, Text::literal(format!("Passive chicken glow: {toggle}."))),
                    Err(message) => error(g, src, Text::literal(message)),
                }
            }
            ["test-chicken", "peck", toggle @ ("on" | "off")] => {
                match g.set_test_chicken_pecking(*toggle == "on") {
                    Ok(()) => reply(
                        g,
                        src,
                        Text::literal(format!("Passive chicken pecking: {toggle}.")),
                    ),
                    Err(message) => error(g, src, Text::literal(message)),
                }
            }
            ["test-chicken", "step", raw] => {
                let Some(step) = super::passive_fixture::Step::parse(raw) else {
                    error(g, src, Text::literal("Choose north, south, west or east."));
                    return;
                };
                match g.step_test_chicken(step) {
                    Ok(pos) => reply(
                        g,
                        src,
                        Text::literal(format!(
                            "Passive chicken stepped to {} {} {}.",
                            pos.x, pos.y, pos.z
                        )),
                    ),
                    Err(message) => error(g, src, Text::literal(message)),
                }
            }
            ["test-chicken", "remove"] => {
                if g.remove_test_chicken() {
                    reply(g, src, Text::literal("Removed the passive chicken."));
                } else {
                    error(g, src, Text::literal("No passive chicken exists."));
                }
            }
            _ => error(
                g,
                src,
                Text::literal(
                    "Usage: /morecore test-chicken <spawn [cow]|remove|step north|south|west|east|wander on|off|avoid|climb|follow|navigate|lure|tether|peck on|off|glow on|off|spar on|off|flee>",
                ),
            ),
        },
        "morecore" if args.first() == Some(&"test-item") => {
            let Source::Player(player) = src else {
                error(
                    g,
                    src,
                    Text::literal("The ground-item fixture requires an in-game operator location."),
                );
                return;
            };
            let Some((name, count)) = parse_test_item(&args) else {
                error(
                    g,
                    src,
                    Text::literal("Usage: /morecore test-item <fixture item> [count 1..64]"),
                );
                return;
            };
            match g.spawn_test_item(player, name, count) {
                Ok(message) => reply(g, src, Text::literal(message)),
                Err(message) => error(g, src, Text::literal(message)),
            }
        }
        "morecore" if args.first() == Some(&"dimension") => {
            let Some((dimension, target)) = parse_dimension(&args) else {
                error(
                    g,
                    src,
                    Text::literal("Usage: /morecore dimension <overworld|nether|end> [player]"),
                );
                return;
            };
            let target = match (target, src) {
                (Some(name), _) => {
                    let Some(player) = g.find_player(name) else {
                        error(g, src, tr("argument.entity.notfound.player", Vec::new()));
                        return;
                    };
                    player
                }
                (None, Source::Player(player)) => player,
                (None, Source::Console) => {
                    error(
                        g,
                        src,
                        Text::literal(
                            "Console must specify a player: /morecore dimension <overworld|nether|end> <player>",
                        ),
                    );
                    return;
                }
            };
            match g.change_dimension(target, dimension) {
                Ok(message) => reply(g, src, Text::literal(message)),
                Err(message) => error(g, src, Text::literal(message)),
            }
        }
        "morecore" if args == ["version"] => reply(g, src, version_text()),
        "morecore" if args == ["regions"] => {
            let (total, workers, _) = g.region_stats();
            let mut answer = format!("MoreCore regions: {total}; tick workers: {workers}");
            for (dimension, count, peak_ms) in g.region_summary() {
                let name = match dimension {
                    Dimension::Overworld => "Overworld",
                    Dimension::Nether => "Nether",
                    Dimension::End => "End",
                };
                answer.push_str(&format!(" | {name}: {count}, slowest region {peak_ms:.2} ms"));
            }
            reply(g, src, Text::literal(answer));
        }
        "morecore" if args == ["threads"] => reply(g, src, Text::literal(g.thread_summary())),
        "morecore" if args == ["stats", "queues"] => reply(g, src, Text::literal(g.queue_summary())),
        "morecore" if args == ["stats"] => {
            use morecore_types::ProtocolVersion;
            let (samples, over) = g.stats.window_budget();
            let (lifetime_over, completed) = g.stats.lifetime_budget();
            let (avg, max) = g.stats.mspt();
            let [p50, p95, p99] = g.stats.mspt_percentiles();
            let (chunks, bytes) = g.chunk_stats();
            let mut players = [0usize; ProtocolVersion::ALL.len()];
            for player in g.players() {
                players[player.version.index()] += 1;
            }
            let users = ProtocolVersion::ALL
                .iter()
                .map(|&v| format!("{}={}", v.name(), players[v.index()]))
                .collect::<Vec<_>>()
                .join(", ");
            reply(
                g,
                src,
                Text::literal(format!(
                    "MoreCore stats: {samples} sampled ticks, {over} at or above 50 ms; MSPT avg {avg:.2}, max {max:.2}, p50 {p50:.2}, p95 {p95:.2}, p99 {p99:.2}; {chunks} loaded chunks (~{} KiB terrain); online by protocol: {users}; lifetime tick budget: {lifetime_over}/{completed} at or above 50 ms",
                    bytes / 1024
                )),
            );
        }
        "morecore" if args == ["storage"] => {
            // Game owns all regions here. Count holders, not terrain payloads or disk files.
            let lines: Vec<_> = g
                .worlds
                .iter()
                .flatten()
                .map(|world| {
                    let holders: usize = world.regions.iter().map(|(_, r)| r.chunks.len()).sum();
                    let work = world.storage.as_ref().map_or_else(
                        || "persistence disabled".to_owned(),
                        |(chunks, _)| chunks.work_summary(),
                    );
                    format!("{}: {holders} chunk holders; {work}", world.info.name)
                })
                .collect();
            for line in lines {
                reply(g, src, Text::literal(line));
            }
        }
        "morecore" => {
            let dimension = match src {
                Source::Console => g.config.dimension,
                Source::Player(player) => g.dimension_of(player),
            };
            match parse_pregen(&args) {
                Some(PregenRequest::Start(radius, center)) => {
                    match g.pregen_start(dimension, radius, center) {
                        Ok(message) => reply(g, src, Text::literal(message)),
                        Err(message) => error(g, src, Text::literal(message)),
                    }
                }
                Some(PregenRequest::Status) => {
                    let message = g.pregen_status(dimension);
                    reply(g, src, Text::literal(message));
                }
                Some(PregenRequest::Audit(radius, center)) => match g.pregen_audit(dimension, radius, center)
                {
                    Ok(message) => reply(g, src, Text::literal(message)),
                    Err(message) => error(g, src, Text::literal(message)),
                },
                Some(PregenRequest::Cancel) => {
                    let message = g.pregen_cancel(dimension);
                    reply(g, src, Text::literal(message));
                }
                None => error(g, src, Text::literal(format!("Usage: {}", cmd.usage))),
            }
        }
        "op" | "deop" if args.len() == 1 => {
            let Some(t) = g.find_player(args[0]) else {
                error(g, src, tr("argument.player.unknown", Vec::new()));
                return;
            };
            let level = (cmd.names[0] == "op").then_some(g.config.op_permission_level.clamp(1, 4));
            let (uuid, name) = (g.player(t).profile.uuid, g.player(t).profile.name.clone());
            let command = AccessCommand::SetOperator { uuid, name, level };
            if let Err(message) = g.net.access.queue(src, command) {
                error(g, src, Text::literal(message));
            }
        }
        "save-all" if args.is_empty() => match g.request_save_all(src) {
            Ok(message) => reply(g, src, Text::literal(message)),
            Err(message) => error(g, src, Text::literal(message)),
        },
        "stop" if valid_stop_suffix(rest) => {
            reply(g, src, tr("commands.stop.stopping", Vec::new()));
            g.stopping = true;
        }
        _ => error(g, src, Text::literal(format!("Usage: {}", cmd.usage))),
    }
}

/// The native stop command has no argument node; reject every non-whitespace suffix
/// even when a client or the console sends text without using the command tree.
fn valid_stop_suffix(suffix: &str) -> bool {
    suffix.trim().is_empty()
}

fn set_game_mode(g: &mut Game, t: PlayerId, mode: GameMode) {
    let experimental_vitals = g.config.experimental_vitals;
    let p = g.player_mut(t);
    if p.game_mode == mode {
        return;
    }
    p.cancel_mining();
    p.fall.reset();
    p.cancel_eating();
    p.regen.reset();
    p.game_mode = mode;
    if experimental_vitals {
        p.clear_disallowed_sprint();
    }
    p.conn.send(&GameEvent {
        event: game_event::CHANGE_GAME_MODE,
        value: f32::from(mode.id()),
    });
    p.conn.send(&PlayerAbilities {
        flags: p.ability_flags(),
        flying_speed: 0.05,
        walking_speed: 0.1,
    });
    let entry = info_entry(p);
    g.broadcast(&PlayerInfoUpdate {
        actions: player_info::UPDATE_GAME_MODE,
        entries: vec![entry],
    });
}

fn parse_coord(s: &str, current: f64) -> Option<f64> {
    let (relative, num) = match s.strip_prefix('~') {
        Some(rest) => (true, rest),
        None => (false, s),
    };
    let value = if relative && num.is_empty() {
        0.0
    } else {
        if !num
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'.' | b'-'))
        {
            return None;
        }
        num.parse::<f64>().ok()?
    };
    let value = if relative { current + value } else { value };
    value.is_finite().then_some(value)
}

type PersonalSpawnArguments<'a> = (&'a str, [&'a str; 3], [f32; 2]);

fn personal_spawn_arguments<'a>(
    args: &[&'a str],
    implicit_self: bool,
) -> Result<PersonalSpawnArguments<'a>, Option<&'static str>> {
    match args {
        [] if implicit_self => Ok(("@s", ["~"; 3], [0.0, 0.0])),
        [target] => Ok((target, ["~"; 3], [0.0, 0.0])),
        [target, x, y, z] => Ok((target, [x, y, z], [0.0, 0.0])),
        [target, x, y, z, yaw] | [target, x, y, z, yaw, _] => {
            let yaw =
                world_spawn_yaw(yaw).ok_or(Some("Expected an absolute spawn yaw between -180 and 180."))?;
            let pitch = if let Some(raw) = args.get(5) {
                world_spawn_pitch(raw).ok_or(Some("Expected an absolute spawn pitch between -90 and 90."))?
            } else {
                0.0
            };
            Ok((target, [x, y, z], [yaw, pitch]))
        }
        _ => Err(None),
    }
}

fn world_spawn_yaw(raw: &str) -> Option<f32> {
    bounded_spawn_angle(raw, 180.0)
}

fn world_spawn_pitch(raw: &str) -> Option<f32> {
    bounded_spawn_angle(raw, 90.0)
}

fn bounded_spawn_angle(raw: &str, limit: f64) -> Option<f32> {
    if !raw
        .bytes()
        .all(|c| c.is_ascii_digit() || matches!(c, b'.' | b'-'))
    {
        return None;
    }
    let yaw: f64 = raw.parse().ok()?;
    (-limit..=limit).contains(&yaw).then_some(yaw as f32)
}

fn teleport_rotation(raw: [&str; 2], yaw: f32, pitch: f32) -> Option<(f32, f32)> {
    let wrap = |value: f64| {
        let positive = value.rem_euclid(360.0);
        if positive >= 180.0 {
            positive - 360.0
        } else {
            positive
        }
    };
    let yaw = wrap(parse_coord(raw[0], f64::from(yaw))?);
    let pitch = wrap(parse_coord(raw[1], f64::from(pitch))?).clamp(-90.0, 90.0);
    Some((yaw as f32, pitch as f32))
}

fn rotate_facing_coordinates(raw: [&str; 3], origin: [f64; 3]) -> Result<[f64; 3], &'static str> {
    let mut pos = teleport_coordinates(raw, origin).map_err(|message| {
        if message == "Invalid coordinates" {
            "Invalid facing coordinates; use decimal or ~ relative positions."
        } else {
            message
        }
    })?;
    // Mojang's Vec3 argument centers whole absolute X/Z, but never Y or relative coordinates.
    for i in [0, 2] {
        if !raw[i].starts_with('~') && !raw[i].contains('.') {
            pos[i] += 0.5;
        }
    }
    Ok(pos)
}

fn facing_coordinate_basis(
    raw: [&str; 3],
    origin: [f64; 3],
    rotation: (f32, f32),
) -> Result<[f64; 3], &'static str> {
    if raw.iter().any(|axis| axis.starts_with('^')) {
        teleport_coordinate_basis(raw, origin, rotation)
    } else {
        rotate_facing_coordinates(raw, origin)
    }
}

fn rotate_facing_pose(
    raw: [&str; 3],
    origin: [f64; 3],
    rotation: (f32, f32),
    feet: [f64; 3],
) -> Result<(f32, f32), &'static str> {
    let point = facing_coordinate_basis(raw, origin, rotation)?;
    Ok(rotate_facing_angles(feet, point))
}

fn rotate_facing_angles(feet: [f64; 3], destination: [f64; 3]) -> (f32, f32) {
    let dx = destination[0] - feet[0];
    let dy = destination[1] - feet[1];
    let dz = destination[2] - feet[2];
    let yaw = dz.atan2(dx).to_degrees() - 90.0;
    let yaw = (yaw + 180.0).rem_euclid(360.0) - 180.0;
    let pitch = -dy.atan2(dx.hypot(dz)).to_degrees();
    (yaw as f32, pitch as f32)
}

fn facing_entity(
    g: &Game,
    src: Source,
    actor: PlayerId,
    target: &str,
    anchor: Option<&str>,
) -> Result<(PlayerId, LookAtEntity), &'static str> {
    let anchor = match anchor {
        None | Some("feet") => LookAnchor::Feet,
        Some("eyes") => LookAnchor::Eyes,
        _ => return Err("Expected facing entity anchor feet or eyes."),
    };
    let id = exact_player_target(g, src, target).ok_or("Expected one online player or @s to face.")?;
    if g.dimension_of(actor) != g.dimension_of(id) {
        return Err("The player to face must be in the same dimension as the target.");
    }
    let watched = g.player(id);
    if watched.removed
        || watched.dimension_switch_pending
        || watched.awaiting_teleport.is_some()
        || !watched.vitals.is_alive()
    {
        return Err("The player to face is not ready.");
    }
    let mut fallback_pos = watched.pos;
    if anchor == LookAnchor::Eyes {
        fallback_pos[1] += super::interact::eye_height(watched);
    }
    Ok((
        id,
        LookAtEntity {
            from: LookAnchor::Feet,
            target_id: watched.entity_id,
            target: anchor,
            fallback_pos,
        },
    ))
}

fn rotate_command(g: &mut Game, src: Source, args: &[&str]) {
    let [target, rest @ ..] = args else {
        error(
            g,
            src,
            Text::literal(
                "Expected /rotate <online player|@s> <yaw pitch|facing x y z|facing entity player [feet|eyes]>.",
            ),
        );
        return;
    };
    let Some(id) = exact_player_target(g, src, target).filter(|&id| !g.player(id).removed) else {
        error(g, src, Text::literal("Expected one online player or @s."));
        return;
    };
    let mut look = None;
    let (yaw, pitch) = match rest {
        [yaw, pitch] => {
            let (source_yaw, source_pitch) = match src {
                Source::Player(source) => (g.player(source).yaw, g.player(source).pitch),
                Source::Console => (0.0, 0.0),
            };
            let Some(rotation) = teleport_rotation([yaw, pitch], source_yaw, source_pitch) else {
                error(g, src, Text::literal("Invalid yaw or pitch."));
                return;
            };
            rotation
        }
        ["facing", "entity", watched] | ["facing", "entity", watched, _] => {
            let packet = match facing_entity(g, src, id, watched, rest.get(3).copied()) {
                Ok((_, packet)) => packet,
                Err(reason) => {
                    error(g, src, Text::literal(reason));
                    return;
                }
            };
            look = Some(packet);
            rotate_facing_angles(g.player(id).pos, packet.fallback_pos)
        }
        ["facing", x, y, z] => {
            let (dimension, pos) = command_source_position(g, src);
            if dimension != g.dimension_of(id) {
                error(
                    g,
                    src,
                    Text::literal("Facing coordinates must be in the target's dimension."),
                );
                return;
            }
            let rotation = match src {
                Source::Player(source) => (g.player(source).yaw, g.player(source).pitch),
                Source::Console => (0.0, 0.0),
            };
            match rotate_facing_pose([x, y, z], pos, rotation, g.player(id).pos) {
                Ok(angles) => angles,
                Err(reason) => {
                    error(g, src, Text::literal(reason));
                    return;
                }
            }
        }
        _ => {
            error(
                g,
                src,
                Text::literal(
                    "Expected /rotate <online player|@s> <yaw pitch|facing x y z|facing entity player [feet|eyes]>.",
                ),
            );
            return;
        }
    };
    let player = g.player_mut(id);
    if !player.version.has_configuration_state() {
        error(
            g,
            src,
            Text::literal("Camera-only rotation requires a modern target (1.21+)."),
        );
        return;
    }
    if player.awaiting_teleport.is_some() || player.dimension_switch_pending || !player.vitals.is_alive() {
        error(g, src, Text::literal("The target is not ready to rotate."));
        return;
    }
    // Normal tracking notices the new angles without moving the player, closing containers,
    // resending chunks, or cancelling mining/eating.
    player.yaw = yaw;
    player.pitch = pitch;
    if let Some(packet) = look {
        player.conn.send(&packet);
    } else {
        player.conn.send(&SetPlayerRotation { yaw, pitch });
    }
    let name = Text::literal(player.profile.name.clone());
    reply(g, src, tr("commands.rotate.success", vec![name]));
}

fn teleport_coordinates(raw: [&str; 3], origin: [f64; 3]) -> Result<[f64; 3], &'static str> {
    let [x, y, z] = raw;
    let [ox, oy, oz] = origin;
    let Some(pos) = parse_coord(x, ox)
        .zip(parse_coord(y, oy))
        .zip(parse_coord(z, oz))
        .map(|((x, y), z)| [x, y, z])
    else {
        return Err("Invalid coordinates");
    };
    if pos[0].abs() >= 3.0e7 || pos[2].abs() >= 3.0e7 || pos[1].abs() >= 2.0e7 {
        return Err("Coordinates outside the world");
    }
    Ok(pos)
}

/// A complete caret triple is anchored at the source's feet and rotation.
fn teleport_coordinate_basis(
    raw: [&str; 3],
    origin: [f64; 3],
    rotation: (f32, f32),
) -> Result<[f64; 3], &'static str> {
    if !raw.iter().any(|axis| axis.starts_with('^')) {
        return teleport_coordinates(raw, origin);
    }
    let local = |axis: &str| {
        let value = axis.strip_prefix('^')?;
        if value.is_empty() {
            return Some(0.0);
        }
        if !value
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'.' | b'-'))
        {
            return None;
        }
        value.parse::<f64>().ok().filter(|value| value.is_finite())
    };
    let [Some(left), Some(up), Some(forward)] = raw.map(local) else {
        return Err("Expected three local ^ coordinates without mixing coordinate types.");
    };
    let (sin_yaw, cos_yaw) = f64::from(rotation.0).to_radians().sin_cos();
    let (sin_pitch, cos_pitch) = f64::from(rotation.1).to_radians().sin_cos();
    let along_view = up * sin_pitch + forward * cos_pitch;
    let pos = [
        origin[0] + left * cos_yaw - along_view * sin_yaw,
        origin[1] + up * cos_pitch - forward * sin_pitch,
        origin[2] + left * sin_yaw + along_view * cos_yaw,
    ];
    if pos.iter().any(|axis| !axis.is_finite())
        || pos[0].abs() >= 3.0e7
        || pos[2].abs() >= 3.0e7
        || pos[1].abs() >= 2.0e7
    {
        return Err("Coordinates outside the world");
    }
    Ok(pos)
}

// An explicit rotation is evaluated at the command source, as are `~` positions.
// Without a rotation the target's orientation is left alone.
fn teleport_destination_rotation(
    raw: Option<[&str; 2]>,
    source: (f32, f32),
    previous: (f32, f32),
) -> Result<(f32, f32), &'static str> {
    match raw {
        Some(axes) => teleport_rotation(axes, source.0, source.1).ok_or("Invalid yaw or pitch."),
        None => Ok(previous),
    }
}

/// Both positions resolve at the command source, but the new angles start
/// at the teleported target's new feet, the vanilla default anchor.
fn teleport_facing_pose(
    destination: [&str; 3],
    facing: [&str; 3],
    origin: [f64; 3],
    source: (f32, f32),
) -> Result<([f64; 3], (f32, f32)), &'static str> {
    let pos =
        facing_coordinate_basis(destination, origin, source).map_err(|_| "Invalid teleport destination.")?;
    Ok((pos, rotate_facing_pose(facing, origin, source, pos)?))
}

enum TeleportFacing<'a> {
    Point([&'a str; 3]),
    Entity {
        watched: &'a str,
        anchor: Option<&'a str>,
    },
}

fn parse_teleport_facing<'a>(args: &[&'a str]) -> Option<TeleportFacing<'a>> {
    match *args {
        [_, _, _, _, "facing", "entity", watched] | [_, _, _, _, "facing", "entity", watched, _] => {
            Some(TeleportFacing::Entity {
                watched,
                anchor: args.get(7).copied(),
            })
        }
        [_, _, _, _, "facing", x, y, z] => Some(TeleportFacing::Point([x, y, z])),
        _ => None,
    }
}

fn teleport_facing_entity_pose(
    g: &Game,
    src: Source,
    actor: PlayerId,
    pos: [f64; 3],
    watched: &str,
    anchor: Option<&str>,
) -> Result<([f64; 3], (f32, f32)), &'static str> {
    let (id, packet) = facing_entity(g, src, actor, watched, anchor)?;
    let look = if id == actor {
        // Vanilla's look-at runs after moving: one's own anchor moves with the player.
        let mut own = pos;
        if packet.target == LookAnchor::Eyes {
            own[1] += super::interact::eye_height(g.player(actor));
        }
        own
    } else {
        packet.fallback_pos
    };
    Ok((pos, rotate_facing_angles(pos, look)))
}

/// Entity destinations resolve independently; the implicit mover and @s share
/// the actual issuing player, never a fallback for console or plural selectors.
fn named_teleport_players<T: Copy>(
    args: &[&str],
    actor: Option<T>,
    mut find: impl FnMut(&str) -> Option<T>,
) -> Option<(T, T)> {
    let mut resolve = |target: &str| match target {
        "@s" => actor,
        name if !name.starts_with('@') => find(name),
        _ => None,
    };
    match args {
        [to] => Some((actor?, resolve(to)?)),
        [who, to] => Some((resolve(who)?, resolve(to)?)),
        _ => None,
    }
}

fn coordinate_teleport_target(target: &str) -> bool {
    target == "@s" || (!target.starts_with(['@', '~', '^']) && is_valid_name(target))
}

fn teleport_command(
    g: &mut Game,
    src: Source,
    args: &[&str],
    stamp: &mut Option<super::command_timing::Stamp>,
) {
    let not_found = |g: &mut Game| error(g, src, tr("argument.entity.notfound.player", Vec::new()));
    let facing = parse_teleport_facing(args);
    match args {
        [x, y, z]
        | [x, y, z, _, _]
        | [_, x, y, z]
        | [_, x, y, z, _, _]
        | [_, x, y, z, "facing", "entity", _]
        | [_, x, y, z, "facing", _, _, _] => {
            let (i, origin) = if matches!(args.len(), 4 | 6) || facing.is_some() {
                let target = args[0];
                if !coordinate_teleport_target(target) {
                    error(
                        g,
                        src,
                        Text::literal(if facing.is_some() {
                            "Expected one online player or @s for teleport with facing."
                        } else {
                            "Usage: /tp <player|@s> <x y z> [yaw pitch]"
                        }),
                    );
                    return;
                }
                let Some(i) = exact_player_target(g, src, target).filter(|&id| !g.player(id).removed) else {
                    not_found(g);
                    return;
                };
                let (dimension, origin) = command_source_position(g, src);
                if dimension != g.dimension_of(i) {
                    error(
                        g,
                        src,
                        Text::literal("Coordinate teleport to another dimension is not supported."),
                    );
                    return;
                }
                (i, origin)
            } else {
                let Source::Player(i) = src else {
                    error(
                        g,
                        src,
                        Text::literal("Console must name a player to teleport to coordinates."),
                    );
                    return;
                };
                (i, g.player(i).pos)
            };
            let source = match src {
                Source::Player(source) => (g.player(source).yaw, g.player(source).pitch),
                Source::Console => (0.0, 0.0),
            };
            let (pos, rotation) = if let Some(look) = facing {
                let pose = match look {
                    TeleportFacing::Point(point) => teleport_facing_pose([x, y, z], point, origin, source),
                    TeleportFacing::Entity { watched, anchor } => {
                        facing_coordinate_basis([x, y, z], origin, source)
                            .map_err(|_| "Invalid teleport destination.")
                            .and_then(|pos| teleport_facing_entity_pose(g, src, i, pos, watched, anchor))
                    }
                };
                match pose {
                    Ok((pos, rotation)) => (pos, Some(rotation)),
                    Err(reason) => {
                        error(g, src, Text::literal(reason));
                        return;
                    }
                }
            } else {
                match teleport_coordinate_basis([x, y, z], origin, source) {
                    Ok(pos) => (pos, None),
                    Err(reason) => {
                        error(g, src, Text::literal(reason));
                        return;
                    }
                }
            };
            let previous = (g.player(i).yaw, g.player(i).pitch);
            let raw_rotation = match *args {
                [_, _, _, yaw, pitch] | [_, _, _, _, yaw, pitch] => Some([yaw, pitch]),
                _ => None,
            };
            let (yaw, pitch) = match rotation
                .map(Ok)
                .unwrap_or_else(|| teleport_destination_rotation(raw_rotation, source, previous))
            {
                Ok(rotation) => rotation,
                Err(reason) => {
                    error(g, src, Text::literal(reason));
                    return;
                }
            };
            g.teleport_measured(i, pos, yaw, pitch, stamp.take());
            let name = Text::literal(g.player(i).profile.name.clone());
            let coords: Vec<Text> = pos.iter().map(|c| Text::literal(format!("{c:.2}"))).collect();
            let mut targs = vec![name];
            targs.extend(coords);
            reply(g, src, tr("commands.teleport.success.location.single", targs));
        }
        [_] | [_, _] => {
            let actor = match src {
                Source::Player(id) => Some(id),
                Source::Console => None,
            };
            if args.len() == 1 && actor.is_none() {
                error(g, src, Text::literal("Usage: /tp <player> <target>"));
                return;
            }
            let Some((who, to)) = named_teleport_players(args, actor, |name| g.find_player(name))
                .filter(|&(who, to)| !g.player(who).removed && !g.player(to).removed)
            else {
                not_found(g);
                return;
            };
            let (pos, yaw, pitch) = (g.player(to).pos, g.player(to).yaw, g.player(to).pitch);
            let dimension = g.dimension_of(to);
            if let Err(message) = g.teleport_in_dimension(who, dimension, pos, yaw, pitch) {
                error(g, src, Text::literal(message));
                return;
            }
            let a = Text::literal(g.player(who).profile.name.clone());
            let b = Text::literal(g.player(to).profile.name.clone());
            reply(g, src, tr("commands.teleport.success.entity.single", vec![a, b]));
        }
        _ => error(g, src, Text::literal(format!("Usage: {TELEPORT_USAGE}"))),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn pinned_vault_clients_recheck_connection_and_both_operator_levels() {
        use super::{pinned_vault_player_allowed, pinned_vault_version};
        use morecore_types::ProtocolVersion::{V1_16_5, V1_21_4, V1_21_11};
        assert!(!pinned_vault_player_allowed(None)); // removed connection
        for version in [V1_16_5, V1_21_4, V1_21_11] {
            assert!(pinned_vault_version(version));
            assert!(pinned_vault_player_allowed(Some((version, 2, 2))));
            assert!(!pinned_vault_player_allowed(Some((version, 3, 0)))); // revoked while queued
            assert!(!pinned_vault_player_allowed(Some((version, 0, 3)))); // stale session
        }
    }

    #[test]
    fn setblock_wall_torch_loss_only_when_known_backing_is_erased() {
        use morecore_data::BlockState;
        let stone = BlockState::default_of("stone").unwrap();
        let dirt = BlockState::default_of("dirt").unwrap();
        let air = BlockState::AIR;
        let slab = BlockState::default_of("stone_slab").unwrap();
        assert!(super::setblock_removes_known_wall_torch_backing(stone, air));
        assert!(super::setblock_removes_known_wall_torch_backing(dirt, air));
        assert!(!super::setblock_removes_known_wall_torch_backing(stone, dirt));
        assert!(!super::setblock_removes_known_wall_torch_backing(dirt, stone));
        assert!(!super::setblock_removes_known_wall_torch_backing(slab, air));
    }

    #[test]
    fn setblock_glass_removes_only_known_wall_torch_backing() {
        use morecore_data::BlockState;
        let glass = BlockState::default_of("glass").unwrap();
        let stone = BlockState::default_of("stone").unwrap();
        let dirt = BlockState::default_of("dirt").unwrap();
        let slab = BlockState::default_of("stone_slab").unwrap();
        assert!(super::setblock_removes_known_wall_torch_backing(stone, glass));
        assert!(super::setblock_removes_known_wall_torch_backing(dirt, glass));
        assert!(!super::setblock_removes_known_wall_torch_backing(slab, glass));
        assert!(!super::setblock_removes_known_wall_torch_backing(glass, glass));
        assert!(!super::setblock_removes_known_wall_torch_backing(dirt, stone));
    }

    use super::*;

    #[test]
    fn scoreboard_number_style_admits_only_safe_decorations_and_color() {
        let style = parse_score_number_style(r##"{"color":"#12ab34","bold":true,"italic":false}"##).unwrap();
        assert_eq!(style.color, Some(morecore_text::Color::Rgb(0x12_AB_34)));
        assert_eq!(style.bold, Some(true));
        assert_eq!(style.italic, Some(false));
        assert_eq!(style.obfuscated, None);
        for bad in [
            r#"{"text":"anything"}"#,
            r#"{"font":"minecraft:default"}"#,
            r#"{"click_event":{"action":"run_command"}}"#,
            r#"{"bold":1}"#,
            r#"{"color":"invisible"}"#,
            r##"{"color":"#+FFFFF"}"##,
            r#"{"bold":null}"#,
            "[]",
        ] {
            assert!(parse_score_number_style(bad).is_none(), "{bad}");
        }
        assert!(parse_score_number_style(&format!("{{{}}}", " ".repeat(512))).is_none());
    }

    #[test]
    fn fixed_scoreboard_labels_are_small_plain_json_literals_only() {
        assert_eq!(
            plain_scoreboard_text(r#""Point total""#),
            Some(Text::literal("Point total"))
        );
        assert_eq!(plain_scoreboard_text(r#"{"text":"✔"}"#), Some(Text::literal("✔")));
        assert!(plain_scoreboard_text(&format!(r#""{}""#, "😀".repeat(32))).is_some());
        assert!(plain_scoreboard_text(&format!(r#""{}""#, "😀".repeat(33))).is_none());
        for raw in [
            r#"{"text":"x","color":"red"}"#,
            r#"["x"]"#,
            r#"{"translate":"x"}"#,
            r#""a\nb""#,
            r#""a" run list"#,
        ] {
            assert!(plain_scoreboard_text(raw).is_none());
        }
    }
    use morecore_protocol::packets::encode;
    use morecore_types::ProtocolVersion;

    #[test]
    fn trees_encode_for_every_version_and_level() {
        for level in 0..=4 {
            let tree = tree_for(level);
            for v in ProtocolVersion::ALL {
                assert!(encode(&tree, v).is_ok(), "level {level} {v}");
            }
        }
        assert!(tree_for(4).nodes.len() > tree_for(0).nodes.len());
    }

    #[test]
    fn test_item_fixture_is_operator_only_and_accepts_plain_stone_family() {
        assert_eq!(parse_test_item(&["test-item", "stone"]), Some(("stone", 1)));
        assert_eq!(
            parse_test_item(&["test-item", "cocoa_beans", "2"]),
            Some(("cocoa_beans", 2))
        );
        assert_eq!(
            parse_test_item(&["test-item", "beetroot", "2"]),
            Some(("beetroot", 2))
        );
        assert_eq!(
            parse_test_item(&["test-item", "minecraft:andesite", "64"]),
            Some(("andesite", 64))
        );
        for name in ["crying_obsidian", "glowstone", "bamboo"] {
            assert!(CRAFTING_FIXTURE_NAMES.contains(&name));
            assert!(!TEST_ITEM_NAMES.contains(&name));
            assert_eq!(parse_test_item(&["test-item", name, "7"]), Some((name, 7)));
        }
        for args in [
            &["test-item", "stone", "0"][..],
            &["test-item", "stone", "65"][..],
            &["test-item", "diamond_sword"][..],
            &["test-item", "stone{custom:1}"][..],
            &["test-item", "stone", "1", "extra"][..],
        ] {
            assert!(parse_test_item(args).is_none());
        }
        let opts = |level| options(level, &["morecore", "test-item"], Vec::new, |_| Vec::new());
        assert!(opts(2).is_empty());
        assert_eq!(opts(3), TEST_ITEM_NAMES);
    }

    #[test]
    fn kick_suggests_only_exact_targets_to_level_three() {
        let options_for = |level| options(level, &["kick"], || vec!["Player"], |_| Vec::new());
        assert!(options_for(0).is_empty());
        assert!(options_for(2).is_empty());
        assert_eq!(options_for(3), ["Player", "@s"]);
    }

    #[test]
    fn game_mode_self_target_is_suggested_only_to_operators_and_arity_is_exact() {
        assert_eq!(game_mode_target_name(&["creative"]), Some("@s"));
        assert_eq!(game_mode_target_name(&["creative", "@s"]), Some("@s"));
        assert_eq!(game_mode_target_name(&["creative", "Player"]), Some("Player"));
        assert_eq!(game_mode_target_name(&["creative", "@s", "extra"]), None);
        let tokens = ["gamemode", "creative"];
        assert!(options(0, &tokens, || vec!["Player"], |_| Vec::new()).is_empty());
        assert_eq!(
            options(2, &tokens, || vec!["Player"], |_| Vec::new()),
            ["Player", "@s"]
        );
    }

    #[test]
    fn seed_feedback_preserves_signed_long_and_clipboard_payload_on_all_protocols() {
        use morecore_text::{Content, HoverEvent};

        for seed in [i64::MIN, 0, i64::MAX] {
            let raw = seed.to_string();
            let text = seed_success(seed, true);
            let Content::Translatable { key, args, .. } = &text.content else {
                panic!("seed feedback must be translatable");
            };
            assert_eq!(key, "commands.seed.success");
            let [bracketed] = args.as_slice() else {
                panic!("expected one seed argument");
            };
            let Content::Translatable { key, args, .. } = &bracketed.content else {
                panic!("expected square brackets");
            };
            assert_eq!(key, "chat.square_brackets");
            let [number] = args.as_slice() else {
                panic!("expected one number");
            };
            assert_eq!(number.content, Content::Literal(raw.clone()));
            assert_eq!(number.style.color, Some(NamedColor::Green.into()));
            assert_eq!(number.style.click, Some(ClickEvent::CopyToClipboard(raw.clone())));
            assert_eq!(number.style.insertion.as_deref(), Some(raw.as_str()));
            assert_eq!(
                number.style.hover.as_deref(),
                Some(&HoverEvent::ShowText(tr("chat.copy.click", Vec::new()))),
            );
            for version in morecore_types::ProtocolVersion::ALL {
                let read = Text::from_json(&text.to_json(version)).unwrap();
                assert_eq!(read, text);
                let read = Text::from_nbt(&text.to_nbt(version)).unwrap();
                assert_eq!(read, text);
            }
            assert_eq!(
                seed_success(seed, false),
                tr("commands.seed.success", vec![Text::literal(raw)]),
            );
        }
    }

    #[test]
    fn time_queries_follow_vanilla_clock_domains_and_wrapping() {
        let wrap = i64::from(i32::MAX);
        assert_eq!(query_time("day", 47_999, 123), Some(1));
        assert_eq!(query_time("day", 48_000, 123), Some(2));
        assert_eq!(query_time("day", -23_999, 123), Some(0));
        assert_eq!(query_time("day", -24_001, 123), Some(-1));
        assert_eq!(query_time("daytime", -24_001, 123), Some(-1));
        assert_eq!(query_time("day", -24_000 * (wrap + 1), 123), Some(-1));
        assert_eq!(query_time("daytime", 48_006, 123), Some(6));
        assert_eq!(query_time("gametime", 48_006, wrap + 8), Some(8));
        // With a static daylight clock, server age can still advance independently.
        assert_eq!(query_time("daytime", 48_006, wrap + 9), Some(6));
        assert_eq!(query_time("gametime", 48_006, wrap + 9), Some(9));
        assert_eq!(query_time("invalid", 0, 0), None);
    }

    #[test]
    fn time_mutation_feedback_keeps_the_same_signed_day_phase_as_query() {
        for (stored_day_time, phase) in [
            (-48_001, -1),
            (-24_000, 0),
            (-23_999, -23_999),
            (-1, -1),
            (0, 0),
            (24_001, 1),
        ] {
            assert_eq!(displayed_day_time(stored_day_time), phase);
            assert_eq!(query_time("daytime", stored_day_time, 120), Some(phase));
        }
    }

    #[test]
    fn dimension_conditions_accept_only_terminal_builtin_ids() {
        for dimension in Dimension::ALL {
            for id in [dimension.key(), dimension.key().split_once(':').unwrap().1] {
                assert_eq!(
                    dimension_condition_id(&["if", "dimension", id]),
                    Some((true, dimension))
                );
                assert_eq!(
                    dimension_condition_id(&["unless", "dimension", id]),
                    Some((false, dimension))
                );
            }
        }
        for args in [
            &["if", "dimension", "nether"][..],
            &["if", "dimension", "foreign:overworld"][..],
            &["if", "dimension", "#minecraft:overworld"][..],
            &["if", "dimension", "overworld", "run", "list"][..],
            &["if", "dimension"][..],
        ] {
            assert_eq!(dimension_condition_id(args), None);
        }
    }

    #[test]
    fn bounded_volume_test_counts_only_selected_cells_and_refuses_missing_data() {
        use morecore_data::BlockState;
        let pos = |x| BlockPos::new(x, 100, 0);
        let pairs = [(pos(0), pos(4)), (pos(1), pos(5))];
        let stone = BlockState::default_of("stone").unwrap();
        let granite = BlockState::default_of("granite").unwrap();
        let chest = BlockState::default_of("chest").unwrap();
        let read = |p: BlockPos| match p.x {
            0 | 4 => Some(stone),
            1 => Some(BlockState::AIR),
            5 => Some(granite),
            _ => None,
        };
        assert_eq!(volume_match_count(&pairs, false, read), Ok(None));
        assert_eq!(volume_match_count(&pairs, true, read), Ok(Some(1)));
        assert_eq!(
            volume_match_count(&pairs, true, |p| if p.x == 5 { None } else { read(p) }),
            Err(BLOCK_TEST_UNAVAILABLE)
        );
        assert_eq!(
            volume_match_count(&pairs, false, |p| if p.x == 0 { Some(chest) } else { read(p) }),
            Err(BLOCK_TEST_NON_PLAIN)
        );
        assert_eq!(
            volume_match_count(&pairs, false, |p| if p.x == 5 {
                Some(BlockState::AIR)
            } else {
                read(p)
            }),
            Ok(Some(2))
        );
        assert_eq!(volume_match_count(&[(pos(0), pos(0))], false, read), Ok(Some(1)));
    }

    #[test]
    fn item_conditions_select_exact_equipment_and_compare_stack_ids_and_counts() {
        use morecore_protocol::packets::play::ItemStack;
        assert_eq!(
            item_condition_slot("weapon.mainhand"),
            Some(EquipmentSlot::MainHand)
        );
        assert_eq!(
            item_condition_slot("weapon.offhand"),
            Some(EquipmentSlot::OffHand)
        );
        assert_eq!(item_condition_slot("armor.chest"), Some(EquipmentSlot::Chest));
        assert_eq!(item_condition_slot("armor.*"), None);
        let stone = morecore_data::item_by_name("stone").unwrap();
        let stick = morecore_data::item_by_name("stick").unwrap();
        assert_eq!(item_condition_count(None, stone), 0);
        assert_eq!(item_condition_count(Some(ItemStack::new(stone, 7)), stone), 7);
        assert_eq!(item_condition_count(Some(ItemStack::new(stone, 7)), stick), 0);
        assert_eq!(item_condition_count(Some(ItemStack::new(stone, 0)), stone), 0);
    }

    #[test]
    fn exact_player_inventory_conditions_map_slots_without_aliasing_other_bands() {
        let slots: Vec<_> = item_condition_slot_names().collect();
        assert_eq!(slots.len(), 42);
        assert_eq!(slots[6], "hotbar.0");
        assert_eq!(slots[41], "inventory.26");
        for (prefix, range) in [("hotbar", 36..45), ("inventory", 9..36)] {
            for (index, window_slot) in range.enumerate() {
                assert_eq!(
                    item_condition_indexed_slot(&format!("{prefix}.{index}")),
                    Some(window_slot)
                );
            }
        }
        for invalid in [
            "hotbar.9",
            "inventory.27",
            "inventory.*",
            "hotbar.+1",
            "hotbar.-1",
            "hotbar.01",
            "inventory.",
            "container.0",
            "armor.0",
        ] {
            assert_eq!(item_condition_indexed_slot(invalid), None);
        }
    }

    #[test]
    fn block_condition_checks_only_explicit_properties() {
        let block = |name| morecore_data::BlockState::parse(name).unwrap();
        let top = block("oak_stairs[facing=north,half=top,waterlogged=true]");
        let bottom = block("oak_stairs[facing=north,half=bottom]");
        let fresh = block("oak_stairs[facing=west,half=top]");
        let probe = |name| parse_block_test(name).unwrap();
        assert!(probe("oak_stairs").matches(top));
        assert!(probe("oak_stairs[]").matches(top));
        assert!(probe("minecraft:oak_stairs[half=top,facing=north]").matches(top));
        assert!(!probe("minecraft:oak_stairs[half=top,facing=north]").matches(bottom));
        assert!(!probe("minecraft:oak_stairs[half=top,facing=north]").matches(fresh));
        assert!(!probe("spruce_stairs[half=top]").matches(top));
        assert!(!probe("air").matches(morecore_data::BlockState(u16::MAX)));
        for input in [
            "#minecraft:stairs{}",
            "#not_a_known_tag",
            "oak_stairs{}",
            "oak_stairs[half=top]{}",
            "oak_stairs[half=top,half=bottom]",
            "oak_stairs[half=top,half=top]",
            "oak_stairs[half=whatever]",
            "oak_stairs[unknown=true]",
            "oak_stairs[half=top,]",
            "oak_stairs[half]",
            "oak_stairs[half=top",
        ] {
            assert!(parse_block_test(input).is_none(), "{input}");
        }
    }

    #[test]
    fn block_condition_reads_canonical_tags_and_matches_properties_on_the_observed_member() {
        let dirt = morecore_data::BlockState::default_of("grass_block").unwrap();
        let log = morecore_data::BlockState::parse("oak_log[axis=x]").unwrap();
        assert!(parse_block_test("#minecraft:dirt").unwrap().matches(dirt));
        assert!(parse_block_test("#logs").unwrap().matches(log));
        assert!(parse_block_test("#logs[]").unwrap().matches(log));
        assert!(parse_block_test("#logs[axis=x]").unwrap().matches(log));
        assert!(!parse_block_test("#logs[axis=z]").unwrap().matches(log));
        assert!(!parse_block_test("#logs[waterlogged=false]").unwrap().matches(log));
        assert!(!parse_block_test("#logs[axis=not_an_axis]").unwrap().matches(log));
        assert!(parse_block_test("#dirt[snowy=false]").unwrap().matches(dirt));
        assert!(!parse_block_test("#dirt[snowy=true]").unwrap().matches(dirt));
        assert!(parse_block_test("#logs[axis=x,axis=z]").is_none());
        assert!(!parse_block_test("#minecraft:logs").unwrap().matches(dirt));
        assert!(
            !parse_block_test("#logs")
                .unwrap()
                .matches(morecore_data::BlockState(u16::MAX))
        );
        for input in [
            "#",
            "#other:dirt",
            "#minecraft:not_a_tag",
            "#logs[axis=]",
            "#logs[axis=x,]",
            "#logs{}",
        ] {
            assert!(parse_block_test(input).is_none(), "{input}");
        }
    }

    #[test]
    fn block_item_tests_accept_only_canonical_single_chest_slots() {
        for slot in 0..super::super::chest_storage::CHEST_SLOTS {
            assert_eq!(
                item_condition_container_slot(&format!("container.{slot}")),
                Some(slot)
            );
        }
        for invalid in [
            "container.",
            "container.01",
            "container.-1",
            "container.+1",
            "container.27",
            "container.53",
            "container.*",
            "weapon.mainhand",
            "Container.0",
        ] {
            assert_eq!(item_condition_container_slot(invalid), None);
        }
    }

    #[test]
    fn narrow_entity_probes_accept_only_exact_players_and_single_session_tag() {
        assert_eq!(parse_entity_probe("Guest01"), Some(EntityProbe::Exact("Guest01")));
        assert_eq!(
            parse_entity_probe("@a"),
            Some(EntityProbe::Selector { all: true, tag: None })
        );
        assert_eq!(
            parse_entity_probe("@s[tag=z.2]"),
            Some(EntityProbe::Selector {
                all: false,
                tag: Some(("z.2", true))
            })
        );
        assert_eq!(
            parse_entity_probe("@a[tag=!Z-1.+]"),
            Some(EntityProbe::Selector {
                all: true,
                tag: Some(("Z-1.+", false))
            })
        );
        for bad in [
            "@e",
            "@p",
            "@r",
            "@a[tag=]",
            "@a[tag=!]",
            "@a[tag=x,tag=y]",
            "@a[tag=x",
            "@a[tag=рус]",
            "@a[tag=z][tag=x]",
            "Guest[tag=x]",
            "@s[limit=1]",
        ] {
            assert!(parse_entity_probe(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn loaded_condition_accepts_only_terminal_in_bounds_queries() {
        let origin = [-0.5, 65.0, 7.25];
        let pos = morecore_types::BlockPos::new(-1, 2000, 6);
        for (condition, expected) in [("if", true), ("unless", false)] {
            assert_eq!(
                loaded_condition_position(&[condition, "loaded", "~", "2000", "~-1"], origin),
                Some((expected, pos))
            );
        }
        for args in [
            &["if", "loaded", "30000000", "~", "~"][..],
            &["unless", "loaded", "~", "~"][..],
            &["unless", "loaded", "^", "^", "^"][..],
            &["unless", "loaded", "~", "~", "~", "run", "list"][..],
        ] {
            assert_eq!(loaded_condition_position(args, origin), None);
        }
    }

    #[test]
    fn standalone_nether_console_coordinate_commands_use_loaded_spawn() {
        use crate::config::{ServerConfig, core::CoreFile, properties::Properties};
        use crate::net::{NetShared, access::AccessControl, status::StatusStatic};
        use std::{path::PathBuf, sync::Arc};

        let dir =
            std::env::temp_dir().join(format!("morecore-console-nether-{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let mut config =
            ServerConfig::from_parts(&dir, &Properties::default(), &CoreFile::default()).unwrap();
        config.online_mode = false;
        config.persistent_world = false;
        config.multiworld = false;
        config.dimension = Dimension::Nether;
        let config = Arc::new(config);
        let (events_tx, events_rx) = crossbeam_channel::unbounded();
        let access = AccessControl::start(&dir, false, events_tx.clone()).unwrap();
        let net = NetShared::new(
            Arc::clone(&config),
            events_tx,
            StatusStatic {
                motd: Text::literal("test"),
                max_players: 0,
                hide_online_players: true,
                favicon: None,
            },
            access,
        )
        .unwrap();
        let (shutdown, _rx) = tokio::sync::watch::channel(false);
        let mut game = Game::new(config, Arc::new(net), events_rx, shutdown, &dir).unwrap();
        assert!(game.worlds[Dimension::Overworld as usize].is_none());
        let spawn = game.world_for(Dimension::Nether).spawn;
        assert_eq!(
            command_source_position(&game, Source::Console),
            (
                Dimension::Nether,
                [
                    f64::from(spawn.x) + 0.5,
                    f64::from(spawn.y),
                    f64::from(spawn.z) + 0.5
                ]
            )
        );
        run(&mut game, Source::Console, "execute if loaded ~ ~ ~");
    }

    #[test]
    fn border_warning_distance_feedback_matches_vanilla_translation() {
        for version in morecore_types::ProtocolVersion::ALL {
            for blocks in [0, 17, 29_999_984] {
                for changed in [false, true] {
                    let feedback = border_warning_distance_feedback(blocks, changed);
                    let json: serde_json::Value = serde_json::from_str(&feedback.to_json(version)).unwrap();
                    if changed {
                        assert_eq!(json["translate"], "commands.worldborder.warning.distance.success");
                        assert_eq!(
                            json["with"][0]["text"].as_str(),
                            Some(blocks.to_string().as_str())
                        );
                    } else {
                        assert_eq!(json["translate"], "commands.worldborder.warning.distance.failed");
                        assert!(json.get("with").is_none());
                    }
                }
            }
        }
    }

    #[test]
    fn worldborder_exposes_get_and_warning_only_at_level_two() {
        use morecore_protocol::packets::commands::NodeKind;

        for level in 0..=4 {
            let tree = tree_for(level);
            let border = tree.nodes[0]
                .children
                .iter()
                .map(|&id| &tree.nodes[id as usize])
                .find(|node| matches!(&node.kind, NodeKind::Literal(name) if name == "worldborder"));
            assert_eq!(border.is_some(), level >= 2);
            if let Some(node) = border {
                assert!(!node.executable);
                let [get, warning] = node.children.as_slice() else {
                    panic!("expected only get and warning")
                };
                let leaf = &tree.nodes[*get as usize];
                assert!(matches!(&leaf.kind, NodeKind::Literal(name) if name == "get"));
                assert!(leaf.executable && leaf.children.is_empty());
                let warning = &tree.nodes[*warning as usize];
                assert!(matches!(&warning.kind, NodeKind::Literal(name) if name == "warning"));
                assert!(warning.executable);
                assert_eq!(warning.children.len(), 2);
                for (id, (name, max)) in warning.children.iter().zip(BORDER_WARNING_LIMITS) {
                    let query = &tree.nodes[*id as usize];
                    assert!(matches!(&query.kind, NodeKind::Literal(n) if n == name));
                    assert!(query.executable);
                    let [value] = query.children.as_slice() else {
                        panic!("expected setter value leaf after warning kind")
                    };
                    assert!(matches!(
                        &tree.nodes[*value as usize].kind,
                        NodeKind::Argument { parser: Parser::Integer { min: Some(0), max: Some(m) }, .. }
                            if *m == max
                    ));
                    assert!(tree.nodes[*value as usize].executable);
                }
            }
            let candidates = options(level, &["worldborder"], Vec::new, |_| {
                panic!("no access data for border query")
            });
            assert_eq!(
                candidates,
                if level >= 2 {
                    vec!["get", "warning"]
                } else {
                    Vec::new()
                }
            );
        }
    }

    #[test]
    fn kill_suggestions_never_include_a_mass_selector_and_require_operator() {
        let players = || vec!["Example"];
        assert!(options(0, &["kill"], players, |_| Vec::new()).is_empty());
        assert_eq!(options(2, &["kill"], players, |_| Vec::new()), ["Example", "@s"]);
    }

    #[test]
    fn give_accepts_only_stackable_exact_cross_version_items() {
        assert!(
            SAFE_COMMAND_ITEMS
                .iter()
                .all(|name| plain_command_item(name).is_some())
        );
        assert!(plain_command_item("minecraft:cobblestone").is_some());
        for item in [
            "air",
            "tnt",
            "diamond_sword",
            "stone{unsafe}",
            "mod:stone",
            "unknown",
        ] {
            assert!(plain_command_item(item).is_none());
        }
        assert!(options(0, &["give", "Someone"], Vec::new, |_| Vec::new()).is_empty());
        assert_eq!(
            options(2, &["give", "Someone"], Vec::new, |_| Vec::new()),
            SAFE_COMMAND_ITEMS
        );
    }

    #[test]
    fn teleport_facing_entity_and_location_are_distinct_bounded_forms() {
        assert!(matches!(
            parse_teleport_facing(&["@s", "1", "2", "3", "facing", "entity", "Player"]),
            Some(TeleportFacing::Entity {
                watched: "Player",
                anchor: None
            })
        ));
        assert!(matches!(
            parse_teleport_facing(&["Player", "1", "2", "3", "facing", "entity", "@s", "eyes"]),
            Some(TeleportFacing::Entity {
                watched: "@s",
                anchor: Some("eyes")
            })
        ));
        assert!(matches!(
            parse_teleport_facing(&["Player", "1", "2", "3", "facing", "~", "~", "~"]),
            Some(TeleportFacing::Point(["~", "~", "~"]))
        ));
        assert!(parse_teleport_facing(&["Player", "1", "2", "3", "facing", "entity"]).is_none());
        assert!(
            parse_teleport_facing(&["Player", "1", "2", "3", "facing", "entity", "X", "eyes", "extra"])
                .is_none()
        );
    }

    #[test]
    fn teleport_facing_positions_share_source_and_angles_start_at_arrival() {
        let origin = [32.0, 64.0, -2.0];
        let (pos, (yaw, pitch)) =
            teleport_facing_pose(["~2", "~", "~"], ["~", "~2", "~"], origin, (0.0, 0.0)).unwrap();
        assert_eq!(pos, [34.0, 64.0, -2.0]);
        assert_eq!((yaw, pitch), (90.0, -45.0));
        assert_eq!(
            teleport_facing_pose(["8", "64", "4"], ["10", "64", "4"], origin, (0.0, 0.0)),
            Ok(([8.5, 64.0, 4.5], (-90.0, 0.0)))
        );
        assert!(teleport_facing_pose(["~", "~", "~"], ["NaN", "~", "~"], origin, (0.0, 0.0)).is_err());
        assert!(teleport_facing_pose(["^", "~", "~"], ["~", "~", "~"], origin, (0.0, 0.0)).is_err());
        assert_eq!(
            teleport_facing_pose(
                ["^2", "^3", "^4"],
                ["^2", "^7", "^8"],
                [32.0, 64.0, 12.0],
                (90.0, 0.0)
            ),
            Ok(([28.0, 67.0, 14.0], (90.0, -45.0)))
        );
        assert_eq!(
            teleport_facing_pose(["^", "^", "^"], ["^", "~", "^"], origin, (90.0, 0.0)),
            Err("Expected three local ^ coordinates without mixing coordinate types.")
        );
    }

    #[test]
    fn player_command_audit_redacts_private_whispers_and_team_messages() {
        for alias in ["msg", "tell", "w", "teammsg", "tm"] {
            for prefix in ["", "minecraft:"] {
                let line = format!("{prefix}{alias} HiddenRecipient private payload");
                let label = line.split(' ').next().unwrap();
                assert_eq!(audited_player_command(command_label(label), &line), alias);
            }
        }
        let public_command = "say public payload";
        assert_eq!(audited_player_command("say", public_command), public_command);
        let operator_command = "kick Example rule violation";
        assert_eq!(audited_player_command("kick", operator_command), operator_command);
    }

    #[test]
    fn team_message_is_bounded_literal_text() {
        assert!(valid_team_message("Привет команде! @a"));
        assert!(valid_team_message(&"🪨".repeat(128)));
        assert!(!valid_team_message(&"🪨".repeat(129)));
        for invalid in ["", "hi§c", "one\ntwo", "one\u{7f}two", "one\ttwo"] {
            assert!(!valid_team_message(invalid), "{invalid:?}");
        }
    }

    #[test]
    fn block_data_axis_accepts_only_exact_coordinates() {
        for (i, path) in ["x", "y", "z"].into_iter().enumerate() {
            assert_eq!(block_data_axis(path), Some(i));
        }
        for path in ["", "X", "Items", "Items[0]", "x.foo", "x[0]", "id", "{}"] {
            assert_eq!(block_data_axis(path), None, "{path}");
        }
    }

    #[test]
    fn boss_viewer_names_are_sorted_and_tag_matching_is_exact() {
        assert_eq!(format_boss_audience(Vec::new()), "Boss bar assigned players: 0");
        assert_eq!(
            format_boss_audience(vec!["ViewerZ", "ViewerA"]),
            "Boss bar assigned players: 2 (ViewerA, ViewerZ)"
        );
        let tags = ["a".to_owned(), "group".to_owned()];
        assert!(session_tag_matches(&tags, None));
        assert!(session_tag_matches(&tags, Some(("group", true))));
        assert!(!session_tag_matches(&tags, Some(("group", false))));
        assert!(!session_tag_matches(&tags, Some(("Group", true))));
        assert!(session_tag_matches(&tags, Some(("Group", false))));
    }

    #[test]
    fn data_conditions_count_only_bounded_runtime_scalar_or_list_paths() {
        for (path, tags, expected) in [
            ("Health", 0, Some(1)),
            ("Air", 0, Some(1)),
            ("Air[0]", 0, None),
            ("foodExhaustionLevel", 0, Some(1)),
            ("foodExhaustionLevel[0]", 0, None),
            ("XpTotal", 0, Some(1)),
            ("XpP", 0, Some(1)),
            ("XpLevel", 0, Some(1)),
            ("SelectedItemSlot", 0, Some(1)),
            ("playerGameType", 0, Some(1)),
            ("Pos", 0, Some(1)),
            ("Pos[]", 0, Some(3)),
            ("Pos[-3]", 0, Some(1)),
            ("Pos[3]", 0, Some(0)),
            ("Pos[-4]", 0, Some(0)),
            ("Rotation[]", 0, Some(2)),
            ("Rotation[-2147483648]", 0, Some(0)),
            ("Tags", 0, Some(0)),
            ("Tags", 2, Some(1)),
            ("Tags[]", 2, Some(2)),
            ("Tags[-1]", 2, Some(1)),
            ("Tags[2]", 2, Some(0)),
            ("Inventory[]", 0, None),
            ("Pos[2147483648]", 0, None),
            ("Pos[1][0]", 0, None),
            ("Tags[+1]", 0, None),
            ("Tags[{name:example}]", 0, None),
            ("Health[]", 0, None),
        ] {
            assert_eq!(player_data_path_matches(path, tags), expected, "{path}");
        }
    }

    #[test]
    fn data_scaling_floors_and_rejects_non_decimal_or_overflow() {
        assert_eq!(data_scale(20.0, "-.02"), Some((-0.02, -1)));
        assert_eq!(data_scale(5.5, "2"), Some((2.0, 11)));
        assert_eq!(data_scale(-1.0, "2147483648"), Some((2147483648.0, i32::MIN)));
        assert_eq!(data_scale(1.0, "2147483647"), Some((2147483647.0, i32::MAX)));
        for scale in ["", "+1", "1e2", "inf", "NaN", "1.2.3", "2147483648"] {
            assert_eq!(data_scale(1.0, scale), None);
        }
        assert_eq!(data_scale(f64::NAN, "1"), None);
    }

    #[test]
    fn player_data_paths_are_exact_read_only_fields_and_bounded_indices() {
        use PlayerDataField::*;
        assert_eq!(PlayerDataField::parse("Pos"), Some(Position(None)));
        assert_eq!(PlayerDataField::parse("Pos[-1]"), Some(Position(Some(2))));
        assert_eq!(PlayerDataField::parse("Rotation[0]"), Some(Rotation(Some(0))));
        assert_eq!(PlayerDataField::parse("Health"), Some(Health));
        assert_eq!(PlayerDataField::parse("Air"), Some(Air));
        assert_eq!(PlayerDataField::parse("Air[0]"), None);
        assert_eq!(PlayerDataField::parse("air"), None);
        assert_eq!(PlayerDataField::parse("foodExhaustionLevel"), Some(Exhaustion));
        assert_eq!(PlayerDataField::parse("foodExhaustionLevel[0]"), None);
        assert_eq!(PlayerDataField::parse("XpTotal"), Some(ExperienceTotal));
        assert_eq!(PlayerDataField::parse("XpTotal[0]"), None);
        assert_eq!(PlayerDataField::parse("XpP"), Some(ExperienceProgress));
        assert_eq!(PlayerDataField::parse("XpP[0]"), None);
        assert_eq!(PlayerDataField::parse("XpLevel"), Some(ExperienceLevel));
        assert_eq!(PlayerDataField::parse("XpLevel[0]"), None);
        assert_eq!(PlayerDataField::parse("SelectedItemSlot"), Some(SelectedSlot));
        assert_eq!(PlayerDataField::parse("playerGameType"), Some(GameType));
        for invalid in [
            "Inventory",
            "UUID",
            "PlayerGameType",
            "previousPlayerGameType",
            "playerGameType[0]",
            "Pos[]",
            "Pos[3]",
            "Pos[-4]",
            "Pos[0][1]",
            "Health[0]",
            "Pos[+1]",
        ] {
            assert_eq!(PlayerDataField::parse(invalid), None);
        }
        assert_eq!(
            print_data_vector([1.5, 64.0, -0.5], None, "d"),
            "[1.5d, 64.0d, -0.5d]"
        );
        assert_eq!(print_data_vector([15.0_f32, -30.0], Some(1), "f"), "-30.0f");
    }

    #[test]
    fn clone_filters_distinguish_air_and_safe_exact_states() {
        let state = |name| morecore_data::BlockState::parse(name).unwrap();
        let air = state("air");
        let cave_air = state("cave_air");
        let stone = state("stone");
        let glass = state("glass");
        assert!(CloneFilter::parse(&[]).unwrap().includes(air));
        let masked = CloneFilter::parse(&["masked", "normal"]).unwrap();
        assert!(!masked.includes(air));
        assert!(!masked.includes(cave_air));
        assert!(masked.includes(stone));
        let filtered = CloneFilter::parse(&["filtered", "minecraft:glass", "normal"]).unwrap();
        assert!(filtered.includes(glass));
        assert!(!filtered.includes(stone));
        assert!(!filtered.includes(air));
        for mode in [
            &["masked", "move"][..],
            &["replace", "force"],
            &["filtered", "#minecraft:logs"],
            &["filtered", "chest"],
            &["filtered", "glass", "move"],
        ] {
            assert_eq!(CloneFilter::parse(mode), None);
        }
    }

    #[test]
    fn clone_positions_preserve_shape_and_reject_overlap_border_overflow_and_size() {
        let a = BlockPos::new(0, 4, 0);
        let b = BlockPos::new(1, 5, 1);
        let dest = BlockPos::new(8, 6, 9);
        let pairs = clone_positions(b, a, dest).unwrap();
        assert_eq!(pairs, clone_positions(a, b, dest).unwrap());
        assert_eq!(pairs.len(), 8);
        assert_eq!(pairs[0], (a, dest));
        assert_eq!(pairs[7], (b, BlockPos::new(9, 7, 10)));
        assert!(clone_positions(a, b, BlockPos::new(1, 5, 1)).is_err());
        assert!(clone_positions(a, b, BlockPos::new(29_999_999, 4, 0)).is_err());
        assert!(clone_positions(a, b, BlockPos::new(9, i32::MAX, 0)).is_err());
        assert!(clone_positions(a, BlockPos::new(64, 4, 0), dest).is_err());
    }

    #[test]
    fn fill_positions_normalize_order_and_reject_large_or_overflowing_boxes() {
        use morecore_types::BlockPos;
        let a = BlockPos::new(-1, 60, 2);
        let b = BlockPos::new(0, 61, 3);
        let low = BlockPos::new(-1, 60, -1);
        let high = BlockPos::new(1, 62, 1);
        let cube = fill_positions(high, low).unwrap();
        assert_eq!(
            cube.iter().filter(|&&pos| fill_boundary(pos, low, high)).count(),
            26
        );
        assert!(!fill_boundary(BlockPos::new(0, 61, 0), low, high));
        let plane = BlockPos::new(1, 60, 1);
        assert!(
            fill_positions(low, plane)
                .unwrap()
                .into_iter()
                .all(|pos| fill_boundary(pos, low, plane))
        );
        let positions = fill_positions(b, a).unwrap();
        assert_eq!(positions, fill_positions(a, b).unwrap());
        assert_eq!(positions.len(), 8);
        assert_eq!(positions[0], a);
        assert_eq!(positions[7], b);
        assert_eq!(fill_positions(a, BlockPos::new(62, 60, 2)).unwrap().len(), 64);
        assert!(fill_positions(a, BlockPos::new(63, 60, 2)).is_none());
        assert!(
            fill_positions(
                BlockPos::new(i32::MIN, i32::MIN, i32::MIN),
                BlockPos::new(i32::MAX, i32::MAX, i32::MAX)
            )
            .is_none()
        );
    }

    #[test]
    fn exact_fill_filter_completions_are_operator_only_and_share_the_plain_palette() {
        let arguments = ["fill", "0", "64", "0", "1", "64", "0", "stone", "replace"];
        let choices = |level| options(level, &arguments, Vec::new, |_| Vec::new());
        assert_eq!(choices(2), SAFE_COMMAND_BLOCKS);
        assert!(choices(1).is_empty());
        assert_eq!(
            plain_command_block("minecraft:stone"),
            plain_command_block("stone")
        );
        for invalid in ["#minecraft:logs", "stone[]", "stone{}", "mod:stone", "cave_air"] {
            assert!(plain_command_block(invalid).is_none());
        }
    }

    #[test]
    fn relative_block_coordinates_reject_unrepresentable_source_positions() {
        for origin in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 3e9, -3e9] {
            assert_eq!(parse_block_coordinate("~-2147483647", origin), None);
            assert_eq!(parse_block_coordinate("~2147483647", origin), None);
            assert_eq!(parse_block_coordinate("12", origin), Some(12));
        }
        let edge = f64::from(i32::MAX);
        assert_eq!(parse_block_coordinate("~", edge + 0.5), Some(i32::MAX));
        assert_eq!(parse_block_coordinate("~1", edge), None);
        assert_eq!(parse_block_coordinate("~-1", edge + 1.0), None);
    }

    #[test]
    fn setblock_coordinates_and_registry_subset_are_fail_closed() {
        assert_eq!(parse_block_coordinate("~", -0.5), Some(-1));
        assert_eq!(parse_block_coordinate("~2", -0.5), Some(1));
        assert_eq!(parse_block_coordinate("40", -0.5), Some(40));
        for invalid in ["^", "~0.5", "+1", "1.5", "1e2", "999999999999"] {
            assert!(parse_block_coordinate(invalid, 0.0).is_none());
        }
        assert_eq!(plain_command_block("air"), Some(morecore_data::BlockState::AIR));
        assert!(plain_command_block("minecraft:granite").is_some());
        for unsafe_block in [
            "chest",
            "tnt",
            "oak_door",
            "command_block",
            "minecraft:stone[foo=bar]",
        ] {
            assert!(plain_command_block(unsafe_block).is_none());
        }
        let no_players = Vec::new;
        assert!(options(0, &["setblock", "0", "0", "0"], no_players, |_| Vec::new()).is_empty());
        assert_eq!(
            options(2, &["setblock", "0", "0", "0"], no_players, |_| Vec::new()),
            SAFE_COMMAND_BLOCKS
        );
    }

    #[test]
    fn particle_view_suggestions_require_operator_and_known_mode() {
        let prompt = [
            "particle", "smoke", "0", "0", "0", "0", "0", "0", "0", "3", "normal",
        ];
        let players = || vec!["Example"];
        assert!(options(0, &prompt, players, |_| Vec::new()).is_empty());
        assert_eq!(
            options(2, &prompt[..10], players, |_| Vec::new()),
            ["force", "normal"]
        );
        assert_eq!(
            options(2, &prompt, players, |_| Vec::new()),
            ["Example", "@a", "@s"]
        );
        let mut other_mode = prompt;
        other_mode[10] = "force";
        assert_eq!(
            options(2, &other_mode, players, |_| Vec::new()),
            ["Example", "@a", "@s"]
        );
        other_mode[10] = "invalid";
        assert!(options(2, &other_mode, players, |_| Vec::new()).is_empty());
    }

    #[test]
    fn particle_spread_options_keep_defaults_and_bound_clients() {
        let kind = PlainParticleKind::Smoke;
        let origin = [0.5, 65.0, 0.5];
        let default = parse_particle_options(kind, origin, &[]).unwrap();
        assert_eq!(
            (default.pos, default.delta, default.speed, default.count),
            (origin, [0.0; 3], 0.0, 0)
        );
        let p = parse_particle_options(kind, origin, &["~", "65", "-1", "-4", "0", "4", "2", "32"]).unwrap();
        assert_eq!(
            (p.pos, p.delta, p.speed, p.count),
            ([0.5, 65.0, -0.5], [-4.0, 0.0, 4.0], 2.0, 32)
        );
        for options in [
            &["0", "0", "0", "0", "0", "0", "0", "33"][..],
            &["0", "0", "0", "4.01", "0", "0", "0", "0"],
            &["0", "0", "0", "0", "0", "0", "2.01", "0"],
            &["0", "0", "0", "0", "0", "0", "0", "-1"],
            &["0", "0", "0", "0", "0", "0", "0", "0", "force"],
        ] {
            assert!(parse_particle_options(kind, origin, options).is_none());
        }
    }

    #[test]
    fn particle_modes_use_listener_block_center_and_strict_edges() {
        let viewer = [0.1, 64.9, -0.3];
        assert!(particle_reaches([32.499, 64.5, -0.5], viewer, false));
        assert!(!particle_reaches([32.5, 64.5, -0.5], viewer, false));
        assert!(!particle_reaches([0.5, 32.5, -0.5], viewer, false));
        assert!(particle_reaches([0.5, 40.0, -0.5], viewer, false));
        assert!(particle_reaches([128.5, 64.5, -0.5], viewer, true));
        assert!(particle_reaches([512.499, 64.5, -0.5], viewer, true));
        assert!(!particle_reaches([512.5, 64.5, -0.5], viewer, true));
        assert!(!particle_reaches([0.5, -447.5, -0.5], viewer, true));
    }

    #[test]
    fn exact_playsound_feedback_names_one_listener_or_counts_multiple() {
        let sound = common_command_sound("block.note_block.harp").unwrap();
        assert_eq!(
            playsound_feedback(&sound, 1, "Example").to_plain(),
            "commands.playsound.success.single minecraft:block.note_block.harp Example"
        );
        assert_eq!(
            playsound_feedback(&sound, 4, "NotDisclosed").to_plain(),
            "commands.playsound.success.multiple minecraft:block.note_block.harp 4"
        );
    }

    #[test]
    fn playsound_accepts_common_registry_names_and_checks_closed_radius() {
        assert!(common_command_sound("block.note_block.harp").is_some());
        assert!(common_command_sound("minecraft:block.note_block.harp").is_some());
        assert!(common_command_sound("mod:block.note_block.harp").is_none());
        assert!(common_command_sound("missing.synth.sound").is_none());
        let ordinary = parse_sound_options([0.0; 3], &[]).unwrap();
        assert_eq!(
            command_sound_delivery(ordinary, [16.0, 0.0, 0.0]),
            Some(([0.0; 3], 1.0))
        );
        assert!(command_sound_delivery(ordinary, [0.0, 16.01, 0.0]).is_none());
        assert!(command_sound_delivery(ordinary, [12.0, 12.0, 0.0]).is_none());
        let optional = parse_sound_options([12.0, 64.0, 12.0], &["0", "~", "~2", "2", "0.5", ".1"]).unwrap();
        assert_eq!(optional.source, [0.5, 64.0, 14.0]);
        assert_eq!(optional.pitch, 0.5);
        assert_eq!(
            command_sound_delivery(optional, [32.5, 64.0, 14.0]),
            Some((optional.source, 2.0))
        );
        assert_eq!(
            command_sound_delivery(optional, [40.5, 64.0, 14.0]),
            Some(([38.5, 64.0, 14.0], 0.1))
        );
        for bad in [
            &["^", "^", "^"][..],
            &["0", "0", "0", "NaN"],
            &["0e0", "0", "0"],
            &["0", "0", "0", "1e0"],
            &["0", "0", "0", "4.01"],
            &["0", "0", "0", "1", "3"],
            &["0", "0", "0", "1", "1", "1.01"],
        ] {
            assert!(parse_sound_options([0.0; 3], bad).is_none());
        }
    }

    #[test]
    fn exact_stopsound_feedback_preserves_filter_order_in_all_four_forms() {
        let sound = common_command_sound("block.note_block.harp").unwrap();
        for (category, id, expected) in [
            (None, None, "commands.stopsound.success.sourceless.any"),
            (
                Some(SoundCategory::Music),
                None,
                "commands.stopsound.success.source.any music",
            ),
            (
                None,
                Some(&sound),
                "commands.stopsound.success.sourceless.sound minecraft:block.note_block.harp",
            ),
            (
                Some(SoundCategory::Player),
                Some(&sound),
                "commands.stopsound.success.source.sound minecraft:block.note_block.harp player",
            ),
        ] {
            assert_eq!(stopsound_feedback(category, id).to_plain(), expected);
        }
    }

    #[test]
    fn stop_sound_parses_optional_common_category_and_bounded_identifier() {
        assert_eq!(parse_stop_sound(&[]), Some((None, None)));
        assert_eq!(
            parse_stop_sound(&["block"]),
            Some((Some(SoundCategory::Block), None))
        );
        let (source, sound) = parse_stop_sound(&["*", "block.note_block.harp"]).unwrap();
        assert_eq!(source, None);
        assert_eq!(sound.unwrap().as_str(), "minecraft:block.note_block.harp");
        for bad in [
            &["*"][..],
            &["ui"],
            &["*", "bad:"],
            &["*", "Bad"],
            &["block", "good", "extra"],
        ] {
            assert!(parse_stop_sound(bad).is_none());
        }
        assert!(parse_stop_sound(&["*", &"a".repeat(257)]).is_none());
    }

    #[test]
    fn score_comparison_is_signed_and_does_not_subtract_values() {
        for (lhs, rhs) in [(i32::MIN, i32::MAX), (0, 0), (i32::MAX, i32::MIN)] {
            let expected = [lhs < rhs, lhs <= rhs, lhs == rhs, lhs > rhs, lhs >= rhs];
            assert_eq!(
                SCORE_COMPARISONS.map(|op| score_comparison(op, lhs, rhs)),
                expected.map(Some)
            );
        }
        assert_eq!(score_comparison("!=", 1, 2), None);
    }

    #[test]
    fn score_ranges_are_signed_inclusive_and_never_treat_invalid_as_unbounded() {
        assert_eq!(score_range("-7"), Some(-7..=-7));
        assert_eq!(score_range("-7..7"), Some(-7..=7));
        assert_eq!(score_range("..-2147483648"), Some(i32::MIN..=i32::MIN));
        assert_eq!(score_range("2147483647.."), Some(i32::MAX..=i32::MAX));
        for raw in ["", "..", "3..2", "1...2", "+2", "2147483648..", "..-2147483649"] {
            assert_eq!(score_range(raw), None, "{raw}");
        }
    }

    #[test]
    fn random_value_checks_signed_endpoints_and_uses_inclusive_bounds() {
        for v in [i32::MIN, -9, 0, 7, i32::MAX] {
            let raw = format!("{v}..{v}");
            assert_eq!(random_value(random_value_range(&raw).unwrap()), v);
        }
        let full = random_value_range("-2147483648..2147483647").unwrap();
        assert_eq!(full, i32::MIN..=i32::MAX);
        let _ = random_value(full);
        let small = random_value_range("-4..-3").unwrap();
        for _ in 0..64 {
            assert!(small.contains(&random_value(small.clone())));
        }
        for raw in [
            "7",
            "..",
            "..1",
            "1..",
            "2..1",
            "1...2",
            "1..2..3",
            "1..2.0",
            "1..2147483648",
            "-2147483649..0",
        ] {
            assert_eq!(random_value_range(raw), None, "{raw}");
        }
    }

    #[test]
    fn public_roll_requires_two_results_and_a_vanilla_signed_width() {
        assert_eq!(random_roll_range("-2..-1"), Some(-2..=-1));
        assert_eq!(random_roll_range("-2147483648..-2"), Some(i32::MIN..=-2));
        assert_eq!(random_roll_range("1..2147483647"), Some(1..=i32::MAX));
        for text in [
            "0..0",
            "-2147483648..-1",
            "0..2147483647",
            "-2147483648..2147483647",
            "2..1",
            "1..6..7",
        ] {
            assert_eq!(random_roll_range(text), None, "{text}");
        }
    }

    #[test]
    fn plugin_status_names_require_operator_and_are_not_vanilla() {
        for name in ["plugins", "pl"] {
            assert_eq!(command_label(name), name);
            assert!(!has_vanilla_namespace(name));
            let qualified = format!("minecraft:{name}");
            assert_eq!(command_label(&qualified), qualified);
            for level in 0..=4 {
                let roots = options(level, &[], Vec::new, |_| Vec::new());
                assert_eq!(roots.iter().any(|root| root == name), level >= 2);
            }
        }
        assert_eq!(command_label("minecraft:version"), "version");
    }

    #[test]
    fn stop_rejects_all_nonblank_suffixes() {
        for suffix in ["", " ", "\t  "] {
            assert!(valid_stop_suffix(suffix));
        }
        for suffix in [" now", " --force", " true", " \t x", " extra words"] {
            assert!(!valid_stop_suffix(suffix));
        }
    }

    #[test]
    fn help_command_suggestions_filter_permissions_and_include_aliases() {
        for level in 0..=4 {
            let actual = options(level, &["help"], Vec::new, |_| Vec::new());
            assert!(actual.iter().any(|name| name == "tell"));
            assert_eq!(actual.iter().any(|name| name == "seed"), level >= 2);
            assert_eq!(actual.iter().any(|name| name == "op"), level >= 3);
            assert_eq!(actual.iter().any(|name| name == "stop"), level >= 4);
        }
    }

    #[test]
    fn weather_feedback_matches_vanilla_translation_on_all_protocols() {
        use super::super::weather::Kind;
        for (kind, key) in [
            (Kind::Clear, "commands.weather.set.clear"),
            (Kind::Rain, "commands.weather.set.rain"),
            (Kind::Thunder, "commands.weather.set.thunder"),
        ] {
            assert_eq!(weather_success(kind, false).to_plain(), "Weather updated.");
            for version in morecore_types::ProtocolVersion::ALL {
                let wire = weather_success(kind, true).to_json(version);
                let value: serde_json::Value = serde_json::from_str(&wire).unwrap();
                assert_eq!(value["translate"].as_str(), Some(key));
                assert!(value.get("with").is_none());
            }
        }
    }

    #[test]
    fn weather_durations_keep_bare_seconds_and_accept_explicit_units() {
        for (raw, ticks) in [
            ("1", 20),
            ("+1", 20),
            ("3600", 72_000),
            ("1t", 1),
            ("2s", 40),
            ("0.125s", 3),
            ("0.025s", 1),
            (".25d", 6000),
            ("72000t", 72_000),
            ("3d", 72_000),
        ] {
            assert_eq!(weather_duration(raw), Some(ticks), "{raw}");
        }
        for raw in [
            "",
            "0",
            "0t",
            "-2",
            "1.5",
            "0.499t",
            "0.0249s",
            "3601",
            "72001t",
            "3.01d",
            "4294967295",
            "9999999999999d",
            "day",
            "1S",
            "1e2s",
        ] {
            assert_eq!(weather_duration(raw), None, "{raw}");
        }
    }

    #[test]
    fn clock_duration_exact_decimal_rounding_and_i64_bound() {
        for (raw, ticks) in [
            ("0", 0),
            ("+12", 12),
            ("20t", 20),
            ("3s", 60),
            (".25d", 6000),
            ("0.125s", 3),
            ("0.124999999999999999s", 2),
            ("1.5", 2),
            ("0.499t", 0),
            ("9223372036854775807", i64::MAX),
            ("9223372036854775807.49t", i64::MAX),
        ] {
            assert_eq!(clock_time(raw, false), Some(ticks), "{raw}");
        }
        for raw in [
            "",
            ".",
            "s",
            "-1",
            "-0.1t",
            "1.2.3s",
            "1e2s",
            "2S",
            "9223372036854775807.5t",
            "9223372036854775808",
            "9223372036854775807d",
            ".0000000000000000001s",
            "1ms",
        ] {
            assert_eq!(clock_time(raw, true), None, "{raw}");
        }
    }

    #[test]
    fn clock_tree_has_executable_presets_only_under_set() {
        use morecore_protocol::packets::commands::NodeKind;

        let tree = tree_for(2);
        let literal = |parent: usize, expected: &str| {
            tree.nodes[parent].children.iter().copied().find_map(|id| {
                let id = id as usize;
                matches!(&tree.nodes[id].kind, NodeKind::Literal(name) if name == expected).then_some(id)
            })
        };
        let time = literal(0, "time").unwrap();
        let set = literal(time, "set").unwrap();
        let add = literal(time, "add").unwrap();
        assert_eq!(
            options(2, &["time", "set"], Vec::new, |_| Vec::new()),
            ["day", "noon", "night", "midnight"]
        );
        for name in ["day", "noon", "night", "midnight"] {
            assert!(tree.nodes[literal(set, name).unwrap()].executable);
            assert!(literal(add, name).is_none());
        }
        assert!(tree.nodes[set].children.iter().any(|&id| {
            let node = &tree.nodes[id as usize];
            node.executable && matches!(&node.kind, NodeKind::Argument { .. })
        }));
    }

    #[test]
    fn clock_presets_are_set_only_and_numeric_durations_are_shared() {
        for (raw, ticks) in [
            ("day", 1000),
            ("noon", 6000),
            ("night", 13000),
            ("midnight", 18000),
        ] {
            assert_eq!(clock_time(raw, true), Some(ticks));
            assert_eq!(clock_time(raw, false), None);
        }
        assert_eq!(clock_time("0.125s", true), clock_time("0.125s", false));
    }

    #[test]
    fn title_times_parse_supported_units_and_reject_bad_inputs() {
        for (input, expected) in [("0", 0), ("3t", 3), ("2s", 40), (".1s", 2), ("3d", 72_000)] {
            assert_eq!(title_time(input), Some(expected), "{input}");
        }
        for invalid in ["", "-1", "3m", "1e2", "NaN", "4d", "72001", "1.2.3", "т"] {
            assert_eq!(title_time(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn title_phase_times_round_decimal_halves_without_float_drift() {
        for (raw, ticks) in [
            ("0.000562499999999999d", 13),
            ("0.0005625d", 14),
            ("0.000562500000000001d", 14),
            ("0.125s", 3),
            ("71999.5t", 72_000),
        ] {
            assert_eq!(title_time(raw), Some(ticks), "{raw}");
        }
        for raw in ["+1t", "72000.5t", "0.0005625000000000001d"] {
            assert_eq!(title_time(raw), None, "{raw}");
        }
    }

    #[test]
    fn bounded_component_fonts_are_normalized_without_enabling_events() {
        let t = parse_tellraw(
            r#"{"text":"font","font":"alt","extra":[{"text":"child","font":"pack:icons/tool"}]}"#,
        )
        .expect("bounded resource identifiers");
        assert_eq!(t.style.font.as_deref(), Some("minecraft:alt"));
        assert_eq!(t.extra[0].style.font.as_deref(), Some("pack:icons/tool"));
        for invalid in [
            r#"{"text":"x","font":false}"#,
            r#"{"text":"x","font":"minecraft:"}"#,
            r#"{"text":"x","font":"Bad:font"}"#,
            r#"{"text":"x","font":"pack:two:colons"}"#,
            r#"{"text":"x","font":"alt","click_event":{"action":"run_command","command":"/stop"}}"#,
        ] {
            assert!(parse_tellraw(invalid).is_none());
        }
        let oversized = format!(r#"{{"text":"x","font":"{}"}}"#, "x".repeat(129));
        assert!(parse_tellraw(&oversized).is_none());
    }

    #[test]
    fn tellraw_accepts_only_bounded_literal_text_and_style() {
        let t = parse_tellraw(
            r##"{"text":"hey","color":"#12ab34","bold":true,"extra":["!",{"text":"n","italic":true}]}"##,
        )
        .expect("literal styled component");
        assert_eq!(t.to_plain(), "hey!n");
        assert_eq!(t.style.bold, Some(true));
        assert_eq!(t.style.color, Some(morecore_text::Color::Rgb(0x12ab34)));
        assert_eq!(t.extra[1].style.italic, Some(true));
        for invalid in [
            r#"{"selector":"@a"}"#,
            r#"{"text":"x","click_event":{"action":"run_command","command":"/stop"}}"#,
            r#"{"text":"x","extra":[{"text":"y","hoverEvent":{"action":"show_text","value":"x"}}]}"#,
            r#"{"text":"x","bold":"true"}"#,
            r#"{"text":"x","color":"unknown"}"#,
            r#"{"text":"x","extra":"y"}"#,
            r#"[]"#,
            r#"["valid", {"selector":"@a"}]"#,
            r#"["valid", {"text":"x","click_event":{"action":"run_command","command":"/stop"}}]"#,
            r#""a\u0000b""#,
        ] {
            assert!(parse_tellraw(invalid).is_none(), "{invalid}");
        }
        let mut nested = r#""x""#.to_owned();
        for _ in 0..9 {
            nested = format!(r#"{{"text":"","extra":[{nested}]}}"#);
        }
        assert!(parse_tellraw(&nested).is_none());
        let children = vec![r#""x""#; 64].join(",");
        assert!(parse_tellraw(&format!(r#"{{"text":"","extra":[{children}]}}"#)).is_none());
        assert!(parse_tellraw(&format!(r#""{}""#, "x".repeat(4096))).is_none());
    }

    #[test]
    fn text_component_arrays_append_siblings_to_the_styled_first_component() {
        let t = parse_tellraw(r#"[{"text":"root","bold":true,"extra":[" old"]},[" nested", " suffix"],{"text":" final","color":"gold","bold":false}]"#)
            .expect("bounded literal array");
        assert_eq!(t.to_plain(), "root old nested suffix final");
        assert_eq!(t.style.bold, Some(true));
        assert_eq!(t.extra[1].style.bold, None); // Inherits bold rather than resetting it.
        assert_eq!(t.extra[1].extra.len(), 1);
        assert_eq!(t.extra[2].style.bold, Some(false));

        let children = vec![r#""x""#; 63].join(",");
        assert!(parse_tellraw(&format!("[{children}]")).is_some());
        assert!(parse_tellraw(&format!(r#"[{children},"x"]"#)).is_none());
        let mut deep = r#""x""#.to_owned();
        for _ in 0..9 {
            deep = format!("[{deep}]");
        }
        assert!(parse_tellraw(&deep).is_none());
    }

    #[test]
    fn tellraw_tree_and_suggestions_require_level_two() {
        use morecore_protocol::packets::commands::NodeKind;

        for level in 0..=4 {
            let tree = tree_for(level);
            assert_eq!(
                tree.nodes[0].children.iter().any(|&id| {
                    matches!(&tree.nodes[id as usize].kind, NodeKind::Literal(name) if name == "tellraw")
                }),
                level >= 2
            );
            let targets = options(
                level,
                &["tellraw"],
                || vec!["Admin"],
                |_| panic!("no access data"),
            );
            assert_eq!(
                targets,
                if level >= 2 {
                    vec!["Admin", "@a", "@s"]
                } else {
                    Vec::new()
                }
            );
        }
    }

    #[test]
    fn difficulty_tree_is_level_two_with_all_four_names() {
        use morecore_protocol::packets::commands::NodeKind;

        for level in 0..=4 {
            let tree = tree_for(level);
            let difficulty = tree.nodes[0]
                .children
                .iter()
                .map(|&id| &tree.nodes[id as usize])
                .find(|node| matches!(&node.kind, NodeKind::Literal(name) if name == "difficulty"));
            assert_eq!(difficulty.is_some(), level >= 2);
            if let Some(node) = difficulty {
                assert!(node.executable);
                let children = node.children.iter().map(|&id| &tree.nodes[id as usize]);
                assert_eq!(children.filter(|n| n.executable &&
                    matches!(&n.kind, NodeKind::Literal(name) if DIFFICULTIES.contains(&name.as_str()))
                ).count(), 4);
            }
            let candidates = options(level, &[], Vec::new, |_| panic!("no access data for roots"));
            assert_eq!(candidates.iter().any(|name| name == "difficulty"), level >= 2);
        }
        for (id, name) in ["peaceful", "easy", "normal", "hard"].into_iter().enumerate() {
            assert_eq!(
                difficulty_query(id as u8).to_plain(),
                format!("commands.difficulty.query options.difficulty.{name}")
            );
        }
    }

    #[test]
    fn seed_declaration_and_root_suggestions_require_level_two() {
        use morecore_protocol::packets::commands::NodeKind;

        for level in 0..=4 {
            let tree = tree_for(level);
            let seed = tree.nodes[0]
                .children
                .iter()
                .map(|&id| &tree.nodes[id as usize])
                .find(|node| matches!(&node.kind, NodeKind::Literal(name) if name == "seed"));
            assert_eq!(seed.is_some(), level >= 2);
            if let Some(node) = seed {
                assert!(node.executable && node.children.is_empty());
            }
            let candidates = options(level, &[], Vec::new, |_| panic!("no access data for roots"));
            assert_eq!(candidates.iter().any(|name| name == "seed"), level >= 2);
        }
    }

    #[test]
    fn access_suggestion_provider_only_runs_for_operator_target_commands() {
        use morecore_protocol::packets::commands::NodeKind;

        for level in 0..=4 {
            let tree = tree_for(level);
            let root_names: Vec<_> = tree.nodes[0]
                .children
                .iter()
                .filter_map(|&node| match &tree.nodes[node as usize].kind {
                    NodeKind::Literal(name) => Some(name.as_str()),
                    _ => None,
                })
                .collect();
            for name in ["whitelist", "banlist", "ban", "pardon", "pardon-ip"] {
                assert_eq!(root_names.contains(&name), level >= 3, "{level}: {name}");
            }
            for (tokens, wanted) in [
                (&["whitelist", "remove"][..], AccessTargetHints::Whitelist),
                (&["minecraft:pardon"][..], AccessTargetHints::BannedPlayers),
            ] {
                let found = options(
                    level,
                    tokens,
                    || panic!("no online names for ACL removals"),
                    |list| {
                        assert!(level >= 3, "permission boundary crossed");
                        assert_eq!(list, wanted);
                        vec!["MatchedOffline".into()]
                    },
                );
                assert_eq!(
                    found,
                    if level >= 3 {
                        vec!["MatchedOffline".to_owned()]
                    } else {
                        Vec::new()
                    }
                );
            }
        }

        let no_records = |_| panic!("ban, whitelist add and pardon-ip must not expose ACL records");
        assert_eq!(options(3, &["ban"], || vec!["Online"], no_records), ["Online"]);
        assert_eq!(
            options(3, &["whitelist", "add"], || vec!["Online"], no_records),
            ["Online"]
        );
        assert!(options(3, &["pardon-ip"], Vec::new, no_records).is_empty());
        assert_eq!(options(3, &["banlist"], Vec::new, no_records), ["players", "ips"]);
    }

    #[test]
    fn pregen_is_only_advertised_to_level_three_and_up() {
        use morecore_protocol::packets::commands::NodeKind;

        for level in 0..=4 {
            let options_at = |prefix| {
                options(
                    level,
                    prefix,
                    || panic!("not player-name arguments"),
                    |_| panic!("not access target arguments"),
                )
            };
            let t = tree_for(level);
            let literal = |node: usize, name: &str| {
                t.nodes.iter().enumerate().find(|(i, n)| {
                    t.nodes[node].children.contains(&(*i as u32))
                        && matches!(&n.kind, NodeKind::Literal(s) if s == name)
                })
            };
            assert_eq!(options_at(&[]).contains(&"morecore".to_owned()), level >= 3);
            let root = literal(0usize, "morecore");
            assert_eq!(root.is_some(), level >= 3);
            if let Some((root, n)) = root {
                assert!(!n.executable);
                let (pregen, n) = literal(root, "pregen").unwrap();
                assert!(!n.executable);
                assert!(literal(pregen, "status").unwrap().1.executable);
                assert!(literal(pregen, "cancel").unwrap().1.executable);
                assert!(n.children.iter().any(|&i| {
                    let child = &t.nodes[i as usize];
                    child.executable
                        && matches!(&child.kind, NodeKind::Argument {
                            name,
                            parser: Parser::Integer { min: Some(1), max: Some(64) },
                            suggestions: None,
                        } if name == "radius")
                }));
                assert_eq!(
                    options_at(&["morecore"]),
                    [
                        "pregen",
                        "dimension",
                        "storage",
                        "version",
                        "regions",
                        "threads",
                        "stats",
                        "test-item",
                        "test-chicken",
                        "test-stand",
                        "test-pickaxe",
                        "test-hoe"
                    ]
                );
                assert!(literal(root, "storage").unwrap().1.executable);
                assert!(literal(root, "threads").unwrap().1.executable);
                let (stats, stats_node) = literal(root, "stats").unwrap();
                assert!(stats_node.executable);
                assert!(literal(stats, "queues").unwrap().1.executable);
                assert_eq!(options_at(&["morecore", "stats"]), ["queues"]);
                assert_eq!(
                    options_at(&["morecore", "test-chicken"]),
                    ["spawn", "remove", "step", "wander", "peck", "glow", "spar"]
                );
                assert_eq!(
                    options_at(&["morecore", "test-chicken", "wander"]),
                    [
                        "on", "off", "avoid", "climb", "follow", "navigate", "lure", "tether"
                    ]
                );
                assert_eq!(
                    options_at(&["morecore", "test-chicken", "step"]),
                    super::super::passive_fixture::STEP_NAMES,
                );
                let (passive, node) = literal(root, "test-chicken").unwrap();
                assert!(!node.executable);
                assert!(literal(passive, "spawn").unwrap().1.executable);
                assert!(literal(passive, "remove").unwrap().1.executable);
                assert_eq!(options_at(&["morecore", "dimension"]), DIMENSION_NAMES);
                let (dimension, dim_node) = literal(root, "dimension").unwrap();
                assert!(!dim_node.executable);
                for name in DIMENSION_NAMES {
                    let (_, node) = literal(dimension, name).unwrap();
                    assert!(node.executable);
                    assert!(node.children.iter().any(|&i| matches!(
                        &t.nodes[i as usize].kind,
                        NodeKind::Argument { name, suggestions: Some(provider), .. }
                            if name == "player" && *provider == "minecraft:ask_server"
                    ) && t.nodes[i as usize].executable));
                }
                assert_eq!(
                    options(
                        level,
                        &["morecore", "dimension", "nether"],
                        || vec!["Steve"],
                        |_| Vec::new()
                    ),
                    ["Steve"]
                );
                assert_eq!(
                    options_at(&["morecore", "pregen"]),
                    ["status", "cancel", "at", "audit"]
                );
            } else {
                assert!(options_at(&["morecore"]).is_empty());
                assert!(options_at(&["morecore", "pregen"]).is_empty());
                assert!(options_at(&["morecore", "dimension"]).is_empty());
            }
        }
    }

    #[test]
    fn dimension_parses_default_self_and_one_optional_explicit_player() {
        for (name, dimension) in DIMENSION_NAMES.iter().zip(Dimension::ALL) {
            assert_eq!(parse_dimension(&["dimension", name]), Some((dimension, None)));
            assert_eq!(
                parse_dimension(&["dimension", name, "Alex"]),
                Some((dimension, Some("Alex")))
            );
        }
        assert_eq!(parse_dimension(&["dimension"]), None);
        assert_eq!(parse_dimension(&["dimension", "moon"]), None);
        assert_eq!(parse_dimension(&["dimension", "nether", "Alex", "Steve"]), None);
    }

    #[test]
    fn pregen_parses_only_the_requested_forms() {
        use PregenRequest::*;

        assert_eq!(parse_pregen(&["pregen", "audit", "1"]), Some(Audit(1, None)));
        assert_eq!(
            parse_pregen(&["pregen", "audit", "at", "-32", "63", "1"]),
            Some(Audit(1, Some(ChunkPos::new(-32, 63))))
        );
        assert_eq!(parse_pregen(&["pregen", "audit", "0"]), None);
        assert_eq!(parse_pregen(&["pregen", "status"]), Some(Status));
        assert_eq!(parse_pregen(&["pregen", "cancel"]), Some(Cancel));
        assert_eq!(parse_pregen(&["pregen", "1"]), Some(Start(1, None)));
        assert_eq!(parse_pregen(&["pregen", "64"]), Some(Start(64, None)));
        assert_eq!(parse_pregen(&["pregen", "14"]), Some(Start(14, None)));
        assert_eq!(
            parse_pregen(&["pregen", "at", "-32", "63", "1"]),
            Some(Start(1, Some(ChunkPos::new(-32, 63))))
        );
        for args in [
            &["pregen", "at", "+1", "0", "1"][..],
            &["pregen", "at", "2147483648", "0", "1"][..],
            &["pregen", "at", "1.5", "0", "1"][..],
            &["pregen", "at", "0", "0", "65"][..],
        ] {
            assert_eq!(parse_pregen(args), None);
        }
        for bad in ["0", "65", "-1", "+1", "1.5", "2147483648", "statusx", ""] {
            assert_eq!(parse_pregen(&["pregen", bad]), None, "{bad}");
        }
        for args in [
            &[][..],
            &["pregen"][..],
            &["pregen", "cancel", "now"][..],
            &["other", "0"][..],
        ] {
            assert_eq!(parse_pregen(args), None);
        }
    }

    #[test]
    fn named_teleport_binds_self_only_to_the_issuing_player() {
        let find = |name: &str| match name {
            "A" => Some(1),
            "B" => Some(2),
            _ => None,
        };
        assert_eq!(named_teleport_players(&["@s", "B"], Some(3), find), Some((3, 2)));
        assert_eq!(named_teleport_players(&["A", "@s"], Some(3), find), Some((1, 3)));
        assert_eq!(named_teleport_players(&["B"], Some(3), find), Some((3, 2)));
        assert_eq!(named_teleport_players(&["@s"], Some(3), find), Some((3, 3)));
        assert_eq!(named_teleport_players(&["A", "B"], None, find), Some((1, 2)));
        for args in [
            ["@s", "B"],
            ["A", "@s"],
            ["@a", "B"],
            ["A", "@p"],
            ["A", "Missing"],
        ] {
            assert_eq!(named_teleport_players(&args, None, find), None);
        }
        assert_eq!(named_teleport_players(&["B"], None, find), None);
        let suggest = |level, args: &[&str]| options(level, args, || vec!["A", "B"], |_| Vec::new());
        assert_eq!(suggest(2, &["tp", "a"]), ["A", "B", "@s"]);
        assert_eq!(suggest(2, &["tp", "@s"]), ["A", "B", "@s"]);
        assert!(suggest(0, &["tp", "A"]).is_empty());
        for invalid in ["@p", "Absent", "~1", "^1", "3"] {
            assert!(suggest(2, &["tp", invalid]).is_empty());
        }
    }

    #[test]
    fn coordinate_teleport_resolves_from_the_command_source_and_checks_world_bounds() {
        let origin = [12.5, 65.0, -3.0];
        assert_eq!(
            teleport_coordinates(["~2", "~", "4"], origin),
            Ok([14.5, 65.0, 4.0])
        );
        assert_eq!(
            teleport_coordinates(["29999999", "~", "~"], origin),
            Ok([29_999_999.0, 65.0, -3.0])
        );
        assert_eq!(
            teleport_coordinates(["30000000", "~", "~"], origin),
            Err("Coordinates outside the world")
        );
        assert_eq!(
            teleport_coordinates(["~", "~", "NaN"], origin),
            Err("Invalid coordinates")
        );
    }

    #[test]
    fn named_teleport_rotation_uses_source_not_target_and_preserves_when_omitted() {
        let source = (40.0, -25.0);
        let target = (-160.0, 44.0);
        assert_eq!(teleport_destination_rotation(None, source, target), Ok(target));
        assert_eq!(
            teleport_destination_rotation(Some(["~10", "~5"]), source, target),
            Ok((50.0, -20.0))
        );
        assert_eq!(
            teleport_destination_rotation(Some(["375", "-100"]), source, target),
            Ok((15.0, -90.0))
        );
        assert_eq!(
            teleport_destination_rotation(Some(["NaN", "0"]), source, target),
            Err("Invalid yaw or pitch.")
        );
    }

    #[test]
    fn facing_points_use_source_coordinates_and_target_feet() {
        let source = [0.5, 64.0, 0.5];
        let feet = [4.5, 64.0, 0.5];
        assert_eq!(
            rotate_facing_coordinates(["4", "64", "4"], source),
            Ok([4.5, 64.0, 4.5])
        );
        assert_eq!(
            rotate_facing_coordinates(["4.0", "64", "4.0"], source),
            Ok([4.0, 64.0, 4.0])
        );
        assert_eq!(rotate_facing_angles(feet, [4.5, 64.0, 4.5]), (0.0, -0.0));
        assert_eq!(rotate_facing_angles(feet, [4.5, 68.0, 0.5]), (-90.0, -90.0));
        let relative = rotate_facing_coordinates(["~", "~4", "~"], source).unwrap();
        assert_eq!(rotate_facing_angles(feet, relative), (90.0, -45.0));
        for raw in ["^", "NaN", "1e2", "+2", "30000000"] {
            assert!(rotate_facing_coordinates([raw, "64", "0"], source).is_err());
        }
    }

    #[test]
    fn rotate_facing_local_uses_source_basis_and_target_feet() {
        let origin = [0.5, 64.0, 0.5];
        let feet = [4.5, 64.0, 0.5];
        assert_eq!(
            rotate_facing_pose(["^4", "^4", "^4"], origin, (0.0, 0.0), feet),
            Ok((0.0, -45.0))
        );
        let (yaw, pitch) = rotate_facing_pose(["^", "^", "^4"], origin, (90.0, -30.0), feet).unwrap();
        assert!((yaw - 90.0).abs() < 1e-5);
        assert!((pitch + 15.0).abs() < 1e-5);
        assert!(rotate_facing_pose(["^", "~", "^1"], origin, (0.0, 0.0), feet).is_err());
        assert_eq!(
            rotate_facing_pose(["^30000000", "^", "^"], origin, (0.0, 0.0), feet),
            Err("Coordinates outside the world")
        );
    }

    #[test]
    fn exact_personal_spawn_pitch_requires_full_coordinates_and_absolute_angle() {
        assert_eq!(
            personal_spawn_arguments(&["@s", "1", "4", "2", "30.5", "-80.25"], true),
            Ok(("@s", ["1", "4", "2"], [30.5, -80.25]))
        );
        assert_eq!(
            personal_spawn_arguments(&["Player", "~", "4", "2", "30.5"], false),
            Ok(("Player", ["~", "4", "2"], [30.5, 0.0]))
        );
        for pitch in ["~2", "90.25", "NaN", "1e1"] {
            assert!(matches!(
                personal_spawn_arguments(&["Player", "1", "4", "2", "30.5", pitch], false),
                Err(Some(_))
            ));
        }
        assert_eq!(
            personal_spawn_arguments(&["Player", "1", "4", "2", "30", "5", "extra"], false),
            Err(None)
        );
    }

    #[test]
    fn personal_spawn_preserves_implicit_forms_and_requires_full_coordinates_for_yaw() {
        assert_eq!(
            personal_spawn_arguments(&[], true),
            Ok(("@s", ["~"; 3], [0.0, 0.0]))
        );
        assert_eq!(personal_spawn_arguments(&[], false), Err(None));
        assert_eq!(
            personal_spawn_arguments(&["Player"], false),
            Ok(("Player", ["~"; 3], [0.0, 0.0]))
        );
        assert_eq!(
            personal_spawn_arguments(&["@s", "~", "4", "-5", "-72.5"], true),
            Ok(("@s", ["~", "4", "-5"], [-72.5, 0.0]))
        );
        assert_eq!(personal_spawn_arguments(&["Player", "45"], true), Err(None));
        assert!(matches!(
            personal_spawn_arguments(&["Player", "1", "4", "1", "~5"], false),
            Err(Some(_))
        ));
    }

    #[test]
    fn world_spawn_pitch_accepts_only_bounded_absolute_decimal_angles() {
        for (raw, value) in [("-90", -90.0), ("24.5", 24.5), (".25", 0.25), ("90", 90.0)] {
            assert_eq!(world_spawn_pitch(raw), Some(value));
        }
        for raw in ["~", "^1", "", "1e1", "NaN", "inf", "90.00000001", "-90.25", "180"] {
            assert_eq!(world_spawn_pitch(raw), None, "{raw}");
        }
        assert_eq!(world_spawn_yaw("180"), Some(180.0));
    }

    #[test]
    fn world_spawn_yaw_accepts_only_bounded_absolute_decimal_angles() {
        for (raw, value) in [("-180", -180.0), ("72.5", 72.5), (".25", 0.25), ("180", 180.0)] {
            assert_eq!(world_spawn_yaw(raw), Some(value));
        }
        for raw in [
            "~", "~1", "^1", "", "1e2", "NaN", "inf", "180.25", "-180.25", "1.2.3",
        ] {
            assert_eq!(world_spawn_yaw(raw), None, "{raw}");
        }
    }

    #[test]
    fn local_teleport_uses_source_axes_and_rejects_mixed_or_overflowing_coordinates() {
        let origin = [12.0, 64.0, -5.0];
        let near = |observed: [f64; 3], expected: [f64; 3]| {
            assert!(observed.iter().zip(expected).all(|(&a, b)| (a - b).abs() < 1e-10));
        };
        near(
            teleport_coordinate_basis(["^2", "^3", "^4"], origin, (0.0, 0.0)).unwrap(),
            [14.0, 67.0, -1.0],
        );
        near(
            teleport_coordinate_basis(["^2", "^3", "^4"], origin, (90.0, 0.0)).unwrap(),
            [8.0, 67.0, -3.0],
        );
        near(
            teleport_coordinate_basis(["^", "^", "^4"], origin, (0.0, -90.0)).unwrap(),
            [12.0, 68.0, -5.0],
        );
        near(
            teleport_coordinate_basis(["^", "^-.5", "^"], origin, (0.0, 0.0)).unwrap(),
            [12.0, 63.5, -5.0],
        );
        for raw in [
            ["^2", "~", "^"],
            ["^NaN", "^", "^"],
            ["^1e3", "^", "^"],
            ["^30000000", "^", "^"],
        ] {
            assert!(
                teleport_coordinate_basis(raw, origin, (0.0, 0.0)).is_err(),
                "{raw:?}"
            );
        }
        assert_eq!(
            teleport_coordinate_basis(["~2", "~", "4"], origin, (90.0, -45.0)),
            Ok([14.0, 64.0, 4.0])
        );
    }

    #[test]
    fn coordinate_teleport_rotation_resolves_relative_angles_and_rejects_nonfinite() {
        assert_eq!(teleport_rotation(["450", "-15"], 0.0, 0.0), Some((90.0, -15.0)));
        assert_eq!(teleport_rotation(["~10", "~"], 175.0, 15.0), Some((-175.0, 15.0)));
        assert_eq!(teleport_rotation(["~", "~120"], 0.0, 20.0), Some((0.0, 90.0)));
        assert_eq!(teleport_rotation(["NaN", "0"], 0.0, 0.0), None);
        assert_eq!(teleport_rotation(["0", "~inf"], 0.0, 0.0), None);
        assert_eq!(teleport_rotation(["^5", "0"], 0.0, 0.0), None);
    }

    #[test]
    fn coordinate_teleport_accepts_self_without_enabling_other_selectors() {
        for target in ["@s", "Player_1"] {
            assert!(coordinate_teleport_target(target), "{target}");
        }
        for target in ["@a", "@e", "@p", "@r", "@s[limit=1]", "~", "^", ""] {
            assert!(!coordinate_teleport_target(target), "{target}");
        }
    }

    #[test]
    fn decimal_command_positions_and_angles_share_token_rules() {
        let origin = [12.0, 64.0, -3.0];
        for token in ["", "+1", "~+1", "1e2", "~1e2"] {
            assert!(teleport_coordinate_basis([token, "64", "0"], origin, (0.0, 0.0)).is_err());
            assert!(rotate_facing_coordinates([token, "64", "0"], origin).is_err());
            assert_eq!(teleport_rotation([token, "0"], 0.0, 0.0), None);
            assert!(parse_sound_options(origin, &[token, "64", "0"]).is_none());
        }
        assert_eq!(teleport_rotation(["~", "~-.5"], 23.0, 1.0), Some((23.0, 0.5)));
        assert_eq!(
            rotate_facing_coordinates(["-1", "~", "2"], origin),
            Ok([-0.5, 64.0, 2.5])
        );
    }

    #[test]
    fn coordinates() {
        assert_eq!(parse_coord("~", 5.0), Some(5.0));
        assert_eq!(parse_coord("~-2.5", 5.0), Some(2.5));
        assert_eq!(parse_coord("10", 5.0), Some(10.0));
        assert_eq!(parse_coord("abc", 5.0), None);
        assert_eq!(parse_coord("NaN", 5.0), None);
    }
}
