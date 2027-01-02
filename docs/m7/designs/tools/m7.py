#!/usr/bin/env python3
"""Build, audit, and publish the Sapphire M7 delivery graph (Python 3.9+, stdlib only).

designs/m7-plan.md owns package briefs, completion criteria, verification,
baseline effort and direct prerequisites.
designs/m7-acceptance.md owns spikes, scenarios (including owners and delayed
starts), global invariants and milestone exits. This module owns early-interface
part edges, shared-file landing sequences and rerun and review links.
tools/integration/progress.tsv owns what has begun and how much of it is left, and order.tsv what one builder does next.
It publishes the M7 schedule, implementation register and manifest.
"""
import argparse
from collections import Counter, defaultdict
from copy import deepcopy
from graphlib import CycleError, TopologicalSorter
import json
import os
from pathlib import Path
import re
import subprocess
import sys

if __package__:
    from . import m7_integration, m7_progress, m7_qualification
    from .check_links import prose_lines, split_table_cells, table_errors, without_code
else:
    if __name__ == "__main__" and sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_integration
    import m7_progress
    import m7_qualification
    from check_links import prose_lines, split_table_cells, table_errors, without_code

D = Path(__file__).resolve().parents[1]
SUBSYSTEMS = D / "subsystems"
# What has begun, and which package writes which version of M6's formats. The second is the engine's: a kit without
# the engine around it can't compare the two.
PROGRESS = D / "tools/integration/progress.tsv"
ORDER = D / "tools/integration/order.tsv"
CONTRACT = D.parents[2] / "xtask/m6_0_3_0_contract.lock"
M6 = "bed1a153d8de9b81fabaffc868fb7fb60684687b"


def host_api_versions(path=Path(__file__).resolve().parent / "luau_api_idl.toml"):
    """Read the current host API version and its older v5 minors down to v5.2 from the IDL.

    The file also names older versions further down, so take the first line-anchored
    value. Python 3.9 has no tomllib.
    """
    text = path.read_text(encoding="utf-8")
    match = re.search(r'^api_version = "(\d+)\.(\d+)"$', text, re.M)
    if not match:
        raise SystemExit(f"{path.name} has no api_version")
    major, minor = map(int, match.groups())
    older = [f"{major}.{n}" for n in range(minor - 1, 1, -1)]
    if not older:
        raise SystemExit(f"{path.name} names no compatible version older than {major}.{minor}")
    missing = [v for v in older if f"\ncompat_v{v.replace('.', '_')} = true\n" not in text]
    if missing:
        raise SystemExit(f"{path.name} has no compatibility flag for {', '.join(missing)}")
    return f"{major}.{minor}", older


HOST_API, _OLDER = host_api_versions()
HOST_API_COMPAT = [f"SapphireHostApi v{v}" for v in _OLDER] + [f"WorldHostAbi v{_OLDER[-1]}"]


def design_path(name):
    """Resolve a subsystem design file under designs/subsystems/<pillar>/."""
    hits = sorted(SUBSYSTEMS.rglob(name))
    require(len(hits) == 1, f"Expected unique design {name}, found {len(hits)}")
    return hits[0]
PHASES = "A B1 B2 C D E F G I J K L M N O P Q R S H".split()
CORE_PHASES = set("A B1 B2 C D E F G I J K L M N O P H".split())
EXPANSION_PHASES = set("Q R S".split())
TRACKS = "D I Q R L O M AN FM WL BI AK VX AI UX ED CG CC SO WS WK FD OB BS PL PR IM MD GK SL GP SC CB BT NV CR HI NW ST IS PX LC".split()

# Early interface parts remain included in their parent package's baseline days.
PARTS = {
    "R3.mobile": ("A", "R0 D5 I5 I7", "Whether a Mobile-High phone can have one response, behind a dev flag. Without one a blow on a held pair is the hit as it is now, with the hands kept on. The springs follow with R3"),
    "I20.capture": ("A", "D0 I0 I5 D6 R3.mobile", "A bench scene with groups of four and six, whose counts a test holds. The profile schema, timer scopes, raw capture and sapphire_bench importer follow with I20"),
    "Q7.first_pair": ("A", "Q5", "Two who dance: the first clips made for two, their hold and timeline, and the test that every shipped scene closes its holds"),
    "L22.base": ("B1", "L4", "Prefix allocation, pinned output spans and motion history"),
    "L22.bands": ("B1", "L22.base L16", "Band-aware order and final-view placement"),
    "L37.packet": ("B1", "I2 L8", "Neutral typed contact packet in scene.rs and FramePacket before O17"),
    "D7.interface": ("B1", "D6", "Common native shape and ownership declarations for props and vehicles"),
    "ED3.schema": ("B1", "D0", "SapphireBlob v1 version, bounds, compatibility, alignment, validation and cache keys. Adopt D0 Kind and SRDL reservations, declare the SPBP v2.1 layout and LiveLink v11 debug framing, then recook the loose A fixtures."),
    "L11.skeleton_v2": ("B1", "L0", "L2 Skeleton::VERSION +1 header and Stretch slot reservation decoupling I19 from L11/L13"),
    "L17.axis_schema": ("B1", "L15 L3", "L2 GarmentState axis and band-offset descriptor schema decoupling L21 from L17"),
    "L38.reaction_schema": ("B1", "I2 O3", "L2 ReactionProfile micro-acting presets (O4) in sapphire_assets decoupling AK3 from L38"),
    "O2.face_vocab": ("B1", "O0", "L2 64-target / 8-class / 7-region facial key-name table in sapphire_look decoupling O10 Timeline from O2 blendshapes"),
    "Q21.audio_profile": ("B1", "D6", "L2 PhysicsAudioProfile and impact-surface tag schema decoupling UX5 and WL9 from Q21"),
    "R12.cloth_schema": ("B2", "R11 L3", "L2 ClothProxy constraint and seam-binding schema decoupling R13 and R14 from R12"),
    "M3.vehicle": ("C", "D7.interface D3", "Vehicle bridge declaration in the shared native target"),
    "M2.colliders": ("C", "M3.vehicle M1", "Collider bridge declaration for streamed shapes"),
    "M2.spcol_schema": ("C", "M0 ED3.schema", "L2 .spcol primitive collider records in sapphire_colliders decoupling Jolt-free AI1 from M2b"),
    "M5.traffic_pods": ("C", "M0 D3", "L2 SupportFrame, TrafficRingHandle and SweptTrafficBin PODs in sapphire_pod_world decoupling WL2, WL12 and WS2 from M5"),
    "M9.changeset": ("C", "M0 ED3.schema", "L2 5+1-channel WorldChangeSet and rubble footprint PODs decoupling AI2 from M9b"),
    "M12.water_query": ("C", "M0 D3", "L2 WaterSurfaceQuery and sample_ocean_height trait in sapphire_look/sapphire_pod_world decoupling BI1 from M12"),
    "AN2.ink_param": ("D", "AN0", "Neutral FOV-stable outline parameter struct and surface-ID binding contract decoupling WL0 from O7/AN2"),
    "AN3.cadence_schema": ("D", "AN0", "L2 PoseCadence (On1s/On2s/On3s/DynamicAction) quantizer POD in sapphire_render_types decoupling 2D UX2 from AN3 3D skinning"),
    "AN4.post_contract": ("D", "AN0", "L2 AnimeFilmPostParams, Step 17D 2-MRT and BI5<->AN4b T0 RenderGraph slot contract in sapphire_render_types decoupling BI5 and UX1 from AN4/AN5"),
    "FM4.delivery_manifest": ("D", "FM0", "L2 offline cinema delivery, stem and shared DSP routing schema. FM5 lands the shared DSP in D for UX5 integration in K."),
    "WL2.crowd_flow_api": ("E", "WL0 M9.changeset", "L2 CrowdHydrateMirror, CrowdPromoteCommand and TrafficCongestionSample PODs in sapphire_pod_world decoupling WS1, WS2 and IM3 from WL2"),
    "WL3.smart_slot": ("E", "WL0", "L2 SmartObjectSlot POD descriptors decoupling Layer 4 CG1 AffordanceRegistry from Layer 5 WL3"),
    "WL4.grid_schema": ("E", "WL0 M1 ED3.schema", "L2 city cell grid and lot-anchor descriptor schema decoupling WL5, WL6, WL12 and BI8 from WL4"),
    "WL8.clipmap_schema": ("E", "WL0", "L2 WORLD_INTERACT_CLIPMAP and ToroidalGrid2D splat descriptor in sapphire_render_types decoupling BI1 from WL8"),
    "WL12.schema": ("E", "WL0 ED3.schema", "L2 InteriorVolume, TerrainCutout and PortalQuad PODs decoupling BI4, BI8, AI1, AI2, AI5 and CG1 from WL4/WL6/WL12"),
    "WL13.attenuation": ("E", "WL12.schema", "L2 PortalAttenuation::compute() deterministic audio/AI occlusion kernel decoupling AI5 from WL13"),
    "BI4.terrain_schema": ("F", "BI0 WL12.schema", "L2 terrain height and splat clipmap descriptor schema decoupling BI3, BI7, BI8, UX8 and BS0 from BI4"),
    "BI8.schema": ("F", "BI0 ED3.schema", "L2 WorldRecipe splines, road and venue keys for AI1, WS1 and WS3. WS1 remains the sole .wtopo writer."),
    "BI6.sim_weather": ("F", "BI0 WL12.schema", "L2 SimWeatherState, S3 crossing and weather-closure traits in sapphire_pod_world decoupling L3 AI5, L3 WS2 and L4 CG4 from BI6"),
    "AK3.blend_api": ("G", "AK0", "L2 pose-blend graph and facial-channel tag interface decoupling AK5 and ST0 from AK3"),
    "AK4.prosody_schema": ("G", "AK0", "L2 ProsodyTrack and VisemeLineGeneration keys in sapphire_pod_stage decoupling Layer 2 UX6 and NV3 from Layer 3 AK4"),
    "VX1.shader_slots": ("I", "VX0", "L2 stylized VFX uber-shader slot and material-binding table decoupling VX3 and VX4 from VX1"),
    "AI1.snav_v4_schema": ("J", "AI0 ED3.schema WL12.schema M2.spcol_schema", "L2 compact .snav v5 u8x4 nav-tile header and adjacency schema decoupling AI2 and AI4 from AI1 (v4 in the dependency ID is historical)"),
    "AI3.blackboard_schema": ("J", "AI0", "L2 tactical blackboard and squad-intent key schema decoupling AI4 and CG2 from AI3"),
    "AI5.sensory_types": ("J", "AI0", "L2 FlavorProfile, ScentTag, VocalBand and SensoryFrameInput PODs decoupling CG1 and SO1 from AI5"),
    "UX3.text_schema": ("K", "UX0", "L2 kinetic text layout, SDF glyph metrics and .sloc v3.1 string-key schema decoupling UX6 from UX3"),
    "ED1.prefab_schema": ("L", "ED0 ED3.schema", "L2 prefab archetype and World Partition actor-header schema decoupling ED3, CC4 and ST0 from ED1"),
    "ED2.spline_schema": ("L", "ED0 ED1 BI4.terrain_schema BI8.schema", "L2 RoadSplineRecord Bezier/Catmull-Rom export schema (ED2b) in sapphire_assets_rt after the ED1 split, decoupling HI8 from ED2"),
    "ED6.platform_trait": ("L", "ED0", "L2 zero-console PlatformServices v2 trait and capability contract decoupling SC2 and NW0 from ED6"),
    "CG1.affordance_schema": ("M", "CG0 WL12.schema WL3.smart_slot AI5.sensory_types", "L2 AffordanceRegistry and utility-tag POD schema decoupling CG2 and CG5 from CG1"),
    "CG2.keys": ("M", "CG0", "Persistent social IDs, generations, memory handles and read interfaces"),
    "CG4.director_hook": ("M", "CG0", "L2 narrative director event and beat-budget hook schema decoupling CG5 from CG4"),
    "CG5.proposal": ("M", "CG0 CG2.keys", "L2 sleep-reflection proposal POD decoupling SO2 from CG4/CG5"),
    "CG6.policy_schema": ("M", "CG0 AI5.sensory_types", "L2 ObservationVector and PolicyActionCommand PODs in sapphire_pod_world decoupling SC1 from CG6"),
    "CC1.save_tlv": ("N", "CC0 ED3.schema", "L2 upfront 10-section Save::VERSION 3+ (SPSL v2) TLV framing and chunk-0 digest schema decoupling SO, WS and WK0.contracts from CC1"),
    "CC2.appearance_schema": ("N", "CC0", "L2 AppearanceDescriptor, ScentProfile and armor-layer rating POD in sapphire_pod_society decoupling PL3, CB3 and SO4 from CC2"),
    "CC3.body_rev_schema": ("N", "CC0 I2", "L2 BodyRevision and silhouette-change descriptor schema decoupling SO6 from CC3/L18/L20"),
    "SO3.intent_schema": ("O", "SO0 CG2.keys", "L2 social intent, relationship-delta and life-state event POD schema decoupling SO4–SO6, WS1–WS2, SL1 and OB2 from SO3"),
    "SO6.legality_schema": ("O", "SO0 CC1.save_tlv SO3.intent_schema", "L2 birth_minute_off, FounderCert and borrowed AgeEpochTableView<'a> in sapphire_pod_society. Declare opaque VerifiedAdultId and ConsentToken interfaces. Only the serial authority may mint live proofs. Never persist them."),
    "WS1.wtopo_schema": ("P", "WS0 BI8.schema WL12.schema CC1.save_tlv", "L2 .wtopo CSR district, venue and route topology schema decoupling WS2, WK0.contracts, NW0, PR3, SC1 and ST0 from WS1; world_base.swb schema 1, seek table, checked reader and fixture writer"),
    "WK0.contracts": ("Q", "D0 D3 ED3.schema FM4.delivery_manifest UX0 CG0 SO0 WS0 CC1.save_tlv WS1.wtopo_schema SO6.legality_schema", "L2 sapphire_sim_profile / sapphire_pod_* contracts, WorldSimGovernor v3 ABI and 25-slice Local Pool 5 partition. Reuse the D3 bit grid, SO6 age view, CC1 framing, FM4 routing and ED3.schema reservations for SPBP, Kinds 64..=82 / 83..=98 and SRDL. WK0 integrates the FM5 DSP, ED3 boot pack and WS1 save."),
    "ED7.causal_trace_api": ("Q", "ED0 WK0.contracts", "L2 ScriptCausalOrigin and CausalTraceSink dev seam in sapphire_pod_world decoupling IM3 and PX6 from ED7"),
    "GK0.schema": ("Q", "WK0.contracts SL0 GP0", "6 orthogonal Layer-B DomainPack RON/JSON schemas (Axes 1-6 incl. SL/GP) & Stage-3 validator contract (>= 18, MAX_ORGANS_PER_POLITY = 32, baked_spouse_id)"),
    "FD1.field_view": ("Q", "FD0", "L2 sparse ambient field cell-view and sampling trait decoupling FD2, FD3 and BS1 from FD1"),
    "IM1.presence_schema": ("Q", "IM0", "L2 WorldTruthGuard and BackchannelStance POD contract in sapphire_pod_world decoupling SL1 and SC2 from IM1"),
    "IM2.discourse_schema": ("Q", "IM0 CG4.director_hook", "L2 .sdisc/.sstory DiscourseTrigger, ToneVector and StoryletTag PODs in sapphire_pod_world decoupling SL1, SL4–SL6 and GP5 from IM2/IM3"),
    "IM5.morph_schema": ("Q", "IM0 WK0.contracts", "L2 MorphologyId and adult_maturity_years records in sapphire_pod_society for GP1. Use the borrowed SO6 AgeEpochTableView<'a> over IM5 epoch storage."),
    "OB1.container_api": ("Q", "OB0", "L2 physicalized object slot, container and item-handle trait decoupling OB2–OB5 from OB1"),
    "UX9.lens_schema": ("Q", "WK0.contracts UX0 OB0", "L2 diegetic lens, radial wheel and inspection-overlay schema decoupling PR2 and SC2 from UX9"),
    "SL2.tenure_schema": ("Q", "SL0 OB0", "L2 TenureRecord, ObligationLedger, AccessZonePolicy, EquityAndCollateralLink & AnchoredFixtureRef PODs"),
    "BS2.volume_handle": ("R", "BS0", "L2 SdfBrick8 narrow-band volume handle and octant-dirty ABI decoupling BS3, NW1 and SC3 from BS2"),
    "IM4.celestial_schema": ("R", "IM0 BI6.sim_weather", "L2 CelestialLightState and multi-sun/moon irradiance POD in sapphire_pod_world decoupling HI1 and HI4 from IM4"),
    "NW4.migration_schema": ("R", "NW0 CC1.save_tlv", "L2 Save::VERSION 3+ SymbolRemapTable and upcaster manifest header in sapphire_blob decoupling NW5 and PX6 from NW4"),
    "SL6.companion_schema": ("R", "SL0", "L2 DomesticCompanionRecord and bonding-slot POD schema decoupling CR2 from SL6"),
    "GP2.schema": ("R", "GP0", "L2 SubordinationEdge, ArmyCohortReadView, DistrictOwnershipFlipCmd, CampaignShockEvent, WarSupplyDeficit & MilitaryDeploymentOrder PODs"),
    "FD5.sensor_schema": ("R", "FD0", "L2 SensorWitnessNode FactId (H8) & SensorAlertEvent PODs upholding zero L3-to-L3 peer imports"),
    "SL4.civic_schema": ("R", "SL0 GP0", "L2 LegalCaseDocket, CustodyCommand, BorderCheckpointRule and CredentialTag PODs decoupling GP3–GP5 from SL4"),
    "SL5.manifest_schema": ("R", "SL0 OB0", "L2 WorkAndDocumentManifest, ConditionExemptView and PublicPersona ID PODs decoupling GP3–GP5 from SL5"),
    "SC3.idl": ("R", "SC0 FD0 OB0 BS0 PL0 PR0 IM0 SL0 GP0 CB0 NV0 NW0 IS0", f"WorldHostAbi v{HOST_API} / SapphireHostApi v{HOST_API} (compat {' / '.join(HOST_API_COMPAT)}; 32 --@sim and 24 --@stage slots, 29 Wasm-parity and 21 presentation runtime domains, luau_api_idl.toml, sapphire_script_abi) decoupling MD1 wasmi 2.0.6, NW1, SC7 and SC8 from SC3 Luau bindings"),
    "BS3.schema": ("S", "BS0 WL12.schema", "L2 RealmDescriptor, u16 multi-realm graph and DynamicPortalPool ABI decoupling MD3 and SC4 from BS3"),
    "L33.stet_schema": ("H", "L32 ED3.schema", "L2 .stet tetrahedral BCC mesh header and rest-metric buffer schema decoupling GPU AVBD solver L34 from offline cooker L33"),
}

# Additional fixtures exercised inside another scenario. Use only the source
# clauses available at the named checkpoint (e.g. S19 has later R/S extensions).
RERUNS = {
    "S13": {"B2": ["S16"]},
    "S14": {"B2": ["S3", "S12"]},
    "S16": {p: [f"S{i}" for i in range(1, 8)] for p in ("B1", "B2")},
    "S20": {"C": ["S18", "S19"], "E": ["S27"], "F": ["S28"]},
    "S22": {"G": ["S9"]},
    "S24": {"H": ["S21"]},
    "S25": {"E": ["S15", "S22"]},
    "S28": {p: ["S12", "S27"] for p in ("F", "R")},
    "S31": {"G": ["S5", "S13", "S16", "S24"], "J": ["S24"]},
    "S37": {p: ["S36"] for p in ("L", "Q", "R")},
    "S38": {"L": ["S16"]},
    "S43": {"N": ["S16", "S22"]},
    "S47": {"P": ["S41"]},
    "S70": {"S": ["S10"]},
    "S73": {"S": ["S72"]},
    "S77": {"S": ["S75", "S76"]},
    "S78": {"S": ["S91"]},
    "S79": {"R": ["S25"]},
    "S80": {"R": ["S22", "S25"]},
    "S81": {"S": ["S80", "S82"]},
    "S82": {"R": ["S48", "S49", "S50"]},
    "S84": {"S": ["S62", "S72", "S85"]},
    "S85": {"S": ["S46"]},
    "S86": {"R": ["S47"]},
    "S88": {"R": ["S67"]},
    "S90": {"S": ["S86"]},
    "S93": {"S": ["S91", "S92"]},
    "S100": {"S": ["S94", "S95", "S96", "S97", "S98", "S99"]},
    "S108": {p: [f"S{i}" for i in (*range(101, 108), *range(109, 117))] for p in ("S", "final")},
    "S121": {"R": ["S5"]},
    "S122": {p: ["S78"] for p in ("R", "S")},
    "S125": {p: [f"S{i}" for i in range(117, 125)] for p in ("S", "final")},
}

# A review of existing evidence does not itself order another scenario run.
# For Exit 30 the N fixture is executed within S43, not as a new S16 run.
EXIT_REVIEWS = {"11": {"final": ["S22"]}, "30": {"N": ["S16"]}}


# These inputs gate the end of an existing package, leaving its private start
# and budget intact. The rerun is evidence collected at that merge.
FINISH_JOINS = {
    "D3": dict(requires=["ED12", "ED13", "ED14"], reserved_half_days=1, rerun="D1",
               scope="all five integrated game links, including shipping code paths, with I11's checks before A.receipt"),
}

# This receipt orders starts without creating code dependencies between
# independent campaign streams. Check both sides against the live register.
CAMPAIGN_RECEIPT = dict(checkpoint="S107.Q", requires=["LC0", "ED7", "GK0"],
                        consumers=[f"LC{i}" for i in range(1, 18)])


def campaign_receipt_text(receipt, before):
    inputs = receipt["requires"]
    owners = ", ".join(inputs[:-1]) + " and " + inputs[-1]
    return f"Before {before}, confirm {receipt['checkpoint']} from {owners} together."


def completion_dependencies(edges):
    """Include finish-only inputs for cycle checks and requalification, never dispatch."""
    result = edges.copy()
    for target, join in FINISH_JOINS.items():
        result[target] = edges[target].union(join["requires"])
    return result


def finish_join_text(target, join=None):
    if join is None:
        join = FINISH_JOINS[target]
    inputs = join["requires"]
    owners = ", ".join(inputs[:-1]) + " and " + inputs[-1] if len(inputs) > 1 else inputs[0]
    ticks = join["reserved_half_days"]
    window = "final half-day" if ticks == 1 else f"final {ticks / 2:g} days"
    return (f"Use {target}’s {window} for the merge after {owners} pass on the same build. "
            f"Rerun {join['rerun']} on {join['scope']}.")


LANDINGS = {
    "scene.rs": ["L37.packet", "O17"],
    "FramePacket": ["L37.packet", "O17"],
    "native bridge": ["D7.interface", "M3.vehicle", "M2.colliders"],
    "Timeline": ["Q1", "O10", "Q8", "FM1"],
    "Mesh": ["L1", "L7"],
    "Skeleton": ["L11.skeleton_v2", "L11", "L13"],
    "tagged Save": ["CC1.save_tlv", "WS1", "WK0", "NW4"],
    "wardrobe order": ["L22.base", "L22.bands", "L22"],
}

# Half-days that an early interface takes from its parent's price. Every other one takes one.
PART_TICKS = {"R3.mobile": 1, "I20.capture": 1, "Q7.first_pair": 3}

# Half of a package can wait for what the other half doesn't need. An edge would hold up both, so the
# schedule says it until the package has begun, and `after` in progress.tsv from then on.
HALF_WAITS = {"I10": {"I9": "the seats that its sitting half needs"}}

# Validate required handoffs without injecting hidden scheduling edges.
# Parent integration and shared-file sequences are checked separately.
HANDOFF_CONSUMERS = {
    "R3.mobile": "I20.capture",
    "Q7.first_pair": "I11",
    "I20.capture": "I11",
    "D3": "WK0.contracts",
    "ED3.schema": "AI1 UX6 WK0.contracts",
    "L11.skeleton_v2": "I19",
    "L17.axis_schema": "L21",
    "L37.packet": "O12",
    "L38.reaction_schema": "AK3",
    "O2.face_vocab": "O10",
    "Q21.audio_profile": "FM5 UX5 WL9",
    "R12.cloth_schema": "R13 R14",
    "M2.spcol_schema": "AI1 M3",
    "M5.traffic_pods": "WL2 WL12 WS2",
    "M9.changeset": "AI2 FD0",
    "M12.water_query": "BI1",
    "AN2.ink_param": "WL0",
    "AN3.cadence_schema": "UX2",
    "AN4.post_contract": "BI5 UX1",
    "FM4.delivery_manifest": "FM5 UX5 WK0.contracts",
    "WL2.crowd_flow_api": "WS1 WS2 IM3",
    "WL3.smart_slot": "CG1",
    "WL4.grid_schema": "WL5 WL6 WL12 BI8",
    "WL8.clipmap_schema": "BI1",
    "WL12.schema": "BI4 BI8 AI1 AI2 AI5 CG1",
    "WL13.attenuation": "AI5 UX5",
    "BI4.terrain_schema": "BI3 BI7 BI8 UX8 BS0",
    "BI8.schema": "AI1 WS1 WS3",
    "BI6.sim_weather": "AI5 CG4 WS2",
    "AK3.blend_api": "AK5 ST0",
    "AK4.prosody_schema": "UX6 NV3",
    "VX1.shader_slots": "VX3 VX4",
    "AI1.snav_v4_schema": "AI2 AI4",
    "AI3.blackboard_schema": "AI4 CG2",
    "AI5.sensory_types": "CG1 SO1",
    "UX3.text_schema": "UX6",
    "ED1.prefab_schema": "ED3 CC4 ST0",
    "ED2.spline_schema": "HI8",
    "ED6.platform_trait": "SC2 NW0",
    "CG1.affordance_schema": "CG2 CG5",
    "CG2.keys": "SO0 SO1 SO2",
    "CG4.director_hook": "CG5",
    "CG5.proposal": "SO2",
    "CG6.policy_schema": "SC1",
    "CC1.save_tlv": "WS1 WK0.contracts",
    "CC2.appearance_schema": "PL3 CB3 SO4",
    "CC3.body_rev_schema": "SO6",
    "SO3.intent_schema": "SO4 SO5 SO6 WS1 WS2 SL1 OB2",
    "SO6.legality_schema": "WS1 SC1 PL2 WK0.contracts",
    "WS1.wtopo_schema": "WS2 WK0.contracts",
    "WK0.contracts": "GK0.schema FD0 SC0 SC3 MD1 IM5.morph_schema",
    "ED7.causal_trace_api": "IM3 PX6",
    "GK0.schema": "MD2",
    "FD1.field_view": "FD2 FD3 BS1",
    "IM1.presence_schema": "SL1 SC2",
    "IM2.discourse_schema": "SL1 SL4 SL5 SL6 GP5",
    "IM5.morph_schema": "GP1",
    "OB1.container_api": "OB2 OB3 OB4 OB5",
    "UX9.lens_schema": "PR2 SC2",
    "SL2.tenure_schema": "SL3 SL4 SL5 SL6 GP3 GP4",
    "BS2.volume_handle": "BS3 NW1 SC3",
    "IM4.celestial_schema": "HI1 HI4",
    "NW4.migration_schema": "NW5 PX6",
    "SL6.companion_schema": "CR2",
    "GP2.schema": "GP3 GP4 GP5",
    "FD5.sensor_schema": "GP5",
    "SL4.civic_schema": "GP3 GP4 GP5",
    "SL5.manifest_schema": "GP3 GP4 GP5",
    "SC3.idl": "NW1 MD0 MD1",
    "BS3.schema": "NW1 MD3 SC4",
    "L33.stet_schema": "L34",
    "GK0": "MD4 SC5 SL7",
    "SL2": "SL7 SC4",
    "GP2": "GP6 SC4",
    "FD5": "GP6 SC4",
    "L33": "L35",
    "FM5": "UX5 WK0",
    "ED3": "WK0",
    "CB0": "SC3.idl",
    "NV0": "SC3.idl",
    "NW0": "SC3.idl",
    "IS0": "SC3.idl",
    "WK0": "IM1 UX11 OB5 PR2",
    "UX11": "OB5",
    "SO6": "PR2",
    "Q22": "PR2",
    "OB1": "IM1",
    "WL2": "IM1",
    "ED7": "SC4",
    "L15": "I20",
    "R11": "I20",
}

# Live checks include a build of each provider. Fixture-only dependencies
# stay separate, even if their parent is also a required integration.
INTEGRATION_INPUTS = {
    "LC0": "GK0.schema WK0.contracts ED7.causal_trace_api FD0 IM0 NV0",
    "LC1": "LC0 SL7 GP6 PL5 IM6 OB6 WS4 SO7 UX11 PX3",
    "LC2": "LC0 FD5 IS1 IS3 IS4 IS5 IS7 BS4 GP3 PR2 PL4 OB4 SL5",
    "LC3": "LC0 BI9 AI2 WS2 SO1 OB6 BS1 PL3 UX10 PX4 NV2 IS4",
    "LC4": "LC0 SO7 PR3 SL1 SL3 SL6 WS4 IM4 IM3 NV1 NV2 NV4 CG2",
    "LC5": "LC0 BS6 CR0 WS2 BI7 OB4 PL1 IM4 FD1 SL3",
    "LC6": "LC0 IM6 NV2 SL3 SL5 OB5 SO7 PX4 PL1 WS4",
    "LC7": "LC0 ED7 ST3 GK0.schema ED3 SC2 NV2",
    "LC8": "LC0 GK0 ED7 WS4 OB2 SL0 GP0 PR3 BI9 IM2 NV0",
    "LC10": "LC0 SL6 SO7 WS4 PR2 IM2 PX4 UX11 NW4 ED3",
    "LC11": "LC0 WS4 WL2 SO7 SL1 SL2 SL3 CG2 OB1 IM4",
    "LC12": "LC0 SO7 SL1 NV1 NV4 IM2 CG2 UX11",
    "LC13": "LC0 SL3 SL6 OB2 PR1 IM3 PX1 NV2 SL5",
    "LC14": "LC0 BI9 BI6 AI2 WS2 WL9 UX10 PX2 BS1",
    "LC15": "LC0 BS6 FD1 WS2 PL4 IM4 BI7 OB4 CR0",
    "LC16": "LC0 GP6 PL5 SL7 WS4 OB4 IM4 BI9",
    "LC17": "LC0 ED7 ST3 NV2 UX11 ST8 GK0 SO7",
    "LC9": "LC0 LC1 LC2 LC3 LC4 LC5 LC6 LC7 LC8 LC10 LC11 LC12 LC13 LC14 LC15 LC16 LC17 MD4 BS3 NW1 NW2 NW4 NW5 IS8 SC5 ST6 ST7 PX6 NV5 CB6 HI6 AK18",
    "AK12": "AK10 SO7 BI4 CC5 WL12",
    "AK13": "AK10 M8 I3 I4 I18 WL12",
    "AK14": "ST4 ST5 AK10 AK15 FM6 ED7",
    "AK15": "AK10 NV3 AI5 O2 O12 Q21",
    "AK16": "AK12 AK13 CB3 PX1 R3 D4",
    "AK17": "AK12 CR1 PX2 BS4 BS5",
    "AK18": "AK10 LC17 SO7 WL2",
    "AK19": "AK10 I20 Q4 L6 ED7 NW2",
    "AK20": "AK12 AK13 AK14 AK15 AK16 AK17 AK18 AK19 CR2 NV5 CB6 NW1 HI6",
    "I18": "D5",
    "I19": "I18",
    "L22": "L6",
    "L18": "L22.bands",
    "O15": "L6 L22.bands",
    "VX2": "FM1",
    "FD4": "M2 VX2",
    "CG3": "WL2.crowd_flow_api",
    "ST5": "CC3",
    "ST7": "ST1",
    "CC2": "L17 L19 L22",
    "D4": "D3 ED12 ED13 ED14",
    "D5": "ED12 ED13 ED14",
    "UX8": "CG4 BI3",
    "BI9": "ED3.schema",
    "BS4": "CR0 M5",
    "BS5": "CR0",
    "CB1": "M2 BI6.sim_weather FD2 FD3",
    "CB2": "UX5",
    "CB4": "UX1",
    "SL3": "CG1 OB4 FD1",
    "NV5": "ST8",
    "MD4": "GP6",
    "D7": "L12",
    "PR4": "FD1",
    "BT1": "IS4",
    "FD5": "FD1 FD4 PL3",
    "BI10": "WL11 FM8 D10",
    "AI6": "BI9",
    "CC3": "L31",
    "SO7": "WL13",
    "WS4": "BI9",
    "OB6": "WL11",
    "PR5": "SL4",
    "SL7": "PR2",
    "GP6": "BT1",
    "CB5": "SL5",
    "CR5": "IS3",
    "ST3": "NV3",
    "ST8": "ED2 HI2 PX1",
    "PX2": "SC2",
    "PX4": "SC2 NW2 WL12",
    "HI3": "HI2",
    "HI8": "AI1 WK0",
    "IM3": "ED7.causal_trace_api",
    "MD2": "L38 UX6 SO6 IM5 IM1",
    "SC5": "ST8 PX2 PX3 PX4 PX5 AK7 M12 O11 O13 BT3 HI1 SO3 SO4 GP6 CR2",
}

# Historical expectations only. As-built markers in the M6 plan are not release evidence.
M6_IDS = set(
    "A1 A4 A5 A6 A7 A8 A9 A10 A11 A12 A13 A20 A21 A22 A23 A24 B6 C1 C3 C9 F4 G1b "
    "N0 N9 N14 P1 P2 P3 T1 T16a T17a T17b T18 U1 U2 U8 U9 U12 U13 U14 "
    "W9 W10 W12b W19 Y2 Y3".split()
)
M6_PENDING_GATES = frozenset({"W10", "N14"})
# Preserve the historical markers. A later failed qualification can block even
# a completed input. Route a subpart (A5c) through its actual parent (A5).
M6_DEVELOPMENT_HOLDS = {
    "A5": "A5c must pass every_frozen_graph_plays_what_version_1_played in dev and release "
          "on the same tag with all seven original digest pairs.",
}
# Development rows used by specific controls or migrations outside the
# historical 46-input register. Keep the upstream table's actual row IDs.
# These are review routes. They create no fictitious M7 prerequisites.
M6_SUPPORT = {
    "A15": ("ST2", "Check clearance for mantle and vault against the vertical warp."),
    "G3": ("AN6 BI3", "Retain canopy normals across baked tree levels and shadow proxies. Proxies cast only into cascades that begin at `proxy_distance` (20 m) or farther. Near cascades and spot tiles keep the leaf cards."),
    "G4b": ("L1 VX4 BI3 BI4 AN6 WL8", "Preserve palette names, ordered mesh slots, grass root tint and the embedded block ABI across recooks."),
    "G6": ("AN6 BI3", "Review the G6a generator and leaf bake before each foliage recook."),
    "H1a": ("M12.water_query M12 BI1", "Match the CPU and GPU planar waves before adding ocean bands."),
    "H6": ("WL8 BI1", "Keep rain on water separate from contact splats."),
    "H6b": ("WL8 M12 BI1 BI5 BI6", "Keep wading and water-entry effects separate from the storm. Keep rain and snow ending at the water surface (`precipitation_water`, group 2 binding 12, `PRECIPITATION_WATER`) and the height fog's constant density below its base."),
    "N7": ("VX0 VX1", "Migrate the mesh-particle record without reinterpreting its bytes."),
    "N8": ("VX0 VX3", "Review both N8a and N8b before accepting the stateless fallback with N9."),
    "V6": ("M12 IS7", "Retain the frozen-water surface and the ice shader."),
    "V6b": ("M12 IS7", "Review walkable ice against collision and navigation."),
    "V12": ("BI5 BI6 HI6", "Test analytic cloud shadows on DH, DL and MH. Keep the ML receiver disabled."),
    "V14a": ("BI0 BI5 HI6", "Separate opt-in desktop fog from the M7 integration and history tests."),
    "V14b": ("BI5 HI6 O1 BI1 WL8 VX1 HI4", "Replace the water-depth dependency before W10 retirement. Recheck transparency, rain and analytic fallbacks."),
    "W1b": ("BI0 ED5", "Keep the sampled walk separate from continuous and physical device runs."),
    "W2": ("M12.water_query M12 BI1", "Preserve body selection, floor rejection and query order."),
    "W5": ("WL8 M12", "Check hit-driven wakes and rings independently of precipitation."),
    "W7": ("AN6 WL8", "Test rain rings and streaks on wet surfaces independently of W9."),
    "W11": ("O1 AN0 BI1 HI4", "Isolate the MH mirror before reusing the desktop reflection binding."),
    "W15": ("WL8 BI3 BI4", "Check W15a placement and terrain color at the ring edge separately from W15b grass interaction."),
    "W20": ("BI0 BI5 HI4", "Check the day keys, haze and actual probe residency per tier."),
    "Y1": ("I5 R1 R13 WL7 BI3 BI6 HI6", "Cross-check wind sampling, tier caps, phase and rebases. Keep Y3 response separate."),
    "Y6": ("BI6 HI6", "Retain weather preset lighting on all tiers."),
    "Y7": ("WL3 BI6", "Check cold breath and character dusting separately from accumulation."),
}
# Packages M6 built after line 47. Keep them apart from M6_SUPPORT, whose 24 rows and
# digests belong to the line 46 and line 47 reviews. The routes work the same way.
M6_LINE77_SUPPORT = {
    "B10b": ("ED5", "Judge against the line 77 `bench/reference.ron`. A figure that fails B0's chance rule stays void."),
    "B10c": ("ED5", "Plan sittings from the measured Mac Studio rates, not the older MacBook ones."),
    "B10d": ("ED5", "Label a worst frame that no other playthrough repeats as a one-off."),
    "C11c": ("ED3", "Keep the output record that lets a no-op cook skip exact work."),
    "C13": ("ST5 L7 L17 AK4", "Expand named weights over FBX in-between targets."),
    "C14": ("L1 L6 L16 L22 ST5", "Cook authored levels as modelled and charge every level's vertices."),
    "F5c": ("AN0 WL11", "Keep the main pass on the prepass's depth on integrated Metal GPUs."),
    "G2f": ("BI3", "Draw trees past the phones' draw cap as impostors before cutting any group."),
    "G4d": ("BI3 BI4 WL8", "Keep the CPU ground word in each ring-edge run. The field binds no terrain map, albedo array or uniform."),
    "H4": ("HI3 BI1", "Keep bed caustics, the dive pass and the underwater wobble as separate tier choices."),
    "H6c": ("WL8 BI1", "Skip the ring loop outside the events' reach disc without changing a pixel."),
    "H8a": ("BI1 BI2", "Keep the water info texture in metres and the look behind `WATER_LOOK`."),
    "H8b": ("BI1 BI2", "Keep the cooked fall curve and its landing foam at every distance."),
    "J1": ("R1 R2 R3 R13 AK1 AK2", "Keep springs' seeded entry and the clearance interval per tier."),
    "J1c": ("R1 R2 R3 R13 AK1", "Keep the cut's one-strand-a-tick order and Mobile-Low's split chain."),
    "J1d": ("R1 R2 R3 R13 AK1", "Keep the bounded search with search misses at 0, and stale reads at 0 for whoever nobody holds."),
    "J4c": ("PX7", "Lower textures for the pool only. A memory warning still drains at the full cap."),
    "K2b": ("NW5", "Start the install as the download ends, with no frame's poll between them, or prove a replacement at the same fault cuts."),
    "K2c": ("NW5", "Keep the clone install and its single claim. An update is installed or given up, never both."),
    "K2d": ("NW5", "Keep the flush rules that leave one whole release after a power cut."),
    "N16": ("VX1 BI6", "Keep placed world effects seeded by placement and aged by the world clock."),
    "S1b": ("WL4", "Keep each held cascade's split refit on its own turns. No receiver may read a half-drawn map."),
    "T12b": ("ED1 ED2", "Keep the timing spans that name the pane behind a slow pass at rest."),
    "T12d": ("ED1 ED2", "Edit a document in place instead of rebuilding its set."),
    "T12g": ("ED1 ED2", "Keep the walk of the document roots off the frame thread."),
    "V17": ("VX1 BI5 BI6", "Pass fog volumes, darkness and water fog to every draw after the resolve."),
    "V8b": ("WL8 HI8 BI4 O1 CC1", "Keep the snow press and trench read working in the `G1` layout until WL8 and HI8 replace them. Free group 0 `@26` before CC binds it."),
    "V8c": ("WL8 HI8", "Keep the snow press in the trench storage buffer, refilled in place by one dispatch."),
    "W13e": ("BI4 WL4", "Mobile-Low draws no terrain lamp lists (`object_lights: false`). Mobile-High keeps at most four lamps a quarter."),
    "W16c": ("BI3", "Draw far trees from the zone's far list wherever the streamer holds no cell."),
    "W16d": ("BI3", "Keep each far tree's cooked sink and the impostor atlas mips."),
    "W19b": ("L2 L3 L4 FM1", "Keep attached parts on their joints for every dressed entity."),
    "W22b": ("BI3 BI7 I9", "Keep far dressing flagged by index in `Zone` 32 and later. It names no collider and Mobile-Low leaves it out."),
    "W24b": ("BI4 BI6", "Draw the open wet on every tier (`wet_open`), with no shelter read, so ground under a roof darkens too. Skip the cover work on wet frames that lay no cover."),
    "W28a": ("BI3 WL11", "Keep the field and impostor `Equal` twins wherever the main pass tests the prepass's depth."),
    "W28e": ("BI3", "Keep the run tables and the listing boxes that hold trail push, sink and card corners."),
    "W4b": ("HI4 HI6", "Recheck the sky-cube face rate before relighting probes from it."),
    "X7": ("ED14", "Deal golden shards by measured scene cost and keep the test that every scene is drawn once."),
    "Y1c": ("BI3 BI6", "Apply local wind volumes only to the chunks they reach."),
    "Y4c": ("HI6 WL4", "Keep the storm deck's lattice table equal to its hash bit for bit."),
    "Y5c": ("VX1 BI5", "Draw the families after the resolve in one pass and the rain sheets in one draw."),
    "Z1c": ("AN0 VX0 ED14", "Declare every zone constant before the first warm-up that takes it."),
    "Z1d": ("AN0 VX0 ED14", "Build one mesh batch a warm-up instead of a barrier for each prepare."),
    "Z3": ("BI1 BI4 BI6 HI1", "Keep the review fixes to the lightning limiter, hour jumps, probe share, fall query and terrain blend."),
}
# The six additions and W16f reversal in m7-line78.md have multiple readers.
# The separate changed-path inventory in m7_line78.py names one lead per path.
M6_LINE78_SUPPORT = {
    "S1f": ("WL4 BI3 BI4",
            "Balance the two refit turns on DH only. Keep the old map until both finish. "
            "Restart with a whole refit after a cell, texture or terrain change."),
    "S1g": ("HI1 WL11 BI3 BI4",
            "Compare view culling against `--caster-cull fit` for fresh cascades, including mirrors and face probes. "
            "Retry a lost redraw from the original eye. Keep fit culling for held cascades."),
    "V5d": ("BI6 WL12 BI1",
            "Compare shelter gather with `--shelter-read loads` at open edges and under roofs. "
            "Preserve all four weights. Stamps always gather and falling precipitation reads one height."),
    "V5e": ("WL8 BI6 BI3",
            "Check the MH cover lattice at first fill, one axial step and rest (16,384, 128 and 0 cells). "
            "Hash outside the window and on other tiers. Include the lattice when retiring `G0 @26`."),
    "V8d": ("HI8 WL8 CC0",
            "Compare whole snow press refills with `--press-refill rect` on DH, DL and MH. ML has no press. "
            "Restart once on room change even when the lattice survives. At CC0 verify both retire before CC1 binds `G0 @26`."),
    "Y5e": ("BI6 VX4",
            "Compare hashed streaks with `--sheet-streaks table` for rain over hail and reversed layer order. "
            "Charge both 12 KiB tables until the old `G2 @13` bind groups retire."),
    "W16f": ("BI3 WL11 ED5",
             "Verify the reversal to per-pixel impostor views. Match prepass and colour coverage and charge the prepass. "
             "Repeat the outstanding foliage weather pair."),
}
# Early interfaces explicitly audited as independent of their parent package's M6 inputs.
M6_INTERFACE_EXEMPT = frozenset()
M6_WRITER_REFERENCE = "185b06b484655979c4fe93ca5cab5c281037c3d1"
M6_LINE47 = "4aee1aaee375e10e34b6fc1e17b08b90ef66b5fb"
M6_LINE77 = "08a7245043f33f74bcdf5e78e7fb7412a2870211"
M6_LINE78 = "0d3897b427c601406e8dc3f9cb594137131d6c76"
M6_TAG = "v0.3.0"
M6_SIZE = re.compile(r"(?:XS|S|M|L|XL)\b")

BEFORE_H = ("Complete every non-H phase. Before L32 require signed S108 rehearsals for both arms "
            "including independent follow-ups, Exits 63 and 64 and the signed S125 rehearsal. "
            "H.ready models engineering dependencies only.")
M6_REVIEW = (f"Recheck {M6_TAG} release evidence for all {len(M6_IDS)} inputs at D0 and review indirect "
             "consumers outside the declared dependencies. Reconcile the six line 78 additions and the W16f "
             "reversal against the tag. " + " ".join(M6_DEVELOPMENT_HOLDS.values()) +
             " This report cannot authorize M7-A.")
M6_SOURCE_PINS = (
    ("crates/sapphire_assets/src/mesh/mod.rs", "const VERSION: u32 = 18;"),
    ("crates/sapphire_assets/src/material/mod.rs", "const VERSION: u32 = 18;"),
    ("crates/sapphire_assets/src/kind.rs", "Ambience = 42,"),
    ("crates/sapphire_assets/src/pack/mod.rs", "pub const PACK_VERSION: u32 = 6;"),
    ("crates/sapphire_zone/src/cooked.rs", "const VERSION: u32 = 29;"),
    ("crates/sapphire_livelink/src/protocol.rs", "pub const PROTOCOL_VERSION: u32 = 9;"),
    ("crates/sapphire_save/src/slot.rs", "pub(crate) const FORMAT: u32 = 1;"),
    ("xtask/layers.toml", '["sapphire_anim", "sapphire_body_pose"],'),
    ("xtask/layers.toml", '["sapphire_ui", "sapphire_text"],'),
)
# Keep ranges bounded before expansion. The largest register ID is S128.
PREFIX = re.compile(r"([A-Z]+)(0|[1-9][0-9]{0,2})")
PART_ID = re.compile(PREFIX.pattern + r"\.[a-z][a-z0-9_]*")
_SPAN_RE = re.compile(PREFIX.pattern + r"(?:–| to )" + PREFIX.pattern)
_TRACK_LINK_RE = re.compile(r"\[([A-Z]+)\]\(#track-([a-z]+)\)")
_DAYS_RE = re.compile(r"[0-9]+(?:\.[05])?")
_DESIGN_LINK_RE = re.compile(r"\[([A-Z]+\d+)\]\(([^)]+)\)")
_DONE_WHEN_RE = re.compile(r"(?<!\S)\*\*Done when\*\*(?!\S)")
_SCENARIO_KEY_RE = re.compile(r"S[0-9]{1,3}")
_INVARIANT_KEY_RE = re.compile(r"G[0-9]+")
_OWNER_NOTE_RE = re.compile(r" (?:for the mesh line|\((?:whole-part|banded) states\))$")
_DUE_SPLIT_RE = re.compile(r",\s*")
_SUBPART_SUFFIX = re.compile(r"(?<=\d)[a-z]$")
_DESIGN_FILE_RE = re.compile(r"m7-d[0-9]+-.*\.md")
# These plan references are work slices, scheduled at the containing package.
# M6 suffixes (e.g. T17b) and named early interfaces are distinct producers.
SLICES = {
    name: name[:-1] for name in
    "AI1b AI3a AI3b AI5a AK1a AK1b AK3a AK3b AK5a AK5b AN4a BI1a CG2a M9b UX3a UX5a VX3a VX4a WL12b WL1a WL1b".split()
}

# WS5 names the WS3 cohort runtime. ST6 is the separate offline audit tool.
SLICES["WS5"] = "WS3"
# Creature, studio and playtest slices are owned outside their apparent tracks.
SLICES.update({
    "D4b": "CR1", "R3b": "CR1", "WL1c": "CR3", "O15b": "CR4",
    "AK11": "ST4", "SC6": "ST1", "ED8": "ST2", "ED9": "ST3",
    "DCC1": "ST5", "ED10": "ST7", "UX13": "ST8", "ED11": "PX6",
})


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def expand(text, context="references", *, comma=None):
    """Parse a complete list. Never silently discard typos or overlapping ranges."""
    refs = []
    if comma is None:
        comma = "," in text or " to " in text
    for token in (text.split(",") if comma else text.split()):
        token = token.strip()
        span = _SPAN_RE.fullmatch(token)
        if span:
            require(span[1] == span[3] and int(span[2]) <= int(span[4]), f"Invalid range in {context}: {token}")
            refs.extend(span[1] + str(i) for i in range(int(span[2]), int(span[4]) + 1))
        else:
            require(PREFIX.fullmatch(token) or PART_ID.fullmatch(token) or token in SLICES or token in M6_IDS,
                    f"Invalid ID in {context}: {token!r}")
            refs.append(token)
    require(refs, f"Empty {context}")
    require(len(refs) == len(set(refs)), f"Duplicate ID in {context}: {text}")
    return refs


def due_phases(key, due):
    """Return ordered, unique receipt phases. Prose belongs in the checks column."""
    choices = PHASES + ["final"]
    if key == "5":
        require(due == "All", "Exit 5 must apply on every change")
        return choices
    phases = ["B2" if p == "B" else p for p in _DUE_SPLIT_RE.split(due)]
    require(phases and phases == [p for p in choices if p in phases], f"Invalid due phase for {key}: {due}")
    return phases


def visible_tables(path, *, sources=None):
    """Read live source on every audit. Fences, comments and indented code are not evidence."""
    try:
        source = prose_lines(path.read_text(encoding="utf-8"))
    except ValueError as exc:
        raise SystemExit(f"{path.name}: {exc}") from None
    rows = []
    for number, line in enumerate([*source, ""], 1):
        if line and (line[0] == "|" or (line[0] == " " and len(line) - len(line.lstrip(" ")) <= 3 and line.lstrip(" ").startswith("|"))):
            rows.append(line.strip())
        elif rows:
            for offset, reason in table_errors(rows):
                raise SystemExit(f"{path.name}:{number - len(rows) + offset - 1}: {reason}")
            table = []
            src_list = sources.setdefault(path, []) if sources is not None else None
            base_line = number - len(rows)
            for index, row in enumerate(rows):
                if index == 1:  # Markdown column separator
                    continue
                cells = [cell.strip() for cell in split_table_cells(row)]
                table.append(cells)
                if src_list is not None:
                    src_list.append((base_line + index, cells))
            yield table
            rows = []


def lines(name, *, sources=None):
    for table in visible_tables(D / name, sources=sources):
        yield from table


def unbold(cell):
    return cell[2:-2] if cell.startswith("**") and cell.endswith("**") else cell


ACCEPTANCE_HEADERS = {
    ("Spike", "Blocked consumers", "Stop line & release criteria", "Fallback & recovery"),
    ("ID", "Fixture", "Required result", "Owners", "Due"),
    ("ID", "Due", "Owners", "Fixture & required result"),
    ("ID", "Obligation", "Acceptance"),
    ("Exit", "Due", "Scenarios", "Acceptance focus", "Human / production evidence"),
}


def scenario_owners(text, key, due, packages):
    """A + B marks a cross-package extension. B@R starts only at R."""
    groups = text.split(" + ")
    require(len(groups) <= 2, f"Invalid extension owners of {key}")
    dates = due_phases(key, due)
    rank = (PHASES + ["final"]).index
    base, extra, delayed = [], [], {}
    for group, output in zip(groups, (base, extra)):
        for token in group.split(","):
            spec, at, start = token.strip().partition("@")
            spec = _OWNER_NOTE_RE.sub("", spec)
            for owner in expand(spec, f"owners of {key}", comma=True):
                require(owner in packages, f"Unknown owner {owner} for {key}")
                require(owner not in base and owner not in extra, f"Duplicate owner {owner} for {key}")
                phase = packages[owner]["phase"]
                ready = [p for p in dates if rank(p) >= rank(phase)]
                require(ready, f"{key} due {due} before owner {owner} (M7-{phase})")
                if at:
                    require(start in ready[1:], f"Invalid or redundant owner delay {token.strip()} for {key}")
                    delayed[owner] = start
                output.append(owner)
    return base, extra, delayed


def early_subsets(packages, scenarios):
    """Resolve the register's explicit delays into the existing manifest format."""
    result = {}
    rank = (PHASES + ["final"]).index
    for sid, row in scenarios.items():
        delayed = row["owner_delays"]
        for p in due_phases(sid, row["due"]):
            available = [k for k in row["packages"] if rank(packages[k]["phase"]) <= rank(p)]
            direct = [k for k in available if k not in delayed or rank(delayed[k]) <= rank(p)]
            if direct != available:
                result.setdefault(sid, {})[p] = direct
    return result


def check_admission(participation):
    """Pin direct receipts for joint admission independently of code dependencies."""
    for sid, dates, keys in (
        ("S39", "L final", "ED5 VX4"),
        ("S39", "final", "PX5 HI9"),
        ("S98", "Q R", "PX0 UX5"),
        ("S98", "R", "PX5 VX4"),
        ("S100", "S", "PX7 NW1 NW2 ST8 HI9"),
        ("S102", "R S", "LC2 SL3 SL5"),
        ("S102", "S", "SC5 NW1 NW2 WS1"),
        ("S105", "R S", "LC5 BS1 BS2 WK0"),
        ("S105", "S", "NW1 NW2"),
    ):
        for key in keys.split():
            actual = participation[sid].get(key, {}).get("roles", {})
            require(actual == dict.fromkeys(dates.split(), "owner"),
                    f"Invalid admission owner at {sid}: {key} required at {dates}, got {actual}")
    # The full S roster must rerun the thermal cook, even if a provider
    # also enters S100 via another fixture.
    for key in ("PX5", "VX4"):
        via = participation["S100"].get(key, {}).get("via", {})
        require("S98" in via.get("S", ()), f"Missing S98 rerun at S100.S for {key}")


def check_campaign(exits, participation):
    """Keep authoring rehearsals separate from the joined live campaign."""
    components = [f"S{i}" for i in (*range(101, 108), *range(109, 117))]
    require(exits["61"]["checkpoints"] == {"Q": ["S107"], "R": components, "S": components},
            "Invalid campaign dates at Exit 61")
    require(exits["62"]["checkpoints"] == {"S": ["S108"], "final": ["S108"]}
            and set(exits["62"]["tests"]) == {"S108", *(f"G{i}" for i in range(1, 11))},
            "Exit 62 requires S108 and every invariant at S and final")
    # Check direct owners even if another source would include their work
    # as a fixture. Premature live ownership changes the early trial.
    early = set(CAMPAIGN_RECEIPT["requires"])
    rehearsal = early | {"LC7", "LC8", "ST3", "NW4"}
    live = rehearsal | set("MD2 MD3 MD4 SC4 ST6 PX6 LC1 LC2 LC3 LC4 LC5 LC6 NW1 NW2".split())
    joined = set("LC9 NW1 NW2 NW4 NW5 SC5 ST7 IS8 NV5 CB6 BS3 PX6 UX3 UX6 UX12 NV3 ST8 WS1 ED5 PX5".split())
    for sid, stages in (("S107", {"Q": early, "R": rehearsal, "S": live}),
                        ("S108", {"S": joined, "final": joined})):
        for stage, required in stages.items():
            owners = {k for k, row in participation[sid].items() if row["roles"].get(stage) == "owner"}
            missing = required - owners
            require(not missing, f"Missing campaign owners at {sid}.{stage}: {sorted(missing)}")
            if sid == "S107":
                premature = (live - required) & owners
                require(not premature, f"Premature campaign owners at {sid}.{stage}: {sorted(premature)}")
    for stage in ("S", "final"):
        require(RERUNS.get("S108", {}).get(stage) == components,
                f"Incomplete campaign qualification at Exit 62 ({stage})")


def check_animation(scenarios, exits, participation):
    """Pin live producers to the first run that requires them, including reruns."""
    calendar = {
        "63": {"Q": ["S117", "S118", "S120"], "R": ["S119", "S121"]},
        "64": {p: ["S122", "S123", "S124"] for p in ("R", "S")},
        "65": {p: ["S125"] for p in ("S", "final")},
    }
    live_at_s = {"S122": {"CR2"}, "S123": {"LC9"}, "S124": {"CR2", "NW1", "HI6", "LC9", "AK17"}}
    extra = {"S118": {"AK12"}, "S124": {"PX5", "WS1", "AK12"}}
    components = [f"S{i}" for i in range(117, 125)]
    dates = {sid: [] for sid in components + ["S125"]}
    for eid, checkpoints in calendar.items():
        require(exits[eid]["checkpoints"] == checkpoints, f"Invalid animation dates at Exit {eid}")
        for phase, cases in checkpoints.items():
            for sid in cases:
                dates[sid].append(phase)
    require(set(exits["65"]["tests"]) == {"S125", *(f"G{i}" for i in range(1, 11))},
            "Exit 65 requires every invariant")
    for sid, phases in dates.items():
        require(due_phases(sid, scenarios[sid]["due"]) == phases, f"Invalid dates for {sid}")
        key = f"AK{int(sid[1:]) - 105}"
        # AK20 joins the eight other packages via fresh runs, not direct ownership.
        direct = ({"AK20", "NV1", "CR2", "NV5", "CB6", "NW1", "HI6"} if sid == "S125"
                  else {key, *INTEGRATION_INPUTS[key].split()} | extra.get(sid, set()))
        for stage in phases:
            required = direct | (live_at_s.get(sid, set()) if stage == "S" else set())
            if stage == "R":
                for later in sorted(live_at_s.get(sid, set())):
                    require(stage not in participation[sid].get(later, {}).get("roles", {}),
                            f"Premature {later} at {sid} ({stage})")
            for owner in sorted(required):
                require(participation[sid].get(owner, {}).get("roles", {}).get(stage) == "owner",
                        f"Missing {owner} owner at {sid} ({stage})")
    for stage in dates["S125"]:
        require(RERUNS.get("S125", {}).get(stage) == components,
                f"Incomplete animation qualification at Exit 65 ({stage})")
        for sid in components:
            for owner, info in participation[sid].items():
                if info["roles"].get(dates[sid][-1]) == "owner":
                    require(sid in participation["S125"].get(owner, {}).get("via", {}).get(stage, []),
                            f"Missing {owner} from {sid} at Exit 65 ({stage})")


def check_localization(participation):
    """The dialogue rerun requires both publication and voice delivery."""
    for key in ("UX6", "NV3"):
        roles = participation["S76"].get(key, {}).get("roles", {})
        require(roles.get("Q") == "owner", f"Missing {key} owner at S76.Q")
        via = participation["S77"].get(key, {}).get("via", {})
        require("S76" in via.get("S", ()), f"Missing {key} from S76 at S77.S")


def load_estimates(packages, path=None):
    """Reconcile each plan row against the itemized estimate."""
    source = path or D / "tools/integration/estimates.tsv"
    seen = set()
    for key, old, build, verify, basis in m7_integration._table(
            source, "package original_days build_days verification_days basis"):
        require(key in packages and key not in seen, f"Unknown or duplicate estimate {key}")
        seen.add(key)
        row = packages[key]
        require(all(_DAYS_RE.fullmatch(x) and len(x) < 10 for x in (old, build, verify)),
                f"{key} estimates must use nonnegative half-days")
        old, build, verify = map(float, (old, build, verify))
        changed = "**Integration** " in row["specification"]
        require(old > 0 and row["baseline_days"] == old + build + verify,
                f"{key} plan days do not match original, build and verification effort")
        require((verify > 0 and basis.strip() not in ("", "-") and "|" not in basis) if changed
                else (build == verify == 0 and basis == "-"), f"{key} estimate does not match its scope")
        row.update(original_days=old, build_days=build, verification_days=verify, estimate_basis=basis if changed else None)
    require(seen == packages.keys(), "Missing M7 estimates for " + ", ".join(sorted(packages.keys() - seen)))


def load_progress(phase):
    return m7_progress.load(PROGRESS, m7_integration._table, phase)


def load_order(phase):
    return m7_progress.load_order(ORDER, m7_integration._table, phase)


def parse(*, sources=None, _defer_design_check=None):
    """Optionally collect this audit's active rows as Path -> [(line, cells), ...]."""
    if sources is not None:
        sources.clear()
    packages, scenarios, gates, exits, global_checks = {}, {}, {}, {}, {}
    track_index, in_packages = {}, False
    for c in lines("m7-plan.md", sources=sources):
        track_link = _TRACK_LINK_RE.fullmatch(c[0])
        if track_link:
            track = track_link[1]
            require(track not in track_index and track.lower() == track_link[2] and len(c) == 5,
                    "Bad track row: " + track)
            track_index[track] = c
            continue
        if c[0] == "Track":
            require(c == ["Track", "Scope", "Designs", "Packages", "Days"], "Bad track header")
            continue
        if c[0] == "ID":
            require(c == ["ID", "Phase", "Specification & completion criteria", "Days", "Depends on",
                          "Verification & fallback"], "Bad package header")
            in_packages = True
            continue
        if not in_packages:
            require(not PREFIX.fullmatch(unbold(c[0])), "Package before plan header: " + c[0])
            continue
        name = unbold(c[0])
        require(PREFIX.fullmatch(name) and name not in packages and len(c) == 6, "Bad package row: " + name)
        anchor = f'<a id="pkg-{name.lower()}"></a>'
        require(c[1].startswith("M7-") and c[1][3:] in PHASES and c[2].startswith(anchor),
                "Incomplete package row: " + name)
        brief = c[2][len(anchor):]
        marker = "**Done when**"
        require(brief.count(marker) == 1 and marker not in c[5]
                and _DONE_WHEN_RE.search(without_code(brief)),
                f"{name} needs exactly one visible {marker} marker")
        specification, done_when = (field.strip() for field in brief.split(marker))
        require(specification and done_when and c[5].strip(),
                f"{name} needs a specification, completion criteria and verification & fallback")
        require(_DAYS_RE.fullmatch(c[3]) and float(c[3]) > 0, f"Invalid days for {name}: {c[3]}")
        require((c[4] == "Baseline") == (name == "D0"), f"Invalid Baseline prerequisite for {name}")
        packages[name] = dict(
            track=PREFIX.match(name)[1],
            phase=c[1][3:],
            baseline_days=float(c[3]),
            requires=[] if name == "D0" else expand(c[4], f"prerequisites of {name}", comma=True),
            record="m7-plan.md#pkg-" + name.lower(),
            specification=specification,
            done_when=done_when,
            verification_and_fallback=c[5],
        )

    register = None
    for c in lines("m7-acceptance.md", sources=sources):
        if c[0] in ("Spike", "ID", "Exit"):
            require(tuple(c) in ACCEPTANCE_HEADERS, "Malformed acceptance header: " + c[0])
            register = c[1] if c[0] == "ID" else c[0]
            continue
        if register is None:
            continue
        key = unbold(c[0])
        require(all(c), "Empty acceptance field in row: " + key)
        if register == "Spike":
            require(key in packages and key not in gates and len(c) == 4, "Bad spike row: " + key)
            gates[key] = dict(consumers=expand(c[1], f"consumers of {key}", comma=True), limits=c[2], recovery=c[3])
        elif register in ("Fixture", "Due") and _SCENARIO_KEY_RE.fullmatch(key):
            early = register == "Fixture"
            require(key not in scenarios and early == (int(key[1:]) < 17) and len(c) == (5 if early else 4),
                    "Bad scenario row: " + key)
            due = c[4 if early else 1]
            base_owners, extra_owners, delays = scenario_owners(c[3 if early else 2], key, due, packages)
            scenarios[key] = dict(
                packages=base_owners + extra_owners,
                extension_owners=extra_owners,
                owner_delays=delays,
                due=due,
                fixture=c[1] if early else c[3],
                checks=c[2] if early else c[3],
            )
        elif register == "Obligation" and _INVARIANT_KEY_RE.fullmatch(key):
            require(key not in global_checks and len(c) == 3, "Bad invariant row: " + key)
            global_checks[key] = dict(scope=c[1], checks=c[2])
        elif register == "Exit" and key.isdigit():
            require(key not in exits and len(c) == 5, "Bad exit row: " + key)
            due_phases(key, c[1])
            marked = "S14 subset" in c[2]
            require(marked == (key == "7"), "Exit 7 requires the S14 subset only")
            tests = expand(re.sub(r"\bS14 subset(?=,|$)", "S14", c[2]), f"tests of exit {key}", comma=True)
            exits[key] = dict(due=c[1], tests=tests, focus=c[3], manual=c[4])
            if marked:
                exits[key]["subsets"] = {"S14": ["I18"]}
        else:
            raise SystemExit(f"Unexpected acceptance row under {register}: {key}")

    require(len(packages) == 411, f"Expected 411 packages, found {len(packages)}")
    try:
        load_estimates(packages)
    except (ValueError, OSError) as exc:
        raise SystemExit(str(exc)) from exc
    core_pkgs = {k: v for k, v in packages.items() if v["phase"] in CORE_PHASES}
    exp_pkgs = {k: v for k, v in packages.items() if v["phase"] in EXPANSION_PHASES}
    require(len(core_pkgs) == 240, f"Expected 240 M7-Core packages, found {len(core_pkgs)}")
    require(len(exp_pkgs) == 171, f"Expected 171 M7-Q/R/S expansion packages, found {len(exp_pkgs)}")
    require(len({x["track"] for x in packages.values()}) == 42, "Expected 42 tracks")
    require(set(PREFIX.match(k)[1] for k in packages) == set(TRACKS), "Track set drift")
    require(track_index.keys() == set(TRACKS), "Plan track index mismatch")
    for track, row in track_index.items():
        days = [p["baseline_days"] for p in packages.values() if p["track"] == track]
        require(row[3:] == [str(len(days)), f"{sum(days):.1f}"], f"Plan track totals mismatch: {track}")
    core_days = round(sum(x["baseline_days"] for x in core_pkgs.values()), 2)
    exp_days = round(sum(x["baseline_days"] for x in exp_pkgs.values()), 2)
    total_days = round(sum(x["baseline_days"] for x in packages.values()), 2)
    require(sum(x["original_days"] for x in core_pkgs.values()) == 782.0 and
            sum(x["original_days"] for x in exp_pkgs.values()) == 1225.5, "Pre-integration budget changed")
    require((core_days, exp_days, total_days) == (1447.0, 1859.0, 3306.0),
            f"M7 effort drifted to {core_days} Core + {exp_days} Q/R/S = {total_days}")

    require(len(gates) == 38, f"Expected 38 spikes, found {len(gates)}")
    require(sum(packages[k]["phase"] in CORE_PHASES for k in gates) == 20, "Expected 20 Core and 18 Expansion spikes")
    require(set(scenarios) == {"S" + str(i) for i in range(1, 129)}, "Scenario set S1–S128 mismatch")
    require(set(global_checks) == {"G" + str(i) for i in range(1, 11)}, "Invariant set G1–G10 mismatch")
    require(set(exits) == {str(i) for i in range(1, 67)}, "Exit set 1–66 mismatch")
    require(
        {k for row in exits.values() for k in row["tests"]} == set(scenarios) | set(global_checks),
        "Exit tests must cover every S1–S128 and G1–G10",
    )
    index_exit_checkpoints(scenarios, exits)
    participation = scenario_receipts(packages, scenarios, exits)
    check_admission(participation)
    check_campaign(exits, participation)
    check_animation(scenarios, exits, participation)
    check_localization(participation)

    owners = {p for k in scenarios for p in scenarios[k]["packages"]}
    require(owners == packages.keys(), "Missing or unknown scenario owners: " + str(sorted(owners ^ packages.keys())))
    pkg_scenarios = defaultdict(list)
    for sid, row in scenarios.items():
        for pkg in row["packages"]:
            pkg_scenarios[pkg].append(sid)
    exit_links = {eid: tuple(checkpoint_links(row)) for eid, row in exits.items()}
    exit_tests = {eid: frozenset(row["tests"]) for eid, row in exits.items()}
    for k, p in packages.items():
        scens = pkg_scenarios[k]
        p["scenarios"] = scens
        scen_set = frozenset(scens)
        p["exits"] = [eid for eid in exits if not scen_set.isdisjoint(exit_tests[eid])]
        # Preserve full scenario membership. A later extension cannot hold up
        # an earlier exit just because they share a scenario identifier.
        p["applicable_exits"] = [
            eid for eid in p["exits"]
            if any(sid in scen_set and participation[sid][k]["roles"].get(phase) == "owner"
                   for _, sid, phase in exit_links[eid])
        ]
        require(p["applicable_exits"], "Unmapped exit for package: " + k)

    if _defer_design_check is not None:
        _defer_design_check.append((packages, track_index))
    else:
        verify_design_coverage(packages, track_index, sources=sources)
    return packages, gates, scenarios, global_checks, exits


def index_exit_checkpoints(scenarios, exits):
    """Join only scheduled runs. Later exit dates do not create new fixtures."""
    ranks = {p: i for i, p in enumerate(PHASES + ["final"])}
    dates = {sid: due_phases(sid, row["due"]) for sid, row in scenarios.items()}
    require(EXIT_REVIEWS.keys() <= exits.keys(), "Unknown exit review")
    covered = set()
    for eid, row in exits.items():
        due = due_phases(eid, row["due"])
        tests = [s for s in row["tests"] if s in dates]
        row["checkpoints"] = {p: [s for s in tests if p in dates[s]] for p in due}
        covered.update((s, p) for p, ids in row["checkpoints"].items() for s in ids)
        reviews = {}
        for p, ids in EXIT_REVIEWS.get(eid, {}).items():
            require(p in due and ids and len(set(ids)) == len(ids), f"Invalid review at Exit {eid} ({p})")
            for s in ids:
                require(s in tests and p not in dates[s], f"Invalid {s} review at Exit {eid} ({p})")
                prior = [q for q in dates[s] if ranks[q] < ranks[p]]
                require(prior, f"No prior {s} evidence at Exit {eid} ({p})")
                reviews.setdefault(p, {})[s] = prior
        if reviews:
            row["reviews"] = reviews
        for s in tests:
            require(any(s in row["checkpoints"][p] or s in reviews.get(p, {}) for p in due),
                    f"Exit {eid} has no checkpoint for {s}")
        for p in due:
            require(row["checkpoints"][p] or p in reviews or any(t.startswith("G") for t in row["tests"]),
                    f"Exit {eid} has no evidence at {p}")
    for sid, phases in dates.items():
        for phase in phases:
            require((sid, phase) in covered, f"No linked exit covers {sid} at {phase}")


def checkpoint_links(row):
    """Yield (exit phase, scenario, receipt phase) for runs and explicit reviews."""
    for p, tests in row["checkpoints"].items():
        for sid in tests:
            yield p, sid, p
        for sid, earlier in row.get("reviews", {}).get(p, {}).items():
            for prev in earlier:
                yield p, sid, prev


def append_evidence(row, phase, sid, source_phase):
    """A current run and a review of an earlier run are different obligations."""
    if phase == source_phase:
        row["checkpoints"].setdefault(phase, []).append(sid)
    else:
        row["reviews"].setdefault(phase, {}).setdefault(sid, []).append(source_phase)


def fixture_runs(scenarios):
    """Resolve each nested fixture at its parent's source date, never the outer date."""
    ranks = {p: i for i, p in enumerate(PHASES + ["final"])}
    dates = {sid: due_phases(sid, row["due"]) for sid, row in scenarios.items()}
    for target, checkpoints in RERUNS.items():
        require(target in dates and checkpoints, f"Invalid rerun for {target}")
        for phase, sources in checkpoints.items():
            require(phase in dates[target], f"Missing {target} rerun checkpoint {phase}")
            require(sources and len(sources) == len(set(sources)), f"Empty or duplicate rerun at {target} ({phase})")
            for source in sources:
                require(source in dates and ranks[dates[source][0]] <= ranks[phase],
                        f"Unavailable {source} fixture at {target} ({phase})")
    try:
        order = list(TopologicalSorter({k: sorted(set().union(*v.values()))
                                        for k, v in RERUNS.items()}).static_order())
    except CycleError as exc:
        raise SystemExit("Scenario rerun cycle: " + " -> ".join(exc.args[1])) from None
    result = {}
    for target in order:
        for phase, sources in RERUNS.get(target, {}).items():
            rows = []
            result.setdefault(target, {})[phase] = rows
            direct_dates = {
                sid: next(q for q in reversed(dates[sid]) if ranks[q] <= ranks[phase])
                for sid in sources
            }

            def prune_superseded(items):
                kept = []
                for item in items:
                    newer = direct_dates.get(item["scenario"])
                    if newer is not None and ranks[newer] > ranks[item["phase"]]:
                        continue
                    kept.append(dict(
                        scenario=item["scenario"],
                        phase=item["phase"],
                        fixtures=prune_superseded(item["fixtures"]),
                    ))
                return kept

            for sid in sources:
                date = direct_dates[sid]
                rows.append(dict(
                    scenario=sid,
                    phase=date,
                    fixtures=prune_superseded(result.get(sid, {}).get(date, [])),
                ))
    return result


def scenario_receipts(packages, scenarios, exits, *, runs=None):
    """Identify the role and source fixtures of each participant at each run."""
    ranks = {p: i for i, p in enumerate(PHASES + ["final"])}
    dates = {sid: due_phases(sid, row["due"]) for sid, row in scenarios.items()}
    checks = {sid: {} for sid in dates}

    def participant(sid, k):
        return checks[sid].setdefault(k, {"roles": {}, "fixtures": {}, "via": {}})

    early = early_subsets(packages, scenarios)
    for sid, row in scenarios.items():
        subsets = early.get(sid, {})
        require(subsets.keys() <= set(dates[sid][:-1]), f"Invalid early subset date for {sid}")
        for p in dates[sid]:
            available = [k for k in row["packages"] if ranks[packages[k]["phase"]] <= ranks[p]]
            direct = subsets.get(p, available)
            require(direct, f"No owner available at {sid} ({p})")
            require(len(direct) == len(set(direct)) and set(direct) <= set(available),
                    f"Unavailable or duplicate owner at {sid} ({p})")
            for k in direct:
                participant(sid, k)["roles"][p] = "owner"
    for eid, row in exits.items():
        for sid, subset in row.get("subsets", {}).items():
            direct = {k for k, info in checks[sid].items()
                      if any(s == sid and q in info["roles"] for _, s, q in checkpoint_links(row))}
            require(sid in row["tests"] and set(subset) == direct, f"Exit {eid} subset mismatch for {sid}")
    for target, checkpoints in (fixture_runs(scenarios) if runs is None else runs).items():
        for phase, fixtures in checkpoints.items():
            sources = [row["scenario"] for row in fixtures]
            for row in fixtures:
                source = row["scenario"]
                for k, prior in checks[source].items():
                    if row["phase"] in prior["roles"]:
                        info = participant(target, k)
                        info["roles"].setdefault(phase, "rerun")
                        info["via"].setdefault(phase, []).append(source)
            for info in checks[target].values():
                if phase in info["roles"]:
                    info["fixtures"][phase] = sources
    # The A runner supplies the harness, not every downstream fixture it ran.
    for sid, by_owner in checks.items():
        if "A" in dates[sid]:
            participant(sid, "I11")["roles"].setdefault("A", "harness")
        for k, info in by_owner.items():
            info["phases"] = [p for p in dates[sid] if p in info["roles"]]
            info["role"] = info["roles"][info["phases"][0]]
            info["owner_source"] = ("extension" if k in scenarios[sid]["extension_owners"]
                                    else "register" if k in scenarios[sid]["packages"] else None)
    return checks


def _check_design_chunk(chunk, packages, track_designs, *, sources=None):
    seen = set()
    for file in chunk:
        linked = set()
        label = file.name.split("-")[1].upper()
        target = f"[{label}]({file.relative_to(D).as_posix()})"
        for header, *rows in visible_tables(file, sources=sources):
            if header[0] != "ID" or header[-1].lower() != "scope & key mechanisms":
                continue
            for cells in rows:
                # D11 annotates I20 with its early part after the package link.
                raw_key, separator, annotation = cells[0].partition(" (")
                match = _DESIGN_LINK_RE.fullmatch(unbold(raw_key))
                require(match and all(cells), f"{file.name} incomplete package map entry: {cells[0]}")
                key, href = match.groups()
                require(key in packages and key not in linked and key not in seen,
                        f"{file.name} unknown or duplicate package: {key}")
                if separator:
                    require(key == "I20" and annotation == "`I20.capture` + `I20`)",
                            f"{file.name} invalid package annotation: {cells[0]}")
                require(href == f"../../m7-plan.md#pkg-{key.lower()}", f"{file.name} bad package anchor for {key}: {href}")
                expected = f"[Checks](../../m7-integration.md#work-{key.lower()})"
                marked = "**Integration** " in packages[key]["specification"]
                require(cells[-1].count("m7-integration.md#work-") == int(marked) and
                        (not marked or cells[-1].endswith(expected)), f"{file.name} wrong check link for {key}")
                track = packages[key]["track"]
                require(target in track_designs[track],
                        f"{file.name} not listed for track {track} ({key})")
                linked.add(key)
        require(linked, f"No linked packages in {file.name}")
        seen.update(linked)
    return seen


def verify_design_coverage(packages, track_index, *, sources=None):
    # Unlinked first-column labels such as L2 (layer) or R4 (rule) are not package evidence.
    d_files = []
    for root_dir, _, filenames in os.walk(SUBSYSTEMS):
        for fn in filenames:
            if _DESIGN_FILE_RE.fullmatch(fn):
                d_files.append(Path(root_dir) / fn)
    d_files.sort()
    require(len(d_files) == 44, f"Expected 44 subsystem designs m7-d1..m7-d44, found {len(d_files)}")
    require({f.name.split("-")[1] for f in d_files} == {f"d{i}" for i in range(1, 45)},
            "Subsystem design IDs must be D1–D44 exactly once")
    track_designs = {t: frozenset(without_code(row[2]).split(" · ")) for t, row in track_index.items()}
    use_fork = (
        sources is None
        and os.name == "posix"
        and hasattr(os, "fork")
        and (os.cpu_count() or 1) >= 4
    )
    if use_fork:
        import threading
        use_fork = threading.active_count() == 1
    if use_fork:
        import pickle
        workers = min(4, os.cpu_count() or 4)
        buckets = [d_files[i::workers] for i in range(workers)]
        children = []
        chunk_sets = []
        try:
            for bucket in buckets[1:]:
                r_fd, w_fd = os.pipe()
                try:
                    pid = os.fork()
                except BaseException:
                    os.close(r_fd)
                    os.close(w_fd)
                    raise
                if pid == 0:
                    os.close(r_fd)
                    for _, prev_r in children:
                        os.close(prev_r)
                    try:
                        try:
                            payload = pickle.dumps((True, _check_design_chunk(bucket, packages, track_designs)),
                                                   protocol=pickle.HIGHEST_PROTOCOL)
                        except BaseException as exc:
                            payload = pickle.dumps((False, exc), protocol=pickle.HIGHEST_PROTOCOL)
                        view = memoryview(payload)
                        while view:
                            written = os.write(w_fd, view)
                            view = view[written:]
                    except BaseException:
                        pass
                    finally:
                        os.close(w_fd)
                        os._exit(0)
                os.close(w_fd)
                children.append((pid, r_fd))
            first_exc = None
            try:
                chunk_sets.append(_check_design_chunk(buckets[0], packages, track_designs))
            except BaseException as exc:
                first_exc = exc
            for i, (pid, r_fd) in enumerate(children):
                chunks = []
                try:
                    while True:
                        part = os.read(r_fd, 65536)
                        if not part:
                            break
                        chunks.append(part)
                finally:
                    os.close(r_fd)
                    children[i] = (pid, None)
                    _, status = os.waitpid(pid, 0)
                    children[i] = (None, None)
                if first_exc is None:
                    # A killed worker leaves no result, or only part of one.
                    if status or not chunks:
                        ok, val = False, SystemExit("Design coverage worker exited without a result")
                    else:
                        ok, val = pickle.loads(b"".join(chunks))
                    if ok:
                        chunk_sets.append(val)
                    else:
                        first_exc = val
            if first_exc is not None:
                raise first_exc
        finally:
            for _, r_fd in children:
                if r_fd is not None:
                    try:
                        os.close(r_fd)
                    except OSError:
                        pass
            for pid, _ in children:
                if pid is not None:
                    try:
                        os.waitpid(pid, 0)
                    except ChildProcessError:
                        pass
        seen_design_pkgs = set()
        for part in chunk_sets:
            dup = seen_design_pkgs & part
            if dup:
                require(False, f"Duplicate package across designs: {sorted(dup)[0]}")
            seen_design_pkgs.update(part)
        require(seen_design_pkgs == set(packages), f"Design docs package coverage drift: {sorted(seen_design_pkgs ^ set(packages))}")
        return
    seen_design_pkgs = _check_design_chunk(d_files, packages, track_designs, sources=sources)
    require(seen_design_pkgs == set(packages), f"Design docs package coverage drift: {sorted(seen_design_pkgs ^ set(packages))}")


def reachable(roots, edges):
    pending, seen = list(roots), set()
    while pending:
        k = pending.pop()
        if k not in seen:
            seen.add(k)
            pending.extend(edges[k])
    return seen


def declared_requirements(packages):
    """Return package and interface inputs before scheduling and spike constraints."""
    required = {k: v["requires"] for k, v in packages.items()}
    for key, (_, refs, _) in PARTS.items():
        required[key] = expand(refs, f"prerequisites of {key}", comma=False)
    return required


def m6_consumers(packages):
    """Index inherited inputs separately from the M7 scheduling graph."""
    consumers = {k: [] for k in sorted(M6_IDS)}
    for key, refs in declared_requirements(packages).items():
        for raw in M6_IDS.intersection(refs):
            consumers[raw].append(key)
    return {k: sorted(rows) for k, rows in consumers.items()}


def supporting_inputs():
    rows = {}
    for table, source in ((M6_SUPPORT, ""), (M6_LINE77_SUPPORT, ""),
                          (M6_LINE78_SUPPORT, f"Line 78 ({M6_LINE78[:9]}). ")):
        for key, (ids, note) in table.items():
            require(key not in rows, f"Ambiguous M6 review ID {key}")
            require(note.strip(), f"Invalid M6 review route {key}")
            rows[key] = dict(consumers=sorted(ids.split()), review=source + note)
    return dict(sorted(rows.items()))


def graph(packages, gates, scenarios):
    phase = {k: v["phase"] for k, v in packages.items()}
    require(set(phase.values()) == set(PHASES), "Package phase set mismatch")
    require(not M6_IDS.intersection(packages), "M6 and M7 producer IDs overlap")
    for key, (part_phase, _, provides) in PARTS.items():
        require(PART_ID.fullmatch(key) and key.split(".")[0] in packages, f"Invalid early interface: {key}")
        require(part_phase in PHASES and provides.strip(), f"Invalid phase or contract for {key}")
        phase[key] = part_phase

    require(not SLICES.keys() & (M6_IDS | phase.keys()) and set(SLICES.values()) <= packages.keys(),
            "Ambiguous work slice or unknown containing package")
    support = supporting_inputs()
    require(not support.keys() & (M6_IDS | phase.keys() | SLICES.keys()), "Ambiguous M6 review ID")
    for key, row in support.items():
        ids = row["consumers"]
        require(ids and len(set(ids)) == len(ids) and set(ids) <= phase.keys(),
                f"Invalid M6 review route {key}")
    deps, external = {}, set()
    for k, refs in declared_requirements(packages).items():
        deps[k] = set()
        require(len(set(refs)) == len(refs), f"Duplicate prerequisite for {k}")
        for raw in refs:
            if raw in M6_IDS:
                external.add(raw)
                continue
            ref = SLICES.get(raw, raw)
            require(ref in phase, f"Unknown producer {raw} for {k}")
            require(ref not in deps[k], f"Duplicate producer {ref} for {k} via {raw}")
            deps[k].add(ref)
    require(external == M6_IDS, f"Missing inherited M6 inputs: {sorted(M6_IDS - external)}")

    landing_nodes = {node for seq in LANDINGS.values() for node in seq}
    for key in PARTS:
        parent = key.split(".")[0]
        require(key in deps[parent], "Missing parent integration edge: " + key)
        require(
            key in landing_nodes or any(key in refs for child, refs in deps.items() if child != parent),
            "Orphaned early interface (no non-parent consumer or LANDINGS role): " + key,
        )

    typed = defaultdict(list)

    def add(child, prereq, kind):
        require(child in deps and prereq in deps, f"Unknown edge {child} <- {prereq}")
        deps[child].add(prereq)
        typed[kind].append([prereq, child])

    # Validate landings before spike barriers can mask an undeclared direct dependency.
    for field, parts in LANDINGS.items():
        require(len(parts) >= 2 and len(parts) == len(set(parts)) and set(parts) <= deps.keys(),
                f"Invalid LANDINGS sequence ({field}): {parts}")
        for prereq, child in zip(parts, parts[1:]):
            require(
                prereq in deps[child],
                f"Hidden LANDINGS edge ({field}): {child} <- {prereq} must be declared in m7-plan.md or PARTS",
            )
            add(child, prereq, "landing " + field)
    for spike, v in gates.items():
        consumers = v["consumers"]
        require(spike in packages and consumers and len(consumers) == len(set(consumers)), f"Bad spike: {spike}")
        for child in consumers:
            add(child, spike, "spike")

    roots = sorted(k for k, refs in deps.items() if not refs)
    require(roots == ["D0"], f"D0 must be the sole internal root, found {roots}")

    for target, join in FINISH_JOINS.items():
        inputs = set(join["requires"])
        reserve = join["reserved_half_days"]
        require(target in packages and inputs and inputs <= packages.keys() and join["rerun"] in deps[target]
                and len(inputs) == len(join["requires"]) and type(reserve) is int
                and 0 < reserve < 2 * packages[target]["baseline_days"],
                f"Invalid finish join for {target}")
        require(inputs.isdisjoint(reachable([target], deps)), f"Finish inputs must allow a private start for {target}")
    # A finish join can form a cycle even if the private-start graph is valid.
    completion = completion_dependencies(deps)
    try:
        TopologicalSorter(completion).prepare()
        TopologicalSorter(release_barriers(completion, phase)).prepare()
    except CycleError as exc:
        raise SystemExit("Dependency cycle: " + " -> ".join(exc.args[1])) from None

    m7_progress.check(load_progress(phase), m7_progress.writers(CONTRACT) if CONTRACT.is_file() else {}, deps,
                      {k: p["baseline_days"] for k, p in packages.items()}, HALF_WAITS)

    a = {k for k in phase if phase[k] == "A"}
    require(len(a & packages.keys()) == 28 and a & PARTS.keys() == PART_TICKS.keys()
            and not any(deps[k] - a for k in a), "M7-A must be self-contained (28 pkgs + 3 early parts)")
    require({"R3.mobile", "I20.capture", "Q7.first_pair", "R2", "D4", "ED12", "ED13", "ED14"} <= deps["I11"], "I11 missing Core inputs")
    require({"FM6", "AN2", "AN3"} <= deps["FM8"] and "M10" in deps["M11"], "Acceptance producer missing")
    require("K3" not in M6_IDS and M6_PENDING_GATES <= M6_IDS, "M6 gate policy drift")
    require(M6_DEVELOPMENT_HOLDS.keys() <= M6_IDS - M6_PENDING_GATES, "M6 development hold drift")
    for producer, consumers in HANDOFF_CONSUMERS.items():
        for consumer in consumers.split():
            require(producer in deps.get(consumer, ()),
                    f"Schema handoff edge missing: {consumer} <- {producer}")
    for integration, producers in INTEGRATION_INPUTS.items():
        missing = set(producers.split()) - deps.get(integration, set())
        require(not missing, f"Missing live inputs for {integration}: {sorted(missing)}")
    # S108 joins the active S editions, including providers named only by
    # nested fixtures. Keep those dependencies off the parallel R streams.
    receipts = scenario_receipts(packages, scenarios, {})
    required = {k for k, row in receipts["S107"].items() if "Q" in row["roles"]}
    require(CAMPAIGN_RECEIPT["checkpoint"] == "S107.Q"
            and len(required) == len(CAMPAIGN_RECEIPT["requires"])
            and required == set(CAMPAIGN_RECEIPT["requires"])
            and len(gates["LC0"]["consumers"]) == len(CAMPAIGN_RECEIPT["consumers"])
            and set(gates["LC0"]["consumers"]) == set(CAMPAIGN_RECEIPT["consumers"]),
            "S107.Q release barrier disagrees with the campaign register")
    campaign = receipts["S108"]
    providers = {key for key, receipt in campaign.items() if "S" in receipt["roles"]}
    missing = providers - reachable(["LC9"], completion)
    require(not missing, f"Missing S108.S providers for LC9: {sorted(missing)}")
    # Enforce monotonic 20-phase ordering across all non-H dependencies and 0 Core->Expansion backward edges.
    phase_rank = {p: i for i, p in enumerate(PHASES)}
    for k, refs in completion.items():
        for dep in refs:
            require(
                phase_rank[phase[dep]] <= phase_rank[phase[k]],
                f"Phase inversion: {k} (M7-{phase[k]}) depends on later phase {dep} (M7-{phase[dep]})",
            )
            if phase[k] in CORE_PHASES and phase[k] != "H":
                require(
                    phase[dep] not in EXPANSION_PHASES,
                    f"Core-to-Expansion backward edge: {k} (M7-{phase[k]}) -> {dep} (M7-{phase[dep]})",
                )
    require({"D10"} <= set(scenarios["S18"]["packages"]) and "M12" in scenarios["S28"]["packages"], "Fixture producer missing")
    return deps, phase, typed, external


def depths(edges, keys, costs):
    indeg = {}
    children = {k: [] for k in keys}
    parents = {}
    ready = []
    for k in keys:
        ps = [x for x in edges[k] if x in keys]
        parents[k] = ps
        if ps:
            indeg[k] = len(ps)
            for x in ps:
                children[x].append(k)
        else:
            indeg[k] = 0
            ready.append(k)
    paths = {}
    for k in ready:
        ps = parents[k]
        if ps:
            cost, path = max(paths[x] for x in ps)
            paths[k] = (cost + costs[k], path + [k])
        else:
            paths[k] = (costs[k], [k])
        for child in children[k]:
            indeg[child] -= 1
            if not indeg[child]:
                ready.append(child)
    if len(ready) != len(keys):
        sub = {k: sorted(edges[k] & keys) for k in sorted(keys)}
        TopologicalSorter(sub).prepare()
    return paths


def release_barriers(edges, phase):
    """Join the three serial release intervals without mutating package prerequisites."""
    joined = {k: set(refs) for k, refs in edges.items()}
    joined["A.receipt"] = {k for k, v in phase.items() if v == "A"}
    joined["H.ready"] = {k for k, v in phase.items() if v != "H"}
    # For a partial retest only order the affected members of the join.
    # The unaffected S107.Q evidence still needs to be confirmed.
    for child in edges.keys() & set(CAMPAIGN_RECEIPT["consumers"]):
        joined[child].update(edges.keys() & set(CAMPAIGN_RECEIPT["requires"]))
    for k, p in phase.items():
        if p != "A":
            joined[k].add("A.receipt")
        if p == "H":
            joined[k].add("H.ready")
    return joined


def global_critical_path(edges, phase, packages):
    """Optimistic precedence model. All interface effort stays on the parent."""
    joined = release_barriers(edges, phase)
    costs = {k: packages[k]["baseline_days"] if k in packages else 0.0 for k in joined}
    cost, path = max(depths(joined, set(joined), costs).values())
    return round(cost, 2), path


def priced_critical_path(edges, phase, packages):
    """Apply the same finish joins and release barriers with priced early work."""
    if __package__:
        from . import m7_staffing
    else:
        import m7_staffing
    ticks = m7_staffing.price_interfaces(packages, phase)
    joined = release_barriers(edges, phase)
    days = {key: ticks.get(key, 0) / 2 for key in joined}
    return max(depths(joined, set(joined), days).values())


def precedence_windows(edges, phase, packages):
    """Earliest finishes and total float with unlimited staff and parent prices.

    A finish join consumes only the reserved tail of its target. Treating it as
    a start dependency would incorrectly delay private work on that package.
    """
    joined = release_barriers(edges, phase)
    costs = {k: packages[k]["baseline_days"] if k in packages else 0.0 for k in joined}
    lags = {k: dict.fromkeys(pred, costs[k]) for k, pred in joined.items()}
    for key, join in FINISH_JOINS.items():
        for producer in join["requires"]:
            lags[key].setdefault(producer, join["reserved_half_days"] / 2)
    ordered = list(TopologicalSorter(lags).static_order())
    early = {}
    for key in ordered:
        early[key] = max([costs[key]] + [early[p] + lag for p, lag in lags[key].items()])
    deadline = max(early.values())
    late = dict.fromkeys(ordered, deadline)
    for key in reversed(ordered):
        for p, lag in lags[key].items():
            late[p] = min(late[p], late[key] - lag)
    return {k: dict(earliest_start=early[k] - costs[k], earliest_finish=early[k],
                    latest_finish=late[k], total_float=late[k] - early[k]) for k in sorted(joined)}



def estimate_revision(packages, edges, phase):
    def path(result):
        days, chain = result
        return dict(days=days, weeks=round(days / 5, 2), chain=chain)

    prior = {k: dict(row, baseline_days=row["original_days"]) for k, row in packages.items()}
    windows = precedence_windows(edges, phase, packages)
    require(max(row["earliest_finish"] for row in windows.values()) == global_critical_path(edges, phase, packages)[0],
            "Finish joins changed the critical path. Recompute the limiting chain.")
    return dict(source="tools/integration/estimates.tsv", precedence_windows=windows,
                affected_packages=sum(row["verification_days"] > 0 for row in packages.values()),
                original_owner_days=sum(row["original_days"] for row in packages.values()),
                build_days=sum(row["build_days"] for row in packages.values()),
                verification_days=sum(row["verification_days"] for row in packages.values()),
                revised_owner_days=sum(row["baseline_days"] for row in packages.values()),
                original_critical_path=path(global_critical_path(edges, phase, prior)),
                original_priced_critical_path=path(priced_critical_path(edges, phase, prior)),
                priced_critical_path=path(priced_critical_path(edges, phase, packages)))


def five_owner_bounds(edges, phase, packages):
    """Bound elapsed days under hard work barriers, allowing an unknown B1→A split."""
    a = {k for k, p in phase.items() if p == "A"}
    h = {k for k, p in phase.items() if p == "H"}
    middle = set(phase) - a - h
    costs = {k: packages[k]["baseline_days"] if k in packages else 0.0 for k in phase}
    # Only these three B1 packages can transfer work across a barrier.
    require(a - packages.keys() == PART_TICKS.keys()
            and {"R3", "I20", "Q7"} <= middle and h - packages.keys() == {"L33.stet_schema"}
            and "L33" in h and all(k.split(".")[0] in middle for k in middle & PARTS.keys()),
            "Revisit early-interface effort across A/H barriers")
    require("R3.mobile" in edges["I20.capture"] and "I20.capture" in edges["I11"],
            "Missing serial A interface chain")
    paths = depths(edges, a, costs)
    a_path = max(paths.values())[0]
    serial = paths["R3.mobile"][0] + costs["I11"]
    middle_days = sum(costs[k] for k in middle)
    # The H bound must survive any transfer from L33 to L33.stet_schema.
    h_path = max(depths(edges, h, dict(costs, L33=0.0)).values())[0]
    limit = costs["R3"] + costs["I20"]
    # The first pair of clips waits for neither of them. Let all of Q7 move with it
    # and ignore what that adds to its own path in A. The bound only gets lower.
    beside = costs["Q7"]
    # max(a_path, serial + x) + (middle_days - beside - x)/5 decreases up to
    # the kink, then increases. Ignore any further constraints on the split.
    split = min(limit, max(0.0, a_path - serial))
    # Before I11 every A task is bounded by D0 and I11. The only jobs
    # released immediately after D0 leave at least one owner idle until
    # the earliest of them could end. This holds even with fractional x.
    starts = {k for k in a if edges[k] == {"D0"}}
    require(starts == {"I0", "ED12", "ED13", "ED14"} and
            a.difference(*(edges[k] for k in a)) == {"I11"},
            "Revisit A bootstrap and release endpoints")
    idle = 4 * (costs["D0"] + costs["I11"]) + (5 - len(starts)) * min(costs[k] for k in starts)
    a_work = sum(costs[k] for k in a)
    prefix = (a_work + idle + middle_days) / 5
    # Moving x to A lowers middle work by x and leaves the prefix unchanged.
    return dict(a_path=a_path, serial=serial, middle_days=middle_days, h_path=h_path,
                limit=limit, beside=beside, split=split, a_work=a_work, idle=idle, prefix=prefix,
                zero_days=max(a_path + middle_days / 5, prefix) + h_path,
                bound_days=max(max(a_path, serial + split) + (middle_days - beside - split) / 5,
                               prefix) + h_path)


def track_summary(packages, delivery=None):
    if delivery is None:
        delivery = delivery_model().build()
    by_track = defaultdict(list)
    for k, row in packages.items():
        by_track[row["track"]].append(k)

    def effort(keys):
        rows = [packages[k] for k in keys]
        old = sum(row.get("original_days", row["baseline_days"]) for row in rows)
        build = sum(row.get("build_days", 0) for row in rows)
        verify = sum(row.get("verification_days", 0) for row in rows)
        revised = sum(row["baseline_days"] for row in rows)
        coordination = sum(delivery["jobs"][k]["coordination_days"] for k in keys)
        changed = sum(row["baseline_days"] != row.get("original_days", row["baseline_days"]) for row in rows)
        return (f"{len(rows)} | {changed} | {old:,.1f} | {build:,.1f} | {verify:,.1f} | {revised:,.1f} | "
                f"{coordination:,.1f} | {revised + coordination:,.1f}")

    out = [
        "<a id=\"package-summary\"></a>",
        "## 6. Package summary",
        "",
        "All effort is in owner-days. Each parent includes its interfaces exactly once, even when they land in a different phase. "
        "The active budget adds lead coordination to the [direct package estimates](m7-estimates.md). See [assignments](m7-delivery.md) for the individual handoffs.",
        "",
        "| Track | Packages | Repriced | Original | Added build | Added verification | Direct | Coordination | Active | Completion phases |",
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|---|",
    ]
    for t in TRACKS:
        keys = by_track[t]
        phases = ", ".join(p for p in PHASES if any(packages[k]["phase"] == p for k in keys))
        out.append(f"| [{t}](m7-plan.md#track-{t.lower()}) | {effort(keys)} | {phases} |")
    for label, phases in (("Core", CORE_PHASES), ("Expansion", EXPANSION_PHASES)):
        keys = [k for k, row in packages.items() if row["phase"] in phases]
        out.append(f"| **{label}** | {effort(keys)} | {', '.join(p for p in PHASES if p in phases)} |")
    out.append(f"| **Total** | {effort(packages)} | All phases |")
    return "\n".join(out)


def exit_calendar(exits):
    """Each named checkpoint requires evidence. Only the last can close an exit."""
    checkpoints = {p: ([], []) for p in PHASES + ["final"]}
    for key in sorted(exits, key=int):
        due = due_phases(key, exits[key]["due"])
        for p in due[:-1]:
            checkpoints[p][0].append(key)
        checkpoints[due[-1]][1].append(key)
    rows = [
        '<a id="exit-calendar"></a>',
        "### Exit evidence by phase",
        "",
        "Use the [exit register](m7-acceptance.md#exit-register) for the required tests and manual evidence. "
        "Only scenarios due in that phase run again, plus explicitly linked fixtures and work invalidated by changes. "
        "For Exit 14, C closes 14a on S20 and H closes 14b on S21. At N, Exit 30 requires S42 and S43, including the S16 wardrobe rerun in S43. "
        "At final, Exit 11 also reviews prior S22 evidence and all spike dispositions. "
        "A last checkpoint permits closure only after all prior evidence passes. "
        "Exit 5 applies on every change. B evidence is due by B2. The final decision follows the M7-H reruns.",
        "",
        "| Checkpoint | Evidence due again later | Last required checkpoint |",
        "|---|---|---|",
    ]
    for p, (interim, last) in checkpoints.items():
        label = "Final" if p == "final" else f"M7-{p}"
        rows.append(f"| {label} | {', '.join(interim) or '—'} | {', '.join(last) or '—'} |")
    return rows


def staffing_summary(packages, edges, phase, *, priced=False):
    # Keep the CLI independent of the parser during module initialization.
    if __package__:
        from . import m7_staffing
    else:
        import m7_staffing
    return m7_staffing.compare(packages, edges, phase, priced=priced)[0]


def render_schedule(packages, edges, phase, exits, *, manifest=None, timing=None):
    if __package__:
        from . import m7_positive_split, m7_staffing
    else:
        import m7_positive_split
        import m7_staffing
    delivery = (manifest["delivery"] if manifest is not None and "delivery" in manifest
                else delivery_model().build())
    active = delivery["jobs"]
    intervals = delivery["intervals"]
    receipts = delivery["receipts"]
    roster = "/".join(str(intervals[k]["slots"]) for k in ("A", "B", "H"))
    active_days = delivery["days"]
    active_effort = delivery["effort"]
    coordination = delivery["coordination_days"]
    n_helpers = sum(len(job["helpers"]) for job in active.values())
    n_splits = sum(job["split"] is not None for job in active.values())
    phase_effort = defaultdict(float)
    phase_coord = defaultdict(float)
    for job in active.values():
        phase_effort[job["phase"]] += job["effort"]
        phase_coord[job["phase"]] += job["coordination_days"]
    stage_rows = []
    for stage, name in (("A", "A"), ("B", "B1–S"), ("H", "H")):
        interval = intervals[stage]
        members = [job for job in active.values() if job["stage"] == stage]
        effort = sum(job["effort"] for job in members)
        extra = sum(job["coordination_days"] for job in members)
        stage_rows.append(
            f"| {name} | {interval['slots']} | {interval['days']:g} | {interval['path']:g} | "
            f"{effort - extra:,.1f} | {extra:,.1f} | {effort:,.1f} | {interval['slots'] * interval['days']:,.1f} |"
        )
    if manifest is None:
        revision = estimate_revision(packages, edges, phase)
        cp, chain = global_critical_path(edges, phase, packages)
    else:
        revision = manifest["estimate_revision"]
        cp = manifest["baseline_critical_path"]["days"]
        chain = manifest["baseline_critical_path"]["chain"]
    original = revision["original_critical_path"]
    priced_path = revision["priced_critical_path"]
    original_priced = revision["original_priced_critical_path"]
    if timing is None:
        timing = five_owner_bounds(edges, phase, packages)
    # Reuse the two verified schedules when publishing the paired outputs.
    staffed = (manifest["five_owner_parent_schedule"] if manifest is not None
               else staffing_summary(packages, edges, phase))
    priced = (manifest["five_owner_priced_schedule"] if manifest is not None
              else staffing_summary(packages, edges, phase, priced=True))
    floors = staffed["intervals"]
    total_days = revision["revised_owner_days"]
    core_days = sum(row["baseline_days"] for row in packages.values() if row["phase"] in CORE_PHASES)
    exp_days = sum(row["baseline_days"] for row in packages.values() if row["phase"] in EXPANSION_PHASES)
    a_pkg_count = sum(1 for row in packages.values() if row["phase"] == "A")
    d0_i11_days = packages["D0"]["baseline_days"] + packages["I11"]["baseline_days"]
    wait = min(packages[k]["baseline_days"] for k in ("I0", "ED12", "ED13", "ED14"))
    a_work_half = int(round(timing["a_work"] * 2))
    mid_half = int(round(timing["middle_days"] * 2))
    idle_half = int(round(timing["idle"] * 2))
    a_req_half = a_work_half + idle_half
    work_slots = (a_req_half + mid_half + 4) // 5
    prefix_slots = int(round(priced["positive_split_prefix_lower_bound_days"] * 2))
    h_slots = int(round(priced["intervals"]["H"]["positive_split_lower_bound_days"] * 2))
    a_lb = floors["A"]["lower_bound_days"]
    priced_a_lb = priced["intervals"]["A"]["lower_bound_days"]
    b1_work = sum(row["baseline_days"] for row in packages.values() if row["phase"] == "B1")
    b2_cum_work = b1_work + sum(row["baseline_days"] for row in packages.values() if row["phase"] == "B2")
    q_cum_work = sum(
        row["baseline_days"] for row in packages.values()
        if PHASES.index(row["phase"]) in range(PHASES.index("B1"), PHASES.index("Q") + 1)
    )
    parent_bounds = staffed["receipt_lower_bound_days"]
    s_jobs = [k for k, row in packages.items() if row["phase"] == "S"]
    s_terminal = [k for k in s_jobs if not any(k in edges[child] for child in s_jobs)]
    r_floors = [row["receipt_lower_bound_days"]["R"] for row in (staffed, priced)]
    r_parent_day = staffed["phase_receipts"]["R"]["receipt_ready_day"]
    r_priced_day = priced["phase_receipts"]["R"]["receipt_ready_day"]
    s_parent_day = staffed["phase_receipts"]["S"]["receipt_ready_day"]
    s_priced_day = priced["phase_receipts"]["S"]["receipt_ready_day"]
    # A different split is a witness only when the verified finish equals the bound.
    joined = release_barriers(edges, phase)
    ticks, jobs = m7_positive_split.witness(packages, joined, phase)
    split_receipts = m7_staffing.phase_receipts(jobs, phase)
    v1, v2, v3, v4 = [row["receipt_ready_day"] for row in split_receipts.values() if row["rehearsal"]]
    split_a = jobs["A.receipt"].end / 2
    split_mid = jobs["H.ready"].end / 2 - split_a
    finish = split_receipts["H"]["receipt_ready_day"]
    split_h = finish - split_mid - split_a
    split_idle = 5 * split_mid - sum(ticks[k] for k in phase if phase[k] not in ("A", "H")) / 2
    split_prices = ", ".join(f"`{k}` {ticks[k] / 2:g}" for k in PARTS if ticks[k] != 1)
    split_deduct = sum(ticks[k] for k in PARTS) / 2
    above = finish - priced["positive_split_lower_bound_days"]
    over = staffed["optimized_days"] - staffed["lower_bound_days"]
    # test_m7_acceleration holds that calendar to this one's rules and to the bound.
    shorter = (f"The [calendar with production in it](m7-acceleration.md#decision) keeps every rule of this one and ends on day "
               f"{staffed['lower_bound_days']:g}, so that's the shortest and the solver here misses it by "
               f"{over:g}. " if over else "")
    proof = f"finishes {above:g} days above" if above else "matches"
    priced_ticks = m7_staffing.price_interfaces(packages, joined)
    priced_a_extra_half = sum(priced_ticks[k] for k in PARTS if phase[k] == "A")
    zero = timing["zero_days"]
    bound = timing["bound_days"]
    out = [
        "# Sapphire M7 · Delivery Schedule & Integration Order",
        "",
        "[Master plan](m7-plan.md) · [Assignments](m7-delivery.md) · [Architecture](m7-architecture.md) · [Capacity](m7-capacity.md) · [Acceptance](m7-acceptance.md) · [Manifest](m7-manifest.json)",
        "",
        f"**Active schedule · {roster} engineers.** From verified M6 handoff, allow **{active_days:g} working days ({active_days / 5:g} weeks)** for engineering and overlapping content production. "
        f"At day {receipts['S']['receipt_ready_day']:g}, hold for signed S evidence before starting H. Add the actual waits for [studies and reviews](m7-integrated-review.md#book-the-human-trials) before H and after the final candidate. "
        "See [staffing and budget](#workload-and-timing) and [phase receipts](#phase-readiness).",
        "",
        m7_qualification.summary(delivery),
        "",
        "Generated from the plan, acceptance register and [package estimates](m7-estimates.md) with the [graph](tools/m7.py) and [delivery solver](tools/m7_delivery.py). Regenerate with `python3 -ISB designs/tools/m7.py --write`.",
        "",
        *m7_progress.render(load_progress(phase), joined, {k: n / 2 for k, n in priced_ticks.items()}, phase,
                            load_order(phase), receipt="I11", times="m7-acceptance.md#timed-later", halves=HALF_WAITS),
        "<a id=\"release-sequence\"></a>",
        "## 1. Release sequence",
        "",
        f"**D0 preflight before M7-A implementation.** The M6 planning pin `{M6[:9]}` expects 44 As-built markers and two pending inputs (`W10`, `N14`). "
        f"At line 77 (`{M6_LINE77[:9]}`) `N14` is closed: M6 killed it unbuilt, so `VX0` and `VX3` use the stateless `N8b` + `N9` path. "
        f"Recheck the [line 78 renderer changes](m7-line78.md#changes-by-package) (`{M6_LINE78[:9]}`) at the tag, "
        "including the `W16f` reversal and the outstanding [weather retest](m7-line78.md#exit-15). "
        f"`W10` is as built with its kill line untimed. Its Desktop-High timing on the tag is [deferred](m7-plan.md#m6-handoff), so nothing retires or replaces it first. Require the `{M6_TAG}` release handoff, `m6_0_3_0_contract.lock` and a passing `cargo --locked xtask --locked verify-m6-handoff --tag {M6_TAG}`, before proceeding. "
        "The [A5c release failure](tools/graph_v2/README.md#at-the-tag) is resolved: all seven frozen graphs pass on the tag in dev and release. "
        "The historical checks alone cannot clear this gate. Charge `D0` once within A.",
        "",
        f"1. **M7-A · Playable slice.** The {a_pkg_count} packages include [the inherited build checks](m7-plan.md#first-shipping-build) and `D1`/`D2` qualification and the `I11` acceptance binary. Land `R3.mobile`, `I20.capture` and `Q7.first_pair` before `I11`. "
        "Collect the A evidence for Exits 1–3, 5–7 and 28 on desktop and physical iOS and Android devices. That evidence is of what works. [Its times](m7-acceptance.md#timed-later) are `I20`'s to close by Exit 11, and the receipt doesn't wait for them. Off-branch L2 and spike prototypes may overlap A. Every later merge requires `A.receipt`.",
        "2. **M7-B1 through M7-D · Character, cloth, world physics and film.** Overlap as dependencies clear. "
        "B1 freezes `ED3.schema` (`SapphireBlob v1`), finishes `R3` and `I20`, runs Exit 7 again on phones with `R3`'s springs, closes the times that A left, has [the people look](m7-acceptance.md#a-people) who hadn't at A, and records the first seven spike dispositions for Exit 11. "
        "B2 qualifies layered garments and `R12`–`R15`. C lands streamed physics, water and destruction (Exit 14a). "
        "D integrates anime and film output via the `O10 → Q8 → FM1` timeline sequence. `FM5` lands the shared DSP kernel after `FM4.delivery_manifest` for `UX5` parity at K.",
        "3. **M7-E through M7-G and M7-I through M7-P · Core integration.** Combine crowds, biomes and `AK8` animation with `VX1` Uber-PSOs (`45 (51 ext) / 41 / 35 / 30`; reconciled pre-consolidation `89 (92 ext) / 82 / 65 / 49`; ML `4×∪1×` union `36 ≤ 45`), "
        "`.snav v5`, kinetic UI, `768.0 KiB` HIIR audio, `.sloc v3.1`, editor and `8.000 MiB SPBP v2.1` boot. Integrate cognition, character creation, social simulation and the 1M+ world. "
        "Freeze the ten-section save envelope in `CC1.save_tlv` and the borrowed age view in `SO6.legality_schema` before `WS1`.",
        "4. **M7-Q · Expansion foundations.** Start `WK0.contracts` as soon as its Core inputs clear. Freeze `WorldSimGovernor v3`, Pool 5 (`688.0 KiB` [`43/244`p] ML / `5,568.0 KiB` [`348/1,536`p] DA / `7,744.0 KiB` [`484`p] UC) and `SRDL`. "
        "Land `WK0`, fields, objects, contracts, mastery, presence, `ED7`, `GK0`, `SL0`–`SL2`, `GP0`, `SC0`–`SC2` (`.sscript v5`, `sapphire_pred_vm`), early combat and dialogue work and platform spikes. Freeze `LC0` campaign contracts at `S107.Q`. "
        "Before starting any LC1–LC17 work, require the S107.Q receipt from LC0, ED7 and GK0 together. "
        "Land AK12, AK13 and AK15 for the Q part of Exit 63. Repeat the Core editor and age-table checks against the integrated runtime.",
        "5. **M7-R · Simulation and gameplay.** Integrate ecology, witness law, rollback, storylets, society, politics and `SC3.idl` "
        f"(`SapphireHostApi v{HOST_API}` / `WorldHostAbi v{HOST_API}`, compat {' / '.join(f'`{name}`' for name in HOST_API_COMPAT)}, "
        "`32` `--@sim` and `24` `--@stage` slots, 29 Wasm-parity and 21 presentation runtime domains, plus `SC7`–`SC8` `SimKernelVM` & zero-GC `ChunkSoA64`). Land `CB3`/`CB5`, `BT1`/`BT3`/`BT4`, `NV1`/`NV2`/`NV4`, creature animation, GI, `NW2`–`NW4` "
        "(`96.0 KiB` `NetRollbackRingV3`), Studio, immersive simulation and `PX1`–`PX5`. Integrate `LC1`–`LC8` and `LC10`–`LC17` in parallel against frozen fixtures and run the R campaign checks. Complete Exit 63 with AK14 and AK16. Start Exit 64 with AK17–AK19. Recheck affected Core evidence with co-op and save migration enabled.",
        "6. **M7-S · Expansion sign-off.** Complete portals, `MD0`–`MD4` (`wasmi 2.0.6`, `0.500 MiB` ML), `SC4`–`SC5`, `SC9`–`SC11` (`SimJobs`, optional `KernelAot`, L5 `StageJobs`), `NV5`, mounts, flight and opt-in `HI9`. "
        "Run the mixed-session cases of `S84` and `S85` together on the same negotiated profile and roster. Repeat seed exchange with the live `MD3` generator. "
        "Exercise Exit 47 with `CB6` and `BT2`, Exits 53 and 54 with `NW1` and `NW5`, Exit 56 with `ST6`/`ST7`, "
        "Exit 58 with `IS6`/`IS8`, Exit 60 with `PX6`/`PX7`, Exit 61 with `S101`–`S107` and `S109`–`S116`, the `LC9` rehearsal of Exit 62 with `S108.S`, and Exit 66 with `S126`–`S128`. Complete Exit 64 with live producers and rehearse [Exit 65](m7-animation.md) on AK20. Require all applicable Desktop and Mobile evidence across five platforms with zero console targets.",
        "7. **M7-H · Final sign-off.** Treat `H.ready` as an engineering lower bound. Wait for every non-H phase, signed S108 rehearsal evidence for both arms and signed S125 after Exits 63 and 64. Start `L32`, then land `L33.stet_schema` so the `.stet` cooker `L33` and GPU AVBD solver `L34` can run in parallel. "
        "Converge on `L35` → `L36`. If `L32` stops, keep the Tier-1 analytic path for diagnostic runs and leave `S21` and Exit 14b open. Require Exit 14b, the final film checks for Exit 16, the `S43` repeat for Exit 30, all 38 spike dispositions for Exit 11 and final device and replay evidence. Complete Exit 62 with an independent `S108` final cohort and [life studies](m7-life-trials.md). Require Exit 65 on the same final build, with S125 repeating all eight animation trials. Budget [animation sessions](m7-animation.md#production) and [campaign production, play and follow-up](m7-campaign.md#production) separately. See [Capacity & budgets](m7-capacity.md).",
        "",
        "**Combined Transition rehearsals.** Run `V1` after `M7-F`, `V2` after `M7-L`, `V3` after `M7-P` and `V4` after `M7-S` with the integrated features available at each checkpoint. "
        "Run the first six-hour `S39` soak at `M7-L`. At `M7-H`, repeat the full transition and six-hour soak (Exit 28). Run one serial year of `S47` at each of P, Q and R. Run its ten years only from the sealed S build, before release.",
        "",
        *exit_calendar(exits),
        "",
        "### Repeated fixtures",
        "",
        "At each target run, use the most recent source run due by then, including its active nested fixtures. "
        "Follow the receiving scenario for the exact clauses to repeat. A simultaneous capture can supply both checks. "
        "Only the linked receipt is due. Other source checks and prior exits keep their own dates.",
        "",
        "| Receiving scenario | Phase | Source fixtures |",
        "|---|---|---|",
        *(f"| {key} | {'Final' if p == 'final' else 'M7-' + p} | {', '.join(ids)} |"
          for key, links in RERUNS.items() for p, ids in links.items()),
        "",
        "<a id=\"workload-and-timing\"></a>",
        "## 2. Staffing, workload and critical paths",
        "",
        f"**Active {roster} plan.** The [engineering critical path](m7-delivery.md) takes **{delivery['engineering_path']:g} working days**. "
        f"With the {delivery['content_days']:g}-day production requirement, the critical path takes **{delivery['path']:g} working days**. "
        f"Production overlaps engineering, adding {delivery['path'] - delivery['engineering_path']:g} days to the path. "
        f"The assigned work finishes in {active_days:g} days against a lower bound of {delivery['floor']:g} for these durations and constraints.",
        "",
        f"One [critical chain](m7-delivery.md) runs through {' → '.join(delivery['chain'])}. "
        "AK20 ties LC9 at S readiness. Both require clearance. Hold LC8 for [signed production](m7-delivery.md#production-bookings) and H for signed S.",
        "",
        "Duration and critical path are in working days. Direct effort, coordination and their sum are engineering owner-days. "
        "Capacity counts person-days reserved if the full team stays throughout each stage, including idle time.",
        "",
        "| Stage | Engineers | Duration | Critical path | Direct | Coordination | Total effort | Capacity |",
        "|---|---:|---:|---:|---:|---:|---:|---:|",
        *stage_rows,
        f"| **Total** | {roster} | **{active_days:g}** | {delivery['path']:g} | {total_days:,.1f} | {coordination:,.1f} | **{active_effort:,.1f}** | {delivery['slot_days']:,.1f} |",
        "",
        f"Booking each engineer from first to last assignment requires **{delivery['booked_days']:,.1f} person-days**, including "
        f"{delivery['booked_days'] - active_effort:,.1f} days of gaps. With reliable handovers, this frees {delivery['slot_days'] - delivery['booked_days']:,.1f} person-days of capacity relative to full-stage bookings.",
        "",
        "Reserve six character and physics engineers, one Studio and operations engineer and one qualified in both for A. "
        "In B1–S use seven engineers qualified in character physics and rendering, nine in rendering and living world, eight in living world and gameplay, two in gameplay and Studio and four in Studio and character physics. "
        "Book four physics engineers for H relative to actual S sign-off. Verify individual skills, equipment and availability against [the roster](m7-acceleration.md).",
        "",
        f"**Direct work.** Repricing [implementation and verification work](m7-estimates.md) in {revision['affected_packages']} of {len(packages)} packages "
        f"raises the estimate from {revision['original_owner_days']:,.1f} to **{total_days:,.1f} owner-days**. "
        f"The increase covers {revision['build_days']:,.1f} days of implementation and {revision['verification_days']:,.1f} of verification. "
        f"Across [all {len(TRACKS)} tracks](#package-summary) and 44 designs, Core takes {core_days:,.1f} days and Expansion takes {exp_days:,.1f}.",
        "",
        f"**Active budget.** Fund all {len(PARTS)} interfaces from their parents, including {priced_ticks['Q7.first_pair'] / 2:g} days for `Q7.first_pair` and half a day for each other interface. "
        f"Keep a lead through verification on each of the {n_splits} [split packages](m7-delivery.md). The {n_helpers} helper assignments add {coordination:,.1f} owner-days of coordination at {delivery['helper_charge_days']:g} day each. "
        f"Engineering therefore needs **{active_effort:,.1f} owner-days** plus a 20% reserve of {delivery['reserve_days']:,.1f}, or **{delivery['envelope_days']:,.1f} owner-days** in total. "
        "Budget production and independent review staff separately. Verify every merge on the same revision before accepting the parent.",
        "",
        f"**Campaign production.** Prepare the team at D0. Start work only after signed `S107.Q` evidence from LC0, ED7 and GK0 together, earliest day {delivery['production_start']:g}. "
        f"This local gate permits production before the ordered Q receipt on day {receipts['Q']['receipt_ready_day']:g}. "
        "Require pilot evidence, deliveries at +6, +10, +15 and +19 working days, downstream completion by +23 and all eleven days of locale review. "
        f"Admit LC8 only after the complete approved delivery, earliest day {delivery['production_ready']:g}. "
        "Recheck all dependent translations, recordings and tests after changes. See [production assumptions and fallbacks](m7-acceleration.md).",
        "",
        "<a id=\"phase-readiness\"></a>",
        "### Active phase receipts",
        "",
        "Integration marks the last finish in each phase. The earliest receipt waits for that finish and every earlier phase. "
        "Count working days from verified M6 handoff, with D0 included. Each phase bears effort where the assignment runs, including interfaces. Coordination is included in total effort.",
        "",
        "| Phase | Direct owner-days | Coordination | Total effort | Integration day | Earliest receipt day | Rehearsal |",
        "|---|---:|---:|---:|---:|---:|---|",
        *(f"| M7-{p} | {phase_effort[p] - phase_coord[p]:,.1f} | {phase_coord[p]:,.1f} | {phase_effort[p]:,.1f} | "
          f"{receipts[p]['integration_finish_day']:g} | {receipts[p]['receipt_ready_day']:g} | {receipts[p]['rehearsal'] or '—'} |"
          for p in PHASES),
        "",
        f"**Release holds.** Day {receipts['S']['receipt_ready_day']:g} is the earliest engineering handoff for S. "
        "Seal the build, sign both S108 arms and obtain signed S125 after Exits 63 and 64 before starting L32. "
        f"Shift the full {intervals['H']['days']:g}-day H block by any delay. After L36, allow a fresh final cohort and repeat the animation trials. "
        "These engineering dates assume immediate evidence acceptance.",
        "",
        "### Elapsed release path",
        "",
        "Read the preceding table in engineering days. Use the following weeks for qualification planning. "
        "Allow two working days in S and one in H for script reads, 30, 20, 15, 13 or 12 play weeks per wave, "
        "one to two weeks for recall, then four working days of human review in S and six in H. Weekly relief adds 0.8 weeks in S and 1.6 in H. "
        "Wait for joint admission before reading and independent animation approval before signing.",
        "",
        *m7_qualification.critical(delivery),
        "",
        "The last column adds 100 hours of continuous reference execution per wave on 24 independent machines. "
        "The other columns exclude execution time. Add actual uncovered delays to the controlling path. "
        "Use the [checkpoint register](m7-qualification.md#checkpoints) to record the decisions. "
        "Shift [all H assignments](m7-qualification.md#shift-h) with signed S.",
        "",
        "<a id=\"five-owner-comparison\"></a>",
        "### Comparison with the five-owner schedules",
        "",
        f"The following comparisons keep each package with one owner and omit the {coordination:g} days of helper coordination. "
        f"The active team saves {staffed['optimized_days'] - active_days:g} working days against the revised five-owner parent schedule. "
        "Use the [active phase receipts](#phase-readiness) for delivery. The [five-owner solver](tools/m7_staffing.py) and [alternative interface assignment](tools/m7_positive_split.py) reproduce the comparisons below.",
        "",
        f"One owner would need {total_days / 5:.1f} five-day weeks. A 20% reserve for rework, integration and device testing adds {total_days * .2:.1f} owner-days, bringing the comparison budget to {total_days * 1.2:,.1f}. "
        f"Dividing by 25 owner-days per week gives **{total_days / 25:.2f} weeks** baseline or **{total_days * 1.2 / 25:.2f} weeks** with reserve. These are unlevelled throughput calculations assuming five fully utilized owners.",
        "",
        "#### Comparison paths without helper assignments",
        "",
        f"The graph contains {sum(map(len, edges.values())):,} unique internal edges before barriers. Each path assumes unlimited owners, enforces `A.receipt` and `H.ready` and includes the campaign receipt. "
        f"With all work on the parents, the {len(PARTS)} early interfaces and both barriers take zero time. The [priced model](#priced-interfaces) assigns work to each interface from its parent's budget. "
        "Each row shows one longest chain. These are lower bounds on engineering time. "
        "The [package estimates](m7-estimates.md#critical-and-near-critical-packages) list tied branches and available float.",
        "",
        "| Model | Estimate | Working days | Weeks | Critical chain |",
        "|---|---|---:|---:|---|",
        f"| Parents | Original | {original['days']:.1f} | {original['weeks']:.2f} | {' → '.join(original['chain'])} |",
        f"| Parents | Revised | **{cp:.1f}** | **{cp / 5:.2f}** | {' → '.join(chain)} |",
        f"| Priced interfaces | Original | {original_priced['days']:.1f} | {original_priced['weeks']:.2f} | {' → '.join(original_priced['chain'])} |",
        f"| Priced interfaces | Revised | **{priced_path['days']:.1f}** | **{priced_path['weeks']:.2f}** | {' → '.join(priced_path['chain'])} |",
        "",
        "#### Five-owner schedule comparisons",
        "",
        f"**Five-owner comparison.** With all effort on parent packages, the previous schedule took 422 working days "
        f"(84.4 weeks). The revised five-owner schedule takes **{staffed['optimized_days']:g} working days** "
        f"({staffed['optimized_weeks']:g} weeks), adding **{staffed['optimized_days'] - 422:g} days**. "
        f"The A foundation adds {staffed['intervals']['A']['optimized_days'] - 23.5:g} days, B1–S adds "
        f"{staffed['intervals']['B1-S']['optimized_days'] - 382.5:g} and H adds "
        f"{staffed['intervals']['H']['optimized_days'] - 16:g}. "
        "Allow separate time for [player trials and reviews](m7-integrated-review.md#book-the-human-trials) "
        "before H and after the release candidate.", "",
        "Both schedules use the revised estimates and half-day starts. A zero gap proves the fastest finish for that allocation of interface work. All figures below are working days.",
        "",
        "| Model | FIFO | A | B1–S | H | Scheduled finish | Lower bound | Gap |",
        "|---|---:|---:|---:|---:|---:|---:|---:|",
        *(f"| {label} | {row['fifo_days']:.1f} | {row['intervals']['A']['optimized_days']:.1f} | "
          f"{row['intervals']['B1-S']['optimized_days']:.1f} | {row['intervals']['H']['optimized_days']:.1f} | "
          f"**{row['optimized_days']:.1f}** | {row['lower_bound_days']:.1f} | {row['optimized_days'] - row['lower_bound_days']:.1f} |"
          for label, row in (("Parents", staffed), ("Priced interfaces", priced))),
        "",
        "**Five-owner lower bound.** Assume each package has one owner at a time, all scheduled work respects the two hard barriers and off-branch prototypes earn no early credit. "
        "The three serial intervals are A, the overlapping phases B1 through S, and H. Only three early interfaces move effort across those barriers. `ED3.schema` moves work from L to B1 within the middle interval.",
        "",
        f"- A has {timing['a_work']:g} owner-days on its register, including D0 and I11. Only D0 is ready at entry and every A route ends at I11. "
        f"Those endpoints tie up one owner for {d0_i11_days:g} working days with the other four idle. Immediately after D0, only I0, ED12, ED13 and ED14 can start. "
        f"Even with fractional starts one owner must wait at least {wait:g} working days. This forces at least **{timing['idle']:g} idle owner-days** before the A receipt.",
        f"- `R3.mobile` and `I20.capture` follow each other and can transfer a total of `x` days into A (`0 ≤ x ≤ {timing['limit']:g}`). "
        f"`Q7.first_pair` lies beside them and can transfer `y` (`0 ≤ y ≤ {timing['beside']:g}`). "
        f"The two work intervals require at least `({timing['a_work']:g} + x + y + {timing['idle']:g}) / 5` and `({timing['middle_days']:g} − x − y) / 5` days. "
        f"Work and forced idle time require **{timing['prefix']:.1f} days** through S regardless of the transfer. "
        f"The A paths also require at least `max({timing['a_path']:g}, {timing['serial']:g} + x)` days before B1. "
        f"The sum of that path bound and the middle work bound is lowest at `x = {timing['split']:g}` and `y = {timing['beside']:g}`. H needs at least {timing['h_path']:.1f} days on its own path.",
        f"- With no transfer the continuous lower bound is **{zero:.1f} days ({zero / 5:.2f} weeks)**. Across all splits the bound is **{bound:.1f} days ({bound / 5:.2f} weeks)**, "
        f"or **{bound * 1.2:.2f} days ({bound * 1.2 / 5:.3f} weeks)** with uniform 20% growth.",
        "",
        f"**Constructive schedule.** With all effort on parents, half-day starts and five interchangeable owners, the [assignment solver](tools/m7_staffing.py) "
        f"reduces elapsed work from {staffed['fifo_days']:.1f} days in ready-queue order to **{staffed['optimized_days']:.1f} days ({staffed['optimized_weeks']:.1f} weeks)**. "
        f"The independently checked lower bound in this model is {staffed['lower_bound_days']:.1f} days. "
        f"{shorter}A takes at least {a_lb:.1f} days. Its {a_req_half} owner half-days including forced idle time require at least {(a_req_half + 4) // 5} half-days across five owners, and its longest path requires {timing['a_path'] * 2:g} half-days. "
        f"The middle needs at least {floors['B1-S']['lower_bound_days']:.1f} days in whole half-day slots and H needs {floors['H']['lower_bound_days']:.1f}. "
        "The previous bounds ignore packing or relax interface accounting. "
        "Run `python3 -ISB designs/tools/m7_staffing.py --json` for start, end and owner for every package. Times use half-days from M6 handoff.",
        "",
        "**Dispatch rules.** Compare FIFO, direct successor effort, longest path after the current package and the prior phase order with a median-duration bonus to R. "
        "Between A and H group ready work by phase. Prioritize the longest local path when phase effort exceeds five times its longest internal path. Break ties with the global remaining path. Otherwise use the remaining path, stopping at F through V1 and adding the job’s longest local path in the phase immediately before a rehearsal.",
        "",
        "Rank R and S together by global remaining path. Add the current duration for S or the searched bonus for R. Search bonuses from zero through the maximum S score in half-day ticks. "
        "For each finish keep the bonus with the earliest R readiness, breaking ties by earlier receipts and then smaller bonus. "
        "If no shorter finish reaches R as early, retry each adjacent R/S priority swap independently, selecting only ready jobs. "
        "Also replay the receipt calendar by swapping the first R/S start priority with each later R/S job in turn.",
        "",
        "Starting from the receipt order, try refitting the last 15 starts plus ties in Q, then R and S together, at their receipt bounds. "
        "Propagate deadlines backward, then try the earliest deadline first, breaking ties by longest duration and ID. Try owners in order, skipping equivalent free times. "
        "Limit each search to 10,000 partial assignments and replay dispatch after each fit. Retain the seed and each replay as candidates. "
        "If the middle still exceeds its lower bound, replay the Q allocation with one pair of priorities swapped at a time, within the 30 starts leading to the first owner gap or within the last 30 starts. "
        "Minimize elapsed days first, then prefer earlier cumulative receipts in phase order. "
        "Try to advance each rehearsal before S by refilling the same owner slots in that phase and its successor with ready jobs of equal duration. "
        "Use the earliest deadline first and preserve all other receipt deadlines.",
        "",
        "<a id=\"priced-interfaces\"></a>",
        f"**Sensitivity to early work.** Run `python3 -ISB designs/tools/m7_staffing.py --price-interfaces --json` to give all {len(PARTS)} interfaces owners. "
        f"Deduct {priced_ticks['Q7.first_pair'] / 2:g} days for `Q7.first_pair` and half a day for every other interface from their respective parents. "
        f"The interfaces take {priced['interface_owner_days']:.1f} of the same {total_days:,.1f} owner-days. "
        "Each interface and residual package needs at least one uninterrupted half-day. Owners can differ and switching costs zero. "
        f"The solver takes **{priced['optimized_days']:.1f} days ({priced['optimized_weeks']:.1f} weeks)** versus {priced['fifo_days']:.1f} FIFO. "
        f"For A, try building back from its receipt by longest path from the source, then longest duration and ID. This model adds {priced_a_extra_half} owner half-days in A. The A lower bound is {priced_a_lb:g} days. "
        "For a priced gap, work backward to find the prerequisites blocking the waiting job, then prioritize the chain together before repacking the tail. "
        "Rehearsal readiness in this assignment is " +
        ", ".join(f"{row['rehearsal']} on day {row['receipt_ready_day']:g}"
                  for row in priced["phase_receipts"].values() if row["rehearsal"]) +
        ".",
        "",
        f"**Lower bound across positive splits.** Work and forced idle time through S require at least `ceil(({a_work_half} + {mid_half} + {idle_half}) / 5) = {work_slots}` half-days. "
        f"If `R3.mobile` and `I20.capture` move `t` owner half-days into A, its paths require at least `max({timing['a_path'] * 2:g}, {timing['serial'] * 2:g} + t)` half-days. "
        f"`Q7.first_pair` moves `u` more beside them, at most {2 * timing['beside'] - 1:g}, because the rest of `Q7` keeps one. "
        f"The middle then needs at least `ceil(({mid_half} − t − u) / 5)` half-days. Combining the bounds requires at least {prefix_slots} half-days through S. "
        f"H requires at least {h_slots} half-days including the `L32 → L33.stet_schema → L34 → L35 → L36` chain. "
        f"The resulting floor is {priced['positive_split_lower_bound_days']:.1f} days.",
        "",
        f"A [separate checked assignment](tools/m7_positive_split.py) {proof} the {prefix_slots} + {h_slots} half-day bound. "
        "Each interface receives half a day from its parent" +
        (f" except for these allocations in days ({split_prices})" if split_prices else "") +
        f". The transfers total {split_deduct:g} owner-days. A takes {split_a:g} days. "
        f"The middle takes {split_mid:g} days with {split_idle:g} idle owner-day{'' if split_idle == 1 else 's'}. H takes {split_h:g} days. This gives **{finish:g} days** with no change in total effort. "
        f"V1–V4 are ready on days {v1:.1f}, {v2:.1f}, {v3:.1f} and {v4:.1f}. Verify actual interface costs before using this allocation.",
        "",
        "A pooled reserve alone implies no specific delay. These models omit external handoff waits, skill-specific availability, device queues and extra sign-off time. "
        "Reprice after preflight and prototypes before setting dates. Never sum overlapping durations.",
        "",
        "#### Five-owner receipt comparisons",
        "",
        "**When can a phase be checked?** Days below count from the M6 handoff in each five-owner schedule. "
        "Integration is the last finish in the phase, including separately assigned interfaces in the priced model. The receipt column takes the latest finish across that phase and all earlier phases. "
        "It assumes zero extra wait for review, hardware, retries or previous signatures. Each package supplies its own evidence. "
        "An exit waits for every named fixture and prior receipt, even if its lead package finishes early. A tie still requires ordered checks. "
        "Independent work may overlap those checks subject to the mandatory A and H barriers. These dates cover engineering work only. Before forecasting release, add actual qualification queues and account for every invalidated run.",
        "",
        "At a hypothetical 200 µs per tick, one uninterrupted [ten-year S47 run](m7-acceptance.md#qualification-protocol) alone needs 43.8 calendar days of raw serial time after its inputs freeze. "
        "P, Q and R each run one serial year. The ten years run only from the sealed S build. "
        "`SREPLAY v6.1` needs at least `210,240,000 B` (`~210 MB`) for an all-neutral ten years at the 3,600-tick chain cadence, or `~12.6 GB` at 60 ticks, before segment headers. "
        "64 workers can repeat those ten years (Exit 28) in **16.4 hours**, but only from 64 checkpoints that the candidate reproduces bit for bit. "
        "Those checkpoints come from one serial run of the same simulation revision. "
        "A failed stitch invalidates every later checkpoint and needs a new serial pass of up to 43.8 days.",
        "",
        "**Receipt lower bounds.** Reserve the H lower bound from the selected finish. Each prefix must fit its longest path and cumulative effort, "
        "including the part of every later job required by its latest possible start. Count shared descendants once. A matching allocation proves a minimum under this deadline. "
        f"Starting at day {a_lb:g}, divide cumulative work by five and round up to a half day. "
        f"The parent floors are day {parent_bounds['B1']:g} for B1 ({b1_work:g} owner-days), {parent_bounds['B2']:g} for B2 ({b2_cum_work:g}) and {parent_bounds['Q']:g} for Q ({q_cum_work:g}). "
        f"S has {len(s_terminal)} jobs with no S successor ({', '.join(s_terminal)}). Their lengths constrain the last window before `H.ready`. "
        f"The R floors are day {r_floors[0]:g} with parents and day {r_floors[1]:g} with priced interfaces. "
        f"The assignments reach R on day {r_parent_day:g} and {r_priced_day:g}"
        f"{', so neither R date is proven minimal' if r_parent_day > r_floors[0] and r_priced_day > r_floors[1] else ''}. "
        f"They reach S on day {s_parent_day:g} and {s_priced_day:g}.",
        "",
        "| Phase | Parent integration | Parent receipt | Priced integration | Priced receipt | Rehearsal |",
        "|---|---:|---:|---:|---:|---|",
    ]
    for p in PHASES:
        ready = staffed["phase_receipts"][p]
        split = priced["phase_receipts"][p]
        out.append(f"| M7-{p} | {ready['integration_finish_day']:.1f} | {ready['receipt_ready_day']:.1f} | "
                   f"{split['integration_finish_day']:.1f} | {split['receipt_ready_day']:.1f} | {ready['rehearsal'] or '—'} |")

    out.extend([
        "",
        "#### Five-owner comparison of phase effort and internal paths",
        "",
        "All interface effort stays on parents here. Paths use only dependencies within the phase. The local five-owner bound takes the larger of revised effort divided by five and revised path length, then converts days to weeks.",
        "",
        "| Phase | Packages | Original owner-days | Revised owner-days | Original path (days) | Revised path (days) | Local 5-owner bound (weeks) | Revised critical chain |",
        "|---|---:|---:|---:|---:|---:|---:|---|",
    ])
    for p in PHASES:
        keys = {k for k in phase if phase[k] == p}
        days = {k: packages[k]["baseline_days"] if k in packages else 0.0 for k in keys}
        prior = {k: packages[k].get("original_days", days[k]) if k in packages else 0.0 for k in keys}
        prior_cost = max(depths(edges, keys, prior).values())[0]
        total = sum(days.values())
        cost, path = max(depths(edges, keys, days).values())
        out.append(f"| M7-{p} | {len(keys & packages.keys())} | {sum(prior.values()):.1f} | {total:.1f} | "
                   f"{prior_cost:.1f} | {cost:.1f} | {max(total / 5.0, cost) / 5.0:.2f} | {' → '.join(path)} |")

    out.extend([
        "",
        "<a id=\"early-interfaces\"></a>",
        "## 3. Early interfaces",
        "",
        "Landing a neutral early interface unblocks downstream integration without closing the parent package's full acceptance gate.",
        "",
        "| Part | Phase | Prerequisites | Deliverable |",
        "|---|---|---|---|",
    ])
    for k, (p, refs, desc) in PARTS.items():
        out.append(f"| `{k}` | M7-{p} | {refs} | {desc} |")

    out.extend([
        "",
        "<a id=\"shared-file-order\"></a>",
        "## 4. Shared-file & schema landing order",
        "",
        "| Area | Required landing sequence |",
        "|---|---|",
    ])
    for k, parts in LANDINGS.items():
        out.append(f"| {k} | {' → '.join(parts)} |")

    out.extend([
        "",
        "- In `M7-B1`, `L1` alone bumps `Mesh::VERSION` from 19 to 20 and reserves optional streams, and `L7` populates those streams under the same v20 envelope.",
        "- `L11.skeleton_v2` reserves skeleton additions, `L11` implements the v2 skeleton and `L13` populates `Stretch`. `D3` writes `Zone` 34 and 35 and `I9` writes 36, in that order, `L3` owns `.svariant` v2 and `AK8` owns `Clip` v3. `Q1 → O10 → Q8 → FM1` serialize `Timeline`.",
        "- Freeze `Save::VERSION 3+` (`SPSL v2`) ten-section TLV framing at `CC1.save_tlv`. At P, `WS1` binds the Core save to `world_base.swb` and the journal root. At Q, `WK0` integrates Expansion sections, Pool 5 and `SRDL v1` `.srdelta` with the same envelope. At R, `NW4` completes `SymbolRemapTable` and declarative per-section upcasters. Layer 6 coordinates publication at explicit save boundaries.",
        "- Keep Core-M7 Kinds `83..=98` (`.sphysique`–`.sprefab`) and Expansion Kinds `64..=82` (`.seff`–`.sapphireugc v2`) + `SRDL` `.srdelta` sidecar producers isolated (open M6 gap `43..=63` unassigned); recook `.snav` v2 as v5 (and extend live M6 in-place kinds `.smoves v13`, `.sloc v3.1`, `.sscript v5`, `.sdialogue v5`) under `ED3.schema`.",
        "- Four high-contention non-serialized areas use upfront fixed slot/TLV reservation tables frozen in `D0`/`I0`/`L0` (`scene/pbr`/Group 0 `b25–32` [`AN1=@25, CC=@26, O5=@28, GI1=@29, O8+O17=@30, O6=@31, WL8=@32`, live M6 `@23/@24` untouched, M6 `@25` `screen_reflections` and `@26` `snow_trench` with its snow press and MH cover lattice isolated in the `G1` compat layout and retired before `AN1` and `CC` bind], `simulation.rs`/`TickReceipt`, `xtask/layers.toml`/`deny.toml`, and `sapphire_bench` modular suite registry), keeping `LANDINGS` at its 8 linear schema areas with zero extra DAG cycles or serialization edges.",
        "",
        "<a id=\"dependency-waves\"></a>",
        "## 5. Dependency waves",
        "",
        "Each row lists locally ready items within its phase after predecessors clear. Respect cross-phase prerequisites, the `M7-A` and `M7-H` barriers and the `S107.Q` receipt for LC1–LC17.",
        "",
        "| Phase | Wave | Ready work |",
        "|---|---:|---|",
    ])
    for p in PHASES:
        keys = {k for k in phase if phase[k] == p}
        by_wave = defaultdict(list)
        for k, (level, _) in depths(edges, keys, dict.fromkeys(keys, 1)).items():
            by_wave[level].append(k)
        for n, ks in sorted(by_wave.items()):
            links = ", ".join(f"[{k}](m7-plan.md#pkg-{k.split('.')[0].lower()})" for k in sorted(ks))
            out.append(f"| M7-{p} | {n} | {links} |")

    out.extend([
        "",
        "### Impact & scope-change closure",
        "",
        "Run `python3 -ISB designs/tools/m7.py --impact <IDs>` (read-only) for reverse dependencies, affected fixtures and reruns, milestone exits and `M7-A` protection checks. "
        "Add `--json` to get one report with the ordered checkpoints for each affected scenario. "
        "Use the consumer-first list to invalidate evidence and the producer-first list to retest. "
        "Confirm unaffected inputs at each receipt. The report does not schedule scarce owners.",
        "",
        "**[Campaign evidence](m7-campaign.md#qualification).** " + CAMPAIGN_RETEST,
        "",
        f"Mix any of the {len(M6_IDS)} inherited M6 inputs with M7 IDs, for example `--impact W10 ED12 --json`. "
        "The manifest’s `m6_consumers` maps each input to its declared direct M7 consumers. The report includes only requested inputs "
        "and adds their consumers to `roots`. Every directly impacted package in `roots` propagates its owned early interfaces into the impact closure (except any explicitly audited `M6_INTERFACE_EXEMPT` entries). "
        f"Follow the [M6 handoff](m7-plan.md#m6-handoff) for every input change. {M6_REVIEW}",
        "",
        '<a id="supporting-inputs"></a>',
        "#### Additional M6 evidence",
        "",
        "Use an upstream row ID from this table with `--impact` as well. "
        "The manifest keeps these review routes in `m6_support` apart from the frozen historical inputs. "
        "The listed owners start the review. A supporting row cannot confer readiness or create a scheduling edge.",
        "",
        "| M6 row | Start with | What to verify |",
        "|---|---|---|",
        *(f"| `{key}` | {', '.join(row['consumers'])} | {row['review']} |"
          for key, row in supporting_inputs().items()),
        "",
        "#### How to read the manifest",
        "",
        "Use `qualification.cases` for elapsed weeks, H offsets and staffing under the three player calendars. "
        "`qualification.gates` and `qualification.owners` bind the checkpoint evidence to work. "
        "The default is ten hours until a signed common decision permits another pace. "
        "Use `delivery.jobs` for active leads, helpers and working days, `delivery.receipts` for phase checks and `global_critical_path` for the path including signed content. "
        "For each package, `planned_days` includes all its interfaces. Sum `effort` across the individual jobs for the same total. "
        "The `baseline_critical_path` and `five_owner_*` entries retain the comparison models.",
        "",
        "The manifest maps work slices such as `UX5a` to their scheduled parent in `work_slices`. Named interfaces have separate prerequisites. "
        "The `finish_joins` map records which inputs must pass before a merge and which checks to repeat there. These inputs leave private starts unchanged. "
        "Package `exits` lists all linked scenarios’ exits. Use `applicable_exits` for direct receipts at their actual checkpoints. "
        "The exit `checkpoints` map lists new runs. Its optional `reviews` map points to prior evidence. "
        "The acceptance register marks extension owners after `+` and explicitly deferred inputs with `@phase`. The manifest resolves these into `scenario_early_subsets`. "
        "`scenario_reruns` adds fixture checks at the indicated checkpoints. Apply the clauses named by the receiving scenario. Use the latest source run on or before that checkpoint, including only its active nested fixtures. The JSON impact report resolves these in `fixture_runs`. Follow each nested source at its own `phase`. "
        f"The `exit_evidence` map separates `checkpoints` that need fresh runs from `reviews` of named earlier runs. Repeating a fixture in S does not reopen an earlier exit for an S-only change. All {len(packages)} packages remain in scope. Recheck `G1`–`G10` and device sign-off after any scope change.",
        "",
        track_summary(packages, delivery),
        "",
    ])
    return "\n".join(out)


# Dependency-only impact cannot establish that two sealed builds are the same.
CAMPAIGN_RETEST = (
    "Compare the sealed S build, H candidate and campaign lock independently. "
    "After a fix to the S build or the H candidate, repeat the affected S108 cells plus the sealed random sample, with at most two reruns per cell. "
    "Replacement signed S evidence invalidates the H wave. A changed campaign lock requires both full matrices, in order. "
    "Include both S108 arms and their independent follow-ups. Withhold Exit 62 if the comparison or required evidence is missing. "
    "Bind S123 to the corresponding campaigns. Recheck S125 with fresh S117–S124 evidence at Exit 65 on each affected build."
)


def impact_report(names, edges, packages, scenarios, exits):
    """Return one scope-change closure for the supplied work IDs, in receipt order."""
    return next(impact_reports([names], edges, packages, scenarios, exits))


def _fixture_copy(fixtures):
    """Each caller owns its nested lists. Only immutable IDs and phase names are shared."""
    return [{"scenario": row["scenario"], "phase": row["phase"],
             "fixtures": _fixture_copy(row["fixtures"]) if row["fixtures"] else []}
            for row in fixtures]


def _batch_order(edges, phase):
    """Prepare the release DAG once. Restrict it *after* finding the affected work.

    This is the same FIFO traversal as TopologicalSorter on the sorted subgraph.
    Receipts order the retest, but never propagate invalidation to unrelated work.
    """
    parents = release_barriers(edges, phase)
    children = {key: [] for key in parents}
    for child in sorted(parents):
        for source in parents[child]:
            children[source].append(child)

    def ordered(seen):
        active = seen | {"A.receipt", "H.ready"}
        left = {key: len(parents[key] & active) for key in active}

        # graphlib inserts a key and then its sorted parents. A source may
        # first occur in an earlier child's dependency list. Removing that
        # child changes the tie order, so filtering a full order is invalid.
        def first_reference(key):
            child = next((c for c in children[key] if c in active), key)
            return (child, 1, key) if child < key else (key, 0, key)

        order = sorted((k for k in left if not left[k]), key=first_reference)
        for key in order:
            for child in children[key]:
                if child in left:
                    left[child] -= 1
                    if not left[child]:
                        order.append(child)
        if len(order) != len(left):
            # Preserve the reference diagnostic on a malformed graph.
            return list(TopologicalSorter({k: sorted(parents[k] & active)
                                           for k in sorted(active)}).static_order())
        return order

    return ordered


def batch_text(names, encode):
    """Replay only immutable CLI output within one validated source snapshot."""
    repeated = {k for k, count in Counter(names).most_common(32) if count > 1}
    if not repeated:
        yield from encode(names)
        return

    def requests():
        seen = set()
        for name in names:
            if name not in seen:
                if name in repeated:
                    seen.add(name)
                yield name

    # Leave the first occurrence in place so a late bad ID is still
    # diagnosed in request order before the first byte reaches stdout.
    rows = iter(encode(requests()))
    cache = {}
    for name in names:
        if name in cache:
            yield cache[name]
        else:
            row = next(rows)
            if name in repeated:
                cache[name] = row
            yield row


def _write_impact_array(reports, output, *, encoded=False):
    """Validate the whole request list before emitting the first report."""
    first = True
    for report in reports:
        row = report if encoded else json.dumps(report, ensure_ascii=False)
        output.write("[\n" if first else ",\n")
        output.write(row)
        first = False
    output.write("[\n\n]\n" if first else "\n]\n")


def _validate_impact(requests, edges):
    """Check every requested ID before a preamble, preflight or result is emitted."""
    known = edges.keys() | {k for k, v in SLICES.items() if v in edges} | M6_IDS | supporting_inputs().keys()
    for names in requests:
        if not names or not names <= known:
            require(False, f"Invalid impact IDs: {sorted(names - known)}")


def impact_reports(requests, edges, packages, scenarios, exits):
    """Yield independent closures using one graph and evidence register per batch."""
    requests = [set(names) for names in requests]
    _validate_impact(requests, edges)
    inherited_index = m6_consumers(packages) if any(names & M6_IDS for names in requests) else {}
    support_index = supporting_inputs()
    edges = completion_dependencies(edges)
    reverse = defaultdict(set)
    for child, refs in edges.items():
        for ref in refs:
            reverse[ref].add(child)
    runs = fixture_runs(scenarios)
    checks = scenario_receipts(packages, scenarios, exits, runs=runs)
    links = [(eid, *link) for eid, row in exits.items() for link in checkpoint_links(row)]
    global_exits = [k for k, v in exits.items() if any(test.startswith("G") for test in v["tests"])]
    phases = PHASES + ["final"]
    affected_by = {}
    for sid in scenarios:
        owners = defaultdict(set)
        for k, receipt in checks[sid].items():
            for p in receipt["phases"]:
                owners[p].add(k)
        affected_by[sid] = [(p, owners[p]) for p in phases if p in owners]
    invariants = {test for eid in global_exits for test in exits[eid]["tests"] if test.startswith("G")}
    invariant_order = sorted(invariants, key=lambda k: int(k[1:]))
    part_owners = defaultdict(set)
    for key in PARTS:
        part_owners[key.split(".")[0]].add(key)
    campaign_consumers = set(CAMPAIGN_RECEIPT["consumers"])
    node_phase = {k: packages[k]["phase"] if k in packages else PARTS[k][0] for k in edges}
    foundation = {k for k, p in node_phase.items() if p == "A"}
    handoff = {k for k, p in node_phase.items() if p == "H"}
    # A single small retest need not build every release edge.
    shared_order = _batch_order(edges, node_phase) if len(requests) >= 16 else None
    del checks

    for names in requests:
        inherited = names & M6_IDS
        related = names & support_index.keys()
        explicit = {SLICES.get(name, name) for name in names - inherited - related}
        consumers = {k: inherited_index[k].copy() for k in sorted(inherited)}
        support = {k: deepcopy(support_index[k]) for k in sorted(related)}
        roots = explicit.union(*consumers.values(), *(row["consumers"] for row in support.values()))
        # Propagate owned early interfaces from every directly impacted root (explicit
        # packages AND direct M6 / supporting consumers), unless explicitly exempted.
        owned_parts = {
            part for name in roots for part in part_owners.get(name, ())
            if part not in M6_INTERFACE_EXEMPT or name in explicit
        }
        seen = reachable(roots | owned_parts, reverse)
        # Find affected work before adding the release gates. A common receipt
        # orders retests but cannot turn unrelated work into a dependent.
        if shared_order is None:
            phase = {k: node_phase[k] for k in seen}
            joined = release_barriers({k: edges[k] & seen for k in seen}, phase)
            order = list(TopologicalSorter({k: sorted(joined[k]) for k in sorted(joined)}).static_order())
        else:
            order = shared_order(seen)
        # Keep unchanged receipt inputs visible without invalidating them or
        # scheduling another Q run just because a later stream changed.
        campaign = [k for k in order if k in campaign_consumers]
        receipt = None
        if campaign:
            receipt = dict(CAMPAIGN_RECEIPT, consumers=campaign, requires=CAMPAIGN_RECEIPT["requires"].copy(),
                           unchanged_inputs=[k for k in CAMPAIGN_RECEIPT["requires"] if k not in seen])
        gates = {"A.receipt"}
        if not handoff.isdisjoint(seen):
            gates.add("H.ready")
        affected = {}
        for sid, by_phase in affected_by.items():
            dates = [p for p, owners in by_phase if not owners.isdisjoint(seen)]
            if dates:
                affected[sid] = dates
        evidence = {}
        for eid, checkpoint, sid, source in links:
            if source in affected.get(sid, ()):
                if eid not in evidence:
                    evidence[eid] = {"checkpoints": {}, "reviews": {}}
                append_evidence(evidence[eid], checkpoint, sid, source)
        # A later provider can require an earlier fixture at a new checkpoint
        # without changing the earlier receipt. List the two obligations separately.
        reruns = {}
        for sid, checkpoints in RERUNS.items():
            for checkpoint, sources in checkpoints.items():
                if checkpoint in affected.get(sid, ()):
                    reruns.setdefault(sid, {})[checkpoint] = sources.copy()
        yield dict(
            schema=1, requested=sorted(names), roots=sorted(roots),
            m6_consumers=consumers, m6_support=support,
            work_slices={k: SLICES[k] for k in sorted(names & SLICES.keys())},
            invalidate_consumers_first=[k for k in reversed(order) if k in seen],
            retest_producers_first=[k for k in order if k in seen or k in gates],
            campaign_receipt=receipt,
            finish_joins={k: deepcopy(join) for k, join in FINISH_JOINS.items() if k in seen},
            scenario_phases=affected,
            scenario_reruns=reruns, scenario_exits=list(evidence), exit_evidence=evidence,
            fixture_runs={sid: {p: _fixture_copy(runs[sid][p]) for p in dates} for sid, dates in reruns.items()},
            invariants=invariant_order.copy(), invariant_exits=global_exits.copy(),
            protected_foundation=not foundation.isdisjoint(seen), sign_off_exit="28",
            campaign_retest_if_changed=CAMPAIGN_RETEST,
            m6_handoff=dict(status="unverified", review_required=M6_REVIEW,
                            qualification_holds=M6_DEVELOPMENT_HOLDS.copy()),
        )


def impact(names, edges, packages, scenarios, exits):
    report = impact_report(names, edges, packages, scenarios, exits)
    checks = report["invariants"]
    print(f"Impact only. Recheck {checks[0]}–{checks[-1]}, Exit {report['sign_off_exit']} and final sign-off.")
    if report["work_slices"]:
        print("Package scope for work slices:", *sorted(set(report["work_slices"].values())))
    if report["m6_consumers"] or report["m6_support"]:
        for key, consumers in report["m6_consumers"].items():
            print(f"Direct M7 consumers of {key}:", *consumers)
        for key, row in report["m6_support"].items():
            print(f"Additional M6 review for {key}:", *row["consumers"])
            print(" ", row["review"])
        print("M6 handoff unverified.", report["m6_handoff"]["review_required"])
    print("Consumers first:", *report["invalidate_consumers_first"])
    print("Retest producers first:", *report["retest_producers_first"])
    print("Invalidate in the first order. Retest in the second, checking receipts and unaffected inputs at each gate.")
    receipt = report["campaign_receipt"]
    if receipt:
        print(campaign_receipt_text(receipt, f"retesting {receipt['consumers'][0]}"))
    for target, join in report["finish_joins"].items():
        print("Finish-only requalification:", finish_join_text(target, join))
    print("Scenarios:", *report["scenario_phases"])
    for sid, checkpoints in report["scenario_reruns"].items():
        for checkpoint, sources in checkpoints.items():
            print(f"Fixtures at {sid} ({checkpoint}):", *sources)
    print("Scenario exits:", *report["scenario_exits"])
    print("Invariant exits:", *report["invariant_exits"])
    print(report["campaign_retest_if_changed"])
    if report["protected_foundation"]:
        print("Protected M7-A foundation affected.")


def m6_input_statuses(source, external):
    """Read documentation markers only, including subparts sharing a parent row."""
    rows = {}
    wanted = set(external) | {_SUBPART_SUFFIX.sub("", dep) for dep in external}
    # Only LF delimits Git lines. A Unicode separator must not split a
    # marker from its caveat or create a synthetic second input row.
    for line in prose_lines(source):
        if not line.startswith("| "):
            continue
        cells = [c.strip() for c in split_table_cells(line)]
        # Other tables reuse IDs, e.g. W9 in the seven-column pipeline inventory. Only
        # the package tables have a size in the third column.
        if len(cells) < 5 or not M6_SIZE.match(cells[2]):
            continue
        key = cells[0]
        if key in wanted:
            require(key not in rows, f"Duplicate M6 input row {key}")
            # Some old status cells contain unescaped Rust pipes. Keep the entire tail.
            rows[key] = cells[2], "|".join(cells[4:])

    statuses = {}
    for dep in sorted(external):
        key = dep if dep in rows else _SUBPART_SUFFIX.sub("", dep)
        require(key in rows, f"Missing M6 input {dep}")
        size, status = rows[key]
        status = " ".join(status.split())
        if not status:
            statuses[dep] = "pending"
            continue
        # A sibling's marker (e.g. G1a) cannot satisfy G1b. For an entire split
        # package (e.g. A5), each subpart declared in the size cell must appear.
        parts = set(re.findall(rf"\b{dep}[a-z]\b", size)) or {dep}
        markers = set(re.findall(r"\*\*As built \(M6 ([A-Z]+\d+[a-z]?)(?:, [^)]*)?\)", status))
        if re.search(r"(?<!not )\bkilled\b|\bnot landed\b", status, re.I):
            statuses[dep] = "killed"
        elif re.search(
            r"\b(?:partial(?:ly)? (?:built|landed|implemented|implementation)|incomplete)\b"
            r"|\b(?:partial|pending|deferred)(?:\s*[:.*)]|$)", status, re.I
        ):
            statuses[dep] = "partial"
        elif not parts <= markers or not status.startswith("**As built (M6 "):
            statuses[dep] = "partial" if markers else "unknown"
        elif re.search(r"\b(?:not (?:done|built|proved)|owed:|left:|can't yet:)", status, re.I):
            # Historical caveats can be followed by later measurements in the same cell.
            statuses[dep] = "review"
        else:
            statuses[dep] = "as-built marker"
    return statuses


def git_env():
    """Keep the requested checkout authoritative even when called by a Git hook."""
    return {k: v for k, v in os.environ.items() if not k.upper().startswith("GIT_")}


def verify_engine(repo, external, *, stream=None):
    """Offline preflight of the historical pin. Never use HEAD as substitute evidence."""
    require("K3" not in external and M6_PENDING_GATES <= external, "M6_IDS drift vs killed/pending gate policy")

    def git(*args, on_failure=None):
        try:
            return subprocess.check_output(
                ["git", "--no-replace-objects", "--no-lazy-fetch", "-C", str(repo), *args],
                text=True, encoding="utf-8", stderr=subprocess.PIPE, env=git_env(),
            )
        except (OSError, subprocess.CalledProcessError, UnicodeError) as exc:
            if on_failure:
                raise SystemExit(on_failure) from None
            detail = exc.stderr.strip() if isinstance(exc, subprocess.CalledProcessError) else str(exc)
            raise SystemExit(f"M6 preflight failed in {repo} ({' '.join(args)}): {detail}") from None

    head = git("rev-parse", "--verify", "HEAD").strip()
    pinned = git(
        "rev-parse", "--verify", M6 + "^{commit}",
        on_failure=f"M6 preflight blocked. Pinned revision {M6} unavailable in {repo} (HEAD {head}). "
                   "Provide a checkout containing that commit. No HEAD fallback. Handoff unverified.",
    ).strip()
    require(pinned == M6, f"Expected pinned M6 revision {M6}")
    statuses = m6_input_statuses(git("show", f"{M6}:docs/m6-plan.md"), external)
    pending = {dep for dep, status in statuses.items() if status == "pending"}
    blockers = [f"{dep} ({status})" for dep, status in statuses.items() if status in {"killed", "partial", "unknown"}]
    require(not blockers, f"M6 preflight blocked at {M6[:9]}: {', '.join(blockers)}")
    require(
        pending == M6_PENDING_GATES,
        f"M6 pending gate mismatch at {M6[:9]}: expected {sorted(M6_PENDING_GATES)}, found {sorted(pending)}",
    )
    for rel, needle in M6_SOURCE_PINS:
        blob = git("show", f"{M6}:{rel}")
        require(
            any(line.strip() == needle for line in blob.splitlines()),
            f"M6 {M6[:9]} source pin drift in {rel}: expected {needle!r}",
        )
    review = [dep for dep, status in statuses.items() if status == "review"]
    print(
        f"M6 historical preflight only ({M6[:9]}, checkout HEAD {head[:9]}). "
        f"{len(external) - len(pending)} inputs with As-built markers, caveats to review {review}, "
        f"pending gates {sorted(pending)}, {len(M6_SOURCE_PINS)} source lines matched. "
        f"Release handoff unverified. D0 still requires {M6_TAG} evidence.",
        file=stream,
    )


def _both_staffing_summaries(packages, edges, phase, *, design_check=None):
    """Compute parent and priced five-owner schedules (and optional design check) concurrently."""
    # Pre-import m7_staffing before fork so parent and child share the compiled module.
    if __package__:
        from . import m7_staffing
    else:
        import m7_staffing
    use_fork = os.name == "posix" and hasattr(os, "fork") and (os.cpu_count() or 1) >= 2
    if use_fork:
        import threading
        use_fork = threading.active_count() == 1
    if not use_fork:
        if design_check is not None:
            verify_design_coverage(*design_check)
        return (
            m7_staffing.compare(packages, edges, phase, priced=False)[0],
            m7_staffing.compare(packages, edges, phase, priced=True)[0],
        )
    import pickle

    def _spawn(fn):
        r_fd, w_fd = os.pipe()
        try:
            pid = os.fork()
        except BaseException:
            os.close(r_fd)
            os.close(w_fd)
            raise
        if pid == 0:
            os.close(r_fd)
            for _, prev_r in children:
                os.close(prev_r)
            try:
                try:
                    payload = pickle.dumps((True, fn()), protocol=pickle.HIGHEST_PROTOCOL)
                except BaseException as exc:
                    payload = pickle.dumps((False, exc), protocol=pickle.HIGHEST_PROTOCOL)
                view = memoryview(payload)
                while view:
                    written = os.write(w_fd, view)
                    view = view[written:]
            except BaseException:
                pass
            finally:
                os.close(w_fd)
                os._exit(0)
        os.close(w_fd)
        children.append((pid, r_fd))

    children = []
    parent_res = None
    parent_exc = None
    child_results = []
    failed_worker = False
    try:
        _spawn(lambda: m7_staffing.compare(packages, edges, phase, priced=True)[0])
        if design_check is not None:
            d_pkgs, d_tracks = design_check
            # Run verify_design_coverage in a single child concurrently with staffing.
            _spawn(lambda: verify_design_coverage(d_pkgs, d_tracks, sources=None))
        try:
            parent_res = m7_staffing.compare(packages, edges, phase, priced=False)[0]
        except BaseException as exc:
            parent_exc = exc
        for i, (pid, r_fd) in enumerate(children):
            chunks = []
            try:
                while True:
                    part = os.read(r_fd, 65536)
                    if not part:
                        break
                    chunks.append(part)
            finally:
                os.close(r_fd)
                children[i] = (pid, None)
                _, status = os.waitpid(pid, 0)
                children[i] = (None, None)
            failed_worker |= bool(status) or not chunks
            child_results.append(b"".join(chunks))
    finally:
        for _, r_fd in children:
            if r_fd is not None:
                try:
                    os.close(r_fd)
                except OSError:
                    pass
        for pid, _ in children:
            if pid is not None:
                try:
                    os.waitpid(pid, 0)
                except ChildProcessError:
                    pass
    if parent_exc is not None:
        raise parent_exc
    require(not failed_worker, "Staffing or design worker exited without a result")
    unpacked = []
    for raw in child_results:
        ok, val = pickle.loads(raw)
        if not ok:
            raise val
        unpacked.append(val)
    return parent_res, unpacked[0]


def delivery_model():
    # Imported after graph definitions so isolated script and package mode agree.
    if __package__:
        from . import m7_delivery
    else:
        import m7_delivery
    return m7_delivery


def build_manifest(packages, gates, scenarios, global_checks, exits, edges, phase, external, *,
                   cp=None, timing=None, design_check=None):
    cp_days, cp_chain = cp if cp is not None else global_critical_path(edges, phase, packages)
    bound = (timing if timing is not None else five_owner_bounds(edges, phase, packages))["bound_days"]
    parent_sched, priced_sched = _both_staffing_summaries(packages, edges, phase, design_check=design_check)
    delivery = delivery_model().build()
    delivery_model().validate(packages, delivery)
    return dict(
        schema=3,
        delivery=delivery,
        qualification=m7_qualification.build(delivery,packages),
        source="m7-plan.md",
        baseline="Pinned M6 planning assumptions. Release handoff unverified.",
        inspected_revision=M6,
        m6_development_reference=dict(revision="b04f89ad8e1fe7f6fb8923bb4ec8050885b7c98d",
                                      observed=dict(Zone=31, Enemy=2, Foliage=7),
                                      writer_reference=dict(revision=M6_WRITER_REFERENCE,
                                                            observed=dict(Zone=31, Enemy=2, Foliage=8, Material=19, Mesh=18)),
                                      line47=dict(revision=M6_LINE47, previous=M6_WRITER_REFERENCE,
                                                  observed=dict(Zone=31, Enemy=2, Foliage=8, Material=19,
                                                                Mesh=18, TerrainLayers=4),
                                                  retained=dict(TerrainLayers=4), mesh_hang_byte=5,
                                                  mesh_cooker=8, checker=6, weather_document=5),
                                      line77=dict(revision=M6_LINE77, previous=M6_LINE47,
                                                  observed=dict(Zone=33, Enemy=2, Foliage=8, Material=20,
                                                                Mesh=19, TerrainLayers=5, WaterMesh=5),
                                                  retained=dict(TerrainLayers=5), mesh_hang_byte=5,
                                                  mesh_cooker=8, checker=9, weather_document=5,
                                                  closed=dict(N14="killed unbuilt at M6 line 77 (docs/m6-plan.md:850). Use N8b + N9.")),
                                      proposed=dict(Zone=34, Enemy=2, Foliage=9, Material=21, Mesh=20, WaterMesh=6),
                                      input_review="W10", pending=["N14"], qualification_holds=M6_DEVELOPMENT_HOLDS),
        m6_handoff=dict(verified_by=f"cargo --locked xtask --locked verify-m6-handoff --tag {M6_TAG}",
                        required_tag=M6_TAG, required_lock="m6_0_3_0_contract.lock",
                        review_required=M6_REVIEW),
        packages=packages,
        integration=m7_integration.build(sys.modules[__name__], packages, scenarios, exits),
        work_slices=SLICES,
        parts={k: dict(phase=p, requires=expand(d, comma=False), provides=v) for k, (p, d, v) in PARTS.items()},
        m6_inputs=sorted(external),
        m6_consumers=m6_consumers(packages),
        m6_support=supporting_inputs(),
        m6_pending_gates=sorted(M6_PENDING_GATES),
        spikes=gates,
        landings=LANDINGS,
        prerequisites={k: sorted(v) for k, v in edges.items()},
        finish_joins=FINISH_JOINS,
        campaign_receipt=CAMPAIGN_RECEIPT,
        release_barriers=dict(after_A="A.receipt", before_H="H.ready", campaign_receipt=CAMPAIGN_RECEIPT),
        estimate_revision=estimate_revision(packages, edges, phase),
        global_critical_path=dict(days=delivery["path"], weeks=round(delivery["path"] / 5, 2),
                                  chain=delivery["chain"], strategy=delivery["strategy"],
                                  content_days=delivery["content_days"], engineering_days=delivery["engineering_path"]),
        baseline_critical_path=dict(days=cp_days, weeks=round(cp_days / 5.0, 2), chain=cp_chain),
        five_owner_lower_bound=dict(
            days=round(bound, 3), weeks=round(bound / 5, 3),
            weeks_with_uniform_20_percent_growth=round(bound * 1.2 / 5, 3),
        ),
        five_owner_parent_schedule=parent_sched,
        five_owner_priced_schedule=priced_sched,
        phase_barriers={
            "after_A": "I11 and playable desktop + physical iOS and Android sign-off before any post-A merge. Its times wait for I20, by Exit 11",
            "before_H": BEFORE_H,
            "final": "All spike dispositions, exit evidence, repeated six-hour soak and ten-year world soak",
        },
        scenarios=scenarios,
        scenario_early_subsets=early_subsets(packages, scenarios),
        scenario_reruns=RERUNS,
        fixture_runs=fixture_runs(scenarios),
        invariants=global_checks,
        exits=exits,
    )


def sync_derived(outputs, *, write, expected=None):
    """Stage changes for atomic per-file replacement. Bind edited documents to their source bytes."""
    import secrets
    import stat

    def state(path):
        try:
            info = path.lstat()
        except FileNotFoundError:
            return None
        require(stat.S_ISREG(info.st_mode), f"Expected a regular file at {path}")
        return info.st_mode, info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns

    before, changes, staged = {}, {}, {}
    try:
        for path, text in outputs.items():
            before[path] = state(path)
            data = text.encode("utf-8")
            current = path.read_bytes() if before[path] else None
            if expected is not None:
                require(current == expected[path], f"Output changed during generation: {path}")
            if current == data:
                continue
            require(write, f"Stale {path.name} — run with --write")
            # Rename permission on the directory must not bypass a read-only file.
            if before[path]:
                require(before[path][0] & 0o222 and os.access(path, os.W_OK), f"Read-only output: {path}")
            changes[path] = data

        for path, data in changes.items():
            temp = path.with_name(f".{path.name}.{secrets.token_hex(12)}.tmp")
            with temp.open("xb") as stream:  # Exclusive creation respects umask for new files.
                staged[path] = temp
                if before[path]:
                    temp.chmod(before[path][0] & 0o777)
                stream.write(data)
                stream.flush()
                os.fsync(stream.fileno())

        for path, prior in before.items():
            require(state(path) == prior, f"Output changed during generation: {path}")
        # A later rename can still fail. A normal read-only run detects a mixed pair.
        for path in changes:
            os.replace(staged[path], path)
            del staged[path]
    except OSError as exc:
        raise SystemExit(f"Cannot {'publish' if write else 'check'} derived files: {exc}") from None
    finally:
        for temp in staged.values():
            temp.unlink(missing_ok=True)
    return bool(changes)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--write", action="store_true", help="Publish the M7 schedule, estimates, manifest and implementation register")
    group.add_argument("--impact", nargs="+", action="extend",
                       help="Compute read-only impact of inherited M6 inputs and M7 packages, interfaces or slices")
    group.add_argument("--impact-each", nargs="+", action="extend", metavar="ID",
                       help="With --json, emit a separate report for each ID in order, including repeats")
    parser.add_argument("--json", action="store_true", help="Emit impact data as JSON")
    parser.add_argument(
        "--engine", type=Path,
        help=f"Offline preflight of M6 {M6[:9]} in a local Git checkout. Does not certify release handoff.",
    )
    args = parser.parse_args(argv)
    if args.json and not (args.impact or args.impact_each):
        parser.error("--json requires --impact or --impact-each")
    if args.impact_each and not args.json:
        parser.error("--impact-each requires --json")

    defer_design = [] if not (args.impact or args.impact_each or args.engine) else None
    packages, gates, scenarios, global_checks, exits = parse(_defer_design_check=defer_design)
    edges, phase, _, external = graph(packages, gates, scenarios)
    if args.impact or args.impact_each:
        _validate_impact([set(args.impact or args.impact_each)], edges)
    if args.engine:
        verify_engine(args.engine, external, stream=sys.stderr if args.json else None)
    elif not args.json:
        print("M6 engine preflight skipped (supply --engine PATH). Release handoff unverified.")

    if args.impact_each:
        def reports(names):
            return impact_reports(([name] for name in names), edges, packages, scenarios, exits)

        names = args.impact_each
        if len(names) == len(set(names)):
            _write_impact_array(reports(names), sys.stdout)
        else:
            def encode(ids):
                return (json.dumps(row, ensure_ascii=False) for row in reports(ids))

            _write_impact_array(batch_text(names, encode), sys.stdout, encoded=True)
        return
    if args.json:
        report = impact_report(args.impact, edges, packages, scenarios, exits)
        print(json.dumps(report, indent=2, ensure_ascii=False))
        return

    cp = global_critical_path(edges, phase, packages)
    cp_days = cp[0]
    print(
        f"411 packages (240 Core + 171 Expansion), 42 tracks, 44 designs (D1–D44), "
        f"{sum(r['baseline_days'] for r in packages.values()):,.1f} baseline days "
        f"({sum(r['baseline_days'] for r in packages.values() if r['phase'] in CORE_PHASES):.1f} Core + "
        f"{sum(r['baseline_days'] for r in packages.values() if r['phase'] in EXPANSION_PHASES):.1f} M7-Q/R/S), {len(PARTS)} early interfaces, "
        f"{sum(map(len, edges.values()))} unique scheduling edges, parent-only comparison CP {cp_days:.1f} d ({cp_days / 5.0:.2f} w), acyclic"
    )
    print("38 spikes, 128 scenarios, 10 invariants, 66 exits — 100% package-to-scenario/exit coverage.")

    if args.impact:
        impact(args.impact, edges, packages, scenarios, exits)
        return

    timing = five_owner_bounds(edges, phase, packages)
    try:
        manifest = build_manifest(packages, gates, scenarios, global_checks, exits, edges, phase, external,
                                  cp=cp, timing=timing,
                                  design_check=defer_design[0] if defer_design else None)
    except (ValueError, OSError) as exc:
        raise SystemExit(str(exc)) from exc
    active = manifest["delivery"]
    print(f"Active {active['strategy']} · {active['effort']:,.1f} owner-days · "
          f"engineering path {active['engineering_path']:g} d · path with production {active['path']:g} d · "
          f"scheduled {active['days']:g} d before external waits and qualification.")
    derived = {
        D / "m7-delivery.md": delivery_model().render(active),
        D / "m7-qualification.md": m7_qualification.render(active, manifest["qualification"]),
        D / "m7-integration.md": m7_integration.render(manifest),
        D / "m7-estimates.md": m7_integration.render_estimates(manifest),
        D / "m7-manifest.json": json.dumps(manifest, indent=2, ensure_ascii=False) + "\n",
        D / "m7-schedule.md": render_schedule(packages, edges, phase, exits, manifest=manifest, timing=timing),
    }
    print("Release weeks before uncovered waits · " + " · ".join(
        f"{p} h {m7_qualification.span(c['release_weeks'])}" for p,c in manifest["qualification"]["cases"].items())
        + " · 15, 20, 24 and 25 require separate pre-lock approval.")
    changed = sync_derived(derived, write=args.write)
    print("Published derived files." if changed else "Derived files match the contracts.")


if __name__ == "__main__":
    main()
