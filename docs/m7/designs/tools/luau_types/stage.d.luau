--!strict
-- Test surface for the single HUD binding.
export type HudProjection = { read hp: "hp_ratio", read name: "name_loc_id" }
declare Stage: { read ui: { read bind_target: ("hud_target", HudProjection) -> () } }
