/// Test-only direct access to each code as delivered to the existing K5 fitter.
pub fn sample_code(
    s: [f32; 3],
    w: [f32; 3],
    code: [i16; 2],
    history: [i16; 3],
) -> Option<([[f32; 3]; 3], [i16; 3])> {
    let lock = CompactFootLock16 {
        anchor: w,
        lock_weight_q15: 32767,
        flags: 1,
    };
    let c = limb::fit([s, w], code, history, Some(lock), 0.32, 0.27)?;
    let base = c.q.0.unpack();
    let lower = base.mul(limb::unpack_hinge(c.q.1));
    let e = v3_add(s, base.rotate_vec3([0., -0.32, 0.]));
    let tip = v3_add(e, lower.rotate_vec3([0., -0.27, 0.]));
    Some(([e, tip, unpack_vec3_q12(c.ef)], c.bend))
}
pub fn code_for(ray: [f32; 3]) -> [i16; 2] {
    limb::pack_pole(ray)
}
pub fn warm_bend(s: [f32; 3], w: [f32; 3], p: [f32; 3], history: [i16; 3]) -> Option<[i16; 3]> {
    Some(limb::fit([s, w], limb::pack_pole(p), history, None, 0.32, 0.27)?.bend)
}
