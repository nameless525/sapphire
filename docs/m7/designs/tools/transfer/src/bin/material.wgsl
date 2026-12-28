// D17 final-state fixture. No metering, reduction or flare arithmetic.
@vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let xy = array(vec2f(-1,-1), vec2f(3,-1), vec2f(-1,3));
    return vec4f(xy[i], 0, 1);
}

@fragment fn seed(@builtin(position) p: vec4f) -> @location(0) vec4u {
    let state = array(
        vec4u(bitcast<vec3u>(vec3f(-0.25, 1.25, 0.125)), 19u),
        vec4u(3u, 2u, 1u, 0u),
        bitcast<vec4u>(vec4f(0.75, 0.375, 0.5, 0.625)),
        vec4u(bitcast<u32>(1.5), 0u, 0u, 0u)
    );
    return state[min(u32(p.x), 3u)];
}

// Read every word of the pinned post layout as raw bits, including neighbors.
@group(0) @binding(0) var<uniform> post: array<vec4u, 83>;

@fragment fn inspect(@builtin(position) p: vec4f) -> @location(0) vec4u {
    return post[min(u32(p.x), 82u)];
}
