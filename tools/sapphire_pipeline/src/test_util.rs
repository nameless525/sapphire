//! Test helpers.

use std::path::{Path, PathBuf};

use sapphire_assets::material::AnimeCharacterMaterial;
use sapphire_serialize::cooked::AlignedVec;

use crate::mesh::ImportedMaterial;

/// An imported material slot named `name`, with the default generated material.
pub(crate) fn material(name: &str) -> ImportedMaterial {
    ImportedMaterial { name: name.to_owned(), generated: AnimeCharacterMaterial::default() }
}

/// The file at `path`, in memory aligned as cooked data must be.
pub(crate) fn read_aligned(path: &Path) -> AlignedVec {
    let mut bytes = AlignedVec::new();
    bytes.extend_from_slice(&std::fs::read(path).expect("read a cooked file"));
    bytes
}

/// A uniquely named scratch directory that is removed on drop.
pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("sapphire_pipeline-{}-{name}", std::process::id()));
        // A previous run with the same PID may have left it behind.
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create scratch directory");
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether two f32s generated on different platforms agree: within a millionth, relative to
/// their size but at least 1 (generated geometry is in meters, normals, colors and texture
/// coordinates within 0 to 1). Look-dev's generated content holds to it.
///
/// Generated content is built and painted with `sin`, `cos`, `exp`, `atan2` and `powf`, which each
/// platform's libm rounds its own way (glibc's and MSVC's against Apple's), so tests that compare
/// committed generated files with their generator's output allow float rounding and nothing more:
/// they take this, or a tolerance of their own that their content needs, as `agree`.
pub(crate) fn floats_agree(a: f64, b: f64) -> bool {
    a.is_finite() && b.is_finite() && (a - b).abs() <= 1e-6 * a.abs().max(b.abs()).max(1.0)
}

/// What a float of a generated GLB holds, which decides how far another platform's libm can
/// move it ([`assert_glb_matches`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FloatKind {
    /// A component of a unit direction: a `NORMAL` or `TANGENT` attribute, or a morph target's
    /// change to one. Generators find directions from differences between nearby surface points,
    /// which multiply libm's rounding, and the error is absolute in the unit vector.
    Direction,
    /// Anything else: positions, texture coordinates, colors, weights, morph targets' position
    /// changes.
    Value,
}

/// Every accessor's [`FloatKind`], by index.
fn float_kinds(document: &gltf::Document) -> Vec<FloatKind> {
    let mut kinds = vec![FloatKind::Value; document.accessors().count()];
    for primitive in document.meshes().flat_map(|mesh| mesh.primitives()) {
        for (semantic, accessor) in primitive.attributes() {
            if matches!(semantic, gltf::Semantic::Normals | gltf::Semantic::Tangents) {
                kinds[accessor.index()] = FloatKind::Direction;
            }
        }
        for target in primitive.morph_targets() {
            for accessor in target.normals().into_iter().chain(target.tangents()) {
                kinds[accessor.index()] = FloatKind::Direction;
            }
        }
    }
    kinds
}

/// Asserts two JSON values are the same but for float rounding (by `agree`): integers, strings
/// and the structure exactly.
pub(crate) fn assert_json_matches(
    path: &str,
    committed: &serde_json::Value,
    generated: &serde_json::Value,
    agree: &dyn Fn(f64, f64) -> bool,
) {
    use serde_json::Value;
    match (committed, generated) {
        (Value::Number(a), Value::Number(b)) if a.is_f64() || b.is_f64() => {
            let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
            assert!(a.is_finite() && b.is_finite() && agree(a, b), "{path}: committed {a}, generated {b}");
        }
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{path}: array length");
            for (index, (a, b)) in a.iter().zip(b).enumerate() {
                assert_json_matches(&format!("{path}[{index}]"), a, b, agree);
            }
        }
        (Value::Object(a), Value::Object(b)) => {
            assert!(a.keys().eq(b.keys()), "{path}: keys {:?} against {:?}", a.keys(), b.keys());
            for (key, a) in a {
                assert_json_matches(&format!("{path}.{key}"), a, &b[key], agree);
            }
        }
        (a, b) => assert_eq!(a, b, "{path}"),
    }
}

/// Asserts two GLBs hold the same glTF but for float rounding: the JSON chunk alike but for
/// its floats (the accessors' bounds), and the binary chunk alike byte for byte but in the
/// elements of `F32` accessors, whose floats may differ as `agree` allows for their kind (an
/// accessor's bounds by its own). Indices and every other integer match exactly. A failure
/// names how many floats disagree and the furthest off, with its byte, accessor and kind, so one
/// CI run shows the whole spread.
pub(crate) fn assert_glb_matches(
    name: &str,
    committed: &[u8],
    generated: &[u8],
    agree: fn(FloatKind, f64, f64) -> bool,
) {
    let (a, b) = (gltf::Glb::from_slice(committed).unwrap(), gltf::Glb::from_slice(generated).unwrap());
    let json = |glb: &gltf::Glb<'_>| serde_json::from_slice::<serde_json::Value>(&glb.json).unwrap();
    let (mut a_json, mut b_json) = (json(&a), json(&b));
    // Kinds by the generated file's accessors: the JSON must match, so they're the committed's.
    let document = gltf::Gltf::from_slice(generated).unwrap();
    let kinds = float_kinds(&document);
    let (a_accessors, b_accessors) = (a_json["accessors"].take(), b_json["accessors"].take());
    assert_json_matches(name, &a_json, &b_json, &|a, b| agree(FloatKind::Value, a, b));
    match (a_accessors.as_array(), b_accessors.as_array()) {
        (Some(a), Some(b)) => {
            assert_eq!(a.len(), b.len(), "{name}: accessor count");
            for (index, ((a, b), &kind)) in a.iter().zip(b).zip(&kinds).enumerate() {
                assert_json_matches(&format!("{name}.accessors[{index}]"), a, b, &|a, b| agree(kind, a, b));
            }
        }
        _ => assert_eq!(a_accessors, b_accessors, "{name}: accessors"),
    }
    let (a, b) = (a.bin.expect("a binary chunk"), b.bin.expect("a binary chunk"));
    assert_eq!(a.len(), b.len(), "{name}: binary chunk length");
    // Which accessor owns each aligned f32 word. Generated accessors are dense and four-byte
    // aligned: prove that before replacing the original byte-coverage map with word coverage.
    let mut float = vec![None; b.len().div_ceil(4)];
    for accessor in document.accessors() {
        if accessor.data_type() != gltf::accessor::DataType::F32 {
            continue;
        }
        let view = accessor.view().expect("generated accessors are dense");
        let stride = view.stride().unwrap_or(accessor.size());
        assert!(accessor.sparse().is_none(), "generated accessors are dense");
        assert_eq!(view.offset() % 4, 0, "{name}: float view alignment");
        assert_eq!(accessor.offset() % 4, 0, "{name}: float accessor alignment");
        assert_eq!(stride % 4, 0, "{name}: float stride alignment");
        assert_eq!(accessor.size() % 4, 0, "{name}: float element alignment");
        for element in 0..accessor.count() {
            let start = element
                .checked_mul(stride)
                .and_then(|offset| offset.checked_add(view.offset()))
                .and_then(|offset| offset.checked_add(accessor.offset()))
                .expect("float offset fits");
            let end = start.checked_add(accessor.size()).expect("float span fits");
            assert!(end <= b.len(), "{name}: float accessor lies past its binary chunk");
            float[start / 4..end / 4].fill(Some(accessor.index()));
        }
    }
    // F32 elements are 4-byte aligned in the chunk, so its words line up with their floats.
    let (mut disagree, mut furthest) = (0, None::<(f64, usize, f64, f64)>);
    for (index, (a, b)) in a.chunks(4).zip(b.chunks(4)).enumerate() {
        let at = index * 4;
        if a == b {
            if float[index].is_some() {
                let value = f32::from_le_bytes(a.try_into().expect("float words have four bytes"));
                assert!(value.is_finite(), "{name}: non-finite float at byte {at}");
            }
            continue;
        }
        assert!(float[index].is_some(), "{name}: byte {at} differs outside the floats");
        let word = |bytes: &[u8]| f64::from(f32::from_le_bytes(bytes.try_into().unwrap()));
        let (a, b) = (word(a), word(b));
        if !(a.is_finite() && b.is_finite() && agree(kinds[float[index].expect("checked above")], a, b)) {
            disagree += 1;
            if furthest.is_none_or(|(off, ..)| (a - b).abs() > off) {
                furthest = Some(((a - b).abs(), at, a, b));
            }
        }
    }
    if let Some((off, at, a, b)) = furthest {
        let accessor = float[at / 4].expect("checked above");
        let kind = kinds[accessor];
        panic!(
            "{name}: {disagree} floats disagree; the furthest, {off:e} off, at byte {at} (accessor \
             {accessor}, {kind:?}): committed {a}, generated {b}"
        );
    }
}

/// Asserts two PNGs hold the same image to within one code value a channel: an f32 a few
/// ulps off can round to the next 8-bit value.
pub(crate) fn assert_png_matches(name: &str, committed: &[u8], generated: &[u8]) {
    let decode = |bytes: &[u8]| image::load_from_memory(bytes).unwrap().to_rgba8();
    let (a, b) = (decode(committed), decode(generated));
    assert_eq!(a.dimensions(), b.dimensions(), "{name}: size");
    let (off, beyond) = a.as_raw().iter().zip(b.as_raw()).fold((0u8, 0usize), |(worst, count), (&a, &b)| {
        let off = a.abs_diff(b);
        (worst.max(off), count + usize::from(off > 1))
    });
    assert!(off <= 1, "{name}: {beyond} channels more than one code value off, the furthest {off}");
}

/// Asserts two text documents (RON) are the same but for float rounding: the text between their
/// floating tokens exactly, and floating tokens as `agree` allows. Quoted identities, comments
/// and integer fields remain exact.
pub(crate) fn assert_text_matches(
    name: &str,
    committed: &[u8],
    generated: &[u8],
    agree: fn(f64, f64) -> bool,
) {
    let (a, b) = (std::str::from_utf8(committed).unwrap(), std::str::from_utf8(generated).unwrap());
    let (a, b) = (numbers_and_text(a), numbers_and_text(b));
    for (index, (a, b)) in a.iter().zip(&b).enumerate() {
        match (a, b) {
            (TextPiece::Float(a), TextPiece::Float(b)) => match (a.parse::<f64>(), b.parse::<f64>()) {
                (Ok(x), Ok(y)) => assert!(
                    x.is_finite() && y.is_finite() && agree(x, y),
                    "{name}: number {index}: committed {a}, generated {b}"
                ),
                _ => assert_eq!(a, b, "{name}: the documents differ"),
            },
            _ => assert_eq!(a, b, "{name}: the documents differ"),
        }
    }
    assert_eq!(a.len(), b.len(), "{name}: one document goes on where the other ends");
}

#[derive(Debug, PartialEq, Eq)]
enum TextPiece<'a> {
    Float(&'a str),
    Exact(&'a str),
}

/// `text` cut into floating tokens and exact text. Quoted strings (including RON raw
/// strings), comments and integers never participate in tolerant numeric comparison.
fn numbers_and_text(text: &str) -> Vec<TextPiece<'_>> {
    let bytes = text.as_bytes();
    let (mut pieces, mut start, mut index) = (Vec::new(), 0, 0);
    while index < bytes.len() {
        // Quoted identities and comments are exact text, including numeric-looking contents.
        if bytes[index] == b'r' {
            let mut quote = index + 1;
            while bytes.get(quote) == Some(&b'#') {
                quote += 1;
            }
            if bytes.get(quote) == Some(&b'"') {
                let hashes = quote - index - 1;
                index = quote + 1;
                while index < bytes.len() {
                    if bytes[index] == b'"'
                        && bytes
                            .get(index + 1..index + 1 + hashes)
                            .is_some_and(|tail| tail.iter().all(|&b| b == b'#'))
                    {
                        index += hashes + 1;
                        break;
                    }
                    index += 1;
                }
                continue;
            }
        }
        if bytes[index] == b'"' {
            index += 1;
            while index < bytes.len() {
                match bytes[index] {
                    b'\\' => index = (index + 2).min(bytes.len()),
                    b'"' => {
                        index += 1;
                        break;
                    }
                    _ => index += 1,
                }
            }
            continue;
        }
        if bytes[index..].starts_with(b"//") {
            index += bytes[index..].iter().position(|&b| b == b'\n').unwrap_or(bytes.len() - index);
            continue;
        }
        if bytes[index..].starts_with(b"/*") {
            let mut depth = 1;
            index += 2;
            while index < bytes.len() && depth > 0 {
                if bytes[index..].starts_with(b"/*") {
                    depth += 1;
                    index += 2;
                } else if bytes[index..].starts_with(b"*/") {
                    depth -= 1;
                    index += 2;
                } else {
                    index += 1;
                }
            }
            continue;
        }
        let after_word = index > 0 && (bytes[index - 1].is_ascii_alphanumeric() || bytes[index - 1] == b'_');
        let digit_at = |i: usize| bytes.get(i).is_some_and(u8::is_ascii_digit);
        let starts = !after_word && (digit_at(index) || (bytes[index] == b'-' && digit_at(index + 1)));
        if !starts {
            index += 1;
            continue;
        }
        let number = index;
        index += 1;
        while index < bytes.len() && (bytes[index].is_ascii_digit() || b".eE+-".contains(&bytes[index])) {
            // A sign only right after an exponent's `e`.
            if b"+-".contains(&bytes[index]) && !b"eE".contains(&bytes[index - 1]) {
                break;
            }
            index += 1;
        }
        // Integer fields describe counts and identities; only floating tokens admit rounding.
        if bytes[number..index].iter().any(|b| b".eE".contains(b)) {
            pieces.push(TextPiece::Exact(&text[start..number]));
            pieces.push(TextPiece::Float(&text[number..index]));
            start = index;
        }
    }
    pieces.push(TextPiece::Exact(&text[start..]));
    pieces
}

#[test]
fn text_matches_up_to_float_rounding() {
    let committed = br#"(color: (0.45, -0.4, 1e-5), id: "4f6b2c1e-8a3d", mask: "masks/h_010.png")"#;
    let rounded =
        br#"(color: (0.45000002, -0.39999998, 0.00001), id: "4f6b2c1e-8a3d", mask: "masks/h_010.png")"#;
    assert_text_matches("rounded", committed, rounded, floats_agree);
    let edits: [&[u8]; 4] = [
        br#"(color: (0.46, -0.4, 1e-5), id: "4f6b2c1e-8a3d", mask: "masks/h_010.png")"#,
        br#"(color: (0.45, -0.4, 1e-5), id: "4f6b2c1e-8a3e", mask: "masks/h_010.png")"#,
        br#"(color: (0.45, -0.4, 1e-5), id: "4f6b2c1e-8a3d", mask: "masks/h_011.png")"#,
        br#"(color: (0.45, -0.4, 1e-5), id: "4f6b2c1e-8a3d", mask: "masks/h_010.png", extra: 1)"#,
    ];
    for edited in edits {
        let caught =
            std::panic::catch_unwind(|| assert_text_matches("edited", committed, edited, floats_agree));
        assert!(caught.is_err(), "{}", String::from_utf8_lossy(edited));
    }
}

#[test]
fn glbs_match_by_float_kind() {
    use crate::gltf_writer::{Geometry, GltfWriter, MorphGeometry};
    // One triangle, its first normal and position moved by `normal` and `position`, and its
    // morph target's first normal change by `morph`.
    let glb = |normal: f32, position: f32, morph: f32| {
        let mut geometry = Geometry::default();
        for (x, z) in [(position, 0.0), (1.0, 0.0), (0.0, 1.0)] {
            geometry.positions.push([x, 0.0, z]);
            geometry.normals.push([0.0, 1.0, 0.0]);
            geometry.uvs.push([x, z]);
        }
        geometry.normals[0][0] = normal;
        let mut target = MorphGeometry { positions: vec![[0.0; 3]; 3], normals: vec![[0.0; 3]; 3] };
        target.normals[0][2] = morph;
        geometry.targets.push(target);
        geometry.indices.extend([0, 2, 1]);
        let mut gltf = GltfWriter::default();
        let mesh = gltf.add_mesh("Triangle", &[(&geometry, None)]);
        let root = gltf.add_node(serde_json::json!({ "name": "Triangle", "mesh": mesh }));
        gltf.add_root(root);
        gltf.to_glb()
    };
    // Directions within a hundredth, anything else within a millionth.
    let agree =
        |kind, a: f64, b: f64| (a - b).abs() <= if kind == FloatKind::Direction { 1e-2 } else { 1e-6 };
    let committed = glb(0.0, 0.0, 0.0);
    assert_glb_matches("directions", &committed, &glb(0.005, 0.0, 0.005), agree);
    for value in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
        let invalid = glb(value, 0.0, 0.0);
        for reference in [&committed, &invalid] {
            assert!(
                std::panic::catch_unwind(|| assert_glb_matches("nonfinite", reference, &invalid, agree))
                    .is_err()
            );
        }
    }
    // A position moved more than a millionth fails, as do directions moved more than a hundredth.
    // The position's move also moves its accessor's bounds.
    for (normal, position, morph) in [(0.0, 1e-5, 0.0), (0.0, -1e-5, 0.0), (0.02, 0.0, 0.0), (0.0, 0.0, 0.02)]
    {
        let caught = std::panic::catch_unwind(|| {
            assert_glb_matches("moved", &committed, &glb(normal, position, morph), agree);
        });
        assert!(caught.is_err(), "normal {normal}, position {position}, morph {morph}");
    }
}

#[test]
fn generated_comparison_refuses_nonfinite_and_numeric_identities() {
    for (a, b) in
        [(0.0, f64::INFINITY), (f64::NEG_INFINITY, 0.0), (f64::NAN, 0.0), (f64::INFINITY, f64::INFINITY)]
    {
        assert!(!floats_agree(a, b));
    }
    for (a, b) in [
        (br#"(id: "123456780000")"#.as_slice(), br#"(id: "123456780001")"#.as_slice()),
        (b"(count: 123456780000)", b"(count: 123456780001)"),
        (b"123456780000", b"123456780001"),
        (br##"(id: r#"value "123456780000.0""#)"##, br##"(id: r#"value "123456780001.0""#)"##),
        (b"(value: 1.0 /*123456780000*/)", b"(value: 1.0 /*123456780001*/)"),
    ] {
        assert!(std::panic::catch_unwind(|| assert_text_matches("identity", a, b, floats_agree)).is_err());
    }
}

/// A PNG declaring `width × height` 8-bit gray, with an empty IDAT: a few dozen bytes whose
/// header passes for an image of any size, as a hostile or broken file's can.
pub(crate) fn png_header(width: u32, height: u32) -> Vec<u8> {
    fn crc(bytes: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }
    let chunk = |png: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]| {
        png.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = png.len();
        png.extend_from_slice(kind);
        png.extend_from_slice(data);
        let crc = crc(&png[start..]);
        png.extend_from_slice(&crc.to_be_bytes());
    };
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 0, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &header);
    chunk(&mut png, b"IDAT", &[]);
    chunk(&mut png, b"IEND", &[]);
    png
}
