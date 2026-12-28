//! Pair-level capacity control. A private directory is prepared against
//! immutable openings before a single reserved payload byte is written.
//! This is a test image, not a storage format or an engine allocator.

use super::transport::{visit, Frozen, Mask, Mode, Plane};

type Tile = [i8; 64];
type Directory = [[u16; 2]; 16];

// The high word carries channel, tile and state for synthetic realm slot 0.
// State 3 here indexes a bounded private patch, never a live spill slot.
fn entry(channel: usize, tile: usize, state: u16, index: u16) -> [u16; 2] {
    [
        (channel as u16) << 10 | (tile as u16) << 6 | state << 4,
        index,
    ]
}

fn index(tile: usize, local: usize) -> usize {
    tile / 4 * 256 + tile % 4 * 8 + local / 8 * 32 + local % 8
}

struct View<'a> {
    directory: &'a Directory,
    resident: &'a [Tile],
    patch: &'a [Tile],
}

impl Frozen for View<'_> {
    fn sample(&self, i: usize) -> i8 {
        let [key, value] = self.directory[i / 256 * 4 + i / 8 % 4];
        let k = i / 32 % 8 * 8 + i % 8;
        match (key >> 4) & 3 {
            0 => 0,
            1 => value as i8,
            2 => self.resident[value as usize][k],
            _ => self.patch[value as usize][k],
        }
    }
    fn copy_to(&self, stage: &mut Plane) {
        for (i, v) in stage.iter_mut().enumerate() {
            *v = self.sample(i);
        }
    }
}

fn reserve(
    old: &[View; 2],
    stage: &[Plane; 2],
    patch: &mut [Tile],
) -> Result<([Directory; 2], usize), usize> {
    // Opening directories have no private patch. Both must remain readable.
    let mut next = [*old[0].directory, *old[1].directory];
    let mut required = 0;
    for p in 0..2 {
        for t in 0..16 {
            assert_ne!(next[p][t][0] >> 4 & 3, 3);
            let cells = &stage[p];
            if (0..64).all(|k| cells[index(t, k)] == old[p].sample(index(t, k))) {
                continue;
            }
            let q = cells[index(t, 0)];
            if (1..64).all(|k| cells[index(t, k)] == q) {
                next[p][t] = entry(p, t, u16::from(q != 0), q as u8 as u16);
            } else {
                next[p][t] = entry(p, t, 3, required as u16);
                required += 1;
            }
        }
    }
    if required > patch.len() {
        return Err(required);
    }
    for p in 0..2 {
        for (t, &[key, offset]) in next[p].iter().enumerate() {
            if key >> 4 & 3 == 3 {
                for k in 0..64 {
                    patch[offset as usize][k] = stage[p][index(t, k)];
                }
            }
        }
    }
    Ok((next, required))
}

#[test]
fn pair_preflight_holds_the_old_generation() {
    assert_eq!(std::mem::size_of::<[Plane; 2]>(), 2048);
    assert_eq!(std::mem::size_of::<[Directory; 2]>(), 128);
    // Mixed opening, including a noncontiguous resident order.
    let resident: [Tile; 16] = std::array::from_fn(|t| {
        let mut cells = [0; 64];
        cells[7] = 60 + t as i8;
        cells[63] = -127;
        cells
    });
    let left = std::array::from_fn(|t| entry(0, t, 2, 15 - t as u16));
    let right = std::array::from_fn(|t| entry(1, t, 1, 12));
    let old = [
        View {
            directory: &left,
            resident: &resident,
            patch: &[],
        },
        View {
            directory: &right,
            resident: &[],
            patch: &[],
        },
    ];
    let mut pair = [[0; 1024]; 2];
    let flow = [[64, 64]; 256];
    visit(Mode::Axial, &old[0], &mut pair[0], &flow, Mask::FULL, &[]);
    assert_eq!(
        visit(Mode::Axial, &old[1], &mut pair[1], &flow, Mask::FULL, &[]),
        Mask::EMPTY
    );
    let dense = std::array::from_fn(|i| old[0].sample(i));
    assert_eq!(pair[0], super::reference(&dense, &flow));
    let mut patch = [[-99; 64]; 32];
    assert_eq!(reserve(&old, &pair, &mut patch[..8]), Err(16));
    assert_eq!(patch, [[-99; 64]; 32]);

    // The second channel now needs every tile too. Neither channel leaks
    // a reservation, even when refusal is due only to the last tile.
    let mut striped = [[0; 2]; 256];
    for k in (0..256).step_by(2) {
        striped[k] = [64, 0];
    }
    visit(
        Mode::Axial,
        &old[1],
        &mut pair[1],
        &striped,
        Mask::FULL,
        &[],
    );
    assert_eq!(pair[1], super::reference(&[12; 1024], &striped));
    assert_eq!(reserve(&old, &pair, &mut patch[..31]), Err(32));
    assert_eq!(patch, [[-99; 64]; 32]);
    let (next, used) = reserve(&old, &pair, &mut patch).unwrap();
    assert_eq!(used, 32);
    for p in 0..2 {
        let pending = View {
            directory: &next[p],
            resident: &resident,
            patch: &patch,
        };
        for i in 0..1024 {
            assert_eq!(pending.sample(i), pair[p][i]);
            assert_eq!(old[p].sample(i), if p == 0 { dense[i] } else { 12 });
        }
    }
    // Release to a new constant, preserve unchanged resident IDs and never
    // borrow an otherwise unreachable slot for a balanced constant tile.
    pair[0] = dense;
    pair[1] = [-90; 1024];
    let (next, used) = reserve(&old, &pair, &mut []).unwrap();
    assert_eq!(used, 0);
    assert_eq!(next[0], left);
    assert_eq!(
        next[1],
        std::array::from_fn(|t| entry(1, t, 1, (-90i8) as u8 as u16))
    );
}
