// Research-only instrumentation included in the scratch copy of narrow.rs.
// The unmodified GJK code still chooses and maps the support point.
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering::Relaxed};

pub static CLOSE: AtomicU64 = AtomicU64::new(0);
pub static ARM: AtomicU8 = AtomicU8::new(0);

// Same grouping as sapphire_math::det::quat_rotate, without the SIMD cross.
fn split(q: glam::Quat, v: Vec3) -> Vec3 {
    let b = Vec3::new(q.x, q.y, q.z);
    v * (q.w * q.w - b.length_squared()) + b * (v.dot(b) * 2.0)
        + b.cross(v) * (q.w * 2.0)
}

struct Probe<'a> {
    inner: &'a dyn SupportMap,
    pair: bool,
}

impl SupportMap for Probe<'_> {
    fn local_support_point(&self, d: Vec3) -> Vec3 {
        self.inner.local_support_point(d)
    }

    fn support_point(&self, pose: &ParryPose, d: Vec3) -> Vec3 {
        let arm = ARM.load(Relaxed);
        if arm == 0 {
            return self.inner.support_point(pose, d);
        }
        let q = pose.rotation.inverse();
        let native = q * d;
        let separate = split(q, d);
        let local = match arm {
            1 => separate,
            2 => native,
            3 if self.pair => Vec3::new(native.x, separate.y, native.z),
            4 if self.pair => Vec3::new(separate.x, native.y, separate.z),
            _ => native,
        };
        if self.pair && (arm == 3 || arm == 5) {
            let a = self.local_support_point(native);
            let b = self.local_support_point(separate);
            if a != b {
                eprintln!(
                    "END {} {:?} {:?} {} {} {} {}",
                    CLOSE.load(Relaxed), q.to_array().map(f32::to_bits),
                    d.to_array().map(f32::to_bits), native.y.to_bits(),
                    separate.y.to_bits(), a.y.to_bits(), b.y.to_bits()
                );
            }
        }
        let s = self.local_support_point(local);
        if arm == 2 {
            pose.translation + split(pose.rotation, s)
        } else {
            pose * s
        }
    }
}
