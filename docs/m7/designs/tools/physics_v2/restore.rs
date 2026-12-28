//! A reverse delta may cross both the ring/extension seam and the wrap.
//! Walk its at most three borrowed spans directly. A checked-out workspace
//! holds the *private* candidate state and a second contact stream. No
//! materialized delta or temporary buffer proportional to one pair.
use super::{
    apply_reverse, constraints_whole, contacts_whole, DeltaRingV4, LiveWorld, PhysState,
    RestoreImage, MAX_STREAM,
};

pub(super) struct SnapReader<'a> {
    parts: [&'a [u8]; 3],
}

impl<'a> SnapReader<'a> {
    pub(super) fn new(data: &'a [u8]) -> Self {
        Self::from_parts([data, &[], &[]])
    }

    pub(super) fn from_parts(parts: [&'a [u8]; 3]) -> Self {
        Self { parts }
    }

    #[inline]
    pub(super) fn done(&self) -> bool {
        self.parts.iter().all(|p| p.is_empty())
    }

    #[inline]
    pub(super) fn take(&mut self, n: usize) -> Result<Self, ()> {
        let src = self.parts[0];
        if src.len() >= n {
            let (bytes, tail) = src.split_at(n);
            self.parts[0] = tail;
            return Ok(Self::new(bytes));
        }
        self.take_split(n)
    }

    #[cold]
    fn take_split(&mut self, mut n: usize) -> Result<Self, ()> {
        let mut parts: [&'a [u8]; 3] = [&[]; 3];
        for dst in &mut parts {
            let src = self.parts[0];
            let count = src.len().min(n);
            (*dst, self.parts[0]) = src.split_at(count);
            n -= count;
            if self.parts[0].is_empty() {
                self.parts = [self.parts[1], self.parts[2], &[]];
            }
            if n == 0 {
                break;
            }
        }
        if n != 0 {
            return Err(());
        }
        Ok(Self::from_parts(parts))
    }

    #[inline(always)]
    pub(super) fn get<const N: usize>(&mut self) -> Result<[u8; N], ()> {
        let src = &mut self.parts[0];
        if src.len() >= N {
            let (bytes, tail) = src.split_at(N);
            *src = tail;
            return bytes.try_into().map_err(|_| ());
        }
        self.fragment(N)
    }

    #[cold]
    fn fragment<const N: usize>(&mut self, n: usize) -> Result<[u8; N], ()> {
        let mut bytes = [0; N];
        let mut at = 0;
        for part in self.take(n)?.parts {
            bytes[at..at + part.len()].copy_from_slice(part);
            at += part.len();
        }
        Ok(bytes)
    }

    pub(super) fn xor_words(&mut self, words: &mut [u64]) -> Result<bool, ()> {
        let mask = u16::from_le_bytes(self.get()?);
        if u32::from(mask) >> words.len() != 0 {
            return Err(());
        }
        let mut left = mask;
        while left != 0 {
            let k = left.trailing_zeros() as usize;
            left &= left - 1;
            let x = u64::from_le_bytes(self.get()?);
            if x == 0 {
                return Err(());
            }
            words[k] ^= x;
        }
        Ok(mask != 0)
    }

    /// All unused bits are zero. A short fragment can cross either
    /// physical seam. Reading the first word is valid only when the
    /// current logical span still has at least eight bytes.
    #[inline(always)]
    fn prefix(&mut self, n: usize) -> Result<u64, ()> {
        debug_assert!((1..=8).contains(&n));
        let src = &mut self.parts[0];
        if src.len() >= 8 {
            let word = u64::from_le_bytes(src[..8].try_into().unwrap());
            *src = &src[n..];
            return Ok(word & (u64::MAX >> ((8 - n) * 8)));
        }
        Ok(u64::from_le_bytes(self.fragment(n)?))
    }

    /// The run rules and nonzero-byte rule leave precisely one encoding.
    /// Emit nonzero XOR words at increasing offsets, then a partial tail.
    fn visit(
        mut self,
        n: usize,
        mut emit: impl FnMut(usize, u64, usize) -> Result<(), ()>,
    ) -> Result<bool, ()> {
        let words = n / 8;
        let (mut w, mut short, mut changed) = (0, false, false);
        while w < words {
            let [tag] = self.get()?;
            if tag < 0x80 {
                let run = usize::from(tag) + 1;
                if short || run > words - w {
                    return Err(());
                }
                short = run < 128;
                w += run;
            } else {
                let [mask] = self.get()?;
                if tag != 0x80 || mask == 0 {
                    return Err(());
                }
                let packed = self.prefix(mask.count_ones() as usize)?;
                let x = super::expand_word(packed, mask);
                if super::byte_mask(x) != mask {
                    return Err(());
                }
                emit(8 * w, x, 8)?;
                w += 1;
                changed = true;
                short = false;
            }
        }
        if n % 8 != 0 {
            let x = self.prefix(n % 8)?;
            if x != 0 {
                emit(8 * words, x, n % 8)?;
                changed = true;
            }
        }
        if self.done() {
            Ok(changed)
        } else {
            Err(())
        }
    }

    pub(super) fn apply(self, data: &mut [u8]) -> Result<bool, ()> {
        self.visit(data.len(), |i, x, width| {
            let word = super::le_word(data, i) ^ x;
            data[i..i + width].copy_from_slice(&word.to_le_bytes()[..width]);
            Ok(())
        })
    }

    /// Append precisely old_len bytes. A shortened record additionally
    /// verifies every discarded source byte, including those in zero runs.
    pub(super) fn item(&mut self, new: &[u8], out: &mut Vec<u8>, limit: usize) -> Result<bool, ()> {
        let code_len = usize::from(u16::from_le_bytes(self.get()?));
        let old_len = usize::from(u16::from_le_bytes(self.get()?));
        let at = out.len();
        if at + old_len > limit || at + old_len > out.capacity() {
            return Err(());
        }
        let shared = new.len().min(old_len);
        out.extend_from_slice(&new[..shared]);
        out.resize(at + old_len, 0);
        let code = self.take(code_len)?;
        if old_len >= new.len() {
            return Ok(code.apply(&mut out[at..])? || old_len != new.len());
        }
        let mut checked = old_len;
        code.visit(new.len(), |i, x, width| {
            let bytes = x.to_le_bytes();
            let keep = width.min(old_len.saturating_sub(i));
            for j in 0..keep {
                out[at + i + j] ^= bytes[j];
            }
            if keep < width {
                if new[checked..i + keep].iter().any(|&b| b != 0)
                    || new[i + keep..i + width] != bytes[keep..width]
                {
                    return Err(());
                }
                checked = i + width;
            }
            Ok(())
        })?;
        if new[checked..].iter().any(|&b| b != 0) {
            return Err(());
        }
        Ok(true)
    }
}

pub(super) struct RestoreScratch {
    state: PhysState,
    next_contacts: Vec<u8>,
}

impl RestoreScratch {
    /// Session setup only. The caller supplies the admitted byte bounds
    /// for the two Jolt streams. Resize is guarded at every subsequent use.
    pub(super) fn new(bodies: usize, contacts: usize, constraints: usize, chars: usize) -> Self {
        assert!(contacts <= MAX_STREAM && constraints <= MAX_STREAM);
        Self {
            state: PhysState {
                rows: Vec::with_capacity(bodies),
                contacts: Vec::with_capacity(contacts),
                constraints: Vec::with_capacity(constraints),
                chars: Vec::with_capacity(chars),
            },
            next_contacts: Vec::with_capacity(contacts),
        }
    }

    /// The live state is never writable. On error even partially decoded
    /// bytes are private and are overwritten on the next attempt.
    pub(super) fn restore(
        &mut self,
        image: &RestoreImage,
        pool: &DeltaRingV4,
        now: &PhysState,
        world: &LiveWorld,
        to: u64,
    ) -> Result<&PhysState, ()> {
        if now.rows.len() != image.bodies || !image.intact() || !pool.intact(image.tick()) {
            return Err(());
        }
        let state = &mut self.state;
        image.load_into(now, world, state)?;
        if state.chars.len() != now.chars.len()
            || !contacts_whole(&state.contacts, world)
            || !constraints_whole(&state.constraints, world)
        {
            return Err(());
        }
        let mut tick = image.tick();
        for e in pool.open().rev().filter(|e| e.phys_len != 0) {
            if tick == to {
                break;
            }
            let parts = pool
                .pieces(e.begin + u64::from(e.game_len), e.phys_len as usize)
                .map(|(_, at, n)| pool.part(at, n));
            apply_reverse(
                SnapReader::from_parts(parts),
                state,
                world,
                &mut self.next_contacts,
            )?;
            tick = e.from;
        }
        if tick == to {
            Ok(state)
        } else {
            Err(())
        }
    }

    /// Only for one-shot controls outside the timed path.
    pub(super) fn into_state(self) -> PhysState {
        self.state
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;

    fn fixture() -> (LiveWorld, PhysState, PhysState) {
        let world = live_world(8, &[23]);
        let contact = |n| PairRow {
            a: 0,
            b: 1,
            pose: [1.0; 6],
            points: vec![[0.5; 7]; n],
        };
        let mut older = PhysState {
            rows: (0..8)
                .map(|i| BodyRow144::asleep([i, 0, 0, 0, 0x3F80_0000 << 32], true))
                .collect(),
            contacts: contact_stream(&world, &[contact(1)]),
            constraints: constraint_stream(&[vec![81; 23]]),
            chars: vec![CharSnap::default(); 4],
        };
        older.chars[3].state.contact_count = 16;
        older.rows[1] = awake_row(
            [0.0; 3],
            [0.0, 0.0, 0.0, 1.0],
            [1.0; 6],
            [0.0; 3],
            [0.0; 12],
            0.0,
        );
        let mut newer = older.clone();
        newer.rows[1].words[0] = 0.5f64.to_bits();
        newer.contacts = contact_stream(&world, &[contact(4)]);
        newer.constraints = constraint_stream(&[vec![13; 23]]);
        newer.chars[1].state.pos_f64 = [1.5; 3];
        (world, older, newer)
    }

    fn encoded(s: &PhysState, t: &PhysState, w: &LiveWorld) -> Vec<u8> {
        let mut image = RestoreImage::new(16 * 1024, 8);
        image.store(8, s, w).unwrap();
        let mut code = vec![0; 8192];
        let n = encode_point_delta(&image, t, w, &mut code).unwrap();
        code.truncate(n);
        let mut tight = vec![0; n];
        assert_eq!(encode_point_delta(&image, t, w, &mut tight), Ok(n));
        assert_eq!(tight, code);
        assert!(encode_point_delta(&image, t, w, &mut tight[..n - 1]).is_err());
        code
    }

    #[test]
    fn p16_exact_capacity_including_unchanged_trailing_16_contact_slot() {
        let (w, older, newer) = fixture();
        let quiet = encoded(&older, &older, &w);
        assert!(quiet.len() < encoded(&older, &newer, &w).len());
        assert_eq!(quiet.len(), encoded(&newer, &newer, &w).len());
    }

    fn storage(s: &RestoreScratch) -> [(usize, usize); 5] {
        let id = |a: &Vec<u8>| (a.as_ptr() as usize, a.capacity());
        let mut contacts = [id(&s.state.contacts), id(&s.next_contacts)];
        contacts.sort_unstable();
        [
            (s.state.rows.as_ptr() as usize, s.state.rows.capacity()),
            (s.state.chars.as_ptr() as usize, s.state.chars.capacity()),
            id(&s.state.constraints),
            contacts[0],
            contacts[1],
        ]
    }

    #[test]
    fn p16_every_split_of_a_three_span_delta_reuses_both_buffers() {
        let (w, a, b) = fixture();
        for (old, new) in [(&a, &b), (&b, &a)] {
            let code = encoded(old, new, &w);
            let mut image = RestoreImage::new(16 * 1024, 8);
            image.store(9, new, &w).unwrap();
            let mut s = RestoreScratch::new(8, b.contacts.len(), b.constraints.len(), 4);
            let held = storage(&s);
            let mut tight = RestoreScratch::new(8, b.contacts.len() - 1, b.constraints.len(), 4);
            for cut in 0..=code.len() {
                // Start the reverse delta 'cut' bytes before the ring's
                // first end. It spans a 7-byte extension and wraps.
                let mut pool = DeltaRingV4::new(7);
                pool.head = (POOL_IN_RING - cut - 3) as u64;
                pool.tail = pool.head;
                pool.push_tick(9, &[3; 3]).unwrap();
                pool.store_delta(8, &code).unwrap();
                assert_eq!(s.restore(&image, &pool, new, &w, 8), Ok(old));
                assert_eq!(held, storage(&s));
                assert!(tight.restore(&image, &pool, new, &w, 8).is_err());
                // An invalid slot checked after contacts have already been
                // swapped is private. Next valid restore must still succeed.
                let mut bad = code.clone();
                bad.push(0);
                pool.drop_after(8);
                pool.push_tick(9, &[3; 3]).unwrap();
                pool.store_delta(8, &bad).unwrap();
                assert!(s.restore(&image, &pool, new, &w, 8).is_err());
                assert_eq!(held, storage(&s));
            }
        }
    }

    #[test]
    fn p16_workspace_payloads_at_session_limits() {
        for (b, p, c, h, bytes) in [
            (512, 1024, 24, 23600, 551824),
            (768, 1024, 64, 6992, 633200),
            (4096, 4096, 128, 74160, 2530768),
        ] {
            let s = RestoreScratch::new(b, 204 * p + 16, h, c);
            let [(_, rows), (_, chars), (_, constraints), (_, a), (_, b)] = storage(&s);
            assert_eq!(
                rows * size_of::<BodyRow144>()
                    + chars * size_of::<CharSnap>()
                    + constraints
                    + a
                    + b,
                bytes
            );
        }
    }

    #[test]
    fn p16_invalid_metadata_is_refused_before_cursor_arithmetic() {
        let mut pool = DeltaRingV4::new(7);
        pool.push_tick(u64::MAX, &[1]).unwrap();
        pool.push_tick(1, &[2]).unwrap();
        assert!(!pool.intact(u64::MAX - 1));
        pool.first = 3;
        assert!(!pool.intact(0));
        pool.first = 0;
        pool.tail = pool.head + 1;
        assert!(!pool.intact(0));
        assert!(!RestoreImage::new(0, 1).intact());
        let (w, a, b) = fixture();
        let mut image = RestoreImage::new(16 * 1024, 8);
        image.store(1, &a, &w).unwrap();
        image.set_field(8, u32::MAX as usize);
        assert!(encode_point_delta(&image, &b, &w, &mut [0; 1024]).is_err());
    }

    #[test]
    fn p16_four_lane_crc_matches_serial_at_block_and_wrap_boundaries() {
        let mut rng = SplitMix64::new(242260);
        let bytes: Vec<u8> = (0..263731).map(|_| rng.next_u32() as u8).collect();
        let mut serial = 0x65432198u32;
        let mut begin = 0;
        for end in [
            0,
            1,
            7,
            8,
            9,
            1023,
            1024,
            1025,
            2047,
            2048,
            2049,
            81920,
            262144,
            bytes.len(),
        ] {
            let before = serial;
            for &b in &bytes[begin..end] {
                serial ^= u32::from(b);
                for _ in 0..8 {
                    serial = (serial >> 1) ^ if serial & 1 == 0 { 0 } else { 0x82f63b78 };
                }
            }
            assert_eq!(crc32c(!before, &bytes[begin..end]), !serial);
            assert_eq!(crc32c(!0x65432198, &bytes[..end]), !serial);
            begin = end;
        }
    }
    #[test]
    fn p16_all_byte_masks_match_scalar_wire_across_both_seams() {
        // Independent ordered packing. Exercise low and high input bits,
        // exact fit at a nonzero offset, every missing byte and every
        // split of a complete record into three spans, including empties.
        for mask in 0u8..=255 {
            let mut word = [0u8; 8];
            let mut wire = if mask == 0 { vec![0] } else { vec![0x80, mask] };
            for (i, x) in word.iter_mut().enumerate() {
                if mask & (1 << i) != 0 {
                    *x = [1, 0x80, 0xff, 0x7f, 2, 0xc1, 0x40, 0xfe][i];
                    wire.push(*x);
                }
            }
            let n = wire.len();
            // The body writer is always followed by a stream header.
            // Even with only that header left, the final wire is exact.
            let mut scratch = [0xaa; 24];
            let mut body = SnapWriter {
                dst: &mut scratch[..n + 8],
                pos: 0,
            };
            let mut run = 0;
            body.put_word::<true>(u64::from_le_bytes(word), &mut run)
                .unwrap();
            if run != 0 {
                body.put(&[run - 1]).unwrap();
            }
            body.put(&[0xcc; 8]).unwrap();
            assert_eq!(body.pos, n + 8);
            assert_eq!(&scratch[..n], &wire);
            assert_eq!(scratch[n..n + 8], [0xcc; 8]);
            assert!(scratch[n + 8..].iter().all(|&b| b == 0xaa));
            let mut dst = [0xaa; 14];
            let put = |out: &mut [u8]| SnapWriter { dst: out, pos: 2 }.put_code(&word, &[]);
            assert_eq!(put(&mut dst), Ok(n));
            assert_eq!(&dst[..2], &[0xaa; 2]);
            assert_eq!(&dst[2..2 + n], &wire);
            assert!(dst[2 + n..].iter().all(|&b| b == 0xaa));
            assert_eq!(put(&mut dst[..2 + n]), Ok(n));
            assert!(put(&mut dst[..1 + n]).is_err());
            for i in 0..=n {
                for j in i..=n {
                    let reader = SnapReader::from_parts([&wire[..i], &wire[i..j], &wire[j..]]);
                    let mut restored = [0u8; 8];
                    assert_eq!(reader.apply(&mut restored), Ok(mask != 0));
                    assert_eq!(restored, word);
                }
                if i < n {
                    assert!(apply_code(&wire[..i], &mut [0; 8]).is_err());
                }
                if (2..n).contains(&i) {
                    let mut bad = wire.clone();
                    bad[i] = 0;
                    assert!(apply_code(&bad, &mut [0; 8]).is_err());
                }
            }
        }
    }

    #[test]
    fn p16_erased_bytes_must_be_zero_after_runs_partial_words_and_tails() {
        let mut rng = SplitMix64::new(3621);
        for words in [0, 1, 2, 127, 128, 129, 255, 256] {
            for tail in 0..8 {
                let n = 8 * words + tail;
                let mut new = vec![0u8; n];
                for (i, x) in new.iter_mut().enumerate() {
                    if i < 3 || i + 4 >= n {
                        *x = (rng.next_u32() as u8) | 1;
                    }
                }
                for trim in [0, 1, 2, 3, 7, 8, 9, n / 2, n] {
                    let mut old = new[..n.saturating_sub(trim)].to_vec();
                    if !old.is_empty() {
                        old[0] ^= 0x5a;
                    }
                    let mut dst = [0u8; 128];
                    let mut writer = SnapWriter {
                        dst: &mut dst,
                        pos: 0,
                    };
                    writer.put_item(&new, &old).unwrap();
                    let code = &writer.dst[..writer.pos];
                    for cut in 0..=code.len() {
                        let end = (cut + 3).min(code.len());
                        let mut reader =
                            SnapReader::from_parts([&code[..cut], &code[cut..end], &code[end..]]);
                        let mut out = Vec::with_capacity(1 + old.len());
                        out.push(0xc3);
                        assert_eq!(reader.item(&new, &mut out, 1 + old.len()), Ok(old != new));
                        assert!(reader.done());
                        assert_eq!(out[0], 0xc3);
                        assert_eq!(out[1..], old);
                    }
                    if old.len() < n {
                        for at in [old.len(), (old.len() + n) / 2, n - 1] {
                            new[at] ^= 1;
                            assert!(SnapReader::new(code)
                                .item(&new, &mut Vec::with_capacity(old.len()), old.len())
                                .is_err());
                            new[at] ^= 1;
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn p16_sparse_character_first_change_and_reused_slot_map() {
        // Every field bit of an inactive row matters, including -0.
        for bit in 0..84 * 8 {
            let mut words = [0u64; 11];
            words[bit / 64] = 1u64 << (bit % 64);
            assert!(!char_row_ok(
                0,
                0,
                &CharVirtualContact88::from_words(&words)
            ));
        }
        let (w, mut old, _) = fixture();
        old.chars.resize(128, CharSnap::default());
        for ch in &mut old.chars {
            ch.state.contact_count = 16;
        }
        let mut image = RestoreImage::new(256 * 1024, 8);
        image.store(8, &old, &w).unwrap();
        let mut place = [u16::MAX; 8];
        let mut dst = [0; 4096];
        let (quiet, _) = encode_with_slots(&image, &old, &w, &mut dst, &mut place).unwrap();
        for slot in [0, 63, 64, 127] {
            for row in 0..16 {
                let mut new = old.clone();
                new.chars[slot].contacts[row].order = 1;
                place.fill(u16::MAX);
                assert!(encode_with_slots(&image, &new, &w, &mut dst, &mut place[..7]).is_err());
                let (n, dirty) = encode_with_slots(&image, &new, &w, &mut dst, &mut place).unwrap();
                assert_eq!(dirty, image.dirty());
                assert_eq!(n, quiet + 17 * 2 + 8);
                assert_eq!(&dst[quiet..quiet + 2 * (row + 1)], &vec![0; 2 * (row + 1)]);
                assert!(
                    encode_with_slots(&image, &new, &w, &mut dst[..n - 1], &mut place).is_err()
                );
                assert_eq!(
                    encode_with_slots(&image, &new, &w, &mut dst[..n], &mut place),
                    Ok((n, dirty))
                );
                apply_point_delta(&dst[..n], &mut new, &w).unwrap();
                assert_eq!(new, old);
            }
        }
    }
}
