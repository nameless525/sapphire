// Offline regression checks. Only the executables collect fresh GPU evidence.
use super::*;

fn survey_path() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../apple_m5.csv")
}

#[test]
fn transfer_and_allocation_use_the_same_extent() {
    assert_eq!(SIGNED_REQUEST, 161_280);
    assert_eq!(m7_metal_backend::STRIP_OFFSET, 154_624);
    assert_eq!(m7_metal_backend::STRIP_BYTES, 4096);
    let csv = std::fs::read_to_string(survey_path()).unwrap();
    let rows = survey::parse(&csv);
    let bank = &rows.textures["rf1_bank32"].desc;
    assert_eq!(bank.format, wgpu::TextureFormat::Rgb9e5Ufloat);
    assert_eq!(
        bank.size,
        wgpu::Extent3d {
            width: 32,
            height: 8,
            depth_or_array_layers: 128
        }
    );
    assert_eq!(bank.mip_level_count, 1);
    assert_eq!(
        rows.textures["rf1_cube"].desc.size.depth_or_array_layers,
        24
    );
    assert_eq!(
        rows.textures["rf1_cube"].view,
        Some(wgpu::TextureViewDimension::CubeArray)
    );
    assert_eq!(rows.buffer_bytes, 163_840);
}

#[test]
#[should_panic(expected = "duplicate cr3_shared")]
fn duplicate_input_fails() {
    let csv = std::fs::read_to_string(survey_path()).unwrap();
    let row = csv.lines().find(|s| s.starts_with("cr3_shared,")).unwrap();
    survey::parse(&format!("{}\n{row}", csv.trim_end()));
}

#[test]
fn m5_record_matches_native_sizes_and_stress_counters() {
    let csv = std::fs::read_to_string(survey_path()).unwrap();
    let mut rows = survey::parse(&csv);
    let log = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("apple_m5.txt"))
        .unwrap();
    let mut groups = BTreeSet::new();
    let mut steps = Vec::new();
    for line in log.lines() {
        let v: Vec<_> = line.split(',').collect();
        let n = |i: usize| v[i].parse::<i64>().unwrap();
        match v[0] {
            "texture" if v[1] != "id" => {
                let row = rows.textures.remove(v[1]).unwrap();
                assert_eq!((n(2), n(3), n(4)), (row.expected, row.expected, 0));
            }
            "set" if v[1] != "bank" => {
                steps.push(n(9));
                assert_eq!(n(6), steps.len() as i64);
                assert_eq!(n(10), steps.iter().sum::<i64>());
                assert_eq!(n(11), n(7) + n(8) + HOST_MODEL);
            }
            "peak" if v[1] != "bank" => {
                assert!(groups.insert(v[1..6].to_vec()));
                assert_eq!(n(5), steps.len() as i64);
                assert_eq!(n(6), steps.iter().sum::<i64>());
                assert_eq!(n(7), *steps.iter().max().unwrap());
                assert_eq!(n(9), n(7) + HOST_MODEL);
                assert_eq!(v[10], decision(n(9), LIMIT));
                if v[2].starts_with("rf1_strip_") {
                    if steps.len() == STRESS {
                        assert_eq!(steps, [655360; STRESS]);
                        assert_eq!(v[10], "unproven");
                    } else {
                        assert_eq!(v[10], "reject");
                    }
                } else if steps.len() == STRESS {
                    assert_eq!(v[10], "reject");
                }
                steps.clear();
            }
            _ => (),
        }
    }
    assert!(rows.textures.is_empty());
    assert!(steps.is_empty());
    assert_eq!(groups.len(), 2 * 2 * 2 * 3 + 2 * 2 * 2);
}

#[test]
fn packed_capture_and_copy_extents() {
    let csv = std::fs::read_to_string(survey_path()).unwrap();
    let rows = survey::parse(&csv);
    for (name, width) in [("rf1_strip_r11", 33), ("rf1_strip_rgba16", 32)] {
        let (depth, pack) = attachment_ids(name);
        let color = &rows.textures[name].desc;
        let depth = &rows.textures[depth].desc;
        let pack = &rows.textures[pack].desc;
        assert_eq!(color.size, depth.size);
        assert_eq!((depth.size.width, depth.size.height), (width, 33));
        assert_eq!(depth.format, wgpu::TextureFormat::Depth16Unorm);
        assert!(
            depth
                .usage
                .contains(wgpu::TextureUsages::TRANSIENT_ATTACHMENT)
        );
        assert_eq!(pack.format, wgpu::TextureFormat::R32Uint);
        assert!(pack.usage.contains(wgpu::TextureUsages::COPY_SRC));
        assert_eq!((pack.size.width, pack.size.height), (175, 9));
    }
}
