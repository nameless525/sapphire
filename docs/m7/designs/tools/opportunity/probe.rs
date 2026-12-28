// Offline integration probe. Keep the Ops kernels and their visibility unchanged.
use crate::{debug_ai_a11y, studio_coop_ops};
use debug_ai_a11y::{A11yNode32, IncrementalAccessKitSync, AK_BATCH_US};
use studio_coop_ops::{ColumnarReceiptRingV2, ReceiptKey, ReceiptLane};

// The O5 encoder and shape proxy are module private.
#[allow(dead_code)]
mod captions {
    include!("../ops_studio_v2/ui_loc.rs");

    pub fn run() {
        let old = "蒼穹の境界に響く古の詠唱、失われた星図が静かに光を放ち、旅人たちは新たな時代への扉を押し開いて歩き出した。";
        for text in [
            old,
            "街道は通行可。灯をともしてください。",
            "街道は通行止め。ここを離れてください。",
            "［鐘の音］",
        ] {
            let mut slab = DetachedCaptionSlab8K::default();
            let mut used = 0;
            let mut out = [0; 512];
            let raw = text.as_bytes();
            let advance = shape_uncached_bytes(raw, &mut 0);
            assert!(slab.write_caption(0, 1, 1, raw, &mut used));
            let stored = used;
            for i in 0..=46 {
                slab.reset();
                used = 0;
                for j in 0..i {
                    assert!(slab.write_caption(j, j as u32, 1, old.as_bytes(), &mut used));
                }
                let fits = slab.write_caption(i, 47, 2, raw, &mut used);
                assert_eq!(fits, i * 155 + stored <= slab.pool.len());
                for j in 0..i + usize::from(fits) {
                    let n = slab.read_caption(j, &mut out);
                    assert_eq!(&out[..n], if j == i { raw } else { old.as_bytes() });
                }
            }
            println!("caption {} {stored} {advance} {text}", raw.len());
        }
    }
}

fn polls(hz: i64, residue: i64, noise: u32, quiet: i64) {
    // Shift the whole test forward so even the poll just before release is positive.
    let stamp = |i: i64| ((residue + i * 1_000_000).div_euclid(hz) + 1_000_000) as u64;
    let decline = noise + 2;
    let nodes: Vec<_> = (0..=decline)
        .map(|i| A11yNode32 {
            node_id: 100 + i,
            parent: if i == 0 { u16::MAX } else { 0 },
            ..Default::default()
        })
        .collect();
    let mut sync = IncrementalAccessKitSync::new(17, &nodes).unwrap();
    let s = sync.scope().unwrap();
    assert!(sync.update_semantic(s, 0, 1, 1));
    assert_eq!(sync.flush(stamp(-1 - quiet)).0, 1);
    for i in -quiet..0 {
        assert_eq!(sync.flush(stamp(i)).0, 0);
    }
    // One batch of dirty singleton labels on an existing screen. Never issue a
    // press on a merely announced target or on the previous turn's label.
    for i in 1..=decline {
        assert!(sync.update_semantic(s, i as usize, 200 + i, 7));
    }
    assert!(sync.set_focus(s, 1));
    assert!(sync.enqueue_announcement(s, 199, true));
    let mut focus = None;
    for i in 0..64 {
        let (_, delivered, _) = sync.flush(stamp(i));
        assert_eq!(delivered, usize::from(i == 0));
        if let Some((scope, focused, patches)) = sync.batch() {
            assert_eq!((scope, focused), (s, 101));
            for p in patches {
                assert_eq!((p.name_hash, p.state_bits), (100 + p.node_id, 7));
                if p.node_id == 101 {
                    focus = Some(i);
                }
                if p.node_id == 100 + decline {
                    println!("poll {hz} {residue} {noise} {quiet} {} {i}", focus.unwrap());
                    sync.revoke_grant().unwrap();
                    assert!(sync.batch().is_none());
                    assert!(!sync.set_focus(s, 1));
                    return;
                }
            }
        }
    }
    panic!("unserved decline");
}

fn correction() {
    // The first group's last reader holds 103 through a change to 104.
    let key = |tick| ReceiptKey {
        run: 42,
        epoch: 3,
        tick,
    };
    let mut ring = ColumnarReceiptRingV2::new(key(100), false, 1);
    let append = |ring: &mut ColumnarReceiptRingV2, tick, agreed, state: u8| {
        assert!(ring.append(key(tick), agreed, &[(ReceiptLane::Meta, &[state])]));
    };
    let mut delivered = Vec::new();
    let mut send = |ring: &mut ColumnarReceiptRingV2| {
        for k in ring.publish([1; 4]).into_iter().flatten() {
            let (_, a, b) = ring.row(k, 0, 0).unwrap();
            assert!(b.is_empty());
            delivered.push((k.tick, a[0]));
            if k.tick != 103 {
                assert!(ring.acknowledge(k, 0));
            }
        }
    };
    for i in 100..103 {
        append(&mut ring, i, true, 0);
    }
    send(&mut ring);
    append(&mut ring, 103, true, 0);
    send(&mut ring);
    for i in 104..110 {
        append(&mut ring, i, false, if i >= 106 { 1 } else { 0 });
        assert_eq!(ring.publish([1; 4]), [None; 4]);
        assert!(ring.row(key(i), 0, 0).is_none());
    }
    assert_eq!(ring.cancel_speculative(), 6);
    assert!(ring.row(key(103), 0, 0).is_some());
    // Pause on 104 moves minimum from 106 to 107 even with identical motion.
    for i in 104..111 {
        append(&mut ring, i, true, if i >= 107 { 2 } else { 0 });
    }
    assert!(!ring.append(key(111), true, &[])); // pinned + seven replacements/new
    send(&mut ring);
    assert!(ring.acknowledge(key(103), 0));
    append(&mut ring, 111, true, 2);
    send(&mut ring);
    assert_eq!(
        delivered,
        (100..112)
            .map(|i| (i, if i >= 107 { 2 } else { 0 }))
            .collect::<Vec<_>>()
    );
}

#[test]
fn opportunity_probe() {
    println!("batch {AK_BATCH_US}");
    captions::run();
    correction();
    for hz in [30, 59, 60, 90, 120, 144, 165, 225, 240] {
        for residue in 0..hz {
            for noise in [0, 14, 15, 30, 46] {
                for quiet in [0, 1, 2, 5, 6] {
                    polls(hz, residue, noise, quiet);
                }
            }
        }
    }
}
