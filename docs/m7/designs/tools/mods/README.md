# Portable mod manifests

[MD0 and MD2](../../subsystems/03-living-world/m7-d32-dualvm-modding-worldforge-presets.md) own the offline writer and one checked reader for `.smod` v2, with the v1 reader kept. Use that reader for install, inspection, mount, Continue, [world import](../world_transfer/README.md) and peer admission. Publish a manifest per physical target and resolve immutable companion content by full digest. User mods have no authority to change the release mount or its simulation root. [The fixture](manifest.py) here covers v1. The v2 format below is specified, not built.

## Kind 73

Use [D20](../../subsystems/05-ux-studio-and-liveops/m7-d20-studio-editor-hotreload-hardening.md) `SapphireBlob v1`, Kind 73, schema 1, one section with ID 1 at offset 128. Use raw slot 0 or a single zstd frame with ROM slot 2. Bound both stored blob and decoded section independently to 1 MiB. Require exact frame consumption, a maximum 1 MiB window and the existing table and decoded digests. The following is the complete decoded section in order. Integers are little-endian. There is no implicit padding.

| Part | Fields | Admission |
|---|---|---|
| Package | ID, exact version, default priority i32, capabilities u64, counts E, C and S as three u16 | ID is a u8 byte length 1–63 plus ASCII matching `[a-z][a-z0-9_]*:[a-z][a-z0-9_]*`. A version is three u16 values for major, minor and patch. Accept stable releases only. Bit 0 requires one guest. Clear every other bit. |
| E constraints | relation u8, ID, minimum and maximum versions | E ≤1,024. Strict order by relation then ID bytes. No self references. Relations 0 through 3 mean requires, load before, load after and incompatible. Use inclusive, nonempty intervals. Reject unrepresentable source ranges. |
| C common handles | logical asset ID[16], role u8, kind u8, schema u32, decoded length u32, BLAKE3[32] | Strict asset ID byte order. Role 0 selects a permitted, registered gameplay companion and its exact schema. Role 1 requires kind 0 and a schema equal to the WorldHostAbi major version, now 5. The guest module declares its minor version and the host checks it at instantiation. Accept 4 only through the compatibility bridge. Kind 0 here is a sentinel inside the handle. Never dispatch it as an AssetKind. |
| S permitted visual bindings | style ID[16], logical asset ID[16], kind u8, schema u32 | Strict order by style then asset ID. Bind all permitted styles and gameplay associations in the common data. Use only types that the kind reader proves are presentation-only for this binding. |
| Target | encoding family u8 | 0 exactly when S is zero. For texture variants use 1 for ASTC and 2 for BC7. Match the actual device, build and cook in the authenticated distribution record. |
| S physical roots | decoded length u32, BLAKE3[32] | Exactly one per visual binding, in the same order. Require EOF. |

Require 1–4,096 handles (C + S) and at most 4,096 references including all physical descendants. All asset and style IDs are nonzero. Asset IDs are unique across both tables within the manifest. Count every reference before deduplication. Limit each backing object to 1 byte through 128 MiB for both stored and decoded lengths, with aggregate stored and decoded limits of 1 GiB each per manifest. Apply stricter per-kind, profile and storage limits first. Use checked u64 sums and stream validation. Reject unknown roles, capabilities, tags, versions, targets and noncanonical order.

## Kind 73, schema 2

Specified, not built. [The fixture](manifest.py) reads decoded schema 1 sections only. Schema 2 is a table of sections. Rules, kernels and a guest are each optional, and one capability bit announces each. Schema 1 files still load.

The container is [D20](../../subsystems/05-ux-studio-and-liveops/m7-d20-studio-editor-hotreload-hardening.md) `SapphireBlob v1`: the 64 B header `<4sHBBIIQQ32s` with tag 73 and kind schema 2, then one 64 B entry `<IHBBQQQ32s` for each section. Sections are in ascending ID order and 64 B aligned. Padding is zero and there is no trailing data. The codec is raw (0) with dictionary slot 0 or a zstd frame (2) with dictionary slot 2. The whole stored file is at most 1 MiB and each decoded section is at most 1 MiB.

| Section ID | Content | Presence |
|---:|---|---|
| 1 | Manifest with the fields and order of schema 1 | Required |
| 2 | `RuleIr` | Exactly when mask bit 1 is set |
| 3 | `ExprRom` | Exactly when mask bit 1 is set |
| 4 | `SKRN` | Exactly when mask bit 2 is set |
| 5 | `STBL` | Exactly when mask bit 2 is set |

Any other or repeated ID is an error. In section 1 only the capabilities u64 gets new bits:

| Mask bit | Name | Meaning |
|---:|---|---|
| 0 | `has_wasm` | Exactly one guest handle |
| 1 | `has_rule_ir` | Sections 2 and 3 are both present |
| 2 | `has_sim_kernel` | Sections 4 and 5 are both present |

All other bits are 0. A bit and its sections or guest must agree in both directions. C + S may be 0 when bit 1 or 2 is set. Otherwise it is at least 1, as in schema 1. A guest handle has role 1, kind 0 and schema 5, the WorldHostAbi major version. Accept schema 4 only through the compatibility bridge.

- Section 2 is `u32 rule_count`, `u32 action_count`, `u32 op_count` and `u32 zero`, then `rule_count` 16 B `RuleDispatchEntry` rows, `action_count` 16 B `RuleActionOp` rows and `op_count` 8 B `PredOp8` rows. Section 3 holds the constants that these rows index. The row formats are the [rule rows](../../subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md#rule-rows) of D35 for `.sscript`, and the same [section checks](../../subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md#section-checks) run on both: counts, exact lengths, opcode at most 0x17, forward jumps only and at most 64 ops for a rule. Section 3 is an array of little-endian u64, and an action row selects each of them.
- Section 4 is `u32 kernel_count` and `u32 zero`, then a 64 B `SkernelHeader64` and its ops for each kernel. Each start is 64 B aligned. The section ends with the last op of the last kernel. Section 5 holds one borrow row for each kernel and the table schemas, if the package has tables, in the [`STBL` layout](../../subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md#stbl) of `.sscript`. The tables of all packages of a session together take at most 65,536 B on MC and 262,144 B on DA. A failed check of sections 2 to 5 is the [malformed-section error](../../subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md#section-errors).

The schema 2 gameplay digest is `BLAKE3("Sapphire/ModGameplay/2" || manifest prefix || for each present section 2 to 5: LE32(id) || LE64(decoded length) || decoded bytes)`. The prefix ends after the last visual binding, so textures for another target do not change the digest. Schema 1 files keep the domain string `Sapphire/ModGameplay/1` and their digests.

The writer always writes schema 2. The reader accepts schemas 1 and 2. An M7 reader that knows only schema 1 stops with "mod needs a newer version".

Before anything is registered, App Store and Google Play builds refuse bit 2, and refuse bit 0 unless the guest is on the approved list. Rules (bit 1) are data and are allowed. See the [D40 channel rule](../../subsystems/05-ux-studio-and-liveops/m7-d40-desktop-scaling-coop-liveops.md#channel-admission).

## Identity and backing

For schema 1, compute the gameplay digest as BLAKE3-256 of the ASCII bytes `Sapphire/ModGameplay/1` followed immediately by the decoded section through the last visual binding, excluding target and physical roots. The entire prefix is immutable for an ID and version. The chosen local style, encoded texture data, packaging, signatures and transfer bytes stay outside that digest. Include common gameplay properties such as collision and the normalized patch operations in typed common companions. Never move a gameplay effect behind a physical root.

For each handle hash the canonical decoded bytes. For a kind with one decoded section use its exact bytes. For multiple sections use the schema-defined canonical section order and concatenate each section ID u32, decoded length u64 and decoded bytes. Enforce the schema's section set and canonical representation. For a guest use the complete accepted portable module bytes before machine-local compilation. Bind required guest declarations, persistence layout and subscriptions in the module or typed common companions. Recompute every digest and length and validate the actual type, references and effective overrides. Reject nested manifests, Kind 82 as a companion, indirect code in data, unavailable dependencies and unapproved scripts. Apply D32 registration and aggregate resource checks before executing any guest.

The offline publisher verifies closure, then binds the full manifest and backing to signed distribution evidence. Cover publisher, package identity, target, build, policy and cook revisions, immutable object identities, exact stored lengths and hashes, types and decoded handles. Require trusted signatures and entitlement independently of the gameplay digest. Use existing content-addressed storage and kind readers. No per-mod archive reader or release `.spack` authority is introduced. Check [channel admission](../../subsystems/05-ux-studio-and-liveops/m7-d40-desktop-scaling-coop-liveops.md#channel-admission) again for every selected dependency and the effective overlay on each open.

## Texture subtrees

Keep one logical S binding for a texture. Its physical root names the whole texture or its resident tail. In the authenticated target inventory bind the complete [D14 J4](../../subsystems/02-rendering-and-world/m7-d14-dense-worlds-crowds-life.md) split after the tier cap, including cook policy, source generation and capped descriptor. For the same binding, BC7 1024² → 128² needs three children. ASTC 6×6 at 1056² capped to 528² with a 132² tail needs two. A whole 132² J4 texture needs none. Keep these differences outside the Kind 73 prefix and MD2 lock.

On publication, install and every reopen, read the typed tail and check its split against that descriptor. In S order require exactly one Kind 26 v2 `.smip` for each level from zero through `SapphireLevelsAbove − 1`. Check the [derived child ID](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/crates/sapphire_assets/src/texture_level.rs#L76-L79), parent ID, level, logical extent, format, block count, payload and exact stored and decoded lengths and digests. Reject gaps, duplicates, stale generations and surplus children. Check the full reference budget before sharing backing by digest. Pin the entire selected inventory through retirement even if a high mip is currently evicted.

## Exact lock

For new selections allow at most 64 versions per package in the solver and 200 selected packages. Each required version must fall inside its declared interval. Other relations apply only when the named version is present and in range. Place required providers first and respect all applicable explicit edges. Reject conflicts and cycles. Among ready nodes take the least effective priority, then BLAKE3 of the ASCII ID bytes without length, then the ID bytes.

Encode the lock as a u16 count followed by ordered rows of ID, exact version, gameplay digest[32] and effective priority i32. Zero entries occupy two bytes. The maximum is 21,202 bytes. Bind these bytes with profile, ABI and resolved overlay inputs under the save dependency manifest and peer and world identities. Keep physical inventory evidence separately. Verify the lock against a target-filtered catalogue. Report missing or changed ID and version, ambiguous candidates and inconsistent order. Never rerun version selection on Continue. A user-requested migration requires a validated source-to-destination conversion and a new save generation. Preserve the old generation and its pinned backing until retirement.

## Offline checks

Run `python3 -B designs/tools/test_m7_mod_manifest.py` from the repository root. [The fixture](manifest.py) checks one decoded section using single-chunk BLAKE3 vectors, MC guest counts, a small trusted table of decoded types and a synthetic migration receipt. Short raw mip vectors use parent and level as the child key, a generation marker and equal stored and decoded lengths. It consumes version choices and independent type verdicts. It does not implement PubGrub, the outer codec, signing, native kind readers, a guest runtime or durable save migration. [World transfer](../test_m7_world_transfer.py) uses the same reader and lock bytes.
