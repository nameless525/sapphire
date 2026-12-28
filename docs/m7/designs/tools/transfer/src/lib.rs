//! Fixed-size, headless copy and mip-view probes. No engine, window or trace.
#![forbid(unsafe_code)]

use std::{
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};
use wgpu::{util::DeviceExt, *};

const TIMEOUT: Duration = Duration::from_secs(10);

struct WatchdogGuard(Arc<AtomicBool>);

impl WatchdogGuard {
    fn spawn(seconds: u64) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        std::thread::spawn(move || {
            for _ in 0..seconds.saturating_mul(10) {
                if flag.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            if !flag.load(Ordering::Relaxed) {
                eprintln!("FAIL timeout after {seconds} seconds");
                std::process::exit(1);
            }
        });
        Self(cancel)
    }
}

impl Drop for WatchdogGuard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}
pub fn open(
    required_features: Features,
    formats: &[(TextureFormat, TextureUsages)],
) -> Result<Gpu, ExitCode> {
    open_with_limits(required_features, formats, Limits::downlevel_defaults())
}

pub fn open_with_limits(
    required_features: Features,
    formats: &[(TextureFormat, TextureUsages)],
    required_limits: Limits,
) -> Result<Gpu, ExitCode> {
    // Native device creation, pipeline compilation and teardown can also block.
    // Watchdog is cancelled automatically on early skip or when Gpu is dropped.
    let watchdog = WatchdogGuard::spawn(60);
    if !Instance::enabled_backend_features().contains(Backends::METAL) {
        return skip("Metal unavailable in this build");
    }
    let instance = Instance::new(InstanceDescriptor {
        backends: Backends::METAL,
        ..InstanceDescriptor::new_without_display_handle()
    });
    let adapter =
        match pollster::block_on(instance.request_adapter(&RequestAdapterOptions::default())) {
            Ok(a) => a,
            Err(e) => return skip(&format!("no Metal adapter: {e}")),
        };
    let info = adapter.get_info();
    assert_eq!(info.backend, Backend::Metal);
    println!(
        "adapter={} backend={:?} wgpu=30.0.2",
        info.name, info.backend
    );
    let volume_limit = required_limits.max_texture_dimension_3d;
    let custom_volume = volume_limit != Limits::downlevel_defaults().max_texture_dimension_3d;
    if custom_volume {
        println!(
            "adapter max_texture_dimension_3d={} requested={volume_limit}",
            adapter.limits().max_texture_dimension_3d
        );
    }
    if !adapter.features().contains(required_features)
        || !required_limits.check_limits(&adapter.limits())
    {
        return skip("missing requested features or limits");
    }
    for &(format, usage) in formats {
        if !adapter
            .get_texture_format_features(format)
            .allowed_usages
            .contains(usage)
        {
            return skip(&format!("{format:?} missing usages from {usage:?}"));
        }
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&DeviceDescriptor {
        required_features,
        required_limits,
        ..Default::default()
    }))
    .expect("Metal device request failed");
    if custom_volume {
        let granted = device.limits().max_texture_dimension_3d;
        println!("device max_texture_dimension_3d={granted}");
        assert!(
            granted >= volume_limit,
            "device failed to grant requested 3D limit"
        );
    }
    Ok(Gpu {
        device,
        queue,
        _watchdog: watchdog,
    })
}

fn skip(reason: &str) -> Result<Gpu, ExitCode> {
    eprintln!("SKIP {reason}");
    Err(ExitCode::from(77))
}

pub struct Gpu {
    pub device: Device,
    pub queue: Queue,
    _watchdog: WatchdogGuard,
}

pub const DX12_TEXTURE_DATA_PLACEMENT_ALIGNMENT: u64 = 512;

/// Construct a portable `TexelCopyBufferLayout` that always populates an explicit
/// 256-byte-aligned `bytes_per_row` (preventing Metal single-row 3D copy corruption
/// when `bytes_per_row: None`) and explicit `rows_per_image`.
pub fn aligned_copy_layout(
    offset: u64,
    row_bytes: u32,
    rows_per_image: u32,
) -> TexelCopyBufferLayout {
    assert!(row_bytes > 0 && rows_per_image > 0);
    let pitch = row_bytes.next_multiple_of(COPY_BYTES_PER_ROW_ALIGNMENT);
    TexelCopyBufferLayout {
        offset,
        bytes_per_row: Some(pitch),
        rows_per_image: Some(rows_per_image),
    }
}

pub fn extent(width: u32, height: u32, depth_or_array_layers: u32) -> Extent3d {
    Extent3d {
        width,
        height,
        depth_or_array_layers,
    }
}

impl Gpu {
    pub fn texture(
        &self,
        size: Extent3d,
        format: TextureFormat,
        levels: u32,
        usage: TextureUsages,
    ) -> Texture {
        let volume = size.depth_or_array_layers > 1;
        self.device.create_texture(&TextureDescriptor {
            label: None,
            size,
            format,
            mip_level_count: levels,
            sample_count: 1,
            dimension: if volume {
                TextureDimension::D3
            } else {
                TextureDimension::D2
            },
            usage,
            view_formats: &[],
        })
    }

    pub fn upload(&self, contents: &[u8]) -> Buffer {
        self.device.create_buffer_init(&util::BufferInitDescriptor {
            label: None,
            contents,
            usage: BufferUsages::COPY_SRC,
        })
    }

    /// Compare a whole GPU buffer, including any guard bytes around a copy.
    pub fn read_buffer(
        &self,
        commands: &mut CommandEncoder,
        source: &Buffer,
        expected: Vec<u8>,
    ) -> Check {
        let row = expected.len();
        assert_eq!(source.size(), row as u64);
        let buffer = self.device.create_buffer(&BufferDescriptor {
            label: None,
            size: source.size(),
            mapped_at_creation: false,
            usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
        });
        commands.copy_buffer_to_buffer(source, 0, &buffer, 0, source.size());
        Check {
            buffer,
            texel: 1,
            row,
            pitch: row,
            expected,
        }
    }

    pub fn readback(
        &self,
        commands: &mut CommandEncoder,
        texture: &Texture,
        mip_level: u32,
        expected: Vec<u8>,
    ) -> Check {
        let size = texture
            .size()
            .mip_level_size(mip_level, texture.dimension());
        let (bw, bh) = texture.format().block_dimensions();
        let block_bytes = texture.format().block_copy_size(None).unwrap();
        let row = size.width.div_ceil(bw) * block_bytes;
        let rows_per_image = size.height.div_ceil(bh);
        let rows = u64::from(rows_per_image) * u64::from(size.depth_or_array_layers);
        assert!(rows > 0 && row > 0, "empty readback extent");
        assert_eq!(expected.len() as u64, rows * u64::from(row));
        let pitch = row.next_multiple_of(COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&BufferDescriptor {
            label: None,
            size: u64::from(pitch) * rows,
            mapped_at_creation: false,
            usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
        });
        commands.copy_texture_to_buffer(
            TexelCopyTextureInfo {
                mip_level,
                ..texture.as_image_copy()
            },
            TexelCopyBufferInfo {
                buffer: &buffer,
                layout: TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(pitch),
                    rows_per_image: Some(rows_per_image),
                },
            },
            size,
        );
        Check {
            buffer,
            texel: block_bytes as usize,
            row: row as usize,
            pitch: pitch as usize,
            expected,
        }
    }

    pub fn verify(&self, commands: CommandEncoder, checks: &[Check]) -> usize {
        self.compare_rows(commands, checks, |i, y, src, expected| {
            if let Some(x) = src.iter().zip(expected).position(|(a, b)| a != b) {
                panic!(
                    "readback {i} physical row {y} byte {x}: found {:02x}, expected {:02x}",
                    src[x], expected[x]
                );
            }
        });
        checks.iter().map(|c| c.expected.len()).sum()
    }

    /// For adverse controls only. Count unequal texels per uncompressed readback.
    #[must_use]
    pub fn count_mismatches(&self, commands: CommandEncoder, checks: &[Check]) -> Vec<usize> {
        let mut errors = vec![0; checks.len()];
        self.compare_rows(commands, checks, |i, _, src, expected| {
            let texel = checks[i].texel;
            errors[i] += src
                .chunks_exact(texel)
                .zip(expected.chunks_exact(texel))
                .filter(|(a, b)| a != b)
                .count();
        });
        errors
    }

    /// Submit once, then visit each unpadded row with its CPU reference.
    /// The callback receives the check index, flattened row, actual, expected.
    pub fn compare_rows(
        &self,
        commands: CommandEncoder,
        checks: &[Check],
        mut row: impl FnMut(usize, usize, &[u8], &[u8]),
    ) {
        let submission = self.queue.submit([commands.finish()]);
        let (tx, rx) = mpsc::channel();
        for check in checks {
            let tx = tx.clone();
            check
                .buffer
                .slice(..)
                .map_async(MapMode::Read, move |r| tx.send(r).unwrap());
        }
        self.device
            .poll(PollType::Wait {
                submission_index: Some(submission),
                timeout: Some(TIMEOUT),
            })
            .expect("GPU completion");
        for _ in checks {
            rx.recv_timeout(TIMEOUT)
                .expect("map callback")
                .expect("map result");
        }
        for (i, check) in checks.iter().enumerate() {
            let bytes = check.buffer.slice(..).get_mapped_range().expect("readback");
            assert!(check.pitch > 0 && check.row > 0, "zero-stride readback check");
            assert_eq!(bytes.len() / check.pitch, check.expected.len() / check.row);
            for (y, (src, expected)) in bytes
                .chunks_exact(check.pitch)
                .zip(check.expected.chunks_exact(check.row))
                .enumerate()
            {
                row(i, y, &src[..check.row], expected);
            }
            drop(bytes);
            check.buffer.unmap();
        }
    }
}

pub struct Check {
    buffer: Buffer,
    texel: usize,
    row: usize,
    pitch: usize,
    expected: Vec<u8>,
}
