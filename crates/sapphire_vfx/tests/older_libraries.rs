//! Every library an older schema wrote simulates under this build as it did under its own (M6 N11, exit test 14's
//! "every v4 library read under v5 simulates bit-identically over 600 steps"): the fixtures each version wrote,
//! read under schema 5, played for 600 steps on every tier's row, every value of every frame hashed to the bit.
//!
//! The pinned digests are one per platform CI tests, not one per architecture as the simulation's checksums are (spec
//! §9's gate 2): the frames' floats pass through the platform's math library (`exp`, `powf`, `sin`, `cos`), whose last
//! place differs between Apple's, glibc's and the MSVC runtime's. Line 43's CI showed it: Linux and Windows on x86-64
//! differ on every version, and glibc meets Apple's on versions 2 to 4 but not 1.
//!
//! - **macOS on aarch64's** were taken by this file's own code against `sapphire_vfx` as it stood the commit before
//!   schema 5 (`58c5ec03f`, where version 4 was this crate's own), on an Apple M5, and reached again by this build: so
//!   a change that moves what an older library simulates fails here, and an effect of schema 5's (forces, events,
//!   strips, stateless, mesh particles, sheets, stepped timing, banded light) has to leave a library that names none
//!   of them as it was.
//! - **Linux's and Windows' on x86-64** are this build's own, read from CI's test runs (not taken at `58c5ec03f`):
//!   they hold every later change on those platforms to what this build drew, and the macOS pins hold the bridge to
//!   version 4. A platform with no pin fails, printing what it computed.
//!
//! Only the frame's fields version 4 drew are hashed, the same in both builds; what 5 added to a frame stays at its
//! default for such a library, which the crate's own tests hold.

use glam::Vec3;
use sapphire_look::VfxFrame;
use sapphire_vfx::{EffectLibrary, OwnerId, OwnerSteps, Placement, VfxBudget, VfxWorld};

/// The libraries each older version wrote, read under this build, and their digests over every tier on each platform.
const OLDER: [(u32, &str, Pins); 4] = [
    (
        1,
        include_str!("../testdata/v1.effects.ron"),
        Pins {
            macos_aarch64: 0x25f5_dea2_26b7_c77b,
            linux_x86_64: 0x81fe_3415_b370_9213,
            windows_x86_64: 0xbe32_cdd3_353f_ce3f,
        },
    ),
    (
        2,
        include_str!("../testdata/v2.effects.ron"),
        Pins {
            macos_aarch64: 0xf881_e18b_8f8c_830b,
            linux_x86_64: 0xf881_e18b_8f8c_830b,
            windows_x86_64: 0x745d_464e_fcdf_8c1b,
        },
    ),
    (
        3,
        include_str!("../testdata/v3.effects.ron"),
        Pins {
            macos_aarch64: 0xc547_3f1d_cf5a_2fef,
            linux_x86_64: 0xc547_3f1d_cf5a_2fef,
            windows_x86_64: 0xef2d_dd00_e9ae_6337,
        },
    ),
    (
        4,
        include_str!("../testdata/v4.effects.ron"),
        Pins {
            macos_aarch64: 0x1a75_268a_72df_3b86,
            linux_x86_64: 0x1a75_268a_72df_3b86,
            windows_x86_64: 0x8917_493f_cadf_ddf2,
        },
    ),
];

/// A row of [`OLDER`]'s digests, one for each platform CI tests. A 64-bit Arm Android phone draws Linux's: its math
/// library rounds every value here as glibc does, where Apple's and Windows' part from it in a last digit.
struct Pins {
    macos_aarch64: u64,
    linux_x86_64: u64,
    windows_x86_64: u64,
}

impl Pins {
    /// The pin for the platform this build runs on: `None` on one CI doesn't test.
    fn here(&self) -> Option<u64> {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", "aarch64") => Some(self.macos_aarch64),
            ("linux", "x86_64") | ("android", "aarch64") => Some(self.linux_x86_64),
            ("windows", "x86_64") => Some(self.windows_x86_64),
            _ => None,
        }
    }
}

/// Each tier's row, as the fight's world plays them.
const BUDGETS: [VfxBudget; 4] =
    [VfxBudget::DESKTOP_HIGH, VfxBudget::DESKTOP_LOW, VfxBudget::MOBILE_HIGH, VfxBudget::MOBILE_LOW];

const TICK: f32 = 1.0 / 60.0;
const STEPS: u32 = 600;
/// How often every effect is spawned again, so a burst plays several times over the steps.
const RESPAWN: u32 = 100;

/// FNV-1a over 32-bit words: no dependency, the same on every machine.
struct Digest(u64);

impl Digest {
    fn word(&mut self, word: u32) {
        for byte in word.to_le_bytes() {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn floats(&mut self, values: &[f32]) {
        for value in values {
            self.word(value.to_bits());
        }
    }

    /// Every value of `frame` that version 4 drew, in order.
    fn frame(&mut self, frame: &VfxFrame) {
        self.word(frame.sprites.len() as u32);
        for sprite in &frame.sprites {
            self.floats(&sprite.position.to_array());
            self.floats(&sprite.axis.to_array());
            self.floats(&[sprite.rotation, sprite.half_width, sprite.half_length]);
            self.floats(&sprite.color.to_array());
            self.floats(&[sprite.alpha, sprite.additive, sprite.soft]);
        }
        self.word(frame.ribbon_points.len() as u32);
        for point in &frame.ribbon_points {
            self.floats(&point.base.to_array());
            self.floats(&point.tip.to_array());
            self.floats(&point.color.to_array());
            self.floats(&point.core.to_array());
            self.floats(&[point.alpha, point.core_position, point.core_half_width, point.glow_reach]);
            self.floats(&[point.additive, point.soft]);
            self.word(u32::from(point.ends));
        }
        self.word(frame.meshes.len() as u32);
        for mesh in &frame.meshes {
            self.floats(&mesh.position.to_array());
            self.floats(&mesh.rotation.to_array());
            self.floats(&mesh.scale.to_array());
            self.floats(&mesh.color.to_array());
            self.floats(&[mesh.alpha, mesh.additive, mesh.soft]);
            self.floats(&mesh.tiling.to_array());
            self.floats(&mesh.scroll.to_array());
        }
        self.word(frame.decals.len() as u32);
        for decal in &frame.decals {
            self.floats(&decal.position.to_array());
            self.floats(&decal.rotation.to_array());
            self.floats(&decal.color.to_array());
            self.floats(&[decal.alpha, decal.fill, decal.outline, decal.body, decal.noise]);
        }
        self.word(frame.distortions.len() as u32);
        for distortion in &frame.distortions {
            self.floats(&distortion.mesh.position.to_array());
            self.floats(&distortion.mesh.rotation.to_array());
            self.floats(&distortion.mesh.scale.to_array());
            self.floats(&[distortion.strength]);
        }
        self.word(frame.stats.particles);
    }
}

/// `library` played on every tier: each effect spawned a metre apart every [`RESPAWN`] steps, a trail's blade
/// swung each step, every frame written half a step back, hashed.
fn digest(library: &EffectLibrary) -> u64 {
    let mut digest = Digest(0xcbf2_9ce4_8422_2325);
    let names: Vec<String> = library.names().map(str::to_owned).collect();
    let mut frame = VfxFrame::default();
    for budget in BUDGETS {
        let mut world = VfxWorld::new(library.clone(), budget, 23);
        let mut handles = Vec::new();
        for step in 0..STEPS {
            if step % RESPAWN == 0 {
                handles.clear();
                for (index, name) in names.iter().enumerate() {
                    let id = library.find(name).expect("named");
                    let at = Placement::at(Vec3::new(index as f32, 0.0, -2.0));
                    let trail = library.effect(id).expect("an effect").trail.is_some();
                    if let Some(handle) = world.spawn(id, OwnerId::WORLD, at) {
                        handles.push((handle, trail, index as f32));
                    }
                }
            }
            let swing = (step % RESPAWN) as f32 * 0.05;
            for &(handle, trail, x) in &handles {
                if trail {
                    let base = Vec3::new(x, 1.0, -2.0);
                    let tip = base + Vec3::new(swing.cos(), swing.sin(), 0.0);
                    world.sample_trail(handle, base, tip, 0.0);
                }
            }
            world.advance(&OwnerSteps { world: TICK, owners: &[] });
            world.write_frame(&mut frame, 0.5);
            digest.frame(&frame);
        }
    }
    digest.0
}

#[test]
fn every_older_library_simulates_as_its_own_version_did_over_600_steps() {
    let platform = format!("{} on {}", std::env::consts::OS, std::env::consts::ARCH);
    let (mut moved, mut unpinned) = (Vec::new(), Vec::new());
    for (version, text, pins) in OLDER {
        let library =
            EffectLibrary::from_ron(text).unwrap_or_else(|error| panic!("version {version}: {error}"));
        let digest = digest(&library);
        match pins.here() {
            Some(pin) if pin != digest => {
                moved.push(format!("version {version}: {digest:#018x}, pinned {pin:#018x}"));
            }
            Some(_) => {}
            None => unpinned.push(format!("version {version}: {digest:#018x}")),
        }
    }
    assert!(moved.is_empty(), "an older library simulates otherwise on {platform}: {moved:?}");
    assert!(
        unpinned.is_empty(),
        "no digests are pinned for {platform}: it computed {unpinned:?}. Pin them in a column of OLDER's for this \
         platform (crates/sapphire_vfx/tests/older_libraries.rs)"
    );
}
