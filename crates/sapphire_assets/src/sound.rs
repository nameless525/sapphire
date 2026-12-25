//! Cooked sounds (`.ssound`, M2 E1, spec §5.15): an Ogg Vorbis file as it was authored, with what
//! the cooker learned by decoding all of it.
//!
//! The target format is Vorbis on every platform (spec §5.27's table), so the cook copies the file
//! rather than transcoding it, and packs store its blocks raw: Vorbis doesn't compress further.
//! [`Sound::from_vorbis`] is the cooker's check and [`ArchivedSound::decode`] the runtime's load,
//! through one decoder, [`decode_vorbis`], so what cooks is what plays. `lewton` is pure Rust with
//! no unsafe code, so a bad file is an error rather than undefined behavior.
//!
//! Decoding is load-time work (under 1/300 of a sound's length on an Apple M5 core, by
//! `sapphire_audio`'s `tests/costs.rs`), done before the first play, and never on the audio callback.
//! A mixer holds the decoded [`DecodedSound`], so playing costs no decoding at all; or, for a sound it streams
//! (M6 U8a), it holds the cooked file and a worker decodes it a packet at a time as it plays, through
//! [`VorbisPackets`], which [`decode_vorbis`] is built on, so a streamed sound plays the same samples.
//!
//! A voice sound also carries its mouth curve (M5 C6, [`Sound::mouth`]): what a face says it with, cooked
//! from the decoded samples by [`MouthCurve::analyze`] when its sidecar asks, and read with the sound.

use std::collections::HashSet;
use std::io::{Cursor, SeekFrom};

use bevy_reflect::TypePath;
use lewton::audio::{PreviousWindowRight, read_audio_packet_generic};
use lewton::header::{IdentHeader, SetupHeader, read_header_comment, read_header_ident, read_header_setup};
use lewton::samples::InterleavedSamples;
use ogg::PacketReader;
use sapphire_reflect::Versioned;
use sapphire_serialize::cooked::{AlignedVec, CookedError};

use crate::mouth::{ArchivedMouthCurve, MouthCurve};

/// Conventional file extension for cooked sounds.
pub const SOUND_EXTENSION: &str = "ssound";

/// The pack the cooker puts sounds and cues in, which an app that plays sound mounts. Every other
/// app never reads it, so what it holds costs them nothing but the disk.
pub const AUDIO_PACK: &str = "audio";

/// The longest sound a cook accepts, in frames: ten minutes at 48 kHz. Sounds are decoded into
/// memory whole, so a longer one needs streaming (music, M3).
pub const MAX_SOUND_FRAMES: u32 = 48_000 * 600;

/// Sample rates a sound may have, in hertz.
pub const SOUND_SAMPLE_RATES: std::ops::RangeInclusive<u32> = 8_000..=192_000;

/// A cooked sound. See the [module docs](self).
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::assets"]
pub struct Sound {
    /// Frames per second.
    pub sample_rate: u32,
    /// 1 (mono) or 2 (stereo).
    pub channels: u32,
    /// Decoded length, in frames.
    pub frames: u32,
    /// The Ogg Vorbis file, byte for byte.
    pub vorbis: Vec<u8>,
    /// A voice's mouth through it (M5 C6), [`MouthCurve::frames_for`] its length. None for any other sound.
    pub mouth: Option<MouthCurve>,
}

impl Versioned for Sound {
    /// 1: M2 E1. 2: M5 C6's mouth curve.
    const VERSION: u32 = 2;
}

/// A sound as a mixer takes it: interleaved samples, nominally within -1 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct DecodedSound {
    /// Frames per second.
    pub sample_rate: u32,
    /// 1 (mono) or 2 (stereo).
    pub channels: u32,
    /// `channels` samples per frame.
    pub samples: Vec<f32>,
}

impl DecodedSound {
    /// Length in frames.
    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels.max(1) as usize
    }
}

/// A sound that can't be read.
#[derive(Debug, thiserror::Error)]
pub enum SoundError {
    /// The envelope, the schema version or the archive itself.
    #[error(transparent)]
    Cooked(#[from] CookedError),
    #[error("the Vorbis stream can't be decoded: {0}")]
    Decode(String),
    #[error("{channels} channels: a sound is mono or stereo")]
    Channels { channels: u32 },
    #[error("sample rate {rate} Hz is outside {min} to {max}", min = SOUND_SAMPLE_RATES.start(), max = SOUND_SAMPLE_RATES.end())]
    SampleRate { rate: u32 },
    #[error("the sound holds no audio")]
    Silent,
    #[error("{frames} frames are more than the {MAX_SOUND_FRAMES} a sound may hold")]
    TooLong { frames: u64 },
    #[error("the stream changes from {expected} channels to {found} partway")]
    ChannelsChange { expected: u32, found: u32 },
    #[error("the stream changes from {expected} Hz to {found} Hz partway")]
    SampleRateChange { expected: u32, found: u32 },
    #[error("decoded {found} Hz, but the cooked sound says {expected} Hz")]
    SampleRateMismatch { expected: u32, found: u32 },
    #[error("decoded {found} channels, but the cooked sound says {expected}")]
    ChannelsMismatch { expected: u32, found: u32 },
    #[error("decoded {found} frames, but the cooked sound says {expected}")]
    Length { expected: u32, found: u64 },
    #[error("the mouth curve has {found} frames, and a sound this long has {expected}")]
    MouthLength { expected: usize, found: usize },
}

impl Sound {
    /// Decodes all of `vorbis` to check it and learn its format: what a cook does with a source.
    pub fn from_vorbis(vorbis: Vec<u8>) -> Result<Self, SoundError> {
        let decoded = walk_vorbis(&vorbis, |_| {})?;
        Ok(Self {
            sample_rate: decoded.sample_rate,
            channels: decoded.channels,
            frames: decoded.frames,
            vorbis,
            mouth: None,
        })
    }

    /// The sound with its mouth curve, from decoding it again: what a cook does with a voice's.
    pub fn with_mouth(self) -> Result<Self, SoundError> {
        let mouth = MouthCurve::analyze(&self.decode()?);
        Ok(Self { mouth: Some(mouth), ..self })
    }

    /// Checks every packet and the cooked metadata without retaining PCM, before replacing a live stream.
    pub fn check_stream(&self) -> Result<(), SoundError> {
        let format = walk_vorbis(&self.vorbis, |_| {})?;
        check_decoded(format, self.sample_rate, self.channels, self.frames)
    }

    /// Decodes the stream as [`ArchivedSound::decode`] does, for a sound copied out of its pack
    /// ([`ArchivedSound::to_sound`]): what a worker decodes while the pack's bytes stay where they are.
    pub fn decode(&self) -> Result<DecodedSound, SoundError> {
        checked(decode_vorbis(&self.vorbis)?, self.sample_rate, self.channels, self.frames)
    }

    pub fn to_cooked(&self) -> Result<AlignedVec, CookedError> {
        sapphire_serialize::to_cooked(self)
    }

    /// Reads cooked bytes in place, checking the envelope, the archive and the format's numbers.
    /// The stream itself is checked by decoding it ([`ArchivedSound::decode`]).
    pub fn read(bytes: &[u8]) -> Result<&ArchivedSound, SoundError> {
        let sound = sapphire_serialize::access::<Self>(bytes)?;
        check_format(sound.sample_rate.to_native(), sound.channels.to_native())?;
        if sound.frames == 0 || sound.vorbis.is_empty() {
            return Err(SoundError::Silent);
        }
        let frames = sound.frames.to_native();
        if frames > MAX_SOUND_FRAMES {
            return Err(SoundError::TooLong { frames: u64::from(frames) });
        }
        if let Some(mouth) = sound.mouth.as_ref() {
            let expected = MouthCurve::frames_for(frames, sound.sample_rate.to_native());
            if mouth.frames.len() != expected {
                return Err(SoundError::MouthLength { expected, found: mouth.frames.len() });
            }
        }
        Ok(sound)
    }
}

impl ArchivedSound {
    /// Decodes the stream, checking its format and length against what the cook found.
    /// Load-time work: see the [module docs](self).
    pub fn decode(&self) -> Result<DecodedSound, SoundError> {
        let (sample_rate, channels, frames) =
            (self.sample_rate.to_native(), self.channels.to_native(), self.frames.to_native());
        checked(decode_vorbis(&self.vorbis)?, sample_rate, channels, frames)
    }

    /// The sound, out of its pack: a copy of its stream to decode elsewhere ([`Sound::decode`]).
    #[must_use]
    pub fn to_sound(&self) -> Sound {
        Sound {
            sample_rate: self.sample_rate.to_native(),
            channels: self.channels.to_native(),
            frames: self.frames.to_native(),
            vorbis: self.vorbis.to_vec(),
            mouth: self.mouth.as_ref().map(ArchivedMouthCurve::to_curve),
        }
    }
}

/// `decoded`, if its format and length are what the cook found.
fn checked(
    decoded: DecodedSound,
    sample_rate: u32,
    channels: u32,
    frames: u32,
) -> Result<DecodedSound, SoundError> {
    let format = DecodedFormat {
        sample_rate: decoded.sample_rate,
        channels: decoded.channels,
        frames: decoded.frames() as u32,
    };
    check_decoded(format, sample_rate, channels, frames)?;
    Ok(decoded)
}

fn check_decoded(
    decoded: DecodedFormat,
    sample_rate: u32,
    channels: u32,
    frames: u32,
) -> Result<(), SoundError> {
    if decoded.sample_rate != sample_rate {
        return Err(SoundError::SampleRateMismatch { expected: sample_rate, found: decoded.sample_rate });
    }
    if decoded.channels != channels {
        return Err(SoundError::ChannelsMismatch { expected: channels, found: decoded.channels });
    }
    if decoded.frames != frames {
        return Err(SoundError::Length { expected: frames, found: u64::from(decoded.frames) });
    }
    Ok(())
}

/// Decodes a whole Ogg Vorbis file.
pub fn decode_vorbis(vorbis: &[u8]) -> Result<DecodedSound, SoundError> {
    sapphire_core::frame_loads::count(sapphire_core::frame_loads::LoadWork::Decode);
    let mut samples = Vec::new();
    let format = walk_vorbis(vorbis, |packet| samples.extend_from_slice(packet))?;
    Ok(DecodedSound { sample_rate: format.sample_rate, channels: format.channels, samples })
}

struct DecodedFormat {
    sample_rate: u32,
    channels: u32,
    frames: u32,
}

/// Cook and runtime validate every decoded packet together. The cook needs only the count; it
/// must not retain the whole PCM buffer just to discard it after learning the stream's format.
fn walk_vorbis(vorbis: &[u8], mut consume: impl FnMut(&[f32])) -> Result<DecodedFormat, SoundError> {
    let mut packets = VorbisPackets::new(vorbis);
    while let Some(packet) = packets.next_packet()? {
        consume(&packet);
    }
    let (sample_rate, channels) = packets.format.expect("a nonempty decoded stream has a format");
    Ok(DecodedFormat { sample_rate, channels, frames: packets.frames as u32 })
}

/// An Ogg Vorbis file decoded a packet at a time (M6 U8a): [`decode_vorbis`]'s samples, packet for packet, and
/// checked as it checks them, for a stream's worker that holds a few packets of a sound rather than all of it.
/// `B` is the file's bytes, shared rather than copied (a slice, or an `Arc` the caller wraps).
///
/// Each logical stream of a chain is read by a reader of its own: lewton 0.10.2's chaining path seeds its granule
/// counter from the first audio packet's page end, even before that page has ended, so a short, single-audio-page
/// chain loses its final packet. Independent readers keep precisely the samples of decoding the component files,
/// their end trimming included.
pub struct VorbisPackets<B: AsRef<[u8]>> {
    bytes: B,
    /// Where the next logical stream begins, in `bytes`.
    next: usize,
    reader: Option<Reader<B>>,
    serials: HashSet<u32>,
    /// The sample rate and channels of the first logical stream, which every other must keep.
    format: Option<(u32, u32)>,
    /// Frames decoded so far.
    frames: u64,
}

/// Lewton's high-level reader trims the last packet only after seeing an earlier audio
/// page. Read the same packets and headers directly so the first page can also be the last.
struct Reader<B: AsRef<[u8]>> {
    packets: PacketReader<Cursor<Part<B>>>,
    ident: IdentHeader,
    setup: SetupHeader,
    window: PreviousWindowRight,
    /// Per-channel frame position within this logical stream, independent of earlier links.
    position: u64,
    end: u64,
}

impl<B: AsRef<[u8]>> Reader<B> {
    fn next_packet(&mut self) -> Result<Option<Vec<f32>>, SoundError> {
        let packet = self.packets.read_packet().map_err(|error| SoundError::Decode(error.to_string()))?;
        let Some(packet) = packet else { return Ok(None) };
        let decoded = read_audio_packet_generic::<InterleavedSamples<f32>>(
            &self.ident,
            &self.setup,
            &packet.data,
            &mut self.window,
        )
        .map_err(|error| SoundError::Decode(error.to_string()))?;
        let channels = decoded.channel_count;
        if channels != usize::from(self.ident.audio_channels) {
            return Err(SoundError::ChannelsChange {
                expected: u32::from(self.ident.audio_channels),
                found: channels as u32,
            });
        }
        let mut samples = decoded.samples;
        // The end position counts frames, not interleaved samples. The all-ones unknown
        // position places no limit. Keep reading through EOS for packet and CRC checks.
        let frames = (samples.len() / channels) as u64;
        let keep = frames.min(self.end.saturating_sub(self.position));
        samples.truncate(keep as usize * channels);
        // A stream can start at a nonzero offset. Anchor at each known page boundary
        // instead of interpreting the final absolute position as the stream's length.
        self.position = if packet.last_in_page() && packet.absgp_page() != u64::MAX {
            packet.absgp_page()
        } else {
            self.position.saturating_add(keep)
        };
        Ok(Some(samples))
    }
}

/// One logical stream of a file's bytes, as its reader reads them.
#[derive(Clone)]
struct Part<B> {
    bytes: B,
    range: std::ops::Range<usize>,
}

impl<B: AsRef<[u8]>> AsRef<[u8]> for Part<B> {
    fn as_ref(&self) -> &[u8] {
        &self.bytes.as_ref()[self.range.clone()]
    }
}

impl<B: AsRef<[u8]> + Clone> VorbisPackets<B> {
    /// Ready to decode `bytes` from its first packet. Nothing is read until [`Self::next_packet`].
    pub fn new(bytes: B) -> Self {
        Self { bytes, next: 0, reader: None, serials: HashSet::new(), format: None, frames: 0 }
    }

    /// The next packet's samples, interleaved in the file's channels; `None` past the last. An error is the
    /// file's: it can't be decoded, changes format, holds nothing or is too long.
    pub fn next_packet(&mut self) -> Result<Option<Vec<f32>>, SoundError> {
        loop {
            if let Some(reader) = &mut self.reader {
                if let Some(samples) = reader.next_packet()? {
                    self.frames += (samples.len() / usize::from(reader.ident.audio_channels)) as u64;
                    if self.frames > u64::from(MAX_SOUND_FRAMES) {
                        return Err(SoundError::TooLong { frames: self.frames });
                    }
                    return Ok(Some(samples));
                }
                self.reader = None;
            }
            // Past the last logical stream, once one has opened.
            if self.format.is_some() && self.next == self.bytes.as_ref().len() {
                return if self.frames == 0 { Err(SoundError::Silent) } else { Ok(None) };
            }
            self.open_next()?;
        }
    }

    /// Starts decoding the same immutable bytes from the beginning, including any lead-in.
    /// Keeps any known format. A loop within the first logical stream also keeps its
    /// validated Vorbis codebooks.
    pub fn rewind(&mut self) -> Result<(), SoundError> {
        if self.serials.len() == 1
            && let Some(reader) = &mut self.reader
        {
            // Re-read the pages through ogg so it checks their CRCs. As in lewton's
            // read_headers, consume identification, comment and setup, then discard any
            // unread packets on that page. logical_stream already excluded multiplexing.
            let invalid = |error: ogg::OggReadError| SoundError::Decode(error.to_string());
            reader.packets.seek_bytes(SeekFrom::Start(0)).map_err(|error| invalid(error.into()))?;
            for _ in 0..3 {
                reader.packets.read_packet_expected().map_err(invalid)?;
            }
            reader.packets.delete_unread_packets();
            reader.window = PreviousWindowRight::new();
            reader.position = 0;
        } else {
            // A later link has its own setup. Reopen the first on the next packet.
            self.reader = None;
            self.next = 0;
            self.serials.clear();
        }
        self.frames = 0;
        Ok(())
    }

    /// The sample rate and channels decoded, once the first packet has been asked for.
    pub fn format(&self) -> Option<(u32, u32)> {
        self.format
    }

    /// Opens the logical stream at [`Self::next`], checking its format against the first's.
    fn open_next(&mut self) -> Result<(), SoundError> {
        let decode_error = |error: lewton::VorbisError| SoundError::Decode(error.to_string());
        let (length, serial, end) = logical_stream(&self.bytes.as_ref()[self.next..])?;
        if !self.serials.insert(serial) {
            return Err(SoundError::Decode("chained Ogg streams reuse a serial number".into()));
        }
        let part = Part { bytes: self.bytes.clone(), range: self.next..self.next + length };
        self.next += length;
        let mut packets = PacketReader::new(Cursor::new(part));
        // As lewton's read_headers does, in a stream logical_stream has found unmultiplexed.
        let mut header = || packets.read_packet_expected().map_err(|error| decode_error(error.into()));
        let ident = read_header_ident(&header()?.data).map_err(|error| decode_error(error.into()))?;
        let comments = header()?.data;
        if !comments_fit(&comments) {
            return Err(SoundError::Decode("the comment header's lengths run past its end".into()));
        }
        read_header_comment(&comments).map_err(|error| decode_error(error.into()))?;
        let setup = header()?.data;
        if !codebooks_fit(&setup) {
            return Err(SoundError::Decode("the setup header's codebooks are too large".into()));
        }
        let blocks = (ident.blocksize_0, ident.blocksize_1);
        let setup = read_header_setup(&setup, ident.audio_channels, blocks)
            .map_err(|error| decode_error(error.into()))?;
        packets.delete_unread_packets();
        let channels = u32::from(ident.audio_channels);
        let sample_rate = ident.audio_sample_rate;
        if let Some((expected_rate, expected_channels)) = self.format {
            if channels != expected_channels {
                return Err(SoundError::ChannelsChange { expected: expected_channels, found: channels });
            }
            if sample_rate != expected_rate {
                return Err(SoundError::SampleRateChange { expected: expected_rate, found: sample_rate });
            }
        } else {
            check_format(sample_rate, channels)?;
            self.format = Some((sample_rate, channels));
        }
        self.reader =
            Some(Reader { packets, ident, setup, window: PreviousWindowRight::new(), position: 0, end });
        Ok(())
    }
}

/// Whether a comment header's lengths stay within it. Lewton makes room for each, and for as many comments
/// as the header counts, before it reads any: up to 200 GB for a few bytes, and a failed allocation aborts.
fn comments_fit(packet: &[u8]) -> bool {
    fn length(rest: &mut &[u8]) -> Option<u32> {
        let (length, after) = rest.split_first_chunk()?;
        *rest = after;
        Some(u32::from_le_bytes(*length))
    }
    fn skip(rest: &mut &[u8]) -> Option<()> {
        let text = length(rest)?;
        *rest = rest.get(text as usize..)?;
        Some(())
    }
    // Past the packet's type and "vorbis", which lewton checks: the vendor, then the comments.
    let mut rest = packet.get(7..).unwrap_or_default();
    let mut walk = || {
        skip(&mut rest)?;
        (0..length(&mut rest)?).try_for_each(|_| skip(&mut rest))
    };
    walk().is_some()
}

/// The most numbers a stream's codebooks may unfold to together: what libvorbis lets one of them hold.
const MAX_CODEBOOK_NUMBERS: u64 = 1 << 24;

/// Whether a setup header's codebooks unfold to at most [`MAX_CODEBOOK_NUMBERS`]. A few bytes can describe
/// one of `2^24` entries by `2^16` dimensions, which lewton would fill memory with. One cut short is
/// lewton's to refuse.
fn codebooks_fit(packet: &[u8]) -> bool {
    // Past the packet's type and "vorbis", which lewton checks.
    let mut at = 7 * 8;
    let mut take = |bits: u32| {
        let value = (0..bits as usize).try_fold(0_u32, |value, bit| {
            let byte = packet.get((at + bit) / 8)?;
            Some(value | u32::from(byte >> ((at + bit) % 8) & 1) << bit)
        })?;
        at += bits as usize;
        Some(value)
    };
    let mut room = MAX_CODEBOOK_NUMBERS;
    let mut walk = || {
        for _ in 0..=take(8)? {
            let (_sync, dimensions, entries) = (take(24)?, take(16)?, take(24)?);
            let ordered = take(1)? == 1;
            if ordered {
                take(5)?;
                let mut left = entries;
                while left > 0 {
                    left = left.checked_sub(take(u32::BITS - left.leading_zeros())?)?;
                }
            } else {
                let sparse = take(1)? == 1;
                for _ in 0..entries {
                    if !sparse || take(1)? == 1 {
                        take(5)?;
                    }
                }
            }
            let lookup = take(4)?;
            let numbers = u64::from(entries) * if lookup == 0 { 1 } else { u64::from(dimensions) };
            if numbers > room || (lookup != 0 && dimensions == 0) {
                return Some(false);
            }
            room -= numbers;
            if lookup != 0 {
                take(32)?;
                take(32)?;
                let bits = take(4)? + 1;
                take(1)?;
                let values = match (lookup, dimensions) {
                    (1, 1) => entries,
                    // The largest whole number whose power of the dimensions is within the entries.
                    (1, _) => (1_u32..)
                        .take_while(|v| v.checked_pow(dimensions).is_some_and(|power| power <= entries))
                        .count() as u32,
                    _ => numbers as u32,
                };
                for _ in 0..values {
                    take(bits)?;
                }
            }
        }
        Some(true)
    };
    walk().unwrap_or(true)
}

/// Finds a complete, unmultiplexed logical stream using Ogg page framing only. Lewton still
/// validates every page's checksum, Vorbis header and audio packet. Exact page boundaries keep
/// capture-pattern bytes in packet payloads from being mistaken for a new stream. The cooked
/// format holds pure Vorbis audio; interleaved logical streams are outside that contract.
/// Returns byte length, serial number and final granule position.
fn logical_stream(bytes: &[u8]) -> Result<(usize, u32, u64), SoundError> {
    let invalid = |message: &str| SoundError::Decode(message.into());
    let mut offset = 0;
    let mut serial = None;
    let mut sequence = 0_u32;
    loop {
        let header = bytes
            .get(offset..)
            .and_then(|tail| tail.get(..27))
            .ok_or_else(|| invalid("missing or truncated Ogg page header or end-of-stream page"))?;
        if &header[..4] != b"OggS" {
            return Err(invalid("expected an Ogg page capture pattern"));
        }
        let page_serial = u32::from_le_bytes(header[14..18].try_into().expect("four header bytes"));
        let page_sequence = u32::from_le_bytes(header[18..22].try_into().expect("four header bytes"));
        if let Some(serial) = serial {
            if page_serial != serial || header[5] & 2 != 0 {
                return Err(invalid("multiplexed Ogg streams are not a single sound"));
            }
        } else {
            if header[5] & 2 == 0 {
                return Err(invalid("the first Ogg page must begin a logical stream"));
            }
            serial = Some(page_serial);
        }
        if page_sequence != sequence {
            return Err(invalid("Ogg pages are out of sequence"));
        }
        sequence = sequence.wrapping_add(1);
        let table_start = offset + 27;
        let body_start = table_start + usize::from(header[26]);
        let table =
            bytes.get(table_start..body_start).ok_or_else(|| invalid("truncated Ogg lacing table"))?;
        let body_len: usize = table.iter().map(|&length| usize::from(length)).sum();
        let end = body_start + body_len;
        if end > bytes.len() {
            return Err(invalid("truncated Ogg page body"));
        }
        if header[5] & 4 != 0 {
            let granule = u64::from_le_bytes(header[6..14].try_into().expect("eight header bytes"));
            return Ok((end, page_serial, granule));
        }
        offset = end;
    }
}

fn check_format(sample_rate: u32, channels: u32) -> Result<(), SoundError> {
    if !(1..=2).contains(&channels) {
        return Err(SoundError::Channels { channels });
    }
    if !SOUND_SAMPLE_RATES.contains(&sample_rate) {
        return Err(SoundError::SampleRate { rate: sample_rate });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;
    use lewton::inside_ogg::OggStreamReader;

    /// One of the Kenney sounds the repository holds.
    fn sample() -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../content/third_party/kenney_impact_sounds/Audio/impactMetal_heavy_000.ogg");
        fs::read(path).expect("the sample sound")
    }

    #[test]
    fn a_cooked_sound_reads_and_decodes_to_what_the_cook_found() {
        let sound = Sound::from_vorbis(sample()).unwrap();
        assert!(sound.frames > 0, "the sample has audio");
        assert!(sound.channels == 1 || sound.channels == 2);
        let cooked = sound.to_cooked().unwrap();
        let read = Sound::read(&cooked).unwrap();
        assert_eq!(read.vorbis.as_slice(), sound.vorbis.as_slice());
        let decoded = read.decode().unwrap();
        assert_eq!(decoded.frames() as u32, sound.frames);
        assert_eq!((decoded.sample_rate, decoded.channels), (sound.sample_rate, sound.channels));
        assert!(decoded.samples.iter().all(|sample| sample.is_finite()));
        assert!(decoded.samples.iter().any(|sample| sample.abs() > 0.01), "it isn't silence");
    }

    #[test]
    fn what_is_not_vorbis_is_an_error() {
        assert!(matches!(Sound::from_vorbis(b"not an ogg file".to_vec()), Err(SoundError::Decode(_))));
        assert!(matches!(Sound::from_vorbis(Vec::new()), Err(SoundError::Decode(_))));
        // Cut through its headers: never a panic, whatever is left.
        let whole = sample();
        for len in [4, 28, 64, 256, 1024] {
            assert!(Sound::from_vorbis(whole[..len.min(whole.len())].to_vec()).is_err(), "{len} bytes");
        }
    }

    #[test]
    fn chained_streams_must_keep_one_format() {
        let content = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/third_party");
        let bell = fs::read(content.join("kenney_impact_sounds/Audio/impactBell_heavy_001.ogg")).unwrap();
        let pot = fs::read(content.join("kenney_rpg_audio/Audio/metalPot1.ogg")).unwrap();
        let mono = fs::read(content.join("kenney_interface_sounds/Audio/select_006.ogg")).unwrap();
        for (first, second, expected, found) in [(&bell, &pot, 44_100, 48_000), (&pot, &bell, 48_000, 44_100)]
        {
            let chain = [first.as_slice(), second.as_slice()].concat();
            assert!(
                matches!(decode_vorbis(&chain), Err(SoundError::SampleRateChange { expected: a, found: b }) if (a,b) == (expected,found))
            );
            assert!(matches!(Sound::from_vorbis(chain), Err(SoundError::SampleRateChange { .. })));
        }
        let chain = [bell.as_slice(), mono.as_slice()].concat();
        assert!(matches!(decode_vorbis(&chain), Err(SoundError::ChannelsChange { expected: 2, found: 1 })));
    }

    #[test]
    fn same_format_chains_preserve_every_component_sample() {
        let content = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../content/third_party/kenney_impact_sounds/Audio");
        let bell = fs::read(content.join("impactBell_heavy_001.ogg")).unwrap();
        let footstep = fs::read(content.join("footstep_carpet_000.ogg")).unwrap();
        assert_eq!(logical_stream(&footstep).unwrap().2, 6385);
        assert_eq!(Sound::from_vorbis(footstep.clone()).unwrap().frames, 6385);
        assert_eq!(decode_vorbis(&footstep).unwrap().frames(), 6385);
        for parts in [[&bell, &footstep], [&footstep, &bell]] {
            let chain = [parts[0].as_slice(), parts[1].as_slice()].concat();
            let expected: Vec<_> = parts
                .iter()
                .flat_map(|part| decode_vorbis(part).unwrap().samples)
                .map(f32::to_bits)
                .collect();
            let decoded = decode_vorbis(&chain).unwrap();
            let mut stream = VorbisPackets::new(chain.as_slice());
            let mut samples = Vec::new();
            while let Some(packet) = stream.next_packet().unwrap() {
                samples.extend(packet);
            }
            assert_eq!(samples, decoded.samples);
            assert_eq!(
                decoded.samples.iter().copied().map(f32::to_bits).collect::<Vec<_>>(),
                expected,
                "chain equals independent component decoding, bit for bit"
            );
            let sound = Sound::from_vorbis(chain).unwrap();
            assert_eq!(sound.frames as usize, decoded.frames());
            assert_eq!(Sound::read(&sound.to_cooked().unwrap()).unwrap().decode().unwrap(), decoded);
        }
    }

    /// M6 U8a: a stream's worker reads the file a packet at a time from shared bytes, and gets the whole decode's
    /// samples, bit for bit, chains included.
    #[test]
    fn packets_from_shared_bytes_are_the_whole_decode() {
        let content = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../content/third_party/kenney_impact_sounds/Audio");
        let bell = fs::read(content.join("impactBell_heavy_001.ogg")).unwrap();
        let chain = [sample().as_slice(), bell.as_slice()].concat();
        for file in [sample(), chain] {
            let whole = decode_vorbis(&file).unwrap();
            let mut packets = VorbisPackets::new(std::sync::Arc::<[u8]>::from(file));
            let mut streamed = Vec::new();
            while let Some(packet) = packets.next_packet().unwrap() {
                streamed.extend(packet);
            }
            assert_eq!(
                streamed.iter().map(|sample| sample.to_bits()).collect::<Vec<_>>(),
                whole.samples.iter().map(|sample| sample.to_bits()).collect::<Vec<_>>()
            );
            assert!(packets.next_packet().unwrap().is_none(), "and past the end, nothing more");

            // The worker loops before asking for EOF, sometimes mid-file. Compare both
            // a partial loop and a full one, then cross the seam once more.
            let format = packets.format().unwrap();
            for until in [whole.samples.len() / 3, whole.samples.len(), whole.samples.len()] {
                packets.rewind().unwrap();
                assert_eq!(packets.format(), Some(format));
                let mut count = 0;
                while count < until {
                    let packet = packets.next_packet().unwrap().expect("not at EOF");
                    for sample in packet {
                        assert_eq!(sample.to_bits(), whole.samples[count].to_bits());
                        count += 1;
                    }
                }
            }
        }
    }

    fn page_end(bytes: &[u8], start: usize) -> usize {
        let table_end = start + 27 + usize::from(bytes[start + 26]);
        table_end + bytes[start + 27..table_end].iter().map(|&length| usize::from(length)).sum::<usize>()
    }

    fn edit_pages(bytes: &mut [u8], mut edit: impl FnMut(&mut [u8])) {
        let mut start = 0;
        while start < bytes.len() {
            let end = page_end(bytes, start);
            edit(&mut bytes[start..end]);
            bytes[start + 22..start + 26].fill(0);
            // Ogg's non-reflected CRC-32 polynomial, over the full page with checksum zeroed.
            let mut crc = 0_u32;
            for &byte in &bytes[start..end] {
                crc ^= u32::from(byte) << 24;
                for _ in 0..8 {
                    crc = (crc << 1) ^ if crc & 0x8000_0000 != 0 { 0x04c1_1db7 } else { 0 };
                }
            }
            bytes[start + 22..start + 26].copy_from_slice(&crc.to_le_bytes());
            start = end;
        }
    }

    #[test]
    fn comment_lengths_past_the_header_are_refused_before_room_is_made_for_them() {
        let whole = sample();
        let vendor = whole.windows(7).position(|bytes| bytes == b"\x03vorbis").unwrap() + 7;
        let length = u32::from_le_bytes(whole[vendor..vendor + 4].try_into().unwrap()) as usize;
        let count = vendor + 4 + length;
        for at in [vendor, count, count + 4] {
            let mut file = whole.clone();
            if at > count {
                file[count..count + 4].copy_from_slice(&1_u32.to_le_bytes());
            }
            file[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
            edit_pages(&mut file, |_| ());
            let error = decode_vorbis(&file).unwrap_err().to_string();
            assert!(error.contains("comment header's lengths"), "byte {at}: {error}");
        }
    }

    #[test]
    fn codebooks_that_unfold_past_the_most_are_refused_before_they_do() {
        let whole = sample();
        assert!(decode_vorbis(&whole).is_ok());
        let setup = whole.windows(7).position(|bytes| bytes == b"\x05vorbis").unwrap() + 7;
        // One codebook: 2^14 entries by 1,025 dimensions, every code 14 bits long, each number the same one.
        let fields: [(u32, u32); 12] = [
            (0, 8),
            (0x0056_4342, 24),
            (1025, 16),
            (1 << 14, 24),
            (1, 1),
            (13, 5),
            (1 << 14, 15),
            (1, 4),
            (0, 32),
            (0, 32),
            (0, 4),
            (0, 2),
        ];
        let mut file = whole;
        let mut at = setup * 8;
        for (value, bits) in fields {
            for bit in 0..bits {
                let set = u8::from(value >> bit & 1 == 1);
                file[at / 8] = file[at / 8] & !(1 << (at % 8)) | set << (at % 8);
                at += 1;
            }
        }
        edit_pages(&mut file, |_| ());
        let error = decode_vorbis(&file).unwrap_err().to_string();
        assert!(error.contains("codebooks are too large"), "{error}");
    }

    #[test]
    fn page_positions_can_have_an_offset_or_no_known_end() {
        let mut file = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/audio/generated/music/lantern_pad.ogg"),
        )
        .unwrap();
        let original = decode_vorbis(&file).unwrap();
        edit_pages(&mut file, |page| {
            let pos = u64::from_le_bytes(page[6..14].try_into().unwrap());
            if pos > 0 {
                page[6..14].copy_from_slice(&(pos + 8192).to_le_bytes());
            }
        });
        assert_eq!(decode_vorbis(&file).unwrap(), original);
        edit_pages(&mut file, |page| {
            if page[5] & 4 != 0 {
                page[6..14].copy_from_slice(&u64::MAX.to_le_bytes());
            }
        });
        let untrimmed = decode_vorbis(&file).unwrap();
        assert!(untrimmed.samples.starts_with(&original.samples));
    }

    #[test]
    fn an_empty_logical_component_does_not_make_a_nonempty_sound_silent() {
        let whole = sample();
        // Keep this fixture's original two header pages and its first (priming) audio packet.
        // That packet produces zero PCM frames; EOS granule zero makes a complete empty stream.
        let audio_start = page_end(&whole, page_end(&whole, 0));
        let table_end = audio_start + 27 + usize::from(whole[audio_start + 26]);
        let table = &whole[audio_start + 27..table_end];
        let segments = table.iter().position(|&length| length < 255).unwrap() + 1;
        let packet_len: usize = table[..segments].iter().map(|&length| usize::from(length)).sum();
        let mut empty = whole[..audio_start + 27].to_vec();
        empty[audio_start + 5] = 4; // EOS, no continued packet
        empty[audio_start + 6..audio_start + 14].copy_from_slice(&0_u64.to_le_bytes());
        empty[audio_start + 26] = segments as u8;
        empty.extend_from_slice(&table[..segments]);
        empty.extend_from_slice(&whole[table_end..table_end + packet_len]);
        edit_pages(&mut empty, |page| {
            page[14..18].copy_from_slice(&0x5350_4645_u32.to_le_bytes());
        });
        // Establish that the complete component reaches the decoder and really emits no PCM;
        // an invalid header, page or checksum must not be confused with the aggregate policy.
        let mut reader = OggStreamReader::new(Cursor::new(&empty)).unwrap();
        let priming = reader.read_dec_packet_generic::<InterleavedSamples<f32>>().unwrap().unwrap();
        assert!(priming.samples.is_empty());
        assert!(reader.read_dec_packet_generic::<InterleavedSamples<f32>>().unwrap().is_none());
        assert!(matches!(decode_vorbis(&empty), Err(SoundError::Silent)));
        assert!(matches!(Sound::from_vorbis(empty.clone()), Err(SoundError::Silent)));
        let expected = decode_vorbis(&whole).unwrap();
        for parts in [[whole.as_slice(), empty.as_slice()], [empty.as_slice(), whole.as_slice()]] {
            let chain = parts.concat();
            let decoded = decode_vorbis(&chain).unwrap();
            assert_eq!(decoded, expected);
            let cooked = Sound::from_vorbis(chain).unwrap().to_cooked().unwrap();
            assert_eq!(Sound::read(&cooked).unwrap().decode().unwrap(), expected);
        }
    }

    #[test]
    fn logical_stream_boundaries_do_not_hide_invalid_bytes() {
        let whole = sample();
        let (length, _, _) = logical_stream(&whole).unwrap();
        assert_eq!(length, whole.len());
        let mut trailing = whole.clone();
        trailing.extend_from_slice(b"garbage");
        assert!(decode_vorbis(&trailing).is_err());
        let duplicate = [whole.as_slice(), whole.as_slice()].concat();
        assert!(decode_vorbis(&duplicate).is_err(), "serials must be unique across a chain");
        let mut corrupt = whole.clone();
        let last = corrupt.len() - 1;
        corrupt[last] ^= 1;
        assert!(decode_vorbis(&corrupt).is_err(), "the decoder must still validate CRCs");
        for len in [0, 4, 26, 27, whole.len() - 1] {
            assert!(decode_vorbis(&whole[..len]).is_err());
        }
        // A second logical stream must be complete too; no silent truncation at a valid prefix.
        let mut truncated_chain = whole;
        truncated_chain.extend_from_slice(&sample()[..64]);
        assert!(decode_vorbis(&truncated_chain).is_err());
    }

    #[test]
    fn framing_requires_complete_sequential_unmultiplexed_streams() {
        // Container framing only: the decoder must still reject these pages without Vorbis
        // packets/CRCs, even though the boundary finder can delimit them.
        let page = |flags, serial: u32, sequence: u32| {
            let mut bytes = vec![0_u8; 27];
            bytes[..4].copy_from_slice(b"OggS");
            bytes[5] = flags;
            bytes[14..18].copy_from_slice(&serial.to_le_bytes());
            bytes[18..22].copy_from_slice(&sequence.to_le_bytes());
            bytes
        };
        let complete = [page(2, 1, 0), page(4, 1, 1)].concat();
        assert_eq!(logical_stream(&complete).unwrap().0, complete.len());
        assert!(decode_vorbis(&complete).is_err());
        for invalid in [
            page(2, 1, 0),                           // missing EOS
            [page(2, 1, 0), page(4, 2, 1)].concat(), // interleaved serial
            [page(2, 1, 0), page(4, 1, 2)].concat(), // missing page
            [page(2, 1, 0), page(6, 1, 1)].concat(), // new BOS before EOS
            page(4, 1, 0),                           // missing BOS
        ] {
            assert!(logical_stream(&invalid).is_err());
        }
    }

    #[test]
    fn counting_and_collecting_validate_the_same_packets() {
        let whole = sample();
        for bytes in [whole.as_slice(), &whole[..whole.len() / 2], b"not vorbis"] {
            let counted = Sound::from_vorbis(bytes.to_vec());
            let collected = decode_vorbis(bytes);
            match (counted, collected) {
                (Ok(sound), Ok(decoded)) => assert_eq!(
                    (sound.sample_rate, sound.channels, sound.frames as usize),
                    (decoded.sample_rate, decoded.channels, decoded.frames()),
                ),
                (Err(counted), Err(collected)) => assert_eq!(counted.to_string(), collected.to_string()),
                other => panic!("count and collect disagree: {other:?}"),
            }
        }
    }

    #[test]
    fn a_read_refuses_numbers_the_runtime_could_not_use() {
        let good = Sound::from_vorbis(sample()).unwrap();
        let cooked = |edit: fn(&mut Sound)| {
            let mut sound = good.clone();
            edit(&mut sound);
            sound.to_cooked().unwrap()
        };
        let channels = cooked(|sound| sound.channels = 6);
        assert!(matches!(Sound::read(&channels), Err(SoundError::Channels { channels: 6 })));
        let rate = cooked(|sound| sound.sample_rate = 1);
        assert!(matches!(Sound::read(&rate), Err(SoundError::SampleRate { rate: 1 })));
        let empty = cooked(|sound| sound.frames = 0);
        assert!(matches!(Sound::read(&empty), Err(SoundError::Silent)));
        let long = cooked(|sound| sound.frames = MAX_SOUND_FRAMES + 1);
        assert!(matches!(Sound::read(&long), Err(SoundError::TooLong { .. })));
        let wrong_rate = cooked(|sound| sound.sample_rate += 1);
        assert!(matches!(
            Sound::read(&wrong_rate).unwrap().decode(),
            Err(SoundError::SampleRateMismatch { .. })
        ));
        let wrong_channels = cooked(|sound| sound.channels = 3 - sound.channels);
        assert!(matches!(
            Sound::read(&wrong_channels).unwrap().decode(),
            Err(SoundError::ChannelsMismatch { .. })
        ));
        // The numbers pass but the stream is shorter than they say.
        let short = cooked(|sound| sound.frames += 1);
        let error = Sound::read(&short).unwrap().decode().unwrap_err();
        assert!(matches!(error, SoundError::Length { .. }));
        // A voice's curve comes back out of its pack, and one a frame short is refused.
        let voiced = good.clone().with_mouth().unwrap();
        assert_eq!(Sound::read(&voiced.to_cooked().unwrap()).unwrap().to_sound(), voiced);
        let mut curve = voiced.mouth.clone().unwrap();
        curve.frames.pop();
        let cut = Sound { mouth: Some(curve), ..voiced }.to_cooked().unwrap();
        assert!(matches!(Sound::read(&cut), Err(SoundError::MouthLength { .. })));
    }
}
