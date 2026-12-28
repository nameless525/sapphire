//! Optional cold-load comparison. The pack loader is M6's. The pool and upload
//! destination are CPU models. Worker completions need not be in request order.
use super::*;
use sapphire_assets::{AssetBudgets, AssetId, AssetServer, LoadPriority, MemoryPackSource, pack::PackReader};
use sapphire_zone::Zone;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

// Proposed advisory hints, generated offline from the exact cook. No pack changes.
// The table is sorted by ID. Bind each hint to the decoded content hash in the TOC.
#[repr(C)]
struct Hint {
    id: AssetId,
    hash: [u8; 32],
    streams: [u32; 9],
    wide: u32,
}
impl Hint {
    fn demand(&self, mode: Mode, hash: [u8; 32]) -> Option<[usize; 9]> {
        if hash != self.hash {
            return None;
        }
        let mut v = self.streams.map(|n| n as usize);
        if mode == Mixed && self.wide == 0 {
            v[INDEX] = (v[INDEX] / 4).next_multiple_of(2) * 2
        }
        Some(v)
    }
}

struct Catalogue<'a> {
    files: Arc<MemoryPackSource>,
    packs: BTreeSet<String>,
    hints: Vec<Hint>,
    hashes: BTreeMap<AssetId, [u8; 32]>,
    rows: &'a [Row],
}

fn actual(row: &Row, mode: Mode) -> [usize; 9] {
    let mut sizes = row.streams;
    sizes[INDEX] = row.bytes(mode);
    sizes
}

impl Catalogue<'_> {
    fn demand(&self, ids: &BTreeSet<AssetId>, mode: Mode) -> Option<[usize; 9]> {
        let mut total = [0usize; 9];
        for id in ids {
            let pos = self.hints.binary_search_by_key(id, |h| h.id).ok()?;
            let sizes = self.hints[pos].demand(mode, *self.hashes.get(id)?)?;
            for (n, delta) in total.iter_mut().zip(sizes) {
                *n = n.checked_add(delta)?;
                // Decline oversized hints before rounding.
                if *n > 128 << 20 {
                    return None;
                }
            }
        }
        Some(total)
    }

    fn replay(&self, name: &str, requested: &[AssetId], next: &[AssetId]) {
        let ids: BTreeSet<_> = requested.iter().copied().collect();
        let mut server = AssetServer::new(self.files.clone(), AssetBudgets::MOBILE);
        for pack in &self.packs {
            server.mount_now(pack).unwrap();
        }
        let handles: Vec<_> = requested
            .iter()
            .map(|&id| server.load_with::<Mesh>(id, LoadPriority::Critical).unwrap())
            .collect();
        let modes = [Original, Mixed];
        let targets = modes.map(|m| self.demand(&ids, m).unwrap());
        let mut order = Vec::new();
        let mut seen = BTreeSet::new();
        let mut submitted = 0;
        for handle in &handles {
            server
                .finish(handle, |u| {
                    submitted += u.bytes().len();
                    if let Some(m) = u.get::<Mesh>() {
                        let id = u.id();
                        assert!(seen.insert(id) && u.generation() == 0);
                        let i = self.hints.binary_search_by_key(&id, |h| h.id).unwrap();
                        assert_eq!(self.hints[i].hash, *blake3::hash(u.bytes()).as_bytes());
                        assert_eq!(m.index_bytes(), bytemuck::cast_slice::<_, u8>(&self.rows[i].words));
                        order.push(&self.rows[i]);
                    }
                    Ok(())
                })
                .unwrap();
        }
        assert_eq!(ids, seen);
        println!("{name} references={} meshes={} submitted={submitted}", requested.len(), order.len());
        for (mode, target) in modes.into_iter().zip(targets) {
            let mut image = bank(&order, mode);
            fill(&order, mode, bytemuck::cast_slice_mut(&mut image), &[], &mut []);
            verify(&order, mode, bytemuck::cast_slice(&image));
            let mut standard = Pools::new([0; 9], 0);
            let mut trials = [0, 4 << 20, 8 << 20, usize::MAX].map(|extra| Pools::new(target, extra));
            let mut elastic = Pools::elastic(target, 8 << 20);
            let mut index_copy = Vec::new();
            for row in &order {
                let sizes = actual(row, mode);
                let at = standard.live[INDEX];
                standard.append(sizes);
                elastic.append(sizes);
                assert_eq!(standard.live, elastic.live);
                for trial in &mut trials {
                    trial.append(sizes);
                    assert_eq!(standard.live, trial.live);
                }
                // Physically replay the index-buffer copies of the 4 MiB option.
                let trial = &trials[1];
                if trial.cap[INDEX] > index_copy.len() {
                    let mut grown = vec![0xa5; trial.cap[INDEX]];
                    if at > 0 {
                        grown[..at].copy_from_slice(&index_copy[..at])
                    }
                    index_copy = grown;
                }
                let range = at..trial.live[INDEX];
                index_copy[range.clone()].copy_from_slice(&bytemuck::cast_slice::<u32, u8>(&image)[range]);
                assert!(row.matches(mode, &index_copy, at));
            }
            verify(&order, mode, &index_copy[..standard.live[INDEX]]);
            assert_eq!(standard.live, target);
            let planned = &trials[1];
            let excess = trials.each_ref().map(|p| p.peak_ahead);
            for t in &trials {
                assert_eq!(t.cap, planned.cap);
                assert!(
                    t.bytes() <= standard.bytes()
                        && t.copied <= standard.copied
                        && t.growths <= standard.growths
                );
            }
            assert_eq!(trials[0].copied, standard.copied);
            assert_eq!(standard.cap, elastic.cap);
            assert!(elastic.copied <= standard.copied);
            println!(
                "  {mode:?} writes={} capacity={}/{} copied={}/{} grows={}/{} retained={}/{} excess={excess:?} copy8={} unlimited={} elastic8={}",
                target.iter().sum::<usize>(),
                standard.bytes(),
                planned.bytes(),
                standard.copied,
                planned.copied,
                standard.growths,
                planned.growths,
                standard.bytes() + standard.replaced,
                planned.bytes() + planned.replaced,
                trials[2].copied,
                trials[3].copied,
                elastic.copied
            );
            // Do not reset the pool on a second zone. Existing owners survive.
            // Use the next zone's request order as an adverse append trace.
            if !next.is_empty() {
                let before = standard.copied;
                let mut planned = trials.into_iter().nth(1).unwrap();
                let planned_before = planned.copied;
                let elastic_before = elastic.copied;
                let mut loaded = ids.clone();
                for id in next {
                    if loaded.insert(*id) {
                        let i = self.hints.binary_search_by_key(id, |h| h.id).unwrap();
                        let sizes = actual(&self.rows[i], mode);
                        standard.append(sizes);
                        planned.append(sizes);
                        elastic.append(sizes);
                        assert_eq!(elastic.cap, standard.cap);
                        assert_eq!(elastic.copied - elastic_before, standard.copied - before);
                        assert_eq!(standard.live, planned.live);
                    }
                }
                println!(
                    "  {mode:?} late_meshes={} late_copies={}/{} total_copies={}/{}/{}",
                    loaded.len() - ids.len(),
                    standard.copied - before,
                    planned.copied - planned_before,
                    standard.copied,
                    planned.copied,
                    elastic.copied
                );
            }
        }
    }
}

// Match StreamSettings::MOBILE preload with no far proxies. Requests are in
// place order, whole mesh first and first occurrence per place. Keep all
// handles alive. The server shares one resident mesh across repeated handles.
fn start(zone: &sapphire_zone::cooked::ArchivedZone) -> (usize, Vec<AssetId>) {
    let p = &zone.presentation;
    let focus = zone
        .simulation
        .spawners
        .iter()
        .find(|s| s.name.as_str() == "player_start")
        .map_or([0.; 3], |s| s.position.map(|v| v.to_native()));
    let mut ids = Vec::new();
    let mut placements = 0;
    for place in p.backdrop.iter().chain(p.cells.iter().filter_map(|cell| {
        let b = cell.contents.bounds();
        let gap = |i: usize| (b.min[i] - focus[i]).max(focus[i] - b.max[i]).max(0.);
        let (x, z) = (gap(0), gap(2));
        ((x * x + z * z).sqrt() <= 128.).then_some(&cell.contents)
    })) {
        let mut unique = BTreeSet::new();
        for id in place.mesh.iter().copied().chain(place.instances().map(|i| p.instances[i].mesh)) {
            placements += 1;
            if unique.insert(id) {
                ids.push(id)
            }
        }
    }
    (placements, ids)
}

#[path = "waves.rs"]
mod waves;
pub fn run(root: &Path, packs: &Path, rows: &[Row], waves: bool) {
    let index = AssetIndex::read(&root.join("index.json")).unwrap();
    let files = Arc::new(MemoryPackSource::new());
    let names: BTreeSet<_> = index.assets.values().map(|a| a.pack.clone()).collect();
    let mut hashes = BTreeMap::new();
    for name in &names {
        let file = std::fs::read(packs.join(format!("{name}.spack"))).unwrap();
        let reader = PackReader::new(&file).unwrap();
        for e in reader.toc().entries() {
            assert!(hashes.insert(e.id, e.hash).is_none());
        }
        if !waves {
            files.insert(name, file);
        }
    }
    let mut hints = Vec::with_capacity(rows.len());
    let mut zones = Vec::new();
    let (mut vertices, mut unused, mut repeated, mut uniform) = (0, 0, 0, 0);
    for (id, entry) in index.assets {
        if !matches!(entry.kind.as_str(), "mesh" | "zone") {
            continue;
        }
        let data = std::fs::read(root.join(entry.output)).unwrap();
        let hash = *blake3::hash(&data).as_bytes();
        assert_eq!(hashes[&id], hash);
        let mut aligned = AlignedVec::<16>::with_capacity(data.len());
        aligned.extend_from_slice(&data);
        if entry.kind == "mesh" {
            let row = &rows[hints.len()];
            // Audit potential alternatives on the whole corpus. No remapping.
            let archive = Mesh::read(&aligned).unwrap();
            let s = &archive.streams;
            let n = s.len();
            vertices += n;
            let mut used = vec![false; n];
            for &i in &row.words {
                used[i as usize] = true;
            }
            unused += used.iter().filter(|&&v| !v).count();
            if !archive.deforms() && n > 0 {
                let bytes = [s.position_bytes(), s.shading_bytes(), s.surface_bytes(), s.foliage_bytes()];
                for b in &bytes[1..=2] {
                    if b.chunks_exact(8).all(|w| w == &b[..8]) {
                        uniform += b.len()
                    }
                }
                let unique: BTreeSet<_> = (0..n)
                    .map(|i| {
                        bytes.map(|b| {
                            let stride = b.len() / n;
                            &b[i * stride..(i + 1) * stride]
                        })
                    })
                    .collect();
                repeated += n - unique.len();
            }
            let streams = actual(row, Original).map(|n| u32::try_from(n).unwrap());
            hints.push(Hint { id, hash, streams, wide: u32::from(row.wide) });
        } else {
            let (placements, ids) = start(Zone::read(&aligned).unwrap());
            zones.push((entry.name, placements, ids));
        }
    }
    println!("vertices={vertices} unused={unused} fixed_repeated={repeated} uniform_bytes={uniform}");
    assert_eq!(hints.len(), rows.len());
    assert!(hints[0].demand(Original, [0; 32]).is_none());
    println!("hint_bytes={}", size_of_val(hints.as_slice()));
    let all: Vec<_> = hints.iter().map(|h| h.id).collect();
    let c = Catalogue { files, packs: names, hints, hashes, rows };
    if waves {
        return waves::run(root, &c, &zones);
    }
    for (name, count, ids) in &zones {
        let next = match name.as_str() {
            "town" => "lantern_ward",
            "lantern_ward" => "town",
            _ => "",
        };
        let late = zones.iter().find(|z| z.0 == next).map_or(&[][..], |z| z.2.as_slice());
        c.replay(&format!("{name} placements={count}"), ids, late);
    }
    c.replay("catalogue", &all, &[]);
}
