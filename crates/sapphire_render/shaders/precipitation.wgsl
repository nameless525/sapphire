// Falling rain and snow (M6 W6; `sapphire_render::precipitation`, whose docs have the design): one
// instanced draw a layer of the weather's precipitation, four vertices a drop and nothing kept between
// frames. Each drop is a hash of its index and its slot's cycle (`procedural_particles.wgsl`), in a
// box about the camera that the world's drops wrap through, so the camera moving moves none of them;
// it falls and drifts in the frame's wind (`wind.wgsl`) for one cycle of its slot and is born again
// elsewhere, so a gust bends the rain without any drop leaping. Below the shelter's height it
// collapses, a splash on the occluder's top standing in for the first moments of its fall past it.
// The program is frame.wgsl, materials.wgsl, wind.wgsl, procedural_particles.wgsl, then this file.

// `precipitation::AFTER_RESOLVE_CONSTANT`: this pipeline draws over temporal AA's resolved frame, at
// the output's size, unjittered, testing depth by hand against the scene prepass's; otherwise at the
// end of the main pass, against its depth.
override PRECIPITATION_AFTER_RESOLVE: bool = false;

// A layer's kind (`PrecipitationKind`'s order); Y5 adds hail and dust.
const PRECIPITATION_RAIN: u32 = 0u;
const PRECIPITATION_SNOW: u32 = 1u;
// What a drop draws as.
const PRECIPITATION_STREAK: u32 = 0u;
const PRECIPITATION_FLAKE: u32 = 1u;
const PRECIPITATION_SPLASH: u32 = 2u;
// The hash's draws a drop takes: where it starts, and its slot's phase.
const PRECIPITATION_DRAW_X: u32 = 0u;
const PRECIPITATION_DRAW_Y: u32 = 1u;
const PRECIPITATION_DRAW_Z: u32 = 2u;
const PRECIPITATION_DRAW_PHASE: u32 = 3u;
const PRECIPITATION_DRAW_SWAY: u32 = 4u;
// Over what share of its cycle a drop fades in and out, and of the box's half it fades at an edge.
const PRECIPITATION_CYCLE_FADE: f32 = 0.1;
const PRECIPITATION_EDGE_FADE: f32 = 0.15;
// The narrowest a drop draws, in output pixels: thinner, it would shimmer between pixels.
const PRECIPITATION_MIN_PIXELS: f32 = 0.6;
// How far a drop may lie behind a surface and still show, in meters of view depth.
const PRECIPITATION_SOFT: f32 = 0.1;
// How much of the key light a drop gives back, and of the sky's light: a raindrop's water passes most
// of it on, where a snowflake's ice scatters it back white, brighter than the sky behind it.
const PRECIPITATION_RAIN_LIGHT: vec2<f32> = vec2<f32>(1.0, 0.1);
const PRECIPITATION_SNOW_LIGHT: vec2<f32> = vec2<f32>(1.6, 0.4);

// One layer (`precipitation::GpuLayer`, 80 bytes at a 256-byte stride): the draw's uniform.
struct PrecipitationLayer {
    // x: the kind; y: its drops; z: 1 with splashes; w: its seed.
    counts: vec4<u32>,
    // x: fall speed, m/s; y: meters a second of drift a unit of wind; z: a drop's half width, m;
    // w: a streak's length in seconds of its fall.
    motion: vec4<f32>,
    // x: the box's half width; y: its half height; z: how far above the eye its centre is; w: opacity.
    shape: vec4<f32>,
    // rgb: how much light it gives back; a: a splash's seconds.
    color: vec4<f32>,
    // The shelter map's place (frame.wgsl's `shelter_height`).
    shelter: vec4<f32>,
}

@group(2) @binding(8) var<uniform> precipitation: PrecipitationLayer;
@group(2) @binding(9) var<uniform> wind: WindUniforms;
@group(2) @binding(10) var precipitation_shelter: texture_2d<u32>;
// Read only after the resolve.
@group(2) @binding(11) var precipitation_scene_depth: texture_depth_2d;

struct PrecipitationVaryings {
    @builtin(position) clip_position: vec4<f32>,
    // x across the drop, y along it, each -1 to 1.
    @location(0) uv: vec2<f32>,
    // rgb: its light, fogged; a: its opacity.
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) shape: u32,
}

fn precipitation_clip(world: vec3<f32>) -> vec4<f32> {
    if PRECIPITATION_AFTER_RESOLVE {
        return view.unjittered_clip_from_world * vec4<f32>(world, 1.0);
    }
    return view.clip_from_world * vec4<f32>(world, 1.0);
}

// A drop that draws nothing: every corner at one point outside the view.
fn precipitation_none() -> PrecipitationVaryings {
    return PrecipitationVaryings(vec4<f32>(2.0, 2.0, 2.0, 1.0), vec2<f32>(0.0), vec4<f32>(0.0), PRECIPITATION_STREAK);
}

@vertex
fn vs_precipitation(@builtin(vertex_index) vertex: u32, @builtin(instance_index) index: u32) -> PrecipitationVaryings {
    let layer = precipitation;
    let kind = layer.counts.x;
    let fall = layer.motion.x;
    let half = vec3<f32>(layer.shape.x, layer.shape.y, layer.shape.x);
    let center = view.position.xyz + vec3<f32>(0.0, layer.shape.z, 0.0);

    // Its slot's cycle: one fall through the box's height, from a phase of its own.
    let slot = particles_hash(index ^ layer.counts.w);
    let period = 2.0 * half.y / fall;
    let cycles = frame.time.x / period + particles_unit(slot, PRECIPITATION_DRAW_PHASE);
    let cycle = floor(cycles);
    let share = cycles - cycle;
    let age = share * period;
    let wrapped = cycle - 256.0 * floor(cycle / 256.0);
    let key = particles_hash(slot ^ particles_hash(u32(wrapped)));
    let unit = vec3<f32>(
        particles_unit(key, PRECIPITATION_DRAW_X),
        particles_unit(key, PRECIPITATION_DRAW_Y),
        particles_unit(key, PRECIPITATION_DRAW_Z),
    );
    let start = (unit * 2.0 - 1.0) * half;

    // Falling, and drifting in the air where it falls.
    let still = particles_wrap(start + vec3<f32>(0.0, -fall * age, 0.0), center, half);
    let air = wind_air(wind.current, 0u, still) * layer.motion.y;
    let velocity = vec3<f32>(air.x, -fall, air.z);
    var position = start + velocity * age;
    if kind == PRECIPITATION_SNOW {
        // A flake flutters across its fall.
        let sway = particles_turn(fract(age * 0.35 + particles_unit(key, PRECIPITATION_DRAW_SWAY)));
        position += vec3<f32>(sway.x, 0.0, sway.y) * 0.25;
    }
    let offset = position - center;
    let wrapped_offset = offset - 2.0 * half * floor(offset / (2.0 * half) + 0.5);
    position = center + wrapped_offset;
    let edge = clamp((half - abs(wrapped_offset)) / (half * PRECIPITATION_EDGE_FADE), vec3<f32>(0.0), vec3<f32>(1.0));
    let born = saturate(share / PRECIPITATION_CYCLE_FADE) * saturate((1.0 - share) / PRECIPITATION_CYCLE_FADE);
    var opacity = layer.shape.w * min(min(edge.x, edge.y), edge.z) * born;

    // Under the shelter: collapsed, or a splash on its top for the first moments past it. A drop is
    // tested by its lowest point, so a streak whose middle is still above a roof never reaches under it.
    let slant = velocity.xz / fall;
    var shape = select(PRECIPITATION_STREAK, PRECIPITATION_FLAKE, kind == PRECIPITATION_SNOW);
    var axis = normalize(velocity);
    var half_size = vec2<f32>(layer.motion.z, 0.5 * length(velocity) * layer.motion.w);
    let reach = select(half_size.y * abs(axis.y), half_size.x, kind == PRECIPITATION_SNOW);
    let low = position.y - reach;
    let above = shelter_height(precipitation_shelter, layer.shelter, position.xz);
    let back = position.xz - slant * max(above - low, 0.0);
    let roof = shelter_height(precipitation_shelter, layer.shelter, back);
    if low < roof {
        let past = (roof - low) / fall;
        let splashing = kind == PRECIPITATION_RAIN && layer.counts.z != 0u && past < layer.color.a;
        if !splashing {
            return precipitation_none();
        }
        let grown = past / layer.color.a;
        position = vec3<f32>(back.x, roof + 0.02, back.y);
        shape = PRECIPITATION_SPLASH;
        axis = vec3<f32>(0.0, 1.0, 0.0);
        half_size = vec2<f32>(0.05 + 0.1 * grown, 0.02 + 0.03 * grown) * (layer.motion.z / 0.006);
        opacity *= 1.0 - grown;
    } else if kind == PRECIPITATION_SNOW {
        half_size = vec2<f32>(layer.motion.z);
    }

    // At least the narrowest a pixel holds, at its distance.
    let to_eye = view.position.xyz - position;
    let distance = length(to_eye);
    // After the resolve it draws at the output's size, `view.lines.x` times the scene's.
    let rows = select(view.viewport.y, view.viewport.y * view.lines.x, PRECIPITATION_AFTER_RESOLVE);
    let pixel = 2.0 * distance / (view.clip_from_view[1][1] * rows);
    half_size.x = max(half_size.x, PRECIPITATION_MIN_PIXELS * pixel);
    let v = view.view_from_world;
    var across = vec3<f32>(v[0].x, v[1].x, v[2].x);
    var along = vec3<f32>(v[0].y, v[1].y, v[2].y);
    if shape == PRECIPITATION_STREAK {
        let side = cross(axis, to_eye / max(distance, 1e-6));
        across = select(across, normalize(side), dot(side, side) > 1e-8);
        along = axis;
    }
    let corner = vec2<f32>(f32(vertex & 1u), f32(vertex >> 1u)) * 2.0 - 1.0;
    let world = position + across * corner.x * half_size.x + along * corner.y * half_size.y;

    // Lit by the sky above and a little of the key light, fogged on its way to the eye.
    let shares = select(PRECIPITATION_RAIN_LIGHT, PRECIPITATION_SNOW_LIGHT, kind == PRECIPITATION_SNOW);
    let light = layer.color.rgb
        * (ambient_light(vec3<f32>(0.0, 1.0, 0.0)) * shares.x + frame.sun_radiance.rgb * shares.y);
    var out: PrecipitationVaryings;
    out.clip_position = precipitation_clip(world);
    out.uv = corner;
    out.color = vec4<f32>(fogged(light, position, 1.0), opacity);
    out.shape = shape;
    return out;
}

// How much of a drop's quad it covers, at its corner coordinates.
fn precipitation_coverage(in: PrecipitationVaryings) -> f32 {
    let r = in.uv;
    var coverage = saturate(1.0 - dot(r, r));
    if in.shape == PRECIPITATION_STREAK {
        // Thin across, tapering to its ends.
        coverage = saturate(1.0 - abs(r.x)) * saturate(1.0 - r.y * r.y);
    }
    return coverage;
}

// In the main pass, whose depth test has hidden it behind the scene's surfaces.
@fragment
fn fs_precipitation(in: PrecipitationVaryings) -> @location(0) vec4<f32> {
    let alpha = precipitation_coverage(in) * in.color.a;
    return vec4<f32>(in.color.rgb * alpha, alpha);
}

// Over temporal AA's frame, with no depth test: how much shows past the scene's surfaces, by the view
// depth to the surfaces around the pixel, as the effects test theirs (`vfx.wgsl`'s `vfx_scene_fade`). An
// entry of its own, so the main pass's pipeline never binds the scene's depth.
@fragment
fn fs_precipitation_resolved(in: PrecipitationVaryings) -> @location(0) vec4<f32> {
    let depths = textureGather(
        precipitation_scene_depth,
        character_sampler,
        in.clip_position.xy * view.viewport.zw / view.lines.x,
    );
    let near = view.clip_from_view[3][2];
    let own = near / in.clip_position.z;
    let scene = near / max(depths, vec4<f32>(1e-9));
    let fade = dot(saturate((scene - vec4<f32>(own)) / PRECIPITATION_SOFT), vec4<f32>(0.25));
    let alpha = precipitation_coverage(in) * in.color.a * fade;
    return vec4<f32>(in.color.rgb * alpha, alpha);
}
