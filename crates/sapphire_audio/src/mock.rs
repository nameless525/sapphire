//! [`MockBackend`]: records what was asked, so game logic is tested with no device and no mixer.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use sapphire_assets::AssetId;
use sapphire_assets::mix::{Mix, OutputProfile, Reverb};
use sapphire_assets::sound::{DecodedSound, Sound};

use crate::backend::{
    AudioBackend, BusId, BusParams, DeviceState, DeviceStatus, MixRefused, StartError, StemStart,
    VoiceParams, VoiceSlot, VoiceStart,
};
use crate::master::DynamicRange;
use crate::stream::StreamStats;

/// One thing asked of a [`MockBackend`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MockCall {
    AddSound(AssetId),
    /// A sound to stream (M6 U8a).
    AddStreamedSound(AssetId),
    RemoveSound(AssetId),
    /// A mix with this many buses.
    SetMix {
        buses: usize,
    },
    /// A [`VoiceStart`]'s fields, flat.
    StartVoice {
        slot: VoiceSlot,
        sound: AssetId,
        bus: BusId,
        params: VoiceParams,
        frozen: bool,
        from_seconds: f64,
        looped: bool,
        fade_in: Duration,
        on_beat: Option<u64>,
    },
    SetVoice {
        slot: VoiceSlot,
        params: VoiceParams,
    },
    FreezeVoice {
        slot: VoiceSlot,
        frozen: bool,
    },
    StopVoice {
        slot: VoiceSlot,
        fade: Duration,
    },
    SetBus {
        bus: BusId,
        params: BusParams,
    },
    SetBusGain {
        bus: BusId,
        gain_db: f32,
        fade: Duration,
    },
    PauseBus {
        bus: BusId,
        paused: bool,
        fade: Duration,
    },
    SetOutputProfile(OutputProfile),
    SetDynamicRange(DynamicRange),
    SetOutputVolume(f32),
    /// The room's reverb (M6 U5), by its feedback, or none.
    SetRoom {
        feedback: Option<f32>,
        fade: Duration,
    },
    SetReverbSlots(u8),
    /// The stems are [`MockBackend::stems`].
    LoadMusic {
        tempo_bpm: f32,
        fade: Duration,
    },
    PlayMusic,
    /// A transition's segment (M6 U9), whose stems are [`MockBackend::readied`].
    ReadySegment,
    EnterSegment {
        beat: u64,
        fade: Duration,
    },
    EndLeftSegment,
    /// The readied segment dropped (M6 U9, after its review).
    DropReadiedSegment,
    /// The last entry called off: [`MockBackend::stems`] are the stems it left again, at their gains.
    CallOffEntry,
    FadeStem {
        stem: usize,
        gain_db: f32,
        beat: u64,
        fade: Duration,
    },
    StopMusic {
        fade: Duration,
    },
    Suspend,
    Resume,
    SetMono(bool),
}

/// A backend that plays nothing and writes everything down. Voices last until [`Self::finish`], and
/// the music's clock reads what [`Self::set_music_beats`] says. It says it holds each sound as it was
/// given, `f32` samples, and nothing for a streamed one, whose voices it starts as it does any other. A readied
/// segment is ready unless [`Self::hold_segment`] holds it.
#[derive(Debug, Default)]
pub struct MockBackend {
    calls: Vec<MockCall>,
    /// Each sound's bytes, as given.
    sounds: HashMap<AssetId, u64>,
    finished: HashSet<VoiceSlot>,
    state: DeviceState,
    /// What the device says of its own latency (M6 U15).
    latency: Duration,
    stems: Vec<StemStart>,
    /// The segment readied for a transition (M6 U9).
    readied: Vec<StemStart>,
    /// The stems the last transition left, until they end (M6 U9).
    left: Vec<StemStart>,
    segment_held: bool,
    music_beats: Option<f64>,
    refuse_mixes: bool,
    #[cfg(test)]
    pub(crate) fail_music: Option<StartError>,
    #[cfg(test)]
    pub(crate) stream_stats: StreamStats,
}

impl MockBackend {
    pub fn new() -> Self {
        Self { state: DeviceState::Running, ..Self::default() }
    }

    /// What was asked since the last [`Self::take_calls`].
    pub fn calls(&self) -> &[MockCall] {
        &self.calls
    }

    /// What was asked since the last call to this.
    pub fn take_calls(&mut self) -> Vec<MockCall> {
        std::mem::take(&mut self.calls)
    }

    /// Reserves room for this many calls, so recording them doesn't allocate.
    pub fn reserve_calls(&mut self, calls: usize) {
        self.calls.reserve(calls);
    }

    /// Plays the voice in `slot` out.
    pub fn finish(&mut self, slot: VoiceSlot) {
        self.finished.insert(slot);
    }

    /// Makes the output report `state`: a device lost, say.
    pub fn set_state(&mut self, state: DeviceState) {
        self.state = state;
    }

    /// Makes the output report `latency` as its own (M6 U15): a Bluetooth device's, or a misreport.
    pub fn set_latency(&mut self, latency: Duration) {
        self.latency = latency;
    }

    /// The stems of the last [`MockCall::LoadMusic`].
    pub fn stems(&self) -> &[StemStart] {
        &self.stems
    }

    /// The stems of the last [`MockCall::ReadySegment`] (M6 U9), which [`MockCall::EnterSegment`] makes
    /// [`Self::stems`].
    pub fn readied(&self) -> &[StemStart] {
        &self.readied
    }

    /// Makes a readied segment not ready, as one whose rings are still filling, or ready again (M6 U9).
    pub fn hold_segment(&mut self, held: bool) {
        self.segment_held = held;
    }

    /// Makes the music's clock read `beats`.
    pub fn set_music_beats(&mut self, beats: Option<f64>) {
        self.music_beats = beats;
    }

    /// Makes every mix from now on refused, as a mixer with no room for its tracks refuses one, or taken again.
    pub fn refuse_mixes(&mut self, refuse: bool) {
        self.refuse_mixes = refuse;
    }
}

impl AudioBackend for MockBackend {
    fn add_sound(&mut self, id: AssetId, sound: &DecodedSound) {
        self.sounds.insert(id, size_of_val::<[f32]>(&sound.samples) as u64);
        self.calls.push(MockCall::AddSound(id));
    }

    fn remove_sound(&mut self, id: AssetId) {
        self.sounds.remove(&id);
        self.calls.push(MockCall::RemoveSound(id));
    }

    fn add_streamed_sound(&mut self, id: AssetId, _sound: Arc<Sound>) {
        self.sounds.insert(id, 0);
        self.calls.push(MockCall::AddStreamedSound(id));
    }

    fn set_mix(&mut self, mix: &Mix) -> Result<(), MixRefused> {
        self.calls.push(MockCall::SetMix { buses: mix.buses.len() });
        if self.refuse_mixes { Err(MixRefused) } else { Ok(()) }
    }

    fn start_voice(
        &mut self,
        slot: VoiceSlot,
        sound: AssetId,
        bus: BusId,
        start: VoiceStart,
    ) -> Result<(), StartError> {
        if !self.sounds.contains_key(&sound) {
            return Err(StartError::UnknownSound(sound));
        }
        #[cfg(test)]
        if self.stream_stats.rings > 0 && self.stream_stats.free == 0 && self.sounds[&sound] == 0 {
            return Err(StartError::MixerFull);
        }
        self.finished.remove(&slot);
        let VoiceStart { params, frozen, from_seconds, looped, fade_in, on_beat } = start;
        self.calls.push(MockCall::StartVoice {
            slot,
            sound,
            bus,
            params,
            frozen,
            from_seconds,
            looped,
            fade_in,
            on_beat,
        });
        Ok(())
    }

    fn set_voice(&mut self, slot: VoiceSlot, params: VoiceParams) {
        self.calls.push(MockCall::SetVoice { slot, params });
    }

    fn freeze_voice(&mut self, slot: VoiceSlot, frozen: bool) {
        self.calls.push(MockCall::FreezeVoice { slot, frozen });
    }

    fn stop_voice(&mut self, slot: VoiceSlot, fade: Duration) {
        self.calls.push(MockCall::StopVoice { slot, fade });
    }

    fn voice_finished(&mut self, slot: VoiceSlot) -> bool {
        self.finished.contains(&slot)
    }

    /// The mock streams nothing, so no voice sits out.
    fn voice_sat_out(&mut self, _: VoiceSlot) -> Duration {
        Duration::ZERO
    }

    fn set_bus(&mut self, bus: BusId, params: BusParams) {
        self.calls.push(MockCall::SetBus { bus, params });
    }

    fn set_bus_gain(&mut self, bus: BusId, gain_db: f32, fade: Duration) {
        self.calls.push(MockCall::SetBusGain { bus, gain_db, fade });
    }

    fn pause_bus(&mut self, bus: BusId, paused: bool, fade: Duration) {
        self.calls.push(MockCall::PauseBus { bus, paused, fade });
    }

    fn set_output_profile(&mut self, profile: OutputProfile) {
        self.calls.push(MockCall::SetOutputProfile(profile));
    }

    fn set_room(&mut self, reverb: Option<&Reverb>, fade: Duration) {
        self.calls.push(MockCall::SetRoom { feedback: reverb.map(|reverb| reverb.feedback), fade });
    }

    fn set_reverb_slots(&mut self, slots: u8) {
        self.calls.push(MockCall::SetReverbSlots(slots));
    }

    fn load_music(&mut self, tempo_bpm: f32, stems: &[StemStart], fade: Duration) -> Result<(), StartError> {
        #[cfg(test)]
        if let Some(error) = self.fail_music.take() {
            return Err(error);
        }
        if let Some(stem) = stems.iter().find(|stem| !self.sounds.contains_key(&stem.sound)) {
            return Err(StartError::UnknownSound(stem.sound));
        }
        self.stems.clear();
        self.stems.extend_from_slice(stems);
        self.calls.push(MockCall::LoadMusic { tempo_bpm, fade });
        Ok(())
    }

    fn play_music(&mut self) {
        self.calls.push(MockCall::PlayMusic);
    }

    fn ready_segment(&mut self, stems: &[StemStart]) -> Result<(), StartError> {
        if let Some(stem) = stems.iter().find(|stem| !self.sounds.contains_key(&stem.sound)) {
            return Err(StartError::UnknownSound(stem.sound));
        }
        self.readied.clear();
        self.readied.extend_from_slice(stems);
        self.calls.push(MockCall::ReadySegment);
        Ok(())
    }

    fn segment_ready(&mut self) -> bool {
        !self.segment_held
    }

    fn enter_segment(&mut self, beat: u64, fade: Duration) {
        // Round the three buffers, so none allocates again.
        std::mem::swap(&mut self.left, &mut self.stems);
        std::mem::swap(&mut self.stems, &mut self.readied);
        self.readied.clear();
        self.calls.push(MockCall::EnterSegment { beat, fade });
    }

    fn end_left_segment(&mut self) {
        self.left.clear();
        self.calls.push(MockCall::EndLeftSegment);
    }

    fn drop_readied_segment(&mut self) {
        self.readied.clear();
        self.calls.push(MockCall::DropReadiedSegment);
    }

    fn call_off_entry(&mut self, gains_db: &[f32]) {
        std::mem::swap(&mut self.stems, &mut self.left);
        self.left.clear();
        for (stem, &gain_db) in self.stems.iter_mut().zip(gains_db) {
            stem.gain_db = gain_db;
        }
        self.calls.push(MockCall::CallOffEntry);
    }

    fn fade_stem(&mut self, stem: usize, gain_db: f32, beat: u64, fade: Duration) {
        self.calls.push(MockCall::FadeStem { stem, gain_db, beat, fade });
    }

    fn stop_music(&mut self, fade: Duration) {
        self.calls.push(MockCall::StopMusic { fade });
    }

    fn music_beats(&mut self) -> Option<f64> {
        self.music_beats
    }

    fn suspend(&mut self) {
        self.state = DeviceState::Suspended;
        self.calls.push(MockCall::Suspend);
    }

    fn resume(&mut self) {
        self.state = DeviceState::Running;
        self.calls.push(MockCall::Resume);
    }

    fn status(&mut self) -> DeviceStatus {
        DeviceStatus { state: self.state, latency: self.latency, ..DeviceStatus::default() }
    }

    fn set_mono(&mut self, mono: bool) {
        self.calls.push(MockCall::SetMono(mono));
    }

    fn set_dynamic_range(&mut self, range: DynamicRange) {
        self.calls.push(MockCall::SetDynamicRange(range));
    }

    fn set_output_volume(&mut self, volume_db: f32) {
        self.calls.push(MockCall::SetOutputVolume(volume_db));
    }

    /// The mock mixes nothing, so it delays nothing.
    fn mix_latency(&self) -> Duration {
        Duration::ZERO
    }

    fn decoded_bytes(&self) -> u64 {
        self.sounds.values().sum()
    }

    /// The mock streams nothing.
    fn streams(&self) -> StreamStats {
        #[cfg(test)]
        {
            self.stream_stats
        }
        #[cfg(not(test))]
        {
            StreamStats::default()
        }
    }
}
