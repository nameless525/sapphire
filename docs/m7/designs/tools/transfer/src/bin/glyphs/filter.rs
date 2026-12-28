//! Compare f32 linear samples before coverage evaluation. Only this diagnostic
//! binds both layouts at once. Its resources are outside the upload tallies.
use super::{ATLAS, OUTPUT};
use m7_transfer_probe::{Gpu, extent};
use wgpu::*;

const SIDE: u32 = 20 * 96;
const DIFFERENT: usize = 293_436;

fn fill(guard: u8) -> Vec<u8> {
    let mut plane = vec![guard; 1024 * 512];
    let mut seed = 151_u64;
    for y in 0..500 {
        for x in 0..500 {
            if x % 25 < 24 && y % 25 < 24 {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                // Every field texel differs from both guard values by >= 32.
                plane[y * 1024 + x] = 32 + (seed >> 57) as u8;
            }
        }
    }
    plane
}

fn expected() -> Vec<u8> {
    // At 4x, two output pixels along each edge blend outside the field
    // without the local clamp. The global sampler protects the top and
    // left texture borders (the bottom and right each have a separator).
    // 1920^2 - (1920 - 39*2)^2 = 293,436 affected pixels.
    let touches_guard = |i: u32| i >= 2 && !matches!(i % 96, 2..=93);
    (0..SIDE * SIDE)
        .map(|i| {
            let guard = touches_guard(i % SIDE) || touches_guard(i / SIDE);
            1 | (u8::from(guard) << 1)
        })
        .collect()
}

pub(super) fn verify(gpu: &Gpu) {
    let device = &gpu.device;
    let xy = gpu.texture(extent(1024, 512, 1), TextureFormat::R8Unorm, 1, ATLAS);
    let xz = gpu.texture(extent(1024, 1, 512), TextureFormat::R8Unorm, 1, ATLAS);
    let out = gpu.texture(extent(SIDE, SIDE, 1), TextureFormat::R8Uint, 1, OUTPUT);
    for (image, guard) in [(&xy, 0), (&xz, 255)] {
        super::initialize(gpu, image, &fill(guard));
    }
    let pipeline = super::pipeline(device, include_wgsl!("filter.wgsl"));
    let sampler = super::linear_sampler(device);
    let bind = device.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(&xy.create_view(&Default::default())),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::TextureView(&xz.create_view(&Default::default())),
            },
            BindGroupEntry {
                binding: 2,
                resource: BindingResource::Sampler(&sampler),
            },
        ],
    });
    let mut commands = device.create_command_encoder(&Default::default());
    {
        let view = out.create_view(&Default::default());
        let mut pass = commands.begin_render_pass(&RenderPassDescriptor {
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Clear(Color::TRANSPARENT),
                    store: StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..3, 0..1);
    }
    let oracle = expected();
    assert_eq!(oracle.iter().filter(|&&v| v == 3).count(), DIFFERENT);
    let check = gpu.readback(&mut commands, &out, 0, oracle);
    let samples = gpu.verify(commands, &[check]);
    println!("PASS XY/XZ linear compared={samples} mismatches=0 unclamped_differences={DIFFERENT}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opposing_guards_and_negative_control() {
        let (xy, xz) = (fill(0), fill(255));
        let inside = xy.iter().zip(&xz).filter(|(a, b)| a == b).count();
        assert_eq!(inside, 400 * 24 * 24);
        let flags = expected();
        assert_eq!(flags.len(), 3_686_400);
        assert_eq!(flags.iter().filter(|&&v| v == 3).count(), DIFFERENT);
        // Atlas border, two right-edge taps, two left-edge taps, next interior.
        assert_eq!(flags[0], 1);
        assert_eq!(&flags[93..99], &[1, 3, 3, 3, 3, 1]);
        assert_eq!(flags.last(), Some(&3));
    }
}
