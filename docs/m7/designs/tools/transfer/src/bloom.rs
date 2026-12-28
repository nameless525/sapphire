//! D12 native down chain with a separate one-binding diagnostic reader.
use super::*;

const FORMAT: TextureFormat = TextureFormat::Rg11b10Ufloat;

pub fn run(gpu: &Gpu) {
    let module = gpu.device.create_shader_module(include_wgsl!("bloom.wgsl"));
    let [seed, reduce, inspect] = ["seed", "reduce", "inspect"].map(|entry| {
        gpu.device
            .create_render_pipeline(&RenderPipelineDescriptor {
                label: Some(entry),
                layout: None,
                vertex: VertexState {
                    module: &module,
                    entry_point: Some("vertex"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(FORMAT.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
    });

    for (width, height) in [(17, 9), (640, 295)] {
        let texture = gpu.texture(extent(width, height, 1), FORMAT, 4, BLOOM_USAGE);
        let views = [0, 1, 2, 3].map(|base_mip_level| {
            texture.create_view(&TextureViewDescriptor {
                base_mip_level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        });
        let range = texture.create_view(&Default::default());
        let mut commands = gpu.device.create_command_encoder(&Default::default());
        draw(gpu, &mut commands, &seed, None, &views[0]);
        for pair in views.windows(2) {
            draw(gpu, &mut commands, &reduce, Some(&pair[0]), &pair[1]);
        }
        let output_height = (0..4).map(|i| (height >> i).max(1)).sum();
        let output = gpu.texture(extent(width, output_height, 1), FORMAT, 1, BLOOM_USAGE);
        draw(
            gpu,
            &mut commands,
            &inspect,
            Some(&range),
            &output.create_view(&Default::default()),
        );

        let mut checks = Vec::new();
        let mut stacked = Vec::new();
        let mut image = Image::seed(width, height);
        for i in 0..4 {
            if i > 0 {
                image = image.reduce();
            }
            let bytes = image.bytes();
            for row in bytes.chunks_exact(4 * image.width as usize) {
                stacked.extend_from_slice(row);
                stacked.resize(stacked.len() + 4 * (width - image.width) as usize, 0);
            }
            checks.push(gpu.readback(&mut commands, &texture, i, bytes));
        }
        assert_eq!(image.pixels.last().unwrap()[2], 7, "corner impulse lost");
        let chain_bytes = gpu.verify(commands, &checks);
        let mut commands = gpu.device.create_command_encoder(&Default::default());
        let reader = gpu.readback(&mut commands, &output, 0, stacked);
        let reader_bytes = gpu.verify(commands, &[reader]);
        println!(
            "PASS D12 {width}x{height} mips=4 chain_bytes={chain_bytes} range_bytes={reader_bytes}"
        );

        let scope = gpu.device.push_error_scope(ErrorFilter::Validation);
        let mut invalid = gpu.device.create_command_encoder(&Default::default());
        draw(gpu, &mut invalid, &inspect, Some(&range), &views[1]);
        drop(invalid.finish()); // Never submit a feedback loop.
        let error = pollster::block_on(scope.pop()).expect("overlapping views accepted");
        assert!(
            error.to_string().contains("conflicting usages"),
            "unexpected validation error: {error}"
        );
        println!("PASS D12 sampled=M0..M3 attachment=M1 rejected");
    }
}

fn draw(
    gpu: &Gpu,
    commands: &mut CommandEncoder,
    pipeline: &RenderPipeline,
    source: Option<&TextureView>,
    dest: &TextureView,
) {
    let group = source.map(|view| {
        gpu.device.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(view),
            }],
        })
    });
    let mut pass = commands.begin_render_pass(&RenderPassDescriptor {
        color_attachments: &[Some(RenderPassColorAttachment {
            view: dest,
            resolve_target: None,
            depth_slice: None,
            ops: Operations {
                load: LoadOp::Clear(Color::WHITE),
                store: StoreOp::Store,
            },
        })],
        ..Default::default()
    });
    pass.set_pipeline(pipeline);
    if let Some(group) = &group {
        pass.set_bind_group(0, group, &[]);
    }
    pass.draw(0..3, 0..1);
}

struct Image {
    width: u32,
    height: u32,
    pixels: Vec<[u32; 3]>,
}

impl Image {
    fn seed(width: u32, height: u32) -> Self {
        let mut pixels = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let pulse = matches!((x, y), (16, 8) | (639, 294));
                pixels.push([x % 31, y % 31, if pulse { 63 } else { 0 }]);
            }
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    fn reduce(&self) -> Self {
        let (width, height) = (self.width / 2, self.height / 2);
        let mut pixels = Vec::new();
        let at = |x, y| self.pixels[(y * self.width + x) as usize];
        for y in 0..height {
            for x in 0..width {
                let right = if x + 1 == width {
                    self.width - 1
                } else {
                    x * 2 + 1
                };
                let bottom = if y + 1 == height {
                    self.height - 1
                } else {
                    y * 2 + 1
                };
                let a = at(x * 2, y * 2);
                let b = at(right, y * 2);
                let c = at(right, bottom);
                pixels.push(std::array::from_fn(|i| (a[i] + b[i] + 2 * c[i]) / 4));
            }
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let pack = |v: u32, m: u32| {
            if v == 0 {
                return 0;
            }
            let e = v.ilog2();
            let mantissa = if e <= m {
                (v - (1 << e)) << (m - e)
            } else {
                (v - (1 << e)) >> (e - m)
            };
            ((15 + e) << m) | mantissa
        };
        self.pixels
            .iter()
            .flat_map(|&[r, g, b]| {
                (pack(r, 6) | (pack(g, 6) << 11) | (pack(b, 5) << 22)).to_le_bytes()
            })
            .collect()
    }
}

#[test]
fn odd_corner_propagates_through_every_level() {
    for (w, h, bytes) in [(17, 9, 780), (640, 295, 1_001_600)] {
        let mut image = Image::seed(w, h);
        let mut total = 0;
        for level in 0..4 {
            if level != 0 {
                image = image.reduce();
            }
            assert_eq!((image.width, image.height), (w >> level, h >> level));
            assert_eq!(image.pixels.last().unwrap()[2], 63 >> level);
            total += image.bytes().len();
        }
        assert_eq!(total, bytes);
    }
    // PROTO-M05: verify e > m right-shift does not underflow when b >= 64 (m = 5),
    // and small heights clamp mip heights to >= 1.
    let small_h: u32 = (0..4).map(|i| (4u32 >> i).max(1)).sum();
    assert_eq!(small_h, 4 + 2 + 1 + 1);
    let bright = Image {
        width: 1,
        height: 1,
        pixels: vec![[64, 128, 64]],
    };
    let word = u32::from_le_bytes(bright.bytes().try_into().unwrap());
    assert_eq!((word >> 22) & 0x3ff, (15 + 6) << 5);
}
