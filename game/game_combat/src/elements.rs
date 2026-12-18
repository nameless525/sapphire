//! Whose colour an effect is in (M6 N15): a small table of elements by kind of fighter, which a fight's cues and
//! blades tint their effects by ([`sapphire_cues::Stand::tint`], [`sapphire_vfx::VfxWorld::set_tint`]).
//!
//! An effect's coloured layers are written near white, so its tint is their hue, and its cores stay white: a blow
//! reads as its striker's at a glance, and as a line of light before that. Presentation only: the simulation has no
//! element, and nothing here reaches it.

use sapphire_cues::Side;
use sapphire_gameplay::replay::PLAYERS;
use sapphire_gameplay::{ActorId, Faction, Simulation};
use sapphire_math::Vec3;
use sapphire_math::color::srgb_to_linear;

use crate::arena::StagedKind;
use crate::playable::PartyKinds;

/// Each kind's element by the key of its name, in display (sRGB) values, as a HUD's colours are written. The
/// heroine's is the HUD's own (`HudColors::element`), and the foes' stay warm or violet, so no foe's blow reads as the
/// player's. Distances between the player's and a warrior's hold under each dichromacy as well (a test here). A boss
/// a zone reaches is content, and no code names it (`bosses_are_content`): a boss the table doesn't name, as its
/// document says (`StagedKind::boss`), takes [`BOSS`].
pub(crate) const ELEMENTS: [(&str, [u8; 3]); 7] = [
    // The party: a clear blue, a violet rose and a spring green.
    (HEROINE, [112, 214, 255]),
    ("character-name-aster", [226, 120, 255]),
    ("character-name-wren", [140, 245, 160]),
    // The foes: embers, a deeper red for their captain and gold lances.
    (WARRIOR, [255, 124, 56]),
    ("boss-captain", [255, 88, 64]),
    ("enemy-lancer", [255, 196, 88]),
    ("enemy-ember-lancer", [255, 104, 36]),
];

/// The element of a boss the table doesn't name: a bell violet, apart from the warriors' warm ones and the player's.
const BOSS: [u8; 3] = [168, 112, 255];

/// The kind a player is when nothing names one, and the kind a foe is.
const HEROINE: &str = "character-name-wanderer";
const WARRIOR: &str = "enemy-warrior";

/// What a fight knows of its fighters' kinds, to look their elements up by: the kinds of enemy its stage stands by
/// and its party's. Neither, as on one character's stage, gives each side its own.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Elements<'a> {
    pub(crate) kinds: &'a [StagedKind],
    pub(crate) party: Option<&'a PartyKinds>,
    pub(crate) player: Option<(ActorId, &'a str)>,
}

impl Elements<'_> {
    /// The linear colour `actor`'s effects are tinted by: its kind's element, or for a kind the table doesn't name,
    /// its side's, the heroine's for a player (and for one of a fight with no sides) and the warrior's for a foe.
    /// White for an actor that's gone. Allocates nothing.
    pub(crate) fn tint(&self, sim: &Simulation, actor: ActorId) -> Vec3 {
        if let Some(slot) = sim.party().slots().position(|slot| slot.actor == actor) {
            let member = self.party.and_then(|party| party.slots().get(slot)?.as_ref());
            return of_kind(member.and_then(|member| member.name.as_deref()), false, HEROINE);
        }
        let Some(view) = sim.actor(actor) else { return Vec3::ONE };
        if is_ours(view.fighter.faction()) {
            let name = self.player.filter(|(player, _)| *player == actor).map(|(_, name)| name);
            return of_kind(name, false, HEROINE);
        }
        let kind = self.kinds.iter().find(|kind| Some(kind.set) == view.moves.set);
        of_kind(kind.map(|kind| kind.name.as_str()), kind.is_some_and(|kind| kind.boss), WARRIOR)
    }

    /// Whose side `actor` is on, which chooses among a cue's rows (M6 W27, [`sapphire_cues::Side`]): none in a fight
    /// with no sides, where nobody's is the player's to take a blow for.
    pub(crate) fn side(sim: &Simulation, actor: ActorId) -> Option<Side> {
        let faction = sim.actor(actor)?.fighter.faction();
        match faction == Faction::NONE {
            true => None,
            false => Some(if is_ours(faction) { Side::Ours } else { Side::Theirs }),
        }
    }

    /// Whether `actor` is on the player's side, a party's member on the field or off it among them.
    pub(crate) fn ours(sim: &Simulation, actor: ActorId) -> bool {
        sim.actor(actor).is_some_and(|view| is_ours(view.fighter.faction()))
    }
}

/// Whether a side is the player's: theirs, or none, in a fight with no sides.
fn is_ours(side: Faction) -> bool {
    [PLAYERS, Faction::NONE].contains(&side)
}

/// The element of the kind called `name`, or where the table has none, [`BOSS`] for a `boss` or else `side`'s.
fn of_kind(name: Option<&str>, boss: bool, side: &str) -> Vec3 {
    let find = |name: &str| ELEMENTS.iter().find(|(kind, _)| *kind == name).map(|&(_, color)| linear(color));
    let named = name.and_then(find);
    named.or_else(|| boss.then(|| linear(BOSS))).or_else(|| find(side)).unwrap_or(Vec3::ONE)
}

/// A display colour as the effects' linear one.
fn linear(color: [u8; 3]) -> Vec3 {
    Vec3::from(color.map(|channel| srgb_to_linear(f32::from(channel) / 255.0)))
}

#[cfg(test)]
mod tests {
    use sapphire_look::color_vision::{APART, Dichromacy, distance};
    use sapphire_ui::hud::HudDesign;

    use super::*;

    #[test]
    fn a_solo_player_keeps_their_party_element_without_recolouring_allies() {
        use sapphire_gameplay::ActorSpawn;
        use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

        let scenario = find_scenario(&SCENARIOS, "party-three-kinds").unwrap();
        let (sim, _) = scenario.start(scenario.config).unwrap();
        let party = crate::playable::party_of_scenario(scenario.name).unwrap().unwrap();
        let wren = sim.party().slots().nth(2).unwrap().actor;
        let expected = Elements { party: Some(&party), ..Elements::default() }.tint(&sim, wren);
        assert_eq!(expected, linear([140, 245, 160]));

        let mut solo = Simulation::new(scenario.config);
        let spawn = || ActorSpawn { faction: PLAYERS, ..ActorSpawn::default() };
        let player = solo.spawn(spawn()).unwrap();
        let ally = solo.spawn(spawn()).unwrap();
        let elements = Elements { player: Some((player, "character-name-wren")), ..Elements::default() };
        assert_eq!(elements.tint(&solo, player), expected);
        assert_eq!(elements.tint(&solo, ally), of_kind(None, false, HEROINE));
        assert_eq!(Elements::default().tint(&solo, player), of_kind(None, false, HEROINE));
    }

    /// The heroine's element is the one her HUD shows, and the table names each kind once, in colours a blow can
    /// glow in.
    #[test]
    fn the_players_element_is_the_huds() {
        let [r, g, b, _] = HudDesign::shipped().look.element;
        assert_eq!(of_kind(None, false, HEROINE), linear([r, g, b]));
        for (place, (name, color)) in ELEMENTS.iter().enumerate() {
            assert!(ELEMENTS[..place].iter().all(|(other, _)| other != name), "{name} twice");
            assert!(color.contains(&255) || color.iter().any(|&channel| channel > 200), "{name}: {color:?}");
            assert_eq!(of_kind(Some(name), false, WARRIOR), linear(*color));
        }
        assert_eq!(
            of_kind(Some("enemy-nobody"), false, WARRIOR),
            of_kind(None, false, WARRIOR),
            "its side's"
        );
        assert_eq!(
            of_kind(Some("enemy-nobody"), true, WARRIOR),
            linear(BOSS),
            "a boss the table doesn't name"
        );
        assert_eq!(of_kind(Some("boss-captain"), true, WARRIOR), linear([255, 88, 64]), "a boss it names");
    }

    /// Two fighters' trails and blows share a shape, told apart by whose they are: their colours stay apart under
    /// each dichromacy as well (M4 A5), the player's against a warrior's.
    #[test]
    fn the_players_and_a_warriors_elements_stay_apart_by_colour() {
        let (player, warrior) = (of_kind(None, false, HEROINE), of_kind(None, false, WARRIOR));
        for dichromacy in Dichromacy::ALL {
            let seen = distance(dichromacy.simulate(player), dichromacy.simulate(warrior));
            assert!(seen >= APART, "under {}: {seen}", dichromacy.name());
        }
    }
}
