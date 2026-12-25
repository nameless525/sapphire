// The frame's stateless particles (M6 N8b; `sapphire_render::vfx::stateless`, whose docs have the design): one
// instanced draw of every drawn instance's slots, four vertices a particle, each particle a closed-form function of
// its instance's seed and age (`procedural_particles.wgsl`'s `stateless_particle`) evaluated here, with nothing kept
// between frames; a dead one collapses to a quad of no area. No compute and no indirect draw. Shaded by `vfx.wgsl`'s
// fragment stages, as the sprites are: its shapes, and the painted sheets' textured variant. The program is
// frame.wgsl, materials.wgsl, vfx.wgsl, procedural_particles.wgsl, then this file.

// Mirrors `stateless::GpuStatelessLook`: what a particle shows beyond its closed form.
struct StatelessLook {
    // A painted sheet's flags as a sprite carries them (VFX_SHEET, VFX_COVERAGE_IN_ALPHA) and its first layer above
    // VFX_SHEET_LAYER_SHIFT; 0 shows the emitter's shape.
    sheet: u32,
    // The sheet's frames, at least 1.
    frames: u32,
    // How they turn: STATELESS_SHEET_LIFE, _HELD or _LOOPED.
    timing: u32,
    // Frames a second of the particle's age, at a rate.
    rate: f32,
}

// Mirrors `stateless::GpuStatelessUniforms`.
struct StatelessUniforms {
    // How many instances draw: what a slot's instance is searched among.
    instances: u32,
    // Whether the frame draws through the sheet variant: otherwise every particle shows its shape, its look unread.
    sheets: u32,
    padding: vec2<u32>,
}

// `VfxSheetTiming`'s, as `GpuStatelessLook::timing` codes them.
const STATELESS_SHEET_LIFE: u32 = 0u;
const STATELESS_SHEET_LOOPED: u32 = 2u;
const STATELESS_FACING_VELOCITY: u32 = 1u;
// Meters a second under which a particle faces the camera, as one standing still: a slower one's speed can square to
// zero before its velocity is zero, and dividing by it would put the quad nowhere.
const STATELESS_LEAST_SPEED: f32 = 1e-18;
// Halvings that find any slot's instance among `stateless::MAX_DRAWN_INSTANCES` (256).
const STATELESS_SEARCH_STEPS: u32 = 9u;

// The vertex stage alone reads these, as the sprites' (frame.wgsl leaves the fragment stage no storage buffer).
@group(2) @binding(4) var<storage, read> stateless_emitters: array<StatelessEmitter>;
@group(2) @binding(5) var<storage, read> stateless_looks: array<StatelessLook>;
@group(2) @binding(6) var<storage, read> stateless_instances: array<StatelessInstance>;
@group(2) @binding(7) var<uniform> stateless: StatelessUniforms;

// The drawn instance whose slots hold the frame's slot `slot`: the last whose first slot is at or before it, its
// instances laid out one after another in the order they draw.
fn stateless_instance_of(slot: u32) -> u32 {
    // The answer lies in [low, low + count): the first instance's slots start at 0, at or before any slot.
    var low = 0u;
    var count = stateless.instances;
    for (var step = 0u; step < STATELESS_SEARCH_STEPS; step++) {
        if count <= 1u {
            break;
        }
        let half = count / 2u;
        let middle = low + half;
        if stateless_instances[middle].ids.z <= slot {
            low = middle;
            count -= half;
        } else {
            count = half;
        }
    }
    return low;
}

// The painted frame a particle `age` seconds old shows at `life` of its life (`VfxSheet::frame`): held whole until
// the next, as drawn effects are.
fn stateless_sheet_frame(look: StatelessLook, age: f32, life: f32) -> u32 {
    let frames = max(look.frames, 1u);
    var turned = age * look.rate;
    if look.timing == STATELESS_SHEET_LIFE {
        turned = life * f32(frames);
    }
    let frame = u32(max(turned, 0.0));
    return select(min(frame, frames - 1u), frame % frames, look.timing == STATELESS_SHEET_LOOPED);
}

@vertex
fn vs_vfx_stateless(@builtin(vertex_index) vertex: u32, @builtin(instance_index) slot: u32) -> VfxVaryings {
    // A triangle strip: (0, 0), (1, 0), (0, 1), (1, 1).
    let corner = vec2<f32>(f32(vertex & 1u), f32((vertex >> 1u) & 1u));
    var out: VfxVaryings;
    // A dead particle, or a slot its instance leaves out: a quad of no area, off the screen.
    out.clip_position = vec4<f32>(2.0, 2.0, 0.0, 1.0);
    out.uv = corner;
    out.color = vec4<f32>(0.0);
    out.core = vec4<f32>(0.0);
    out.air = vec4<f32>(0.0);
    out.cross_section = vec3<f32>(0.0);
    out.layer = 0u;
    let instance = stateless_instances[stateless_instance_of(slot)];
    let drawn = slot - instance.ids.z;
    if drawn >= instance.ids.w {
        return out;
    }
    // Every stride-th of its emitter's slots (M6 N10): 2 where its effect is thinned by its distance, else each.
    let index = drawn * max(u32(instance.wrap_center.w), 1u);
    let emitter = stateless_emitters[instance.ids.y];
    let particle = stateless_particle(emitter, instance, index);
    if !particle.alive {
        return out;
    }
    let kinds = emitter.counts.z;
    let local = corner * 2.0 - 1.0;
    // The camera's axes in the world: the view matrix's rows.
    let v = view.view_from_world;
    let right = vec3<f32>(v[0].x, v[1].x, v[2].x);
    let up = vec3<f32>(v[0].y, v[1].y, v[2].y);
    var world: vec3<f32>;
    let speed = length(particle.velocity);
    if ((kinds >> 4u) & 3u) == STATELESS_FACING_VELOCITY && speed > STATELESS_LEAST_SPEED {
        // Its length along its velocity, its width turned as far toward the camera as that leaves, as a sprite's.
        let half_length = particle.half_width + speed * emitter.look.z;
        let along = particle.velocity / speed;
        let side = safe_normalize(cross(along, view.position.xyz - particle.position));
        world = particle.position + side * (local.x * particle.half_width) + along * (local.y * half_length);
    } else {
        let c = cos(particle.rotation);
        let s = sin(particle.rotation);
        let quad = local * particle.half_width;
        world = particle.position + right * (c * quad.x - s * quad.y) + up * (s * quad.x + c * quad.y);
    }
    var color = particle.color * vfx.emissive;
    if ((kinds >> 16u) & 1u) != 0u {
        color = particle.color * (ambient_light(vec3<f32>(0.0, 0.5, 0.0)) + frame.sun_radiance.rgb * VFX_LIT_KEY);
    }
    out.clip_position = vfx_clip(world);
    // Its far opacity (M6 line 51, `StatelessEmitter::far_alpha`): its own nearer than the emitter's far line's start,
    // `look.w + 1` times it at its end and past, by the particle's distance from the eye; 1 for an emitter with none.
    let far = clamp((distance(particle.position, view.position.xyz) - emitter.far.x) * emitter.far.y, 0.0, 1.0);
    out.color.a = particle.alpha * (1.0 + emitter.look.w * far);
    out.air.a = emitter.look.y;
    vfx_fogged(&out, world, color, vec3<f32>(0.0), emitter.look.x);
    out.layer = (kinds >> 12u) & 15u;
    let look = stateless_looks[instance.ids.y];
    if stateless.sheets != 0u && (look.sheet & VFX_SHEET) != 0u {
        out.layer = look.sheet + (stateless_sheet_frame(look, particle.age, particle.life) << VFX_SHEET_LAYER_SHIFT);
    }
    return out;
}
