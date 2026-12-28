//! One four-quadrant diagnostic attachment. All shader paths see the same
//! fragments. CPU independently reconstructs coverage and ray intersections.
use super::{Probe, w};
use w::util::DeviceExt;

struct Case {
    span: f64, // Half of the projected base, in pixels.
    z: [f64; 3],
    sigma: f32, // Extinction at the eye. All heights above the base.
    beta: f32,
}

impl Case {
    fn points(&self) -> [[f64; 3]; 3] {
        let [a, b, c] = self.z;
        let d = self.span / 48.;
        [[-d * a, 0., a], [d * b, 0., b], [0., d * c / 2., c]]
    }

    fn trans(&self, [x, y, z]: [f64; 3]) -> f64 {
        let h = y * self.beta as f64;
        let avg = if h == 0. { 1. } else { -(-h).exp_m1() / h };
        (-x.hypot(y).hypot(z) * self.sigma as f64 * avg).exp()
    }

    fn verify(&self, tile: usize, data: &[u32]) {
        let ts = self.points().map(|p| self.trans(p));
        let mut covered = 0;
        let mut peak = [0f64; 5];
        for y in 0..64 {
            for x in 0..128 {
                let i = 4 * ((y + 64 * (tile / 2)) * 256 + x + 128 * (tile % 2));
                let rgba: [u32; 4] = data[i..i + 4].try_into().unwrap();
                let u = (x as f64 + 0.5 - 64.) / self.span;
                let v = (32. - y as f64 - 0.5) * 2. / self.span;
                let linear = [(1. - v - u) / 2., (1. - v + u) / 2., v];
                if linear.iter().any(|&l| l < 0.) {
                    assert_eq!(rgba, [0; 4], "excess coverage");
                    continue;
                }
                covered += 1;
                let [vertex, fragment, affine, half] = rgba.map(|v| f32::from_bits(v) as f64);
                assert!(
                    [vertex, fragment, affine, half]
                        .iter()
                        .all(|v| *v > 0. && *v <= 1.)
                );
                let weighted =
                    |values: [f64; 3]| (0..3).map(|k| linear[k] * values[k]).sum::<f64>();
                let z = 1. / weighted(self.z.map(f64::recip));
                let direct = self.trans([u * self.span * z / 48., v * self.span * z / 96., z]);
                let interp = z * weighted(std::array::from_fn(|k| ts[k] / self.z[k]));
                let diffs = [
                    vertex - direct,
                    fragment - direct,
                    vertex - interp,
                    affine - interp,
                    half - vertex,
                ];
                assert!((affine - weighted(ts)).abs() < 2e-5);
                for (m, e) in peak.iter_mut().zip(diffs) {
                    *m = m.max(e.abs());
                }
            }
        }
        assert_eq!(covered, (self.span * self.span / 2.) as usize);
        assert!(peak[1] < 2e-5 && peak[2] < 2e-5);
        match tile {
            0 => assert!(peak[0] > 0.12),
            1 => assert!(peak[0] > 0.029),
            2 => assert!(peak[0] < 1. / 255.),
            _ => assert!(peak[3] > 0.005),
        }
        println!(
            "haze {tile} coverage {covered} max [v-ref, f-ref, v-interp, affine-interp, half-v] {peak:.8?}"
        );
    }
}

pub fn check(gpu: &Probe) {
    let d = &gpu.d;
    let cases = [
        Case {
            span: 48.,
            z: [4.; 3],
            sigma: 0.25,
            beta: 0.,
        },
        Case {
            span: 48.,
            z: [4.; 3],
            sigma: 0.02,
            beta: 0.,
        },
        Case {
            span: 6.,
            z: [4.; 3],
            sigma: 0.25,
            beta: 0.,
        },
        Case {
            span: 24.,
            z: [4., 8., 6.],
            sigma: 0.02,
            beta: 0.35,
        },
    ];
    let mut input = Vec::new();
    for case in &cases {
        for p in case.points() {
            for x in p
                .map(|x| x as f32)
                .into_iter()
                .chain([case.sigma, case.beta])
            {
                input.extend(x.to_le_bytes());
            }
        }
    }
    let vertices = d.create_buffer_init(&w::util::BufferInitDescriptor {
        label: None,
        contents: &input,
        usage: w::BufferUsages::VERTEX,
    });
    let shader = d.create_shader_module(w::ShaderModuleDescriptor {
        label: Some("AN6"),
        source: w::ShaderSource::Wgsl(include_str!("haze.wgsl").into()),
    });
    let format = w::TextureFormat::Rgba32Float;
    let pipeline = d.create_render_pipeline(&w::RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: w::VertexState {
            module: &shader,
            entry_point: Some("haze_vs"),
            compilation_options: Default::default(),
            buffers: &[Some(w::VertexBufferLayout {
                array_stride: 20,
                step_mode: w::VertexStepMode::Vertex,
                attributes: &w::vertex_attr_array![0 => Float32x3, 1 => Float32x2],
            })],
        },
        fragment: Some(w::FragmentState {
            module: &shader,
            entry_point: Some("haze_fs"),
            compilation_options: Default::default(),
            targets: &[Some(format.into())],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    });
    let size = w::Extent3d {
        width: 256,
        height: 128,
        depth_or_array_layers: 1,
    };
    let target = d.create_texture(&w::TextureDescriptor {
        label: None,
        size,
        dimension: w::TextureDimension::D2,
        mip_level_count: 1,
        sample_count: 1,
        format,
        usage: w::TextureUsages::RENDER_ATTACHMENT | w::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let mut encoder = d.create_command_encoder(&Default::default());
    {
        let view = target.create_view(&Default::default());
        let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
            color_attachments: &[Some(w::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: w::Operations {
                    load: w::LoadOp::Clear(w::Color::TRANSPARENT),
                    store: w::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&pipeline);
        pass.set_vertex_buffer(0, vertices.slice(..));
        pass.draw(0..12, 0..1);
    }
    assert!(gpu.readback.size() >= u64::from(16 * size.width * size.height));
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        w::TexelCopyBufferInfo {
            buffer: &gpu.readback,
            layout: w::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(16 * size.width),
                rows_per_image: None,
            },
        },
        size,
    );
    gpu.q.submit([encoder.finish()]);
    let data = gpu.readback();
    for (i, case) in cases.iter().enumerate() {
        case.verify(i, &data);
    }
}
