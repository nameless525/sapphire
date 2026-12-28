#![forbid(unsafe_code)]
mod bloom;
mod volume;

use m7_transfer_probe::{Gpu, extent, open};
use std::process::ExitCode;
use wgpu::*;

const VOLUME_USAGE: TextureUsages = TextureUsages::COPY_SRC
    .union(TextureUsages::COPY_DST)
    .union(TextureUsages::TEXTURE_BINDING);
const BLOOM_USAGE: TextureUsages = TextureUsages::COPY_SRC
    .union(TextureUsages::RENDER_ATTACHMENT)
    .union(TextureUsages::TEXTURE_BINDING);

fn main() -> ExitCode {
    let gpu = match open(
        Features::RG11B10UFLOAT_RENDERABLE,
        &[
            (TextureFormat::Rgb9e5Ufloat, VOLUME_USAGE),
            (TextureFormat::Rgba8Snorm, VOLUME_USAGE),
            (TextureFormat::R8Snorm, VOLUME_USAGE),
            (TextureFormat::Rg11b10Ufloat, BLOOM_USAGE),
        ],
    ) {
        Ok(gpu) => gpu,
        Err(code) => return code,
    };
    volume::run(&gpu);
    bloom::run(&gpu);
    println!("PASS all transfer and view checks");
    ExitCode::SUCCESS
}
