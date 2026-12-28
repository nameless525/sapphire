//! Random walks over packs that change while their assets load, on one thread and the same each run. Whatever came
//! before, once the last cook's packs are in and everything has landed, what's wanted and can load is ready, as its
//! pack has it now, and the renderer has it bound to its dependencies as they are now.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use super::*;
use crate::pack::HEADER_LEN;

type HeldRead = (PackFile, u64, usize, LoadPriority, ReadDone);

/// Packs in memory whose assets' reads wait for the walk to land them.
#[derive(Default)]
struct Source {
    inner: MemoryPackSource,
    held: Mutex<Vec<HeldRead>>,
}

impl PackSource for Source {
    fn open(&self, name: &str) -> io::Result<(PackFile, u64)> {
        self.inner.open(name)
    }

    fn read(&self, file: PackFile, offset: u64, len: usize, priority: LoadPriority, done: ReadDone) {
        if offset <= HEADER_LEN as u64 {
            self.inner.read(file, offset, len, priority, done);
        } else {
            self.held.lock().unwrap().push((file, offset, len, priority, done));
        }
    }

    fn close(&self, file: PackFile) {
        self.inner.close(file);
    }
}

/// xorshift64.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) % n as u64) as usize
    }

    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}

const PACKS: [&str; 3] = ["a", "b", "c"];
const TEXTURES: usize = 4;
const MATERIALS: usize = 3;
/// Textures, then materials on one each, then meshes on a material each.
const ASSETS: usize = TEXTURES + MATERIALS + 3;

/// What the last cook made of an asset.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Cooked {
    pack: Option<usize>,
    /// A texture's fill, or the asset a material or mesh depends on.
    holds: usize,
}

fn cook(rng: &mut Rng, asset: usize) -> Cooked {
    let holds = match asset {
        0..TEXTURES => rng.below(200),
        _ if asset < TEXTURES + MATERIALS => rng.below(TEXTURES),
        _ => TEXTURES + rng.below(MATERIALS),
    };
    let pack = rng.below(PACKS.len());
    Cooked { pack: (!rng.one_in(8)).then_some(pack), holds }
}

fn asset_id(asset: usize) -> AssetId {
    id(1 + asset as u8)
}

/// What the renderer holds of an asset, and the version of the texture a material bound.
struct Drawn {
    slot: AssetSlot,
    generation: u32,
    bound: Vec<(AssetId, AssetSlot, u32)>,
}

/// A renderer as the stage's: it skips what it holds at the same generation.
#[derive(Default)]
struct Gpu {
    copies: HashMap<AssetId, Drawn>,
    /// Materials it refused last: a refused binding isn't tried again on its own.
    refused: HashSet<AssetId>,
}

impl Gpu {
    fn take(&mut self, upload: &Upload<'_>) {
        let (id, slot, generation) = (upload.id(), upload.slot(), upload.generation());
        self.refused.remove(&id);
        if let Some(held) = self.copies.get(&id).filter(|held| held.slot == slot) {
            assert!(held.generation <= generation, "an older version sent");
            if held.generation == generation {
                return;
            }
        }
        let textures = upload.get::<Material>().into_iter().flat_map(|material| material.textures.iter());
        let bound = textures.filter_map(|binding| binding.texture()).map(|texture| {
            let held = self.copies.get(&texture).expect("dependencies are sent first");
            (texture, held.slot, held.generation)
        });
        let bound = bound.collect();
        self.copies.insert(id, Drawn { slot, generation, bound });
    }

    fn free_unloaded(&mut self, server: &mut AssetServer) {
        for gone in server.take_unloaded() {
            if self.copies.get(&gone.id).is_some_and(|held| held.slot == gone.slot) {
                self.copies.remove(&gone.id);
            }
        }
    }
}

struct Walk {
    rng: Rng,
    source: Arc<Source>,
    server: AssetServer,
    cooked: [Cooked; ASSETS],
    encoded: HashMap<(usize, usize), PackAsset>,
    cooks: u8,
    /// No read fails, no upload is refused, and a pack whose assets didn't change is the same pack: nothing but the
    /// changes themselves makes an asset load again.
    calm: bool,
    gpu: Gpu,
    /// The renderer set aside while another is tried.
    aside: Option<Gpu>,
    handles: Vec<UntypedHandle>,
}

impl Walk {
    fn new(seed: u64) -> Self {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let budgets = AssetBudgets {
            upload_per_frame: [1, u64::MAX][rng.below(2)],
            admission: [1, 400, u64::MAX][rng.below(3)],
            resident: [[1, u64::MAX][rng.below(2)]; AssetKind::ALL.len()],
        };
        let source = Arc::new(Source::default());
        let cooked = std::array::from_fn(|asset| cook(&mut rng, asset));
        let server = AssetServer::new(source.clone(), budgets);
        let (gpu, aside, handles) = (Gpu::default(), None, Vec::new());
        let mut walk = Self {
            rng,
            source,
            server,
            cooked,
            encoded: HashMap::new(),
            cooks: 0,
            calm: seed.is_multiple_of(2),
            gpu,
            aside,
            handles,
        };
        walk.write_packs();
        for pack in PACKS {
            walk.server.mount_now(pack).unwrap();
        }
        walk
    }

    /// Writes every pack as cooked now, each with a texture of its own that no two cooks share, unless calm.
    fn write_packs(&mut self) {
        self.cooks = self.cooks.wrapping_add(u8::from(!self.calm));
        for (pack, name) in PACKS.into_iter().enumerate() {
            let marker = texture_bytes(4, 4, self.cooks);
            let mut assets = vec![packed(id(100 + pack as u8), AssetKind::Texture, &marker)];
            for (asset, cooked) in self.cooked.iter().enumerate().filter(|(_, c)| c.pack == Some(pack)) {
                let encode = || {
                    let (kind, bytes) = match asset {
                        0..TEXTURES => (AssetKind::Texture, texture_bytes(4, 4, cooked.holds as u8)),
                        _ if asset < TEXTURES + MATERIALS => {
                            (AssetKind::Material, material_bytes(Some(asset_id(cooked.holds))))
                        }
                        _ => (AssetKind::Mesh, mesh_bytes(asset_id(cooked.holds))),
                    };
                    packed(asset_id(asset), kind, &bytes)
                };
                assets.push(self.encoded.entry((asset, cooked.holds)).or_insert_with(encode).clone());
            }
            self.source.inner.insert(name, write_pack(assets).unwrap());
        }
    }

    /// Mounts `name`, or reads it again if it's mounted. Whether it's in as last cooked.
    fn take_pack(&mut self, name: &str) -> bool {
        if self.server.is_mounted(name) {
            self.server.remount(name).is_ok()
        } else {
            self.server.mount_now(name).is_ok()
        }
    }

    /// Lets the read held at `at` go, or fail, and waits for its decode.
    fn land(&mut self, at: usize, fails: bool) {
        let (file, offset, len, priority, done) = self.source.held.lock().unwrap().remove(at);
        if fails {
            done(Err(io::Error::other("the disk")));
        } else {
            self.source.inner.read(file, offset, len, priority, done);
        }
        while self.server.reads_in_flight as usize > self.held() {
            assert!(self.server.wait(Duration::from_secs(30)), "a read was lost");
        }
    }

    fn held(&self) -> usize {
        self.source.held.lock().unwrap().len()
    }

    /// A frame's update and uploads, one in `refuses` refused, or none. Returns how many it uploaded.
    fn frame(&mut self, refuses: Option<usize>) -> u32 {
        self.server.update();
        self.gpu.free_unloaded(&mut self.server);
        let (gpu, rng) = (&mut self.gpu, &mut self.rng);
        let report = self.server.upload(|upload| {
            if refuses.is_some_and(|n| rng.one_in(n)) {
                gpu.refused.insert(upload.id());
                return Err("out of memory".into());
            }
            gpu.take(&upload);
            Ok(())
        });
        report.assets
    }

    fn step(&mut self) {
        match self.rng.below(20) {
            0..=3 => {
                let asset = asset_id(self.rng.below(ASSETS));
                self.handles.extend(self.server.load_untyped(asset, LoadPriority::Normal));
            }
            4 | 5 if !self.handles.is_empty() => {
                let at = self.rng.below(self.handles.len());
                self.handles.swap_remove(at);
            }
            6..=10 if self.held() > 0 => {
                let (at, fails) = (self.rng.below(self.held()), !self.calm && self.rng.one_in(12));
                self.land(at, fails);
            }
            11..=13 => {
                let refuses = (!self.calm && self.rng.one_in(4)).then_some(3);
                self.frame(refuses);
            }
            14 => {
                for _ in 0..1 + self.rng.below(3) {
                    let asset = self.rng.below(ASSETS);
                    self.cooked[asset] = cook(&mut self.rng, asset);
                }
                self.write_packs();
            }
            // Refused while another pack mounted holds what this one does now.
            15..=17 => {
                let pack = self.rng.below(PACKS.len());
                self.take_pack(PACKS[pack]);
            }
            18 => {
                let pack = self.rng.below(PACKS.len());
                let _ = self.server.unmount(PACKS[pack]);
            }
            _ => match self.aside.take() {
                None => {
                    self.server.reupload_all();
                    self.aside = Some(std::mem::take(&mut self.gpu));
                }
                Some(old) => {
                    self.gpu = old;
                    let server = &self.server;
                    self.gpu.copies.retain(|_, held| server.is_live(held.slot));
                    self.server.reupload_all();
                }
            },
        }
    }

    /// Frames until nothing is on its way, every read landing.
    fn settle(&mut self, refuses: Option<usize>) {
        for _ in 0..1000 {
            if self.held() > 0 {
                self.land(0, false);
            }
            let stats = self.server.stats();
            let busy = stats.loading + stats.waiting + stats.reloading + stats.held_back;
            if self.frame(refuses) == 0 && busy == 0 && self.held() == 0 {
                return;
            }
        }
        panic!("it never settled: {:?}", self.server.stats());
    }

    /// Whether the last cook's packs hold `asset` and what it depends on.
    fn loads(&self, asset: usize) -> bool {
        let Cooked { pack, holds } = self.cooked[asset];
        pack.is_some() && (asset < TEXTURES || self.loads(holds))
    }

    /// The server's own books.
    fn check_books(&self) {
        let server = &self.server;
        let admitted = |slot: &Slot| {
            slot.admitted.unwrap_or(0) + slot.next.as_ref().and_then(|next| next.admitted).unwrap_or(0)
        };
        assert_eq!(server.slots.values().map(admitted).sum::<u64>(), server.admitted);
        assert_eq!(server.slots.values().filter(|slot| slot.held.is_some()).count(), server.held_back.len());
        for (key, slot) in &server.slots {
            assert!(slot.held.is_none() || slot.entry.is_some(), "held back with nothing to read");
            assert!(slot.all_children().all(|child| server.slots[child.key()].parents.contains(&key)));
            let depends = |parent: &Slot| parent.all_children().any(|child| child.key() == key);
            assert!(slot.parents.iter().all(|&parent| depends(&server.slots[parent])));
        }
    }

    fn finish(mut self) {
        // A renderer that refuses everything is no reason to go on trying.
        if !self.calm {
            self.settle(Some(1));
            self.write_packs();
        }
        let mut left = PACKS.to_vec();
        while !left.is_empty() {
            let before = left.len();
            left.retain(|pack| !self.take_pack(pack));
            if left.len() == before {
                // Each holds what another left has to let go of first.
                let mounted = left
                    .iter()
                    .find(|pack| self.server.is_mounted(pack))
                    .expect("an unmounted pack is refused by one mounted");
                self.server.unmount(mounted).unwrap();
            }
            self.check_books();
        }
        self.settle(None);
        for handle in &self.handles {
            let asset = usize::from(handle.id().to_bytes()[0]) - 1;
            if self.loads(asset) {
                assert_eq!(self.server.untyped_state(handle), LoadState::Ready, "asset {asset}");
                let hash = self.server.slots[handle.key()].hash;
                assert_eq!(self.server.cooked_hash(handle.id()), Some(hash), "asset {asset} is out of date");
            }
        }
        for (key, slot) in self.server.slots.iter().filter(|(_, slot)| slot.state == SlotState::Ready) {
            let id = slot.handle.id();
            let copy = self.gpu.copies.get(&id).expect("ready, so it was sent");
            assert_eq!((copy.slot, copy.generation), (AssetSlot(key), slot.generation), "{id}");
            for (texture, bound, generation) in &copy.bound {
                let now = &self.gpu.copies[texture];
                let current = (now.slot, now.generation) == (*bound, *generation);
                assert!(current || self.gpu.refused.contains(&id), "{id} draws an old {texture}");
            }
        }
        self.handles.clear();
        self.server.update();
        self.server.unload_unused();
        self.gpu.free_unloaded(&mut self.server);
        assert_eq!((self.server.stats().assets, self.server.stats().admitted), (0, 0));
        assert!(self.gpu.copies.is_empty(), "copies of nothing loaded");
    }
}

#[test]
fn whatever_packs_do_as_assets_load_the_last_cook_comes_in_whole() {
    for seed in 0..400 {
        let walked = std::panic::catch_unwind(|| {
            let mut walk = Walk::new(seed);
            for _ in 0..150 {
                walk.step();
                walk.check_books();
            }
            walk.finish();
        });
        if let Err(panic) = walked {
            eprintln!("walk {seed} failed");
            std::panic::resume_unwind(panic);
        }
    }
}
