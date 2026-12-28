#!/usr/bin/env python3
"""Run optional standalone M7 differential checks without Cargo or an engine tree.

Supply trusted compiler paths. Use an installed Rust 1.99.0 or compatible
compiler for the Rust entries. D3 and D25 require a little-endian
POSIX host with a GCC/Clang-compatible C++17 driver. C++ also exercises D44
against Python. Supplying both compilers adds the W9 and W15 Rust readback.
Use --cross with --rustc for additional Python/native comparisons.
No benchmarks run.
"""
import argparse
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile


# Match m7_check. -B stops writes only. Using a regular file as the cache
# root keeps an old timestamp-valid helper .pyc out of each oracle process.
CACHE_PREFIX = str(Path(__file__).resolve())
TOOLS = Path(__file__).resolve().parent
# Full no-benchmark results. D24 emits its counters on stderr.
RUST = {
    "D15": ("experiments/spatial_blocks.rs", "2021",
            "D15 passed 4160 view/size comparisons including uneven final masks"),
    # The D19 main always benchmarks. Only run its archived block/median test.
    "D19": ("transfer/src/bin/pack.rs", "2024", None),
    "D21": ("experiments/policy_packet.rs", "2021", "integer packet differential passed"),
    "D24": ("residents/resident.rs", "2024", """\
M=30208 pathology P=312512500 wrap=24999 radix exact, P-1 denied, short lease denied
M=30208 exact checked
M=120832 pathology P=4999816593 wrap=99994 radix exact, P-1 denied, short lease denied
M=120832 exact checked"""),
    "D28": ("experiments/dense_planes.rs", "2021",
            "D28 passed 1536 layered bricks and 1536 late halo changes"),
    "D33": ("experiments/society_dates.rs", "2024", """\
case events / warm median us per complete trace: flat equal groups mask columns adaptive cycle
ordered 64
permuted 64
payroll 81920
striped 10240
four-day 1280
overfull 4212
span 4150
quay-day 41610
quay-jump 41610"""),
    "D33-shade": ("shade/check.rs", "2021",
                  "202500 cases, 13368 equal pairs, 288 differences"),
    "D44-stock": ("baskets/capacity.rs", "2021",
                  "capacity ok units=1000000 peak=1413 scratch=5652"),
    "D1-swivel": ("swivel/check.rs", "2021",
                   "D1 swivel 771 frames, 54 elbow changes, 60 support updates, "
                   "greedy blocked at 107, 4 speed changes"),
    "D24-alarms": ("alarms/main.rs", "2021",
                    "D24 alarms passed 100000 members across 99 heterogeneous groups"),
    "D27-expiry": ("baskets/expiry.rs", "2021",
                    "expiry ok histories=171369 peak=262149 scratch=2164376"),
    "D27-recall": ("baskets/recall.rs", "2021",
                    "recall ok histories=21147 max=4096"),
    "D31-age": ("age_transfer/main.rs", "2021",
                 "PASS M7 age transfer 100000 scheduled, 8 reversible edges, 200 stripes"),
    "D33-watch": ("watch/main.rs", "2021",
                   "watch ok first=10497600 physical=1415505 wide=30000 horizons=1000000"),
    "D38-gait": ("gait/main.rs", "2021",
                 "PASS M7 D38 gait 4/6/8/12 legs, 115200 rows, 5120 exact queries "
                 "and 64 adversarial queries"),
    "D14-gangway": ("gangway/main.rs", "2021",
                     "D14 gangway passed 128 residents, 2 interruptions, 12675 states, 50700 bytes"),
    "D34-bylaw": ("bylaw/main.rs", "2021",
                   "PASS M7 bylaw 64 loads, two terms, 12 requests"),
    "D42-readable": ("readable/main.rs", "2021",
                      "D42 readable passed 4096 scenes, 1044480 leans, Bronze Watch 31..62"),
    "D5-garment": ("garment/main.rs", "2021",
                    "D5 garment passed 32 bands, 4 layers, 5 passes"),
    "D26-field": ("field_transport/main.rs", "2021",
                   "D26 field transport passed"),
    "D44-silence": ("afternoon/silence.rs", "2021", "silence check passed"),
    "D14-clock": ("afternoon/clock_filter.rs", "2021", "clock filter passed"),
    "D44-menu": ("afternoon/menu.rs", "2021",
                  "D44 menu passed 2048 small DAGs, 512 wide DAGs, 28224 pairs"),
    "D30-recollection": ("recollection/main.rs", "2021",
                         "D30 recollection passed 21 states, 2187 slates, 67085 deliveries, "
                         "33 essential reports"),
    "D16-fixation": ("fixation/main.rs", "2021",
                      "D16 fixation passed 771 source frames, 39 knots, 23 trials, 11 paired trim limits"),
    "D44-bells": ("bells/bells.rs", "2021",
                   "bells ok: 110592 menus and calendars, 21952 arrival cases, 2048 seeded cases"),
}

# Required tests are separate from the main programs. Extra passing tests are fine.
TESTS = {
    "D15": {
        "tests::equality_subnormal_overflow_and_nonfinite_support",
        "tests::full_and_overwide_masks_keep_every_plane",
        "tests::scalar_fallback_for_bad_geometry_or_insufficient_scratch",
    },
    "D19": {"captured_packing_blocks"},
    "D28": {
        "tests::every_last_cell_sign_case_at_both_magnitude_extremes",
        "tests::reciprocal_exact_for_all_crossing_sums",
        "tests::reject_magnitude_row_alias_before_interpolation - should panic",
        "tests::reject_padding_bit_in_last_halo_row - should panic",
    },
    "D33": {
        "close::tests::reject_terminal_successor_before_close - should panic",
        "close::tests::reject_terminal_successor_before_dispatch - should panic",
        "close::tests::truncated_jump_keeps_last_live_payday",
        "close::uniform::tests::private_prefix_stream",
        "tests::final_live_successor_and_large_jump",
        "tests::refuse_sentinel_alias_before_the_first_cut - should panic",
        "tests::refuse_sentinel_alias_before_the_oracle - should panic",
    },
    "D44-stock": {
        "capacity_checks::all_words",
        "capacity_checks::morning_then_return",
        "capacity_checks::tight_bound",
        "capacity_checks::short_and_wide",
    },
    "D1-swivel": {
        "solve::oracle::accepted_edges",
        "solve::oracle::moments",
        "solve::oracle::signed_search",
        "tests::clear_endpoints_can_cross_a_forbidden_cell",
        "tests::endpoint_reuse_never_reuses_the_obstacle_or_a_changed_load",
        "tests::every_budget_against_scalar_minimax",
        "tests::fork_intersection",
        "tests::inn_replay",
        "tests::invalid_inputs",
        "tests::moving_obstacle_and_conservative_miss",
        "tests::no_move_does_not_publish_a_partial_path",
    },
    "D24-alarms": {
        "tests::all_openings_and_signed_rates",
        "tests::all_workloads_parity_only",
        "tests::changing_recipes_subsets_and_restore",
        "tests::city_full_readback",
        "tests::clock_extremes_and_wrapped_tails",
        "tests::index_sparse_dense_and_fragmented",
        "tests::lazy_edits_holes_and_stale_revisions",
        "tests::maximum_whole_byte_width_losses",
        "tests::owner_invalidation_and_capacity",
        "tests::residual_split_and_reversal",
        "tests::shared_forecast_never_applies_split",
        "tests::weather_cuts_and_ties",
    },
    "D27-expiry": {
        "expiry_checks::accepted_gaps",
        "expiry_checks::all_words",
        "expiry_checks::layout_and_faults",
        "expiry_checks::mixed",
        "expiry_checks::orphan_transfer",
        "expiry_checks::repeated_label",
    },
    "D27-recall": {
        "recall_checks::continuation_and_bulk_heads",
        "recall_checks::distinct_heads",
        "recall_checks::every_history",
        "recall_checks::exact_image_language",
        "recall_checks::impossible_images",
        "recall_checks::many_compactions",
        "recall_checks::refusal_and_limits",
    },
    "D31-age": {
        "career::tests::both_map_passes_are_funded_before_install",
        "career::tests::settled_roles_and_unsigned_ranks",
        "career::tests::stale_hold_and_generation_gaps",
        "masked::tests::group_carry",
        "reservation::tests::competing_owners_and_overflow",
        "resident::tests::replay_against_independent_bulk_positions",
        "resident::tests::wrapped_tie_and_private_capacity",
        "snapshot::tests::ordered_sink_retry",
        "snapshot::tests::shadow_refusals_leave_output_untouched",
        "snapshot::tests::stream_composition",
        "snapshot::tests::stripe_reads_on_every_edge_and_retreat",
        "tests::age_preimage_policy_and_dirty_bound",
        "tests::all_masks_and_tight_bound",
        "tests::all_small",
        "tests::concentrated_mask_edits_and_save",
        "tests::crossing_counterexample",
        "tests::equal_population_does_not_bind_a_cache",
        "tests::ferry_tickets_keep_their_age_owners",
        "tests::final_ancient_slot_is_a_noncommuting_resource",
        "tests::index_rejects_structure_and_generation_changes",
        "tests::indexed_writer_matches_rebuild",
        "tests::install_and_owner_coverage",
        "tests::invalid_ages_are_atomic",
        "tests::longest_shift_and_original_threshold",
        "tests::masked_change_and_singles",
        "tests::owner_projection_coverage",
        "tests::random_wide_roundtrip",
        "tests::record_requires_the_exact_edge",
        "tests::unaligned_mask_pairs",
        "tests::valley_replay",
    },
    "D38-gait": {
        "checks::interval::weighted_rerank",
        "tests::admission",
        "tests::all_feet",
        "tests::capacities",
        "tests::contact::moving_deck",
        "tests::contact::secondary_carrier",
        "tests::continuation",
        "tests::corrupt_binding",
        "tests::packing",
        "tests::source_boundaries",
        "tests::sparse_masks_and_holes",
        "tests::ties",
    },
    "D14-gangway": {
        "tests::all_small_games",
        "tests::checkpoint_coverage",
        "tests::continuous_sweep",
        "tests::deadline_traps",
        "tests::frame_cursor",
        "tests::holds_never_rewrite_motion",
        "tests::limits_and_scratch",
        "tests::opposite_clearance_and_unload",
        "tests::oracle_edges",
        "tests::preempt_launch_and_queue_holds",
        "tests::proof_replay",
        "tests::terminal_deadline_and_owner",
        "tests::traveling_reaction",
        "tests::wide_and_thin",
    },
    "D34-bylaw": {
        "council::tests::against_subset_search",
        "council::tests::certificate_checks_every_byte_and_allows_other_maximum_flows",
        "council::tests::malformed_domains_and_all_bits",
        "council::tests::rerouting_and_tie",
        "framing",
        "hall::tests::empty_extremes_orders_and_repeated_rows",
        "hall::tests::equal_marginals_distinct_laws",
        "hall::tests::every_pair_of_positive_and_adverse_profiles",
        "hall::tests::every_three_by_four_graph",
        "hall::tests::malformed_terms_refuse_whole_batch",
        "hall::tests::mixed_dockets",
    },
    "D42-readable": {
        "bench::comparable_workloads",
        "solve::repair::tests::every_small_price_and_step",
        "solve::repair::tests::wide_fibonacci_prices",
        "tests::accessible_repairs",
        "tests::all_raw_masks",
        "tests::axis_correlation",
        "tests::bronze_watch",
        "tests::clip_boundary",
        "tests::dark_singletons",
        "tests::extreme_ranges",
        "tests::interrupted",
        "tests::malformed",
        "tests::one_tick_short",
        "tests::order_of_choices",
        "tests::rational_witness",
    },
    "D5-garment": {
        "tests::all_small",
        "tests::bench_parity",
        "tests::calibrated_keys",
        "tests::disjoint_winner",
        "tests::draw_caps",
        "tests::exposure_distributions",
        "tests::final_band",
        "tests::full_width_predecessor",
        "tests::greedy_trap",
        "tests::integer_limits",
        "tests::merged_shadow",
        "tests::nested_cuts",
        "tests::refusals",
        "tests::two_fastening_positions",
        "tests::varied_profiles",
    },
    "D26-field": {
        "tests::all_benchmark_openings_match",
        "tests::bronze_watch",
        "tests::case_framing",
        "tests::corner_counts_and_diagonal_gust_after_capture",
        "tests::emptying_receiver_restarts_the_donor",
        "tests::every_partial_fold_fits_in_a_byte",
        "tests::random_weather_signed_replay_and_resume",
        "tests::retirement_and_frozen_one_ring",
        "tests::sharp_asymmetric_no_split_box",
        "tests::sharp_edit_bounds",
        "tests::two_weather_probes_characterize_sleep",
        "tests::weather_stillness_never_retires_a_source",
        "tiles::pair_preflight_holds_the_old_generation",
    },
    "D44-silence": {
        "tests::triple_conflict_and_gap_boundaries",
        "tests::simultaneous_and_distinct_per_history_losses",
        "tests::wide_ticks_and_trivial_actions",
        "tests::maximum_dimensions",
        "tests::strict_records_and_caps",
        "tests::all_binary_launch_triples",
        "tests::seeded_small_scenes",
    },
    "D14-clock": {
        "clock_tests::exhaustive_small_postings",
        "clock_tests::enumerate_arrivals_and_silence",
        "clock_tests::many_splits_and_tied_witnesses",
        "clock_tests::latest_ticks_and_wire_rows",
        "clock_tests::hard_limits",
        "clock_tests::billion_pair_diagonal",
        "clock_tests::every_event_changes_the_answer",
    },
    "D44-menu": {
        "tests::all_pairs",
        "tests::cycle_orders",
        "tests::span_merges",
        "tests::small_frontiers",
        "tests::hidden_signal",
        "tests::independent_axes",
        "tests::limits",
        "tests::malformed",
        "tests::small_dags",
        "tests::wide_dags",
    },
    "D16-fixation": {
        "bench::varied_cases",
        "rail::tests::both_derivative_signs_reverse",
        "rail::tests::clips_the_whole_grid",
        "rail::tests::coincident_roots_and_closed_points",
        "rail::tests::exact_tangent_and_bounds",
        "solve::tests::all_takes_and_cutoffs",
        "solve::tests::corner_and_general_sweeps",
        "solve::tests::depth_perturbations",
        "solve::tests::mixed_minimax",
        "solve::tests::ordinal_ties_and_holes",
        "solve::tests::refuse_without_a_plan",
        "solve::tests::terminal_holes_and_unreleased_trim",
    },
    "D44-bells": {
        "checks::all_menus",
        "checks::arrivals",
        "checks::seeded",
        "checks::distinctions",
        "checks::sparse",
        "checks::protocol",
        "checks::longest_calendar",
        "checks::most_choices",
        "checks::dispatch",
    },
}


def executable(value):
    # A symlink may select driver behavior, in particular clang++.
    try:
        path = Path(value).expanduser().absolute()
        if path.is_file() and os.access(path, os.X_OK):
            return path
    except (OSError, RuntimeError, ValueError) as exc:
        raise argparse.ArgumentTypeError(f"invalid compiler path {value!r} ({exc})") from exc
    raise argparse.ArgumentTypeError(f"expected an executable file at {path}")


def invoke(work, label, command, *, data=b"", expected=0, binary_output=False):
    env = dict(os.environ, TMPDIR=str(work), TEMP=str(work), TMP=str(work),
               RUSTUP_AUTO_INSTALL="0", CARGO_NET_OFFLINE="true")
    try:
        result = subprocess.run(command, cwd=work, env=env, input=data, capture_output=True,
                                timeout=120)
    except subprocess.TimeoutExpired as exc:
        raise ValueError(f"{label} timed out after {exc.timeout}s") from exc
    except OSError as exc:
        raise ValueError(f"{label} could not start ({exc})") from exc
    if result.returncode != expected:
        # libtest reports failed test names on stdout. Never print binary oracle data.
        streams = (result.stderr,) if binary_output else (result.stdout, result.stderr)
        tail = b"\n".join(s[-2048:] for s in streams if s).decode(errors="replace").strip()
        raise ValueError(f"{label} exited {result.returncode}, expected {expected}\n{tail}")
    return result


def verified_cases(required, label, output):
    """Require each named Rust case, including any expected panic, plus a clean summary."""
    text = output.decode(errors="replace").replace("\r\n", "\n").strip()
    ran = re.findall(r"^test (.+?) \.\.\. ok$", text, re.M)
    summary = re.search(r"^test result: ok\. (\d+) passed; 0 failed; 0 ignored; "
                        r"0 measured; 0 filtered out(?:; finished in [0-9.]+s)?\Z", text, re.M)
    missing = required.difference(ran)
    if missing:
        raise ValueError(f"{label} missed " + ", ".join(sorted(missing)))
    # Do not accept an appended clean footer after an ignored case, a failure
    # or an earlier summary. The optional libtest header must agree too.
    headers = re.findall(r"^running (\d+) tests?$", text, re.M)
    if (not summary or not ran or summary[1] != str(len(ran)) or len(set(ran)) != len(ran)
            or len(re.findall(r"^test ", text, re.M)) != len(ran) + 1
            or headers not in ([], [str(len(ran))])):
        raise ValueError(f"{label} inconsistent test results\n{text[-1024:]}")
    return len(ran)


def check_cases(name, label, output):
    return verified_cases(TESTS[name], label, output)


def progress(message):
    print(message, flush=True)


def rust(work, compiler, names=RUST, emit=progress):
    for name in names:
        relative, edition, expected = RUST[name]
        label = f"{name} {Path(relative).stem}"
        binary = work / (name + (".exe" if os.name == "nt" else ""))
        build = [compiler, "--edition=" + edition, "-O", TOOLS / relative]
        if name in ("D1-swivel", "D16-fixation"):
            build.extend(("-C", "llvm-args=-fp-contract=off"))
        if expected is not None:
            invoke(work, label + " build", [*build, "-C", "overflow-checks=yes", "-o", binary])
            result = invoke(work, label, [binary, "--check"] if name in ("D24", "D44-silence") else [binary])
            output = result.stderr if name == "D24" else result.stdout
            if output.splitlines() != expected.encode().splitlines():
                raise ValueError(f"{label} unexpected result\n{output[-1024:].decode(errors='replace')}")
            emit(f"{label} differential passed")
        if name in TESTS:
            modes = ("yes",) if expected is None else ("no", "yes")
            for checks in modes:
                tag = f"{label} tests overflow-checks={checks}"
                tests = binary.with_name(name + "-tests-" + checks + binary.suffix)
                invoke(work, tag + " build", [*build, "--test", "-C", "overflow-checks=" + checks,
                                               "-o", tests])
                report = invoke(work, tag, [tests, "--color", "never", "--test-threads=1"])
                count = check_cases(name, tag, report.stdout)
                emit(f"{tag} passed {count}")


# Reuse the checked main binaries, before the build roots are released. These
# measurements compare the independently computed answers, not process times.
def cross_readers(root, parallel, emit=progress):
    def reader(name, source, *options):
        work = root / name if parallel else root
        binary = work / (name + (".exe" if os.name == "nt" else ""))
        command = [sys.executable, "-ISB", "-X", "utf8", "-X",
                   f"pycache_prefix={CACHE_PREFIX}", TOOLS / source, *options, binary]
        return invoke(work, name + " " + source, command)

    for name, source, expected, case in (
        ("D30-recollection", "test_m7_recollection.py", 14, b"test_recollection_readback"),
        ("D5-garment", "test_m7_garment.py", 6, b"test_readback"),
        ("D26-field", "test_m7_field_transport.py", 14, b"test_field_readback"),
        ("D44-silence", "test_m7_silence.py", 20, b"test_schedule_frontiers"),
        ("D14-clock", "test_m7_holds.py", 15, b"test_clock_readback"),
        ("D44-menu", "test_m7_afternoon.py", 11, b"test_menu_readback"),
        ("D16-fixation", "test_m7_fixation.py", 9, b"test_readback"),
        ("D44-bells", "test_m7_bells.py", 11, b"test_bells_readback"),
        ("D31-age", "test_m7_age_transfer.py", 3, b"test_day_seven_resident_map"),
        ("D34-bylaw", "test_m7_bylaw.py", 15, b"test_readback"),
    ):
        result = reader(name, source, "-v", "--native")
        output = result.stderr.replace(b"\r\n", b"\n")
        ran = re.findall(rb"^(test_\w+) \(.+?\) \.\.\. ok$", output, re.M)
        total = re.search(rb"\nRan (\d+) tests in [0-9.]+s\n\nOK\n?\Z", output)
        if (not total or int(total[1]) != len(ran) or len(set(ran)) != len(ran)
                or len(ran) < expected or case not in ran):
            raise ValueError(f"{name} incomplete Python readback\n{output[-1024:].decode(errors='replace')}")
        emit(f"{name} Python readback passed {len(ran)} tests")

    # These are standalone readers, independent of unittest discovery.
    for name, source, options, expected in (
        ("D14-gangway", "gangway/oracle.py", (),
         b"{'cases': 75, 'labels': 2625, 'traces': 2281, 'actor_samples': 33634}"),
        ("D14-gangway", "gangway/studio.py", ("--native",),
         b"{'requests': 853, 'orders': 6, 'native': True}"),
        ("D42-readable", "test_m7_readable.py", ("--native",),
         b"D42 matched 30 pose bands, 395 exposures and adversaries, "
         b"95 interruption profiles and 8 two-tide replays."),
    ):
        output = reader(name, source, *options).stdout.strip()
        if output != expected:
            raise ValueError(f"{name} incomplete {source} comparison\n{output[-1024:].decode(errors='replace')}")
        emit(f"{name} {source} passed {output.decode()}")


# Reuse both scalar oracles without their compiler or benchmark entry points.
# Isolate imports, sys.path changes and input generation in a bounded child.
def fixture(work, label, source, expression):
    script = "import runpy, sys\noracle = runpy.run_path(sys.argv[1])\n" + expression
    command = [sys.executable, "-ISB", "-X", "utf8", "-X", f"pycache_prefix={CACHE_PREFIX}",
               "-c", script, TOOLS / source]
    return invoke(work, label + " oracle", command, binary_output=True).stdout


def check_contact(work, contact):
    # Match the untimed replay, including the two cluster sets and extreme tail.
    trace = fixture(work, "D3", "test_m7_contact_dense.py",
                    "sys.stdout.buffer.write(oracle['native_stream'](trial=True))")
    if trace[:4] != (16).to_bytes(4, "little"):
        raise ValueError("D3 expected 16 contact cases")
    if invoke(work, "D3 contact", contact, data=trace).stdout != b"parity ok\n":
        raise ValueError("D3 contact parity was not confirmed")
    for case, bad in (("last bit", trace[:-1] + bytes([trace[-1] ^ 1])),
                      ("truncated", trace[:-1]), ("trailing", trace + b"\0")):
        result = invoke(work, "D3 " + case, contact, data=bad, expected=1)
        if result.stdout or result.stderr.strip() != b"invalid trace or replay mismatch":
            raise ValueError(f"D3 {case} missing expected rejection")
    return "D3 contact replay passed 16 cases and 3 rejections"


def check_undo(work, undo):
    payload = fixture(work, "D25", "undo/control.py",
                      "U = oracle['U']\ncases = list(oracle['tests']())\n"
                      "sys.stdout.buffer.write(U(len(cases)) + b''.join(cases) + U(0))")
    if payload[:4] != (322).to_bytes(4, "little"):
        raise ValueError("D25 expected 322 undo traces")
    result = invoke(work, "D25 undo", undo, data=payload)
    if result.stdout or not re.fullmatch(rb"322 differential traces, 3 layouts \+ compact control, "
                                         rb"owner [1-9]\d* B", result.stderr.strip()):
        raise ValueError("D25 missing complete undo comparison")
    return "D25 undo passed 322 traces across four layouts"


CXX = {"D3": ("experiments/contact_replay.cpp", check_contact),
       "D25": ("undo/control.cpp", check_undo)}


def require_cxx_sources():
    if os.name != "posix" or sys.byteorder != "little":
        raise ValueError("D3 and D25 require a little-endian POSIX host")
    # A legacy sibling.pyc can still import without sibling.py. Require the
    # scalar sources even if their old bytecode remains on disk.
    for source in ("experiments/contact.py", "test_m7_dirty_writer.py",
                   "test_m7_orchard_native.py", "test_m7_regional_ecology.py", "m7_lc5.py"):
        if not (TOOLS / source).is_file():
            raise ValueError(f"missing oracle source {source}")


def cxx_checks(work, compiler, names, emit):
    for name in names:
        source, check = CXX[name]
        out = work / name
        invoke(work, name + " build", [compiler, "-std=c++17", "-O3", "-ffp-contract=off",
                                       TOOLS / source, "-o", out])
        emit(check(work, [out]))


def cxx(work, compiler):
    require_cxx_sources()
    cxx_checks(work, compiler, CXX, progress)


ORCHARD = "D44 matched 1024 orchard cuts, 4096 forecasts and 1572867 raw growth cases."
READBACK = "Rust W15 read back 16274 rows and W9 agreed on every authored lane."


def orchard(work, compilers, names=("D44",), emit=progress):
    cxx_driver, rust_driver = compilers
    source = TOOLS / "orchard_native"
    trial = work / "D44"
    invoke(work, "D44 build", [cxx_driver, "-std=c++17", "-O3", "-ffp-contract=off",
                               "-Wall", "-Wextra", "-Werror", "-pedantic",
                               source / "orchard.cpp", "-o", trial])
    command = [sys.executable, "-ISB", "-X", "utf8", "-X", f"pycache_prefix={CACHE_PREFIX}",
               TOOLS / "test_m7_orchard_native.py", "--native", trial]
    expected = [ORCHARD]
    if rust_driver:
        reader = work / "D44-reader"
        invoke(work, "D44 reader build", [rust_driver, "--edition=2021", "-O",
                                          "-C", "overflow-checks=yes", "-D", "warnings",
                                          source / "reader.rs", "-o", reader])
        command.extend(("--reader", reader))
        expected.insert(0, READBACK)
    result = invoke(work, "D44 orchard", command)
    if result.stdout.splitlines() != [s.encode() for s in expected] or result.stderr.strip():
        raise ValueError("D44 incomplete orchard comparison")
    for line in expected:
        emit(line)


# Longest-processing-time (LPT) priority order for parallel execution so the
# slowest multi-mode Rust/C++ builds launch at t=0 while output stays in serial order.
_LPT_WEIGHT = {
    "D44": 11, "D15": 10, "D33": 9, "D3": 8, "D44-stock": 7, "D24": 6,
    "D25": 5, "D28": 4, "D21": 3, "D19": 2, "D33-shade": 1,
    "D1-swivel": 16,
    "D24-alarms": 9,
    "D27-expiry": 10,
    "D27-recall": 10,
    "D31-age": 14,
    "D33-watch": 5,
    "D38-gait": 15,
    "D14-gangway": 14,
    "D34-bylaw": 12,
    "D42-readable": 13,
    "D5-garment": 12,
    "D26-field": 13,
    "D44-silence": 12,
    "D14-clock": 11,
    "D44-menu": 13,
    "D30-recollection": 2,
    "D16-fixation": 13,
    "D44-bells": 13,
}


def run_controls(work, args):
    if args.jobs == 1:
        if args.rustc:
            rust(work, args.rustc)
        if args.cxx:
            cxx(work, args.cxx)
            orchard(work, (args.cxx, args.rustc))
        return 0

    from concurrent.futures import ThreadPoolExecutor
    if args.cxx:
        require_cxx_sources()
    # Keep every build, replay and test mode of one control on one worker.
    # Submit heaviest controls first (LPT) while reporting progress and errors
    # in deterministic serial order before the temporary tree is removed.
    status = 0
    tasks = []
    groups = [(args.rustc, rust, RUST), (args.cxx, cxx_checks, CXX)]
    if args.cxx:
        groups.append(((args.cxx, args.rustc), orchard, ("D44",)))
    for compiler, run, names in groups:
        if not compiler:
            continue
        for name in names:
            directory = work / name
            directory.mkdir()
            tasks.append((name, directory, compiler, run, []))

    submit_order = sorted(range(len(tasks)), key=lambda i: -_LPT_WEIGHT.get(tasks[i][0], 0))
    futures = [None] * len(tasks)
    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        for i in submit_order:
            name, directory, compiler, run, lines = tasks[i]
            futures[i] = pool.submit(run, directory, compiler, (name,), lines.append)
        for i, future in enumerate(futures):
            lines = tasks[i][4]
            error = future.exception()
            for line in lines:
                progress(line)
            if error is not None:
                if not isinstance(error, (ValueError, OSError)):
                    raise error
                print(f"Native check failed. {error}", file=sys.stderr)
                status = 1
    return status


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--rustc", type=executable, metavar="PATH")
    parser.add_argument("--cxx", type=executable, metavar="PATH")
    parser.add_argument("--cross", action="store_true",
                        help="check D14, D31, D34 and D42 against Python using the same --rustc builds")
    parser.add_argument("--jobs", type=int, default=1, choices=range(1, 9), metavar="N",
                        help="run independent native controls in 1–8 workers (default 1)")
    args = parser.parse_args(argv)
    if not (args.rustc or args.cxx):
        parser.error("supply --rustc PATH, --cxx PATH or both")
    if args.cross and not args.rustc:
        parser.error("--cross requires --rustc PATH")
    try:
        with tempfile.TemporaryDirectory(prefix="m7-native-") as directory:
            status = run_controls(Path(directory), args)
            if args.cross and not status:
                cross_readers(Path(directory), args.jobs > 1)
            return status
    except (ValueError, OSError) as exc:
        print(f"Native check failed. {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
