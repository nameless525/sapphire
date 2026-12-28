--!strict
--@cook
--@grants sapphire.define

-- SapphireHostApi v5.5 Living-World Declarative Cook Showcase:
-- Declares a complete valley ecosystem, society, deontic law code, citizen routine,
-- Q16 commodity/market, treaty template, biosphere biome/species, ambient field channel,
-- deterministic WorldForge preset, and emergent unrest quest in one zero-boilerplate file.

Define.society({
    key = "aethel_valley_folk",
    culture_key = "highland_maritime",
    social_axes = { "affinity", "trust", "respect", "familiarity", "rivalry" },
    default_norms = { "hospitality", "guild_fair_weight", "oath_binding" },
    household_size_avg = 4,
    hospitality_bps = 7500,
})

Define.deontic_rule({
    key = "harbor_contraband_ban",
    statute_key = "statute_harbor_01",
    modality = "forbidden",
    sanction = "warrant",
    action_tag = "smuggle_contraband",
    fine_q16 = 3276800,
    precedence = 10,
    pred_guard = "in_harbor_district && !has_guild_charter",
})

Define.routine({
    key = "harbor_merchant_day",
    role_key = "merchant",
    slots = {
        { start_min = 360, duration_min = 60, activity = "eat", venue_tag = "home", priority = 2 },
        { start_min = 420, duration_min = 480, activity = "work", venue_tag = "market_stall", priority = 5 },
        { start_min = 900, duration_min = 120, activity = "socialize", venue_tag = "tavern", priority = 3 },
        { start_min = 1320, duration_min = 480, activity = "sleep", venue_tag = "home", priority = 6 },
    },
    seasons = { "spring", "summer", "autumn", "winter" },
    rest_need = "energy",
})

Define.commodity({
    key = "silver_grain",
    class = "staple",
    base_price_q16 = 655360,
    spoilage_bps = 150,
    weight_g = 1000,
    staple_weight = 1.0,
})

Define.market({
    key = "aethel_harbor_exchange",
    district_key = "harbor_ward",
    currency_key = "aethel_crown",
    commodities = { "silver_grain", "iron_ingot", "amber_oil" },
    base_tariff_bps = 500,
    clearing_interval_min = 60,
})

Define.treaty_template({
    key = "free_harbor_compact",
    kind = "trade_pact",
    default_duration_days = 180,
    tariff_delta_bps = 250,
    mutual_defense = true,
    tribute_q16 = 0,
})

Define.biome({
    key = "mistral_coast",
    temp_base_c = 16.0,
    moisture_q8 = 168,
    season_amp_c = 9.5,
    carrying_cap_q16 = 65536000,
    native_species = { "silver_kelp", "coast_stag" },
})

Define.species({
    key = "coast_stag",
    trophic_level = 2,
    growth_bps = 420,
    prey_keys = { "silver_kelp" },
    harvest_commodity = "silver_grain",
    migration_radius_m = 640.0,
})

Define.field_channel({
    key = "harbor_miasma",
    channel = "miasma",
    diffusivity = 0.25,
    decay_bps = 350,
    clamp_min = 0.0,
    clamp_max = 100.0,
})

Define.worldforge_preset({
    key = "aethel_chronicle_seed",
    preset = "high_fantasy",
    history_years = 120,
    seed = 2026055,
    realms = {
        { key = "aethel_prime", biome_keys = { "mistral_coast" }, time_dilation = 1.0, gravity = 9.81 },
    },
    polities = {
        { key = "harbor_league", form = "republic", society_key = "aethel_valley_folk", district_count = 6, tax_bps = 800 },
    },
    citizen_target = 10000,
})

Define.emergent_quest({
    key = "grain_shortage_relief",
    trigger_event = "Events.Economy.price_shock",
    min_unrest_q8 = 96,
    cooldown_days = 14,
    reward_q16 = 6553600,
    objectives = {
        { key = "deliver_grain", kind = "trade_delivery", target_role = "merchant", count = 12 },
        { key = "restore_calm", kind = "civic_appeal", target_role = "magistrate", count = 1 },
    },
})
