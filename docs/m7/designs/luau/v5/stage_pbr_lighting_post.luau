--!strict
--@stage
--@grants render, light, post, camera, material, platform, events, sim_read

-- SapphireHostApi v5.8 multi-workflow PBR/anime lighting, GI1 v3, AtmoLutV2 (Meters),
-- AgX HDR post, zero-alloc HeroLightRig16 batch pack/submit & ST8 strobe_budget_fast().
local HERO_KEY_DIR = vector.normalize(vector.create(-0.4, 0.7, 0.55))
local HERO_KEY_COLOR = vector.create(1.0, 0.94, 0.86)
local HERO_RIM_COLOR = vector.create(0.45, 0.78, 1.0)
local EMISSIVE_COLOR = vector.create(0.35, 0.85, 1.0)
local IMPACT_DARK = vector.create(0.05, 0.06, 0.10)
local IMPACT_LIGHT = vector.create(0.95, 0.98, 1.0)

local HERO_ACTORS_BUF = buffer.create(8)
local HERO_RIG_BUF = buffer.create(Stage.light.HERO_LIGHT_RIG_STRIDE or 16)
local DEFAULT_HERO_RIG: HeroLightRigSpec = {
    key_dir = HERO_KEY_DIR,
    key_color = HERO_KEY_COLOR,
    key_intensity = 1.35,
    rim_color = HERO_RIM_COLOR,
    rim_intensity = 0.65,
    catchlight = true,
}

local function is_strobe_safe(): boolean
    if Stage.post.strobe_budget_fast then
        local _flashes, _cap, reduced = Stage.post.strobe_budget_fast()
        return reduced == false
    end
    if Stage.a11y and Stage.a11y.strobe_budget_fast then
        local _flashes, _cap, reduced = Stage.a11y.strobe_budget_fast()
        return reduced == false
    end
    return false
end

local function apply_quality_profile(tier: number, hdr_active: boolean)
    local caps = Stage.render.capabilities()
    Stage.render.set_workflow_defaults("stylized_pbr")
    Stage.render.set_gi_params({
        quality = if caps.supports_radiance_cascades and tier == 0 then "radiance_cascades"
                  elseif tier <= 1 then "desktop_clipmap" else "mobile_probe",
        bounce_scale = 1.0,
        sky_bounce = 0.85,
    })
    Stage.render.set_shadow_params({ max_dist_m = if tier <= 1 then 120.0 else 64.0, softness = 0.35 })

    Stage.light.set_sky_atmo({
        sky_model = "neutral_physical",
        rayleigh_scale = 1.0,
        mie_scale = 0.9,
        aerial_perspective_m = 16000.0,
    })
    if caps.supports_volumetric_clouds and tier <= 1 then
        Stage.light.set_clouds({ coverage = 0.48, density = 0.65, silver_lining = 0.72 })
    end
    Stage.light.set_fog({
        density = 0.0018,
        height_falloff = 0.08,
        start_dist_m = 18.0,
        inscatter_color = vector.create(0.72, 0.84, 1.0),
        volumetric_enabled = tier <= 1,
    })

    Stage.post.set_tonemap("agx", 1.04, 1.02)
    Stage.post.set_bloom({ intensity = 0.22, threshold = 1.15, scatter = 0.50, halation = 0.14 })
    Stage.post.set_upscaler("auto", if tier >= 2 then 0.75 else 1.0, 0.28)
    if hdr_active then
        Stage.post.set_hdr_output(203.0, 220.0)
    end
    if caps.supports_bokeh_dof and tier == 0 then
        Stage.post.set_bokeh_dof({
            enabled = true,
            focus_dist_m = 6.5,
            f_stop = 2.8,
            focal_length_mm = 50.0,
            max_coc_half_px = 12,
        })
    end
end

Stage.events.when(Stage.events.display_changed, function(ev)
    apply_quality_profile(ev.thermal_tier, ev.hdr_active)
end)

Stage.events.tick_receipts(function(ev: StageTickReceipts)
    -- Zero-alloc HeroLightRig16 (16 B GPU upload) + ST8 strobe_budget_fast() finish burst.
    if Stage.light.pack_hero_rig and Stage.light.submit_hero_rigs_batch then
        Stage.render.pack_handle(HERO_ACTORS_BUF, 0, ev.target)
        Stage.light.pack_hero_rig(HERO_RIG_BUF, 0, HERO_KEY_DIR, HERO_KEY_COLOR, 1.35, HERO_RIM_COLOR, 0.65, true, 0)
        Stage.light.submit_hero_rigs_batch(HERO_ACTORS_BUF, HERO_RIG_BUF, 1)
    else
        Stage.light.set_hero_rig(ev.target, DEFAULT_HERO_RIG)
    end
    Stage.material.set_emissive(ev.target, 0, EMISSIVE_COLOR, 3.2)
    if is_strobe_safe() then
        Stage.post.trigger_impact_frame("dual_color_pop", 2, IMPACT_DARK, IMPACT_LIGHT)
    end
end)
