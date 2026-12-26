//! Air on the springs (M6 Y3): each chain leans into the air at the character by its wind response.
//!
//! The air is the frame's wind field sampled once a character, at the middle of its body
//! ([`SpringFrame::wind`](super::SpringFrame::wind)), in the world and in the wind's units (1 is the breeze
//! foliage's responses are authored at; a gale is a few). A chain's response is how hard that air pushes its
//! tails: inside the springs' sub-steps, beside stiffness and gravity, `air × response` is one more push, so
//! a response of 1 in air of strength 1 pushes a tail as hard as a gravity power of 1 pulls it. The springs'
//! drag, limits, colliders, floor and cloth have their say after it, as they do over gravity.
//!
//! A response of 0, every chain's unless a motion document names it, adds nothing, and a calm frame adds
//! nothing either: the push is skipped, not added as zero, so a calm frame steps to the same bits as springs
//! did before the wind. Air that changes wakes resting springs, so a still character's hair stirs in a gust;
//! air that holds lets them come to rest leaning into it.

use sapphire_assets::rig::ArchivedCharacterRig;

use super::SpringBones;

/// The most a chain's wind response may be: the cooked motion's.
pub const MAX_WIND_RESPONSE: f32 = sapphire_assets::motion::MAX_WIND_RESPONSE;

/// Chains of a rig that lean into the air by one response: the hair, a skirt's panels, a coat's tails.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindResponse {
    /// The rig's spring chains by name. A name the rig gives several chains (a VRM's twelve `Hair`
    /// chains) names every one of them, since a response, unlike a sheet, has no order to keep.
    pub chains: Vec<String>,
    /// How hard the air pushes their tails, 0 to [`MAX_WIND_RESPONSE`]: see the `wind` module's docs.
    pub response: f32,
}

/// Why chains' wind responses can't be taken from a rig.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum WindError {
    #[error("the rig has no spring chain named {0:?}")]
    UnknownChain(String),
    #[error("spring chain {0:?} is given a wind response twice")]
    RepeatedChain(String),
    #[error("a wind response is {0}, where it must be 0 to {MAX_WIND_RESPONSE}")]
    BadResponse(f32),
}

impl SpringBones {
    /// Leans `rig`'s chains into the air by `responses` from now on, every chain they don't name by 0, as
    /// none does for an empty list: see the `wind` module's docs. `rig` is the one these springs were made
    /// from. An error leaves every chain at 0. Allocates nothing past the first call; updating doesn't.
    pub fn set_wind(
        &mut self,
        rig: &ArchivedCharacterRig,
        responses: &[WindResponse],
    ) -> Result<(), WindError> {
        if let Err(error) = Self::validate_wind(rig, responses) {
            if self.wind_chains > 0 {
                self.wake();
            }
            self.wind_responses.fill(0.0);
            self.wind_chains = 0;
            return Err(error);
        }
        let mut changed = false;
        self.wind_chains = 0;
        for (chain, spring) in rig.springs.iter().enumerate() {
            let response = responses
                .iter()
                .find(|entry| entry.chains.iter().any(|name| name == spring.name.as_str()))
                .map_or(0.0, |entry| entry.response);
            let mut leans = false;
            for joint in spring.joints.iter() {
                let joint = joint.joint.to_native();
                // A joint in two chains leans by the one it swings for.
                if let Ok(swing) = self.swings.binary_search_by_key(&joint, |swing| swing.joint)
                    && usize::from(self.swings[swing].chain) == chain
                {
                    changed |= self.wind_responses[swing] != response;
                    self.wind_responses[swing] = response;
                    leans |= response > 0.0;
                }
            }
            self.wind_chains += u32::from(leans);
        }
        if changed {
            self.wake();
        }
        Ok(())
    }

    fn validate_wind(rig: &ArchivedCharacterRig, responses: &[WindResponse]) -> Result<(), WindError> {
        for (index, entry) in responses.iter().enumerate() {
            // Written so a NaN fails.
            if !(0.0..=MAX_WIND_RESPONSE).contains(&entry.response) {
                return Err(WindError::BadResponse(entry.response));
            }
            for (at, name) in entry.chains.iter().enumerate() {
                let named_before = responses[..index]
                    .iter()
                    .flat_map(|earlier| &earlier.chains)
                    .chain(&entry.chains[..at])
                    .any(|earlier| earlier == name);
                if named_before {
                    return Err(WindError::RepeatedChain(name.clone()));
                }
                if !rig.springs.iter().any(|spring| spring.name.as_str() == name) {
                    return Err(WindError::UnknownChain(name.clone()));
                }
            }
        }
        Ok(())
    }

    /// How many of its chains lean into the air: those with a response above 0.
    #[must_use]
    pub fn wind_chains(&self) -> u32 {
        self.wind_chains
    }
}
