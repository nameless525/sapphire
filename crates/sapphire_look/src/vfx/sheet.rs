//! Painted sheets as the frame sees them (M6 N4b, spec §5.16): which layer of which effects atlas a quad shows.
//!
//! A library's sheets (N4a's `EffectSheet`, cooked) go up as **one texture array a library**, its atlas, each
//! sheet's frames one layer each, from a first layer of its own (the renderer's `vfx` module builds it, and
//! names it by a [`VfxAtlasId`]). The simulation holds a [`VfxSheet`] for each sheet its emitters name, and
//! resolves each particle's frame from its age ([`VfxSheet::frame`]) into a [`VfxSheetFrame`] on its sprite, so
//! the renderer sees a layer, never a sheet, a timing or a clock (rule R4).

/// One effects atlas, as the renderer that built it names it: each library with sheets has its own. 0 is never
/// one, so a default frame names none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VfxAtlasId(pub u32);

/// How a sheet's frames turn over a particle's life: `sapphire_assets`' `SheetTiming`, as plain data here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VfxSheetTiming {
    /// Every frame once over the particle's life, evenly.
    Life,
    /// `rate` frames a second of the particle's age, from the first again if `looped`, else holding the last.
    PerSecond { rate: f32, looped: bool },
}

/// A sheet in its library's atlas: where its frames start and how they turn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VfxSheet {
    pub atlas: VfxAtlasId,
    /// Its first frame's layer in the atlas; the rest follow it, one each.
    pub first_layer: u32,
    /// How many frames it has, at least 1.
    pub frames: u32,
    pub timing: VfxSheetTiming,
}

impl VfxSheet {
    /// The frame a particle `age` seconds old, of a life `lifetime` seconds long, shows: 0 to `frames - 1`. A frame
    /// holds whole until the next, with no blend between them: the drawn, stepped read of the anime look. A
    /// negative or NaN age shows the first frame; an age past the end of a life of none, the last.
    #[must_use]
    pub fn frame(&self, age: f32, lifetime: f32) -> u32 {
        let frames = self.frames.max(1);
        let turned = match self.timing {
            VfxSheetTiming::Life => age / lifetime * frames as f32,
            VfxSheetTiming::PerSecond { rate, .. } => age * rate,
        };
        // `max` passes over NaN, and `as` saturates.
        let turned = turned.max(0.0) as u32;
        match self.timing {
            VfxSheetTiming::PerSecond { looped: true, .. } => turned % frames,
            _ => turned.min(frames - 1),
        }
    }

    /// What a particle `age` seconds old, of a life `lifetime` seconds long, shows of it ([`Self::frame`]).
    #[must_use]
    pub fn at(&self, age: f32, lifetime: f32) -> VfxSheetFrame {
        VfxSheetFrame { atlas: self.atlas, layer: self.first_layer + self.frame(age, lifetime) }
    }
}

/// The painted frame a quad shows ([`VfxSprite::sheet`](super::VfxSprite::sheet)): a layer of an atlas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VfxSheetFrame {
    pub atlas: VfxAtlasId,
    pub layer: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(frames: u32, timing: VfxSheetTiming) -> VfxSheet {
        VfxSheet { atlas: VfxAtlasId(1), first_layer: 10, frames, timing }
    }

    /// Over its life, each of 16 frames holds a sixteenth of it, the last to its end.
    #[test]
    fn a_sheet_over_the_life_turns_evenly_and_ends_on_its_last_frame() {
        let life = sheet(16, VfxSheetTiming::Life);
        let frames: Vec<u32> =
            [0.0, 0.0624, 0.0626, 0.5, 0.99, 1.0, 1.5].map(|age| life.frame(age, 1.0)).to_vec();
        assert_eq!(frames, [0, 0, 1, 8, 15, 15, 15]);
        assert_eq!(life.at(0.5, 2.0), VfxSheetFrame { atlas: VfxAtlasId(1), layer: 14 });
    }

    /// At a rate, a frame a twelfth of a second (a drawing on twos), looping or holding its last.
    #[test]
    fn a_sheet_at_a_rate_turns_by_the_age_and_loops_or_holds() {
        let held = sheet(4, VfxSheetTiming::PerSecond { rate: 12.0, looped: false });
        let looped = sheet(4, VfxSheetTiming::PerSecond { rate: 12.0, looped: true });
        let ages = [0.0, 0.08, 0.09, 0.25, 0.34, 10.0];
        assert_eq!(ages.map(|age| held.frame(age, 1.0)), [0, 0, 1, 3, 3, 3]);
        assert_eq!(ages.map(|age| looped.frame(age, 1.0)), [0, 0, 1, 3, 0, 0]);
        // The life doesn't matter at a rate.
        assert_eq!(held.frame(0.09, 0.01), 1);
    }

    #[test]
    fn what_isnt_a_number_shows_the_first_frame_and_past_a_life_of_none_the_last() {
        let life = sheet(8, VfxSheetTiming::Life);
        assert_eq!(life.frame(1.0, 0.0), 7);
        assert_eq!(life.frame(0.0, 0.0), 0);
        assert_eq!(life.frame(f32::NAN, 1.0), 0);
        assert_eq!(life.frame(-1.0, 1.0), 0);
        assert_eq!(sheet(0, VfxSheetTiming::Life).frame(0.5, 1.0), 0, "a sheet of no frames shows its first");
    }
}
