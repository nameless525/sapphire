//! The world framework (spec §5.21, layer 4).
//!
//! # Owns
//!
//! - **Time of day** ([`tod`], M1 W1): the `TodCutscene` document, zone override volumes, a
//!   cutscene track, its own clock domain, the compiled-in default day, and the resolved look the
//!   app writes into the frame packet each frame. The model it runs, the `TodTimeline` document
//!   and its evaluation in OkLab, is [`sapphire_tod`]'s, re-exported in [`tod`]: a crate of its
//!   own, so tools resolve a day's keys without linking this crate or the renderer.
//! - **The character light rig** ([`light_rig`], M1 C2): presets for the key light and stylized
//!   GI characters are lit by (the `LightRigLibrary` document), each character's choice of
//!   preset, and their resolution under time of day and the camera into the lighting the app
//!   writes into the frame packet per character.
//! - **The proximity fade** ([`fade`], M1 C7): how a character fades out as the camera comes
//!   close to its body, resolved per character into the opacity the app writes into the frame
//!   packet.
//! - **Combat's screen effects** ([`screen_effects`], M1 P3): the effect presets (the
//!   `EffectLibrary` document) and the stack of effects gameplay pushes, each on its own timeline
//!   and clock, resolved once per frame into the post effects the app writes into the frame
//!   packet.
//! - **Cut-ins** ([`cutin`], M5 L10): the close-ups a big move cuts across the frame (the
//!   `CutInLibrary` document): what the character's stand plays, the camera on its joint, its light
//!   and backdrop, and the interface's panel and when it comes and goes, as a quad of the draw list.
//!
//! - **Weather** ([`weather`], M6 W8a): the shipped weather states, a zone's plan of when and where each
//!   shows, and the system choosing the world's state each frame (by the schedule, a region, a story
//!   flag's override, a cutscene's key and the tool) and blending a change over seconds of world time,
//!   into time of day's look and the `WeatherFrame`. Presentation only: the simulation never reads it.
//! - **Fog volumes** ([`fog_volumes`], M6 V2): a zone's local fog placed by its shape, and the frame's nearest
//!   chosen for the frame packet, the last fading in, the weather's fog density in each.
//! - **Streaming a zone's cells** ([`streaming`], M3 W2): by distance from a focus, within a budget of
//!   entities or microseconds a frame, for presentation only: the simulation streams nothing.
//! - **The world's own effects** ([`effects`], M6 N9): a second effects world beside combat's, on the world's
//!   clock and a budget of its own, playing a zone's placed effects while their cells are in and what other
//!   systems start in the world, appended to the frame's effects after combat's.
//! - **Falling leaves and petals** ([`shed`], M6 G5): which of a zone's trees shed near the eye, how often in the
//!   wind's gusts and in a blow, from where in their crowns; the world's own effects draw them.
//!
//! The rest of spec §5.21 (zone transitions and encounter volumes) arrives with M3; time of day's
//! volumes become zone data then.
//!
//! # Does not own
//!
//! - Rendering: the renderer sees only the plain scene constants time of day resolves into the
//!   `FramePacket`, and each character's resolved lighting (rule R4: `sapphire_render` never
//!   depends on this crate). The sky, fog, ambient, shadow and character packages (W2–W5, R4,
//!   C1, C2) read those values. The zone's sky material (its maps and the shapes of discs and
//!   clouds) is content the app hands the renderer beside them.
//! - The frame loop and extraction: the app ticks time of day and the screen effects in the
//!   fixed step ([`tod::tick_time_of_day`], [`screen_effects::tick_screen_effects`]), resolves
//!   them once per frame and writes the packet.
//! - Deciding when effects play: gameplay pushes them (M2's cues; the sandbox and the overlay
//!   for now).
//! - Cutscene playback: a track plays on the world's clock, or a sequencer
//!   (`sapphire_sequencer`, M3) seeks it.
//! - Loading timelines and presets from packs (A4): the default day, the default light rig
//!   presets and the sample effect presets are compiled in for now.

pub mod ambience;
pub mod cutin;
pub mod effects;
pub mod fade;
pub mod field;
pub mod fog_volumes;
pub mod light_rig;
pub mod screen_effects;
pub mod shed;
pub mod streaming;
pub mod tod;
pub mod weather;
