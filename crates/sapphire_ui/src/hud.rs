//! The combat HUD: its layout, its values and how it draws.
//!
//! # The look (M6 W26)
//!
//! Thin, light and round, so the world dominates the frame, as in the reference games' combat screens.
//! Bars are thin strips on a faint translucent track with a thin pale rim, their fills brightening along
//! their length. Buttons are discs, a dark translucent fill under a thin white rim with a white glyph, so
//! the world shows through them; the skill ready to use is ringed in the player's element's colour instead.
//! Nothing leans: bars, digits and buttons stand upright. Damage numbers are small and tinted by the
//! element, with a thin outline, a heavy hit's half again as large, and they pop in and float off. Color is
//! rationed and always means something: the player's health, the enemy's, poise and anything charging, health
//! just lost, the ultimate's energy (which goes nearly white once it's full) and the element. The colors and
//! main weights an artist would tune are the design's (`default_hud.ron`'s `look`, [`HudLook`]); the few
//! inks, shares and small weights left are this file's constants; what a piece is and where it stands are
//! code and [`HudDesign`]'s places.
//!
//! # The ultimate (M3 Q3c)
//!
//! A fighter with an energy meter has [`HudValues::ultimate`]. Its meter is a violet bar under the
//! player's health, drawn whenever the bars are, and its button stands at the top of the right thumb's
//! cluster: a disc with an eight-point burst, ringed by its energy filling clockwise from the top. Full, the
//! ring closes and goes nearly white, the button's fill turns violet and a violet halo breathes behind it; it
//! flashes once as it gets there. With no ultimate nothing of it draws, and `game_ui`'s zones don't take a
//! finger there.
//!
//! # A boss
//!
//! A foe that's a boss ([`HudValues::boss`]) draws in the boss's place, wider than any other foe's, with an
//! inked mark across its health where each of its phases falls (M3 B3). Its name, a key in the game's words
//! that its kind of enemy holds, is the HUD's document's (`game_ui`'s `HudModel`).
//!
//! # The party (M5 C9)
//!
//! A fight with a party ([`HudValues::party`]) has a slot for each member down the left, under the player's
//! name: a round chip with the member's place in the party (1 to 3), the member's health beside it, and, off
//! the field, its rest. Whoever's on the field has a lit rim and a pointer at its chip in the player's colour,
//! and its health is the player's bars'. A member still resting has its chip darkened by a wedge closing
//! clockwise, as the skill's is, its number dimmed, and the whole seconds left beside its health. A fallen one
//! is struck through, its number dimmed. Who a press of the swap would bring in, and who has fallen, is said
//! in words, by the HUD's document (`game_ui`'s `HudModel::follow_fight`), on plates beside the slots.
//!
//! Its swap button stands at the top of the right thumb's cluster, two arrows passing: the cooldown of
//! whoever's on the field closes over it, with its seconds, as the skill's does, and with nobody to bring in
//! its arrows dim. With no party nothing of either draws, and `game_ui`'s zones don't take a finger there.
//!
//! # Time
//!
//! Everything animates on the real clock: hitstop and slow motion freeze the world, never the
//! interface. The crate reads no clock (rule R2): the app passes
//! [`Platform::now`](sapphire_platform::Platform::now) to [`CombatHud::update`], and a test or a
//! capture passes any time it likes, which makes a frame's animation exact and repeatable.

use std::sync::OnceLock;

use bevy_reflect::TypePath;
use sapphire_reflect::{Decoder, VersionError, Versioned};
use sapphire_serialize::DocumentError;
use serde::{Deserialize, Serialize};

use std::sync::Arc;
use std::time::Duration;

use sapphire_look::{UiAtlas, UiDrawList};
use sapphire_math::Vec2;
use sapphire_platform::Timestamp;

use crate::atlas::Atlas;
use crate::layout::{Anchor, Rect, UiMetrics};
use crate::paint::{Align, Paint, Painter, faded};
use crate::touch::{Button, ButtonState, StickState, TouchActions};

const INK: [u8; 4] = [9, 12, 20, 235];
const PALE: [u8; 4] = [226, 234, 240, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];
/// The shipped layout (see [`HudDesign::shipped`]).
const SHIPPED_DESIGN: &str = include_str!("../default_hud.ron");

/// How wide the inked edge between a health bar's fill and its trailing segment is, in points.
const TRAIL_EDGE: f32 = 2.0;
const OUTLINE: [u8; 4] = [8, 10, 18, 255];

/// What a pause lays over the frame. Blending is in linear light, so it takes this much to read as
/// waiting at a glance, with what's held still there underneath.
const VEIL: [u8; 4] = [6, 8, 14, 190];

/// Damage numbers alive at once: a new one past this replaces the oldest.
pub const MAX_DAMAGE_NUMBERS: usize = 16;
/// How long a damage number lives on the real clock.
const DAMAGE_LIFE: f32 = 0.95;
/// How long its punch-in takes.
const DAMAGE_POP: f32 = 0.14;
/// How far it floats, in points.
const DAMAGE_RISE: f32 = 22.0;
/// How much larger than its size it is as it's born, settling within [`DAMAGE_POP`].
const DAMAGE_PUNCH: f32 = 0.35;
/// The share of its life it stays whole before fading.
const DAMAGE_WHOLE: f32 = 0.55;

/// How wide each of the other foes' small bars stands in its row, gap and all, and the gap, in points.
const OTHER_BAR_WIDTH: f32 = 44.0;
const OTHER_BAR_GAP: f32 = 8.0;

/// How long a health bar's trailing segment holds before it catches up, in seconds.
const TRAIL_HOLD: f32 = 0.35;
/// How fast it catches up, in bars a second.
const TRAIL_RATE: f32 = 0.7;
/// How long a button's press eases, in seconds.
const PRESS_EASE: f32 = 0.07;
/// How long the skill's ready flash lasts, in seconds.
const READY_FLASH: f32 = 0.45;
/// How much of the skill's icon shows while it cools down.
const COOLING_ICON: f32 = 0.3;
/// How much of the ultimate's icon shows while it charges.
const CHARGING_ICON: f32 = 0.45;
/// One breath of a ready ultimate's halo, on the real clock, in nanoseconds.
const BREATH_NANOS: u64 = 1_400_000_000;
/// How far outside the ultimate's button its energy ring stands, as a share of the button's size.
const ULTIMATE_RING: f32 = 1.18;
/// The ready halo's size, as a share of the button's.
const ULTIMATE_HALO: f32 = 1.36;
/// What a wait still to go lays over a button or a chip: a wedge that closes clockwise-backward toward the
/// top.
const WAITING: [u8; 4] = [4, 6, 12, 210];
/// How much of a party chip's number shows while its member rests or has fallen.
const RESTING_NUMBER: f32 = 0.35;

/// A button's place: where it draws and where a finger takes it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ButtonLayout {
    pub center: Vec2,
    /// Half the drawn shape's side, in points.
    pub half: f32,
    /// The radius a landing takes it within, in points: larger than the shape, for a thumb.
    pub hit: f32,
}

impl ButtonLayout {
    /// The drawn disc's square, ignoring its press.
    pub fn rect(&self) -> Rect {
        Rect::around(self.center, Vec2::splat(self.half))
    }
}

/// The floating stick's place.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StickLayout {
    /// Where it rests with no thumb on it.
    pub rest: Vec2,
    /// How far from its middle the thumb reads as full, in points.
    pub radius: f32,
    /// Where a landing takes it.
    pub zone: Rect,
}

/// One fighter's bars.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BarsLayout {
    pub hp: Rect,
    pub poise: Rect,
    /// Where the health in points sits, by `digits_align` and on its vertical middle.
    pub digits: Vec2,
    pub digits_align: Align,
    pub digit_height: f32,
}

/// One party slot's row (M5 C9): the member's chip, its health beside it, and where the seconds of its rest
/// start, on the row's vertical middle. The HUD's document puts its words just after the health too.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PartyRowLayout {
    pub chip: Vec2,
    pub hp: Rect,
    pub digits: Vec2,
}

/// The party's slots, a row each from the top.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PartyLayout {
    pub rows: [PartyRowLayout; MAX_PARTY],
    /// Half the chip's side.
    pub chip_half: f32,
    /// How tall the chip's number is, and the rest's seconds, before the player's text size.
    pub digit_height: f32,
}

/// Where everything goes, from the frame's metrics. All in points, all inside the safe area,
/// pinned to its corners and edges so each keeps its distance from them at any aspect ratio. It is
/// plain data, and `game_ui`'s touch zones hit-test against the same numbers it
/// draws from.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HudLayout {
    pub metrics: UiMetrics,
    pub safe: Rect,
    pub stick: StickLayout,
    pub attack: ButtonLayout,
    pub dodge: ButtonLayout,
    pub skill: ButtonLayout,
    /// Only drawn and hit-tested while the HUD has an ultimate (M3 Q3c).
    pub ultimate: ButtonLayout,
    /// Only drawn and hit-tested while the HUD has a party (M5 C9).
    pub swap: ButtonLayout,
    /// The party's slots: drawn while the HUD has a party.
    pub party: PartyLayout,
    pub player: BarsLayout,
    pub enemy: BarsLayout,
    /// Where the enemy's bars go instead, when it's a boss.
    pub boss: BarsLayout,
    /// How wide a boss's phase marks are.
    pub mark_width: f32,
    /// The row under the enemy's bars that the other foes' small ones share, from its middle out.
    pub others: Rect,
    /// The player's energy meter, under its bars: drawn while the HUD has an ultimate.
    pub energy: Rect,
    /// Everything scales by this: 1 unless the frame is smaller than a phone.
    pub scale: f32,
    /// The design's colors and weights, which the drawing reads.
    pub look: HudLook,
}

impl HudLayout {
    /// Places the HUD by [`HudDesign::shipped`].
    pub fn new(metrics: UiMetrics) -> Self {
        Self::designed(metrics, HudDesign::shipped())
    }

    /// Places the HUD by `design`.
    pub fn designed(metrics: UiMetrics, design: &HudDesign) -> Self {
        let safe = metrics.safe();
        let [full_width, full_height] = design.full_size;
        let scale = (safe.height() / full_height).min(safe.width() / full_width).clamp(0.01, 1.0);
        let points = |value: f32| value * scale;
        let margin = points(design.margin);

        // The right thumb's cluster: the attack in the corner, the others on an arc around it.
        let attack_half = points(design.attack.half);
        let attack_center = Anchor::BOTTOM_RIGHT.place(safe, Vec2::splat(-(margin + attack_half)));
        let around = |button: &ButtonDesign| ButtonLayout {
            center: attack_center + Vec2::new(points(button.offset[0]), points(button.offset[1])),
            half: points(button.half),
            hit: points(button.hit),
        };
        let attack = around(&design.attack);
        let dodge = around(&design.dodge);
        let skill = around(&design.skill);
        let ultimate = around(&design.ultimate);
        let swap = around(&design.swap);

        // The left thumb's zone: the frame's left side, under the bars.
        let radius = points(design.stick.radius);
        let [rest_x, rest_y] = design.stick.rest;
        let rest = Anchor::BOTTOM_LEFT.place(safe, Vec2::new(points(rest_x), points(rest_y)));
        let zone = Rect::new(
            Vec2::new(safe.min.x, safe.min.y + safe.height() * design.stick.zone_top),
            Vec2::new(safe.min.x + safe.width() * design.stick.zone_width, safe.max.y),
        );

        // The bars, on the safe area's top: the player's in the corner, the enemy's in what's left
        // of the middle, so they can't meet at 4:3.
        let top_margin = points(design.bars_top);
        let player_width = (safe.width() * design.player.width).min(points(design.player.max_width));
        let left = Anchor::TOP_LEFT.place(safe, Vec2::new(margin, top_margin));
        let player = design.player.bars.place(left, player_width, Align::Left, &points);
        let meter = &design.energy;
        let energy = Rect::new(
            left + Vec2::new(player_width * meter.from, points(meter.top)),
            left + Vec2::new(player_width * meter.to, points(meter.bottom)),
        );
        let free = safe.width() - 2.0 * (margin + player_width + points(design.bars_gap));
        let enemy_width = free.min(points(design.enemy.max_width)).max(0.0);
        let top = Anchor::TOP_CENTER.place(safe, Vec2::new(-enemy_width * 0.5, top_margin));
        let enemy = design.enemy.bars.place(top, enemy_width, Align::Center, &points);
        let boss_width = free.min(points(design.boss.max_width)).max(0.0);
        let boss_top = Anchor::TOP_CENTER.place(safe, Vec2::new(-boss_width * 0.5, top_margin));
        let boss = design.boss.bars.place(boss_top, boss_width, Align::Center, &points);
        let others = Rect::new(
            top + Vec2::new(0.0, points(design.enemy.others_top)),
            top + Vec2::new(enemy_width, points(design.enemy.others_bottom)),
        );
        // The party's slots, down the left under the player's bars and name.
        let party = design.party.place(Anchor::TOP_LEFT.place(safe, Vec2::new(margin, 0.0)), &points);

        Self {
            metrics,
            safe,
            stick: StickLayout { rest, radius, zone },
            attack,
            dodge,
            skill,
            ultimate,
            swap,
            party,
            player,
            enemy,
            boss,
            mark_width: points(design.boss.mark_width),
            others,
            energy,
            scale,
            look: design.look,
        }
    }

    /// `button`'s place.
    pub fn button(&self, button: Button) -> &ButtonLayout {
        match button {
            Button::Attack => &self.attack,
            Button::Dodge => &self.dodge,
            Button::Skill => &self.skill,
            Button::Ultimate => &self.ultimate,
            Button::Swap => &self.swap,
        }
    }
}

/// Where the combat HUD's pieces go, in points on a phone's frame (a `HudDesign` document, schema 1). It's
/// [`HudLayout`]'s numbers and no more: what a piece is and how it's drawn stay code until the retained tree
/// takes the HUD over.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, TypePath)]
#[type_path = "sapphire::ui"]
#[serde(deny_unknown_fields)]
pub struct HudDesign {
    /// A safe area smaller than this, either way, shrinks the whole HUD to fit (a small window).
    pub full_size: [f32; 2],
    /// Between the safe area's edge and what sits on it.
    pub margin: f32,
    /// Stands in the bottom right corner, moved by its offset.
    pub attack: ButtonDesign,
    /// Around the attack.
    pub dodge: ButtonDesign,
    pub skill: ButtonDesign,
    /// The ultimate's button (M3 Q3c). A design written before it had one gets the shipped one.
    #[serde(default = "ButtonDesign::shipped_ultimate")]
    pub ultimate: ButtonDesign,
    /// The party's swap button (M5 C9). A design written before it had one gets the shipped one.
    #[serde(default = "ButtonDesign::shipped_swap")]
    pub swap: ButtonDesign,
    pub stick: StickDesign,
    /// How far under the safe area's top the bars hang.
    pub bars_top: f32,
    /// What stays between the player's bars and the enemy's.
    pub bars_gap: f32,
    pub player: PlayerBarsDesign,
    pub enemy: EnemyBarsDesign,
    /// The player's energy meter, under where the player's bars hang (M3 Q3c). A design written before it
    /// had one gets the shipped one.
    #[serde(default = "MeterDesign::shipped_energy")]
    pub energy: MeterDesign,
    pub boss: BossBarsDesign,
    /// The party's slots (M5 C9). A design written before it had them gets the shipped ones.
    #[serde(default = "PartyDesign::shipped")]
    pub party: PartyDesign,
    /// The colors and weights everything draws in (M6 W26). A design written before it had them gets the
    /// shipped ones.
    #[serde(default = "HudLook::shipped")]
    pub look: HudLook,
}

/// What the HUD draws in (M6 W26): its colors, display-encoded with alpha, and its weights in points. A bar's
/// fill brightens along it from `fill_from` of its color at its left end to the whole color at its right.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HudLook {
    /// The player's health, and whatever points at the player.
    pub player: [u8; 4],
    /// The enemy's health.
    pub enemy: [u8; 4],
    /// Poise, and anything charging.
    pub poise: [u8; 4],
    /// Health a hit just took: a bar's trailing segment.
    pub loss: [u8; 4],
    /// The ultimate's energy, its meter and its ring.
    pub meter: [u8; 4],
    /// The player's element: the ring of the skill ready to use, and the damage numbers' tint.
    pub element: [u8; 4],
    /// How deep a bar's fill starts at its left end, a share of its color: 1 is a flat fill.
    pub fill_from: f32,
    /// What a bar's empty length shows, and its rim.
    pub track: [u8; 4],
    pub rim: [u8; 4],
    pub rim_width: f32,
    /// A button's fill and rim: translucent, so the world shows through.
    pub button_fill: [u8; 4],
    pub button_rim: [u8; 4],
    pub button_rim_width: f32,
    /// The rim of the skill ready to use, in the element's color, and of a party's member on the field.
    pub ready_rim_width: f32,
    /// A damage number's height before the player's text size, how much larger a heavy hit's is, and the
    /// width of its outline.
    pub damage_height: f32,
    pub heavy_scale: f32,
    pub damage_outline: f32,
    /// A cooldown's seconds over its button, before the player's text size.
    pub countdown_height: f32,
    /// The dark outline round every button's glyph, and its width: what keeps a glyph apart from its
    /// translucent disc over a bright world.
    pub glyph_outline: [u8; 4],
    pub glyph_outline_width: f32,
    /// A button's fill while a finger is down on it: lifted toward white.
    pub pressed: [u8; 4],
    /// The ultimate's energy, full: its meter, its ring, its glyph and its flash, the meter's color gone nearly
    /// white.
    pub lit: [u8; 4],
    /// The ultimate's button's fill once it's ready: its energy's color, deep and translucent.
    pub ready_fill: [u8; 4],
    /// The width of the ultimate's energy ring, and of a ready flash's ring as it spreads.
    pub ring_width: f32,
    pub flash_width: f32,
    /// The pause mark's two bars: how long, how wide, and how far each stands from the middle.
    pub pause_length: f32,
    pub pause_width: f32,
    pub pause_apart: f32,
}

impl Default for HudLook {
    fn default() -> Self {
        Self::shipped()
    }
}

impl HudLook {
    /// The look in `default_hud.ron`: what a design with none gets.
    pub const fn shipped() -> Self {
        Self {
            player: [96, 243, 212, 255],
            enemy: [255, 66, 92, 255],
            poise: [255, 192, 56, 255],
            loss: [255, 112, 58, 255],
            meter: [152, 120, 255, 255],
            element: [112, 214, 255, 255],
            fill_from: 0.62,
            track: [6, 9, 16, 110],
            rim: [236, 242, 250, 150],
            rim_width: 0.75,
            button_fill: [9, 12, 20, 90],
            button_rim: [246, 250, 255, 220],
            button_rim_width: 1.25,
            ready_rim_width: 2.25,
            damage_height: 16.0,
            heavy_scale: 1.5,
            damage_outline: 1.0,
            countdown_height: 20.0,
            glyph_outline: [8, 10, 18, 230],
            glyph_outline_width: 1.25,
            pressed: [200, 210, 230, 110],
            lit: [236, 228, 255, 255],
            ready_fill: [44, 26, 92, 170],
            ring_width: 2.0,
            flash_width: 2.5,
            pause_length: 56.0,
            pause_width: 12.0,
            pause_apart: 16.0,
        }
    }

    /// `color` as a bar's fill: from `fill_from` of it at the bar's left end to all of it at its right.
    fn bar(&self, color: [u8; 4]) -> Paint {
        let [r, g, b, a] = color;
        let deep = |channel: u8| (f32::from(channel) * self.fill_from).round() as u8;
        Paint::gradient([deep(r), deep(g), deep(b), a], color)
    }

    /// A button's glyph in `color`, faded to `share`, inside its dark outline, which stays whole so a dimmed
    /// glyph still stands apart from its disc.
    fn glyph(&self, color: [u8; 4], share: f32, scale: f32) -> Paint {
        Paint::outlined(faded(color, share), self.glyph_outline, self.glyph_outline_width * scale)
    }

    /// A bar's track: its empty length, with a thin rim.
    fn track(&self, scale: f32) -> Paint {
        Paint::outlined(self.track, self.rim, self.rim_width * scale)
    }
}

/// A button: where it stands from the attack's corner place, how far it's drawn and how far it takes a touch.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ButtonDesign {
    pub offset: [f32; 2],
    pub half: f32,
    pub hit: f32,
}

impl ButtonDesign {
    /// The ultimate's place in `default_hud.ron`: what a design with none gets.
    pub const fn shipped_ultimate() -> Self {
        Self { offset: [-122.0, -122.0], half: 25.0, hit: 40.0 }
    }

    /// The swap's place in `default_hud.ron`: what a design with none gets.
    pub const fn shipped_swap() -> Self {
        Self { offset: [-16.0, -186.0], half: 20.0, hit: 34.0 }
    }
}

/// The party's slots, a row each down from `top` under the safe area's top, at the bars' margin from its left:
/// each row `row_height` tall with `row_gap` between, its chip `chip_half` each way from its middle, then
/// `bar_gap` to its health, `bar_width` by `bar_height`, then `bar_gap` again to the rest's seconds,
/// `digit_height` tall, as is the chip's number.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartyDesign {
    pub top: f32,
    pub row_height: f32,
    pub row_gap: f32,
    pub chip_half: f32,
    pub bar_gap: f32,
    pub bar_width: f32,
    pub bar_height: f32,
    pub digit_height: f32,
}

impl PartyDesign {
    /// The slots' place in `default_hud.ron`: what a design with none gets.
    pub const fn shipped() -> Self {
        Self {
            top: 80.0,
            row_height: 24.0,
            row_gap: 4.0,
            chip_half: 11.0,
            bar_gap: 8.0,
            bar_width: 64.0,
            bar_height: 3.0,
            digit_height: 13.0,
        }
    }

    fn place(&self, corner: Vec2, points: &impl Fn(f32) -> f32) -> PartyLayout {
        let (chip_half, bar_gap) = (points(self.chip_half), points(self.bar_gap));
        let rows = std::array::from_fn(|index| {
            let middle = corner.y
                + points(self.top + (self.row_height + self.row_gap) * index as f32)
                + points(self.row_height) * 0.5;
            let chip = Vec2::new(corner.x + chip_half, middle);
            let from = corner.x + 2.0 * chip_half + bar_gap;
            let half_bar = points(self.bar_height) * 0.5;
            let hp = Rect::new(
                Vec2::new(from, middle - half_bar),
                Vec2::new(from + points(self.bar_width), middle + half_bar),
            );
            PartyRowLayout { chip, hp, digits: Vec2::new(hp.max.x + bar_gap, middle) }
        });
        PartyLayout { rows, chip_half, digit_height: points(self.digit_height) }
    }
}

/// A meter under the player's bars: its top and bottom in points under where they hang, and where it runs
/// as shares of their width.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeterDesign {
    pub top: f32,
    pub bottom: f32,
    pub from: f32,
    pub to: f32,
}

impl MeterDesign {
    /// The energy meter's place in `default_hud.ron`: what a design with none gets.
    pub const fn shipped_energy() -> Self {
        Self { top: 13.0, bottom: 15.0, from: 0.0, to: 0.62 }
    }
}

/// The left thumb's stick.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StickDesign {
    pub radius: f32,
    /// Where it rests, from the safe area's bottom left.
    pub rest: [f32; 2],
    /// The zone it lands in starts this share of the safe area's height down, and takes this share of its
    /// width.
    pub zone_top: f32,
    pub zone_width: f32,
}

/// A fighter's bars, under where they hang: heights in points, and what runs along them as shares of their
/// width.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BarsDesign {
    pub hp_height: f32,
    pub poise_top: f32,
    pub poise_bottom: f32,
    pub poise_from: f32,
    pub poise_to: f32,
    pub digits_top: f32,
    pub digits_along: f32,
    pub digit_height: f32,
}

impl BarsDesign {
    fn place(&self, at: Vec2, width: f32, align: Align, points: &impl Fn(f32) -> f32) -> BarsLayout {
        BarsLayout {
            hp: Rect::new(at, at + Vec2::new(width, points(self.hp_height))),
            poise: Rect::new(
                at + Vec2::new(width * self.poise_from, points(self.poise_top)),
                at + Vec2::new(width * self.poise_to, points(self.poise_bottom)),
            ),
            digits: at + Vec2::new(width * self.digits_along, points(self.digits_top)),
            digits_align: align,
            digit_height: points(self.digit_height),
        }
    }
}

/// The player's bars, in the corner: `width` is a share of the safe area's, up to `max_width`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlayerBarsDesign {
    pub width: f32,
    pub max_width: f32,
    pub bars: BarsDesign,
}

/// The enemy's bars, in what's left of the middle, up to `max_width`, with the row the other foes' small ones
/// share between `others_top` and `others_bottom` under where they hang.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnemyBarsDesign {
    pub max_width: f32,
    pub bars: BarsDesign,
    pub others_top: f32,
    pub others_bottom: f32,
}

/// A boss's bars, in place of the enemy's: in what's left of the middle, up to `max_width`, with a mark
/// `mark_width` wide across its health where each of its phases falls.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BossBarsDesign {
    pub max_width: f32,
    pub bars: BarsDesign,
    pub mark_width: f32,
}

impl Versioned for HudDesign {
    /// 1: M3 S3. 2: M3 B3 added the boss's bars. 3: M6 W26 added the look, which a version 2 document gets
    /// the shipped one of, so it decodes as it is.
    const VERSION: u32 = 3;

    fn upgrade<D: Decoder>(version: u32, data: D) -> Result<Self, VersionError<D::Error>> {
        match version {
            2 => data.decode().map_err(VersionError::Decode),
            found => Err(VersionError::TooOld { found, oldest: 2 }),
        }
    }
}

/// A HUD design document that can't be used.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum HudDesignError {
    #[error(transparent)]
    Document(#[from] DocumentError),
    #[error("{field}: {value} {wanted}")]
    Field { field: &'static str, value: f32, wanted: &'static str },
}

impl HudDesign {
    /// Sapphire's layout (`default_hud.ron` beside this crate's manifest), compiled in.
    #[must_use]
    pub fn shipped() -> &'static Self {
        static PARSED: OnceLock<HudDesign> = OnceLock::new();
        PARSED.get_or_init(|| {
            Self::from_ron(SHIPPED_DESIGN).expect("this module's tests read the shipped layout")
        })
    }

    /// Reads a HUD design document and checks it.
    pub fn from_ron(text: &str) -> Result<Self, HudDesignError> {
        let design: Self = sapphire_serialize::from_ron(text)?;
        design.check()?;
        Ok(design)
    }

    /// Says which number can't be laid out: a size is more than 0, a place is any finite number, and a share
    /// of a width stays inside it.
    fn check(&self) -> Result<(), HudDesignError> {
        const SIZE: &str = "isn't a size above 0";
        const PLACE: &str = "isn't a finite number";
        const SHARE: &str = "isn't a share, 0 to 1";
        let fail = |field, value, wanted| Err(HudDesignError::Field { field, value, wanted });
        let Self {
            full_size,
            margin,
            attack,
            dodge,
            skill,
            ultimate,
            swap,
            stick,
            bars_top,
            bars_gap,
            player,
            enemy,
            energy,
            boss,
            party,
            look,
        } = self;
        let sizes = [
            ("full_size.0", full_size[0]),
            ("full_size.1", full_size[1]),
            ("attack.half", attack.half),
            ("attack.hit", attack.hit),
            ("dodge.half", dodge.half),
            ("dodge.hit", dodge.hit),
            ("skill.half", skill.half),
            ("skill.hit", skill.hit),
            ("ultimate.half", ultimate.half),
            ("ultimate.hit", ultimate.hit),
            ("swap.half", swap.half),
            ("swap.hit", swap.hit),
            ("stick.radius", stick.radius),
            ("player.max_width", player.max_width),
            ("player.hp_height", player.bars.hp_height),
            ("player.digit_height", player.bars.digit_height),
            ("enemy.max_width", enemy.max_width),
            ("enemy.hp_height", enemy.bars.hp_height),
            ("enemy.digit_height", enemy.bars.digit_height),
            ("boss.max_width", boss.max_width),
            ("boss.hp_height", boss.bars.hp_height),
            ("boss.digit_height", boss.bars.digit_height),
            ("boss.mark_width", boss.mark_width),
            ("party.row_height", party.row_height),
            ("party.chip_half", party.chip_half),
            ("party.bar_width", party.bar_width),
            ("party.bar_height", party.bar_height),
            ("party.digit_height", party.digit_height),
            ("look.rim_width", look.rim_width),
            ("look.button_rim_width", look.button_rim_width),
            ("look.ready_rim_width", look.ready_rim_width),
            ("look.damage_height", look.damage_height),
            ("look.heavy_scale", look.heavy_scale),
            ("look.damage_outline", look.damage_outline),
            ("look.countdown_height", look.countdown_height),
            ("look.glyph_outline_width", look.glyph_outline_width),
            ("look.ring_width", look.ring_width),
            ("look.flash_width", look.flash_width),
            ("look.pause_length", look.pause_length),
            ("look.pause_width", look.pause_width),
            ("look.pause_apart", look.pause_apart),
        ];
        for (field, value) in sizes {
            if !value.is_finite() || value <= 0.0 {
                return fail(field, value, SIZE);
            }
        }
        let places = [
            ("margin", *margin),
            ("attack.offset.0", attack.offset[0]),
            ("attack.offset.1", attack.offset[1]),
            ("dodge.offset.0", dodge.offset[0]),
            ("dodge.offset.1", dodge.offset[1]),
            ("skill.offset.0", skill.offset[0]),
            ("skill.offset.1", skill.offset[1]),
            ("ultimate.offset.0", ultimate.offset[0]),
            ("ultimate.offset.1", ultimate.offset[1]),
            ("swap.offset.0", swap.offset[0]),
            ("swap.offset.1", swap.offset[1]),
            ("stick.rest.0", stick.rest[0]),
            ("stick.rest.1", stick.rest[1]),
            ("bars_top", *bars_top),
            ("bars_gap", *bars_gap),
            ("player.poise_top", player.bars.poise_top),
            ("player.poise_bottom", player.bars.poise_bottom),
            ("player.digits_top", player.bars.digits_top),
            ("enemy.poise_top", enemy.bars.poise_top),
            ("enemy.poise_bottom", enemy.bars.poise_bottom),
            ("enemy.digits_top", enemy.bars.digits_top),
            ("enemy.others_top", enemy.others_top),
            ("enemy.others_bottom", enemy.others_bottom),
            ("energy.top", energy.top),
            ("energy.bottom", energy.bottom),
            ("boss.poise_top", boss.bars.poise_top),
            ("boss.poise_bottom", boss.bars.poise_bottom),
            ("boss.digits_top", boss.bars.digits_top),
            ("party.top", party.top),
            ("party.row_gap", party.row_gap),
            ("party.bar_gap", party.bar_gap),
        ];
        for (field, value) in places {
            if !value.is_finite() {
                return fail(field, value, PLACE);
            }
        }
        let shares = [
            ("stick.zone_top", stick.zone_top),
            ("stick.zone_width", stick.zone_width),
            ("player.width", player.width),
            ("player.poise_from", player.bars.poise_from),
            ("player.poise_to", player.bars.poise_to),
            ("player.digits_along", player.bars.digits_along),
            ("enemy.poise_from", enemy.bars.poise_from),
            ("enemy.poise_to", enemy.bars.poise_to),
            ("enemy.digits_along", enemy.bars.digits_along),
            ("energy.from", energy.from),
            ("energy.to", energy.to),
            ("boss.poise_from", boss.bars.poise_from),
            ("boss.poise_to", boss.bars.poise_to),
            ("boss.digits_along", boss.bars.digits_along),
            ("look.fill_from", look.fill_from),
        ];
        for (field, value) in shares {
            if !(0.0..=1.0).contains(&value) {
                return fail(field, value, SHARE);
            }
        }
        for (field, start, end) in [
            ("player.poise_top/poise_bottom", player.bars.poise_top, player.bars.poise_bottom),
            ("player.poise_from/poise_to", player.bars.poise_from, player.bars.poise_to),
            ("enemy.poise_top/poise_bottom", enemy.bars.poise_top, enemy.bars.poise_bottom),
            ("enemy.poise_from/poise_to", enemy.bars.poise_from, enemy.bars.poise_to),
            ("boss.poise_top/poise_bottom", boss.bars.poise_top, boss.bars.poise_bottom),
            ("boss.poise_from/poise_to", boss.bars.poise_from, boss.bars.poise_to),
            ("enemy.others_top/others_bottom", enemy.others_top, enemy.others_bottom),
            ("energy.top/bottom", energy.top, energy.bottom),
            ("energy.from/to", energy.from, energy.to),
        ] {
            if start >= end {
                return fail(field, end, "must end after its start");
            }
        }
        Ok(())
    }
}

/// One fighter's values, plain, from whatever tracks them (G3's health and poise).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FighterValues {
    /// Health left, 0 to 1.
    pub hp: f32,
    /// Poise left, 0 to 1.
    pub poise: f32,
    /// Health in points, drawn as digits if given.
    pub hp_points: Option<u32>,
}

/// The skill button's values.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SkillValues {
    /// The share of its cooldown still to go, 0 (ready) to 1.
    pub cooldown: f32,
    /// Whole seconds still to go, drawn as digits on the button if given.
    pub seconds: Option<u32>,
}

/// How many foes besides the one it shows whole the HUD has bars for.
pub const MAX_OTHER_FOES: usize = 7;

/// The foes a fight has besides [`HudValues::enemy`], each a small bar of its health. No list: the values
/// are copied each frame, and no fight here has more than the bars have room for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OtherFoes {
    hp: [f32; MAX_OTHER_FOES],
    count: u8,
}

impl OtherFoes {
    /// One more, its health left from 0 to 1. Past [`MAX_OTHER_FOES`], it isn't shown.
    pub fn push(&mut self, hp: f32) {
        if let Some(bar) = self.hp.get_mut(usize::from(self.count)) {
            *bar = hp;
            self.count += 1;
        }
    }

    /// Each one's health left.
    pub fn bars(&self) -> &[f32] {
        &self.hp[..usize::from(self.count)]
    }
}

/// The player's ultimate (M3 Q3c): its energy meter and whether it can start.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UltimateValues {
    /// The meter's share, 0 (empty) to 1 (full).
    pub energy: f32,
    /// It has the energy to start: its button lights.
    pub ready: bool,
}

/// How many phase marks a boss's bar has room for.
pub const MAX_PHASE_MARKS: usize = 8;

/// What makes the foe shown a boss's bar: where its phases fall. No list: the values are copied each frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BossBar {
    marks: [f32; MAX_PHASE_MARKS],
    count: u8,
}

impl BossBar {
    /// A mark where a phase falls, a share of its health from 0 to 1. One past [`MAX_PHASE_MARKS`], or at
    /// an end of the bar, where it would say nothing, isn't drawn.
    pub fn mark(&mut self, share: f32) {
        if share > 0.0
            && share < 1.0
            && let Some(mark) = self.marks.get_mut(usize::from(self.count))
        {
            *mark = share;
            self.count += 1;
        }
    }

    /// Where each mark falls.
    #[must_use]
    pub fn marks(&self) -> &[f32] {
        &self.marks[..usize::from(self.count)]
    }
}

/// How many members the party's slots have room for: the simulation's `PARTY_SLOTS`.
pub const MAX_PARTY: usize = 3;

/// One member of the player's party (M5 C9), as the simulation's party has it each step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PartyMember {
    /// Health left, 0 to 1.
    pub hp: f32,
    /// On the field: the player's bars are this member's.
    pub on_field: bool,
    /// Fallen.
    pub down: bool,
    /// Off the field, the share of its rest still to go before it can come in: 0 (rested) to 1.
    pub rest: f32,
    /// Whole seconds of that rest still to go, drawn as digits beside its health if given.
    pub seconds: Option<u32>,
    /// A press of the swap brings it in, once whoever's on the field has stayed long enough.
    pub next: bool,
}

/// The player's party (M5 C9): a slot for each member in the party's order, and the swap's button. No list:
/// the values are copied each frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PartyValues {
    members: [PartyMember; MAX_PARTY],
    count: u8,
    /// What's left of the cooldown of whoever's on the field, which has to stay that long before a swap.
    pub swap: SkillValues,
}

impl PartyValues {
    /// One more member, in the party's order. Past [`MAX_PARTY`], it isn't shown.
    pub fn push(&mut self, member: PartyMember) {
        if let Some(slot) = self.members.get_mut(usize::from(self.count)) {
            *slot = member;
            self.count += 1;
        }
    }

    /// Each member, in the party's order.
    #[must_use]
    pub fn members(&self) -> &[PartyMember] {
        &self.members[..usize::from(self.count)]
    }

    /// Whether a press of the swap has anyone to bring in.
    #[must_use]
    pub fn has_next(&self) -> bool {
        self.members().iter().any(|member| member.next)
    }
}

/// What the HUD shows, from the app each frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HudValues {
    pub player: FighterValues,
    /// The foe the player has now.
    pub enemy: Option<FighterValues>,
    /// That foe is a boss: its bars draw in the boss's place.
    pub boss: Option<BossBar>,
    /// Who else stands against the player.
    pub others: OtherFoes,
    pub skill: SkillValues,
    /// The player's ultimate, for a player with an energy meter: its meter and its button. With none
    /// (the default), neither draws, and the button takes no finger.
    pub ultimate: Option<UltimateValues>,
    /// The player's party, for a fight with one (M5 C9): its slots and its swap's button. With none (the
    /// default), neither draws, and the button takes no finger.
    pub party: Option<PartyValues>,
}

/// How heavy a damage number reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DamageKind {
    Normal,
    /// Bigger and amber.
    Heavy,
}

#[derive(Clone, Copy, Debug)]
struct DamageNumber {
    value: u32,
    kind: DamageKind,
    position: Vec2,
    born: Timestamp,
    /// Its place among the numbers spawned: a frame's all have one `born`.
    order: u64,
}

/// A health bar's trailing "damage taken" segment: when the value drops the segment holds at the
/// old value, then catches up. A rising value takes it along at once.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Trail {
    value: f32,
    trail: f32,
    hold: f32,
    seen: bool,
}

impl Trail {
    fn update(&mut self, value: f32, dt: f32) {
        if !self.seen {
            *self = Self { value, trail: value, hold: 0.0, seen: true };
            return;
        }
        if value < self.value {
            self.hold = TRAIL_HOLD;
        }
        self.value = value;
        if value >= self.trail {
            self.trail = value;
            self.hold = 0.0;
            return;
        }
        // What's left of the frame after the hold, so it's a matter of time, not of frames.
        let moving = (dt - self.hold).max(0.0);
        self.hold = (self.hold - dt).max(0.0);
        self.trail = (self.trail - TRAIL_RATE * moving).max(value);
    }
}

/// What a frame's [`CombatHud::draw`] drew, for the stats overlay and Tracy (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HudStats {
    pub quads: u32,
    pub damage_numbers: u32,
}

/// The combat HUD's drawing half. Each frame the app calls [`Self::update`] with the clock, the
/// values and the touch controls' state, then [`Self::draw`] into the frame packet's draw list.
#[derive(Debug)]
pub struct CombatHud {
    atlas: Atlas,
    last: Option<Timestamp>,
    now: Timestamp,
    values: HudValues,
    player_trail: Trail,
    enemy_trail: Trail,
    /// How far each button's press has eased in, 0 to 1.
    press: [f32; Button::ALL.len()],
    /// The stick and buttons draw. A finger still works where they're hidden.
    controls_shown: bool,
    pause_shown: bool,
    /// When the skill last came off cooldown.
    ready_at: Option<Timestamp>,
    /// When the ultimate last became ready.
    ultimate_ready_at: Option<Timestamp>,
    damage: [Option<DamageNumber>; MAX_DAMAGE_NUMBERS],
    /// The next damage number's `order`.
    next_damage: u64,
    /// The player's text size (M4 A2), on the bars' numbers and the damage numbers.
    text_scale: f32,
}

impl Default for CombatHud {
    fn default() -> Self {
        Self::new()
    }
}

impl CombatHud {
    /// Paints the atlas: a load-time cost (see the crate docs).
    pub fn new() -> Self {
        Self::with_atlas(Atlas::paint())
    }

    /// With an atlas already painted.
    pub fn with_atlas(atlas: Atlas) -> Self {
        Self {
            atlas,
            last: None,
            now: Timestamp::default(),
            values: HudValues::default(),
            player_trail: Trail::default(),
            enemy_trail: Trail::default(),
            press: [0.0; Button::ALL.len()],
            controls_shown: true,
            pause_shown: false,
            ready_at: None,
            ultimate_ready_at: None,
            damage: [None; MAX_DAMAGE_NUMBERS],
            next_damage: 0,
            text_scale: 1.0,
        }
    }

    /// The player's text size (M4 A2), 1 as designed: the bars' numbers and the damage numbers grow by it.
    /// The skill's countdown, inside its button and twice the bars' numbers already, stays as designed.
    /// Anything that can't be a size reads as 1.
    pub fn set_text_scale(&mut self, scale: f32) {
        self.text_scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    }

    /// The player's text size, as [`Self::set_text_scale`] last said.
    #[must_use]
    pub const fn text_scale(&self) -> f32 {
        self.text_scale
    }

    /// Whether the stick and buttons draw, where a pad has taken over or there's no touch to speak of
    /// (spec §6.6). They draw until told otherwise. The bars and numbers always do.
    pub fn show_controls(&mut self, shown: bool) {
        self.controls_shown = shown;
    }

    /// Whether the frame says the fight is waiting: a veil over all of it and a pause mark in the safe
    /// area's middle, or a held picture would read as a hung one. Off until told otherwise.
    pub fn show_pause(&mut self, shown: bool) {
        self.pause_shown = shown;
    }

    /// The atlas the HUD draws from.
    pub fn atlas(&self) -> &Arc<UiAtlas> {
        &self.atlas.image
    }

    /// Advances the animation to `now` on the real clock. Values outside their ranges are clamped,
    /// and one that isn't a number reads as 0.
    pub fn update(&mut self, now: Timestamp, values: &HudValues, actions: &TouchActions) {
        profiling::scope!("CombatHud::update");
        let dt = match self.last {
            Some(last) => now.saturating_duration_since(last),
            None => Duration::ZERO,
        }
        .as_secs_f32();
        self.last = Some(now);
        self.now = now;

        let same_player = self.player_trail.seen;
        let was_cooling = same_player && self.values.skill.cooldown > 0.0;
        let was_charging = same_player && self.values.ultimate.is_some_and(|ultimate| !ultimate.ready);
        self.values = sanitized(values);
        if self.values.skill.cooldown > 0. {
            self.ready_at = None;
        } else if was_cooling {
            self.ready_at = Some(now);
        }
        // It flashes as it gets there, not when it first shows up ready.
        match self.values.ultimate {
            Some(ultimate) if ultimate.ready => {
                if was_charging {
                    self.ultimate_ready_at = Some(now);
                }
            }
            _ => self.ultimate_ready_at = None,
        }
        self.player_trail.update(self.values.player.hp, dt);
        if let Some(enemy) = self.values.enemy {
            self.enemy_trail.update(enemy.hp, dt);
        } else {
            self.enemy_trail = Trail::default();
        }
        for (press, state) in self.press.iter_mut().zip(&actions.buttons) {
            let aim = if state.down { 1.0 } else { 0.0 };
            let step = dt / PRESS_EASE;
            *press = if *press < aim { (*press + step).min(aim) } else { (*press - step).max(aim) };
        }
        for slot in &mut self.damage {
            if slot.is_some_and(|number| seconds_since(now, number.born) >= DAMAGE_LIFE) {
                *slot = None;
            }
        }
    }

    /// Shows `value` at `position` in UI points (the app projects it from the world). It lives on
    /// the real clock from the last [`Self::update`]'s time, so a number born in hitstop still
    /// floats away. Past [`MAX_DAMAGE_NUMBERS`] it replaces the oldest.
    pub fn spawn_damage(&mut self, value: u32, position: Vec2, kind: DamageKind) {
        self.spawn_damage_at(self.now, value, position, kind);
    }

    /// Shows damage born at `now` on the same clock as [`Self::update`], even if no frame has
    /// updated the HUD yet. Past [`MAX_DAMAGE_NUMBERS`] it replaces the oldest.
    pub fn spawn_damage_at(&mut self, now: Timestamp, value: u32, position: Vec2, kind: DamageKind) {
        // An empty slot sorts before any number, and then the lowest `order` is the oldest.
        let by_age = |&slot: &usize| self.damage[slot].map(|number| number.order);
        let slot = (0..MAX_DAMAGE_NUMBERS).min_by_key(by_age).unwrap_or(0);
        let order = self.next_damage;
        self.next_damage += 1;
        self.damage[slot] = Some(DamageNumber { value, kind, position, born: now, order });
    }

    /// Someone else came in for a fighter, `[player, enemy]`: what they have isn't what the last one
    /// lost, so that fighter's trail starts over from what it next reads, and a swap never reads as a hit.
    pub fn fighters_came_in(&mut self, [player, enemy]: [bool; 2]) {
        if player {
            self.player_trail = Trail::default();
            self.ready_at = None;
            self.ultimate_ready_at = None;
        }
        if enemy {
            self.enemy_trail = Trail::default();
        }
    }

    /// Takes every damage number off at once: the fight they came from is over.
    pub fn clear_damage(&mut self) {
        self.damage = [None; MAX_DAMAGE_NUMBERS];
    }

    /// Appends this frame's HUD to `list`, naming its atlas and viewport. Allocates nothing once
    /// the list's vector has grown to hold a frame.
    pub fn draw(&self, layout: &HudLayout, actions: &TouchActions, list: &mut UiDrawList) -> HudStats {
        profiling::scope!("CombatHud::draw");
        list.viewport = layout.metrics.size.to_array();
        list.atlas = Some(Arc::clone(&self.atlas.image));
        let before = list.quads.len();
        let mut painter = Painter::new(&mut list.quads, &self.atlas.sprites);
        let look = &layout.look;
        let player = (&self.values.player, &self.player_trail, look.player);
        self.draw_fighter(&mut painter, &layout.player, player, look, layout.scale);
        if let Some(ultimate) = &self.values.ultimate {
            self.draw_energy(&mut painter, layout.energy, ultimate, look, layout.scale);
        }
        if let Some(enemy) = &self.values.enemy {
            let bars = if self.values.boss.is_some() { &layout.boss } else { &layout.enemy };
            let enemy = (enemy, &self.enemy_trail, look.enemy);
            self.draw_fighter(&mut painter, bars, enemy, look, layout.scale);
        }
        if let (Some(_), Some(boss)) = (self.values.enemy, &self.values.boss) {
            draw_marks(&mut painter, layout, boss);
        }
        self.draw_others(&mut painter, layout);
        if let Some(party) = &self.values.party {
            draw_party(&mut painter, &layout.party, party, look, self.text_scale, layout.scale);
        }
        let scale = layout.scale;
        if self.controls_shown {
            draw_stick(&mut painter, layout, &actions.stick);
            let sprites = painter.sprites();
            let icons = [
                (Button::Attack, sprites.sword),
                (Button::Dodge, sprites.chevrons),
                (Button::Skill, sprites.spark),
            ];
            for (button, icon) in icons {
                let press = self.press[button.index()];
                // A skill cooling down gives its middle to the seconds; one ready to use is ringed in the
                // element's colour.
                let skill = button == Button::Skill;
                let cooling = skill && self.values.skill.cooldown > 0.0;
                let icon_share = if cooling { COOLING_ICON } else { 1.0 };
                let shape = ButtonShape { look, ready: skill && !cooling, scale };
                let (place, state) = (layout.button(button), actions.button(button));
                draw_button(&mut painter, place, state, press, icon, icon_share, shape);
            }
            self.draw_skill_state(&mut painter, &layout.skill, look, scale);
            if let Some(ultimate) = &self.values.ultimate {
                let press = self.press[Button::Ultimate.index()];
                let state = actions.button(Button::Ultimate);
                self.draw_ultimate(&mut painter, &layout.ultimate, state, press, ultimate, look, scale);
            }
            if let Some(party) = &self.values.party {
                let press = self.press[Button::Swap.index()];
                let state = actions.button(Button::Swap);
                let shape = ButtonShape { look, ready: false, scale };
                draw_swap(&mut painter, &layout.swap, state, press, party, shape);
            }
        }
        let mut numbers = 0;
        for number in self.damage.iter().flatten() {
            numbers += u32::from(self.draw_damage(&mut painter, number, look, scale));
        }
        if self.pause_shown {
            draw_pause(&mut painter, layout, look);
        }
        HudStats { quads: (list.quads.len() - before) as u32, damage_numbers: numbers }
    }

    /// A fighter's bars: its health over a faint track, with what a hit just took trailing it, its poise under
    /// it, and its health in points if it has them.
    fn draw_fighter(
        &self,
        painter: &mut Painter<'_>,
        bars: &BarsLayout,
        (values, trail, color): (&FighterValues, &Trail, [u8; 4]),
        look: &HudLook,
        scale: f32,
    ) {
        painter.bar(bars.hp, 0.0, (0.0, 1.0), look.track(scale));
        painter.bar(bars.hp, 0.0, (values.hp, trail.trail), Paint::fill(look.loss));
        painter.bar(bars.hp, 0.0, (0.0, values.hp), look.bar(color));
        if trail.trail > values.hp {
            // Where what's left ends and what was just lost begins, as an inked edge rather than the
            // change from the fill's colour to the loss's alone (M4 A5, m4-plan §3 "Colour").
            let half = 0.5 * TRAIL_EDGE * scale / bars.hp.width().max(1.0);
            painter.bar(bars.hp, 0.0, (values.hp - half, values.hp + half), Paint::fill(INK));
        }
        draw_thin_bar(painter, bars.poise, look.track(scale));
        painter.bar(bars.poise, 0.0, (0.0, values.poise), look.bar(look.poise));
        if let Some(points) = values.hp_points {
            let digits = Paint::outlined(WHITE, OUTLINE, look.damage_outline * scale);
            let height = bars.digit_height * self.text_scale;
            painter.digits(points, bars.digits, height, bars.digits_align, 0.0, digits);
        }
    }

    /// A small bar for each other foe, side by side about the row's middle, with no trail: what it's for is
    /// to say how many are left and how they stand, and the big one says what a hit did.
    fn draw_others(&self, painter: &mut Painter<'_>, layout: &HudLayout) {
        let bars = self.values.others.bars();
        let (scale, look) = (layout.scale, &layout.look);
        let row = layout.others;
        let (pitch, gap) = (OTHER_BAR_WIDTH * scale, OTHER_BAR_GAP * scale);
        // A frame too narrow for a whole row gets thinner bars rather than bars over the player's.
        let pitch = pitch.min(row.width() / bars.len().max(1) as f32);
        let gap = gap.min(pitch * (OTHER_BAR_GAP / OTHER_BAR_WIDTH));
        let mut track = look.track(scale);
        track.outline = track.outline.min(gap * 0.5);
        let across = pitch * bars.len() as f32;
        let edge = row.min.x + (row.width() - across) * 0.5;
        for (index, hp) in bars.iter().enumerate() {
            let left = edge + pitch * index as f32;
            let bar = Rect::new(
                Vec2::new(left + gap * 0.5, row.min.y),
                Vec2::new(left + pitch - gap * 0.5, row.max.y),
            );
            draw_thin_bar(painter, bar, track);
            painter.bar(bar, 0.0, (0.0, *hp), look.bar(look.enemy));
        }
    }

    fn draw_skill_state(&self, painter: &mut Painter<'_>, skill: &ButtonLayout, look: &HudLook, scale: f32) {
        let sprites = painter.sprites();
        let press = 1.0 - 0.08 * self.press[2];
        let size = Vec2::splat(skill.half * 2.0 * press);
        let cooldown = self.values.skill;
        if cooldown.cooldown > 0.0 {
            // What's still to go, darkened: a wedge that closes clockwise-backward toward the top.
            let dark = Paint::fill(WAITING).swept(cooldown.cooldown);
            painter.sprite(sprites.disc, skill.center, size, 0.0, dark);
            if let Some(seconds) = cooldown.seconds {
                let digits = Paint::outlined(WHITE, OUTLINE, look.damage_outline * scale);
                painter.digits(
                    seconds,
                    skill.center,
                    look.countdown_height * scale,
                    Align::Center,
                    0.0,
                    digits,
                );
            }
        }
        if let Some(ready_at) = self.ready_at {
            let age = seconds_since(self.now, ready_at);
            if age < READY_FLASH {
                let share = 1.0 - age / READY_FLASH;
                let ring = Paint::outlined([0; 4], faded(look.element, share), look.ready_rim_width * scale)
                    .soft(1.5 * scale)
                    .grown(age / READY_FLASH * 8.0 * scale);
                painter.sprite(sprites.disc, skill.center, size, 0.0, ring);
            }
        }
    }

    /// The player's energy meter: violet as it charges, nearly white with a violet glow once full.
    fn draw_energy(
        &self,
        painter: &mut Painter<'_>,
        rect: Rect,
        ultimate: &UltimateValues,
        look: &HudLook,
        scale: f32,
    ) {
        draw_thin_bar(painter, rect, look.track(scale));
        let fill = if ultimate.ready {
            Paint::outlined(look.lit, faded(look.meter, self.breath()), 1.2 * scale).soft(0.6 * scale)
        } else {
            look.bar(look.meter)
        };
        if ultimate.ready && ultimate.energy >= 1.0 {
            draw_thin_bar(painter, rect, fill);
        } else {
            // A partial fill clips against the original meter length.
            painter.bar(rect, 0.0, (0.0, ultimate.energy), fill);
        }
    }

    /// The ultimate's button: a disc with an eight-point burst, its energy a ring around it filling clockwise
    /// from the top. Ready, the ring closes nearly white, the fill turns violet and a halo breathes behind it.
    #[expect(clippy::too_many_arguments, reason = "a button's place, state and values, and the look")]
    fn draw_ultimate(
        &self,
        painter: &mut Painter<'_>,
        layout: &ButtonLayout,
        state: &ButtonState,
        press: f32,
        ultimate: &UltimateValues,
        look: &HudLook,
        scale: f32,
    ) {
        let sprites = painter.sprites();
        let center = layout.center;
        let size = Vec2::splat(layout.half * 2.0 * (1.0 - 0.08 * press));
        if ultimate.ready {
            let halo = Paint::fill(faded(look.meter, 0.2 + 0.3 * self.breath())).soft(5.0 * scale);
            painter.sprite(sprites.disc, center, size * ULTIMATE_HALO, 0.0, halo);
        }
        let (fill, rim) = match (state.down, ultimate.ready) {
            (true, _) => (look.pressed, WHITE),
            (false, true) => (look.ready_fill, look.lit),
            (false, false) => (look.button_fill, look.button_rim),
        };
        painter.sprite(
            sprites.disc,
            center,
            size,
            0.0,
            Paint::outlined(fill, rim, look.button_rim_width * scale),
        );
        // The burst: the skill's spark, and a smaller one turned an eighth behind its points.
        let (glyph, share) = if ultimate.ready { (look.lit, 1.0) } else { (WHITE, CHARGING_ICON) };
        let glyph = look.glyph(glyph, share, scale);
        let diagonal = Vec2::new(std::f32::consts::FRAC_1_SQRT_2, -std::f32::consts::FRAC_1_SQRT_2);
        painter.turned(sprites.spark, center, size * 0.4, diagonal, glyph);
        painter.sprite(sprites.spark, center, size * 0.56, 0.0, glyph);

        // The energy: a faint track all round, and what's held over it.
        let ring = size * ULTIMATE_RING;
        let width = look.ring_width * scale;
        if ultimate.ready {
            painter.sprite(sprites.disc, center, ring, 0.0, Paint::ring(look.lit, width));
        } else {
            painter.sprite(sprites.disc, center, ring, 0.0, Paint::ring(faded(PALE, 0.3), width));
            if ultimate.energy > 0.0 {
                let held = Paint::ring(look.meter, width).swept(ultimate.energy);
                painter.sprite(sprites.disc, center, ring, 0.0, held);
            }
        }
        if let Some(ready_at) = self.ultimate_ready_at {
            let age = seconds_since(self.now, ready_at);
            if age < READY_FLASH {
                let share = 1.0 - age / READY_FLASH;
                let flash = Paint::outlined([0; 4], faded(look.lit, share), look.flash_width * scale)
                    .soft(1.5 * scale)
                    .grown(age / READY_FLASH * 8.0 * scale);
                painter.sprite(sprites.disc, center, ring, 0.0, flash);
            }
        }
    }

    /// A ready ultimate's glow, 0.4 to 1 and back once a breath, on the real clock: arithmetic alone, so
    /// every platform draws the same frame.
    fn breath(&self) -> f32 {
        let phase = (self.now.as_nanos() % BREATH_NANOS) as f32 / BREATH_NANOS as f32;
        let rise = 1.0 - (2.0 * phase - 1.0).abs();
        0.4 + 0.6 * rise * rise * (3.0 - 2.0 * rise)
    }

    /// Draws `number`, returning whether it still shows.
    fn draw_damage(
        &self,
        painter: &mut Painter<'_>,
        number: &DamageNumber,
        look: &HudLook,
        scale: f32,
    ) -> bool {
        let age = seconds_since(self.now, number.born);
        if age >= DAMAGE_LIFE {
            return false;
        }
        // It pops in a little large and settles, then drifts up, easing out, and fades at the end.
        let pop = (age / DAMAGE_POP).min(1.0);
        let punch = 1.0 + DAMAGE_PUNCH * (1.0 - pop) * (1.0 - pop);
        let life = age / DAMAGE_LIFE;
        let rise = DAMAGE_RISE * scale * (1.0 - (1.0 - life) * (1.0 - life));
        let fade =
            if life <= DAMAGE_WHOLE { 1.0 } else { 1.0 - (life - DAMAGE_WHOLE) / (1.0 - DAMAGE_WHOLE) };
        // Tinted by the element: a heavy hit in its whole color and larger, any other halfway to white.
        let (height, color) = match number.kind {
            DamageKind::Normal => (look.damage_height, toward_white(look.element, 0.5)),
            DamageKind::Heavy => (look.damage_height * look.heavy_scale, look.element),
        };
        let height = height * scale * self.text_scale * punch;
        let outline = look.damage_outline * scale * punch;
        let paint = Paint::outlined(faded(color, fade), faded(OUTLINE, fade), outline);
        let at = number.position - Vec2::new(0.0, rise);
        painter.digits(number.value, at, height, Align::Center, 0.0, paint);
        true
    }
}

/// `color` mixed `share` of the way toward white, as display-encoded bytes: a tint, not light.
fn toward_white(color: [u8; 4], share: f32) -> [u8; 4] {
    let [r, g, b, a] = color;
    let mix = |channel: u8| (f32::from(channel) + (255.0 - f32::from(channel)) * share).round() as u8;
    [mix(r), mix(g), mix(b), a]
}

fn sanitized(values: &HudValues) -> HudValues {
    let fighter = |fighter: &FighterValues| FighterValues {
        hp: share(fighter.hp),
        poise: share(fighter.poise),
        ..*fighter
    };
    HudValues {
        player: fighter(&values.player),
        enemy: values.enemy.as_ref().map(fighter),
        boss: values.boss,
        others: OtherFoes {
            hp: values.others.hp.map(share),
            count: values.others.count.min(MAX_OTHER_FOES as u8),
        },
        skill: SkillValues { cooldown: share(values.skill.cooldown), ..values.skill },
        ultimate: values
            .ultimate
            .map(|ultimate| UltimateValues { energy: share(ultimate.energy), ..ultimate }),
        party: values.party.map(|party| PartyValues {
            members: party.members.map(|member| PartyMember {
                hp: share(member.hp),
                rest: share(member.rest),
                ..member
            }),
            count: party.count.min(MAX_PARTY as u8),
            swap: SkillValues { cooldown: share(party.swap.cooldown), ..party.swap },
        }),
    }
}

/// `value` clamped to 0..1; not a number reads as 0.
fn share(value: f32) -> f32 {
    if value.is_nan() { 0.0 } else { value.clamp(0.0, 1.0) }
}

fn seconds_since(now: Timestamp, then: Timestamp) -> f32 {
    now.saturating_duration_since(then).as_secs_f32()
}

/// The veil and the pause mark. The veil is the bar shape over more than the frame, its rounded corners
/// off it: half the frame's height all round is more than their radius, 3/16 of the shape's height.
fn draw_pause(painter: &mut Painter<'_>, layout: &HudLayout, look: &HudLook) {
    let size = layout.metrics.size;
    let margin = Vec2::splat(size.y * 0.5);
    painter.bar(Rect::new(-margin, size + margin), 0.0, (0.0, 1.0), Paint::fill(VEIL));
    let scale = layout.scale;
    let middle = layout.metrics.safe().center();
    let paint = Paint::outlined(PALE, faded(OUTLINE, 0.6), scale);
    for side in [-1.0, 1.0] {
        let center = middle + Vec2::new(side * look.pause_apart * scale, 0.0);
        painter.bar_along(center, Vec2::NEG_Y, look.pause_length * scale, look.pause_width * scale, paint);
    }
}

/// How a button's disc draws: the design's look, whether it's ringed as ready to use, and the HUD's scale.
#[derive(Clone, Copy)]
struct ButtonShape<'a> {
    look: &'a HudLook,
    ready: bool,
    scale: f32,
}

fn draw_button(
    painter: &mut Painter<'_>,
    layout: &ButtonLayout,
    state: &ButtonState,
    press: f32,
    icon: crate::atlas::Sprite,
    icon_share: f32,
    shape: ButtonShape<'_>,
) {
    let (size, glyph) = draw_button_shape(painter, layout, state, press, shape);
    let paint = shape.look.glyph(glyph, icon_share, shape.scale);
    painter.sprite(icon, layout.center, size * 0.56, 0.0, paint);
    if state.dragging && state.drag != Vec2::ZERO {
        // Where the drag points, just outside the button. `drag` is +y up, the screen's +y down.
        let scale = shape.scale;
        let up = Vec2::new(state.drag.x, -state.drag.y).normalize();
        let center = layout.center + up * (layout.half * 1.4);
        let wedge = Paint::outlined(shape.look.poise, OUTLINE, scale);
        painter.turned(painter.sprites().wedge, center, Vec2::splat(16.0 * scale), up, wedge);
    }
}

/// A button's disc, as `state` and its eased `press` have it, returning the size it's drawn at and its
/// glyph's colour: a translucent fill under a thin rim, the rim wider and in the element's colour while it's
/// ready to use. Pressed, the fill lifts toward white; held past its hold, the whole disc turns the poise's
/// amber and its glyph goes dark, which still reads with a thumb over most of it.
fn draw_button_shape(
    painter: &mut Painter<'_>,
    layout: &ButtonLayout,
    state: &ButtonState,
    press: f32,
    ButtonShape { look, ready, scale }: ButtonShape<'_>,
) -> (Vec2, [u8; 4]) {
    let sprites = painter.sprites();
    let shrink = 1.0 - 0.08 * press;
    let size = Vec2::splat(layout.half * 2.0 * shrink);
    let (rim, width) =
        if ready { (look.element, look.ready_rim_width) } else { (look.button_rim, look.button_rim_width) };
    let (fill, rim, glyph) = if state.held {
        (look.poise, WHITE, OUTLINE)
    } else if state.down {
        (look.pressed, WHITE, WHITE)
    } else {
        (look.button_fill, rim, WHITE)
    };
    painter.sprite(sprites.disc, layout.center, size, 0.0, Paint::outlined(fill, rim, width * scale));
    (size, glyph)
}

/// The swap's button: a disc with two arrows passing, the one up on the left. Whoever's on the field still
/// has to stay a while: the wait closes over it as the skill's cooldown does, with its seconds. With nobody
/// to bring in, its arrows dim.
fn draw_swap(
    painter: &mut Painter<'_>,
    layout: &ButtonLayout,
    state: &ButtonState,
    press: f32,
    party: &PartyValues,
    shape: ButtonShape<'_>,
) {
    let (size, glyph) = draw_button_shape(painter, layout, state, press, shape);
    let cooldown = party.swap;
    let waiting = cooldown.cooldown > 0.0;
    let share = if waiting || !party.has_next() { COOLING_ICON } else { 1.0 };
    let glyph = shape.look.glyph(glyph, share, shape.scale);
    let side = size.x;
    let up = Vec2::NEG_Y;
    let at = |across: f32, along: f32| layout.center + Vec2::new(across * side, 0.0) + up * (along * side);
    let sprites = painter.sprites();
    for (across, way) in [(-0.12, 1.0), (0.12, -1.0)] {
        // A stem, and a head at its far end.
        painter.bar_along(at(across, -0.1 * way), up, 0.3 * side, 0.07 * side, glyph);
        painter.turned(sprites.wedge, at(across, 0.14 * way), Vec2::splat(0.22 * side), up * way, glyph);
    }
    if waiting {
        let dark = Paint::fill(WAITING).swept(cooldown.cooldown);
        painter.sprite(sprites.disc, layout.center, size, 0.0, dark);
        if let Some(seconds) = cooldown.seconds {
            let digits = Paint::outlined(WHITE, OUTLINE, shape.look.damage_outline * shape.scale);
            let height = shape.look.countdown_height * shape.scale;
            painter.digits(seconds, layout.center, height, Align::Center, 0.0, digits);
        }
    }
}

/// A thin bar's field has too little margin for a rim or glow and its antialiasing.
/// Give the outline room inside the shape, insetting the fill back to its original bounds.
fn draw_thin_bar(painter: &mut Painter<'_>, rect: Rect, paint: Paint) {
    let inset = paint.outline.min(rect.height().min(rect.width()) * 0.5);
    let pad = Vec2::splat(inset);
    let outer = Rect::new(rect.min - pad, rect.max + pad);
    painter.bar(outer, 0.0, (0.0, 1.0), paint.grown(-inset));
}

/// The party's slots: for each member, a round chip with its place in the party, its health beside it, and
/// what's left of its rest. Whoever's on the field has a lit rim and a pointer; a fallen member is struck
/// through.
fn draw_party(
    painter: &mut Painter<'_>,
    layout: &PartyLayout,
    party: &PartyValues,
    look: &HudLook,
    text_scale: f32,
    scale: f32,
) {
    let sprites = painter.sprites();
    let size = Vec2::splat(layout.chip_half * 2.0);
    for ((place, member), row) in party.members().iter().enumerate().zip(&layout.rows) {
        let chip = row.chip;
        let rim = if member.on_field {
            Paint::outlined(look.button_fill, WHITE, look.ready_rim_width * scale)
        } else {
            Paint::outlined(look.button_fill, look.button_rim, look.button_rim_width * scale)
        };
        painter.sprite(sprites.disc, chip, size, 0.0, rim);
        let resting = member.rest > 0.0 && !member.on_field && !member.down;
        let shown = if member.down || resting { RESTING_NUMBER } else { 1.0 };
        let number = Paint::outlined(faded(WHITE, shown), faded(OUTLINE, shown), scale);
        painter.digits(place as u32 + 1, chip, layout.digit_height, Align::Center, 0.0, number);
        if resting {
            // Over its number, as the skill's wait is over its icon: on the chip's fill alone it wouldn't show.
            painter.sprite(sprites.disc, chip, size, 0.0, Paint::fill(WAITING).swept(member.rest));
        }
        if member.on_field {
            // Pointing at it from the margin, in the player's colour.
            let wedge = Paint::outlined(look.player, OUTLINE, 0.75 * scale);
            let at = chip - Vec2::new(layout.chip_half + 8.0 * scale, 0.0);
            painter.turned(sprites.wedge, at, Vec2::splat(9.0 * scale), Vec2::X, wedge);
        }
        if member.down {
            // Struck through, corner to corner, so it reads without its colour.
            let along = Vec2::new(1.0, -1.0).normalize();
            let strike = Paint::outlined(look.enemy, OUTLINE, scale);
            painter.bar_along(chip, along, size.x * 1.2, 2.5 * scale, strike);
        }
        draw_thin_bar(painter, row.hp, look.track(scale));
        painter.bar(row.hp, 0.0, (0.0, member.hp), look.bar(look.player));
        if let (Some(seconds), false) = (member.seconds, member.on_field || member.down) {
            let digits = Paint::outlined(WHITE, OUTLINE, look.damage_outline * scale);
            let height = layout.digit_height * text_scale;
            painter.digits(seconds, row.digits, height, Align::Left, 0.0, digits);
        }
    }
}

/// An inked mark across a boss's health where each of its phases falls.
fn draw_marks(painter: &mut Painter<'_>, layout: &HudLayout, boss: &BossBar) {
    let hp = layout.boss.hp;
    let half = layout.mark_width * 0.5;
    for &share in boss.marks() {
        let x = hp.min.x + hp.width() * share;
        let mark = Rect::new(Vec2::new(x - half, hp.min.y), Vec2::new(x + half, hp.max.y));
        painter.bar(mark, 0.0, (0.0, 1.0), Paint::fill(INK));
    }
}

/// The stick: a faint translucent ring, and a small disc for the thumb.
fn draw_stick(painter: &mut Painter<'_>, layout: &HudLayout, stick: &StickState) {
    let sprites = painter.sprites();
    let radius = layout.stick.radius;
    let (scale, look) = (layout.scale, &layout.look);
    let ring_size = Vec2::splat(radius * 2.0);
    let knob = |painter: &mut Painter<'_>, at: Vec2, shown: f32| {
        let paint = Paint::outlined(faded(PALE, shown), faded(OUTLINE, shown * 0.5), 0.75 * scale);
        painter.sprite(sprites.disc, at, ring_size * 0.36, 0.0, paint);
    };
    if !stick.active {
        // At rest, a faint ring where the thumb usually lands.
        let at = layout.stick.rest;
        let rim = faded(look.button_rim, 0.5);
        let rest = Paint::outlined(faded(look.button_fill, 0.6), rim, look.button_rim_width * scale);
        painter.sprite(sprites.disc, at, ring_size, 0.0, rest.grown(-look.button_rim_width * scale));
        knob(painter, at, 0.5);
        return;
    }
    // Under the thumb, kept whole on screen; the value doesn't move with it.
    let inset = Vec2::splat(radius);
    let safe = layout.safe;
    let center = if safe.width() > radius * 2.0 && safe.height() > radius * 2.0 {
        stick.center.clamp(safe.min + inset, safe.max - inset)
    } else {
        stick.center
    };
    let ring = Paint::outlined(look.button_fill, look.button_rim, look.button_rim_width * scale);
    painter.sprite(sprites.disc, center, ring_size, 0.0, ring.grown(-look.button_rim_width * scale));
    let screen = Vec2::new(stick.value.x, -stick.value.y);
    knob(painter, center + screen * radius, 0.9);
    if screen != Vec2::ZERO {
        let up = screen.normalize();
        let wedge = Paint::outlined(PALE, faded(OUTLINE, 0.6), 0.75 * scale);
        painter.turned(
            sprites.wedge,
            center + up * (radius + 10.0 * scale),
            Vec2::splat(14.0 * scale),
            up,
            wedge,
        );
    }
}

#[cfg(test)]
mod tests;
