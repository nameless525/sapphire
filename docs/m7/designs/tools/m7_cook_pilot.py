"""Published D35 B7/B8 bodies and fault controls for the offline Luau pilot."""


def _example(snippets, mode, site):
    hits = [body for body in snippets if site in body]
    if len(hits) != 1 or hits[0].count(site) != 1 or not hits[0].startswith(f"--!strict\n--@{mode}\n"):
        raise ValueError(f"Expected one strict D35 {mode} example")
    return hits[0]


def cook_example(snippets):
    return _example(snippets, "cook", "Define.pack_manifest(")


def case_example(snippets):
    return _example(snippets, "test", "Test.case(")


# The pilot checks the diagnostic on the mutated line. Include opposite-mode
# calls so an accidental expansion of either host surface fails the check.
TYPE_CONTROLS = {
    "cook": [
        ('"^0.2.0"', '"^0.3.0"', '"^0.3.0"'),
        ('"fade_to_black"', '"other"', '"other"'),
        ('"ModifyWeightMul"', '"ModifyWeightAdd"', '"ModifyWeightAdd"'),
        ('"silver_powder"', '"silver"', '"silver"'),
        ('"hud_target"', '"hud"', '"hud"'),
        ('"accent_crimson"', '"other"', '"other"'),
        ("Stage.define.ui", "Stage.ui.bind_target", "'ui'"),
        ("Define.pack_manifest(", "Test.case(", "Unknown global 'Test'"),
    ],
    "case": [
        ('"aria_verified_adult"', '"other"', '"other"'),
        ("Actor.citizen(actor)", "Actor.citizen(citizen)", "ActorId"),
        ("Actor.citizen(actor)", "Actor.citizen(Social.actor(citizen))", "ActorId?"),
        ("Ticks.min(2)", "2", "Duration"),
        ('"marital_union"', '"other"', '"other"'),
        ("t:assert_save_invariant()", "t:assert_save_invariants()", "'assert_save_invariants'"),
        ("t:stage_step_frame()", "Stage.events.frame_ui()", "Unknown global 'Stage'"),
        ("t:stage_step_frame()", "Define.patch_table()", "Unknown global 'Define'"),
    ],
}

RUNTIME_CONTROLS = [
    ("cook", "mobile_compatible = true", "mobile_compatible = false", "invalid pack"),
    ("cook", '"fade_to_black"', '"other"', "locked presentation"),
    ("cook", "mul = 1.5", "mul = 0/0", "invalid multiplier"),
    ("cook", "mul = 1.5", "mul = 2", "wrong loot patch"),
    ("cook", "240, 18", "240, 18, 0", "unexpected cook field 3"),
    ("case", "t:step_ticks(1)", "", "expected player, got step"),
    ("case", "t:player_citizen(0), citizen", "citizen, t:player_citizen(0)", "wrong offer"),
    ("case", "t:assert_so6_rejected(Social", 't:assert_so6_rejected("so6_denied"); t:assert_so6_rejected(Social',
     "expected denial, got player"),
    ("case", "t:stage_step_frame()", "", "expected check frame, got frame"),
    ("case", "t:assert_zero_fixed_step_allocs()", "", "expected save, got allocations"),
    ("case", "t:assert_save_invariant()", "", "expected budget, got save"),
    ("case", "max_bb_slots = 12", "max_bb_slots = 13", "wrong budget request"),
]
