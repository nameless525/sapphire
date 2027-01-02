# Sapphire M7 · What can a player still do?

[Fieldbook](m7-fieldbook.html) · [Try an afternoon](m7-afternoon.html) · [Explore the Valley](m7-valley.md) · [Paired timings](m7-kernel-delta.md) · [Reproduce the work](m7-checks.md)

A player gives a gangway back one tick early. The keeper sends a worker across from the other shore. **Two workshops miss their deliveries.** Could a clerk have warned you? What would the town have to change to keep both workshops available? Who would have to wait?

M7 can ask these questions of an executable model. This guide collects the findings worth carrying into the engine. All five pillars have design changes and working experiments. The [fieldbook](m7-fieldbook.html) covers every design, including the questions that remain unresolved. These are M7 reference implementations, offline Studio studies and development-host results. Engine integration, validation on target devices and player trials remain open.

**When building M7**, find the lead, helper assignments and handoffs in the [8/30/4 delivery plan](m7-delivery.md). Open the [implementation register](m7-integration.md) for the package obligations, tests, timings and exit checkpoints. The [campaign comparisons](m7-campaign.md#research-visits) show which decisions to keep observable when the live world replaces a fixture.

## Three minutes in the Valley

1. In [Gate](m7-afternoon.html#gate), compare **516 ticks** and **One tick later**. Look at the order in which the two shores get the deck. Try **Limit each delay**. Then choose **Fewer people waiting** and see who pays for the change.
2. In [The last chair under the willows](m7-bells.html), promise Dad the middle bell. Send one neighbor sailing and the other paddling. Then let both paddle. Try waiting until they reach the garden.
3. In [Two minutes by the kettle](m7-valley-lab.html#kettle), take one second off Kit's visit. Follow the bench booking into the next morning. Read the result as the player. Much of the explanation is somebody else's business.

These pages run offline. Leave `tools/` next to them. They include the author's alternative futures. Each study states which records it actually shares with its neighbors.

## A useful standard for a living world

A place being open in some replay says very little about whether a person can plan on it. Ask for a plan they can follow from their own observations. Then check how long they can leave the next decision open. Finally give the *other people* the same freedom.

| Ask the designer | What went wrong | Smallest useful change under the stated rules |
|---|---|---|
| Can I carry two tools and choose among three crafts later? | In [the full-length crossing](tools/afternoon/README.md), every pair of shortages has a solution. All three together defeat every fixed bag. | A public answer at tick 264 or 84 extra setup ticks at the loft preserves all three. |
| Can I tell Dad which break to take? | [Every final choice fits](tools/bells/README.md), yet 588 of 854 mornings defeat every early appointment. | For ordinary walkers, moving the first sitting from 12:55 to 12:59 works after the bulletin. At 12:58 it can still fail. |
| Can two customers at separate counters each get a lantern kit? | [Four crossings](tools/bells/carts.md) force inconsistent choices. The best private rules cover 770 of 854. | Show one existing flag to the west counter. Showing it only to the east counter fails. |
| Does an earlier release always help? | [Every allowed duration](tools/afternoon/interrupt.md) reveals 15,204 double shortages among 450,385 inputs. The original packing flag fails. | A new signal preserves the two-slot offer. For one slot, reschedule only the double shortages and move the flag. Preserve every timely delivery with an 8.4-second peak extra wait. |

**How little must a town remember?** At the [loan counter](m7-afternoon.html#counter) try two missing messages and a delay of up to 84 ticks. Through tick 1,463 the same record can mean three different shortages. At 1,464 silence is enough to offer the lap and awl. With new mail in the example the clerk can offer the shuttle and lap. One more tick of *allowed delay* makes a guarantee impossible, even given all afternoon. Each [failed recommendation](tools/afternoon/lost.md) comes with an actual crossing.

In [52 signaling schemes](tools/afternoon/channels.md) the town can preserve every earliest guaranteed decision with three pulse kinds and **two bits of accumulated state**. Two travelers share a signal. An arrival can only raise the score on a pair of lamps. The clerk reads it once at the promised tick. This lets parallel readers merge their results by taking the larger score. The host still supplies the clock, signal delivery and loss bound. Answering an earlier question, naming the failed workshop or offering every safe bag needs a separate check.

**A small design change at the source goes further.** Let each plate use the actual departure tick to choose whether to signal. With two erasures the [sender rule](tools/afternoon/dispatch.md) tolerates 1,020 ticks of delay for a promise by noon, up from 84 with passive reporting. Across all 450,385 inputs the plates send 429,193 pulses, **76.2% fewer** than reporting all four launches. This is optimal under the stated information and deadline constraints. A duplicate can reverse a recommendation in the one-loss version. The alternative [Luau relay](tools/afternoon/dispatch.luau) tolerates overlapping batches by separating two pulse sources.

The common failure is the timing of a commitment. At noon two futures look the same. Each has a way through, but the first step in one loses the other. A walkthrough of both good endings will happily pass. A better failure report contains both mornings, the observation they share, the first irreversible action and the last tick when the town can still help.

This builds on [games with imperfect information](https://lmcs.episciences.org/1094) and [controllability of temporal networks](https://cdn.aaai.org/ojs/3456/3456-40-6505-1-10-20190619.pdf). In Sapphire the useful output is *which alternatives can remain open together* once coins, time, tools, private observations and other people's choices are included. The [menu algorithm](tools/afternoon/menu.md) works backward through the actual observations. Keep incomparable menus. A bag that lets you sail or paint and a bag that lets you sail or trace stars cannot be merged into a promise to offer all three.

Use this when reviewing a town, a quest or a companion. Protect the visitor's ability to decline. Count any longer wait imposed on bystanders. An author may want a friendship to become difficult after an argument. The model should point to the argument, or expose an accidental conflict with an unrelated shift change. It cannot decide which story to tell.


## What changes across the five pillars

### 1 · Character and physics

**A character has to be able to keep holding the object.** Maren offers a 2 kg cup. On the [dry take](tools/load_transfer/README.md), custody moves at tick 131. The visible attachment switches at 132 with the cup still in the same world pose. On the wet take the receiver can supply only 12.5 N of the required 19.62 N. They put it down together. Releasing the choice at 126 gives a third ending from the same checkpoint. The item remains unique in all three. At friction 0.465 the hand has enough vertical capacity yet cannot balance the torque at tick 180. At 0.466 a [second pressure allocation](tools/load_transfer/grip_limit.rs) repairs six slipping frames. The original proposal needs 0.472. These bounds apply to this sampled motion with these exact grip sites.

[Contact wrench analysis](https://arxiv.org/abs/1501.04719) explains why a plausible pressure point and net friction alone can miss a twisting failure. The M7 example checks the cup, both people, individual pressure limits and joint loads together. The [elbow planner](tools/swivel/README.md) must sometimes start moving *before* the collision. A 12° turn changes 19.723 mm of overlap into 11.565 mm of clearance at the sampled knots for uniform arm radii. The separate continuous check with tapered limbs certifies at least 5 mm. A [separate continuous test](tools/contact_field/README.md) catches a failed seat contact between 17 successful samples. The author supplies the shapes, motion and load limits. A search that runs out of time cannot authorize a transfer.

Two changes have wider consequences.

- **Bound the error in the actual stored axes.** For [P2](subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md), rounding can turn a nominal rotation into a slightly different transform. A tree that assumes perfect orthogonality can throw away a real contact before the precise test runs. On 655,360 deliberately difficult grazing cases the old bounds lost 105,464 of 328,815 hits. Both repaired paths agree with the scalar solver. This is a stress set, so the fraction says little about typical play.
- **Keep a reason to fall back.** The [coat](tools/garment/README.md) keeps existing safe cuts while looking for better ones under a cap on draws. The [ferry recovery](tools/deck_recovery/README.md) checks foot placement in a rotating frame. A 170 mm step fails, while a plant 240 mm out and 40 mm along the deck works. If the support changes, its earlier approval expires.

### 2 · Rendering and world

**Separate what the actor knows, what they can do and what a viewer can see.** On the [gangway](tools/gangway/README.md), a fixed order can guarantee a 168-tick pause. Reacting at each legal request extends it to 528 with the same four travelers. In the 128-person, two-pause case a table of checkpoints and local reconstruction replaces 50,700 bytes with 4,788. This exploits the two queues and authored movement. A slip or a new obstacle needs a fresh check.

[Learned motion matching](https://www.ubisoft.com/en-us/studio/laforge/news/3NWqwcMU9lMfumgfPAEfka/learned-motion-matching) tackles the cost of finding expressive movement in large libraries. A separate problem survives any choice of library. Can the transition itself reverse travel, lose support or reveal a private decision? The [coasting fix](tools/motion/coast.md) took the fade from 10,917,753 backward steps to zero over all 1,065,353,217 nonnegative binary32 inputs through one. The [eye study](tools/fixation/README.md) keeps the same early movement for indistinguishable takes. Rounding depth for preview made a change of 13/1,024 look sufficient where the source required 14/1,024. Validate the actual rig.

For the image itself, test intermediate results. In the [M5 Metal shutter probe](tools/film_precision/README.md) every sum could be correct while 248,643 means per native plan were wrong. Four alternatives reproduced the expected bits at all 16 sample counts. On a separate [lighting integral](tools/lighting/README.md), the mobile fit and a corrected 4 KiB table brought pooled RMS error from 0.093808 to 0.001473 and 0.000193 respectively at 3,169 points. Neither metric measures what players will prefer to look at.


### 3 · Living world

**Let the city forget expensive intermediate work while keeping the right answer for a particular person.** [Mass Representation](https://dev.epicgames.com/documentation/unreal-engine/overview-of-mass-gameplay-in-unreal-engine?application_version=5.9) illustrates how a crowd can change visual detail or disappear from view. Sapphire needs a separate rule for what must survive when nobody is watching.

On day seven two workers can trade jobs. In [two 40-year continuations](tools/commute/README.md), 100,000 people face 43,800 visits apiece. The ride totals match exactly at 3,986,648,903 each. Look up the two workers individually and **87,564 assignments differ, including 5,648 changes to who boarded**. The trial reconstructs named decisions from indexed bookings, a bounded journal and the original grants. It uses a new booking format from founding and a prescribed later timetable. This measures transport, with 4.38 billion individual decisions per run, under those conditions. A full city also has births, moves, economic shocks and relationships. Even moving one resident can invalidate 75,000 positions in a packed table. The [age transfer](tools/age_transfer/README.md) can undo that one change with 20 bytes of age information.

[Talk of the Town](https://www.gameaipro.com/GameAIPro3/GameAIPro3_Chapter37_Simulating_Character_Knowledge_Phenomena_in_Talk_of_the_Town.pdf) explores individual, fallible knowledge. In [Nell's lesson](tools/recollection/README.md), copying yesterday's result would be right in 96 of 128 possible openings. Only **eight** allow a certain prediction of Lise's usual choice from the three reports. Lise can still change her mind. Even silence could disclose a private observation. Check the audience for the entire exchange, including any change after a withdrawal.

The same discipline makes institutional change playable. In [the Alley of Ovens](tools/bylaw/README.md), taking both shifts instead of neither wins lasting access in 24 schedules and loses it in 24. A rule based on three public filings and the customer standing there gets a lasting reform in **72 of 90** schedules for 24 paid evenings in total. Taking both every time produces 48 lasting reforms for 180 evenings. The keeper can still refuse. The next generation needs a current notice.

### 4 · Gameplay and scripting

**Preserve what a player or script was actually allowed to do.** A [gear and slit](tools/readable/blackout.md) pass 2,001 evenly spaced samples and fail at −1/15. An exact interval check finds the hole. Widening each side by a millimeter repairs the single-slit case. Even a readable sign does not settle whether the player can respond. In [one 120 Hz timing case](tools/opportunity/README.md), a focus poll misses eligibility by a microsecond. The reply arrives two controls late.

- The [VM](tools/sim_kernel_vm_v1.rs) can pack 64 sparse chunks into ten packets while recovering each command's issuer, lane and reduction order. In the three-live-lane trial dispatches fall from 960 to 150 and all 1,152 commands still match byte for byte. The logical charge remains 4,672, above the 4,096 compact community limit.
- The [dungeon generator](tools/procgen_v2/README.md) groups 48 tiles into five classes after checking 192 directional rules. Eight floors take 247,554 work units, down from 738,134. A 1,000-floor control checks output bytes, backtracks and restarts. The player still needs an actual lock. Search the floor twice, first with it closed and then open.
- The [hearing check](tools/hearing/README.md) keeps the useful middle route. Four meters loses 13 dB. Nine meters is too far. The six-meter path loses just 5 dB and can carry the warning. Change a door and the result can change.

### 5 · UX, Studio and operations

**Make a failure small enough to hand to another developer.** The [Valley coverage tool](m7-valley.md) reduces 8,192 winters to a provably minimal **82 replays** for this set of 120 local input combinations, 15 directions of change and 12 joint endings. Locking in the first locally optimal 78 and extending it takes 94 instead. Choose the inputs, paired changes and endings together. Keep the full sweep for new interactions.

The [fieldbook](m7-fieldbook.html#work) traces every package and interface back to the plan. Select [work package D3](m7-plan.md#pkg-d3) in Work, for example, to see why a physics change reaches other teams. [Design D3](subsystems/01-character-and-physics/m7-d3-physical-response.md) is a different identifier. A dependency identifies a reason to review, without claiming that the dependent system has failed.

Two more practical limits matter in production. In [three co-op returns](tools/test_m7_ops_pacing.py), a contiguous loan path stages only 38,880 of 6,292,224 bytes. Those other bytes still cross the link. On the [Jolt replay control](tools/jolt_v2/README.md), stock and patched builds give very different answers. In the every-tick case 696 of 1,680 sessions diverge under stock Jolt and zero with the four patches. Keep both arms. A passing patched run is specific to that revision, test and toolchain.


## How much faster did the work get?

I kept a copy of the original M7 sources and ran the original and revised candidates in pairs on one Apple M5. There were 16 pairs per suite, rotating suite order and which executable ran first. Across eight suites the native tests grew from **999 to 1,286**. The [paired report](m7-kernel-delta.md) has all 108 rows, process order, variation, work counts and byte counts.

**20 of 66 comparable timed rows consistently ran faster. None consistently ran slower.** The rule requires at least 14 of 16 pairs in one direction and both order-specific medians in that direction. The other 46 are mixed by that rule. For example the R6 median paired change was +3.1%. Another 38 changed an output, control or comparison and four have no clock. Those 42 receive no speed claim.

| Selected workload | Original M7 µs | Revised M7 µs | Median paired change |
|---|---:|---:|---:|
| [Draw order after local depth edits · R3](tools/render_core_v2.rs) | 534.37 | 122.83 | −77.1% |
| [Material bindings and packed character lights · R4](subsystems/02-rendering-and-world/m7-d12-anime-polish.md) | 1,510.52 | 201.90 | −86.7% |
| [Dirty lighting probes and uploads · G16](subsystems/02-rendering-and-world/m7-d39-open-world-gi-upscaling-flight-underwater.md) | 989.65 | 358.52 | −63.8% |
| [Water, flight and terrain · G17](tools/world_render_v2/creatures_openworld.rs) | 201.74 | 119.49 | −40.6% |
| [Capsule queries and refits · Physics P9](tools/physics_core_v2.rs) | 586.93 | 116.27 | −80.3% |
| [Combat fields, swept hits and foley · P15](tools/physics_core_v2.rs) | 3.12 | 1.91 | −38.6% |
| [Material flux · W7](subsystems/03-living-world/m7-d26-ambient-fields-reaction-effects.md) | 155.24 | 98.12 | −36.9% |
| [Timers · W11](subsystems/03-living-world/m7-d33-second-life-everyday-society.md#wheel-advance) | 10.95 | 6.63 | −39.5% |

Times are medians. The percentage uses the 16 individual ratios. Physics P9 and W11 retain control counts and output digests with new candidate counts. Physics P9's counted storage fell from 75,496 to 42,664 bytes. W11 uses **96 more bytes**. Each row measures a particular host workload. They do not add up to a frame budget.

**Which choices would I keep open?** The answer changes when you compare to the [standard or M6 alternatives](m7-kernel-evidence.md). Six of 88 such comparisons still cost more time and 16 use more counted bytes. R4 prepares two binding groups and uploads 2,516 bytes against eight and 8,516, yet the simpler control runs in just 73.17 µs. Measure the whole upload path on a real device before choosing. For [P10](subsystems/01-character-and-physics/m7-d3-physical-response.md#cloth-controls) the old fixture held the cloth still. The moving test now takes 161.10 µs against 594.63 µs for the same scalar solve. Comparing that new workload with the old static timing would be misleading.

## What passed on 24 December 2026

The main M7 runner passed **5,122 tests with no skips** on this ARM64 development host. The starting copy ran 4,619 with five skips. The available dependencies and the tests changed. The counts describe the test inventory. They cannot measure performance.

- Seven archived M6 builds each played all 52 matching recordings. All 12 intentionally mismatched inputs were refused. The [replay notes](m7-optimization.md#m6-playback) preserve the known differences between architectures.
- The [native checks](m7-checks.md#native-checks) passed with both Rust arithmetic settings, the C++ probes and independent cross-checks. The additional Luau run includes 11,178,756 transitions for the two lamps and 11,828 crossing and loss combinations for each local sender encoding.
- The four offline pages passed in Chromium and WebKit at five widths each. The Work index covers 498 packages and early interfaces. The [published measurement check](m7-checks.md#current-kernel-comparisons) ties the timing reports to the starting and current sources.
- The [winter replay check](m7-valley.md) verified the 82-case list and its lower bound against the full 8,192-case domain. Keep the full sweep for machine validation.

These are separate checks with overlapping fixtures. Their totals should not be added together.

## Put the first pieces together

Start with the existing [D0 release gate](m7-plan.md#pkg-d0). The [revised estimates](m7-estimates.md) include implementation and verification for 289 of the 411 packages, raising direct work from 2,007.5 to 3,306 owner-days. Coordinating [28 split packages](m7-acceleration.md#how-the-work-splits) brings the engineering total to 3,325.5.

**What can shorten delivery without changing how often people play?** The [timing study](release-study/continuity/README.md) identifies five weeks from fitting 34 days of content production into the 200.5-day engineering path and another 2.4 from assigning complete reads by working day. The [qualification plan](m7-qualification.md) projects 104.7–106.7 weeks at ten active hours a week. Validate the staffing and production handoffs. A faster [Continuity calendar](m7-life-trials.md#continuity-pace) needs separate evidence that more frequent visits preserve agency, memory and willingness to return. Start with 15 hours. Approval for one pace cannot cover another.

The latest reviewed [M6 development revision](https://github.com/nameless525/sapphire/tree/0d3897b427c601406e8dc3f9cb594137131d6c76) is a rehearsal point. It has a known [release-only mismatch in the graph test](tools/graph_v2/README.md). Seven presentation digests change with the unmodified test. The diagnostic patch in an isolated tree corrects the test's state labels. Keep the original expectations and repeat both builds on the release revision. Also repeat the [stock and patched Jolt runs](tools/jolt_v2/README.md).

For integration I would take **one interruptible crossing, one loan, one outing and the walk home** through the existing packages. Follow a single visit before scaling the crowd.

1. **Record the cause once.** The crossing owns real launches and landings. Interrupt it on either side of a tie. Save while someone is walking. Restore and compare support, arrival ticks and the exact setup result.
2. **Give the clerk only local evidence.** The reference reader can inspect the full safe set. Compare it with the two lamps at the promised tick. Inject a missing report, a late report and a changed opening. On a broken contract withhold the guarantee. Keep the physical counters usable.
3. **Try to disprove the promise.** Let the visitor change craft after lunch, decline the visit or need a step-free route. Show an authorized reason for a refusal. Preserve the affected carrier's wait and every inventory transfer across save, load and co-op return. Recheck named outcomes even when totals match.
4. **Measure the whole visit.** Include lookups, command transport, queueing, animation, audio, draws, uploads and recovery on the shipping device tiers. Record long frames and memory peaks. Ask players when they understood the offer and whether they felt free to change their minds.

[Run the checks](m7-checks.md) · [Follow a dependency](m7-fieldbook.html#work) · [See the release exits](m7-acceptance.md#exit-register)
