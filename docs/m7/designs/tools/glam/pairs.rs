// Optional input capture outside the final game link. Set the file before gameplay.
// Every record is 13 little-endian f32 values with no struct padding.
pub static PAIRS: std::sync::OnceLock<std::fs::File> = std::sync::OnceLock::new();

fn record_pair(target: &Core, pose: &ParryPose, mover: &Core, distance: f32, start: Vec3) {
    use std::io::Write;
    if let (Some(mut out), Core::Segment { segment: a, .. }, Core::Segment { segment: b, .. })
        = (PAIRS.get(), target, mover)
    {
        for segment in [a, b] {
            let h = segment.b.y;
            assert!(h.is_finite() && !h.is_sign_negative());
            let up = Vec3::Y * h;
            assert_eq!(segment.a.to_array().map(f32::to_bits), (-up).to_array().map(f32::to_bits));
            assert_eq!(segment.b.to_array().map(f32::to_bits), up.to_array().map(f32::to_bits));
        }
        let v = pose.translation;
        let q = pose.rotation;
        let words = [
            a.b.y, b.b.y, v.x, v.y, v.z, q.x, q.y, q.z, q.w,
            distance, start.x, start.y, start.z,
        ];
        let mut bytes = [0u8; 52];
        for (slot, f) in bytes.chunks_exact_mut(4).zip(words) {
            slot.copy_from_slice(&f.to_le_bytes());
        }
        out.write_all(&bytes).unwrap();
    }
}
