//! D39 §9.2. Both diagnostics must request identical buffer usages and extents.
#![forbid(unsafe_code)]
use wgpu::BufferUsages as B;

pub mod survey;

pub const STRIP_OFFSET: u64 = (36 + 24 + 80 + 1 + 2 + 8) * 1024;
pub const STRIP_BYTES: u64 = 4 * 1024;
pub const SIGNED_REQUEST: u64 = STRIP_OFFSET + STRIP_BYTES + 2 * 1024 + 2 * 256;

pub fn buffer(d: &wgpu::Device, size: u64, vertex: bool) -> wgpu::Buffer {
    let mut usage = B::STORAGE | B::UNIFORM | B::COPY_SRC | B::COPY_DST;
    if vertex {
        usage |= B::VERTEX;
    }
    d.create_buffer(&wgpu::BufferDescriptor {
        label: Some("crhi"),
        size,
        usage,
        mapped_at_creation: false,
    })
}

pub fn strip_pack() -> bool {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match &args[..] {
        [] => false,
        [flag] if flag == "--strip-pack" => true,
        _ => panic!("expected no arguments or --strip-pack"),
    }
}

pub fn attachment_ids(capture: &str) -> (&'static str, &'static str) {
    match capture {
        "rf1_strip_r11" => ("rf1_strip_depth33", "rf1_strip_pack"),
        "rf1_strip_rgba16" => ("rf1_strip_depth32", "rf1_strip_pack"),
        "rf1_r11" | "rf1_rgba16" => ("rf1_depth", "rf1_pack"),
        _ => panic!("unknown capture {capture}"),
    }
}
