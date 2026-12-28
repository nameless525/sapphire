//! D19 sparse 16² masks in occupied shelves. Validate the full atlas after each case.
#![forbid(unsafe_code)]

use m7_transfer_probe::{Gpu, extent, open};
use std::process::ExitCode;
use wgpu::*;

const USAGE: TextureUsages = TextureUsages::TEXTURE_BINDING
    .union(TextureUsages::COPY_DST)
    .union(TextureUsages::COPY_SRC); // Only for the diagnostic readback.
const FORMAT: TextureFormat = TextureFormat::R8Unorm;
const WIDTH: usize = 1024;
const HEIGHT: usize = 512;
const PITCH: usize = COPY_BYTES_PER_ROW_ALIGNMENT as usize;
const SLAB: usize = PITCH * 16;
const LANES: usize = PITCH / 8;
const SHELF_ORIGIN_X: usize = 512;
const SHELF_COLS: usize = 64; // 64 x 8 px = 512 px wide Zone B/C2 shelf

/// Legal WebGPU `copy_buffer_to_texture` upload band (`bytes_per_row % 256 == 0`).
/// Replaces the retired `@compute` `texture_storage_2d<r32uint, write>` scatter path
/// (forbidden by D19:63,305 `0` UI compute passes and `m7-capacity:871,889` single ML/MH
/// compute PSO `L6_SKINNING`, and incompatible with linear `R8Unorm` sampling).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BumpShelfBand {
    src_offset: u64,
    bytes_per_row: u32,
    dst_x: u32,
    dst_y: u32,
    width: u32,
    height: u32,
}

/// Generational Bump-Shelf staging helper:
/// Coalesces newly allocated `8x16` glyphs along contiguous unoccupied shelf spans into
/// legal `256 B`-aligned `copy_buffer_to_texture` bands (`0` compute PSOs, `0`
/// `RENDER_ATTACHMENT`, `0` `STORAGE_BINDING`, `0 B` CPU shadow atlas!).
/// Strictly refuses to merge across ANY occupied slot (`occupied[slot] == true`) so
/// live neighbor glyphs are NEVER overwritten.
fn pack_bump_shelf_bands(slots: &[usize], occupied: &[bool]) -> (Vec<u8>, Vec<BumpShelfBand>) {
    assert!(!slots.is_empty());
    let mut ordered: Vec<(usize, usize)> = slots.iter().copied().enumerate().collect();
    ordered.sort_unstable_by_key(|&(_, slot)| slot);

    // Group contiguous glyph runs per shelf row; never bridge an occupied gap!
    let mut row_runs: Vec<(usize, usize, usize, Vec<usize>)> = Vec::new(); // (shelf_row, start_col, len_cols, glyph_ids)
    for &(glyph_idx, slot) in &ordered {
        assert!(!occupied[slot], "refusing to overwrite occupied glyph slot {slot}");
        let row = slot / SHELF_COLS;
        let col = slot % SHELF_COLS;
        if let Some(last) = row_runs.last_mut()
            && last.0 == row
            && last.1 + last.2 == col
        {
            last.2 += 1;
            last.3.push(glyph_idx);
        } else {
            row_runs.push((row, col, 1, vec![glyph_idx]));
        }
    }

    // Vertically coalesce adjacent full/identical-span shelf rows (same start_col & width)
    // into minimal 2D `copy_buffer_to_texture` bands (e.g. 512 fresh glyphs -> 1 band!).
    let mut staging = Vec::new();
    let mut bands = Vec::new();
    let mut idx = 0usize;
    while idx < row_runs.len() {
        let (start_row, start_col, col_count, _) = row_runs[idx];
        let mut end_idx = idx + 1;
        while end_idx < row_runs.len()
            && row_runs[end_idx].0 == start_row + (end_idx - idx)
            && row_runs[end_idx].1 == start_col
            && row_runs[end_idx].2 == col_count
        {
            end_idx += 1;
        }
        let width = col_count * 8;
        let pitch = width.next_multiple_of(PITCH);
        let row_bands = end_idx - idx;
        let height = row_bands * 16;
        let src_offset = staging.len() as u64;
        staging.resize(staging.len() + pitch * height, 0xfe);

        for (r_off, run) in row_runs[idx..end_idx].iter().enumerate() {
            for (c_off, &glyph_idx) in run.3.iter().enumerate() {
                let pixels = glyph(glyph_idx);
                for (py, src_row) in pixels.as_chunks::<8>().0.iter().enumerate() {
                    let dst_off = src_offset as usize + (r_off * 16 + py) * pitch + c_off * 8;
                    staging[dst_off..dst_off + 8].copy_from_slice(src_row);
                }
            }
        }
        debug_assert_eq!(pitch % PITCH, 0);
        bands.push(BumpShelfBand {
            src_offset,
            bytes_per_row: pitch as u32,
            dst_x: (SHELF_ORIGIN_X + start_col * 8) as u32,
            dst_y: (start_row * 16) as u32,
            width: width as u32,
            height: height as u32,
        });
        idx = end_idx;
    }
    (staging, bands)
}

fn check_bump_shelf_bands(gpu: &Gpu, count: usize) {
    use wgpu::util::DeviceExt;
    assert!((1..=512).contains(&count));
    let slots: Vec<usize> = (0..count).collect();
    let occupied = vec![false; 2048];
    let (staging_bytes, bands) = pack_bump_shelf_bands(&slots, &occupied);

    let size = extent(WIDTH as u32, HEIGHT as u32, 1);
    let atlas = gpu.texture(size, FORMAT, 1, USAGE);
    let mut expected = vec![0xcd; WIDTH * HEIGHT];
    gpu.queue.write_texture(
        atlas.as_image_copy(),
        &expected,
        TexelCopyBufferLayout {
            bytes_per_row: Some(WIDTH as u32),
            ..Default::default()
        },
        size,
    );
    let staging = gpu.device.create_buffer_init(&util::BufferInitDescriptor {
        label: Some("bump shelf staging"),
        contents: &staging_bytes,
        usage: BufferUsages::COPY_SRC,
    });
    let mut commands = gpu.device.create_command_encoder(&Default::default());
    for band in &bands {
        assert_eq!(band.bytes_per_row as usize % PITCH, 0);
        commands.copy_buffer_to_texture(
            TexelCopyBufferInfo {
                buffer: &staging,
                layout: TexelCopyBufferLayout {
                    offset: band.src_offset,
                    bytes_per_row: Some(band.bytes_per_row),
                    rows_per_image: Some(band.height),
                },
            },
            TexelCopyTextureInfo {
                origin: Origin3d {
                    x: band.dst_x,
                    y: band.dst_y,
                    z: 0,
                },
                ..atlas.as_image_copy()
            },
            extent(band.width, band.height, 1),
        );
    }
    for (n, &slot) in slots.iter().enumerate() {
        let x = SHELF_ORIGIN_X + (slot % SHELF_COLS) * 8;
        let y = (slot / SHELF_COLS) * 16;
        for (row, src) in glyph(n).as_chunks::<8>().0.iter().enumerate() {
            expected[(y + row) * WIDTH + x..][..8].copy_from_slice(src);
        }
    }
    let check = gpu.readback(&mut commands, &atlas, 0, expected);
    let verified = gpu.verify(commands, &[check]);
    println!(
        "bump_shelf copies={} glyphs={count} written={} staged={} verified={verified}",
        bands.len(),
        count * 128,
        staging_bytes.len()
    );
}

fn glyph(n: usize) -> [u8; 128] {
    let mut seed = 151 * (1 + n as u64);
    std::array::from_fn(|_| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 56) as u8
    })
}

fn check(gpu: &Gpu, count: usize, lanes: usize, expected_bytes: usize) {
    assert!((1..=512).contains(&count) && matches!(lanes, 1 | LANES));
    let reserved = count.div_ceil(lanes) * SLAB;
    assert_eq!(reserved, expected_bytes);
    let size = extent(WIDTH as u32, HEIGHT as u32, 1);
    let atlas = gpu.texture(size, FORMAT, 1, USAGE);
    let mut expected = vec![0xcd; WIDTH * HEIGHT];
    // Poison all zones and the occupied gaps outside the measured update.
    gpu.queue.write_texture(
        atlas.as_image_copy(),
        &expected,
        TexelCopyBufferLayout {
            bytes_per_row: Some(WIDTH as u32),
            ..Default::default()
        },
        size,
    );
    let staging = gpu.device.create_buffer(&BufferDescriptor {
        label: Some("sparse mask source"),
        size: reserved as u64,
        usage: BufferUsages::COPY_SRC | BufferUsages::MAP_WRITE,
        mapped_at_creation: true,
    });
    // Each slab has one writer. A lane's row padding can contain another lane.
    let offset = |n: usize| n / lanes * SLAB + n % lanes * 8;
    for group in 0..count.div_ceil(lanes) {
        let start = group * SLAB;
        let mut slab = staging
            .slice(start as u64..(start + SLAB) as u64)
            .get_mapped_range_mut()
            .expect("map source slab");
        slab.copy_from_slice(&[0xfe; SLAB]);
        for n in group * lanes..count.min((group + 1) * lanes) {
            let base = offset(n) - start;
            assert!(base + 15 * PITCH + 8 <= SLAB);
            for (row, src) in glyph(n).as_chunks::<8>().0.iter().enumerate() {
                let at = base + row * PITCH;
                slab.slice(at..at + 8).copy_from_slice(src);
            }
        }
    }
    staging.unmap();

    let mut commands = gpu.device.create_command_encoder(&Default::default());
    for n in 0..count {
        commands.copy_buffer_to_texture(
            TexelCopyBufferInfo {
                buffer: &staging,
                layout: TexelCopyBufferLayout {
                    offset: offset(n) as u64,
                    bytes_per_row: Some(PITCH as u32),
                    rows_per_image: Some(16),
                },
            },
            TexelCopyTextureInfo {
                origin: Origin3d {
                    x: 512 + (n as u32 % 32) * 16,
                    y: (n as u32 / 32) * 16,
                    z: 0,
                },
                ..atlas.as_image_copy()
            },
            extent(8, 16, 1),
        );
    }
    // Model the destination from the shelf's 64 packed cells per row.
    for slot in (0..1024).step_by(2).take(count) {
        let x = 512 + slot % 64 * 8;
        let y = slot / 64 * 16;
        for (row, src) in glyph(slot / 2).as_chunks::<8>().0.iter().enumerate() {
            expected[(y + row) * WIDTH + x..][..8].copy_from_slice(src);
        }
    }
    let check = gpu.readback(&mut commands, &atlas, 0, expected);
    let verified = gpu.verify(commands, &[check]);
    println!(
        "sparse lanes={lanes} copies={count} written={} staged={reserved} verified={verified}",
        count * 128
    );
}

fn main() -> ExitCode {
    let gpu = match open(Features::empty(), &[(FORMAT, USAGE)]) {
        Ok(gpu) => gpu,
        Err(skip) => return skip,
    };
    for (count, reserved) in [(1, 4096), (31, 4096), (32, 4096), (33, 8192)] {
        check(&gpu, count, LANES, reserved);
    }
    check(&gpu, 512, 1, 2_097_152);
    check(&gpu, 512, LANES, 65_536);
    check_bump_shelf_bands(&gpu, 512);
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply_bands(atlas: &mut [u8], staging: &[u8], bands: &[BumpShelfBand]) {
        for band in bands {
            assert_eq!(band.bytes_per_row as usize % PITCH, 0, "WebGPU mandates 256 B row pitch");
            for py in 0..band.height as usize {
                let src = band.src_offset as usize + py * band.bytes_per_row as usize;
                let dst = (band.dst_y as usize + py) * WIDTH + band.dst_x as usize;
                atlas[dst..dst + band.width as usize]
                    .copy_from_slice(&staging[src..src + band.width as usize]);
            }
        }
    }

    #[test]
    fn bump_shelf_staging_legal_256b_alignment_and_parity() {
        let count = 512usize;
        let slots: Vec<usize> = (0..count).collect();
        let occupied = vec![false; 2048];
        let (staging, bands) = pack_bump_shelf_bands(&slots, &occupied);

        // 512 contiguous bump-allocated glyphs pack into 1 legal 256 B-aligned copy_buffer_to_texture
        // (512 -> 1 = -99.80% copies, 2,097,152 -> 65,536 B = -96.875% staging, 0 compute PSOs!).
        assert!((1..=4).contains(&bands.len()));
        assert_eq!(bands.len(), 1);
        assert_eq!(staging.len(), 65_536);
        assert!(bands.iter().all(|b| b.bytes_per_row as usize % PITCH == 0));

        let mut expected = vec![0xcd; WIDTH * HEIGHT];
        for (n, &slot) in slots.iter().enumerate() {
            let x = SHELF_ORIGIN_X + (slot % SHELF_COLS) * 8;
            let y = (slot / SHELF_COLS) * 16;
            for (row, src) in glyph(n).as_chunks::<8>().0.iter().enumerate() {
                expected[(y + row) * WIDTH + x..][..8].copy_from_slice(src);
            }
        }
        let mut actual = vec![0xcd; WIDTH * HEIGHT];
        apply_bands(&mut actual, &staging, &bands);
        assert_eq!(actual, expected);
    }

    #[test]
    fn bump_shelf_occupied_gap_guard_prevents_live_glyph_clobber() {
        // Alternating occupied slots (odd slots hold live glyphs poisoned with 0xcd):
        // bump-shelf helper MUST NEVER merge across occupied gaps or clobber live glyphs!
        let mut occupied = vec![false; 2048];
        for s in (1..128).step_by(2) {
            occupied[s] = true;
        }
        let even_slots: Vec<usize> = (0..128).step_by(2).collect();
        let (staging, bands) = pack_bump_shelf_bands(&even_slots, &occupied);
        assert_eq!(bands.len(), even_slots.len(), "must never merge across occupied slots");
        assert!(bands.iter().all(|b| b.bytes_per_row as usize % PITCH == 0));

        let mut atlas = vec![0xcd; WIDTH * HEIGHT];
        apply_bands(&mut atlas, &staging, &bands);
        for s in (1..128).step_by(2) {
            let x = SHELF_ORIGIN_X + (s % SHELF_COLS) * 8;
            let y = (s / SHELF_COLS) * 16;
            for row in 0..16 {
                assert!(
                    atlas[(y + row) * WIDTH + x..][..8].iter().all(|&b| b == 0xcd),
                    "live occupied glyph at slot {s} was clobbered!"
                );
            }
        }
    }
}
