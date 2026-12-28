//! Narrow reader for the unquoted native survey emitted by layouts.m.
use std::collections::BTreeMap;
use wgpu::{
    Features as F, TextureDimension as D, TextureFormat as T, TextureUsages as U,
    TextureViewDimension as V,
};

pub struct Texture<'a> {
    pub desc: wgpu::TextureDescriptor<'a>,
    pub view: Option<V>,
    pub expected: i64,
}

impl Texture<'_> {
    pub fn supported(&self, adapter: &wgpu::Adapter, enabled: F) -> bool {
        let d = &self.desc;
        let mut required = d.format.required_features();
        if d.format == T::Rg11b10Ufloat && d.usage.contains(U::RENDER_ATTACHMENT) {
            required |= F::RG11B10UFLOAT_RENDERABLE;
        }
        if !enabled.contains(required) {
            return false;
        }
        let caps = if enabled.contains(F::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES) {
            adapter.get_texture_format_features(d.format)
        } else {
            d.format.guaranteed_format_features(enabled)
        };
        caps.allowed_usages.contains(d.usage) && caps.flags.sample_count_supported(d.sample_count)
    }
}

pub struct Survey<'a> {
    pub textures: BTreeMap<&'a str, Texture<'a>>,
    pub buffer_bytes: u64,
    pub buffer_expected: i64,
}

const HEADER: &str = "id,type,format,width,height,depth,array_length,mips,samples,usage,storage,logical_bytes,success,allocated_bytes,heap_size,heap_align";

pub fn parse(csv: &str) -> Survey<'_> {
    let mut lines = csv.lines();
    assert_eq!(lines.next(), Some(HEADER), "unexpected layouts.m schema");
    let mut textures = BTreeMap::new();
    let mut buffer = None;
    for line in lines {
        let fields: Vec<_> = line.split(',').collect();
        let [
            name,
            kind,
            format,
            width,
            height,
            depth,
            layers,
            mips,
            samples,
            usage,
            storage,
            _,
            success,
            allocated,
            _,
            _,
        ] = fields[..]
        else {
            panic!("bad survey row {line}");
        };
        assert_eq!(success, "1", "native survey failed for {name}");
        let expected: i64 = allocated.parse().expect("invalid allocated_bytes");
        assert!(
            expected > 0 || storage == "Memoryless",
            "invalid size for {name}"
        );
        if kind == "Buffer" {
            assert_eq!(name, "crhi_buffer");
            assert!(buffer.is_none(), "duplicate {name}");
            buffer = Some((width.parse().unwrap(), expected));
            continue;
        }
        let depth = depth.parse::<u32>().unwrap();
        let layers = layers.parse::<u32>().unwrap();
        let (dimension, depth_or_array_layers, view) = match (kind, depth, layers) {
            ("2D" | "2DMultisample", 1, 1) => (D::D2, 1, None),
            ("2DArray", 1, n) => (D::D2, n, Some(V::D2Array)),
            ("3D", n, 1) => (D::D3, n, None),
            ("CubeArray", 1, n) => (D::D2, n.checked_mul(6).unwrap(), Some(V::CubeArray)),
            _ => panic!("unsupported layout for {name}"),
        };
        let mut usage = match usage {
            "ShaderRead" => U::TEXTURE_BINDING | U::COPY_DST,
            "RenderTarget" => U::RENDER_ATTACHMENT,
            "ShaderRead|RenderTarget" => U::TEXTURE_BINDING | U::RENDER_ATTACHMENT,
            _ => panic!("unknown usage for {name}"),
        };
        if matches!(name, "rf1_pack" | "rf1_strip_pack" | "rf1_oct_pack") {
            usage |= U::COPY_SRC;
        }
        match storage {
            "Private" => (),
            "Memoryless" => usage |= U::TRANSIENT_ATTACHMENT,
            _ => panic!("unknown storage for {name}"),
        }
        let desc = wgpu::TextureDescriptor {
            label: Some(name),
            size: wgpu::Extent3d {
                width: width.parse().unwrap(),
                height: height.parse().unwrap(),
                depth_or_array_layers,
            },
            mip_level_count: mips.parse().unwrap(),
            sample_count: samples.parse().unwrap(),
            dimension,
            format: texture_format(format),
            usage,
            view_formats: &[],
        };
        let row = Texture {
            desc,
            view,
            expected,
        };
        assert!(textures.insert(name, row).is_none(), "duplicate {name}");
    }
    let (buffer_bytes, buffer_expected) = buffer.expect("missing crhi_buffer");
    Survey {
        textures,
        buffer_bytes,
        buffer_expected,
    }
}
fn texture_format(id: &str) -> T {
    match id {
        "RGB10A2Unorm" => T::Rgb10a2Unorm,
        "RG32Uint" => T::Rg32Uint,
        "RGB9E5Float" => T::Rgb9e5Ufloat,
        "RGBA8Snorm" => T::Rgba8Snorm,
        "RG11B10Float" => T::Rg11b10Ufloat,
        "Depth16Unorm" => T::Depth16Unorm,
        "R32Uint" => T::R32Uint,
        "R16Uint" => T::R16Uint,
        "R16Float" => T::R16Float,
        "R8Unorm" => T::R8Unorm,
        "RGBA16Float" => T::Rgba16Float,
        "RGBA8Unorm" => T::Rgba8Unorm,
        "Depth32Float" => T::Depth32Float,
        "Depth32Float_Stencil8" => T::Depth32FloatStencil8,
        "R8Snorm" => T::R8Snorm,
        "RG8Unorm" => T::Rg8Unorm,
        "RGBA8Uint" => T::Rgba8Uint,
        "ASTC_8x8_LDR" => T::Astc {
            block: wgpu::AstcBlock::B8x8,
            channel: wgpu::AstcChannel::Unorm,
        },
        "ASTC_6x6_sRGB" => T::Astc {
            block: wgpu::AstcBlock::B6x6,
            channel: wgpu::AstcChannel::UnormSrgb,
        },
        "RGBA8Unorm_sRGB" => T::Rgba8UnormSrgb,
        _ => panic!("{id}"),
    }
}
