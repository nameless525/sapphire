#!/usr/bin/env python3
"""List or run the Python suites related to M7 work, without release credit.

Use work IDs as positional arguments. Use --design D3 for the physical
response design. The unqualified D3 is a Jolt package in design D7.
With --run, every selected test module must pass at least one case.
"""
import argparse
import json
import os
from pathlib import Path
import re
import sys

if __name__ == "__main__" and (not sys.flags.isolated or not sys.flags.no_site
                               or not sys.dont_write_bytecode or not __debug__):
    os.execv(sys.executable, [sys.executable, "-ISB", __file__, *sys.argv[1:]])
if __name__ in ("__main__", "__mp_main__"):
    sys.pycache_prefix = str(Path(__file__).resolve())

if __package__:
    from . import m7_check as check, m7_experiments as experiments, m7_work as work
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_check as check
    import m7_experiments as experiments
    import m7_work as work


# Test sources linked in the designs are the first layer. These are
# additional cross-cutting controls that also apply to an owning design.
# Numbers always select the D-number in the verified design path, never
# an apparent prefix of a package, an interface, or a work-slice label.
FAMILIES = (
    ("D0 and M6 handoff", (7,), "carryover handoff vm_alloc m6_evidence frozen_graphs reference registry release_review replay_math replays zone zone_current"),
    ("Query snapshots", (1, 7, 8, 18), "query jolt_controls mirror native_receipts"),
    ("Pose and interrupt", (1, 2, 3, 16), "poses animation recovery_native recovery_residency"),
    ("AnimCore v2", (16,), "anim_core_v2"),
    ("Animation qualification", (2, 11, 13, 16), "acting animation_quality animation_variety animation_admission shutter_cels i20"),
    ("Temporal history", (4, 5, 6, 9, 12, 13, 16, 22), "binding_runs groups"),
    ("Terrain and tints", (14, 15, 17, 39), "palette terrain thermal_fog zone zone_current crowd_motion"),
    ("PBR material workflows", (12, 17, 20, 39, 41), "pbr_workflows"),
    ("RenderCore v2 kernels", (12, 14, 15, 17, 19, 39), "render_core_v2"),
    ("WGSL modules in Naga", (12, 14, 15, 17, 19, 38, 39), "wgsl_naga"),
    ("WorldRenderCore v2 kernels", (12, 13, 14, 15, 16, 17, 18, 38, 39), "world_render_core_v2"),
    ("PhysicsCore v2 kernels", (1, 2, 3, 7, 8, 9, 10, 11, 15, 26, 28, 36, 38, 40, 42, 43), "physics_core_v2 jolt_v2"),
    ("SimKernelVM v1 and L4/L5 Jobs", (20, 24, 25, 32, 35, 40, 41), "sim_kernel_vm"),
    ("WorldSimCore v2 kernels", (14, 18, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 44), "world_sim_core_v2"),
    ("OpsStudioCore v2 kernels", (11, 19, 20, 35, 40, 41, 43), "ops_studio_core_v2"),
    ("ProcGenCore v2 kernels", (15, 17, 29, 35, 36), "procgen_core_v2"),
    ("Living chronicle soak", (31, 44), "chronicle_soak"),
    ("Scheduled jobs and boarding", (14, 24, 25, 27, 31, 32, 33, 44), "commute"),
    ("Age and residence", (24, 25, 31, 32, 40, 44), "age_transfer"),
    ("Queue holds and foot placement", (1, 14, 18, 24, 41, 44), "gangway"),
    ("Regulars and incomplete watches", (23, 24, 27, 33, 37, 44), "watch"),
    ("Clothing draw limits", (4, 5, 6, 12, 16, 20), "garment"),
    ("Changing winds and smoke", (14, 18, 24, 26, 42, 44), "field_transport"),
    ("Shared gaze targets", (1, 2, 6, 16, 22, 37), "fixation"),
    ("Shared appointments", (14, 20, 21, 24, 33, 41, 44), "bells carts"),
    ("Choices after commitment", (14, 20, 24, 27, 33, 41, 43, 44), "afternoon holds"),
    ("Packing advice after message loss", (14, 20, 24, 27, 33, 35, 41, 44), "silence"),
    ("Evidence and learning", (21, 23, 30, 31, 33, 37, 44), "recollection"),
    ("Witnesses and standing rules", (23, 29, 31, 33, 34, 44), "bylaw"),
    ("Valley decisions and replay", (20, 24, 25, 27, 28, 33, 41, 44), "agency valley_coverage valley_event valley_lab"),
    ("Conventions and voluntary succession", (21, 23, 24, 25, 27, 33, 44), "valley_society"),
    ("Orchard continuity in C++ and Python", (25, 28, 31, 44), "orchard_native"),
    ("Rejoin pacing and gather sends", (20, 35, 40), "ops_pacing"),
    ("The fourth hook", (24, 25, 27, 28, 33, 44), "baskets shelf"),
    ("Cloth, consent and shared choices", (21, 23, 24, 25, 28, 33, 44), "shade"),
    ("Schedule guards and needs", (24, 25, 33, 44), "life_time"),
    ("Timely presentation and response", (19, 37, 40, 41, 43), "opportunity"),
    ("Bronze Watch rescue", (18, 24, 33, 37, 38, 42, 44), "valley_rescue"),
    ("Shutters and confirmed sight", (18, 24, 26, 41, 42, 43, 44), "readable"),
    ("Shared loads and custody", (1, 2, 3, 4, 11, 16, 27), "load_transfer swivel"),
    ("Recovery on a moving deck", (1, 3, 8, 15, 16), "deck_recovery"),
    ("Continuous contact and field guards", (1, 4, 7, 9), "contact_field"),
    ("Oil routes and closures", (24, 27, 29, 44), "valley_routes"),
    ("Public geometry at a distance", (14, 15, 29, 39, 44), "valley_visibility"),
    ("Probe and material readback", (14, 17, 39), "interior_light light_readback lobe"),
    ("Clear sky and diffuse light", (12, 39), "daylight"),
    ("Film accumulation and fog precision", (12, 13, 15), "film_precision"),
    ("Mesh and texture capacity", (4, 12, 14, 15, 22, 39), """
        geometry_capacity mesh_residency live_assets texture_capacity topology_pool vertex_pool"""),
    ("Upload and retirement", (14, 19, 39), """
        split_mesh split_payload split_transfer transfer_reservation transfer_slab transfer_screen transfer_source transfer_sources ui_sealed window_service window_queue fresh_batches
        grid_shaping grid_planes grid_ring grid_source grid_destination_native grid_coalesced grid_partition"""),
    ("Mobile thermal", (12, 14, 15, 17, 19, 39, 43), """
        floor floor_samples metal metal_records thermal_keys thermal_steps thermal_scissors thermal_receipts"""),
    ("Crossing costs", (14, 19, 20, 39, 40), "memory crossing late_edit timing pressure admission resilience"),
    ("Playback cues", (11, 13, 19, 43), "cue_empty ui_compact"),
    ("Editor and deployment", (20, 41), "android native_receipts archive format"),
    ("Booking and restore", (24, 25, 33, 44), """
        booking_cycle booking_fragments booking_regions rank_service resident_records resident_settle
        seat_followup slot_backing deadlines"""),
    ("Market placement and rollback", (25, 27, 28, 40), "den_install den_residual locked_undo market_dense"),
    ("Issued work", (24, 25, 27, 28, 44), """
        dated_ledger cut_selector incident_frontier census_width census_sparse joint_confirm joint_undo prefix_resume locked locked_capture
        locked_recovery locked_service observed owner_dispatch pressure"""),
    ("Registration and disclosure", (21, 23, 24, 32, 35, 40), "disclosure dirty_disclosure wasmi"),
    ("Luau discovery", (35,), """
        api api_members api_replay authoring authoring_bench context contexts context_suggestions context_using
        discovery_cost dispatch event_discovery format luau_hosts luau_idl luau_v5 luau_v5_native migrate_v5 registry surface type_cost vm_alloc vm_contracts"""),
    ("Luau edits", (35,), """
        edit edit_frames edit_invariants literals needs needs_batch needs_callbacks needs_commands runners
        scheduling_edit strict_group"""),
    ("Linked lessons", (35, 37), """
        compose harbor link_repairs project_preflight signal signal_edit ward whistle project_actions"""),
    ("Timeline and controls", (36, 37, 40, 43), "horizon latency slot_backing handoff"),
    ("Campaign qualification", (33, 44), """
        campaign_capacity campaign_gjk campaign_memory campaign_peak campaign_replay native_life
        qualification qualification_dispatch continuity trial_calendar soak_window lesson_fold"""),
)
# Explicit --tools group. Include project-wide checks without implying
# that a package owns the whole planning and publication workflow.
TOOLING = """
    acceleration acceleration_audit focus check dag evidence impact_bulk index integration kernels links native optimizations positive_split progress staffing work
"""


def names(suffixes):
    return {"test_m7_" + name for name in suffixes.split()}


def design_name(path):
    match = re.match(r"m7-d([1-9][0-9]*)-", Path(path).name)
    if not match:
        raise ValueError(f"Unexpected design source {path}")
    return "D" + match[1]


def suite_name(value):
    """Only resolve an exact registered name or its short, unqualified suffix."""
    name = value.removesuffix(".py")
    if not name.startswith("test_m7"):
        name = "test_m7_" + name
    if name not in check.CORE_TEST_MODULES:
        raise ValueError(f"Unknown M7 suite {value!r}. Use --suite needs or --suite test_m7_needs.py.")
    return name


def select(ids=(), designs=(), *, tools=False, suites=()):
    """Resolve the entire selection before discovery, with a reason per module."""
    if not ids and not designs and not tools and not suites:
        raise ValueError("supply a work ID, --design D1..D44, --tools or --suite")
    explicit = sorted({suite_name(name) for name in suites})
    sources = []
    if ids or designs:
        index = work.WorkIndex()
        sources = [index.source(name) for name in ids]
        owners = {}
        for package, desc in index.designs.items():
            owners.setdefault(design_name(desc["path"]), []).append(package)
        for name in designs:
            if name not in owners:
                raise ValueError(f"Unknown design {name!r}. Use --design D1 through --design D44.")
            sources.extend(index.source(package) for package in owners[name])
    selected = set(explicit)
    groups = {}
    for source in sources:
        path = source["design"]
        name = design_name(path)
        if name not in groups:
            _, direct = experiments._linked_trials(work.m7.D / path, registered=check.CORE_TEST_MODULES)
            families = {title: sorted(names(extra)) for title, targets, extra in FAMILIES
                        if int(name[1:]) in targets}
            groups[name] = dict(path=path, direct=direct, families=families, receipts={}, implementation={})
            selected.update(direct)
            for modules in families.values():
                selected.update(modules)
        entry = groups[name]
        # Slices share their parent's checks. An interface has no independent
        # receipt. Never assign all its parent's receipts to the interface.
        node = source["node"]
        if node in index.integration:
            modules = index.integration[node]["modules"]
            entry["implementation"][node] = modules
            selected.update(modules)
        for sid, row in index.receipt_checks(node, registered=check.CORE_TEST_MODULES).items():
            receipt = entry["receipts"].setdefault(sid, dict(nodes=[], **row))
            if node not in receipt["nodes"]:
                receipt["nodes"].append(node)
            selected.update(row["modules"])
    tooling = ({"test_m7"} | names(TOOLING)) if tools else set()
    selected.update(tooling)
    # Links are references. Only the reviewed module inventory may execute.
    unknown = selected - check.CORE_TEST_MODULES
    if unknown:
        raise ValueError("Unregistered M7 test modules: " + ", ".join(sorted(unknown)))
    missing = [m for m in sorted(selected) if not (check.TOOLS / (m + ".py")).is_file()]
    if missing or not selected:
        raise ValueError("Empty selection or missing test modules: " + ", ".join(missing))
    return dict(work=sources, designs=groups, tools=sorted(tooling), explicit=explicit, modules=sorted(selected),
                scope="Iteration only. Includes direct design links, related test families and explicit "
                      "links in participating acceptance rows. Use m7.py --impact and the full m7_check.py "
                      "before acceptance. Native runs and scenario evidence are separate.")


def show(report):
    print(report["scope"])
    if report["explicit"]:
        print("Selected by name · " + ", ".join(report["explicit"]))
    for design, row in report["designs"].items():
        work_ids = [s["id"] for s in report["work"] if s["design"] == row["path"]]
        print(f"{design} · {', '.join(work_ids)} · {row['path']}")
        print("  Linked suites · " + ", ".join(row["direct"]))
        if row["families"]:
            print("  Additional families · " + ", ".join(row["families"]))
        for key, modules in row["implementation"].items():
            print(f"  {key} implementation · " + ", ".join(modules))
        if row["receipts"]:
            print("  Acceptance links · " + ", ".join(row["receipts"]))
    count = len(report["modules"])
    print(f"{count} selected suite" + ("s" if count != 1 else ""))
    print(" ".join(report["modules"]))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("ids", metavar="ID", nargs="*", help="package, interface or slice")
    parser.add_argument("--design", metavar="D#", action="append", default=[],
                        help="select every package mapped to this design, repeat for more")
    parser.add_argument("--tools", action="store_true", help="include planning and validation tools")
    parser.add_argument("--suite", action="append", default=[], metavar="NAME",
                        help="add a registered test suite by suffix or filename, repeat for more")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--json", action="store_true", help="list the selection and its sources as JSON")
    mode.add_argument("--run", action="store_true", help="run the selected Python tests once per module")
    parser.add_argument("--jobs", type=int, choices=range(1, 9), metavar="N", help="1 to 8 workers with --run")
    parser.add_argument("--analyzer", type=check.executable, help="trusted Luau 0.740 analyzer with --run")
    parser.add_argument("--cxx", type=check.executable, help="trusted C++17 compiler with --run")
    args = parser.parse_intermixed_args(argv)
    if not args.run and (args.jobs or args.analyzer or args.cxx):
        parser.error("--jobs, --analyzer and --cxx need --run")
    try:
        initial = check.input_hashes(check.ROOT) if args.run else None
        report = select(args.ids, args.design, tools=args.tools, suites=args.suite)
    except (ValueError, OSError) as error:
        parser.error(str(error))
    if args.json:
        print(json.dumps(report, indent=2, ensure_ascii=False))
        return 0
    show(report)
    if not args.run:
        print("Listing only. Add --run to execute these suites.")
        return 0
    # Avoid an analyzer inherited from a different shell or test run.
    settings = {k: v for k, v in os.environ.items()
                if not k.upper().startswith(("GIT_", "PYTHON")) and k != "LUAU_ANALYZER"}
    if args.analyzer:
        settings["LUAU_ANALYZER"] = args.analyzer
    if args.cxx:
        settings["CXX"] = args.cxx
    if "CARGO_HOME" in settings:
        settings["CARGO_HOME"] = str(Path(settings["CARGO_HOME"]).expanduser().resolve())
    sys.stdout.flush()
    previous = dict(os.environ)
    try:
        os.environ.clear()
        os.environ.update(settings)
        code = check.run_tests(args.jobs or 1, selected=tuple(report["modules"]))
    finally:
        os.environ.clear()
        os.environ.update(previous)
    if check.inputs_changed(check.ROOT, initial) or code:
        return 1
    print("Selected suites passed. Full verification was not run.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
