//! The wire protocol: a versioned preamble, then length-prefixed postcard frames.
//!
//! # Connecting
//!
//! Whichever side dialed (the tool, or the device behind `adb reverse`), both first write an
//! 8-byte [`Preamble`]: the magic `SPLK` and [`PROTOCOL_VERSION`]. It is fixed bytes, not postcard,
//! so builds of any two versions understand each other's: a device whose version differs from
//! the tool's answers with its own preamble and closes, and the tool says which versions met
//! ([`LinkError::Version`]). Message layouts change only with the version (postcard is
//! positional).
//!
//! # Frames
//!
//! Every message after the preamble is a frame: its length as a little-endian u32, then the
//! message, postcard-encoded, at most [`MAX_FRAME`] bytes. A longer frame is refused unread, so a
//! peer can't make the other allocate more.
//!
//! # Messages
//!
//! The tool sends [`Request`]s; the device answers each with a [`Reply`] of the same ID, except
//! [`RequestBody::PackChunk`], which streams, so a pack's bytes take no round trips. Replies come
//! as requests finish, which for a pushed pack is once the assets that changed are swapped in.
//!
//! A pack is pushed in three steps, so only what the device doesn't have crosses the link:
//!
//! 1. [`RequestBody::PackBegin`] carries the new pack's header and table of contents.
//! 2. The device compares them with the version it serves and answers [`ReplyBody::PackNeed`]:
//!    the byte ranges of the new pack it can't take from the old one (changed and new assets).
//! 3. The tool streams those ranges in order, in chunks of at most [`CHUNK_LEN`]
//!    ([`RequestBody::PackChunk`]), then [`RequestBody::PackEnd`], whose reply says what the
//!    device swapped in ([`ReplyBody::PackApplied`]).
//!
//! A capture ([`RequestBody::Capture`]) is answered once the device has drawn its next frame,
//! with that frame as a PNG ([`Capture`]), so the desktop sees what any device shows without
//! tools of its own (a phone's screenshot tools, a window to look at).
//!
//! A terrain edit ([`RequestBody::Terrain`], M6 W14b) is binary: the bytes a frame of brush strokes wrote into a
//! zone's terrain tiles, a tile at a time, each as runs at its source file's offsets ([`TerrainEdit`]).

use std::fmt;
use std::io::{self, Read, Write};
use std::time::Duration;

use sapphire_assets::{AssetId, AssetKind};
use sapphire_body_pose::{GraphPlayer, GraphSnapshot};
use sapphire_core::Name;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// The protocol this build speaks. Raise it with any change to the preamble, the framing or a
/// message's layout. Version 2 (M1 X2's rehearsal) added [`RequestBody::Capture`]; version 3 (M1
/// A8 follow-up 2) the frames drawn while pushed shaders built
/// ([`ReplyBody::ShadersApplied`]); version 4 (M2 T2) what live tuning reads in the status: the packs
/// served from pushes, the documents the app takes and what its fighters are playing
/// ([`DeviceStatus`]); version 5 (M3 E2) [`RequestBody::ListCvars`], for the editor's cvar panel; version 6
/// (M3 L3) [`RequestBody::Script`], a script's source for a running fight; version 7 (M6 A9) a fighter's
/// animation graph as it plays ([`RequestBody::GraphTrace`]) and its parameters set by hand
/// ([`RequestBody::GraphOverride`], [`RequestBody::GraphClear`]); version 8 (M6 U12b) a running app's audio, its
/// counters, its buses' meters and every voice it keeps ([`RequestBody::Audio`]); version 9 (M6 W14b) a terrain's
/// tiles as a brush writes them ([`RequestBody::Terrain`]); version 10 the stock lock and accepted
/// shader files in status, and which pack must release an asset ([`ReplyBody::PackConflict`]).
pub const PROTOCOL_VERSION: u32 = 10;

/// The port a device listens on and the tool connects to by default.
pub const DEFAULT_PORT: u16 = 7811;

/// The largest frame either side accepts: a chunk, or every shader source at once, with room.
pub const MAX_FRAME: usize = 4 << 20;

/// The largest piece of a pack one [`RequestBody::PackChunk`] carries.
pub const CHUNK_LEN: usize = 256 << 10;

const MAGIC: [u8; 4] = *b"SPLK";

/// What each side writes first: the magic and its protocol version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preamble {
    pub version: u32,
}

impl Preamble {
    pub const LEN: usize = 8;

    /// This build's.
    pub const CURRENT: Self = Self { version: PROTOCOL_VERSION };

    pub fn to_bytes(self) -> [u8; Self::LEN] {
        let mut bytes = [0; Self::LEN];
        bytes[..4].copy_from_slice(&MAGIC);
        bytes[4..].copy_from_slice(&self.version.to_le_bytes());
        bytes
    }

    /// Reads a peer's preamble. Fails if the peer isn't a live link.
    pub fn read(reader: &mut impl Read) -> Result<Self, LinkError> {
        let mut bytes = [0; Self::LEN];
        reader.read_exact(&mut bytes).map_err(LinkError::from_read)?;
        if bytes[..4] != MAGIC {
            return Err(LinkError::NotALiveLink);
        }
        Ok(Self { version: u32::from_le_bytes(*bytes[4..].first_chunk().expect("4 bytes")) })
    }

    /// Fails unless the peer speaks this build's protocol.
    pub fn check(self) -> Result<(), LinkError> {
        if self.version == PROTOCOL_VERSION {
            Ok(())
        } else {
            Err(LinkError::Version { peer: self.version, ours: PROTOCOL_VERSION })
        }
    }
}

/// Why a link failed.
#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("the connection failed")]
    Io(#[from] io::Error),
    #[error("the connection closed")]
    Closed,
    #[error("the peer isn't a Sapphire live link")]
    NotALiveLink,
    #[error(
        "the peer speaks live link protocol {peer} and this build {ours}: build the app and the tool from \
         the same source"
    )]
    Version { peer: u32, ours: u32 },
    #[error("a frame of {0} bytes is larger than the {MAX_FRAME} allowed")]
    FrameTooLarge(usize),
    #[error("a malformed message")]
    Malformed(#[from] postcard::Error),
    #[error("unexpected trailing bytes in a live link message: check that the builds agree on its layout")]
    TrailingBytes,
    /// The device refused a request, and kept what it had.
    #[error("{0}")]
    Refused(String),
    /// A pack can't take this asset until its current owner relinquishes it.
    #[error("asset {id} is in both pack {first:?} and pack {second:?}")]
    PackConflict { id: AssetId, first: String, second: String },
    /// The device didn't answer in time. The connection is closed (`Client::is_closed`), and
    /// the request may still apply on the device.
    #[error("the device didn't answer within {} s (the request may still apply there)", .0.as_secs_f32())]
    TimedOut(Duration),
    /// The device took none of the bytes sent to it for this long: it stopped reading. The
    /// connection is closed.
    #[error("the device took none of the bytes sent to it for {} s", .0.as_secs_f32())]
    Stalled(Duration),
    #[error("the device answered {found} where {expected} was expected")]
    Unexpected { expected: &'static str, found: &'static str },
    #[error("the device asked for bytes past the end of pack {0:?}")]
    PastPack(String),
    #[error("pack {name:?} is invalid: {error}")]
    InvalidPack { name: String, error: sapphire_assets::pack::PackError },
}

impl LinkError {
    /// A read error, with a clean end of stream as [`Self::Closed`].
    fn from_read(error: io::Error) -> Self {
        if error.kind() == io::ErrorKind::UnexpectedEof { Self::Closed } else { Self::Io(error) }
    }
}

/// Writes `message` as one frame.
pub fn write_frame(writer: &mut impl Write, message: &impl Serialize) -> Result<(), LinkError> {
    let bytes = postcard::to_stdvec(message)?;
    if bytes.len() > MAX_FRAME {
        return Err(LinkError::FrameTooLarge(bytes.len()));
    }
    writer.write_all(&(bytes.len() as u32).to_le_bytes())?;
    writer.write_all(&bytes)?;
    Ok(())
}

/// Reads one frame and decodes it as a `T`. A frame longer than [`MAX_FRAME`] is refused before
/// anything is allocated for it.
pub fn read_frame<T: DeserializeOwned>(reader: &mut impl Read) -> Result<T, LinkError> {
    let mut len = [0; 4];
    reader.read_exact(&mut len).map_err(LinkError::from_read)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(LinkError::FrameTooLarge(len));
    }
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes).map_err(LinkError::from_read)?;
    let (message, rest) = postcard::take_from_bytes(&bytes)?;
    if !rest.is_empty() {
        return Err(LinkError::TrailingBytes);
    }
    Ok(message)
}

/// A `Vec<u8>` of a message, handed to postcard whole. On the wire it's what serde's own `Vec<u8>` is, a
/// length and the bytes, which serde writes and reads one element at a time: that was 70% of a pack
/// push's time over loopback.
mod whole_bytes {
    use std::fmt;

    use serde::de::Visitor;
    use serde::{Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(bytes)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        struct Bytes;

        impl Visitor<'_> for Bytes {
            type Value = Vec<u8>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("bytes")
            }

            fn visit_bytes<E>(self, bytes: &[u8]) -> Result<Vec<u8>, E> {
                Ok(bytes.to_vec())
            }
        }

        deserializer.deserialize_bytes(Bytes)
    }
}

/// A request from the tool. The device answers it with a [`Reply`] of the same `id`, except a
/// [`RequestBody::PackChunk`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: u32,
    pub body: RequestBody,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum RequestBody {
    /// The device's state: [`ReplyBody::Status`].
    Status,
    /// Sets cvar `name` from text, as the dev console does: [`ReplyBody::CvarSet`].
    SetCvar { name: String, value: String },
    /// A RON document, which names its type in its envelope; the app hands it to the owner of
    /// that type, which keeps what it has if the document doesn't parse or validate.
    /// `origin` names it in messages (its file name). [`ReplyBody::DocumentApplied`].
    Document { origin: String, text: String },
    /// A Luau script's source, by its file name (`origin`), for the fight running it: the device cooks it
    /// as the cooker does and binds it between steps, keeping what it had if it doesn't cook or load, or
    /// if no fight runs a script of that name. [`ReplyBody::ScriptApplied`].
    Script { origin: String, source: String },
    /// Shader sources, by file name: they replace those files' text in what the renderer builds
    /// with, and every program using them is built again, or none is. The device builds them off
    /// its frame thread and answers once the new pipelines are swapped in, so the reply comes
    /// when the edit shows. [`ReplyBody::ShadersApplied`].
    Shaders { files: Vec<SourceFile> },
    /// Starts pushing pack `name`, `len` bytes long: `head` is its header and table of contents
    /// (the bytes before its data). [`ReplyBody::PackNeed`].
    PackBegin {
        name: String,
        len: u64,
        #[serde(with = "whole_bytes")]
        head: Vec<u8>,
    },
    /// The next bytes of the ranges the device asked for, from `offset` in the pack: ranges in
    /// order, each from its start. No reply: a chunk that doesn't fit fails the push, which
    /// [`RequestBody::PackEnd`] reports.
    PackChunk {
        offset: u64,
        #[serde(with = "whole_bytes")]
        bytes: Vec<u8>,
    },
    /// Every range is sent: the device assembles the pack and swaps it in.
    /// [`ReplyBody::PackApplied`].
    PackEnd,
    /// The next frame the device draws, as a PNG: [`ReplyBody::Captured`]. Everything applied
    /// before the request came shows in it.
    Capture,
    /// Every cvar the device has, for a tool's panel: [`ReplyBody::Cvars`].
    ListCvars,
    /// What the character playing the animation graph of this file name (`character.animgraph.ron`, as a
    /// push names it) is doing as of the last frame: [`ReplyBody::GraphTrace`].
    GraphTrace { graph: String },
    /// Pins a parameter of the graph of this file name to `value` on every character playing it, from the
    /// next frame until [`RequestBody::GraphClear`]: presentation only, so no checksum moves, and refused
    /// for a character the fixed step poses. [`ReplyBody::GraphOverridden`].
    GraphOverride { graph: String, parameter: String, value: f32 },
    /// Lets every parameter of the graph of this file name read what it reads again.
    /// [`ReplyBody::GraphOverridden`].
    GraphClear { graph: String },
    /// The app's audio as of its last frame (M6 U12b): its mixer's counters, each bus's meter and every voice it
    /// keeps. [`ReplyBody::Audio`].
    Audio,
    /// What a frame of terrain strokes wrote into the tiles of a zone's terrain (M6 W14b), for the zone on stage if it
    /// is that zone: its renderer takes each tile's page, coarse map and holes again, alone, and a fight's
    /// collision each edited cell's height field, between steps. Refused whole, keeping what it had, by an app
    /// whose zone is another, a write the tile's format can't hold, or a replay. [`ReplyBody::TerrainApplied`].
    Terrain(TerrainEdit),
}

impl RequestBody {
    /// The message's name, for errors.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::SetCvar { .. } => "cvar",
            Self::Document { .. } => "document",
            Self::Script { .. } => "script",
            Self::Shaders { .. } => "shaders",
            Self::PackBegin { .. } => "pack",
            Self::PackChunk { .. } => "pack chunk",
            Self::PackEnd => "pack end",
            Self::Capture => "capture",
            Self::ListCvars => "list cvars",
            Self::GraphTrace { .. } => "graph trace",
            Self::GraphOverride { .. } => "graph override",
            Self::GraphClear { .. } => "graph clear",
            Self::Audio => "audio",
            Self::Terrain(_) => "terrain",
        }
    }
}

impl fmt::Debug for RequestBody {
    // Chunks and sources are long; their sizes say enough.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Status => f.write_str("Status"),
            Self::SetCvar { name, value } => {
                f.debug_struct("SetCvar").field("name", name).field("value", value).finish()
            }
            Self::Document { origin, text } => {
                f.debug_struct("Document").field("origin", origin).field("bytes", &text.len()).finish()
            }
            Self::Script { origin, source } => {
                f.debug_struct("Script").field("origin", origin).field("bytes", &source.len()).finish()
            }
            Self::Shaders { files } => {
                let names: Vec<&str> = files.iter().map(|file| file.name.as_str()).collect();
                f.debug_struct("Shaders").field("files", &names).finish()
            }
            Self::PackBegin { name, len, head } => f
                .debug_struct("PackBegin")
                .field("name", name)
                .field("len", len)
                .field("head", &head.len())
                .finish(),
            Self::PackChunk { offset, bytes } => {
                f.debug_struct("PackChunk").field("offset", offset).field("bytes", &bytes.len()).finish()
            }
            Self::PackEnd => f.write_str("PackEnd"),
            Self::Capture => f.write_str("Capture"),
            Self::ListCvars => f.write_str("ListCvars"),
            Self::GraphTrace { graph } => f.debug_struct("GraphTrace").field("graph", graph).finish(),
            Self::GraphOverride { graph, parameter, value } => f
                .debug_struct("GraphOverride")
                .field("graph", graph)
                .field("parameter", parameter)
                .field("value", value)
                .finish(),
            Self::GraphClear { graph } => f.debug_struct("GraphClear").field("graph", graph).finish(),
            Self::Audio => f.write_str("Audio"),
            Self::Terrain(edit) => edit.fmt(f),
        }
    }
}

/// What a frame of terrain strokes wrote (M6 W14b, [`RequestBody::Terrain`]): the zone, by its ID (its zone
/// document's), and each tile changed, by its cell, with the runs of bytes written into its source file
/// (`sapphire_zone::terrain::tile`'s format: a 64-byte header, then its planar channels), as W14's edits return them.
/// A tile's runs land in order, a later one over an earlier, so a frame's dabs merge by appending. Every shared edge
/// a stroke changed is in each tile holding it, so the seams hold.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerrainEdit {
    pub zone: AssetId,
    /// Its tiles' side, in samples, as their source files have it: a game whose tiles are of another side (a mobile
    /// cook's, at half the samples) refuses the edit, whose runs land by the source's offsets.
    pub side: u32,
    pub tiles: Vec<TileWrites>,
}

impl TerrainEdit {
    /// Takes `other`'s tiles after its own: a later frame's runs land over an earlier's.
    pub fn merge(&mut self, other: Self) {
        for tile in other.tiles {
            match self.tiles.iter_mut().find(|own| own.cell == tile.cell) {
                Some(own) => own.writes.extend(tile.writes),
                None => self.tiles.push(tile),
            }
        }
    }

    /// Splits it, in order, into edits each carrying at most about `most` bytes of runs (a run's own bytes and 8 for
    /// its offset and length), so a merged frame never outgrows [`MAX_FRAME`]: a tile's runs past the limit go on in
    /// the next, and laid one after another they land as the whole does. A run longer than `most` goes alone. At
    /// least one edit, if empty.
    #[must_use]
    pub fn split(self, most: usize) -> Vec<Self> {
        let empty = || Self { zone: self.zone, side: self.side, tiles: Vec::new() };
        let mut edits = Vec::new();
        let (mut current, mut carried) = (empty(), 0);
        for tile in self.tiles {
            let mut writes = Vec::new();
            for write in tile.writes {
                let weight = write.bytes.len() + 8;
                if carried > 0 && carried + weight > most {
                    if !writes.is_empty() {
                        current
                            .tiles
                            .push(TileWrites { cell: tile.cell, writes: std::mem::take(&mut writes) });
                    }
                    edits.push(std::mem::replace(&mut current, empty()));
                    carried = 0;
                }
                carried += weight;
                writes.push(write);
            }
            if !writes.is_empty() {
                current.tiles.push(TileWrites { cell: tile.cell, writes });
            }
        }
        if !current.tiles.is_empty() || edits.is_empty() {
            edits.push(current);
        }
        edits
    }

    /// The bytes its runs carry, all told.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.tiles.iter().flat_map(|tile| &tile.writes).map(|write| write.bytes.len()).sum()
    }
}

impl fmt::Debug for TerrainEdit {
    // The runs are long; their count and bytes say enough.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let runs: usize = self.tiles.iter().map(|tile| tile.writes.len()).sum();
        f.debug_struct("Terrain")
            .field("zone", &self.zone)
            .field("tiles", &self.tiles.len())
            .field("runs", &runs)
            .field("bytes", &self.bytes())
            .finish()
    }
}

/// One tile's runs in a [`TerrainEdit`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileWrites {
    /// The tile's cell, `[x, z]`.
    pub cell: [i32; 2],
    pub writes: Vec<TileWrite>,
}

/// Bytes written into a tile's source file at `at`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileWrite {
    pub at: u32,
    #[serde(with = "whole_bytes")]
    pub bytes: Vec<u8>,
}

/// What a running app did with a [`TerrainEdit`]: the tiles its renderer took again and the height fields its fight's
/// collision swapped in (none without a fight). A fight's are found by where they stand, so the app's fight must
/// stand on the zone the stage shows, as the dev sandbox's does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerrainApplied {
    pub tiles: u32,
    pub colliders: u32,
}

/// What a cvar takes, as a tool's panel needs to know it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CvarStatusKind {
    Bool,
    Int,
    UInt,
    Float,
    /// One of these names.
    Choice(Vec<String>),
}

/// A cvar as a device has it now. Its values are text, as the console prints them and takes them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CvarStatus {
    pub name: String,
    pub help: String,
    pub kind: CvarStatusKind,
    pub value: String,
    pub default: String,
    /// The lowest and highest it takes, inclusive, if it has a range.
    pub range: Option<(String, String)>,
}

/// A source file by name: a WGSL file of the renderer's.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceFile {
    pub name: String,
    pub text: String,
}

/// The device's answer to the [`Request`] with the same `id`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    pub id: u32,
    pub body: ReplyBody,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ReplyBody {
    Status(DeviceStatus),
    /// The cvar's value now, as the console prints it.
    CvarSet {
        name: String,
        value: String,
    },
    /// The document replaced its owner's data: `owner` says what it was.
    DocumentApplied {
        owner: String,
    },
    /// The script is what the fight runs now: `changed` is false if it cooked to what was bound already,
    /// which changes nothing.
    ScriptApplied {
        changed: bool,
    },
    /// The programs and pipelines the new sources built, none if they changed nothing, and the
    /// frames the device drew with the shaders it had while it built them.
    ShadersApplied {
        programs: u32,
        pipelines: u32,
        frames: u32,
    },
    /// The ranges of the pack to send, in order.
    PackNeed {
        ranges: Vec<ByteRange>,
    },
    PackApplied(PackOutcome),
    /// A refused push. `first` still holds the asset that `second` tried to claim.
    PackConflict {
        id: AssetId,
        first: String,
        second: String,
    },
    /// The request failed: the device keeps what it had.
    Error(String),
    /// The frame a [`RequestBody::Capture`] asked for.
    Captured(Capture),
    /// Every cvar, in name order.
    Cvars(Vec<CvarStatus>),
    /// What a [`RequestBody::GraphTrace`] asked for.
    GraphTrace(GraphTrace),
    /// How many characters took a [`RequestBody::GraphOverride`] or a [`RequestBody::GraphClear`].
    GraphOverridden {
        characters: u32,
    },
    /// What a [`RequestBody::Audio`] asked for.
    Audio(AudioReport),
    /// What a [`RequestBody::Terrain`] changed.
    TerrainApplied(TerrainApplied),
}

impl ReplyBody {
    /// The message's name, for errors.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Status(_) => "status",
            Self::CvarSet { .. } => "cvar set",
            Self::DocumentApplied { .. } => "document applied",
            Self::ScriptApplied { .. } => "script applied",
            Self::ShadersApplied { .. } => "shaders applied",
            Self::PackNeed { .. } => "pack need",
            Self::PackApplied(_) => "pack applied",
            Self::PackConflict { .. } => "pack conflict",
            Self::Error(_) => "error",
            Self::Captured(_) => "captured",
            Self::Cvars(_) => "cvars",
            Self::GraphTrace(_) => "graph trace",
            Self::GraphOverridden { .. } => "graph overridden",
            Self::Audio(_) => "audio",
            Self::TerrainApplied(_) => "terrain applied",
        }
    }
}

/// The largest PNG a [`Capture`] carries: a frame, less room for the rest of the reply.
pub const MAX_CAPTURE: usize = MAX_FRAME - 1024;

/// A frame the device drew, for [`RequestBody::Capture`]: what the display shows (the overlay
/// included, when it does) as an 8-bit sRGB PNG, at the frame's size, or halved until the PNG
/// fits [`MAX_CAPTURE`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capture {
    /// The frame's number, as the status counts them.
    pub frame: u64,
    /// The frame's size in pixels.
    pub width: u32,
    pub height: u32,
    /// How many times the image was halved to fit: the PNG is that much smaller than the frame.
    pub halved: u32,
    #[serde(with = "whole_bytes")]
    pub png: Vec<u8>,
}

impl fmt::Debug for Capture {
    // The image is long; its size says enough.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Capture")
            .field("frame", &self.frame)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("halved", &self.halved)
            .field("png", &self.png.len())
            .finish()
    }
}

/// An animation graph as a character plays it, as of the device's last frame (M6 A9), every name as text
/// ([`GraphTrace::of`]). Its lists are bounded by the graph's own limits (8 machine layers, 16 samples a
/// blend, 37 parameters: the graph's 32 and the controller's 5 inputs it doesn't name), so a trace is a few
/// kilobytes at most. The editor's link asks for one at 10 Hz and keeps the newest, so it's a person's view
/// of a device; the graph pane (T17b) reads the in-process viewport's `GraphSnapshot`, which a scripted run
/// follows tick for tick.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GraphTrace {
    /// The graph's file name, as asked.
    pub graph: String,
    /// Whose it is, in messages: the playable kind or the kind of enemy.
    pub owner: String,
    /// How many characters play it here; the trace is the first's.
    pub characters: u32,
    /// When the pose was last drawn, in the owner clock's ticks: `None` before its first frame.
    pub drawn: Option<f64>,
    /// How many replacements it has adopted since it was made (live tuning's, or a cook's).
    pub revision: u32,
    /// Whether a transition's offset is still decaying out.
    pub decaying: bool,
    /// The move playing, and how far into it, in ticks.
    pub combat: Option<(String, f64)>,
    /// Each machine layer, bottom first.
    pub layers: Vec<TracedLayer>,
    /// Every parameter, in the program's order.
    pub parameters: Vec<TracedParameter>,
}

impl GraphTrace {
    /// `player`'s snapshot as live link carries it, every name as its text: `characters` play the graph of
    /// file name `graph`, `owner`'s.
    #[must_use]
    pub fn of(player: &GraphPlayer, graph: &str, owner: &str, characters: usize) -> Self {
        let mut snapshot = GraphSnapshot::new();
        player.debug_snapshot(&mut snapshot);
        let label = |name: Name| player.label(name).map_or_else(|| name.to_string(), str::to_owned);
        Self {
            graph: graph.to_owned(),
            owner: owner.to_owned(),
            characters: u32::try_from(characters).unwrap_or(u32::MAX),
            drawn: snapshot.drawn,
            revision: snapshot.revision,
            decaying: snapshot.decaying,
            combat: snapshot.combat.map(|(name, position)| (label(name), position)),
            layers: snapshot
                .layers()
                .iter()
                .map(|layer| TracedLayer {
                    machine: label(layer.machine),
                    state: label(layer.state),
                    time: layer.time,
                    weights: layer.weights().to_vec(),
                })
                .collect(),
            parameters: snapshot
                .parameters()
                .iter()
                .map(|parameter| TracedParameter {
                    name: label(parameter.name),
                    value: parameter.value,
                    overridden: parameter.overridden,
                })
                .collect(),
        }
    }
}

/// One machine layer of a [`GraphTrace`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TracedLayer {
    /// The machine of the state playing: the layer's, or one nested in it.
    pub machine: String,
    /// The state playing, entered to its leaf.
    pub state: String,
    /// How long it has played, in ticks.
    pub time: f64,
    /// Each blend sample's weight, in the document's order: none for a state that isn't a blend.
    pub weights: Vec<f32>,
}

/// One parameter of a [`GraphTrace`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TracedParameter {
    pub name: String,
    /// What the graph read: the override's value, if it has one.
    pub value: f32,
    pub overridden: bool,
}

/// The most voices an [`AudioReport`] lists: every voice a mixer keeps, real and virtual, and the conversation's
/// line (`sapphire_audio`'s 64 and 256, and one), so a report is some tens of kilobytes at most.
pub const MAX_REPORTED_VOICES: usize = 321;

/// A running app's audio as of its last frame (M6 U12b), for the editor's mix desk to show beside its own: the
/// mixer's counters, each bus's level and every voice it keeps, names as text. An app with no audio answers with
/// [`AudioReport::default`], `playing` false.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AudioReport {
    /// The app has a mixer: false, and the rest is empty.
    pub playing: bool,
    /// The output's state, as the stats line says it: running, suspended, no device.
    pub device: String,
    pub counters: AudioCounters,
    /// Each of the mix's buses, in its order, the five categories first.
    pub buses: Vec<BusReport>,
    /// The snapshots the game asked for by name in the frame (a paused game's `pause`).
    pub snapshots: Vec<String>,
    /// Every voice the mixer keeps, oldest first, [`MAX_REPORTED_VOICES`] at most.
    pub voices: Vec<VoiceReport>,
}

/// The mixer's counters, as `sapphire_audio::AudioStats` has them, for an [`AudioReport`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AudioCounters {
    /// Voices mixed now, those fading out among them, and those kept virtual.
    pub voices: u32,
    pub virtual_voices: u32,
    /// Of them, those that follow live parameters.
    pub following: u32,
    /// Streams open now, and underruns all told.
    pub streams: u32,
    pub underruns: u64,
    pub decoded_bytes: u64,
    /// Starts that played, all told, and voices refused, stolen, sent virtual and brought back.
    pub cues_played: u64,
    pub dropped: u64,
    pub stolen: u64,
    pub virtualized: u64,
    pub revived: u64,
    /// Occlusion rays cast in the last frame, and the frame's budget.
    pub rays: u32,
    pub ray_budget: u32,
    /// The last update's time on the calling thread, in microseconds.
    pub update_us: u32,
    /// How much of real time the mix takes on the audio thread, 0 to 1.
    pub mix_load: f32,
}

/// A bus's level, for an [`AudioReport`]: in decibels of full scale, its gain included, or none if the mixer
/// meters nothing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BusReport {
    pub name: String,
    pub peak_db: Option<f32>,
    pub rms_db: Option<f32>,
}

/// A voice the mixer keeps, for an [`AudioReport`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoiceReport {
    pub cue: AssetId,
    pub sound: AssetId,
    /// Its category's bus, by name.
    pub bus: String,
    /// Mixed, or kept virtual.
    pub real: bool,
    pub priority: u8,
    /// Its own gain as heard now, before its bus's, in decibels.
    pub gain_db: f32,
    /// The occlusion it's heard through, 0 to 1, while the mix occludes and it plays on an emitter.
    pub occlusion: Option<f32>,
    /// It follows live parameters, or holds what it sounds like.
    pub following: bool,
}

/// Bytes `offset..offset + len` of a pack.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ByteRange {
    pub offset: u64,
    pub len: u64,
}

impl ByteRange {
    /// Where it ends. A peer says what a range is, so one running past the last number there is ends
    /// there, which is past any pack.
    pub fn end(&self) -> u64 {
        self.offset.saturating_add(self.len)
    }
}

/// What a pushed pack did on the device, once the assets it changed were swapped in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackOutcome {
    /// The app had the pack mounted, and remounted it; otherwise it only serves the new version
    /// to whatever mounts it later.
    pub mounted: bool,
    /// Bytes the push sent, of the pack's.
    pub received: u64,
    pub len: u64,
    /// The remount's report: assets with other bytes or new, assets no longer in the pack, and
    /// loaded assets that started loading a new version.
    pub changed: u32,
    pub removed: u32,
    pub reloading: u32,
    /// New versions swapped in behind their handles, with the generation each now is.
    pub reloaded: Vec<AssetGeneration>,
    /// New versions that didn't load: those assets keep the versions they had.
    pub failed: Vec<AssetFailure>,
}

/// An asset's [generation](sapphire_assets::Upload::generation): how many versions replaced
/// the first behind its handles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetGeneration {
    pub id: AssetId,
    pub kind: AssetKind,
    pub generation: u32,
}

/// An asset whose new version failed, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetFailure {
    pub id: AssetId,
    pub kind: AssetKind,
    pub error: String,
}

/// A snapshot of the device, for [`RequestBody::Status`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DeviceStatus {
    /// The app's name and version.
    pub app: String,
    /// The OS it runs on, and whether that is a simulator or emulator.
    pub platform: String,
    /// The content cook it reads: `desktop` or `mobile`, as `cargo xtask content --cook` names
    /// them.
    pub cook: String,
    /// Frames since the app started, and the last one's length in microseconds.
    pub frame: u64,
    pub frame_time_us: u32,
    pub assets: AssetCounts,
    /// Every asset hot reload or live link replaced since the app started, with the generation
    /// it now is.
    pub generations: Vec<AssetGeneration>,
    /// Requests the device applied and refused, and pack bytes received, over every connection.
    pub applied: u32,
    pub refused: u32,
    pub received: u64,
    /// The packs served from pushes, in place of the app's own files, until another push or a restart:
    /// a cook of one of these changes nothing on this device.
    pub pushed_packs: Vec<PushedPackStatus>,
    /// The documents of a fight the app takes as it runs, which the tool's `watch` watches.
    pub documents: Vec<LiveDocument>,
    /// A configured arena holds its shared pack, graphs and active moves fixed.
    pub stock_inputs_locked: bool,
    /// File names the renderer accepts in a shader push.
    pub shader_files: Vec<String>,
    /// What the fight's fighters are playing right now: how a tool sees that an edit reached an attempt.
    pub attempts: Vec<MoveAttempt>,
}

/// A pack served from a push.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushedPackStatus {
    pub name: String,
    /// Its length in bytes.
    pub len: u64,
}

/// A document of a fight that the app takes as it runs (M2 T2).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveDocument {
    /// Where it is, from the repository's root, with forward slashes: its file name is what a push goes
    /// by.
    pub source: String,
    /// What it's for, in messages.
    pub owner: String,
    /// Edits that changed something, since the app started.
    pub edits: u32,
}

/// A move a fighter is playing, by what its revision says: a tool reads the windows themselves, so it
/// sees an edit reach an attempt rather than being told it should have.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveAttempt {
    pub actor: u32,
    pub name: String,
    /// The revision of its set it reads, which it keeps until it ends, and the set's newest.
    pub revision: u32,
    pub newest_revision: u32,
    /// Which playing of a move this is, of all the actor's.
    pub serial: u32,
    /// Its phases, in ticks.
    pub startup: u32,
    pub active: u32,
    pub recovery: u32,
    /// When its hit volumes are open, in ticks from its start.
    pub hit_windows: Vec<TickWindow>,
    /// When something can cancel it, in ticks from its start.
    pub cancel_windows: Vec<TickWindow>,
}

/// Ticks `from` up to but not including `to`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TickWindow {
    pub from: u32,
    pub to: u32,
}

/// The asset server's counters (`sapphire_assets::AssetStats`), as the status carries them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetCounts {
    pub assets: u32,
    pub ready: u32,
    pub loading: u32,
    pub failed: u32,
    /// Ready assets loading a new version.
    pub reloading: u32,
    /// New versions swapped in, and those that failed, since the app started.
    pub reloads: u64,
    pub reload_failures: u64,
}

impl From<sapphire_assets::AssetStats> for AssetCounts {
    fn from(stats: sapphire_assets::AssetStats) -> Self {
        Self {
            assets: stats.assets,
            ready: stats.ready,
            loading: stats.loading + stats.waiting,
            failed: stats.failed,
            reloading: stats.reloading,
            reloads: stats.reloads,
            reload_failures: stats.reload_failures,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip<T: Serialize + DeserializeOwned>(message: &T) -> T {
        let mut wire = Vec::new();
        write_frame(&mut wire, message).unwrap();
        let len = u32::from_le_bytes(*wire.first_chunk().unwrap()) as usize;
        assert_eq!(len, wire.len() - 4, "a length prefix, then the message");
        let mut reader = wire.as_slice();
        let read = read_frame(&mut reader).unwrap();
        assert!(reader.is_empty(), "exactly one frame read");
        read
    }

    #[test]
    fn frames_carry_every_message() {
        let requests = [
            RequestBody::Status,
            RequestBody::SetCvar { name: "post.filter_strength".into(), value: "0.5".into() },
            RequestBody::Document { origin: "default_day.ron".into(), text: "(type: \"x\")".into() },
            RequestBody::Script { origin: "boss.luau".into(), source: "return {}".into() },
            RequestBody::Shaders {
                files: vec![SourceFile { name: "sky.wgsl".into(), text: "// sky".into() }],
            },
            RequestBody::PackBegin { name: "shared".into(), len: 4096, head: vec![1; 300] },
            RequestBody::PackChunk { offset: 300, bytes: vec![7; CHUNK_LEN] },
            RequestBody::PackEnd,
            RequestBody::Capture,
            RequestBody::ListCvars,
            RequestBody::GraphTrace { graph: "character.animgraph.ron".into() },
            RequestBody::GraphOverride {
                graph: "character.animgraph.ron".into(),
                parameter: "speed".into(),
                value: 3.5,
            },
            RequestBody::GraphClear { graph: "warrior.animgraph.ron".into() },
            RequestBody::Audio,
            RequestBody::Terrain(TerrainEdit {
                zone: AssetId::from_bytes([6; 16]),
                side: 257,
                tiles: vec![
                    TileWrites {
                        cell: [-1, 2],
                        writes: vec![
                            TileWrite { at: 64, bytes: vec![1, 2, 3, 4] },
                            TileWrite { at: 50_000, bytes: (0..=255).collect() },
                        ],
                    },
                    TileWrites { cell: [0, 2], writes: Vec::new() },
                ],
            }),
        ];
        for (id, body) in requests.into_iter().enumerate() {
            let request = Request { id: id as u32, body };
            assert_eq!(round_trip(&request), request);
        }
        let outcome = PackOutcome {
            mounted: true,
            received: 1200,
            len: 9000,
            changed: 1,
            reloading: 1,
            reloaded: vec![AssetGeneration {
                id: AssetId::from_bytes([3; 16]),
                kind: AssetKind::Material,
                generation: 2,
            }],
            ..PackOutcome::default()
        };
        let replies = [
            ReplyBody::Cvars(vec![CvarStatus {
                name: "post.filter_strength".into(),
                help: "How strong the filter is".into(),
                kind: CvarStatusKind::Choice(vec!["off".into(), "on".into()]),
                value: "on".into(),
                default: "off".into(),
                range: Some(("0".into(), "1".into())),
            }]),
            ReplyBody::PackConflict {
                id: AssetId::from_bytes([1; 16]),
                first: "zone".into(),
                second: "shared".into(),
            },
            ReplyBody::Status(DeviceStatus {
                stock_inputs_locked: true,
                shader_files: vec!["post.wgsl".into()],
                app: "Sandbox 0.1.0".into(),
                frame: 9,
                pushed_packs: vec![PushedPackStatus { name: "shared".into(), len: 4096 }],
                documents: vec![LiveDocument {
                    source: "crates/sapphire_moves/test_content/slice.moves.ron".into(),
                    owner: "moves".into(),
                    edits: 2,
                }],
                attempts: vec![MoveAttempt {
                    actor: 1,
                    name: "light_1".into(),
                    revision: 1,
                    newest_revision: 2,
                    serial: 3,
                    startup: 5,
                    active: 3,
                    recovery: 18,
                    hit_windows: vec![TickWindow { from: 5, to: 8 }],
                    cancel_windows: vec![TickWindow { from: 8, to: 20 }, TickWindow { from: 2, to: 26 }],
                }],
                ..DeviceStatus::default()
            }),
            ReplyBody::CvarSet { name: "a.b".into(), value: "1".into() },
            ReplyBody::GraphTrace(GraphTrace {
                graph: "character.animgraph.ron".into(),
                owner: "heroine".into(),
                characters: 1,
                drawn: Some(120.5),
                revision: 2,
                decaying: true,
                combat: Some(("light_1".into(), 4.25)),
                layers: vec![TracedLayer {
                    machine: "locomotion".into(),
                    state: "move".into(),
                    time: 30.0,
                    weights: vec![0.82, 0.18],
                }],
                parameters: vec![TracedParameter { name: "speed".into(), value: 2.0, overridden: true }],
            }),
            ReplyBody::GraphOverridden { characters: 3 },
            ReplyBody::Audio(AudioReport {
                playing: true,
                device: "running".into(),
                counters: AudioCounters {
                    voices: 3,
                    virtual_voices: 1,
                    mix_load: 0.02,
                    ..AudioCounters::default()
                },
                buses: vec![
                    BusReport { name: "sfx".into(), peak_db: Some(-12.5), rms_db: Some(-18.0) },
                    BusReport { name: "music".into(), peak_db: None, rms_db: None },
                ],
                snapshots: vec!["pause".into()],
                voices: vec![VoiceReport {
                    cue: AssetId::from_bytes([4; 16]),
                    sound: AssetId::from_bytes([5; 16]),
                    bus: "sfx".into(),
                    real: true,
                    priority: 128,
                    gain_db: -6.0,
                    occlusion: Some(0.25),
                    following: false,
                }],
            }),
            ReplyBody::ScriptApplied { changed: true },
            ReplyBody::TerrainApplied(TerrainApplied { tiles: 4, colliders: 4 }),
            ReplyBody::PackNeed { ranges: vec![ByteRange { offset: 512, len: 64 }] },
            ReplyBody::PackApplied(outcome),
            ReplyBody::Error("no".into()),
            ReplyBody::Captured(Capture { frame: 7, width: 640, height: 360, halved: 0, png: vec![9; 4000] }),
            // The largest a capture carries still fits a frame.
            ReplyBody::Captured(Capture {
                frame: u64::MAX,
                width: u32::MAX,
                height: u32::MAX,
                halved: u32::MAX,
                png: vec![1; MAX_CAPTURE],
            }),
        ];
        for (id, body) in replies.into_iter().enumerate() {
            let reply = Reply { id: id as u32, body };
            assert_eq!(round_trip(&reply), reply);
        }
    }

    /// Protocol 4's frames as they always were, so handing bytes over whole changes no version.
    #[test]
    fn whole_bytes_are_what_a_vec_of_bytes_is_on_the_wire() {
        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct Elements(u64, Vec<u8>);
        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct Whole(u64, #[serde(with = "whole_bytes")] Vec<u8>);

        for len in [0, 1, 127, 128, 16_383, 16_384, CHUNK_LEN] {
            let bytes: Vec<u8> = (0..len).map(|index| index as u8).collect();
            let wire = postcard::to_stdvec(&Elements(9, bytes.clone())).unwrap();
            assert_eq!(postcard::to_stdvec(&Whole(9, bytes.clone())).unwrap(), wire, "{len} bytes");
            let read: Whole = postcard::from_bytes(&wire).unwrap();
            assert_eq!(read, Whole(9, bytes), "{len} bytes");
            // A frame cut anywhere in its bytes or its length is refused.
            if len > 0 {
                let cut = &wire[..wire.len() - 1];
                assert!(postcard::from_bytes::<Whole>(cut).is_err(), "{len} bytes");
            }
        }
    }

    /// The fullest report a device sends fits a frame with room to spare.
    #[test]
    fn the_fullest_audio_report_fits_a_frame() {
        let voice = VoiceReport {
            cue: AssetId::from_bytes([4; 16]),
            sound: AssetId::from_bytes([5; 16]),
            bus: "ambience".into(),
            real: false,
            priority: 255,
            gain_db: -60.0,
            occlusion: Some(1.0),
            following: true,
        };
        let report = AudioReport {
            playing: true,
            device: "running".into(),
            buses: (0..64)
                .map(|at| BusReport { name: format!("bus/{at}"), ..BusReport::default() })
                .collect(),
            voices: vec![voice; MAX_REPORTED_VOICES],
            ..AudioReport::default()
        };
        let bytes = postcard::to_stdvec(&Reply { id: 1, body: ReplyBody::Audio(report) }).unwrap();
        assert!(bytes.len() < MAX_FRAME / 16, "{} bytes", bytes.len());
    }

    /// A merged frame past a frame's size goes as several, in order, none lost (M6 W14b): laid one after another
    /// they hold every run, a tile's runs split across two keep their order, and none passes the limit unless one
    /// run alone does.
    #[test]
    fn a_terrain_edit_past_the_limit_splits_in_order() {
        let run = |at: u32, len: usize| TileWrite { at, bytes: vec![at as u8; len] };
        let zone = AssetId::from_bytes([3; 16]);
        let edit = TerrainEdit {
            zone,
            side: 33,
            tiles: vec![
                TileWrites { cell: [0, 0], writes: vec![run(100, 40), run(200, 40), run(300, 40)] },
                TileWrites { cell: [1, 0], writes: vec![run(400, 200)] },
                TileWrites { cell: [0, 1], writes: Vec::new() },
            ],
        };
        let parts = edit.clone().split(100);
        assert_eq!(parts.len(), 3, "{parts:?}");
        assert!(parts.iter().all(|part| part.zone == zone && part.side == 33));
        let mut whole: Vec<([i32; 2], u32)> = Vec::new();
        for part in &parts {
            assert!(
                part.bytes() <= 100 || part.tiles.iter().map(|tile| tile.writes.len()).sum::<usize>() == 1
            );
            whole.extend(
                part.tiles.iter().flat_map(|tile| tile.writes.iter().map(|write| (tile.cell, write.at))),
            );
        }
        assert_eq!(whole, [([0, 0], 100), ([0, 0], 200), ([0, 0], 300), ([1, 0], 400)]);
        assert_eq!(
            TerrainEdit { tiles: Vec::new(), ..edit }.split(100).len(),
            1,
            "an empty edit goes as one"
        );
    }

    /// A frame's dabs merge by appending: a tile the next frame wrote again keeps both lists, its own first, and a
    /// new tile joins after.
    #[test]
    fn a_later_terrain_edit_lands_over_an_earlier() {
        let run = |at: u32, byte: u8| TileWrite { at, bytes: vec![byte; 2] };
        let zone = AssetId::from_bytes([1; 16]);
        let mut first = TerrainEdit {
            zone,
            side: 33,
            tiles: vec![TileWrites { cell: [0, 0], writes: vec![run(64, 1)] }],
        };
        first.merge(TerrainEdit {
            zone,
            side: 33,
            tiles: vec![
                TileWrites { cell: [1, 0], writes: vec![run(70, 3)] },
                TileWrites { cell: [0, 0], writes: vec![run(64, 2)] },
            ],
        });
        assert_eq!(first.tiles.len(), 2);
        assert_eq!(first.tiles[0].writes, [run(64, 1), run(64, 2)], "the later lands over the earlier");
        assert_eq!(first.tiles[1].cell, [1, 0]);
        assert_eq!(first.bytes(), 6);
    }

    #[test]
    fn frames_too_large_are_refused_unread() {
        let mut wire = Vec::new();
        wire.extend_from_slice(&(MAX_FRAME as u32 + 1).to_le_bytes());
        let error = read_frame::<Request>(&mut wire.as_slice()).unwrap_err();
        assert!(matches!(error, LinkError::FrameTooLarge(len) if len == MAX_FRAME + 1), "{error}");
        let huge = RequestBody::PackChunk { offset: 0, bytes: vec![0; MAX_FRAME] };
        let error = write_frame(&mut Vec::new(), &Request { id: 1, body: huge }).unwrap_err();
        assert!(matches!(error, LinkError::FrameTooLarge(_)), "{error}");
    }

    #[test]
    fn trailing_bytes_are_refused_without_losing_the_next_frame() {
        let mut wire = Vec::new();
        let request = Request { id: 7, body: RequestBody::Status };
        write_frame(&mut wire, &request).unwrap();
        wire.push(0);
        let len = (wire.len() - 4) as u32;
        wire[..4].copy_from_slice(&len.to_le_bytes());
        write_frame(&mut wire, &request).unwrap();
        let mut input = wire.as_slice();
        assert!(matches!(read_frame::<Request>(&mut input), Err(LinkError::TrailingBytes)));
        assert_eq!(read_frame::<Request>(&mut input).unwrap(), request);
        assert!(input.is_empty());
    }

    #[test]
    fn truncated_and_malformed_frames_are_errors() {
        let mut wire = Vec::new();
        write_frame(&mut wire, &Request { id: 4, body: RequestBody::Status }).unwrap();
        assert!(matches!(read_frame::<Request>(&mut &wire[..wire.len() - 1]), Err(LinkError::Closed)));
        assert!(matches!(read_frame::<Request>(&mut &wire[..2]), Err(LinkError::Closed)));
        assert!(matches!(read_frame::<Request>(&mut [].as_slice()), Err(LinkError::Closed)));
        // A variant past the last one.
        let garbage = [2, 0, 0, 0, 1, 99];
        assert!(matches!(read_frame::<Request>(&mut garbage.as_slice()), Err(LinkError::Malformed(_))));
    }

    #[test]
    fn preambles_name_the_protocol_and_refuse_other_versions() {
        let bytes = Preamble::CURRENT.to_bytes();
        assert_eq!(&bytes[..4], b"SPLK");
        let read = Preamble::read(&mut bytes.as_slice()).unwrap();
        assert_eq!(read, Preamble::CURRENT);
        read.check().unwrap();

        let newer = Preamble { version: PROTOCOL_VERSION + 1 }.to_bytes();
        let error = Preamble::read(&mut newer.as_slice()).unwrap().check().unwrap_err();
        assert!(
            matches!(error, LinkError::Version { peer, ours } if peer == PROTOCOL_VERSION + 1 && ours == PROTOCOL_VERSION)
        );
        assert!(error.to_string().contains("same source"), "{error}");

        let http = *b"GET / HT";
        assert!(matches!(Preamble::read(&mut http.as_slice()), Err(LinkError::NotALiveLink)));
        assert!(matches!(Preamble::read(&mut b"SP".as_slice()), Err(LinkError::Closed)));
    }
}
