# The Alley of Ovens

**Does covering a baker’s stall help the next generation?** In one week it does. Change the order of two deliveries and exactly the same favor can cost the business six coins and close the alley to the baker’s adult child.

This is a self-contained M7 [LC16](../../m7-native-life.md#settlements) experiment. The people, prices, schedules and charter belong to this fictional district. The [owner model](street.py) lets residents change a public institution. The [native control](main.rs) accelerates two finite calculations inside that process. Neither is an engine implementation.

## Try the two weeks

Open [Alley of Ovens in the Valley lab](../../m7-valley-lab.html#alley). Cover both nights and watch the signatures move. Cross out one signer to check whether a fresh assignment is possible. Or try the same choices from the workspace root with Python 3.9+.

```sh
play=designs/tools/bylaw/play.py
python3 -ISB "$play"
python3 -ISB "$play" --cover both
python3 -ISB "$play" --stops IICWCW
python3 -ISB "$play" --stops IICWCW --cover both
python3 -ISB "$play" --cover ask
python3 -ISB "$play" --cover ask --keeper ro
python3 -ISB "$play" --cover ask --keeper ro --training pass
```

The baker has six orders for the inn, clinic and weavers. Each evening one pie goes out. Each frontage receives two in all. A toll road takes 21 minutes. The pie stays hot for 12. The alley takes five but municipal law closes it to market traffic after dusk. During the trial, a clerk can issue a pass for one actual order. A courier may take the road or decline.

You can take the till on evening four, five or both. Each shift earns one coin and spends an evening you could have kept for a friend. Without help, the baker reaches the gate 35 minutes after dusk. With help, it takes 15. The witnesses change shifts at minute 30. The second bell sounds at minute 60. Both passages satisfy the same safeguards.

| First week | Inn | Clinic | Weavers | Jun’s order | Money left in shop |
|---|---|---|---|---|---:|
| Keep both evenings | Mira, Oran | Oran, Mira | Tavi, Ana | Cold by road | 48 |
| Work both | Mira, Oran | Oran, Tavi | Mira, Ana | Hot by alley | 50 |
| Work just the fourth | Mira, Oran | Oran, Tavi | Tavi, Ana | Hot by alley | 51 |

In the first two rows the same four people sign the same number of times. Only the links between witnesses and customers differ. The first row has enough witnesses for 90 days. Losing Mira would leave only Oran to speak for both the inn and clinic. The second row can still assign three different witnesses after any one person withdraws. That qualifies it for a lasting rule.

Tin, the current keeper, weighs the clinic’s request against the sleep lost by neighbors. The keeper can accept the recommendation, limit it to one season or refuse. Try `--vote season` and `--vote refuse`. The next pie is worth six coins hot or three cold, with a further one-coin toll on the long road. **An eligible proposal never opens the gate on its own.**

Twenty-one years later, Jun takes the courier’s job and a different keeper holds office. Only a fresh notice tells Jun which shortcut is available. Use `--no-notice` or `--curfew`. If Ro held the original hearing, the lasting rule also requires cloth. Jun can spend a shift and one cloth on a lesson. With `--training fail`, the practice wrap comes loose. Success allows Jun to use another cloth on the actual delivery.

In the second week, `IICWCW`, the same two shifts turn a lasting rule into a temporary one. The shop ends with six fewer coins than if you left those evenings free. Two paid for your time and four went on lost margin.

## How much can the player know on evening four?

The [suggestion](play.py) uses only three signed public filings and today’s customer. It assumes the posted rota, exactly two ordinary visits per frontage, the same filings through the end of the trial, Tin’s published priorities, a willing helper, successful enactment and a lawful, informed later delivery. Its objective is **final shop cash**. It does not value your own wages or leisure. The player can choose independently.

Name the stops `a b c d e f`. In the ordinary week the witnesses are `Mira Oran Oran Mira Tavi Ana`. If `b = c`, no shift arrangement can make Oran into two people. Otherwise a single frontage lacks a second witness exactly when `a = d`. A pair can be short only when `{a,d} = {b,c}`, since only Mira and Oran can each cover two stops. All three frontages have four witnesses together.

Offer help **only on the fourth evening**, only if `b ≠ c` and one of those two shortages occurs. The witnesses become `Mira Oran Oran Tavi Tavi Ana`. The new risks are `d = e` or `{d,e} = {b,c}`. If `a = d`, that stop has already had both visits and cannot equal `b`, `c` or `e`. If `{a,d} = {b,c}`, the two remaining orders must both go to the third stop. Both risks are excluded. One shift is then the cheapest way to earn four coins of later margin. In all other cases keep the evenings free.

[The test](../test_m7_bylaw.py) plays all 90 schedules, four fixed choices and the suggestion. The outcomes count schedules, without assuming any probability distribution.

| Choice | Lasting rules | Paid evenings across all schedules |
|---|---:|---:|
| Neither | 48 | 0 |
| Fourth | 48 | 90 |
| Fifth | 0 | 90 |
| Both | 48 | 180 |
| Follow the suggestion | **72** | **24** |

* Comparing both against neither, 24 gain a lasting rule, 24 lose it and 42 keep their outcome. The net cash changes are +2, −6 and −2 respectively.
* The suggestion matches the hindsight maximum on every schedule and totals 4,584 coins across independent runs. A policy remembering only the first three customer counts and the current stop reaches at most 4,542, even with perfect foresight for evening five. Group schedules by those counts and current stop. For each possible fourth-evening action, sum the best fifth-evening outcome in each schedule. Take the larger sum per group, then add across groups. The witness totals through evening three are constant.
* The guarantee ends when its assumptions fail. A missing filing disables the prompt. On the first itinerary a later curfew loses the one coin spent on help without earning a later benefit. Never consult a future appointment to improve today’s suggestion.
* There are 33 distinct public questions in the lab. In 12 of them helping on night four can lead to either outcome, yet the best action is unambiguous. In `ICWCWI` and `ICWCIW` the shop keeps 52 coins by declining help. Paying for that single shift leaves 47 in the first week and 51 in the second. The two weeks look identical when the choice is made.

## From a completed delivery to a new rule

1. [Market](market.py) checks the particular seller, customer, load, funds, labor, willingness, equipment and alternatives. One transfer settles only after a real choice. The first seller knows how to wrap a tray. Jun has to learn. The accounting uses 196 coins, 32 prepaid bakes, 13 cloths and 12 lamp charges. Pies are baked fresh. A failed lesson spends cloth. Guide, helper, street, toll, payer and shop accounts never share a coin. The test exercises every load including the full six protections.
2. [Street](street.py) binds a permit to the issuing office, full scope and tenure, day, carrier and exact order. A departure consumes the evening. A skipped opening expires. Only a completed trial with a directly observed and identified traveler can yield the designated witness’s proof. Require a voluntary public filing at the next morning close, a matching act and a current native root. One act has at most one filing. Hearing a story, choosing a route or holding a permit supplies no proof.
3. The clerk checks the [SO1](../../subsystems/03-living-world/m7-d23-emergent-social-life-sim.md) table index separately from the 13-bit slot and all 35 generation bits. The fixture starts at generation 65,537. Bit 63 belongs only to the private revocation word. Copies, guest tokens, stale generations and reused testimony fail. A withdrawal precedes a competing decision. Missing required backing suspends the hearing. A damaged step is neither a favorable trial nor an automatic veto. A separate, competent inspector’s final publicly backed finding can bar a profile. The review itself is an input. No charge, fine or arrest is generated.
4. One [GP1](../../subsystems/03-living-world/m7-d34-composable-politics-geopolitics-mandates.md) municipal seat controls the prospective policy in this charter. At reading and serial enactment compare day, full office and scope, docket serial, prior law generation, evidence, demand and selected terms. A refusal leaves the previous law in force. A replacement holder invalidates an uncommitted signature. Exhaustion refuses admission before opening a pending decision. The authorized keeper can also repeal prospectively.
5. The first 90 days use the seasonal mask including all permanent permissions. Day 97 is already outside the first season for a day-seven enactment. Only the standing mask applies then. A new appointment within the same jurisdiction preserves the law. A cession invalidates its use, slate, permit and notice. A later withdrawn witness loses support in later hearings. Earlier earnings, the completed act and the enacted law remain intact. A new decision is required to change the rule.
6. Route planning needs the traveler’s own delivered notice for the current interval. Admission checks the actual load and law again, with gate staff, higher prohibitions and physical clearance. At an engine boundary, convert this profile’s result into one municipal lane before the usual [PL2](../../subsystems/03-living-world/m7-d29-polities-law-runtime-settlements.md) precedence and [SL2](../../subsystems/03-living-world/m7-d33-second-life-everyday-society.md) access checks. These two 64-bit policy masks describe loads, whereas `DeonticLayer64` packs 32 statutes. They cannot be overlaid.

The [offline Studio export](studio.py) replays 360 schedules and choices plus 90 prompts. It publishes only the configured demonstrations, publicly signed stops, a hypothetical assignment for each single absence, the actual decision, wages and diagnostic shop balances. The omitted signer test always concerns the hearing. Studio cannot issue a pass or rescind an ordinance.

## Why 64 loads fit in two words

Each bit in a six-bit profile means, in order, one parcel, a cloth wrap, a hired guide, an enclosed lamp, arrival before the second bell and a municipal cleaning fee. This charter extends a favorable filing with protections `p` to loads `x` carrying at least those protections, `p & x = p`. A final adverse finding at `h` bars profiles with `x & h = x`. These are rules of legal analogy. They make no prediction about whether any particular precaution will work.

For each profile, make a bipartite graph from three frontages to their distinct qualifying witnesses. The seasonal test is [Hall’s condition](https://doi.org/10.1112/jlms/s1-10.37.26). For every nonempty set of frontages S the neighbors must number at least |S|. Necessity follows by counting. For sufficiency, take a maximum matching that misses a frontage. Walk alternating edges from it through witnesses and back to their matched frontages. A free witness would enlarge the matching. Otherwise every reached witness is matched to a different reached frontage other than the start. The reached frontages have too few neighbors.

To survive any one witness’s removal, every test needs at least |S| + 1. A tight set would fail upon losing any member of its neighborhood. A surplus of one passes the original tests after every individual loss. Rematching is allowed. Related people or a common cause could disrupt several witnesses together. The charter tests individual loss only.

[The compiler](hall.rs) accumulates profiles in parallel.

* Group verified rows by exact witness. OR each case’s supersets into its frontage word. For each of the seven nonempty frontage subsets form the union word m for this witness. From high threshold to low, accumulate `T[k] |= T[k−1] & m`, ending with `T[1] |= m`. At each bit the old threshold plus this witness gives exactly the next threshold. Descending order counts the person once.
* Intersect the seven required words per term. Remove adverse subsets using the reversed superset word for `63−h`. The results are upward closed and standing implies seasonal. Display just their subset-minimal profiles. Six additional later, wrapped trial loads can give two incomparable minimal profiles, 3 and 17.
* Use 19 threshold words (152 B), three frontage words (24 B) and 512 B of read-only masks. At most 228 threshold updates cover 12 witnesses. Validate every row even if nothing could pass. When all positive loads share one profile, only the common graph and the empty graph can occur. Evaluate the matching tests once.

Across all 4,096 labeled three-by-four graphs at one profile, 971 lack an assignment, 2,116 pass only for a season and 1,009 qualify for standing. Among 6,864 distinct graph pairs with identical counts per person and per frontage, 216 differ between no permission and seasonal eligibility and 360 between seasonal and standing. The [Python model](policy.py) intersects the witness sets of all distinct triples. An empty intersection on a nonempty family means no person is indispensable.

## A keeper can narrow the rule

Each public applicant has one exact feasible load. The [fixture](play.py) posts three requests. Scores give this season and incremental later benefits separately. Deduct two points for an unwrapped load, two for extra parcels and one after the bell. Ro doubles these disturbances. These authored preferences approximate a political choice. They cannot allocate shared supplies, determine willingness or certify actual safety.

| Load | Demand now, later | Tin’s net | Ro’s net |
|---|---|---|---|
| 17, one parcel before the bell | 5, 3 | 3, 1 | 1, −1 |
| 19, additionally wrapped | 2, 2 | 2, 2 | 2, 2 |
| 3, wrapped with no timing promise | 4, 3 | 3, 2 | 2, 1 |

The ordinary six trials create no authority for load 3. With the standing evidence, Tin’s preferred score is eight. Ro’s is five. Ro wants plain early packages this season but only wrapped ones later. The two preferences lead to different career choices even with identical testimony.

Represent the two terms as a seven-bit cube. Bit 6 means this season. Opening a vertex forces all supersets, including this season whenever standing is selected. A candidate must be inside the legal envelope. Maximize the sum of scores on its open vertices. Among equally good policies choose the smallest by inclusion.

**Full control.** [Maximum closure](https://doi.org/10.1287/mnsc.22.11.1268) on 128 vertices uses 448 upward covers. Send positive weights from a source and the magnitudes of negative weights to a sink. Put capacity one above all positive weight on each upward edge and each forbidden vertex’s edge to the sink. Closing everything costs the total positive weight, so an optimum crosses none of those edges. Its cost equals total positive weight minus earned score. The [Python control](policy.py) computes the flow directly.

**Smaller calculation.** The [Rust implementation](council.rs) removes all illegal or zero terms. A legal vertex forces only legal vertices. Keep the positive and negative occurrences separately, even on duplicate requests. A positive occurrence implies each negative occurrence above it. The resulting bipartite graph needs only those comparable pairs. No other edge needs a stored forward capacity.

1. Every legal policy gives a cut by keeping its open terms. Every implication holds. Conversely, take the upward closure of the selected positives of a finite cut. Every cost it incurs is already paid by that cut. The closure may pick up free benefits or shed unforced costs. Therefore the best scores coincide.
2. When no augmenting path remains, the source-reachable set is a minimum cut. Every minimum cut saturates its outgoing edges and has zero incoming flow, so no residual path can cross it. The reachable set lies in every optimum. Expanding its positives upward therefore produces the unique inclusion-minimal best policy. Unscored permissions appear only when forced. A full tie leaves the gate closed.
3. At most 12 requests produce 24 terms with signed magnitudes up to 127. With P positive and Q negative terms, `PQ ≤ 144`. Store one byte per possible reverse payment and four 24-byte arrays for unpaid amounts, vertices, predecessors and queue. That is **240 bytes**. Inputs, result, stack and optional proof are separate. Total positive score is at most 3,048. Total flow cannot exceed `127 min(P,Q) ≤ 1,524`. Each augmentation increases flow by at least one. Each search touches at most 24 vertices and checks at most 288 directed pairs.
4. Each edge value stays within the original positive endpoint’s capacity, at most 127. A simple augmenting path can only add the endpoint’s unspent balance or a payment being transferred off another edge of that endpoint. This bounds each byte even while rewriting the path backwards. No temporary endpoint sum is stored in a byte.
5. Optional worker preparation returns **144 private bytes**. A fresh reader rebuilds the endpoint order, validates padding, incidence and both balances for every payment, and checks for any residual augmenting path. It then reconstructs the minimal optimum. An alternative maximum flow is valid. Recompute on failure if funded, otherwise hold the decision. Even a valid proof supplies no binding, disclosure, current revision or municipal authority.

## Reproduce

All commands run from the workspace root with the standard libraries. The default Python suite runs without a compiler. Supply only a trusted local executable for `--native`. The test record layout is private to this experiment.

```sh
out=$(mktemp -d)
src=designs/tools/bylaw
oracle=designs/tools/test_m7_bylaw.py
python3 -ISB "$oracle"
python3 -ISB "$src/studio.py"
rustfmt --edition 2021 --check "$src/main.rs" "$src/bench.rs" "$src/bench_council.rs"
for opt in 0 3
do
  for checks in yes no
  do
    rustc --edition=2021 -D warnings -C opt-level="$opt" -C overflow-checks="$checks" \
      -C llvm-args=-fp-contract=off --test "$src/main.rs" -o "$out/tests"
    "$out/tests" --test-threads=1
    rustc --edition=2021 -D warnings -C opt-level="$opt" -C overflow-checks="$checks" \
      -C llvm-args=-fp-contract=off "$src/main.rs" -o "$out/bylaw"
    "$out/bylaw"
    python3 -ISB "$oracle" --native "$out/bylaw"
  done
done
rustc --edition=2021 -D warnings -O -C overflow-checks=yes "$src/bench.rs" -o "$out/hall"
rustc --edition=2021 -D warnings -O -C overflow-checks=yes "$src/bench_council.rs" -o "$out/keeper"
for run in 1 2 3 4 5
do
  "$out/hall"
  "$out/keeper"
done
```

The 11 Rust tests passed in all four builds. The 15 Python tests passed on 3.9.6 and 3.15.3. The latter checked every build. To intentionally update the projected data after inspecting changes, run `python3 -ISB designs/tools/bylaw/studio.py --write`.

* The matching control searches for explicit triples after every single deletion. Two sweeps of 4,096 graphs, 4,096 load and harm pairs and 4,096 mixed slates cover 1,048,576 profiles. The keeper control enumerates subsets of all legal positive terms on 8,192 slates, reverses the request order, checks payment proofs and verifies a case requiring rerouting. A fully occupied test with saturated payments rejects all 1,152 single-bit mutations.
* The [byte comparison](../test_m7_bylaw.py) sends 2,053 valid and 134 malformed 128-byte records through [the driver](main.rs). An additional 360 records rebuild the inputs from public Studio signatures and the same keeper weights. Each 40-byte response includes status, net score, both eligibility masks, both recommended masks and zero padding. A short final record fails the stream. The Python suite also checks 288 combinations of work, keeper, vote, training, notice and curfew, replay equality, account balances and all 1,800 example assignments or impossibilities in the [Studio projection](../valley/studio/bylaw-data.js).

## Capacity and boundaries

The offline desk admits one street, at most 12 dated trial openings, 12 combined favorable or adverse rows, 12 public applicants, one pending reading, three enacted ordinances and 16 total delivery attempts. A hearing closes before day 31. Reject over-capacity actions as a whole. One public measure uses 16 bytes for masks alone. No engine pool, persistent layout or authority is added.

The matching and choice stages can reuse scratch sequentially. In a separate arm64 library build using `rustc --edition=2021 --crate-name bylaw --crate-type lib -D warnings -O -C overflow-checks=yes --emit=asm` on [main.rs](main.rs), the matching frame used 320 B. Choice and preparation used 368 B each, verification 384 B, with up to another 16 B in normal helper calls. These isolated frames exclude callers, proof retention, staging and any platform-specific unwind or failure path.

Reserve complete office, docket, document, direct-root, disclosure, session, supplier, payment, notice and withdrawal records separately. Account for undo and the preimage of every authorized change. Hold unresolved mandatory backing and reject unfunded proposals before signing. Liveness and disclosure of owner facts are trusted inputs here. The Python records model immutable serial prefixes and private scenario replay only. Full save recovery, hostile input authentication, multiple concurrent districts, live agency scheduling, general deontic conflicts and human playtesting remain open. The 21-year interval holds everything else fixed and does no background economic simulation.

## Timings on one host

ARM64 macOS, rustc 1.99.0, LLVM 23.1.1, optimized with overflow checks. Values are **nanoseconds per complete arithmetic query**, median of five process medians. Both benchmarks store and compare every result outside the input generator. Timings include writing results. The optional preparation also writes the full proof. Validation of public inputs at their owners, sorting filings, playback, scheduling, copying between workers, persistence, rendering and gameplay are excluded.

[Eligibility](bench.rs) compares the threshold words against an explicit 64-entry table of packed witness sets propagated by subset zeta transform. Both validate input and recognize early exits and common profiles. Eleven pairs per process alternate order after a warmup. Each batch repeats 128 slates 128 times. All 440 paired batches agreed and the threshold version finished first in all 440.

| Input | Packed sets | Threshold words |
|---|---:|---:|
| Empty | 2.33 | 2.04 |
| Two filings | 2.46 | 2.16 |
| Six with the same safeguards | 11.39 | 8.01 |
| Six with variable safeguards | 126.58 | 15.82 |
| Twelve, one frontage absent | 14.84 | 11.29 |
| Twelve distinct witnesses | 129.92 | 33.46 |
| Ten favorable, two adverse | 127.04 | 21.91 |
| Fully barred | 8.76 | 6.32 |

[Choice](bench_council.rs) rotates four variants over 20 batches per process after a warmup. Each batch repeats 128 slates 32 times. Entries show the median and the median of the five per-process p95s of batch means. These are warm queries on recurring inputs. No tail estimate for individual queries or device performance follows.

| Public requests | Unseeded | Direct | Prepare | Verify |
|---|---:|---:|---:|---:|
| Three in the alley | 12.42 / 12.92 | 10.32 / 10.78 | 10.87 / 11.12 | 13.77 / 14.51 |
| Twelve nonnegative | 67.76 / 69.92 | 47.02 / 50.10 | 47.36 / 51.96 | 50.55 / 53.87 |
| Twelve scattered | 428.82 / 466.54 | 301.83 / 317.69 | 299.34 / 342.07 | 180.02 / 192.55 |
| Twelve concentrated on four loads | 484.13 / 518.77 | 315.16 / 328.52 | 313.40 / 328.53 | 195.29 / 202.67 |
| Equal costs now, benefits later | 279.98 / 284.70 | 67.98 / 71.84 | 67.25 / 71.80 | 87.33 / 90.60 |
| Same weights, terms reversed | 92.73 / 96.50 | 31.43 / 32.48 | 32.05 / 32.57 | 34.83 / 35.21 |
| Twelve incomparable loads | 91.98 / 95.98 | 92.69 / 104.20 | 91.44 / 101.58 | 143.97 / 146.67 |
| Exactly one implication to a cost | **98.44 / 100.93** | **142.91 / 149.16** | 139.48 / 143.21 | 131.95 / 138.09 |

Direct and preparation skip all payments if every benefit shares a required bit absent from all costs. Otherwise they first exhaust direct payments in row order. Each step saturates a benefit or cost. No flow means no comparable pair. Exhausting all benefits leaves the source alone. In other cases run the full residual search, including reverse edges. The unseeded control starts its searches at zero flow. All variants return the same minimal optimum.

**Keep the exceptions visible.** One implication can make direct pay for two scans of most pairs. Unseeded won that test. A prepared proof can move work off the serial path on mixed workloads if already available. Preparing and checking it costs more total work here than a direct calculation. Recompute the small market decision locally. Obtain a live distribution and measure the complete commit before adopting a variant.
