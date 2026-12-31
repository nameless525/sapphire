#!/usr/bin/env python3
"""Validate M7 offline without updating the workspace.

Run python3 -ISB designs/tools/m7_check.py with Python 3.9 or newer.
The Luau pilot requires POSIX, C++17 and the cached luau0-src-0.22.0+luau740
crate in CARGO_HOME (default ~/.cargo). The eight native kernel suites require
rustc on PATH or in ~/.cargo/bin. Builds and fixtures use temporary storage.
No download, checkout or release sign-off is performed. The kernel suites time
their kernels. Run on an otherwise idle machine before quoting those timings.
Optional --playback runs two to seven trusted headless M6 builds on copies.
Optional --rustc checks the recovery selector, state traces and grid conversion without timing them.
"""
import os
import sys

# Also isolate a plain invocation before importing the checker's dependencies.
if __name__ == "__main__" and (not sys.flags.isolated or not sys.flags.no_site
                               or not sys.dont_write_bytecode or not __debug__):
    os.execv(sys.executable, [sys.executable, "-ISB", __file__, *sys.argv[1:]])

import argparse
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import tempfile


# -B prevents writes but can still read stale timestamp caches after a same-size
# edit. A regular file cannot contain any cache paths. Spawned workers on 3.9
# may drop -X pycache_prefix, so set it here too, before any sibling import.
CACHE_PREFIX = str(Path(__file__).resolve())
if __name__ in ("__main__", "__mp_main__"):
    sys.pycache_prefix = CACHE_PREFIX
TOOLS = Path(__file__).resolve().parent
ROOT = TOOLS.parents[1]
HISTORICAL = "bed1a153d8de9b81fabaffc868fb7fb60684687b"
BENCHMARK = "a73ae4fcc6ec799488fe037bdacd6dceb476742e"
DEVELOPMENT = "b04f89ad8e1fe7f6fb8923bb4ec8050885b7c98d"
PINS = (HISTORICAL, BENCHMARK, DEVELOPMENT)  # Original three source audits
WRITER = "185b06b484655979c4fe93ca5cab5c281037c3d1"
LINE47 = "4aee1aaee375e10e34b6fc1e17b08b90ef66b5fb"
LINE77 = "08a7245043f33f74bcdf5e78e7fb7412a2870211"
LINE78 = "0d3897b427c601406e8dc3f9cb594137131d6c76"
SOURCE_PINS = PINS + (WRITER, LINE47, LINE77, LINE78)
ACTIVE = "SAPPHIRE_M7_CHECK_RUNNING"
MESH_CASES = {"boundaries_and_malformed", "mixed_width_relocation_and_empty_draws"}
AK16_CASES = {
    "recovery_view::complete_read",
    "recovery_view::guard_and_mismatch",
    "tests::a_hidden_invalid_heading_is_still_invalid - should panic",
    "tests::equal_totals_cannot_hide_duplicate_revisions - should panic",
    "tests::expiry_must_fit_the_exact_clock - should panic",
    "tests::one_bad_live_slot_can_still_differ_from_the_retiring_reader - should panic",
    "tests::resume_after_dispatch_on_a_zero_carry",
    "tests::interrupted_delivery_cannot_rewrite_a_retained_row",
    "tests::same_projection_cost_with_delayed_repeated_and_inactive_requests",
    "tests::cached_dense",
    "tests::restamped_dense",
    "tests::short_write_aborts_and_retry_starts_at_root",
}

# Pin the existing coverage. Discovery also runs new test modules.
# Each listed suite must actually pass a case, even without the analyzer.
CORE_TEST_MODULES = {"test_m7"} | {"test_m7_" + name for name in """
acceleration acceleration_audit integration progress afternoon age_transfer bells bylaw carts commute daylight field_transport fixation gangway garment holds readable recollection shelf silence swivel watch
audio_capacity geometry_capacity headroom locked_undo seat_followup booking_cycle
admission booking_fragments dated_ledger incident_frontier joint_confirm joint_undo live_assets
mesh_residency owner_dispatch rank_service thermal_steps thermal_views transfer window_service
native_fold observed prefix_resume resilience texture_capacity thermal_fixed thermal_keys topology_pool vertex_pool window_queue
campaign campaign_arcs campaign_capacity campaign_gjk campaign_memory campaign_peak campaign_prepare campaign_replay campaign_reserve
culture_discovery regional_ecology services native_life life life_limits pressure locked locked_capture locked_recovery locked_service binding_runs lair owner_runs positive_split
action_envelope adventure android api archive asset_epoch assists audio_lead audio_pages authoring
authoring_bench authority biome boss bricks capacity_integration carrier check cinema claim_results
contacts context contexts coop coop_actions crhi crossing dag deadlines decision_wire dense_storm dialogue_normal
dialogue_quest dirty_writer disclosure discovery_cost dispatch district_clocks edit edit_invariants
editor epoch evidence expression_order fields fog fog_direct fog_receiver foley format frontier_mask frozen_graphs
gameplay_device genesis governor gpu graph_editing group_pose group_wind groups guest_quest handoff haptics harbor
held_reload hook_view horizon i20 iceberg index jolt_controls jolt_slices kuran latch_submission late_edit
latency lean_focus lens_bounds links literals loads m6_evidence map market_dense market_settlement
memory metal metal_records mips mirror mod_manifest motion
gait_search traversal_reach take_edits performance_capture recovery_motion recovery_present recovery_projection creature_gaits
animation_variety animation_admission acting animation
narrative_capture narrative_keys narrative_roll
native_receipts needs optimizations oracles palette patch_weights peer_cut persistence physics platform_edges
polity poses post preferences price_runs project_actions promotions query reference registry
release_review release_variants replay_math replays resident_bulk resident_delta resident_image
resident_liability resident_map resident_records resident_settle rig_masses runners runtime
sample_frontier scene_epoch scent scheduling_edit screen scroll seam_phase shadow signal signal_edit
simulation skinning slot_backing staffing status_maturity stream_layout stream_leases surface systems terrain
time_cells timing tissue_visibility transit transition_owner trial_release trial_restore type_cost
ui_pages utterance_binding voice voice_import wasmi water water_order wcs whistle work world_atlas world_transfer zone
api_members audio_context audio_foley audio_score catalogue_scheduling coop_repair deform_cloth
deform_marks deform_upload deform_views dirty_disclosure fresh_batches graphics_bindings
graphics_schedule graphics_strips impact_bulk landscape_cost needs_batch physics_ownership reopen_spans
sim_crossings sim_district social_masks thermal_scissors vm_contracts
an4_lifetime contact_dense cues_dense deform_dense field_dense foliage gameplay_dense guest_dirty
pose_dense society_dates spatial_dense studio_gaps thermal_fog world_route_dense
api_replay context_using thermal_receipts
flag_schema graphics_graph legacy_slowmo
cue_empty split_mesh split_payload split_transfer strict_group
audio_plants camera_clearance graphics_visibility recovery_residency spring_history
an4_selector cue_directory deform_envelope deform_rigid floor_boot floor_samples gameplay_selection
recovery_native studio_remount
cinema_coverage coop_rejoin floor physics_queue carryover
scene_join
booking_regions dna_preview gpu_traffic grid_destination_native grid_planes transfer_source
ward
grid_source soak_window
cook_compat coop_pressure gpu_precision grid_transfer pose_join quest_join secondary_join
trial_calendar qualification qualification_dispatch continuity
grid_ring project_preflight
ambient_join grid_shaping recovery_cut
deform_windows
discourse_join
context_suggestions grid_lead native ui_strips
needs_callbacks
den_install link_repairs market_routes portal_tiles ui_strips_receipts
ui_compact
awake bonds campaign_continuity creation jurisdiction media_mix physics_core stage_stream ui_direct
needs_commands
event_discovery ui_primary
cinema_motion compose nav_masks session_claims
mounted_portal
booking_projection census_width fog_layers listener_timing
focus transfer_cold
shape_transfer
saddle_path shutter_cels support_transfer transfer_sources ui_sealed
crowd_motion
vm_alloc
life_ecosystems room_transitions studio_profiles
detail_transfer
animation_quality space_switch
motion_lint
census_sparse
cut_selector
edit_frames
transfer_reservation
transfer_slab
transfer_screen
lesson_fold
den_residual
grid_coalesced
grid_partition
dated_pair
quest_order quest_snapshot
luau_hosts luau_idl luau_v5 luau_v5_native migrate_v5 anim_core_v2 pbr_workflows render_core_v2
physics_core_v2 jolt_v2 sim_kernel_vm world_sim_core_v2 ops_studio_core_v2 procgen_core_v2 world_render_core_v2 chronicle_soak wgsl_naga
agency baskets shade contact_field deck_recovery film_precision interior_light kernels life_time light_readback load_transfer lobe opportunity ops_pacing orchard_native
valley_coverage valley_event valley_lab valley_rescue valley_routes valley_society valley_visibility zone_current
""".split()}

# Immutable Git observations include exact source locations and which of the
# as-built inputs carry review markers. Citation counts belong to the live docs.
OBSERVATIONS = {
    HISTORICAL: "e159db017f8671b12c10754e278cb68c31cdc7811ee6932f46dd69ffa61a250e",
    DEVELOPMENT: "3da064d2e0ed294539138d734c27ffbf3b7d29f531a5d08ab56fa79a1908e421",
    BENCHMARK: "06202645e938e77f1284ddf6bb2f9f591fae2525699207e743c1ce702b776708",
}
# SHA-256 over sorted filename, NUL, binary SHA-256 of the complete blob.
REPLAYS = {
    HISTORICAL: "b52012f835087cfd808a162ccb8c5dbffca058af4efcbbfb90b1294cc4acca72",
    BENCHMARK: "3caa146eab241dd7803c0db2e8118f803f184f004defc928b80a88552e98b1c6",
    DEVELOPMENT: "3caa146eab241dd7803c0db2e8118f803f184f004defc928b80a88552e98b1c6",
    WRITER: "3caa146eab241dd7803c0db2e8118f803f184f004defc928b80a88552e98b1c6",
    LINE47: "3caa146eab241dd7803c0db2e8118f803f184f004defc928b80a88552e98b1c6",
    LINE77: "ff24e18412f7b004b5fe3e6f514eb1319323fd05c7ac3d7853607016b698983d",
    LINE78: "ff24e18412f7b004b5fe3e6f514eb1319323fd05c7ac3d7853607016b698983d",
}
BENCHMARK_CHANGES = {
    ("source_pins", "Zone"): (29, 30),
    ("cooked_versions", "Zone"): (29, 30),
    ("cooked_versions", "Enemy"): (1, 2),
    ("cooked_versions", "Foliage"): (4, 7),
    ("inputs", "W10"): ("pending", "review"),
}
CHANGES = {**BENCHMARK_CHANGES,
           ("source_pins", "Zone"): (29, 31), ("cooked_versions", "Zone"): (29, 31)}
EXPECTED = {HISTORICAL: {}, BENCHMARK: BENCHMARK_CHANGES, DEVELOPMENT: CHANGES}


def input_hashes(root):
    """Track the published specs, tools and retained evidence across child processes."""
    suffixes = frozenset({".md", ".json", ".luau", ".py", ".c", ".cpp", ".h", ".hpp", ".m", ".rs", ".wgsl",
                          ".toml", ".lock", ".patch", ".sh", ".csv", ".gz", ".lines", ".sha256", ".txt",
                          ".html", ".css", ".js", ".svg", ".inc"})
    notices = frozenset({"NOTICE", "LICENSE", "LICENSE-MIT", "LICENSE-APACHE"})
    skip_dirs = frozenset({"__pycache__", "build", "target", "scratch"})
    hashes = {}
    root_str = str(root)
    prefix_len = len(root_str) + (0 if root_str.endswith(os.sep) else 1)

    def collect(directory, is_root=False):
        with os.scandir(directory) as entries:
            for entry in entries:
                name = entry.name
                if is_root and name not in ("README.md", "designs"):
                    continue
                if name[0] == "." or name in skip_dirs:
                    continue
                if entry.is_dir(follow_symlinks=False):
                    collect(entry.path)
                elif (name in notices or os.path.splitext(name)[1] in suffixes) and entry.is_file(follow_symlinks=False):
                    with open(entry.path, "rb") as fh:
                        hashes[Path(entry.path[prefix_len:])] = sha256(fh.read()).digest()

    collect(root_str, True)
    return hashes


def inputs_changed(root, before):
    try:
        after = input_hashes(root)
    except OSError as exc:
        print(f"Cannot recheck M7 inputs: {exc}. Rerun after edits finish.", file=sys.stderr)
        return True
    changed = sorted(p for p in before.keys() | after.keys() if before.get(p) != after.get(p))
    if changed:
        print("M7 inputs changed during validation: " + ", ".join(map(str, changed)) +
              ". Rerun m7_check.py after edits finish.", file=sys.stderr)
    return bool(changed)


def reference_tool():
    if __package__:
        from . import m7_reference
    else:
        import m7_reference
    return m7_reference


def evidence(line46=None, line47=None, line77=None, line78=None):
    # Isolated launch adds only this trusted directory, after the stdlib.
    if __package__:
        from . import m7_dispatch, m7_query, m7_replays
    else:
        import m7_dispatch
        import m7_query
        import m7_replays

    citations = reference_tool().source_citations(ROOT)
    missing = set(SOURCE_PINS) - citations.keys()
    extra = citations.keys() - set(SOURCE_PINS)
    if missing or extra:
        origins = [f"{oid} at {citations[oid][0][0]}" for oid in sorted(extra)]
        raise ValueError(f"unexpected Sapphire revisions {origins}, missing {sorted(missing)}")
    if line46 is not None:
        writer_sources(line46, citations)
    else:
        print("Line 46 citations present. Supply --line46 to check their source ranges.")
    if line47 is not None:
        writer_sources(line47, citations, LINE47, "Line 47")
    else:
        print("Line 47 citations present. Supply --line47 to check their source ranges.")
    if line77 is not None:
        writer_sources(line77, citations, LINE77, "Line 77")
    else:
        print("Line 77 citations present. Supply --line77 to check their source ranges.")
    if line78 is not None:
        writer_sources(line78, citations, LINE78, "Line 78")
    else:
        print("Line 78 citations present. Supply --line78 to check their source ranges.")
    signatures = m7_dispatch.check(include_lifetime=True)
    print("All seven source pins are cited. Two historical runs and twelve paired captures match the design.")
    m7_query.check()
    m7_replays.check_terminal()
    print("Checked the M6 physics capture (42,000 whole steps) and six ARM64 G1 terminal records offline.")
    return signatures, {oid: len(items) for oid, items in citations.items()}


def writer_sources(repo, citations, pin=WRITER, label="Line 46"):
    """Check source citations independently of optional native playback."""
    tool = reference_tool()
    oid, blobs = tool.snapshot(repo, pin, citations)
    if oid != pin or not citations.get(oid):
        raise ValueError(f"Missing or changed {label.lower()} source revision")
    errors = tool.citation_errors(citations[oid], blobs)
    if errors:
        raise ValueError(f"{label} citation errors: " + ", ".join(errors))
    print(f"{len(citations[oid])} source citations checked at {oid[:9]}.")

def reference_report(report, revision, count):
    """Verify all rows independently of the producer's matches flags."""
    tool = reference_tool()
    # No blobs are needed to enumerate the expected identities, paths and values.
    catalog = tool.compare(revision, {})
    if not isinstance(report, dict):
        raise ValueError("expected a reference report")
    metadata = {k: v for k, v in report.items() if k not in tool.GROUPS}
    header = dict(revision=revision, assumptions=HISTORICAL, release_handoff="unverified",
                  citations=dict(count=count, errors=[]))
    if not count or json.dumps(metadata, sort_keys=True) != json.dumps(header, sort_keys=True):
        raise ValueError(f"unexpected source metadata or citations at {revision[:7]}")
    changes = EXPECTED[revision]
    observations = []
    for group in tool.GROUPS:
        expected = {row["name"]: row for row in catalog[group]}
        rows = report.get(group)
        if not isinstance(rows, list) or len(rows) != len(expected):
            raise ValueError(f"expected {len(expected)} {group} observations")
        for row in rows:
            name = row.get("name") if isinstance(row, dict) else None
            if not isinstance(name, str) or name not in expected:
                raise ValueError(f"unknown or duplicate {group} observation {name}")
            wanted = expected.pop(name)
            delta = changes.get((group, name))
            value = wanted["expected"]
            if delta:
                if value != delta[0]:
                    raise ValueError(f"unexpected baseline for {group} {name}")
                value = delta[1]
            elif group == "inputs" and value == "as-built marker" and row.get("observed") == "review":
                value = "review"
            wanted.update(observed=value, line=row.get("line"), matches=delta is None)
            # JSON distinguishes true from 1, including in the nested wire IDs.
            if json.dumps(row, sort_keys=True) != json.dumps(wanted, sort_keys=True):
                raise ValueError(f"unexpected {group} observation {name} at {revision[:7]}")
            observations.append((group, name, row["path"], row["line"], row["observed"]))
    if sha256(json.dumps(sorted(observations)).encode()).hexdigest() != OBSERVATIONS[revision]:
        raise ValueError(f"source locations or observations changed at {revision[:7]}")
    print(f"{len(observations)} observations and {count} citations checked at {revision[:7]}.")
    if changes:
        zone = changes["cooked_versions", "Zone"][1]
        print(f"Expected changes only (Zone {zone}, Enemy 2, Foliage 7, W10 review).")


# Keep the development comparison separate from the original three replay
# archives. The digest covers both file inventories, source observations,
# per-format reservations and the exact supplemental evidence rows.
LINE46_REPORT = "9dfd0358b226ebe7b575c0f5553a7d353e148d9f305adc0d8a2fa58b17e74750"


# Separate from the historical observation pin. The tree also includes
# changes to individual files below a watched directory.
LINE46_CHANGED_PATHS = "718958166b72484578ee934c5445e88bfcf7d490741da58e3ce0446726f1f70f"


def path_digest(report):
    return sha256(json.dumps(report.get("tree_diff"), sort_keys=True, separators=(",", ":")).encode()).hexdigest()

def line46_digest(report):
    # A later M7 reservation must not rewrite the evidence for an earlier revision.
    rows = {k: report[k] for k in ("supporting_rows", "objects")}
    rows["observations"] = [{k: v for k, v in row.items() if k != "reserved_writer"}
                            for row in report["observations"]]
    return sha256(json.dumps(rows, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def check_line46(repo):
    if __package__:
        from . import m7, m7_release_review
    else:
        import m7
        import m7_release_review
    pin = m7.M6_WRITER_REFERENCE
    review = m7_release_review.inventory(repo, pin)
    if (pin != WRITER or review["mode"] != "rehearsal" or review["revision"] != pin
            or review["baseline"] != DEVELOPMENT or review["tag_object"] is not None
            or review["release_handoff"] != "unverified"
            or review["changed_rows"] != 3 or len(review["changed_files"]) != 8
            or review["review_support"] != ["G4b", "V14b", "W15"]
            or review["changed_input_text"] or review["missing_or_wrong_type"]
            or review["review_writer_versions"] or line46_digest(review) != LINE46_REPORT
            or path_digest(review) != LINE46_CHANGED_PATHS):
        raise ValueError("M6 line 46 differs from the reviewed source inventory")
    print("Line 46 comparison passed. 100 values, 24 supporting rows, 66 paths. 105 changed files inventoried. Release unverified.")


# The regular release inventory always compares with DEVELOPMENT. The
# adjacent diff covers exactly the new paths since WRITER, including edits
# that cancelled an older change and are absent from the cumulative diff.
LINE47_REPORT = "a30c12701881eb8310588cd9d8a61bfca885f90540ac44753ccd828cae6e1808"
LINE47_CHANGED_PATHS = "c978ff520b4db5a7c5c3dddd6e67cc20df4dcea4255511d9858414b09ab9d16e"


def check_line47(repo):
    if __package__:
        from . import m7, m7_frozen_graphs, m7_m6_evidence, m7_release_review
    else:
        import m7
        import m7_frozen_graphs
        import m7_m6_evidence
        import m7_release_review
    m7_frozen_graphs.check(repo, (WRITER, LINE47))
    m7_m6_evidence.check(repo, BENCHMARK, DEVELOPMENT, line46=WRITER, line47=LINE47)
    review = m7_release_review.inventory(repo, LINE47)
    if (m7.M6_LINE47 != LINE47 or review["mode"] != "rehearsal"
            or review["revision"] != LINE47 or review["baseline"] != DEVELOPMENT
            or review["tag_object"] is not None or review["release_handoff"] != "unverified"
            or review["changed_rows"] != 4 or len(review["changed_files"]) != 12
            or review["review_support"] != ["G4b", "V14b", "W15", "Y7"]
            or review["changed_input_text"] or review["missing_or_wrong_type"]
            or review["review_writer_versions"] or line46_digest(review) != LINE47_REPORT
            or path_digest(review) != LINE47_CHANGED_PATHS):
        raise ValueError("M6 line 47 differs from the reviewed source inventory")
    packages, _, scenarios, _, _ = m7.parse()
    groups = review["line47"]["groups"]
    for group in groups:
        owner, scenario = group["owner"], group["scenario"]
        if (owner not in packages or scenario not in scenarios or
                owner not in scenarios[scenario]["packages"]):
            raise ValueError(f"Line 47 owner mismatch at {owner}, {scenario}")
    print(f"Line 47 comparison passed. 853 changed paths since line 46 in {len(groups)} groups. "
          "TerrainLayers 4 observed. Release unverified.")


LINE77_REPORT = "2a221de1edbd3ef75972e5d7463a345e87fa0712aec8bab1fa9397c363204273"
LINE77_CHANGED_PATHS = "55648e366951d5213b2d2ba7cb1e36f19dba323c26c7c86067df87061b124a72"


def check_line77(repo):
    """Check line 77 against the development pin and line 47."""
    if __package__:
        from . import m7, m7_frozen_graphs, m7_m6_evidence, m7_release_review
    else:
        import m7
        import m7_frozen_graphs
        import m7_m6_evidence
        import m7_release_review
    m7_frozen_graphs.check(repo, (LINE47, LINE77))
    m7_m6_evidence.check_line77(repo, LINE47, LINE77)
    review = m7_release_review.inventory(repo, LINE77)
    changed = {row["name"]: row["observed"] for row in review["observations"]
               if row["changed"] and row["group"] != "source_pins"}
    if (m7.M6_LINE77 != LINE77 or review["mode"] != "rehearsal"
            or review["revision"] != LINE77 or review["baseline"] != DEVELOPMENT
            or review["tag_object"] is not None or review["release_handoff"] != "unverified"
            or review["changed_rows"] != 11 or len(review["changed_files"]) != 20
            or changed != {'Mesh': 19, 'Material': 20, 'Zone': 33, 'Foliage': 8, 'WaterMesh': 5, 'TerrainLayers': 5, 'N14': 'killed', 'Y3': 'as-built marker'}
            or len(review["review_support"]) != 17 or len(review["changed_input_text"]) != 20
            or review["missing_or_wrong_type"] or review["review_writer_versions"]
            or line46_digest(review) != LINE77_REPORT or path_digest(review) != LINE77_CHANGED_PATHS):
        raise ValueError("M6 line 77 differs from the reviewed source inventory")
    packages, _, scenarios, _, _ = m7.parse()
    groups = review["line77"]["groups"]
    for group in groups:
        owner, scenario = group["owner"], group["scenario"]
        if (owner not in packages or scenario not in scenarios or
                owner not in scenarios[scenario]["packages"]):
            raise ValueError(f"Line 77 owner mismatch at {owner}, {scenario}")
    print(f"Line 77 comparison passed. {review['line77']['paths']:,} changed paths since line 47 in "
          f"{len(groups)} groups. TerrainLayers 5 retained. Release unverified.")


def check_artifacts(repo):
    if __package__:
        from . import m7_frozen_graphs, m7_m6_evidence, m7_release_review
    else:
        import m7_frozen_graphs
        import m7_m6_evidence
        import m7_release_review
    m7_frozen_graphs.check(repo, PINS)
    m7_m6_evidence.check(repo, BENCHMARK, DEVELOPMENT)
    # Rehearse with an independently pinned earlier revision. The later
    # G1 trees match even though the cooked zone and visual evidence differ.
    review = m7_release_review.inventory(repo, BENCHMARK)
    paths = review["objects"]
    changed = {(row["group"], row["name"], row["baseline"], row["observed"])
               for row in review["observations"] if row["changed"] and row["name"] == "Zone"}
    expected = {("source_pins", "Zone", 31, 30), ("cooked_versions", "Zone", 31, 30)}
    expected_files = {".github/workflows/ci.yml", "bench/probes.ron", "crates/sapphire_gameplay/baked/zones",
                      "crates/sapphire_zone/src/cooked.rs", "docs/engine-spec.md", "docs/m6-exit-run.md",
                      "docs/m6-plan.md", "tests/counts/district-ci.txt", "tests/golden"}
    if (review["mode"] != "rehearsal" or review["tag_object"] is not None
            or review["revision"] != BENCHMARK or review["baseline"] != DEVELOPMENT
            or review["release_handoff"] != "unverified" or len(review["review_inputs"]) != 46
            or len(paths) != 66 or any(not item["baseline"] for item in paths.values())
            or review["missing_or_wrong_type"] or review["review_writer_versions"]
            or review["changed_files"] != sorted(expected_files) or review["changed_input_text"]
            or list(review["qualification_holds"]) != ["A5"]
            or review["impact_inputs"] != ["A5", "N14", "V14a", "W10", "W1b", "W20"]
            or review["review_support"] != ["V14a", "W1b", "W20"] or len(review["supporting_rows"]) != 24
            or review["changed_rows"] != 2 or changed != expected):
        raise ValueError("M6 release rehearsal differs from the reviewed development and benchmark inputs")
    print("Release rehearsal checked 66 paths, 100 values and 24 supporting rows. All 46 input dispositions remain open.")


def check_line78(repo):
    if __package__:
        from . import m7, m7_line78
    else:
        import m7
        import m7_line78
    if m7.M6_LINE78 != LINE78:
        raise ValueError("line 78 source pin changed")
    m7_line78.check_line78(repo)


def replay_archive(repo, revision):
    if __package__:
        from . import m7_replays
    else:
        import m7_replays
    files = m7_replays.archive(repo, revision)
    ticks = m7_replays.validate(files, REPLAYS[revision], scenario_count=32)
    print(f"{revision[:9]} archive SHA-256 {REPLAYS[revision]}\n"
          f"52 replays (39 v1, 13 v2), 32 scenario IDs, {ticks:,} ticks. Both host trails match their pins "
          "with four known differences. Intermediate samples are low16.")
    return files


def run_playback(files, runner, env):
    if __package__:
        from . import m7_replays
    else:
        import m7_replays
    host, digest = m7_replays.playback(files, runner, env)
    print(f"Native M6 playback ({host}): 52/52, 0 host allocations inside fixed steps (M6 Gate 4, excludes VM).\n"
          f"Regenerated trail SHA-256 {digest}")
    return host


def check_crossed(historical, later, runners, env, host, revision=None):
    if __package__:
        from . import m7_replays
    else:
        import m7_replays
    tables = m7_replays.LINE77_TABLES if revision in (LINE77, LINE78) else m7_replays.LATER_TABLES
    m7_replays.check_recordings(historical, later, tables)
    print("Only nature-encounter has a different recording. Actions match.")
    if runners:
        original, current = runners
        m7_replays.check_crossed(later, original, env, host, tables)
        m7_replays.check_crossed(historical, current, env, host, tables)
        print("Both mismatched nature-encounter inputs were refused at the expected tables hash.")


def executable(value):
    # Preserve the compiler driver's name, including a clang++ symlink.
    path = Path(value).expanduser().absolute()
    if not path.is_file() or not os.access(path, os.X_OK):
        raise argparse.ArgumentTypeError(f"expected an executable file at {path}")
    return str(path)


def rust_tests(run, label, binary, required):
    if __package__:
        from .m7_native import verified_cases
    else:
        from m7_native import verified_cases
    result = run(label, binary, "--test-threads=1", "--color=never", capture=True)
    verified_cases(required, label, result)
    return result.decode("utf-8").rstrip()


def _discover(selected=None):
    import unittest
    loader = unittest.TestLoader()
    if selected is None:
        return loader.discover(str(TOOLS), pattern="test_m7*.py")
    if not selected or not set(selected) <= CORE_TEST_MODULES:
        raise ValueError("Select one or more registered M7 test modules")
    return loader.loadTestsFromNames(sorted(set(selected)))


def _run_suite(suite, stream=None):
    import unittest

    class Result(unittest.TextTestResult):
        def addSuccess(self, test):
            passed.add(type(test).__module__)
            super().addSuccess(test)

    passed = set()
    result = unittest.TextTestRunner(stream=stream, resultclass=Result).run(suite)
    # The default runner prints only the number of skips. Preserve the
    # case and reason for every omission, including when its worker passed.
    for case, reason in result.skipped:
        print(f"Skipped {case.id()}: {reason}", file=result.stream)
    return result.wasSuccessful(), passed, result.testsRun, len(result.skipped)


def _is_git_repo(path):
    """Accept standard checkouts, worktrees (.git file) and bare Git repositories."""
    return (path / ".git").exists() or ((path / "HEAD").is_file() and (path / "objects").is_dir())


def _discover_module_names(selected=None):
    """Lightweight filesystem scan of test module names without importing them."""
    if selected is not None:
        if not selected or not set(selected) <= CORE_TEST_MODULES:
            raise ValueError("Select one or more registered M7 test modules")
        return sorted(set(selected))
    return sorted(p.stem for p in TOOLS.glob("test_m7*.py") if p.is_file())


def _init_worker():
    sys.pycache_prefix = CACHE_PREFIX
    tools_str = str(TOOLS)
    if tools_str not in sys.path:
        sys.path.append(tools_str)


def _run_module(module_name):
    from io import StringIO
    import traceback
    import unittest

    output = StringIO()
    try:
        suite = unittest.TestLoader().loadTestsFromName(module_name)
    except Exception:
        return (False, set(), 0, 0), traceback.format_exc()
    return _run_suite(suite, output), output.getvalue()


# Profiled runtime weights (ms) for runtime-weighted LPT scheduling so the
# heaviest suites always launch at t=0 rather than tail-stalling the worker pool.
_SLOW_MODULE_WEIGHTS = {
    "test_m7_migrate_v5": 17700,
    "test_m7_commute": 17000,
    "test_m7_optimizations": 16500,
    "test_m7_transfer_screen": 4200,
    "test_m7_check": 13000,
    "test_m7_needs": 10800,
    "test_m7_grid_coalesced": 10400,
    "test_m7_luau_v5_native": 9300,
    "test_m7_swivel": 9500,
    "test_m7_release_review": 8800,
    "test_m7_cut_selector": 7300,
    "test_m7_api": 7000,
    "test_m7_transfer_slab": 6650,
    "test_m7_society_dates": 6340,
    "test_m7_incident_frontier": 6130,
    "test_m7_admission": 5990,
    "test_m7_grid_transfer": 5780,
    "test_m7_ward": 5720,
    "test_m7_dag": 5180,
    "test_m7_anim_core_v2": 5200,
    "test_m7_render_core_v2": 6000,
    "test_m7_physics_core_v2": 5500,
    "test_m7_jolt_v2": 4500,
    "test_m7_sim_kernel_vm": 4100,
    "test_m7_world_sim_core_v2": 7000,
    "test_m7_ops_studio_core_v2": 7000,
    "test_m7_procgen_core_v2": 6000,
    "test_m7_world_render_core_v2": 7500,
    "test_m7_chronicle_soak": 8500,
    "test_m7_contact_dense": 5010,
    "test_m7_creation": 4980,
    "test_m7_owner_dispatch": 4200,
    "test_m7_booking_regions": 4170,
    "test_m7_booking_cycle": 4090,
    "test_m7_focus": 4040,
    "test_m7_deform_rigid": 4010,
    "test_m7_gait_search": 3910,
    "test_m7_booking_fragments": 3870,
    "test_m7_resident_bulk": 3810,
    "test_m7_scroll": 3730,
    "test_m7_animation": 3530,
    "test_m7_transfer_reservation": 3520,
    "test_m7_booking_projection": 3470,
    "test_m7_den_install": 3330,
    "test_m7_den_residual": 3290,
    "test_m7_spatial_dense": 3230,
    "test_m7_recovery_projection": 3220,
}


# These suites time native kernels. A neighbor on the same cores would change
# the figures they print, so they run one at a time after the parallel lane.
_TIMED_MODULES = frozenset("test_m7_" + name for name in """
anim_core_v2 render_core_v2 world_render_core_v2 physics_core_v2 world_sim_core_v2
ops_studio_core_v2 procgen_core_v2 sim_kernel_vm jolt_v2 luau_v5_native
""".split())


def _parallel_modules(module_names, jobs):
    from concurrent.futures import ProcessPoolExecutor
    from multiprocessing import get_context
    import threading
    import time

    start = time.monotonic()

    # Runtime-weighted LPT ordering launches the slowest suites first without
    # importing any test module in the parent process.
    def _weight(name):
        ms = _SLOW_MODULE_WEIGHTS.get(name)
        if ms is not None:
            return (-1, -ms, name)
        try:
            return (0, -(TOOLS / f"{name}.py").stat().st_size, name)
        except OSError:
            return (0, 0, name)

    ordered = sorted(module_names, key=_weight)
    succeeded, passed, ran, skipped = True, set(), 0, 0
    lanes = (([name for name in ordered if name not in _TIMED_MODULES], jobs),
             ([name for name in ordered if name in _TIMED_MODULES], 1))

    use_fork = os.name == "posix" and hasattr(os, "fork") and threading.active_count() == 1
    if use_fork:
        # Pre-import read-only stdlib modules once before fork so workers avoid
        # repeating -ISB source compilation of stdlib in every child process.
        for _mod in ("unittest", "unittest.mock", "re", "decimal", "fractions",
                     "dataclasses", "struct", "csv", "io", "contextlib", "collections",
                     "itertools", "functools", "math", "statistics", "random", "graphlib",
                     "heapq", "bisect", "typing", "traceback"):
            __import__(_mod)
        _init_worker()

    ctx = get_context("fork" if use_fork else "spawn")
    prev_nested = os.environ.get("SAPPHIRE_WORKER_NESTED")
    os.environ["SAPPHIRE_WORKER_NESTED"] = "1"
    try:
        for lane, limit in lanes:
            if not lane:
                continue
            pool_kwargs = {"max_workers": min(limit, len(lane)), "mp_context": ctx}
            if not use_fork:
                pool_kwargs["initializer"] = _init_worker
            # Leaving the block joins every worker before the next lane starts.
            with ProcessPoolExecutor(**pool_kwargs) as pool:
                for (ok, names, count, omissions), log in pool.map(_run_module, lane):
                    if not ok or omissions:
                        print(log, file=sys.stderr, end="")
                    succeeded &= ok
                    passed.update(names)
                    ran += count
                    skipped += omissions
    finally:
        if prev_nested is None:
            os.environ.pop("SAPPHIRE_WORKER_NESTED", None)
        else:
            os.environ["SAPPHIRE_WORKER_NESTED"] = prev_nested
    print(f"Ran {ran} tests in {time.monotonic()-start:.3f}s "
          f"({jobs} workers, skipped={skipped})", file=sys.stderr)
    return succeeded, passed


def run_tests(jobs=1, *, selected=None):
    """Full discovery by default. Optional selection is only for m7_focus."""
    if jobs == 1:
        suite = _discover(selected)
        ok, passed, _, _ = _run_suite(suite)
    else:
        module_names = _discover_module_names(selected)
        ok, passed = _parallel_modules(module_names, jobs)
    if not ok:
        return 1
    missing = (CORE_TEST_MODULES if selected is None else set(selected)) - passed
    if missing:
        print("Missing or inactive M7 test suites: " + ", ".join(sorted(missing)), file=sys.stderr)
        return 1
    return 0

def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--jobs", type=int, default=1, choices=range(1, 9), metavar="N",
                        help="run independent checks and test modules in 1–8 workers (default 1)")
    parser.add_argument("--engine", type=Path, metavar="PATH", help="audit the first three pins in a local Git checkout (see --line46, --line47, --line77 and --line78)")
    parser.add_argument("--line46", type=Path, metavar="PATH",
                        help="also check the 185b06b4 vs b04f89ad8 source comparison in this local checkout")
    parser.add_argument("--line47", type=Path, metavar="PATH",
                        help="check 4aee1aae and the changes since 185b06b4 (includes --line46)")
    parser.add_argument("--line77", type=Path, metavar="PATH",
                        help="check 08a72450 and the changes since 4aee1aae (includes --line47)")
    parser.add_argument("--line78", type=Path, metavar="PATH",
                        help="check 0d3897b4 and the changes since 08a72450 (includes --line77)")
    parser.add_argument("--playback", nargs="+", type=executable, metavar="RUNNER",
                        help="supply 2–7 distinct trusted sapphire_replay builds in order bed1a153d, a73ae4fcc, "
                             "b04f89ad8, 185b06b4, 4aee1aae, 08a72450, 0d3897b4 on one host (requires --engine). "
                             "Runners 4 through 7 enable --line46, --line47, --line77 and --line78 respectively.")
    parser.add_argument("--analyzer", type=executable, metavar="PATH",
                        help="also type-check with a trusted Luau 0.740 luau-analyze binary")
    parser.add_argument("--rustc", type=executable, metavar="PATH",
                        help="also check AK16 selection, state traces and grid conversion with a trusted Rust compiler. "
                             "Does not select the compiler for the native kernel suites.")
    parser.add_argument("--cxx", type=executable, metavar="PATH",
                        help="use this Clang-compatible C++17 driver and check native dispatch")
    if sys.version_info < (3, 9):
        parser.error("M7 requires Python 3.9 or newer")
    if os.environ.get(ACTIVE):
        parser.error("recursive M7 validation")
    args = parser.parse_args(argv)
    if args.playback and not args.engine:
        parser.error("--playback requires --engine")
    runner_count = len(args.playback or ())
    if args.playback and not 2 <= runner_count <= len(SOURCE_PINS):
        parser.error("--playback expects HISTORICAL BENCHMARK [DEVELOPMENT [LINE46 [LINE47 [LINE77 [LINE78]]]]]")
    if runner_count >= 7 and not args.line78:
        args.line78 = args.engine
    if (runner_count >= 6 or args.line78) and not args.line77:
        args.line77 = args.line78 or args.engine
    if (runner_count >= 5 or args.line77) and not args.line47:
        args.line47 = args.line77 or args.engine
    if (runner_count >= 4 or args.line47) and not args.line46:
        args.line46 = args.line47 or args.engine
    if args.playback:
        # The later pins accept the same replay inputs with identical
        # expected trails. A reused path would silently skip one build.
        try:
            files = [os.stat(path) for path in args.playback]
        except OSError as exc:
            parser.error(f"cannot inspect playback runner: {exc}")
        if len({(f.st_dev, f.st_ino) for f in files}) != len(files):
            parser.error("--playback requires a distinct executable for each pin")
    engine = []
    if args.engine:
        path = args.engine.expanduser().resolve()
        if not _is_git_repo(path):
            parser.error(f"expected a local Git checkout at {path}")
        engine = ["--engine", str(path)]

    line78_path = args.line78.expanduser().resolve() if args.line78 else None
    line77_path = args.line77.expanduser().resolve() if args.line77 else None
    line47_path = args.line47.expanduser().resolve() if args.line47 else None
    line46_path = args.line46.expanduser().resolve() if args.line46 else None
    if line78_path and not _is_git_repo(line78_path):
        parser.error("--line78 requires a local Git checkout")
    if line77_path and not _is_git_repo(line77_path):
        parser.error("--line77 requires a local Git checkout")
    if line47_path and not _is_git_repo(line47_path):
        parser.error("--line47 requires a local Git checkout")
    if line46_path and not _is_git_repo(line46_path):
        parser.error("--line46 requires a local Git checkout")

    # Keep sibling imports for script entry points. Discovery must not add
    # the workspace root to sys.path. Clean the environment for grandchildren.
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith(("PYTHON", "GIT_"))}
    env.update(PYTHONDONTWRITEBYTECODE="1", PYTHONNOUSERSITE="1", PYTHONUTF8="1")
    env[ACTIVE] = "1"
    temp = Path(tempfile.gettempdir()).resolve()
    if temp.is_relative_to(ROOT):
        parser.error("select a temporary directory outside the kit with TMPDIR")
    env["TMPDIR"] = str(temp)
    if "CARGO_HOME" in env:
        env["CARGO_HOME"] = str(Path(env["CARGO_HOME"]).expanduser().resolve())
    if args.cxx:
        env["CXX"] = args.cxx
    # Timing selects just one of the two restamped recovery paths.
    env.pop("AK16_BENCHMARK_ROWS", None)
    # Keep the combined edit checks and the published pilot on one binary.
    # A plain preflight intentionally omits the optional type checker.
    env.pop("LUAU_ANALYZER", None)
    if args.analyzer:
        env["LUAU_ANALYZER"] = args.analyzer

    def run(label, *command, capture=False):
        print(f"\n[{label}]", flush=True)
        return subprocess.run(command, cwd=ROOT, env=env, check=True,
                              stdout=subprocess.PIPE if capture else None).stdout

    python_flags = ("-X", "utf8", "-X", f"pycache_prefix={CACHE_PREFIX}")

    def command(name, *options):
        return sys.executable, "-ESB", *python_flags, TOOLS / name, *options

    def script(name, *options, capture=False):
        return run(name, *command(name, *options), capture=capture)

    def scripts(calls, alongside=None):
        """Join every independent child and report diagnostics in request order."""
        if args.jobs == 1 or (len(calls) == 1 and alongside is None):
            for call in calls:
                script(*call)
            return alongside() if alongside else None

        from concurrent.futures import ThreadPoolExecutor
        failed = None
        with ThreadPoolExecutor(max_workers=min(args.jobs, len(calls))) as pool:
            pending = [pool.submit(subprocess.run, command(*call), cwd=ROOT, env=env, capture_output=True)
                       for call in calls]
            try:
                result = alongside() if alongside else None
            finally:
                # Even a failed engine audit must drain and report the pilot.
                for call, future in zip(calls, pending):
                    print(f"\n[{call[0]}]", flush=True)
                    try:
                        child = future.result()
                    except OSError as exc:
                        print(f"{call[0]} failed: {exc}", file=sys.stderr)
                        failed = failed or exc
                        continue
                    print(child.stdout.decode("utf-8", errors="replace"), end="", flush=True)
                    print(child.stderr.decode("utf-8", errors="replace"), end="", file=sys.stderr)
                    if child.returncode:
                        print(f"{' '.join(call)} exited {child.returncode}", file=sys.stderr)
                        failed = failed or subprocess.CalledProcessError(child.returncode, child.args)
        if failed:
            raise failed
        return result

    status = 0
    before = None
    try:
        before = input_hashes(ROOT)
        if line46_path:
            check_line46(line46_path)
        if line47_path:
            check_line47(line47_path)
        if line77_path:
            check_line77(line77_path)
        if line78_path:
            check_line78(line78_path)
        script("m7.py", *engine)
        script("check_links.py")
        later = [path for path in (line47_path, line77_path, line78_path) if path]
        signatures, counts = evidence(line46_path, *later)
        script("m7_experiments.py", "--all", "--jobs", str(args.jobs))
        missing = sorted(name for name in CORE_TEST_MODULES if not (TOOLS / f"{name}.py").is_file())
        if missing:
            raise ValueError("missing M7 test suites: " + ", ".join(missing))
        run("M7 tests", sys.executable, "-ISB", *python_flags, __file__, "--run-tests", str(args.jobs))
        analyzer = ["--analyzer", args.analyzer] if args.analyzer else []

        def engine_checks():
            playback_host = None
            historical = None
            for index, revision in enumerate(SOURCE_PINS[:max(len(PINS), runner_count)]):
                if revision in (WRITER, LINE47, LINE77, LINE78):
                    # The later revisions have separate source and citation checks.
                    source = {WRITER: line46_path, LINE47: line47_path,
                              LINE77: line77_path, LINE78: line78_path}[revision]
                    files = replay_archive(source, revision)
                else:
                    strict = ["--check"] if revision == HISTORICAL else []
                    report = script("m7_reference.py", *engine, "--rev", revision, *strict,
                                    "--citations", "--json", capture=True)
                    # Compare citation counts from the same documents.
                    if inputs_changed(ROOT, before):
                        return 1
                    reference_report(json.loads(report), revision, counts[revision])
                    files = replay_archive(path, revision)
                runners = None
                if args.playback and index < len(args.playback):
                    actual_host = run_playback(files, args.playback[index], env)
                    if playback_host is not None and actual_host != playback_host:
                        raise ValueError("playback runners target different architectures")
                    playback_host = actual_host
                    runners = (args.playback[0], args.playback[index])
                else:
                    print(f"No engine playback at {revision[:9]}. Supply its runner with --playback.")
                if revision == HISTORICAL:
                    historical = files
                else:
                    options = dict(revision=revision) if revision in (LINE77, LINE78) else {}
                    check_crossed(historical, files, runners, env, playback_host, **options)
            check_artifacts(path)

        # The pilot and the engine checks use independent temporary inputs.
        if scripts([("m7_api.py", "--check", *analyzer)], engine_checks if engine else None):
            return 1
        if args.rustc:
            with tempfile.TemporaryDirectory(prefix="m7-recovery-") as work:
                work_dir = Path(work)
                ext = ".exe" if os.name == "nt" else ""

                def _run_buffered(log_lines, label, *command, capture=False):
                    log_lines.append(f"\n[{label}]")
                    return subprocess.run(command, cwd=ROOT, env=env, check=True,
                                          stdout=subprocess.PIPE if capture else None).stdout

                def _rust_gate_selector(runner):
                    binary = work_dir / f"selector{ext}"
                    runner("Build AK16 selector", args.rustc, "--edition=2021", "-O", "-D", "warnings",
                           TOOLS / "recovery_selector.rs", "-o", binary)
                    result = runner("AK16 presentation selector", binary, capture=True).decode("utf-8")
                    if result.splitlines() != [
                            "dense=false queries=1296 scalar=24696 indexed=3960 no_match=288",
                            "dense=true queries=1296 scalar=14328 indexed=14328 no_match=288 grid_probes=1296",
                            "varied queries=1296 scalar=23724 indexed=23724 no_match=144 grid_probes=1296",
                            "first queries=1296 scalar=1296 indexed=1296 no_match=0 grid_probes=1296",
                            "Exact winners and refusals matched. Standalone fixture only."]:
                        raise ValueError("AK16 selector differs from the pinned comparisons")
                    return result.rstrip()

                def _rust_gate_grid(runner):
                    binary = work_dir / f"grid{ext}"
                    runner("Build grid validation", args.rustc, "--edition=2021", "-O", "-D", "warnings",
                           TOOLS / "grid_check.rs", "-o", binary)
                    result = runner("Native grid validation", binary, capture=True).decode("utf-8")
                    if result.splitlines() != [
                            "slots=80 bytes=102236160 narrow=638976 spans=12 templates=29952",
                            "Exact grid payloads and refusals matched. Standalone fixture only."]:
                        raise ValueError("grid conversion differs from the pinned comparisons")
                    return result.rstrip()

                def _rust_gate_destination(runner):
                    binary = work_dir / f"destination{ext}"
                    runner("Build GVP1 writer", args.rustc, "--edition=2021", "-O", "-D", "warnings",
                           TOOLS / "grid_destination.rs", "-o", binary)
                    result = runner("Native GVP1 writer", sys.executable, "-ISB", *python_flags,
                                    TOOLS / "test_m7_grid_destination_native.py", "--native", binary,
                                    capture=True).decode("utf-8")
                    if result.splitlines() != [
                            "GVP1 matched 2 schedules, 4292608 slab bytes and 80 base triples each."]:
                        raise ValueError("native grid writer differs from the independent byte comparison")
                    return result.rstrip()

                def _rust_gate_census(runner):
                    binary = work_dir / f"census{ext}"
                    runner("Build mesh width checks", args.rustc, "--edition=2024", "-D", "warnings",
                           "--test", TOOLS / "mesh_census" / "kernel.rs", "-o", binary)
                    rust_tests(runner, "Mesh width checks", binary, MESH_CASES)
                    return "Checked mixed-width mesh relocation, boundaries and malformed inputs."

                def _rust_gate_recovery(runner):
                    binary = work_dir / f"recovery{ext}"
                    runner("Build AK16 trace comparison", args.rustc, "--edition=2021", "-O",
                           "-D", "warnings", TOOLS / "experiments" / "recovery.rs", "-o", binary)
                    result = runner("Native AK16 recovery", sys.executable, "-ISB", *python_flags,
                                    TOOLS / "test_m7_recovery_native.py", "--native", binary,
                                    capture=True).decode("utf-8")
                    if result.splitlines() != [
                            "Native AK16 matched 2 reports, 90288 ordered states and 74880 overlapping observations."]:
                        raise ValueError("native recovery differs from the ordered Python evidence")
                    return result.rstrip()

                def _rust_gate_negative(runner):
                    binary = work_dir / f"negative{ext}"
                    runner("Build AK16 negative controls", args.rustc, "--edition=2021", "-O", "-D",
                           "warnings", "--test", TOOLS / "experiments" / "recovery.rs", "-o", binary)
                    return rust_tests(runner, "AK16 negative controls", binary, AK16_CASES)

                rust_gates = (
                    _rust_gate_selector,
                    _rust_gate_grid,
                    _rust_gate_destination,
                    _rust_gate_census,
                    _rust_gate_recovery,
                    _rust_gate_negative,
                )
                if args.jobs == 1:
                    for gate in rust_gates:
                        print(gate(run))
                else:
                    from concurrent.futures import ThreadPoolExecutor

                    def _exec_gate(gate):
                        logs = []
                        out_text = gate(lambda label, *cmd, capture=False: _run_buffered(
                            logs, label, *cmd, capture=capture))
                        return logs, out_text

                    with ThreadPoolExecutor(max_workers=min(args.jobs, len(rust_gates))) as pool:
                        futures = [pool.submit(_exec_gate, gate) for gate in rust_gates]
                        first_err = None
                        for fut in futures:
                            try:
                                logs, out_text = fut.result()
                            except BaseException as exc:
                                first_err = first_err or exc
                                continue
                            for line in logs:
                                print(line, flush=True)
                            print(out_text)
                        if first_err is not None:
                            raise first_err
        if args.cxx:
            with tempfile.TemporaryDirectory(prefix="m7-dispatch-") as work:
                binary = Path(work) / ("dispatch.exe" if os.name == "nt" else "dispatch")
                run("Build dispatch", args.cxx, "-std=c++17", "-O3", "-DNDEBUG", "-fno-lto",
                    "-ffp-contract=off", "-Wall", "-Wextra", "-Werror", "-pedantic",
                    TOOLS / "luau_dispatch.cpp", "-o", binary)
                actual = run("Native dispatch trace", binary, "--check-all", capture=True)
                if actual.decode("utf-8").splitlines() != signatures:
                    raise ValueError("native trace differs from the captured signatures")
                print(signatures[0])
                print("Reproduced twelve selector traces and fourteen binding workloads at four reuse levels.")
    except subprocess.CalledProcessError as exc:
        if exc.stdout:
            # Show citation failures without dumping every successful declaration.
            try:
                errors = json.loads(exc.stdout)["citations"]["errors"]
            except (KeyError, TypeError, ValueError):
                errors = [exc.stdout.decode("utf-8", errors="replace")]
            for error in errors:
                print(error, file=sys.stderr)
        print(f"M7 validation failed (exit {exc.returncode})", file=sys.stderr)
        status = exc.returncode if exc.returncode > 0 else 1
    except (OSError, ValueError, KeyError, TypeError) as exc:
        print(f"M7 validation failed: {exc}", file=sys.stderr)
        status = 1

    # Diagnose edits even when an earlier check failed. Keep the child's exit code.
    if before is not None and inputs_changed(ROOT, before):
        return status or 1
    if status:
        return status
    print("\nRequested M7 design checks passed. Engine integration and release remain unverified.")
    return 0


if __name__ == "__main__":
    sys.path.append(str(TOOLS))
    if (os.environ.get(ACTIVE) and len(sys.argv) == 3 and sys.argv[1] == "--run-tests"
            and sys.argv[2] in tuple(map(str, range(1, 9)))):
        sys.exit(run_tests(int(sys.argv[2])))
    sys.exit(main())
