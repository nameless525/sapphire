//! A/B the row-pitch field on tight, single-row Metal copies into the GI pair.
#![forbid(unsafe_code)]

use m7_transfer_probe::{Gpu, aligned_copy_layout, extent, open};
use std::process::ExitCode;
use wgpu::*;

const USAGE: TextureUsages = TextureUsages::COPY_SRC
    .union(TextureUsages::COPY_DST)
    .union(TextureUsages::TEXTURE_BINDING);
const FORMATS: [TextureFormat; 2] = [TextureFormat::Rgb9e5Ufloat, TextureFormat::Rgba8Snorm];

fn word(plane: usize, step: u32, index: u32) -> [u8; 4] {
    let tag = (step << 12) | index;
    if plane == 0 {
        // Shared exponent 15, high bit of the blue mantissa set.
        (0x7c00_0000 | tag).to_le_bytes()
    } else {
        // Three signed-normalized lanes in [0,63], positive visibility.
        [(tag & 63) as u8, ((tag >> 6) & 63) as u8, step as u8, 127]
    }
}

fn run(gpu: &Gpu, pitch: Option<u32>) {
    let size = extent(12, 16, 16);
    let textures = FORMATS.map(|format| gpu.texture(size, format, 1, USAGE));
    let mut commands = gpu.device.create_command_encoder(&Default::default());
    let mut checks = Vec::new();
    let mut expected = [Vec::new(), Vec::new()];
    for (plane, texture) in textures.iter().enumerate() {
        expected[plane] = (0..3072).flat_map(|i| word(plane, 0, i)).collect();
        gpu.queue.write_texture(
            texture.as_image_copy(),
            &expected[plane],
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(48),
                rows_per_image: Some(16),
            },
            size,
        );
        checks.push(gpu.readback(&mut commands, texture, 0, expected[plane].clone()));
    }
    // Physical (u,v,w) = (6*c+y,x,z). Two whole exposed strips followed by
    // a fragmented synthetic climb. Preserve preceding writes in every check.
    for step in 1..=3 {
        let (width, count) = if step == 3 { (1, 192) } else { (6, 16) };
        let mut staging = Vec::new();
        let mut runs = Vec::new();
        for plane in 0..2 {
            for k in 0..count {
                let (x, y, z) = match step {
                    1 => (0, 9, k),
                    2 => (0, k, 9),
                    _ => (4, k % 16, k / 16),
                };
                runs.push((plane, staging.len() as u64, Origin3d { x, y, z }));
                for j in 0..width {
                    staging.extend(word(plane, step, (z * 16 + y) * 12 + x + j));
                }
            }
        }
        assert_eq!(staging.len(), if step == 3 { 1536 } else { 768 });
        let buffer = gpu.upload(&staging);
        for (plane, offset, origin) in runs {
            let layout = match pitch {
                Some(p) => {
                    let base = aligned_copy_layout(offset, width * 4, 1);
                    let aligned_p = p.max(base.bytes_per_row.unwrap());
                    assert_eq!(aligned_p % COPY_BYTES_PER_ROW_ALIGNMENT, 0);
                    TexelCopyBufferLayout {
                        bytes_per_row: Some(aligned_p),
                        ..base
                    }
                }
                None => TexelCopyBufferLayout {
                    offset,
                    bytes_per_row: None,
                    rows_per_image: None,
                },
            };
            commands.copy_buffer_to_texture(
                TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout,
                },
                TexelCopyTextureInfo {
                    origin,
                    ..textures[plane].as_image_copy()
                },
                extent(width, 1, 1),
            );
        }
        for (plane, texture) in textures.iter().enumerate() {
            for (i, bytes) in expected[plane]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .enumerate()
            {
                let (u, v, w) = (i % 12, i / 12 % 16, i / 192);
                if match step {
                    1 => u < 6 && v == 9,
                    2 => u < 6 && w == 9,
                    _ => u == 4 && w < 12,
                } {
                    *bytes = word(plane, step, i as u32);
                }
            }
            checks.push(gpu.readback(&mut commands, texture, 0, expected[plane].clone()));
        }
    }
    let errors = gpu.count_mismatches(commands, &checks);
    println!("GI1 pitch={pitch:?} mismatched texels [initial,X,Z,Y] × [rgb,dir]: {errors:?}");
    assert_eq!(&errors[..2], &[0, 0], "initial pair");
    if pitch.is_some() {
        assert!(errors.iter().all(|&n| n == 0), "explicit pitch");
    } else if errors.iter().any(|&n| n != 0) {
        println!("REJECT omitted pitch on this adapter");
    }
}

fn main() -> ExitCode {
    let adverse = std::env::args().any(|arg| arg == "--adverse-omitted-pitch");
    let gpu = match open(Features::empty(), &FORMATS.map(|format| (format, USAGE))) {
        Ok(gpu) => gpu,
        Err(code) => return code,
    };
    run(&gpu, Some(COPY_BYTES_PER_ROW_ALIGNMENT));
    if adverse {
        run(&gpu, None);
    }
    ExitCode::SUCCESS
}

#[test]
fn mandatory_aligned_pitch_enforced_for_single_row() {
    for (width, expected_pitch) in [(1u32, 256u32), (6, 256), (64, 256), (65, 512)] {
        let layout = aligned_copy_layout(256, width * 4, 1);
        assert_eq!(layout.bytes_per_row, Some(expected_pitch));
        assert_eq!(layout.rows_per_image, Some(1));
        assert_eq!(layout.bytes_per_row.unwrap() % COPY_BYTES_PER_ROW_ALIGNMENT, 0);
    }
}

#[test]
fn canonical_and_distinct_within_each_plane() {
    use std::collections::HashSet;
    let mut rgb = HashSet::new();
    let mut dir = HashSet::new();
    for step in 0..=3 {
        for index in 0..3072 {
            let color = u32::from_le_bytes(word(0, step, index));
            let vector = word(1, step, index);
            assert_eq!(color >> 27, 15);
            assert_ne!(color & (1 << 26), 0);
            assert!(vector[..3].iter().all(|&b| b <= 63));
            assert_eq!(vector[3], 127);
            assert!(rgb.insert(color) && dir.insert(vector));
        }
    }
}
