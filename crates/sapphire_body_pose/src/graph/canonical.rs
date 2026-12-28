//! Canonical graph-history fields. This byte order is independent of Rust struct layout.

use sapphire_math::{Affine3A, Transform, Vec2, Vec3};
use sapphire_pose_formats::graph::v2::TraversalMode;

use super::{Frame, GraphInput, GraphPlayer, Layers};

/// A little-endian sink, with the replay convention for floating-point state.
pub(crate) struct Canonical<'a, F>(pub(crate) &'a mut F);

impl<F: FnMut(&[u8])> Canonical<'_, F> {
    pub(crate) fn u16(&mut self, value: u16) {
        self.0(&value.to_le_bytes());
    }

    pub(crate) fn u32(&mut self, value: u32) {
        self.0(&value.to_le_bytes());
    }

    pub(crate) fn u64(&mut self, value: u64) {
        self.0(&value.to_le_bytes());
    }

    pub(crate) fn len(&mut self, value: usize) {
        // Only bounded joint, morph, or foot-side indices and counts are written here.
        self.u32(u32::try_from(value).expect("bounded graph state"));
    }

    pub(crate) fn flag(&mut self, value: bool) {
        self.0(&[u8::from(value)]);
    }

    pub(crate) fn f32(&mut self, value: f32) {
        self.u32(if value.is_nan() { f32::NAN.to_bits() } else { value.to_bits() });
    }

    pub(crate) fn f64(&mut self, value: f64) {
        self.u64(if value.is_nan() { f64::NAN.to_bits() } else { value.to_bits() });
    }

    pub(crate) fn floats(&mut self, values: &[f32]) {
        for &value in values {
            self.f32(value);
        }
    }

    pub(crate) fn optional<T>(&mut self, value: Option<T>, write: impl FnOnce(&mut Self, T)) {
        self.flag(value.is_some());
        if let Some(value) = value {
            write(self, value);
        }
    }

    pub(crate) fn transforms(&mut self, joints: &[Transform]) {
        self.len(joints.len());
        for joint in joints {
            self.floats(&joint.translation.to_array());
            self.floats(&joint.rotation.to_array());
            self.floats(&joint.scale.to_array());
        }
    }

    pub(crate) fn vec2(&mut self, value: Vec2) {
        self.floats(&value.to_array());
    }

    pub(crate) fn vec3(&mut self, value: Vec3) {
        self.floats(&value.to_array());
    }

    pub(crate) fn affine(&mut self, value: Affine3A) {
        self.floats(&value.to_cols_array());
    }

    fn frame(&mut self, frame: &Frame) {
        self.transforms(&frame.joints);
        self.len(frame.weights.len());
        self.floats(&frame.weights);
        self.floats(&frame.landing_shift.to_array());
    }

    fn input(&mut self, input: GraphInput) {
        self.f64(input.ticks);
        let locomotion = input.locomotion;
        self.floats(&[locomotion.speed, locomotion.direction]);
        self.flag(locomotion.grounded);
        self.flag(locomotion.preparing_jump);
        self.optional(locomotion.moving_jump_preparation, Self::f32);
        self.flag(locomotion.landed);
        self.optional(locomotion.departure_speed, Self::f32);
        self.optional(locomotion.touchdown_forward_speed, Self::f32);
        // Only while it climbs, glides or swims, as the controller's own checksum writes its hold: a history that
        // never left `None` keeps the bytes it had before the mode was read (M6 A16b). The byte is a tag of its own,
        // `0x10` with the mode's code, which no flag of the fields around it (0 or 1) can be, so histories of
        // different lengths can't shift into each other's layout.
        if locomotion.traversal != TraversalMode::None {
            self.0(&[0x10 | locomotion.traversal.code()]);
        }
        self.optional(input.combat, |out, combat| {
            out.u64(combat.name.as_u64());
            out.u32(combat.serial);
            out.f64(combat.position);
        });
        self.u64(input.reaction.name.as_u64());
        self.u32(input.reaction.count);
        self.flag(input.cut);
        self.flag(input.defeated);
    }

    fn layers(&mut self, layers: &Layers) {
        self.u16(layers.state);
        self.f64(layers.started);
        self.optional(layers.landing, |out, landing| {
            out.f64(landing.ready);
            out.u32(landing.serial);
            out.optional(landing.support, Self::len);
        });
        self.optional(layers.departure, Self::f32);
        self.f32(layers.touchdown);
        self.optional(layers.pose_entry, Self::f32);
        self.optional(layers.pose_mix, Self::f32);
        self.floats(&[layers.descent_mix, layers.descent_rate, layers.phase]);
        self.floats(&layers.velocity.to_array());
        self.floats(&layers.velocity_rate.to_array());
        self.floats(&layers.blend);
        self.optional(layers.combat, |out, combat| {
            out.u16(combat.entry);
            out.u32(combat.serial);
            out.f64(combat.position);
        });
        self.optional(layers.reaction, |out, reaction| {
            out.u16(reaction.entry);
            out.f64(reaction.started);
        });
        self.u32(layers.reaction_count);
        self.flag(layers.defeated);
    }

    pub(crate) fn player(&mut self, player: &GraphPlayer) {
        self.layers(&player.layers);
        // A program with no machine layer above the base, as every graph converted from version 1,
        // keeps none, so its history's bytes are the ones version 1's player wrote.
        if player.graph.has_machine_layers() {
            for active in &player.layers.layer_states {
                self.u16(active.state);
                self.f64(active.started);
            }
        }
        self.frame(&player.output);
        self.frame(&player.earlier);
        self.f32(player.earlier_step);
        self.optional(player.drawn, Self::f64);
        self.optional(player.key, |out, key| out.input(key.input));
        self.flag(player.gather_requested);
        self.optional(player.gather_started, Self::f64);
        self.optional(player.footwork, |out, footwork| footwork.write_canonical(out));
        self.optional(player.landing_step, |out, step| {
            out.len(step.side);
            out.f64(step.ends);
        });
        self.u32(player.seed);
        self.u32(player.stats.transitions);
        self.floats(&player.target.landing_shift.to_array());
        player.inertia.write_canonical(self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input_bytes(input: GraphInput) -> Vec<u8> {
        let mut out = Vec::new();
        let mut sink = |chunk: &[u8]| out.extend_from_slice(chunk);
        Canonical(&mut sink).input(input);
        out
    }

    /// Traversal's mode in a fixed history's bytes (M6 A16b): a mode other than `None` writes one tag byte of its
    /// own, `0x10` with its code, after the touchdown speed, and `None` writes the input's bytes as they were before
    /// the mode was read: 37 of them, with no tag.
    #[test]
    fn a_traversal_mode_writes_its_own_tag_and_none_writes_the_bytes_it_had() {
        let none = GraphInput::default();
        let plain = input_bytes(none);
        assert_eq!(
            plain.len(),
            37,
            "the ticks, speed and direction, six flags and options, the combat option's flag, the reaction, two flags"
        );
        // After the ticks (8 bytes), speed and direction (8) and the six flags and empty options (6).
        let at = 22;
        for mode in
            [TraversalMode::Climbing, TraversalMode::Gliding, TraversalMode::Swimming, TraversalMode::Diving]
        {
            let mut input = none;
            input.locomotion.traversal = mode;
            let tagged = input_bytes(input);
            assert_eq!(tagged.len(), plain.len() + 1, "{mode:?}");
            assert_eq!(tagged[at], 0x10 | mode.code(), "{mode:?}");
            let untagged: Vec<u8> = tagged[..at].iter().chain(&tagged[at + 1..]).copied().collect();
            assert_eq!(untagged, plain, "{mode:?}: only the tag differs");
        }
    }
}
