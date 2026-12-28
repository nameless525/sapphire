//! Standalone allocation observations only. All resource management stays in wgpu.
use m7_metal_backend::{attachment_ids, strip_pack, survey};
#[cfg(test)]
mod tests;

use m7_metal_backend::{SIGNED_REQUEST, buffer};
use objc2_metal::{MTLDevice, MTLResource, MTLTexture, MTLTextureType};
use pollster::block_on;
use std::{collections::BTreeSet, path::Path};
use survey::{Survey, Texture};
use wgpu::{Features as F, hal::api::Metal};

const HOST_MODEL: i64 = 48 * 1024;
const LIMIT: i64 = 715_264;
const STRESS: usize = 16;

// These two diagnostic observers only query Metal properties.
// No HAL object escapes its guard. No native commands, creation or mutation.
fn current(d: &wgpu::Device) -> i64 {
    // SAFETY: Single-threaded headless Metal device remains alive under the guard.
    let guard = unsafe { d.as_hal::<Metal>() }.unwrap();
    guard.raw_device().currentAllocatedSize() as i64
}

fn inspect(tex: &wgpu::Texture) -> (i64, usize, usize, usize) {
    // SAFETY: The texture is live and unmodified for this borrow.
    let guard = unsafe { tex.as_hal::<Metal>() }.unwrap();
    let raw = guard.raw_handle();
    assert_eq!(raw.width() as u32, tex.width());
    assert_eq!(raw.height() as u32, tex.height());
    let faces = if raw.textureType() == MTLTextureType::TypeCubeArray {
        6
    } else {
        1
    };
    assert_eq!(
        (raw.depth() * raw.arrayLength() * faces) as u32,
        tex.depth_or_array_layers()
    );
    assert_eq!(raw.sampleCount() as u32, tex.sample_count());
    assert_eq!(raw.mipmapLevelCount() as u32, tex.mip_level_count());
    (
        raw.allocatedSize() as i64,
        raw.textureType().0,
        raw.usage().bits(),
        raw.storageMode().0,
    )
}

fn drain(d: &wgpu::Device) {
    d.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: Some(std::time::Duration::from_secs(5)),
    })
    .unwrap();
}

type Live = (wgpu::Texture, wgpu::TextureView);

fn create(d: &wgpu::Device, row: &Texture, survey: bool) -> (Live, i64) {
    drain(d);
    let before = current(d);
    let tex = d.create_texture(&row.desc);
    drain(d);
    let after = current(d);
    let view = tex.create_view(&wgpu::TextureViewDescriptor {
        dimension: row.view,
        ..Default::default()
    });
    drain(d);
    let view_delta = current(d) - after;
    let (allocated, kind, usage, storage) = inspect(&tex);
    if survey {
        println!(
            "texture,{},{},{allocated},{},{},{view_delta},{kind},{usage},{storage}",
            row.desc.label.unwrap(),
            row.expected,
            allocated - row.expected,
            after - before
        );
    }
    ((tex, view), allocated)
}

fn decision(measured_delta: i64, budget: i64) -> &'static str {
    if measured_delta > budget {
        "reject"
    } else {
        "unproven"
    }
}

fn group(
    d: &wgpu::Device,
    rows: &Survey,
    unsupported: &BTreeSet<&str>,
    [bank, capture, atlas]: [&str; 3],
    size: u64,
    replicas: usize,
) {
    let (depth, pack) = attachment_ids(capture);
    let names = [
        "cr3_shared",
        "gi1_native_rgb",
        "gi1_native_dir",
        bank,
        capture,
        depth,
        pack,
        "hi5_heights",
        atlas,
        "hi8_snow",
    ];
    let key = format!("{bank},{capture},{atlas},{size},{replicas}");
    if let Some(id) = names.iter().find(|&&id| unsupported.contains(id)) {
        println!("skip,{key},{id}");
        return;
    }
    let mut live = Vec::with_capacity(replicas);
    drain(d);
    let base = current(d);
    let mut previous = base;
    let mut peak = base;
    let mut max_step = i64::MIN;
    for i in 1..=replicas {
        let buf = buffer(d, size, true);
        drain(d);
        let db = current(d) - previous;
        let mut bytes = 0;
        let mut textures = Vec::with_capacity(names.len());
        for name in names {
            let (pair, allocated) = create(d, &rows.textures[name], false);
            bytes += allocated;
            textures.push(pair);
        }
        live.push((buf, textures));
        drain(d);
        let now = current(d);
        let step = now - previous;
        peak = peak.max(now);
        max_step = max_step.max(step);
        println!(
            "set,{key},{i},{bytes},{db},{step},{},{}",
            now - base,
            bytes + db + HOST_MODEL
        );
        previous = now;
    }
    drop(live);
    drain(d);
    println!(
        "peak,{key},{},{max_step},{},{},{}",
        peak - base,
        current(d) - base,
        max_step + HOST_MODEL,
        decision(max_step + HOST_MODEL, LIMIT)
    );
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let trial = strip_pack();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../apple_m5.csv");
    let csv = std::fs::read_to_string(path)?;
    let rows = survey::parse(&csv);
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::METAL,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))?;
    let f = F::DEPTH32FLOAT_STENCIL8
        | F::TEXTURE_COMPRESSION_ASTC
        | F::RG11B10UFLOAT_RENDERABLE
        | F::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES;
    let (d, _queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: adapter.features() & f,
        ..Default::default()
    }))?;
    let info = adapter.get_info();
    println!(
        "# {:?} {:?} driver={:?} {:?} transient_saves_memory={:?} allocator_report={}",
        info.backend,
        info.name,
        info.driver,
        info.driver_info,
        info.transient_saves_memory,
        d.generate_allocator_report().is_some()
    );
    println!("# enabled={:?}", d.features());
    println!(
        "# allocation observations only, host_model={HOST_MODEL} limit={LIMIT}, no residency or qualification"
    );
    let unsupported: BTreeSet<_> = rows
        .textures
        .iter()
        .filter_map(|(&name, row)| (!row.supported(&adapter, d.features())).then_some(name))
        .collect();
    for name in &unsupported {
        println!("unsupported,{name},format_features_usage_or_samples");
    }

    println!("buffer,vertex,request,device_delta,postdrop_delta,ten_page_screen");
    let full = rows.buffer_bytes;
    println!(
        "# crhi_buffer reference request={full} native_allocated={}",
        rows.buffer_expected
    );
    for (vertex, size) in [
        (false, full),
        (true, full),
        (true, full - wgpu::COPY_BUFFER_ALIGNMENT),
        (true, SIGNED_REQUEST),
    ] {
        drain(&d);
        let before = current(&d);
        let b = buffer(&d, size, vertex);
        drain(&d);
        let delta = current(&d) - before;
        drop(b);
        drain(&d);
        println!(
            "buffer,{vertex},{size},{delta},{},{}",
            current(&d) - before,
            decision(delta, 160 * 1024)
        );
    }

    println!(
        "set,bank,capture,atlas,request,replicas,live_sets,texture_sum,buffer_delta,set_delta,cumulative_delta,resource_model_with_host"
    );
    println!(
        "peak,bank,capture,atlas,request,replicas,high_water_delta,max_set_delta,postdrop_delta,max_set_with_host,increment_screen"
    );
    for bank in ["rf1_cube", "rf1_bank32"] {
        for capture in ["rf1_r11", "rf1_rgba16"] {
            for atlas in ["hi57_mip5", "hi57_trial8"] {
                let config = [bank, capture, atlas];
                group(&d, &rows, &unsupported, config, SIGNED_REQUEST, 1);
                group(&d, &rows, &unsupported, config, full, 1);
                group(&d, &rows, &unsupported, config, SIGNED_REQUEST, STRESS);
            }
        }
    }
    if trial {
        for capture in ["rf1_strip_r11", "rf1_strip_rgba16"] {
            for atlas in ["hi57_mip5", "hi57_trial8"] {
                let config = ["rf1_bank32", capture, atlas];
                group(&d, &rows, &unsupported, config, SIGNED_REQUEST, STRESS);
                group(&d, &rows, &unsupported, config, full, 1);
            }
        }
    }
    println!(
        "texture,id,native_reference,allocated,difference,device_delta,view_delta,mtl_type,mtl_usage,mtl_storage"
    );
    let mut compared = 0;
    let mut different = 0;
    for (&name, row) in &rows.textures {
        if !unsupported.contains(name) {
            let (pair, allocated) = create(&d, row, true);
            compared += 1;
            different += usize::from(allocated != row.expected);
            drop(pair);
            drain(&d);
        }
    }
    println!(
        "# compared={compared} different={different} unsupported={}",
        unsupported.len()
    );
    Ok(())
}
