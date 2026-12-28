// Exactly representable integer fixture for the graph and view contract.
// This deliberately avoids calibration, sampler rounding and tone mapping.
@group(0) @binding(0) var source: texture_2d<f32>;

@vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let xy = array(vec2f(-1,-1), vec2f(3,-1), vec2f(-1,3));
    return vec4f(xy[i], 0, 1);
}

@fragment fn seed(@builtin(position) p:vec4f) -> @location(0) vec4f {
    let xy = vec2u(p.xy);
    let impulse = all(xy == vec2u(16,8)) || all(xy == vec2u(639,294));
    return vec4f(vec2f(xy % vec2u(31)), select(0.,63.,impulse), 1.);
}

@fragment fn reduce(@builtin(position) p:vec4f) -> @location(0) vec4f {
    let size = textureDimensions(source, 0);
    let lo = vec2u(p.xy) * 2u;
    // Extend the final footprint to the outer edge of odd-size sources.
    let hi = select(lo+1u, size-1u, lo+3u >= size);
    let a = textureLoad(source, lo, 0).rgb;
    let b = textureLoad(source, vec2u(hi.x,lo.y), 0).rgb;
    let c = textureLoad(source, hi, 0).rgb;
    return vec4f(floor((a+b+2.*c)*0.25), 1.);
}

// Stack all levels in a separate diagnostic target through one range binding.
@fragment fn inspect(@builtin(position) p:vec4f) -> @location(0) vec4f {
    var xy = vec2u(p.xy);
    for (var i=0u; i<4u; i++) {
        let size = textureDimensions(source,i);
        if xy.y < size.y {
            if xy.x < size.x { return textureLoad(source,xy,i); }
            break;
        }
        xy.y -= size.y;
    }
    return vec4f(0.);
}
