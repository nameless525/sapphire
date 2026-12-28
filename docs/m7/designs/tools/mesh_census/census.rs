//! Offline experiment. Compile only in a disposable copy of the pinned sapphire_pipeline.
use sapphire_assets::mesh::{AlignedVec, Mesh, PositionFormat, Submesh as SourcePart};
use sapphire_pipeline::index::AssetIndex;
use std::{hint::black_box, path::Path, time::Instant};

#[cfg(not(target_endian = "little"))]
compile_error!("the direct copy control requires a little-endian host");

mod kernel;
mod reserve;
use kernel::{Mode::*, *};

fn load(root: &Path) -> Vec<Row> {
    let index = AssetIndex::read(&root.join("index.json")).unwrap();
    assert_eq!(index.cook, "mobile");
    let mut rows = Vec::new();
    let mut hash = blake3::Hasher::new();
    let mut total = 0;
    for (id, entry) in index.assets {
        if entry.kind != "mesh" {
            continue;
        }
        let info = entry.mesh.unwrap();
        let file = std::fs::read(root.join(&entry.output)).unwrap();
        assert_eq!(file.len() as u64, entry.bytes);
        total += entry.bytes;
        let mut aligned = AlignedVec::<16>::with_capacity(file.len());
        aligned.extend_from_slice(&file);
        let archive = Mesh::read(&aligned).unwrap();
        let mesh = archive.to_mesh().unwrap();
        assert_eq!(archive.index_bytes(), bytemuck::cast_slice::<u32, u8>(&mesh.indices));
        hash.update(&id.to_bytes());
        hash.update(&entry.bytes.to_le_bytes());
        hash.update(&file);
        let s = &archive.streams;
        assert!(s.len() <= 1 << 24);
        let mut streams = [0; 9];
        let stream_sizes = [s.position_bytes().len(), s.shading_bytes().len(), s.surface_bytes().len()];
        let kind = if archive.deforms() {
            let influences = archive.skin.as_ref().map_or(0, |skin| skin.influences.as_bytes().len());
            let morph = if mesh.morph_targets.is_empty() {
                0
            } else {
                (s.len() + 1) * 4 + mesh.morph_deltas.len() * 16
            };
            streams[DEFORM] = stream_sizes.iter().sum::<usize>() + influences + morph;
            "animated"
        } else {
            let slab = if s.position_format() == PositionFormat::Unorm16 { 0 } else { 3 };
            streams[slab..slab + 3].copy_from_slice(&stream_sizes);
            streams[FOLIAGE] = s.foliage_bytes().len();
            if streams[FOLIAGE] > 0 { "foliage" } else { "fixed" }
        };
        let mut draws = Vec::new();
        assert_eq!(info.levels.len(), mesh.lods.len());
        for (lod, audit) in mesh.lods.iter().zip(&info.levels) {
            assert!(lod.vertex_count >= audit.vertices); // The audit may count only referenced vertices.
            assert_eq!(lod.error.to_bits(), audit.error.to_bits());
            assert_eq!(lod.submeshes.iter().map(|s| s.index_count / 3).sum::<u32>(), audit.triangles);
            let mut used = 0;
            for base in &mesh.lods[0].submeshes {
                let part = match lod.submeshes.iter().find(|d| d.material == base.material) {
                    Some(d) => {
                        used += 1;
                        *d
                    }
                    None => SourcePart { index_count: 0, ..*base },
                };
                draws.push(Draw {
                    part: Submesh {
                        first_index: part.first_index,
                        index_count: part.index_count,
                        material: part.material,
                    },
                    prefix: lod.vertex_count,
                    origin: 0,
                });
            }
            assert_eq!(used, lod.submeshes.len());
            let order = &mesh.lods[0].submeshes;
            for (draw, base) in draws[draws.len() - order.len()..].iter().zip(order) {
                assert_eq!(draw.part.material, base.material);
            }
        }
        if let Some(part) = mesh.proxy {
            draws.push(Draw {
                part: Submesh {
                    first_index: part.first_index,
                    index_count: part.index_count,
                    material: part.material,
                },
                prefix: mesh.lods.last().unwrap().vertex_count,
                origin: 0,
            });
        }
        let wide = s.len() > LIMIT as usize; // Mesh::read validates every value against this count.
        assert_eq!(wide, mesh.indices.iter().any(|&v| v >= LIMIT)); // this particular corpus
        // In this census even the zero-origin lists are partitions. Check this
        // independently of material order before using draws as a byte oracle.
        let mut physical = draws.clone();
        physical.sort_by_key(|d| d.part.first_index);
        assert!(plan(&mesh.indices, &mut physical), "unsupported {}", entry.output);
        if wide {
            assert_eq!(kind, "fixed");
            assert!(plan(&mesh.indices, &mut draws));
            let span = draws
                .iter()
                .map(|d| {
                    let ix = &mesh.indices[d.range()];
                    ix.iter().max().unwrap() - ix.iter().min().unwrap() + 1
                })
                .max()
                .unwrap();
            println!("wide={} vertices={} draws={} largest_span={span}", entry.output, s.len(), draws.len());
        }
        rows.push(Row {
            words: mesh.indices,
            draws,
            kind,
            levels: mesh.lods.len(),
            skin: mesh.skin.is_some(),
            morph: !mesh.morph_targets.is_empty(),
            proxy: mesh.proxy.is_some(),
            wide,
            streams,
        });
    }
    assert_eq!(rows.len(), index.kinds["mesh"].assets as usize);
    assert_eq!(total, index.kinds["mesh"].bytes);
    let digest = hash.finalize().to_hex();
    println!("archive_bytes={total} blake3={digest}");
    assert_eq!(
        digest.as_str(),
        "cf4625448e612e989ae654ac10559327258609964895c93ba799b1a88913365c",
        "wrong mobile mesh corpus"
    );
    rows
}

// One compact ID-ordered upload per cooked asset, no frees. Staging decisions
// include all other MeshPool writes, in place() order. Bytes, not belt capacity.
fn measure(rows: &[&Row], mode: Mode) {
    let mut cap = INITIAL;
    let mut live = [0; 9];
    let mut copy = [0; 9];
    let mut retained = 0;
    let mut staged = Traffic::default();
    let mut control = Traffic::default();
    let (mut changed, mut reserved_queue, mut pad, mut field) = (0, 0, 0, 0);
    for row in rows {
        field += match mode {
            Original => 0,
            Mixed => 4,
            Rebased => 4 * row.draws.len(),
        };
        pad += row.bytes(mode) - row.words.len() * (if row.narrow(mode) { 2 } else { 4 });
        for i in ORDER {
            let bytes = if i == INDEX { row.bytes(mode) } else { row.streams[i] };
            if bytes == 0 {
                continue;
            }
            let old = if i == INDEX { row.bytes(Original) } else { bytes };
            assert!(bytes <= old);
            let use_ring = control.write(old);
            if !use_ring {
                reserved_queue += bytes
            }
            changed += usize::from(use_ring != staged.write(bytes));
            let end = live[i] + bytes;
            if end > cap[i] {
                retained += cap[i];
                copy[i] += live[i];
                cap[i] = end.next_power_of_two();
            }
            live[i] = end;
        }
    }
    let whole = cap.iter().sum::<usize>();
    let payload = live.iter().sum::<usize>();
    assert_eq!(payload, staged.staged + staged.queue);
    println!(
        "{mode:?} idx={} pad={pad} metadata={field} idx_cap={} idx_copy={} payload={payload} cap={whole} copy={} cap_with_growth={} staged={} queue={} spills={} route_changes={changed} reserved_queue={reserved_queue}",
        live[INDEX],
        cap[INDEX],
        copy[INDEX],
        copy.iter().sum::<usize>(),
        whole + retained,
        staged.staged,
        staged.queue,
        staged.spills
    );
}

// Optional extra copy if the queue API needs a contiguous input instead of direct staging.
fn fill(rows: &[&Row], mode: Mode, bank: &mut [u8], spill: &[bool], scratch: &mut [u8]) {
    let mut offset = 0;
    for (i, row) in rows.iter().enumerate() {
        let end = offset + row.bytes(mode);
        let dst = &mut bank[offset..end];
        if row.narrow(mode) && !spill.is_empty() && spill[i] {
            let tmp = &mut scratch[..dst.len()];
            row.emit16(bytemuck::cast_slice_mut(tmp));
            dst.copy_from_slice(tmp);
        } else if row.narrow(mode) {
            row.emit16(bytemuck::cast_slice_mut(dst));
        } else {
            dst.copy_from_slice(bytemuck::cast_slice(&row.words));
        }
        offset = end;
    }
    assert_eq!(offset, bank.len());
}
fn bank(rows: &[&Row], mode: Mode) -> Vec<u32> {
    vec![u32::MAX; rows.iter().map(|r| r.bytes(mode) / 4).sum()]
}
fn verify(rows: &[&Row], mode: Mode, image: &[u8]) {
    let mut start = 0;
    let mut original_first = 0;
    for row in rows {
        if mode == Rebased {
            // Optional per-mesh binding offset also preserves the old global first_index.
            let binding = start - 2 * original_first;
            for d in &row.draws {
                let first = d.part.first_index as usize;
                assert_eq!(binding + 2 * (original_first + first), start + 2 * first);
            }
        }
        original_first += row.words.len();
        assert!(row.matches(mode, image, start));
        start += row.bytes(mode);
    }
    assert_eq!(start, image.len());
}
fn replay(rows: &[&Row]) {
    for mode in [Original, Mixed, Rebased] {
        let mut old = bank(rows, mode);
        fill(rows, mode, bytemuck::cast_slice_mut(&mut old), &[], &mut []);
        let reversed: Vec<_> = rows.iter().copied().rev().collect();
        let mut next = bank(&reversed, mode);
        fill(&reversed, mode, bytemuck::cast_slice_mut(&mut next), &[], &mut []);
        verify(&reversed, mode, bytemuck::cast_slice(&next));
        verify(rows, mode, bytemuck::cast_slice(&old)); // old readers keep their own placement
        let first = rows[0];
        old[0] ^= 1;
        assert!(!first.matches(mode, bytemuck::cast_slice(&old), 0));
        assert!(!first.matches(mode, bytemuck::cast_slice(&next), 2));
        let wide = rows.iter().find(|m| m.wide).unwrap();
        let mut at = 0;
        for r in rows {
            if r.wide {
                break;
            }
            at += r.bytes(mode);
        }
        assert!(!wide.matches(mode, bytemuck::cast_slice(&old), at + 12));
    }
}
// Optional paired in-process observation, already validated CPU sources. Also
// charge a separate full eligibility scan if it can't piggyback on validation.
fn bench(rows: &[&Row]) {
    let modes = [Original, Mixed, Rebased];
    let mut images = modes.map(|mode| bank(rows, mode));
    let mut traffic = Traffic::default();
    let spill: Vec<_> = rows
        .iter()
        .map(|r| {
            for i in [0, 1, 2, 3, 4, 5, DEFORM] {
                traffic.write(r.streams[i]);
            }
            let queued = !traffic.write(r.bytes(Original));
            traffic.write(r.streams[FOLIAGE]);
            queued
        })
        .collect();
    let queued_bytes = |mode| {
        rows.iter()
            .zip(&spill)
            .filter(|(r, q)| **q && r.narrow(mode))
            .map(|(r, _)| r.bytes(mode))
            .max()
            .unwrap_or_default()
    };
    let mut tmp = vec![0u32; queued_bytes(Rebased) / 4];
    println!("max_spill_scratch mixed={} rebased={}", queued_bytes(Mixed), queued_bytes(Rebased));
    let tests = [
        ("copy", 0),
        ("mixed", 1),
        ("rebased", 2),
        ("mixed+scan", 1),
        ("rebased+plan", 2),
        ("mixed+queue", 1),
        ("rebased+plan+queue", 2),
    ];
    let mut samples = [const { Vec::new() }; 7];
    let mut scratch = Vec::new();
    for round in 0..112 {
        for step in 0..tests.len() {
            let k = (round + step) % tests.len();
            let mode = modes[tests[k].1];
            let dest = bytemuck::cast_slice_mut(&mut images[tests[k].1]);
            let start = Instant::now();
            if matches!(k, 3 | 4 | 6) {
                for row in black_box(rows) {
                    let wide = if k == 3 {
                        row.words.iter().copied().max().is_some_and(|x| x >= LIMIT)
                    } else {
                        row.wide
                    };
                    assert_eq!(wide, row.wide);
                    if wide && mode == Rebased {
                        scratch.clone_from(&row.draws);
                        assert!(plan(&row.words, &mut scratch));
                        black_box(&scratch);
                    }
                }
            }
            let q = if k >= 5 { &spill[..] } else { &[] };
            fill(black_box(rows), mode, black_box(dest), q, bytemuck::cast_slice_mut(&mut tmp));
            black_box(&*dest);
            let ns = start.elapsed().as_nanos();
            if round >= 14 {
                samples[k].push(ns)
            }
        }
    }
    for (mode, image) in modes.iter().zip(&images) {
        verify(rows, *mode, bytemuck::cast_slice(image))
    }
    for ((name, _), mut v) in tests.into_iter().zip(samples) {
        v.sort_unstable();
        println!("{name} ns p50={} p95={}", v[48], v[93]);
    }
}
fn main() {
    controls();
    let rows = load(Path::new(&std::env::args().nth(1).unwrap()));
    if matches!(std::env::args().nth(2).as_deref(), Some("--reserve" | "--waves")) {
        let args: Vec<_> = std::env::args_os().collect();
        assert_eq!(args.len(), 4, "--reserve and --waves need the packed mobile directory");
        reserve::run(Path::new(&args[1]), Path::new(&args[3]), &rows, args[2] == "--waves");
        return;
    }
    for kind in ["fixed", "foliage", "animated", "all"] {
        let group: Vec<_> = rows.iter().filter(|r| kind == "all" || r.kind == kind).collect();
        let count = |f: fn(&Row) -> usize| group.iter().map(|r| f(r)).sum::<usize>();
        let draws: Vec<_> = group.iter().flat_map(|r| &r.draws).collect();
        println!(
            "{kind} assets={} levels={} draws={} shifted={} empty={} proxies={} skin={} morph={} max={} indices={}",
            group.len(),
            count(|r| r.levels),
            draws.len(),
            draws.iter().filter(|d| d.origin != 0).count(),
            draws.iter().filter(|d| d.part.index_count == 0).count(),
            count(|r| r.proxy as usize),
            count(|r| r.skin as usize),
            count(|r| r.morph as usize),
            group.iter().flat_map(|r| &r.words).max().unwrap(),
            count(|r| r.words.len())
        );
        for mode in [Original, Mixed, Rebased] {
            measure(&group, mode)
        }
        if kind == "all" {
            replay(&group);
            if std::env::args().nth(2).as_deref() == Some("--bench") {
                bench(&group)
            }
        }
    }
}
