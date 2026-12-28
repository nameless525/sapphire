// FM4. Generalized deterministic OpenEXR v2 header canonicalizer (single-part and
// arbitrary N-part, short 31-byte and long 255-byte names, up to 4096 attrs/part).
// Preserves exact header byte length so offset tables and compressed chunks stay intact.
use exr::prelude::*;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    io::{Cursor, Write},
    process::Command,
};

const PARTS: [&str; 2] = ["beauty", "emission"];
const FIELDS: [&str; 6] = ["take", "shot", "camera", "sample", "revision", "frame"];
const SIZE: Vec2<usize> = Vec2(13, 19); // two chunks per part, final strip is partial

fn pixel(part: usize, p: Vec2<usize>) -> (f32, f32, f32) {
    (p.x() as f32, -(p.y() as f32), part as f32 + 0.25)
}

pub fn build_fixture_bytes(seed: usize) -> Vec<u8> {
    let layer = |part: usize| {
        let mut attrs = LayerAttributes::named(PARTS[part]);
        let mut keys = FIELDS;
        keys.rotate_left((seed + part) % FIELDS.len());
        if seed >= FIELDS.len() {
            keys.reverse();
        }
        for name in keys {
            let i = FIELDS.iter().position(|&key| key == name).unwrap();
            attrs.other.insert(
                Text::from(name),
                AttributeValue::I32((part * 10 + i) as i32),
            );
        }
        Layer::new(
            SIZE,
            attrs,
            Encoding::SMALL_LOSSLESS,
            SpecificChannels::rgb(move |p| pixel(part, p)),
        )
    };
    let image = Image::empty(ImageAttributes::with_size(SIZE))
        .with_layer(layer(0))
        .with_layer(layer(1));
    let mut file = Cursor::new(Vec::new());
    image.write().non_parallel().to_buffered(&mut file).unwrap();
    let mut headers = Vec::new();
    for header in image.write().infer_meta_data() {
        header.write(&mut headers).unwrap();
    }
    assert!(file.get_ref()[8..].starts_with(&headers));
    file.into_inner()
}

pub fn write_fixture(seed: usize) {
    let bytes = build_fixture_bytes(seed);
    std::io::stdout().write_all(&bytes).unwrap();
}

fn name_with_limit<'a>(input: &mut &'a [u8], max_len: usize) -> Option<&'a [u8]> {
    let len = input.iter().take(max_len + 1).position(|&b| b == 0)?;
    if len == 0 {
        return None;
    }
    Some(&input.split_off(..=len)?[..len])
}

// Return the sorted whole records (including the final NUL) plus the unread tail.
fn header_with_limits(
    mut input: &[u8],
    max_name_len: usize,
    max_attrs: usize,
    max_attr_size: usize,
) -> Option<(Vec<u8>, &[u8])> {
    let start = input.len();
    let mut records = Vec::new();
    while *input.first()? != 0 {
        if records.len() >= max_attrs {
            return None;
        }
        let before = input;
        let key = name_with_limit(&mut input, max_name_len)?;
        name_with_limit(&mut input, max_name_len)?; // type
        let size = u32::from_le_bytes(input.split_off(..4)?.try_into().ok()?) as usize;
        if size > max_attr_size {
            return None;
        }
        input.split_off(..size)?;
        records.push((key, &before[..before.len() - input.len()]));
    }
    if records.is_empty() {
        return None;
    }
    records.sort_unstable_by_key(|r| r.0);
    if records.windows(2).any(|w| w[0].0 == w[1].0) {
        return None;
    }
    let mut sorted = Vec::with_capacity(start - input.len() + 1);
    for (_, bytes) in records {
        sorted.extend_from_slice(bytes);
    }
    sorted.push(0);
    assert_eq!(sorted.len(), start - input.len() + 1);
    Some((sorted, &input[1..]))
}

fn header(input: &[u8]) -> Option<(Vec<u8>, &[u8])> {
    header_with_limits(input, 31, 64, 4096)
}

/// General OpenEXR v2 header canonicalizer supporting single-part, arbitrary N-part,
/// and long-name (`flags & 0x04`) headers without touching offset tables or chunk data.
pub fn canonical_exr(raw: &[u8]) -> Option<Vec<u8>> {
    if raw.len() < 8 {
        return None;
    }
    let (prefix, mut input) = raw.split_at(8);
    if prefix[..5] != [0x76, 0x2f, 0x31, 0x01, 2] || prefix[6..8] != [0, 0] {
        return None;
    }
    let flags = prefix[5];
    // Reject reserved flag bits (0xe1), tiled+multipart (0x12), and tiled+deep (0x0a) (PROTO-M11).
    if (flags & 0xe1) != 0 || (flags & 0x12) == 0x12 || (flags & 0x0a) == 0x0a {
        return None;
    }
    let long_names = (flags & 0x04) != 0;
    let multipart = (flags & 0x10) != 0;
    let max_name_len = if long_names { 255 } else { 31 };
    let mut out = Vec::with_capacity(raw.len());
    out.extend_from_slice(prefix);
    if multipart {
        let mut parts = 0usize;
        while *input.first()? != 0 {
            let (bytes, tail) = header_with_limits(input, max_name_len, 4096, 1 << 20)?;
            out.extend_from_slice(&bytes);
            input = tail;
            parts += 1;
        }
        if parts == 0 {
            return None;
        }
        out.extend_from_slice(input);
    } else {
        let (bytes, tail) = header_with_limits(input, max_name_len, 4096, 1 << 20)?;
        out.extend_from_slice(&bytes);
        out.extend_from_slice(tail);
    }
    (out.len() == raw.len()).then_some(out)
}

fn canonical(raw: &[u8]) -> Vec<u8> {
    let out = canonical_exr(raw).expect("valid EXR header");
    let (_, mut input) = raw.split_at(8);
    for _ in PARTS {
        let (_, tail) = header(input).expect("valid fixture header");
        input = tail;
    }
    assert_eq!(input[0], 0);
    let table = out.len() - input.len() + 1;
    assert_eq!(out[table..], raw[table..]);
    let mut next = table + 4 * 8;
    for (i, offset) in out[table..next].as_chunks::<8>().0.iter().enumerate() {
        assert_eq!(u64::from_le_bytes(*offset), next as u64);
        let word = |p| u32::from_le_bytes(out[p..p + 4].try_into().unwrap()) as usize;
        assert_eq!((word(next), word(next + 4)), (i / 2, (i % 2) * 16));
        next += 12 + word(next + 8);
    }
    assert_eq!(next, out.len());
    out
}

fn decode(bytes: &[u8]) {
    let image = read()
        .no_deep_data()
        .largest_resolution_level()
        .all_channels()
        .all_layers()
        .all_attributes()
        .pedantic()
        .from_buffered(Cursor::new(bytes))
        .unwrap();
    assert_eq!(image.layer_data.len(), PARTS.len());
    for (part, layer) in image.layer_data.iter().enumerate() {
        assert_eq!(layer.size, SIZE);
        assert_eq!(layer.attributes.layer_name, Some(Text::from(PARTS[part])));
        for (i, name) in FIELDS.iter().enumerate() {
            assert_eq!(
                layer.attributes.other[&Text::from(*name)],
                AttributeValue::I32((part * 10 + i) as i32)
            );
        }
        assert_eq!(layer.channel_data.list.len(), 3);
        for (c, ch) in layer.channel_data.list.iter().enumerate() {
            assert_eq!(ch.name, Text::from(["B", "G", "R"][c]));
            let expected = (0..SIZE.area()).map(|i| {
                let (r, g, b) = pixel(part, Vec2(i % SIZE.x(), i / SIZE.x()));
                [b, g, r][c].to_bits()
            });
            assert!(
                ch.sample_data
                    .values_as_f32()
                    .map(f32::to_bits)
                    .eq(expected)
            );
        }
    }
}

pub fn run() {
    let record = b"a\0int\0\x04\0\0\0\x04\0\0\0";
    let valid = [record.as_slice(), &[0]].concat();
    assert!(header(&valid).is_some());
    for n in 0..valid.len() {
        assert!(header(&valid[..n]).is_none());
    }
    assert!(header(&[record.as_slice(), &valid].concat()).is_none());
    assert!(header(b"a\0\0\0\0\0\0\0").is_none());
    assert!(header(b"a\0int\0\xff\xff\xff\xff\0").is_none());
    assert!(header(&[&[b'x'; 31][..], &valid].concat()).is_none());
    let mut many = Vec::new();
    for key in 1..=65 {
        many.push(key);
        many.extend_from_slice(&record[1..]);
    }
    many.push(0);
    assert!(header(&many).is_none());

    let mut hashes = BTreeSet::new();
    let mut reference = None;
    let runs = FIELDS.len() * 2;
    for seed in 0..runs {
        let child = Command::new(std::env::current_exe().unwrap())
            .arg(seed.to_string())
            .output()
            .unwrap();
        assert!(
            child.status.success(),
            "{}",
            String::from_utf8_lossy(&child.stderr)
        );
        hashes.insert(Sha256::digest(&child.stdout));
        let file = canonical(&child.stdout);
        assert_eq!(canonical(&file), file);
        decode(&file);
        assert_eq!(reference.get_or_insert_with(|| file.clone()), &file);
    }
    let file = reference.unwrap();
    println!(
        "FM4 {runs} processes: {} raw hashes, 1 canonical file, {} B, SHA256 {:x}",
        hashes.len(),
        file.len(),
        Sha256::digest(&file)
    );
    assert!(hashes.len() > 1, "raw header variation not observed");

    // Verify generalized canonical_exr on a 3-part, long-name (>32 chars), >64-attribute EXR.
    let part_names = ["beauty", "emission", "cryptomatte_object_layer_extra_long_name"];
    let mut long_variants = Vec::new();
    for perm in [false, true] {
        let make_layer = |p: usize| {
            let mut attrs = LayerAttributes::named(part_names[p]);
            let mut ids: Vec<usize> = (0..70).collect();
            if perm {
                ids.reverse();
            }
            for k in ids {
                let key = format!("sapphire_studio_render_attribute_long_key_{k:03}");
                attrs.other.insert(
                    Text::from(key.as_str()),
                    AttributeValue::I32((p * 100 + k) as i32),
                );
            }
            Layer::new(
                SIZE,
                attrs,
                Encoding::SMALL_LOSSLESS,
                SpecificChannels::rgb(move |px| pixel(p, px)),
            )
        };
        let image = Image::empty(ImageAttributes::with_size(SIZE))
            .with_layer(make_layer(0))
            .with_layer(make_layer(1))
            .with_layer(make_layer(2));
        let mut buf = Cursor::new(Vec::new());
        image.write().non_parallel().to_buffered(&mut buf).unwrap();
        long_variants.push(canonical_exr(buf.get_ref()).expect("general 3-part long-name EXR"));
    }
    assert_eq!(long_variants[0], long_variants[1]);
    // PROTO-M11: verify reserved EXR flag bits, tiled+multipart (0x12), and tiled+deep (0x0a) are rejected.
    for bad_flag in [0x01u8, 0x20, 0x40, 0x80, 0x12, 0x0a, 0x0e] {
        let mut tampered = long_variants[0].clone();
        tampered[5] = bad_flag;
        assert!(
            canonical_exr(&tampered).is_none(),
            "expected invalid EXR flags {bad_flag:#04x} to be rejected"
        );
    }
    println!(
        "FM4 generalized 3-part long-name (70 attrs/part) EXR canonicalized: {} B, identical=true",
        long_variants[0].len()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_long_3part_exr(reverse_attrs: bool) -> Vec<u8> {
        let part_names = ["beauty", "emission", "cryptomatte_object_layer_extra_long_name"];
        let make_layer = |p: usize| {
            let mut attrs = LayerAttributes::named(part_names[p]);
            let mut ids: Vec<usize> = (0..70).collect();
            if reverse_attrs {
                ids.reverse();
            }
            for k in ids {
                let key = format!("sapphire_studio_render_attribute_long_key_{k:03}");
                attrs.other.insert(
                    Text::from(key.as_str()),
                    AttributeValue::I32((p * 100 + k) as i32),
                );
            }
            Layer::new(
                SIZE,
                attrs,
                Encoding::SMALL_LOSSLESS,
                SpecificChannels::rgb(move |px| pixel(p, px)),
            )
        };
        let image = Image::empty(ImageAttributes::with_size(SIZE))
            .with_layer(make_layer(0))
            .with_layer(make_layer(1))
            .with_layer(make_layer(2));
        let mut buf = Cursor::new(Vec::new());
        image.write().non_parallel().to_buffered(&mut buf).unwrap();
        buf.into_inner()
    }

    #[test]
    fn fm4_header_validator_rejects_malformed_and_oversized_records() {
        let record = b"a\0int\0\x04\0\0\0\x04\0\0\0";
        let valid = [record.as_slice(), &[0]].concat();
        assert!(header(&valid).is_some());
        for n in 0..valid.len() {
            assert!(header(&valid[..n]).is_none(), "truncated length {n} accepted");
        }
        assert!(header(&[record.as_slice(), &valid].concat()).is_none());
        assert!(header(b"a\0\0\0\0\0\0\0").is_none());
        assert!(header(b"a\0int\0\xff\xff\xff\xff\0").is_none());
        assert!(header(&[&[b'x'; 31][..], &valid].concat()).is_none());

        let mut many = Vec::new();
        for key in 1..=65 {
            many.push(key);
            many.extend_from_slice(&record[1..]);
        }
        many.push(0);
        assert!(header(&many).is_none());
    }

    #[test]
    fn fm4_deterministic_canonical_exr_and_roundtrip_decode() {
        let mut raw_hashes = BTreeSet::new();
        let mut reference: Option<Vec<u8>> = None;
        for seed in 0..FIELDS.len() * 2 {
            let raw = build_fixture_bytes(seed);
            raw_hashes.insert(Sha256::digest(&raw));
            let canon = canonical(&raw);
            assert_eq!(canonical(&canon), canon);
            decode(&canon);
            assert_eq!(reference.get_or_insert_with(|| canon.clone()), &canon);
        }
        assert!(raw_hashes.len() > 1, "raw EXR header variation not observed");
    }

    #[test]
    fn fm4_generalized_3part_long_name_canonical_exr_roundtrip() {
        let raw_a = build_long_3part_exr(false);
        let raw_b = build_long_3part_exr(true);
        assert_ne!(raw_a, raw_b, "reversed attribute order must differ before canonicalization");

        let canon_a = canonical_exr(&raw_a).expect("canonicalize forward 3-part long EXR");
        let canon_b = canonical_exr(&raw_b).expect("canonicalize reversed 3-part long EXR");
        assert_eq!(canon_a.len(), raw_a.len());
        assert_eq!(canon_a, canon_b);
        assert_eq!(canonical_exr(&canon_a), Some(canon_a.clone()));

        let image = read()
            .no_deep_data()
            .largest_resolution_level()
            .all_channels()
            .all_layers()
            .all_attributes()
            .pedantic()
            .from_buffered(Cursor::new(&canon_a))
            .expect("pedantic EXR decode after canonicalization");
        assert_eq!(image.layer_data.len(), 3);
        for (p, layer) in image.layer_data.iter().enumerate() {
            assert_eq!(layer.size, SIZE);
            for k in 0..70 {
                let key = format!("sapphire_studio_render_attribute_long_key_{k:03}");
                assert_eq!(
                    layer.attributes.other[&Text::from(key.as_str())],
                    AttributeValue::I32((p * 100 + k) as i32)
                );
            }
            for (c, ch) in layer.channel_data.list.iter().enumerate() {
                let expected = (0..SIZE.area()).map(|i| {
                    let (r, g, b) = pixel(p, Vec2(i % SIZE.x(), i / SIZE.x()));
                    [b, g, r][c].to_bits()
                });
                assert!(ch.sample_data.values_as_f32().map(f32::to_bits).eq(expected));
            }
        }
    }

    #[test]
    fn fm4_canonical_exr_rejects_invalid_magic_flags_and_truncation() {
        let valid = build_long_3part_exr(false);
        assert!(canonical_exr(&valid[..7]).is_none());

        let mut bad_magic = valid.clone();
        bad_magic[0] = 0x00;
        assert!(canonical_exr(&bad_magic).is_none());

        for bad_flag in [0x01u8, 0x20, 0x40, 0x80, 0x12, 0x0a, 0x0e, 0x1a] {
            let mut tampered = valid.clone();
            tampered[5] = bad_flag;
            assert!(
                canonical_exr(&tampered).is_none(),
                "invalid EXR flags {bad_flag:#04x} must be rejected"
            );
        }

        // Empty multipart (flags = 0x10 with immediate zero terminator).
        let empty_mp = [0x76u8, 0x2f, 0x31, 0x01, 2, 0x10, 0, 0, 0];
        assert!(canonical_exr(&empty_mp).is_none());
    }

    #[test]
    fn fm4_canonical_exr_rejects_tiled_deep_data_flags() {
        let mut raw = Vec::from([0x76u8, 0x2f, 0x31, 0x01, 2, 0x08, 0, 0]);
        raw.extend_from_slice(b"z\0int\0\x04\0\0\0\x01\0\0\0");
        raw.extend_from_slice(b"a\0int\0\x04\0\0\0\x02\0\0\0");
        raw.push(0);

        // Single-part deep scanline (0x08) is valid in OpenEXR v2 and canonicalizes cleanly.
        assert!(canonical_exr(&raw).is_some());

        // Single-part tiled + deep data (0x0a) and with long names (0x0e) are mutually exclusive.
        for bad_flag in [0x0au8, 0x0e] {
            let mut bad = raw.clone();
            bad[5] = bad_flag;
            assert!(
                canonical_exr(&bad).is_none(),
                "tiled+deep EXR flags {bad_flag:#04x} must be rejected"
            );
        }
    }
}
