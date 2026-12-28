// FM4 diagnostic only. Host proves finite RGBA16F, dimensions, tile bits
// and consecutive tap ranges. Means are diagnostic, never the next partial.
struct Pass {
    first: u32,
    end: u32,
    mode: u32,   // 0 native, 1 exact finish, 2 integer, 3 raw tap zero
    flags: u32,  // bit 31 forces dense loads, low 31 bits optional divide coefficient
}
@group(0) @binding(0) var<uniform> params: Pass;
@group(0) @binding(1) var taps: texture_2d_array<f32>;
@group(0) @binding(2) var<storage, read_write> sums: array<vec4u>;
@group(0) @binding(3) var<storage, read_write> means: array<vec4u>;
@group(0) @binding(4) var<storage, read> ends: array<u32>;

struct Pair { lo: vec4u, hi: vec4u }

fn plus(a: Pair, b: Pair) -> Pair {
    let low = a.lo + b.lo;
    return Pair(low, a.hi + b.hi + vec4u(low < a.lo));
}

fn negate_if(a: Pair, bit: vec4u) -> Pair {
    let flip = vec4u(0u) - bit;
    return plus(Pair(a.lo ^ flip, a.hi ^ flip), Pair(bit, vec4u(0u)));
}

// Shift the exact f32 significand to integer multiples of the least half.
// All shift counts are in [0,31], including both arms of every select.
fn units(bits: vec4u) -> Pair {
    let x = bits & vec4u(0x7fffffffu);
    let e = max(x >> vec4u(23u), vec4u(103u));
    let m = select((x & vec4u(0x7fffffu)) | vec4u(0x800000u), vec4u(0u), x == vec4u(0u));
    let left = max(e, vec4u(126u)) - vec4u(126u);
    let right = vec4u(126u) - min(e, vec4u(126u));
    let high = (m >> (vec4u(31u) - left)) >> vec4u(1u);
    return negate_if(Pair((m << left) >> right, high), bits >> vec4u(31u));
}

fn top(a: Pair) -> vec4u {
    return select(firstLeadingBit(max(a.lo, vec4u(1u))),
                  firstLeadingBit(a.hi) + vec4u(32u), a.hi != vec4u(0u));
}

fn step(a: Pair, b: Pair) -> Pair {
    let c = plus(a, b);
    // !c and |c| agree on the top bit except at exact negative powers of two.
    let flip = vec4u(0u) - (c.hi >> vec4u(31u));
    let p = top(Pair(c.lo ^ flip, c.hi ^ flip));
    let k = max(p, vec4u(23u)) - vec4u(23u);
    let mask = (vec4u(1u) << k) - vec4u(1u);
    let bias = (mask >> vec4u(1u)) + ((c.lo >> k) & mask & vec4u(1u));
    let rounded = plus(c, Pair(bias, vec4u(0u)));
    return Pair(rounded.lo & ~mask, rounded.hi);
}

fn sum_bits(a: Pair) -> vec4u {
    let mag = negate_if(a, a.hi >> vec4u(31u));
    let p = top(mag);
    let left = vec4u(23u) - min(p, vec4u(23u));
    let right = max(p, vec4u(23u)) - vec4u(23u);
    let m = ((mag.lo >> right) << left) | ((mag.hi << (vec4u(31u) - right)) << vec4u(1u));
    let bits = (a.hi & vec4u(0x80000000u)) | ((p + vec4u(103u)) << vec4u(23u)) | (m & vec4u(0x7fffffu));
    return select(bits, vec4u(0u), (a.hi | a.lo) == vec4u(0u));
}

// High word of the unsigned product. Split into 16-bit pieces so every
// intermediate fits in 32 bits. Only the host computes a reciprocal.
fn high_product(x: vec4u, y: u32) -> vec4u {
    let xl = x & vec4u(65535u);
    let xh = x >> vec4u(16u);
    let yl = vec4u(y & 65535u);
    let yh = vec4u(y >> 16u);
    let a = xh*yl + ((xl*yl) >> vec4u(16u));
    let b = xl*yh + (a & vec4u(65535u));
    return xh*yh + (a >> vec4u(16u)) + (b >> vec4u(16u));
}

// Remove powers of two. An odd denominator d has no halfway remainder.
// The largest numerator, including bias, is below 2^28.
fn divide(bits: vec4u, n: u32) -> vec4u {
    let s = countTrailingZeros(n);
    let d = n >> s;
    var result = bits - vec4u(s << 23u);
    if d != 1u {
        let m = (bits & vec4u(0x7fffffu)) | vec4u(0x800000u);
        let k = vec4u(firstLeadingBit(d));
        let b = k + vec4u((m << k) < vec4u(d << 23u));
        let x = (m << b) + vec4u(d >> 1u);
        let coeff = params.flags & 0x7fffffffu;
        var q: vec4u;
        if coeff != 0u { q = high_product(x, coeff); }
        else { q = x / vec4u(d); }
        result = ((result & vec4u(0xff800000u)) - (b << vec4u(23u))) | (q - vec4u(0x800000u));
    }
    return select(result, vec4u(0u), bits == vec4u(0u));
}

fn pixel(p: vec2u, size: vec2u, mask: u32) {
    if any(p >= size) { return; }
    let i = p.y * size.x + p.x;
    if params.mode == 3u {
        sums[i] = bitcast<vec4u>(textureLoad(taps, p, 0, 0));
        return;
    }
    var previous = vec4u(0u);
    if params.first > 0u { previous = sums[i]; }
    var native = bitcast<vec4f>(previous);
    var pair = Pair();
    if params.mode == 2u { pair = units(previous); }
    var value = vec4f(0.0);
    var exact = Pair();
    var load = true;
    for (var j = params.first; j < params.end; j++) {
        if load {
            value = textureLoad(taps, p, j, 0);
            if params.mode == 2u { exact = units(bitcast<vec4u>(value)); }
        }
        if params.mode == 2u { pair = step(pair, exact); }
        else { native += value; }
        load = (mask & (1u << j)) != 0u;
    }
    var total = bitcast<vec4u>(native);
    if params.mode == 2u { total = sum_bits(pair); }
    // +0 initial accumulator and round-to-nearest imply canonical positive zero.
    total = select(total, vec4u(0u), (total << vec4u(1u)) == vec4u(0u));
    sums[i] = total;
    if params.mode == 0u {
        means[i] = bitcast<vec4u>(bitcast<vec4f>(total) / f32(params.end));
    } else {
        means[i] = divide(total, params.end);
    }
}

@compute @workgroup_size(16, 8)
fn shutter(@builtin(workgroup_id) tile: vec3u, @builtin(local_invocation_id) lane: vec3u) {
    let size = textureDimensions(taps);
    let index = tile.y * ((size.x + 15u) / 16u) + tile.x;
    var mask = 0xffffu;
    if params.flags < 0x80000000u {
        // Diagnostic prefixes can end in the middle of a 16-tap run.
        mask = ends[index] | (1u << (params.end - 1u));
    }
    let p = tile.xy * 16u + lane.xy;
    pixel(p, size, mask);
    pixel(p + vec2u(0u, 8u), size, mask);
}
