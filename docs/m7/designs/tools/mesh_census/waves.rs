//! Matched CPU buffer builds. Only static meshes in the two selected zone loads.
//! Old owners and every replaced allocation stay alive through the last check.
use super::*;
struct Source<'a> {
    id: AssetId,
    row: &'a Row,
    streams: [Vec<u8>; 9],
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum Policy {
    Legacy,      // grow on demand, independently of the index encoding
    Elastic,     // one forecast at the start, as in --reserve
    Rolling,     // power-of-two forecast on each arrival
    Early,       // use tighter targets on both later arrivals
    Sealed,      // tighten on the last arrival only
    VirtualSlab, // 2 MiB fixed pages, appended without copying or retiring a buffer
}
use Policy::*;

const VIRTUAL_SLAB_BYTES: usize = 2 << 20; // 2 MiB fixed virtual page

fn trial_virtual_slab(waves: [&[Source<'_>]; 3], mode: Mode, check: bool) -> [u128; 3] {
    let setup = Instant::now();
    let mut elapsed = [0; 3];
    // Per-stream fixed 2 MiB page list: new allocations append pages with 0 bytes copied!
    let mut pages: [Vec<Vec<u32>>; 9] = std::array::from_fn(|_| Vec::new());
    let mut cursor: [usize; 9] = [0; 9];
    let mut peak_ahead = 0usize;
    let mut placements: Vec<(AssetId, bool, [(usize, usize, usize); 9])> = Vec::new();
    let mut sum = setup.elapsed().as_nanos();
    for (wave, src) in waves.iter().enumerate() {
        let start = Instant::now();
        for s in *src {
            let sizes = actual(s.row, mode);
            let mut loc = [(0usize, 0usize, 0usize); 9];
            // One base_vertex addresses the three streams of a slab, so they change page together.
            let slab = if s.row.streams[3] != 0 { 3..6 } else { 0..3 };
            if slab.clone().any(|i| {
                pages[i].last().is_none_or(|p| cursor[i] + sizes[i] > p.len() * 4)
            }) {
                for i in slab {
                    pages[i].push(vec![0u32; sizes[i].max(VIRTUAL_SLAB_BYTES) / 4]);
                    cursor[i] = 0;
                }
            }
            for i in ORDER {
                let n = sizes[i];
                if n == 0 {
                    continue;
                }
                let page_bytes = n.max(VIRTUAL_SLAB_BYTES);
                if i >= INDEX && pages[i].last().is_none_or(|p| cursor[i] + n > p.len() * 4) {
                    pages[i].push(vec![0u32; page_bytes / 4]);
                    cursor[i] = 0;
                }
                let page_id = pages[i].len() - 1;
                let at = cursor[i];
                let dst = &mut bytemuck::cast_slice_mut::<u32, u8>(&mut pages[i][page_id])[at..at + n];
                if i != INDEX {
                    dst.copy_from_slice(&s.streams[i]);
                } else if s.row.narrow(mode) {
                    s.row.emit16(bytemuck::cast_slice_mut(dst));
                } else {
                    dst.copy_from_slice(bytemuck::cast_slice(&s.row.words));
                }
                loc[i] = (page_id, at, n);
                cursor[i] += n;
            }
            placements.push((s.id, wave == 2, loc));
            if check {
                // Like `Pools::ahead`: capacity past M6's power of two on each stream, without netting.
                let ahead = (0..9).map(|i| {
                    let cap: usize = pages[i].iter().map(|p| p.len() * 4).sum();
                    let used: usize = placements.iter().map(|(_, _, loc)| loc[i].2).sum();
                    cap.saturating_sub(INITIAL[i].max(used.next_power_of_two()))
                });
                peak_ahead = peak_ahead.max(ahead.sum());
            }
        }
        black_box((&pages, &placements));
        sum += start.elapsed().as_nanos();
        elapsed[wave] = sum;
        if check {
            let cap: usize = pages.iter().flat_map(|v| v.iter()).map(|p| p.len() * 4).sum();
            let mut records = placements.iter();
            for (phase, old) in waves[..=wave].iter().enumerate() {
                for s in *old {
                    let (id, replacement, loc) = records.next().unwrap();
                    assert_eq!((*id, *replacement), (s.id, phase == 2));
                    let f = if s.row.streams[3] != 0 { 3 } else { 0 };
                    let strides = if f == 0 { [8, 8, 8] } else { [12, 8, 8] };
                    let (page, base) = (loc[f].0, loc[f].1 / strides[0]);
                    for (j, stride) in strides.into_iter().enumerate() {
                        assert_eq!((loc[f + j].0, loc[f + j].1), (page, base * stride));
                    }
                    for i in [f, f + 1, f + 2, FOLIAGE] {
                        let (p, at, n) = loc[i];
                        if n != 0 {
                            let b: &[u8] = bytemuck::cast_slice(&pages[i][p]);
                            assert_eq!(&b[at..at + n], s.streams[i]);
                        }
                    }
                    let (p_id, at, _len) = loc[INDEX];
                    assert!(s.row.matches(mode, bytemuck::cast_slice(&pages[INDEX][p_id]), at));
                }
            }
            assert!(records.next().is_none());
            println!("{mode:?} VirtualSlab {wave} cap={cap} copies=0 held={cap} ahead={peak_ahead}");
        }
    }
    let release = Instant::now();
    drop((pages, placements));
    elapsed[2] += release.elapsed().as_nanos();
    elapsed
}

fn trial(c: &Catalogue<'_>, waves: [&[Source<'_>]; 3], mode: Mode, policy: Policy, check: bool) -> [u128; 3] {
    if policy == VirtualSlab {
        return trial_virtual_slab(waves, mode, check);
    }
    let setup = Instant::now();
    let mut elapsed = [0; 3];
    let mut state = Pools::new([0; 9], 8 << 20);
    let mut banks = INITIAL.map(|len| vec![0u32; len / 4]);
    let mut retained = Vec::new();
    let mut addresses = Vec::new();
    let mut sum = setup.elapsed().as_nanos();
    for (wave, src) in waves.iter().enumerate() {
        let start = Instant::now();
        if policy != Legacy && (wave == 0 || policy != Elastic) {
            let ids = src.iter().map(|s| s.id).collect();
            let final_size = policy == Sealed && wave == 2 || policy == Early && wave > 0;
            assert!(state.forecast(c.demand(&ids, mode), final_size));
        }
        for s in *src {
            let begin = state.live;
            addresses.push((s.id, wave == 2, begin));
            state.append(actual(s.row, mode));
            for i in ORDER {
                let at = begin[i];
                let end = state.live[i];
                if at == end {
                    continue;
                }
                if state.cap[i] > banks[i].len() * 4 {
                    let mut new = vec![0u32; state.cap[i] / 4];
                    new[..at / 4].copy_from_slice(&banks[i][..at / 4]);
                    retained.push((i, at, std::mem::replace(&mut banks[i], new)));
                }
                let dst = &mut bytemuck::cast_slice_mut::<u32, u8>(&mut banks[i])[at..end];
                if i != INDEX {
                    dst.copy_from_slice(&s.streams[i])
                } else if s.row.narrow(mode) {
                    s.row.emit16(bytemuck::cast_slice_mut(dst))
                } else {
                    dst.copy_from_slice(bytemuck::cast_slice(&s.row.words))
                }
            }
        }
        black_box((&banks, &retained, &addresses));
        sum += start.elapsed().as_nanos();
        elapsed[wave] = sum;
        if check {
            // Rebuild vertex bases independently of byte appends, as place() does.
            let mut vertex = [0usize; 2];
            let (mut indices, mut fol) = (0, 0);
            let mut records = addresses.iter();
            for (phase, old) in waves[..=wave].iter().enumerate() {
                for s in *old {
                    let (id, replacement, base) = records.next().unwrap();
                    assert_eq!((*id, *replacement), (s.id, phase == 2));
                    assert_eq!(base[INDEX], indices);
                    assert_eq!(base[FOLIAGE], fol * 8);
                    let f = usize::from(s.row.streams[3] != 0);
                    let strides = if f == 0 { [8, 8, 8] } else { [12, 8, 8] };
                    let n = s.streams[3 * f].len() / strides[0];
                    for (j, stride) in strides.into_iter().enumerate() {
                        let i = 3 * f + j;
                        let at = vertex[f] * stride;
                        assert_eq!(base[i], at);
                        let b: &[u8] = bytemuck::cast_slice(&banks[i]);
                        assert_eq!(&b[at..at + n * stride], s.streams[i]);
                    }
                    vertex[f] += n;
                    if !s.streams[FOLIAGE].is_empty() {
                        let b: &[u8] = bytemuck::cast_slice(&banks[FOLIAGE]);
                        assert_eq!(&b[fol * 8..(fol + n) * 8], s.streams[FOLIAGE]);
                        fol += n;
                    }
                    assert!(s.row.matches(mode, bytemuck::cast_slice(&banks[INDEX]), indices));
                    indices += s.row.bytes(mode);
                }
            }
            assert!(records.next().is_none());
            assert_eq!(indices, state.live[INDEX]);
            let mut retired = 0;
            for (i, len, old) in &retained {
                assert_eq!(&old[..len / 4], &banks[*i][..len / 4]);
                retired += old.len() * 4;
            }
            assert_eq!(retired, state.replaced);
            assert_eq!(retained.iter().map(|(_, n, _)| *n).sum::<usize>(), state.copied);
            assert_eq!(retained.len(), state.growths);
            assert_eq!(state.bytes(), banks.iter().map(|b| b.len() * 4).sum::<usize>());
            println!(
                "{mode:?} {policy:?} {wave} cap={} copies={} held={} ahead={}",
                state.bytes(),
                state.copied,
                state.bytes() + retired,
                state.peak_ahead
            );
        }
    }
    // Keep the final check outside timing. Include releasing retained buffers
    // in the last cumulative sample, after every generation has finished.
    let release = Instant::now();
    drop((banks, retained, addresses));
    elapsed[2] += release.elapsed().as_nanos();
    elapsed
}

pub(super) fn run(root: &Path, c: &Catalogue<'_>, zones: &[(String, usize, Vec<AssetId>)]) {
    let index = AssetIndex::read(&root.join("index.json")).unwrap();
    let mut owners = BTreeSet::new();
    let [town, ward] = ["town", "lantern_ward"].map(|name| {
        let ids = &zones.iter().find(|v| v.0 == name).unwrap().2;
        let mut held = BTreeSet::new();
        ids.iter()
            .filter(|&&id| held.insert(id))
            .map(|&id| {
                assert!(owners.insert(id));
                let i = c.hints.binary_search_by_key(&id, |h| h.id).unwrap();
                let row = &c.rows[i];
                let data = std::fs::read(root.join(&index.assets[&id].output)).unwrap();
                assert_eq!(*blake3::hash(&data).as_bytes(), c.hashes[&id]);
                let mut aligned = AlignedVec::<16>::with_capacity(data.len());
                aligned.extend_from_slice(&data);
                let mesh = Mesh::read(&aligned).unwrap();
                assert!(!mesh.deforms());
                let s = &mesh.streams;
                let mut streams: [Vec<u8>; 9] = Default::default();
                let offset = if s.position_format() == PositionFormat::Unorm16 { 0 } else { 3 };
                streams[offset] = s.position_bytes().to_vec();
                streams[offset + 1] = s.shading_bytes().to_vec();
                streams[offset + 2] = s.surface_bytes().to_vec();
                streams[FOLIAGE] = s.foliage_bytes().to_vec();
                assert_eq!(row.streams, streams.each_ref().map(Vec::len));
                Source { id, row, streams }
            })
            .collect::<Vec<_>>()
    });
    println!(
        "selected_source_bytes={}",
        town.iter()
            .chain(&ward)
            .map(|s| s.row.bytes(Original) + s.row.streams.iter().sum::<usize>())
            .sum::<usize>()
    );
    // Two disjoint zones, then a replacement generation for the first.
    // A normal revisit of still-live handles would have nothing to upload.
    for (name, a, b) in [("town", &town, &ward), ("ward", &ward, &town)] {
        println!("from={name}");
        let waves = [a.as_slice(), b.as_slice(), a.as_slice()];
        for mode in [Original, Mixed] {
            let policies = [Legacy, Elastic, Rolling, Early, Sealed, VirtualSlab];
            let mut samples = policies.map(|_| [const { Vec::new() }; 3]);
            for round in 0..60 {
                for step in 0..policies.len() {
                    let k = (step + round) % policies.len();
                    let elapsed = trial(c, waves, mode, policies[k], round == 0);
                    if round >= 10 {
                        for (sample, t) in samples[k].iter_mut().zip(elapsed) {
                            sample.push(t)
                        }
                    }
                }
            }
            for (policy, v) in policies.into_iter().zip(samples) {
                println!(
                    "time {mode:?} {policy:?} ns {:?}",
                    v.map(|mut a| {
                        a.sort_unstable();
                        (a[24], a[47])
                    })
                );
            }
        }
    }
}
