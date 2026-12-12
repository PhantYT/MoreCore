//! Declare Commands: the command tree clients use for suggestions and syntax highlighting.
//!
//! Nodes reference each other by index. Parsers are sent as identifiers to 1.16.5 and as ids of
//! the `command_argument_type` registry to 1.19+ clients.

use morecore_data::packets::PlayS2C;
use morecore_types::ProtocolVersion;

use super::Clientbound;
use crate::codec::{MAX_STRING, Write};
use crate::error::EncodeError;

/// How much a string argument consumes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StringKind {
    Word,
    Phrase,
    Greedy,
}

/// Argument parsers MoreCore uses (all exist in every supported version).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parser {
    Bool,
    Double,
    Integer {
        min: Option<i32>,
        max: Option<i32>,
    },
    Float {
        min: Option<i32>,
        max: Option<i32>,
    },
    String(StringKind),
    Entity {
        single: bool,
        players_only: bool,
    },
    GameProfile,
    BlockPos,
    BlockPredicate,
    Vec3,
    Rotation,
    /// Chat text with selectors.
    Message,
    ResourceLocation,
}

impl Parser {
    fn identifier(self) -> &'static str {
        match self {
            Self::Bool => "brigadier:bool",
            Self::Double => "brigadier:double",
            Self::Integer { .. } => "brigadier:integer",
            Self::Float { .. } => "brigadier:float",
            Self::String(_) => "brigadier:string",
            Self::Entity { .. } => "minecraft:entity",
            Self::GameProfile => "minecraft:game_profile",
            Self::BlockPos => "minecraft:block_pos",
            Self::BlockPredicate => "minecraft:block_predicate",
            Self::Vec3 => "minecraft:vec3",
            Self::Rotation => "minecraft:rotation",
            Self::Message => "minecraft:message",
            Self::ResourceLocation => "minecraft:resource_location",
        }
    }

    fn write(self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        let id = self.identifier();
        if v == ProtocolVersion::V1_16_5 {
            out.write_string(id);
        } else {
            let n = morecore_data::registry::id(v, "command_argument_type", id)
                .ok_or(EncodeError::Unrepresentable("command argument type", v.name()))?;
            out.write_varint(n);
        }
        match self {
            Self::Integer { min, max } => {
                out.write_u8(u8::from(min.is_some()) | (u8::from(max.is_some()) << 1));
                if let Some(min) = min {
                    out.write_i32(min);
                }
                if let Some(max) = max {
                    out.write_i32(max);
                }
            }
            Self::Float { min, max } => {
                out.write_u8(u8::from(min.is_some()) | (u8::from(max.is_some()) << 1));
                if let Some(min) = min {
                    out.write_f32(min as f32);
                }
                if let Some(max) = max {
                    out.write_f32(max as f32);
                }
            }
            Self::Double => out.write_u8(0), // no min/max bounds
            Self::String(kind) => out.write_varint(match kind {
                StringKind::Word => 0,
                StringKind::Phrase => 1,
                StringKind::Greedy => 2,
            }),
            Self::Entity { single, players_only } => {
                out.write_u8(u8::from(single) | (u8::from(players_only) << 1));
            }
            Self::Bool
            | Self::GameProfile
            | Self::BlockPos
            | Self::BlockPredicate
            | Self::Vec3
            | Self::Rotation
            | Self::Message
            | Self::ResourceLocation => {}
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Root,
    Literal(String),
    Argument {
        name: String,
        parser: Parser,
        /// Suggestion provider, e.g. `minecraft:ask_server`.
        suggestions: Option<&'static str>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandNode {
    pub kind: NodeKind,
    /// Whether the command may end at this node.
    pub executable: bool,
    pub children: Vec<u32>,
    pub redirect: Option<u32>,
}

/// A command tree; node 0 is the root.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandTree {
    pub nodes: Vec<CommandNode>,
}

impl CommandTree {
    pub fn new() -> Self {
        Self {
            nodes: vec![CommandNode {
                kind: NodeKind::Root,
                executable: false,
                children: Vec::new(),
                redirect: None,
            }],
        }
    }

    /// Adds a node under `parent` and returns its index.
    pub fn add(&mut self, parent: u32, kind: NodeKind, executable: bool) -> u32 {
        let index = self.nodes.len() as u32;
        self.nodes.push(CommandNode {
            kind,
            executable,
            children: Vec::new(),
            redirect: None,
        });
        if let Some(p) = self.nodes.get_mut(parent as usize) {
            p.children.push(index);
        }
        index
    }

    pub fn literal(&mut self, parent: u32, name: &str, executable: bool) -> u32 {
        self.add(parent, NodeKind::Literal(name.to_owned()), executable)
    }

    pub fn server_argument(&mut self, parent: u32, name: &str, parser: Parser, executable: bool) -> u32 {
        self.add(
            parent,
            NodeKind::Argument {
                name: name.to_owned(),
                parser,
                suggestions: Some("minecraft:ask_server"),
            },
            executable,
        )
    }

    pub fn argument(&mut self, parent: u32, name: &str, parser: Parser, executable: bool) -> u32 {
        self.add(
            parent,
            NodeKind::Argument {
                name: name.to_owned(),
                parser,
                suggestions: None,
            },
            executable,
        )
    }
}

impl Clientbound for CommandTree {
    const NAME: &'static str = "commands";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::DeclareCommands.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_varint(self.nodes.len() as i32);
        for node in &self.nodes {
            let (kind, suggestions) = match &node.kind {
                NodeKind::Root => (0u8, None),
                NodeKind::Literal(_) => (1, None),
                NodeKind::Argument { suggestions, .. } => (2, *suggestions),
            };
            let flags = kind
                | (u8::from(node.executable) << 2)
                | (u8::from(node.redirect.is_some()) << 3)
                | (u8::from(suggestions.is_some()) << 4);
            out.write_u8(flags);
            out.write_varint(node.children.len() as i32);
            for c in &node.children {
                out.write_varint(*c as i32);
            }
            if let Some(r) = node.redirect {
                out.write_varint(r as i32);
            }
            match &node.kind {
                NodeKind::Root => {}
                NodeKind::Literal(name) => out.write_string_checked(name, MAX_STRING)?,
                NodeKind::Argument { name, parser, .. } => {
                    out.write_string_checked(name, MAX_STRING)?;
                    parser.write(out, v)?;
                }
            }
            if let Some(s) = suggestions {
                out.write_string(s);
            }
        }
        out.write_varint(0); // root index
        Ok(())
    }
}
