#![forbid(unsafe_code)]

use sapphire_math::{Affine3A, Mat3A, Mat4, Quat, Transform, Vec3, Vec3A, Vec4, det};
use std::{
    hint::black_box,
    io::{self, Write},
};

const _: () = {
    assert!(align_of::<Vec4>() == 16 && size_of::<Vec4>() == 16);
    assert!(align_of::<Vec3A>() == 16 && size_of::<Vec3A>() == 16);
    assert!(align_of::<Quat>() == 16 && size_of::<Quat>() == 16);
    assert!(align_of::<Mat4>() == 16 && size_of::<Mat4>() == 64);
};

// Keep these calls visible to the disassembler. Do not substitute Vec4::lerp_monotonic.
#[inline(never)]
fn linear(a: Vec4, b: Vec4, t: f32) -> Vec4 {
    a.lerp(b, t)
}

#[inline(never)]
fn product(a: Quat, b: Quat) -> Quat {
    a * b
}

#[inline(never)]
fn rotate(q: Quat, v: Vec3) -> Vec3 {
    q * v
}

#[inline(never)]
fn cross(a: Vec3A, b: Vec3A) -> Vec3A {
    a.cross(b)
}

#[inline(never)]
fn blend(a: &Transform, b: &Transform, t: f32) -> Quat {
    a.lerp(b, t).rotation
}

#[inline(never)]
fn mat4_mul(m: Mat4, v: Vec4) -> (Vec4, Vec4) {
    (m.mul_vec4(v), m.mul_transpose_vec4(v))
}

#[inline(never)]
fn mat3a_mul(m: Mat3A, v: Vec3A) -> (Vec3A, Vec3A) {
    (m.mul_vec3a(v), m.mul_transpose_vec3a(v))
}

#[inline(never)]
fn affine3a_xform(a: Affine3A, p: Vec3A) -> Vec3A {
    a.transform_point3a(p)
}

#[inline(never)]
fn vec4_fma_dot(a: Vec4, b: Vec4, c: Vec4, t: f32) -> (Vec4, Vec4, f32) {
    (a.mul_add(b, c), a.lerp_monotonic(b, t), a.dot(b))
}

#[inline(never)]
fn vec3a_fma_dot(a: Vec3A, b: Vec3A, c: Vec3A, t: f32) -> (Vec3A, Vec3A, f32) {
    (a.mul_add(b, c), a.lerp_monotonic(b, t), a.dot(b))
}

fn main() -> io::Result<()> {
    let mut output = io::BufWriter::new(io::stdout().lock());
    let mut state = 0x12345678_u32;
    let mut signed = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        ((state >> 8) as f32 - 8388608.0) / 8388608.0
    };
    // Stock ASIMD dot4 adds adjacent pairs. The SSE2 grouping is required of the split build only.
    let (mut dot4, mut dot3) = (0u32, 0u32);
    for index in 0..4096 {
        let (a, b, t, v) = black_box(if index == 0 {
            // The exact M6 det::quat_rotate_is_glams_on_x86_64 witness.
            (
                Quat::from_xyzw(-0.14329718, -0.32159227, 0.80328304, -0.48039642),
                Quat::from_xyzw(0.5, -0.5, 0.5, -0.5),
                0.375,
                Vec3::new(0.19963431, 1.8570969, 1.2116868),
            )
        } else {
            let a = det::quat_normalize(Quat::from_array(std::array::from_fn(|_| signed())));
            let b = det::quat_normalize(Quat::from_array(std::array::from_fn(|_| signed())));
            (
                a,
                b,
                signed().abs(),
                Vec3::new(signed(), signed(), signed()),
            )
        });
        assert!(a.is_normalized() && b.is_normalized());
        let l = linear(a.into(), b.into(), t);
        let p = product(a, b);
        let r = rotate(a, v);
        let c = cross(a.xyz().into(), v.into());
        let s = blend(
            &Transform::from_rotation(a),
            &Transform::from_rotation(b),
            t,
        );
        let d = det::quat_slerp(a, b, t);
        // Exercise mat4/mat3a/affine3a/vec4/vec3a FMA & SSE2-parity dot reductions in the linked image.
        let m4 = Mat4::from_rotation_translation(a, v);
        let (mv, mtv) = mat4_mul(m4, a.into());
        let (m3v, m3tv) = mat3a_mul(Mat3A::from_mat4(m4), v.into());
        let ap = affine3a_xform(Affine3A::from_mat4(m4), v.into());
        let (v4m, v4l, v4d) = vec4_fma_dot(a.into(), b.into(), mv, t);
        let (v3m, v3l, v3d) = vec3a_fma_dot(a.xyz().into(), v.into(), ap, t);
        let av = Vec4::from(a);
        let bv = Vec4::from(b);
        let sse2_dot4 = (av.x * bv.x + av.z * bv.z) + (av.y * bv.y + av.w * bv.w);
        dot4 += u32::from(v4d.to_bits() != sse2_dot4.to_bits());
        let sse2_dot3 = (av.x * v.x + av.y * v.y) + av.z * v.z;
        dot3 += u32::from(v3d.to_bits() != sse2_dot3.to_bits());
        black_box((mtv, m3v, m3tv, v4m, v4l, v3m, v3l));
        assert_eq!(
            p.to_array().map(f32::to_bits),
            det::quat_mul(a, b).to_array().map(f32::to_bits)
        );
        if index == 0 {
            assert_eq!(
                det::quat_rotate(a, v).to_array().map(f32::to_bits),
                [0x3fcce05e, 0xbfc5acba, 0x3dcc7e36]
            );
        }
        for field in [
            &a.to_array()[..],
            &b.to_array(),
            &[t],
            &v.to_array(),
            &l.to_array(),
            &p.to_array(),
            &r.to_array(),
            &c.to_array(),
            &s.to_array(),
            &d.to_array(),
        ] {
            for x in field {
                assert!(x.is_finite());
                output.write_all(&x.to_le_bytes())?;
            }
        }
    }
    output.flush()?;
    eprintln!("dot4={dot4} dot3={dot3}");
    Ok(())
}
