# Sapphire Luau v5.9 & v4 · Authoring pilot & AAA showcase guide

[SDK design (D35)](../subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md) · [v5.x Spec & Frozen PredVM](../subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md#5-sapphirehostapi-v50-worldhostabi-v50--frozen-24-op-sapphire_pred_vm-isa) · [v5.9 Quickstart & AAA Showcase](#sapphirehostapi-v50-aaa-quickstart--showcase-index) · [Calling conventions](../subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md#21-authoring-contract) · [Release requirements](../m7-acceptance.md#scenario-register)

Start with a simulation rule for gameplay or a presentation binding for the HUD. A rule reads one immutable event at a time. A binding describes what the HUD needs. It has no authority to change the simulation.

This pilot runs a focused slice of the proposed API in the Luau 0.740 VM with a reference host. Full engine bindings, save migration, native fuel metering and shipping allocation checks remain M7 implementation work.

## Start with a working example

From the kit root, use Python 3.9+ alone to list the `21` starters, find a call in context or print an editable script.

```sh
python3 -ISB designs/tools/m7_api.py --list-starters
python3 -ISB designs/tools/m7_api.py --find Ai.set_brain
python3 -ISB designs/tools/m7_api.py --starter atomic
```

Use [`m7_context.py --using`](#find-one-starter-that-uses-several-names) to match several calls in one script or [`--scope`](#put-a-small-reference-alongside-an-edit) to see the types available in that example.

| Next task | What you need beyond Python |
|---|---|
| [Type-check one edited starter](#check-your-first-edit) | A trusted Luau 0.740 `luau-analyze` executable. |
| [Preview grants from source](#preview-grants-from-source), [combine lessons](#check-several-lessons-in-one-game) or [run the published examples](#run-and-type-check) | POSIX, C++17 and the [pinned Luau source cache](#run-and-type-check). Add the analyzer for strict project or VM checks. |
| [Check an edit and preview grants together](#check-an-edit-and-preview-grants-together) | Both toolchains. This covers the `17` Sim and Stage examples. |

Keep edits in separate files. The edit checks never run your code. The VM tests run the published examples. Grant estimates describe direct uses and confer no access.

## Choose how to handle failure

A command returning `nil` has passed its first check. The host can still reject it at commit. In a plain handler, an early return leaves earlier commands staged. Use one transaction per execution path when all effects must succeed together.

| If you need to… | Start with | Check this behavior |
|---|---|---|
| Stop on the first error | [Atomic Knell](knell_atomic.luau) | A denied move also cancels the brain change. |
| Handle a transaction error before commit | [Explicit Knell](knell.luau) | Check each command inside `Tx.run` and handle the returned error outside. |
| Decide whether to continue after one refused command | [Witness](witness.luau) | Returning early preserves the previous fact. Continuing would stage its replacement. |
| Wait for a contested request | [Saddle](saddle.luau) | Check the matching result, its freshness and the current seat before setting the flag. |
| Count a mapped action and display progress | [Signal Watch](#count-an-action-and-show-the-objective) | The quest owns progress. The panel shows the last released count. |

**More examples** · [Find a feature](#find-a-feature) · [Bind a HUD](#a-hud-follows-its-target) · [Run Harbor Watch](#run-the-linked-harbor-watch-example) · [Edit Signal Watch](#edit-signal-watch) · [Connect a guard to a panel](#connect-a-named-character-to-the-hud)

## A boss changes phase

In [M6's Knell Colossus script](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/content/combat/knell_colossus/knell_colossus.luau), the enemy stores two names in a numbered array. The [v4 example](knell.luau) names them at the call site. Bind it to that enemy's document. The rule reads the remaining health when the event occurred, even if another hit lands before the handler runs. If that hit defeats the boss the host rejects both writes. `Events.phase` reports a threshold crossing. `Events.boss_phase` reports a committed boss graph change. Assign each transition to one owner. Use [D37’s native defeat objective](../subsystems/04-gameplay-and-scripting/m7-d37-branching-narrative-quests-voice.md) for quest credit.

```luau
--!strict
--@sim
Rule.when(Events.phase)
    :where(function(ev)
        return ev.phase == 1 and ev.health > 0
    end)
    :run(function(ev)
        local err = Tx.run(function(tx)
            tx:check(Ai.set_brain(ev.actor, "tolling"))
            tx:check(Combat.force_move(ev.actor, "phase_shift"))
        end)
        if err then return end
    end)
```

A successful call stages two ordered commands for validation. The host reserves two records before entering the transaction. If only one remains, `Tx.run` returns `"cmd_ring_full"` to the outer handler without entering the transaction body. Neither command runs. A move denial after staging the brain change also cancels both actions. Earlier committed groups survive either failure. The host rechecks the actor at commit. Game state and presentation should react to a committed result. This opt-in transaction deliberately changes the behavior on failure. Use the legacy reader for exact M6 replay.

When every operation must succeed and you need no custom handling, the [short form](knell_atomic.luau) puts `:atomic()` after `:where(...)` and before `:run(...)`. Write the two calls directly in the handler. Each result is checked automatically. A failed reservation skips the handler. A later failure stops the handler and discards the staged group. Keep the explicit form above for handling an error outside the transaction. The pilot runs both forms against the same 195 cases. For the short form, substitute `atomic` for `sim` in both [edit commands](#check-your-first-edit). Keep the `--@sim` header.

## A HUD follows its target

[The presentation example](hud.luau) registers one descriptor. The renderer projects health and a localization ID from the committed target. A missing target clears both fields. There is no simulation call on redraw.

```luau
--!strict
--@stage
Stage.ui.bind_target("hud_target", {
    hp = "hp_ratio",
    name = "name_loc_id",
})
```

## Offer a native consent prompt

For an ordinary mandate prompt, use [consent.luau](consent.luau) at module scope.

```luau
--!strict
--@stage
Stage.ui.bind_consent_prompt("hierarchical_mandate")
```

The native UI resolves the local participant and the other party from a newly released receipt, then rechecks visibility and terms before display. It can ask for a decision. Only a fresh, trusted input can supply one. Spectators receive no prompt. The descriptor needs `Stage.sim_read`, `Stage.ui` and `Stage.events` (`0x00000221`), with no VM subscription. Adding it to a HUD and receipt foley uses three of four descriptors. For custom receipt handling, inspect `--starter receipts`. Its explicit listener sets subscription bit 0. Both paths share [the same native display checks](../subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md#native-prompt).

## Remember a public witness

The [witness rule](witness.luau) watches a stream of public facts. When the next learner also knows the previous fact, the rule stages a shared flag. If the command fails its first check, the early return keeps the previous witness. If either fact loses authorization before commit, the host discards the flag and the replacement together. When the knowledge query returns false or nil, the rule skips the flag and remembers the new public fact.

```luau
--!strict
--@sim
local state = Save.state("witness", { fact = nil :: FactId? })
Rule.when(Events.fact_learned):run(function(ev)
    local prior = state.fact
    if prior and Social.knows_fact(ev.citizen, prior) then
        local err = World.set_flag("shared_witness", true)
        if err then return end
    end
    state.fact = ev.fact
end)
```

Declare the optional slot with `nil :: FactId?` so the type checker knows which values it may hold. A `FactId` belongs to one program and audience. On a typed save the host records its private evidence key. Each authorized reader gets a token in its own scope. The host checks every read, even between callbacks with no intervening restore. An expired or revoked witness reads as absent. On the first authorized read after access returns, the host projects a fresh token from the retained private key. The old token stays invalid. A stale write leaves the slot unchanged. This example assumes the event, the knowledge query and the flag all have public disclosure grants.

## Give Harbor Watch a second route

Try `python3 -ISB designs/tools/m7_api.py --starter beacon`. In [this repeatable quest](beacon.luau), missing the lens opens a route that takes two ignitions to light the beacon. The [quest graph](../subsystems/04-gameplay-and-scripting/m7-d37-branching-narrative-quests-voice.md#quest-and-narrative-wire-layouts--objective-keys) owns the route and prize. The script gives players who know the diagram one free ignition.

1. Listen for `Events.objective_changed` on `harbor_watch`. The event names the objective that failed, `recover_lens`. Check that the same quest run is active and the diagram was already known when the step began. Advance `light_beacon` and set `used_diagram` together.
2. On `Events.quest_completed`, discover `beacon_diagram` and record the watch. The second recorded watch sets `harbor_veteran`. The counter stops at two. A rejected command cancels the journal update while the earned prize stays with the player.

Both rules wait for confirmed input. Use public events, a public discovery and two Boolean flags that default to false. Budget one private save slot and up to two command records per handler. The Sim grants are World, Save, Events, Quest, Codex and Flow (`0x0C10A001`).

### Run the linked Harbor Watch example

With the [offline VM prerequisites](#run-and-type-check) in place, run the five published modules together.

```sh
python3 -ISB designs/tools/m7_harbor.py
```

The [project setup](harbor.json) connects a player action to a repeatable quest. Check the action, graph, public Boolean flags, discovery key and per-module grants there. This is a small test recipe. The signed project manifest belongs to the SDK.

| Module | Job | Runtime mask |
|---|---|---|
| [whistle_map](whistle_map.luau) | Declare the named action for the play context at cook time. | Offline |
| [whistle_input](whistle_input.luau) | Bind a remappable press once. Capture needs no Luau callback. | `0x00000002` |
| [whistle](whistle.luau) | Filter `Events.action_pressed` and set `signal_heard`. | `0x0A008001` |
| [quest](../subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md#authoring-examples) | Start one patrol and release it on terminal failure or completion. | `0x08108000` |
| [beacon](beacon.luau) | Use the diagram and remember the second watch. | `0x0C10A001` |

The first accepted whistle sets a flag. The project opens a watch on the next step. A repeated press cannot restart it. The first watch takes two manual ignitions. The second starts explicitly and needs just one manual ignition after the diagram provides the other. Expect `Reloaded 2 watches, 2 rewards, patrol released`.

The [host](tests/harbor.luau) also runs separate branches with late denials. Rejecting the whistle leaves the watch closed. Rejecting the shortcut cancels the ignition, its notification and the flag together. After the second prize, the host saves before either completion listener runs. It restores that save for all four combinations of accepting or rejecting the patrol transition and journal update. Only an accepted journal update records the second watch and sets `harbor_veteran`. Every branch keeps both prizes, frees the patrol slot and reloads without repeating either listener.

This run uses trusted, already admitted events and in-memory saves. Check [one-press delivery](../tools/test_m7_project_actions.py) separately across pauses, slot changes, replay and redraw. The [action contract](../subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md#project-actions) also works in solo. A rule cannot choose the sending player. The [Harbor](../tools/m7_harbor.py) and [Signal](../tools/m7_signal.py) runners share [preflight checks](../tools/m7_project.py). They parse the published modules and check declarations and direct grants before launching. Harbor also checks literal filters and delivery modes. Pass `--analyzer /path/to/luau-analyze` to either runner for strict checks in each module’s own wrapper. Signal includes the renamed Echo Drill types. The combined test hosts execute in the VM. Signing, host authority and general project linking remain SDK work.

## Count an action and show the objective

Use [Signal Watch](signal_quest.luau) when the goal is to perform a neutral action a fixed number of times. The scenario starts this practice quest. The pilot supplies that activation directly. It uses the same [whistle map](whistle_map.luau) and [route](whistle_input.luau) as Harbor Watch. Only these two modules and the following declarations are needed.

1. In `--starter signal_quest` declare the objective with `{key = "answer", count = 2, on_action = "whistle"}` and define the panel. The native subscriber binds the exact authorized action to the active objective at dispatch.
2. In [`--starter signal_hud`](signal_hud.luau) bind the panel with `Stage.ui.bind_objective("watch_progress", {quest = "signal_watch", objective = "answer"})`. The HUD uses `Stage.sim_read` and `Stage.ui` (`0x00000021`). It shows the last released count and goal, clears on completion or lost access, and needs no per-frame script. Repeating the same access or changing unrelated grants keeps the panel and its queued update intact.
3. Run `python3 -ISB designs/tools/m7_signal.py`. The [same reference host](tests/signal_project.luau) replays a second three-press goal with different keys. Both restore a paused press, ignore duplicates and reject an old activation after restart. This fixture uses trusted in-memory snapshots and one local participant. A restore within the same run keeps the live input cutoff and clears cached and queued HUD updates. Restoring focus or input authority cannot revive a denied press on the same control. A revoked pending order or ticket cannot consume its replacement. A change to HUD visibility alone cannot cancel an authorized action.

For a conditional update in a quest callback use [`Quest.advance`](beacon.luau). An ordinary press has no authority to change a quest by name. A new activation might have replaced the old one. See [the matching rules](../subsystems/04-gameplay-and-scripting/m7-d37-branching-narrative-quests-voice.md#objective-action). Try `python3 -ISB designs/tools/m7_api.py --find Quest.advance --json` for prerequisites or `--find Mounts.mount` for the required keyed result handler.

### Edit Signal Watch

Copy the four declarations to a scratch project. Use the [offline parser prerequisites](#run-and-type-check) and set `LUAU_ANALYZER` to the absolute path of your trusted Luau 0.740 analyzer.

```sh
out=$(mktemp -d)
for name in whistle_map whistle_input signal_quest signal_hud; do
  cp "designs/luau/$name.luau" "$out/"
done
python3 -ISB designs/tools/m7_signal.py --check "$out" --analyzer "$LUAU_ANALYZER"
```

Try replacing `"whistle"` with `"bell"` in the map. Run the last command again. It locates **both** outdated references, in the input binding and in `on_action`. Apply the suggested edits and change `count` to `3` in `signal_quest.luau`. Expect `OK signal_watch.answer | bell -> watch_progress | count 3`. Keep the filenames, strict headers and direct declaration shapes. The pilot accepts one objective, a whole count from 1 through 4,294,967,295 and literal keys of 1–96 ASCII letters, digits or underscores. Quest, objective and panel names can also change when their HUD references change with them. Binding the panel supplies its typed progress and goal slots.

Use `--check DIR` for cross-file edits. Single-starter checks retain the example’s original names. Add `--json` for `ok`, `analyzed` and `diagnostics`. On a stale key the report includes the reference and declaration, one-based line and byte column, expected and actual keys and a repair. A successful report includes the resolved project and separate grant estimates for the input and HUD. Require both `ok` and `analyzed` for a strict check. Omitting `--analyzer` checks the declaration shapes and five references only. This command never executes the edits or authorizes a grant. The no-argument demo runs the trusted examples.

For a stale reference in Signal Watch or Ward Order, use `line`, `column`, `end_line` and `end_column` to locate the exact expression. Both positions count from one and columns count UTF-8 bytes. The end is exclusive. Verify the selected source still matches `original` after normalizing CRLF to LF. Use `replacement` as Luau source, preserving the file's line endings. For several repairs in one file, work from the last position to the first. Recheck the project with the analyzer. A separate type error can remain after correcting a key or value.

## Port a signed flag check

Start with [Ward](ward.luau) to move an M6 `on_beat` flag check into Sim. The [original scenario](https://github.com/nameless525/sapphire/blob/185b06b484655979c4fe93ca5cab5c281037c3d1/crates/sapphire_script/src/scenarios.rs#L43-L49) supplies a beat every 30 gameplay steps. The starter reads `ward_lit` and `ward_answered` from the opening snapshot. Only a positive light value and an exactly zero answer stage a write. Check the returned error. A staged change becomes observable only after a successful commit. Use signed numbers on these keys. In Luau even zero tests true, so the comparisons matter.

```sh
python3 -ISB designs/tools/m7_api.py --mode legacy --find sapphire.flag
python3 -ISB designs/tools/m7_context.py --mode sim --using Events.beat World.flag World.set_flag --scope
python3 -ISB designs/tools/m7_api.py --starter ward > my-ward.luau
python3 -ISB designs/tools/m7_needs.py --check ward my-ward.luau --analyzer /path/to/luau-analyze --json
```

The estimated mask is `0x08008001`. The beat subscription still needs its registered assignment. The [trusted fixture](tests/ward.luau) exercises seven beats, three attempted writes, one commit and no repeat on the next beat. It checks a full ring, a changed binding, both signed extremes and a negative previous answer. Five type failures and five runtime failures guard this example. A Luau `number` alone cannot enforce an integral 32-bit range. The [schema checks](../tools/test_m7_flag_schema.py) and [host contract](../subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md#porting-a-fight-script) cover the additional boundaries.

`World.flag("ward_lit") and 1 or 0` returns 1 even for an unlit ward. The edit check catches direct truth tests in conditions, casts, `elseif`, loops, negation, `assert` and short-circuit expressions. It follows a directly initialized local while it stays unmodified. You can still use `enabled and World.flag("ward_lit") or 0` to select a number. The checker rejects direct nil tests and signed writes with fractional or out-of-range literals, nonfinite constants or division by literal zero. General aliases, reassignment and computed bounds still need cooker and runtime enforcement.

Checked retries are legal in the general API. Retrying on a full ring changes this example’s attempt count, which the VM fixture checks separately.

This example ports the flag condition. Board instrumentation, the forced move and full dialogue replay from the M6 scenario remain outside the example. Legacy lookup links help you find a v4 starter. They confer no Sim authority.

### Connect a named character to the HUD

Use [Ward Order](ward_order.luau) and [Ward Panel](ward_panel.luau) together in a separate project. Install a single writer for `ward_answered`. The short Ward example above uses the same keys for a different lesson.

1. Give one scenario spawn the role `ward_guard`. Several characters can share a type. The binding follows the chosen actor and its birth. A replacement at the same slot gets no automatic role. Read the role once, check for absence and defeat, then submit both effects in the atomic handler.
2. Leave both flags signed. A positive `ward_lit` and an unanswered request enable the rule. With one command record free, the two-command body cannot run. Rejection or a changed actor at commit leaves the answer unchanged.
3. Provide the native localized `ward_reply` panel. Its flag condition means the host accepted the order. It cannot tell you when the character started moving. A viewer sees the panel only on an authorized release. Changing viewers or losing either grant clears it.

The [joint demo](../tools/m7_ward.py) runs the published modules in two separate hosts. After 15 beats there is one accepted order. The first visible release is at gameplay tick 420. The host also tests corrections, duplicate delivery, regrant, a reused actor slot and activation changes. The original [M6 dialogue script](https://github.com/nameless525/sapphire/blob/185b06b484655979c4fe93ca5cab5c281037c3d1/crates/sapphire_script/test_content/dialogue-flag.luau#L10-L22) uses different command semantics. Keep the G1 replay for legacy projects.

```sh
python3 -ISB designs/tools/m7_ward.py --analyzer /path/to/luau-analyze
python3 -ISB designs/tools/m7_api.py --find-many Actor.by_role Stage.ui.bind_panel --json
python3 -ISB designs/tools/m7_context.py --scope --mode sim --using Actor.by_role Combat.force_move World.set_flag
python3 -ISB designs/tools/m7_context.py --scope --mode stage --using Stage.ui.bind_panel
```

To try a linked edit, save both scripts. Change `ward_answered` in the predicate, write and panel together. If you choose a nonzero signed value such as `-7`, use that same literal in the write and panel. Keep the zero check for an unanswered request.

```sh
project=$(mktemp -d)
python3 -ISB designs/tools/m7_api.py --starter ward_order > "$project/ward_order.luau"
python3 -ISB designs/tools/m7_api.py --starter ward_panel > "$project/ward_panel.luau"
# Edit those two files, then check the pair.
python3 -ISB designs/tools/m7_ward.py --check "$project" --analyzer /path/to/luau-analyze --json
```

Require both `ok` and `analyzed` for a strict link. On a crossed flag or value, read the two locations and suggested repair. This check permits the lesson's specific rule shape and specializes only the offline answer symbol. It never executes the edits. Register any renamed flag in the real project and migrate existing saves. The estimated masks are `0x08008045` for Sim and `0x00000021` for Stage. Stage registers no event. Those masks do not establish permission, actor availability, production typing or the validity of the panel content.

## Check several lessons in one game

A flag can pass two single-project checks and still make a quest stop responding. With [the composition checker](../tools/m7_compose.py), put the selected editable modules in one directory. Run from the kit root.

```sh
project=$(mktemp -d)
for name in whistle_map whistle_input signal_quest signal_hud ward_order ward_panel
do
    python3 -ISB designs/tools/m7_api.py --starter "$name" > "$project/$name.luau"
done
python3 -ISB designs/tools/m7_compose.py --check "$project" --projects signal ward harbor --m6-ward --analyzer /path/to/luau-analyze --json
```

Select only the lessons that share a registry. `signal` reads the first four files and `ward` reads the last two. `harbor` uses the published story and [setup](harbor.json), ignoring any other files in the directory. If Signal is selected, Harbor uses Signal’s one map and input binding. Both must keep `whistle`. Otherwise Harbor brings its own pair. Count native objective progress before the Sim listener. Budget and sign both recipients and settle their results independently.

The checker compares decoded keys. A different quest can have an objective named `recover_lens`. A second quest named `harbor_watch` conflicts with Harbor. A HUD named `ward_reply` conflicts with Ward’s panel. Keep Ward’s answer separate from Harbor’s three public flags. Different panel keys still need an actual layout, slots and a simultaneous visibility check.

Use `--m6-ward` only when preserving the existing M6 flag convention. The [guide](https://github.com/nameless525/sapphire/blob/185b06b484655979c4fe93ca5cab5c281037c3d1/content/dialogue/ward_guide.dialogue.ron#L13-L18) writes `met_guide` before the first response. Reusing it for the answer suppresses that response. The [legacy script](https://github.com/nameless525/sapphire/blob/185b06b484655979c4fe93ca5cab5c281037c3d1/crates/sapphire_script/test_content/dialogue-flag.luau#L13-L21) writes signed +1 to `ward_answered`. A changed key or sentinel needs a separate migration. Verify the real role, board writes and saved IDs in replay. Never install the old and new handlers on the same route.

When a shared declaration conflicts with a fixed owner, repair it at the owner named in the diagnostic. With Harbor selected, changing only Signal’s map from `"whistle"` to `"bell"` points back to the map. A Ward write can need both a key and a signed value correction. Check the primary repair and any `related_repairs` against the same source snapshot. Verify every `original` before applying any edits, then replace the indicated UTF-8 spans from right to left in each file and check the full selection again. Resolve ambiguous owners before renaming references.

Require `ok` and `analyzed` for strict success. Each module has a SHA-256 of the checked UTF-8 source including headers with LF line endings and trailing newlines removed. Runtime estimates stay per module. Cook has none. On failure use `diagnostics` to find the source location, other owner and suggested action when available. The check never writes or executes edits. A successful link cannot certify the SDK, the signed registry or saved-game compatibility.

## Confirm a first ride

Run `python3 -ISB designs/tools/m7_context.py --edit saddle` to see the [lesson script](saddle.luau), the permissions it uses and the exact check command. The scenario opts one rider into automatic mounting for a lesson. A tame event outside that scope gives no permission to ride.

1. Call `Mounts.mount` with the rider, mount, seat and the request key `"take_saddle"`. Handle the immediate error. A successful call only submits the claim.
2. Register `Rule.when(Events.mount_result, {key = "take_saddle"})` on the same scope. Check the operation and outcome, then `current`. A granted seat can be lost before delivery.
3. Refine both optional subjects and compare the disclosed `Mounts.mount_state(rider)` against that mount and seat before recording `first_ride`. The flag remembers the observation even if the rider gets off later.

The [VM lesson](tests/saddle.luau) prints `pilot saddle 1`. Its direct Sim mask is `0x09008001`. Use the host signal `Events.mount_result` and a plain record containing only the case-sensitive `key`. The lesson rejects a copied signal, a key inherited through a metatable and extra fields, even when the type checker accepts their structure. The [arbitration control](../tools/test_m7_claim_results.py) separately exercises competing requests, cancellation and restored results.

## Check your first edit

From the kit root, run `python3 -ISB designs/tools/m7_api.py --list-starters` to see all 21 examples. Use `--mode sim`, `stage`, `cook` or `test` to narrow the list. Add `--json` for the source path and literal member names. Only Sim and Stage starters have estimated runtime masks. Use those names with [`--grants`](#estimate-grants-for-a-rule) to see why each grant appears.

Export Knell once. The `sim` starter uses an explicit transaction. The `atomic` starter uses the short form. This check needs only Python and the [Luau 0.740 analyzer](https://github.com/luau-lang/luau/tree/c0e346edd89066b44dca174c9f54ce84c746a540).

```sh
python3 -ISB designs/tools/m7_api.py --starter sim > my-knell.luau
```

Change line 5 of `my-knell.luau` to `return ev.health > 0 and ev.phase == 1`, keeping the eight leading spaces. Substitute the absolute path to your analyzer and run this command after each edit.

```sh
python3 -ISB designs/tools/m7_api.py --check-example sim --source my-knell.luau --analyzer /path/to/luau-analyze
```

Expect `my-knell.luau passed strict analysis in the sim pilot. No script ran.` Try misspelling `ev.health` as `ev.heath`. The diagnostic points to `my-knell.luau:5:16`. Fix it and rerun the check. A `pilot wrapper` location points into the test host. Check for an unfinished expression or a broken fixture assumption such as renaming the witness example’s local `state`.

Use the same example name for both commands. Keep `--!strict` on line one and the mode on line two.

| Line two | Starter names |
|---|---|
| `--@sim` | `sim`, `atomic`, `witness`, `quest`, `beacon`, `surge`, `whistle`, `saddle`, `ward`, `ward_order` |
| `--@stage` | `stage`, `scene`, `receipts`, `whistle_input`, `consent`, `signal_hud`, `ward_panel` |
| `--@cook` | `cook`, `whistle_map`, `signal_quest` |
| `--@test` | `case` |

You can remove the entire `:where(...)` clause from Knell and call `:run` directly. The handler then receives every phase event in scope, including events at zero health. Host methods such as `Ai.set_brain` and `Stage.ui.bind_target` are read-only. The witness rule can update `state.fact`, but cannot replace `Save.state` or `World.set_flag`.

The checker analyzes a temporary copy with just the selected example’s symbols. It disables imports and never runs the edited script. A text guard rejects extra directives, type functions and comments immediately after the word `type`, even in quoted text. Use a trusted analyzer and a trusted UTF-8 file up to 64 KiB. This pilot offers no sandbox, project-wide analysis, grant validation or behavior checks.

### Check an edit and preview grants together

Use [m7_needs.py](../tools/m7_needs.py) with any of the 17 **Sim and Stage** starters. `m7_needs.py` covers the v4 starters. Check v5 files with `m7_api.py --sarif FILE`. For `cook`, `whistle_map`, `signal_quest` and `case` use the strict edit command above. Their isolated fixtures have no runtime grant mask. Supply both the [offline parser prerequisites](#run-and-type-check) and the Luau 0.740 analyzer. The command checks a single snapshot of your file. Omit `--json` for readable diagnostics.

```sh
python3 -ISB designs/tools/m7_needs.py --check-example sim --source my-knell.luau --analyzer /path/to/luau-analyze --json
```

For the original Knell rule, expect `"ok": true`, a `namespace_mask` of `0x08008060` and a `sites` entry for each direct use. Replace `local err = Tx.run` with `Tx.run` and remove the following error guard. The command exits 1 and points to line 8, column 9 with a `SAP013` diagnostic. Restore the binding and guard to fix it. On failure the JSON includes `"ok": false`, the failing `phase` and `diagnostics` without a partial mask. Locations use one-based lines and UTF-8 byte columns. A tool failure can have no source location.

The parser rejects explicit `any` types, including casts and aliases. For `Tx.run`, `Stage.ui.request_consent_dialog` and [D2 scene controls](../subsystems/01-character-and-physics/m7-d2-multi-actor-scenes.md), test the result directly in an `if`, or bind one local and test it in the very next statement. A comparison with `nil` works too. Keep a nonempty `then` branch. Delayed tests and forwarding through helpers are outside this check. In `scene`, check both `start_scene` and `set_scene_tempo` at submission. A rejected submission reserves nothing and receives no acknowledgment.

Bind `Save.state`, `Rng.fork`, `StateMachine.define` and `Timeline.define` directly to locals at module scope. The combined check rejects these declarations inside handlers or conditional blocks. The [Beacon host](tests/beacon.luau) requires exactly one `beacon_log` declaration during installation. Keep Sim commands such as `World.set_flag` in handlers. The pilot catches direct calls during module initialization but cannot trace every helper.

Check [computed numbers](#read-a-failed-edit-check) for finiteness before conversion.

Register each `Save.state` key once. Use a literal of 1–96 ASCII letters, digits or underscores. Set defaults in the declaration and annotate a nil default with its optional type. The combined check rejects explicit nonfinite defaults such as `1e999`, `math.huge` and `0 / 0`. Keep the original binding and access its fields in handlers. A top-level `local copy = journal` would create an alias the host cannot track.

Inside `Tx.run`, use `tx:check(Combat.force_move(ev.actor, "phase_shift"))` or pass the result through an unchanged local. If you branch, check the fault on its error path with `if fault then tx:check(fault) end`. A plain `return` on that path can commit a partial update. The checker also looks for overwritten or ignored direct command errors. The two Knell examples reserve two records each time they enter a transaction. The combined check rejects a third direct submission on one path in those examples.

If the first command sets the brain, submitting the move twice in a literal `for i = 1, 2 do ... end` exceeds that reservation. The combined check counts direct submissions in straight-line numeric loops. A `break` or `return` ends that path. A `continue` can reach the next iteration. Check a new fault before the next iteration can overwrite it. An unrelated loop can leave an earlier result available to check afterward.

Keep draws, state writes and commands for a single atomic change together. Put one transaction around a bounded loop when the whole loop must succeed or fail. For `Rng.int(stream, lo, hi)`, pass whole signed 32-bit endpoints in ascending order. Equal endpoints work. The checker understands direct signed and hexadecimal literals. Computed ranges still need runtime checks.

Use literal records with exactly the fields shown by the chosen starter for `Rule.when` filters, `Query.actors_near` options, `Stage.ui.bind_target`, `Stage.foley.bind_receipt` and `Stage.ui.request_consent_dialog`. For example, in `surge` change the value of `max_hits` to explore the edit. Adding `max_hit` alongside it fails at that key. The HUD fixture accepts only `hp` and `name`. Use the [separate selector estimate](#estimate-a-hud-prompt-or-mapped-action) for prompt grants.

On direct calls the combined check rejects literal `max_hits` outside 1–64 and a literal `Quest.advance` delta outside 1–4,294,967,295 or fractional. It also flags a bare discarded result on the [command families under test](../tools/test_m7_edit_invariants.py), including `Ai.set_brain`, `Combat.damage` and `World.set_flag`. This includes `Mounts.mount`, `Mounts.dismount` and `Ai.reserve_affordance`. Explicit transaction callbacks still need checks. A direct `:atomic()` body can use command statements. Keep every effect inside the one transaction when using `Tx.run`. Never nest an explicit transaction inside `:atomic()`.

For `Quest.advance`, `Quest.complete` and `Quest.fail`, use an inline `:run` callback on `Events.quest_started` or `Events.objective_changed` with `:confirmed_only()`. The source preview carries that context through a direct `Tx.run` callback and an inline synchronous query `:each`. A filter, named callback or nested helper cannot borrow it. The strict `beacon` fixture exposes only `:confirmed_only():atomic():run(...)` for this chain and has no explicit `Tx` binding. The checker cannot establish that the target matches the active occurrence or that settlement will succeed. `Quest.start` needs an eligible definition and confirmed inputs. Listing a command alone adds no listener.

A misspelled filter may accept no events. The [comparison check](../tools/m7_literals.py) checks literal equality and inequality on selected event fields in `whistle`, `saddle`, `quest`, `beacon`, `surge` and `scene`. Write the field directly on the single inline callback parameter, using either `ev.key` or `ev["key"]`. Both forms catch a comparison against `"whislte"`. Named callbacks, reassignment, aliases and computed expressions can evade this check. In Sim, keep `:where` and `:filter` free of writes to the world, fields and captured variables. The [predicate check](../tools/m7_needs.py) follows fixed local functions and accepts a short list of known reads. Move commands into `:run`. Unrecognized helpers can require a simpler expression.

The [direct-call limits](#preview-grants-from-source) still apply. The pilot can miss inferred `any` types, fabricated handles, computed values outside their bounds, results hidden by helpers and ineffective error handling. It cannot verify atomicity, query budgets or authorization. Run the reference tests for behavior and keep the full SDK semantic pass in the release gate.

Read and write live state, query actors and draw random values inside callbacks. In `beacon`, call `Codex.is_discovered` when the objective changes so the rule sees later discoveries. In `receipts`, call `Stage.sim_read.local_slot()` inside `Stage.events.tick_receipts` for the current participant. You can define a helper at module scope and call it from the callback. The combined edit check flags these reads during installation, following direct helper calls and captured aliases once per helper.

Direct typed callbacks can use annotations or assertions. Bind a pure predicate directly. Renaming the predicate is unsupported. Writes through library aliases remain writes. The checker follows parenthesized or type-asserted Boolean guards and literal loop conditions, including Luau’s truthy zero. It cannot prove general termination, computed values or indirect effects. Grant preview alone omits these checks.

For a stale project key, [apply the exact source range](#edit-signal-watch) and rerun the linked check.

### Review several edits

Run a single parser session for the batch. Choose either a quick source preview or a strict comparison against the appropriate starter for each file.

```sh
python3 -ISB designs/tools/m7_needs.py --preview-many designs/luau/knell.luau designs/luau/hud.luau --json
python3 -ISB designs/tools/m7_needs.py --check sim designs/luau/knell.luau --check stage designs/luau/hud.luau --analyzer /path/to/luau-analyze --json
```

The `results` array follows input order, including duplicates. Check both the overall `ok` and each file’s `ok`. Successful files retain independent site lists and masks. Failures carry a phase and diagnostics without grants. Exit 0 means all passed, 1 means at least one failed and 2 indicates an invalid invocation. In text mode results are numbered and errors go to stderr. The batch never executes the edits or merges permissions. Avoid mixing the batch options with `--source`. A source preview alone skips strict type analysis and the starter-specific result, draw-range and reservation checks.

With `--check`, up to 16 files share one analyzer. Each must pass its probe and the group must finish silently. Unclear results get individual checks on the captured bytes. Add `--jobs 4` for parallel retries when memory permits (1–8, default 1). [Costs and limits](../m7-integrated-review.md#parse-and-check-batches).

Python tools can pass one `m7_needs.EditSession()` to `preview` or `check_example` using `session=`. Start a fresh session after changing the parser, analyzer or inventory. Each request rereads the edit and its associated fixtures.

## Find a feature

From the kit root, use [the domain index](../tools/m7_api.py) for either a short human-readable answer or structured output for an assistant. It reads both domain tables and the [Stage subscriptions](../subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md#stage-subscriptions) in D35 directly. Each JSON record includes its namespace, canonical modules, mode, domain bit, Wasm parity requirement, description and source location. An exact module name selects its owner. Qualified calls such as `Ai.set_brain`, `tx:check` or `Stage.ui.bind_target` match complete code names in the inventory.

Read `starter_sites[].mode` separately from the member’s mode in `--find` and `--find-many` JSON. For example, `Actor.citizen` belongs to Sim, but its published call is in the offline test `case`. An M6 redirect links to v4 source. Neither example grants runtime access.

An exact lookup for `Events.mount_result` or `Events.affordance_result` includes `keyed_result`. The same instruction accompanies that subscription in `--grants` and a matching event requirement in a successful `--using` result. Register the request’s literal key once in the issuing scope. Branch inside `:run` and omit `:where` and `:cooldown`. A command alone never registers its listener.

`--find Events.quest_completed` shows Beacon first because it has fewer lines. `--mode sim --using Events.quest_completed` selects Quest because it uses fewer distinct member names. To require a particular command in the same module, include that command in `--using`. The sites may belong to different handlers.

To browse members by module or namespace, use `--members`. For example, `Tx` includes `tx:check`, `Rule` includes its builder steps and `sapphire.flow` covers several modules.

```sh
python3 -ISB designs/tools/m7_api.py --members Rule Timeline StateMachine Stage.input --json
python3 -ISB designs/tools/m7_api.py --members Events --mode sim --json
```

Match the owner name exactly, ignoring case. Results preserve order and duplicates, identify the owner and source, and list members, selectors and starter sites with one-based UTF-8 byte columns. An empty member list can mean the design has no published signatures yet. A miss has a null owner and suggestions and sets exit status 1. Follow up with `--find` on a specific member for its requirements. Check the keyed-result guidance for the matching handler and its modifier limits. A listed name alone confers no permission.

Look for `produced_events` in `--members Quest Combat Stage.anim --json`. Quest lists 13 members and four signals. `Combat.boss_phase` reads a graph. Use `Events.boss_phase` for a committed change or `Events.phase` for the HP crossing. Producer and subscription bits differ. A null subscription bit is unassigned. For Stage, follow the listed registration, including `Stage.events.tick_receipts(fn)` for receipt batches.

When a producer-qualified spelling such as `Combat.phase` misses, the text hint points to `Events.phase`. The command exits 1 and the JSON results stay empty. The hint creates no alias or permission. Existing operations and migration redirects take priority.

For several lookups, batch them against one checked inventory. Text output has a section per query. With `--json` the ordered array contains one `{query, results}` object per request, including duplicates. Each results list matches `--find` in the same mode. An unmatched name returns an empty list and the command exits 1. Invalid input or failed discovery validation exits 2 before emitting results.

```sh
python3 -ISB designs/tools/m7_api.py --find-many Quest.advance Events.objective_changed Stage.ui.bind_objective --json
```

Try `python3 -ISB designs/tools/m7_api.py --find Ai.set_brain`. The result prints the complete `atomic` starter so copying the call preserves its transaction. To compare explicit error handling, use `--starter sim`. The result for `--find Stage.ui.bind_objective` shows both required fields. For exact member lookups, `--json` includes `canonical_member` and `starter_sites`. These point to 144 direct uses of 82 names and selectors in the 21 starters, shortest starter first. Each site includes the published file, line, UTF-8 byte column, line in the exported starter and the example text. Positions start at one. When a site exists, `starter_example.text` holds the entire shortest script once, including its mode header. `starter_example.source_line` is the first published line of that script. Its mode can differ from the member’s owner, for example when a test drives a Sim operation. An empty site list means this pilot has no example for the spelling. Use [the parser](#check-an-edit-and-preview-grants-together) for your own edits.

An IDL path matches a verb only when one public declaration owns it. For example, `sapphire.flow.start` and `sapphire.flow.define` return no match. Select `Timeline.start` or `StateMachine.start`, and use the same module for `define`. In cook mode, choose `Define.actor` to declare an actor or `Ref.actor` to reference one. For a shared domain, read `canonical_member` for the Luau spelling. For example, `sapphire.events.check` resolves to `tx:check`. Use `--find sapphire.position --mode legacy` or `--find on_phase --mode legacy` for the M6 `migration_target` and `migration_note`. A typo such as `--find Ai.set_brian` suggests `Ai.set_brain` on standard error. The lookup still exits 1. With `--json` an unmatched lookup returns an empty array. Grant estimates require the exact Luau spelling and never apply a suggestion.

An exact event search such as `Events.fact_learned` returns one `Events` record. Read `producer` for the Social domain and its source row, and `rule_when_grants` for the required Flow, Events and producer capabilities. A separate `subscription_bit` identifies the event when assigned. It is null for unnumbered events. A migration spelling such as `stage.narrative.skip_current_line` points to the canonical operation in `migration_target`.

For calls with cross-domain requirements, read `grant_context` together with `required_grants`. The record’s own `bit` identifies the owner. Both `:filter_hostile` and `:filter_alive` need Query and Actor reads. When porting `position`, pass a checked Actor to `Entity.pos` and request Entity and Actor reads. Never cast a numeric index. D2’s scene control needs both `Stage.events` and `Stage.anim`. These hints describe the named context only. The host checks each grant independently. A search cannot authorize an operation or determine a whole script’s mask.

For `Combat.on_parry_clash`, the `expansion` field shows the equivalent module-level declaration `Rule.when(Events.parry_clash):run(fn)`. Its `required_grants` include Flow (27), Events (15) and Combat (6). Check the calls inside `fn` for any additional grants.

Search for `:atomic` or `:each` to find a builder method. `Fsm.transition` redirects to `StateMachine.transition`. Leave out arguments and use free text to explore a partial name. With free text, all terms must match the same domain. A matching description identifies a design contract. It does not imply a working engine binding.

```sh
python3 -ISB designs/tools/m7_api.py --find Combat.force_move
python3 -ISB designs/tools/m7_api.py --find Combat.on_parry_clash --json
python3 -ISB designs/tools/m7_api.py --find Events.phase
python3 -ISB designs/tools/m7_api.py --find Events.fact_learned --json
python3 -ISB designs/tools/m7_api.py --find tx:check
python3 -ISB designs/tools/m7_api.py --find :filter_hostile --json
python3 -ISB designs/tools/m7_api.py --find 'Entity.pos(Actor)'
python3 -ISB designs/tools/m7_api.py --find Stage.anim.start_scene --json
python3 -ISB designs/tools/m7_api.py --find Stage.events.dialogue_turn --json
python3 -ISB designs/tools/m7_api.py --mode stage --find bind_target --json
python3 -ISB designs/tools/m7_api.py --list-starters --mode stage --json
python3 -ISB designs/tools/m7_api.py --starter scene
```

| Task | Start here | Constraint |
|---|---|---|
| Author a quest or encounter | `--mode sim` with `Quest`, `Narrative` or `Rule` | Make decisions from immutable observations. Check command errors. |
| Update a camera or widget | `--mode stage` with `Stage.camera` or `Stage.ui` | Use receipt-backed data. Keep presentation effects outside rollback. |
| Define content | `--mode cook` | Resolve typed references and reject missing names before packaging. |
| Port legacy hooks | `--mode legacy` and the [migration checklist](../subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md#porting-a-fight-script) | Preserve symbol order, sentinel values, random draws and overflow behavior. Compare against the [native M6 hook tests](../tools/legacy_hooks/README.md) at their pinned revision. |
| Have an assistant propose a change | Filter by mode, then locate one operation and read the cited row | Keep the project version, authority, symbols, state budget and intended failure behavior in the request. Verify edits against the source revision and run negative cases. |

The 32 simulation-bank entries include 29 shared runtime domains plus cook definitions, test and legacy (`31`/`28` in `v4.0` compat). The 24 presentation-bank entries include 21 runtime domains plus debug, cook and profiler definitions (`19`/`17` in `v4.0` compat). The index keeps those contexts separate.

Domain searches filter the **owner**. The `case` fixture uses five Sim operations under test isolation. To find `Actor.citizen` in it, use `--find Actor.citizen` without a test-only filter. The `dev` and `legacy` categories are search filters. Neither is a file directive.

### Find one starter that uses several names

Use `m7_context.py --using` when you know the Luau names but need a complete example showing how they fit together. Supply one runtime mode and use the exact case, receiver and selector. Start with `m7_api.py --members OWNER --json` to discover spellings. Run these commands from the kit root.

```sh
python3 -ISB designs/tools/m7_context.py --mode sim --using Rule.when Tx.run Ai.set_brain Combat.force_move
python3 -ISB designs/tools/m7_context.py --mode sim --using ':atomic' Save.state
python3 -ISB designs/tools/m7_context.py --mode sim --using Events.objective_changed Quest.advance World.set_flag --json
python3 -ISB designs/tools/m7_context.py --mode sim --using Mounts.mount Events.mount_result --json
python3 -ISB designs/tools/m7_context.py --mode stage --using 'Stage.input.bind_action(project_action)' --json
```

The first query returns explicit Knell with both `tx:check` calls and the outer failure check. The second finds Surge. Each result includes one unchanged edit view with the original code, direct sites, fixture, prerequisites, grant estimate and export and check commands. The pilot picks the example with the fewest unrelated direct names, then the fewest source lines, then the earliest starter name alphabetically. Repeating or reordering the terms leaves the result unchanged.

**One module can contain different handlers.** Querying `Events.quest_completed Quest.advance` finds Beacon and flags that completion cannot supply the occurrence for this command. In Saddle the keyed result arrives in a separate listener. In Scene, `Stage.events.sequence_ready` and `Stage.anim.set_scene_tempo` occur in one module, but the example adjusts tempo in the acknowledgment handler. Check the chosen example and validate your edit separately. A match gives no SDK availability or authorization guarantee.

| Exit | JSON status | Interpretation |
|---|---|---|
| 0 | `same_module` | Every requested name occurs directly in one published starter of the requested mode. The one entry in `edits` equals its `--bundle edits` row. The byte count and SHA-256 cover that row’s original UTF-8 text. |
| 1 | `no_direct_use` | At least one name in `missing` has no example in the requested mode. For example, `Actor.citizen` appears in the offline test only. |
| 1 | `no_joint_use` | Every name has a direct use but no starter contains the complete set. Try `Tx.run ':atomic'`. |
| 2 | No JSON | A spelling, mode, option, route or publication check failed. Read standard error. |

Misses include a shell-quoted discovery command. They leave binding availability unknown. Use `--edit NAME` for a known starter, `--bundle edits` to prefetch all 21 views or `m7_api.py --find-many` for independent discovery. The lookup reads trusted published examples and requires no analyzer. Verification of edited files still needs the offline checker and a trusted analyzer.

### When no starter uses every name

- `--using` keeps direct starter matches separate from edits. A miss still exits 1 with `no_direct_use` or `no_joint_use`. Read `requirements` and `notes` for known constraints. For example, `Events.quest_completed` cannot supply the active occurrence for `Quest.complete`. `Stage.events.when` is a registration function shared by several Stage signals. A matching cooked binding is still required for haptics.
- Try `python3 -ISB designs/tools/m7_context.py --scope --mode sim --using Events.action_pressed Coop.player_actor Actor.is_alive --json`. On a miss, optional `fixture_suggestions` show the Whistle player check or Knell scheduling modifiers where tested. Read `starter`, `direct_requested` and `adds` separately. Open `--scope --edit NAME`, export that starter, replace the single `replace` fragment with `replacement`, then check the edited file. The suggestion grants nothing and makes no SDK claim.

When a `no_joint_use` miss has exactly one project with all the requested operations in that mode, see `related_project`. The `inspect` command opens its starter bundle, including companion files in other modes. `starter_modules` lists the names. The lookup still exits 1. Separate files give no common handler or combined grants. If several projects match, the tool chooses none.

Try `python3 -ISB designs/tools/m7_context.py --mode sim --using Events.action_pressed Quest.advance --json`. Harbor Watch shows how to split the action and the quest. The action alone cannot supply the quest occurrence. In Stage, `'Stage.input.bind_action(project_action)' Stage.ui.bind_objective` leads to Signal Watch.

### Review a change to the catalogue

Discovery reads D35. Each of the 56 ownership rows has a [reviewed digest](surface.sha256) over its mode, aliases, members, redirects, producers and permission requirements. This catches accidental additions from code-formatted prose. Source line numbers and descriptive wording are free to change. If discovery stops, use `python3 -ISB designs/tools/m7_api.py --review-surface --json` to inspect the proposed identities before updating a changed row. Without `--json` the command prints candidate digests. Neither form updates files or authorizes a binding. The generated IDL remains the release authority.

### Put a small reference alongside an edit

Run `python3 -ISB designs/tools/m7_context.py` for the [ten extracts](../tools/m7_context.py). Use `--json` for exact UTF-8 sizes and SHA-256 digests. Append one name to print that pack. Try `sim` for encounter examples and signal producers, `stage` for UI and scene listeners, or `migration` for the M6 fight, cook and test examples. Use `v5-api`, `v5-sim` or `v5-stage` for the v5.9 surface. The `sim-domains` and `stage-domains` indexes support name discovery. The latter includes a documentation-only `Stage.events.frame_ui` example for sending a co-op request from a native button. Read `contract` for calling conventions and `diagnostics` for repairs.

Run `python3 -ISB designs/tools/m7_context.py --edit signal_hud` for one editable starter, its use sites, applicable prerequisites and check commands. The panel and objective resolve to `signal_quest`, and its action comes from `whistle_map`. Use `--edits` for the sizes and hashes of all 21 views. Key matching covers the published example forms.

Each extract is under 28,000 **bytes** including the header and final newline. These are design excerpts. Token counts, declaration completeness, project symbols, profile support and permission checks require the generated SDK.

Add `--scope` to see the offline fixture’s types, event fields, allowed literals and the parameters in scope at the edit site. Keep the final text block out of your source. Export just the Luau code with `python3 -ISB designs/tools/m7_api.py --starter whistle` for the first example below. Scope export checks spellings against that same fixture and rejects missing module parameters or read fields. Run the edit check with the analyzer for receivers and signatures. The fixture establishes no SDK ABI, permissions or runtime behavior.

```sh
python3 -ISB designs/tools/m7_context.py --scope --edit whistle
python3 -ISB designs/tools/m7_context.py --scope --mode sim --using Events.phase Tx.run --json
python3 -ISB designs/tools/m7_context.py --scope --bundle edits --json
```

For example, the whistle fixture also offers `Coop.player_actor(ev.slot)` returning `Actor?`. Check for `nil` before passing the actor to `Actor.is_alive`. The published starter uses neither read, so they do not appear as direct uses or change its grant estimate. Check your edited file for its own grants. Use `--scope --edits` for the matching byte counts and digests. Each scoped view stays below 18,000 UTF-8 bytes. The bundle contains all 21 views.

For several references, request one JSON bundle. Use `packs` for all ten reference packs or `edits` for all 21 starter views. Each named entry contains the same fields as the corresponding index plus `text`. Encode that string as UTF-8 with its final newline intact to reproduce the listed byte count and SHA-256 digest. The entire set is checked before output. A missing source, failed validation or oversized view exits 2 without a partial bundle. Both commands also accept `--json` explicitly.

```sh
python3 -ISB designs/tools/m7_context.py --bundle packs
python3 -ISB designs/tools/m7_context.py --bundle edits --json
```

For a known set of starters, add `--only NAME [NAME ...]` to `--bundle edits`. The same option works with `--bundle packs` and pack names. Use exact names once each. The command validates the full publication and returns only the selected JSON rows in publication order. The text and digest for each row are unchanged. An omitted row says nothing about availability or whether that file belongs to your project. The 28,000-byte bound applies separately to each reference pack. Check the total bundle size before sending several views to a model.

```sh
python3 -ISB designs/tools/m7_context.py --scope --bundle edits --only ward_order ward_panel
python3 -ISB designs/tools/m7_context.py --scope --bundle edits --only whistle_map whistle_input signal_quest signal_hud
python3 -ISB designs/tools/m7_context.py --bundle packs --only contract sim diagnostics
```

Within a Python process, inventory requests reread D35 and the reviewed surface file. Only identical D35 text at the same location can reuse a previous successful parse. Each request gets its own mutable records. The single in-memory snapshot is discarded when the process exits.

## Estimate grants for a rule

List the exact members you intend to use, including builder methods. The phase rule at the top uses four Sim grants. The next commands compare three Stage listeners.

```sh
python3 -ISB designs/tools/m7_api.py --mode sim --grants Rule.when Events.phase :where :run Tx.run tx:check Ai.set_brain Combat.force_move
python3 -ISB designs/tools/m7_api.py --mode stage --grants Stage.events.when Stage.events.sequence_ready Stage.anim.start_scene --json
python3 -ISB designs/tools/m7_api.py --mode stage --grants Stage.events.when Stage.events.craft_station_beat
python3 -ISB designs/tools/m7_api.py --mode stage --grants Stage.events.when Stage.events.dialogue_turn
```

The first command reports `0x08008060` for AI, Combat, Events and Flow. A Sim event name assumes a `Rule.when` subscription. A missing subscription number stays unassigned.

For Stage, list the event key to include its producer. `Stage.events.when` alone names only the registration method. The `registration` field shows how to subscribe, including direct callbacks such as `Stage.events.tick_receipts(fn)`. Use `Stage.events.dialogue_turn` even if you found it through the old `Stage.narrative.dialogue_turn` spelling.

| Listener | Required Stage modules | `namespace_mask` | `stage_event_mask` |
|---|---|---|---|
| Sequence ready | `events`, `anim` | `0x00000208` | `0x0000000000000004` |
| Crafting beat | `events` | `0x00000200` | `0x0000000000000020` |
| Dialogue turn | `events`, `narrative` | `0x00000A00` | `0x0000000000000040` |

Add the calls inside your handler separately. The sequence example places its Stage grants in the high 32 bits of `combined_mask` as `0x0000020800000000`. The independent `stage_event_mask` selects deliveries. Adding `Stage.events.scene_ack` changes only the delivery mask to `0x000000000000000C`. Keep hex strings intact in JSON clients to preserve all 64 bits.

`Stage.foley.contacts` reads the current callback’s receipt batch. It requires `events`, `sim_read` and `foley` (`0x00002201`). List `Stage.events.tick_receipts` alongside it to include delivery bit 0. `contacts` returns a summary for one control. To visit each contact, loop over `control_index = 1, ev.control_count` and `ordinal = 1, Stage.foley.contact_count_fast(ev.batch, control_index)`, and read `local mat_a, mat_b, cue, impulse_ns = Stage.foley.contact_at_fast(ev.batch, control_index, ordinal)`. A static `Stage.foley.bind_receipt` uses only `foley` and installs no callback.

Use `--find` for spelling, migration and ownership questions. The estimate accepts only canonical names from a single mode and reports where conditional requirements came from. It covers the supplied list only. The project compiler must still resolve overloads, transitive calls, budgets and signed grants.

**Haptics and profile limits.** List `Stage.input.play_haptic` together with the enclosing `Stage.events.when` signal. For `Stage.events.craft_station_beat` these direct uses require `0x00000202` and delivery bit 5. The preview requires a literal key in the inline callback. Verify the key and signal against the cooked `Stage.define.input_map`. Use a cooked literal action for `Stage.input.action_glyph`. The pilot accepts 1–96 ASCII letters, digits or underscores for these keys. The DesktopAAA-only `Save.kv_get` and `Save.kv_set` require the SDK capability directive. Its project checks are outside this two-line-header pilot. Writes publish at complete-input commit.

### Estimate a HUD prompt or mapped action

For a whistle handler that needs a living player, use `:run(function(ev)` and begin with `local actor = Coop.player_actor(ev.slot)`. Return early if `actor == nil or not Actor.is_alive(actor)`. The [whistle fixture](tests/whistle.luau) checks the nullable actor. The actor read changes the Sim mask from `0x0A008001` to `0x0A008005`. The standard whistle and Harbor Watch use the smaller grant set.

The HUD starter uses `Stage.ui.bind_target` without a prompt and needs only `Stage.ui` (`0x00000020`). Adding a prompt field also needs `Stage.input`. Quote the selector in the shell. In Luau, use the `declaration` from [D35’s mapped actions table](../subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md#mapped-actions), such as `Stage.ui.bind_target("hud_dodge", {prompt = "dodge"})`.

```sh
python3 -ISB designs/tools/m7_api.py --mode stage --grants 'Stage.ui.bind_target(prompt)' --json
python3 -ISB designs/tools/m7_api.py --find Stage.input.bind_action --json
python3 -ISB designs/tools/m7_api.py --mode stage --grants 'Stage.input.bind_action(request_skip_vote)'
```

| Selector for `--find` or `--grants` | Runtime Stage grants | `namespace_mask` |
|---|---|---|
| `Stage.ui.bind_target(prompt)` | `ui`, `input` | `0x00000022` |
| `Stage.input.bind_action(project_action)` | `input` | `0x00000002` |
| `Stage.input.bind_action(send_coop_action)` | `input` | `0x00000002` |
| `Stage.input.bind_action(request_skip_vote)` | `input`, `cinema` | `0x00010002` |
| `Stage.input.bind_action(request_line_skip)` | `input`, `narrative` | `0x00000802` |

For a binding, read `grant_selectors` and `selector_required` on the base member. Choose the operation explicitly for `bind_action`. Each selector includes its operation’s grant and installs no listener. The estimate lists `definition_dependencies` under `contexts`. Cook the input map with `Stage.define.input_map` and the HUD target with `Stage.define.ui`. Neither contributes a runtime grant.

For a native UI button, list the direct request and its `requires_handler` separately. For example, `--mode stage --grants Stage.events.frame_ui Stage.cinema.request_skip_vote` reports `0x00010220` and subscription bit 1. A valid activation is still required.

### Preview grants from source

Run the [parser](../tools/m7_needs.py) on an edited copy before requesting permissions. It uses the same Luau source and compiler setup as the [pilot](#run-and-type-check).

```sh
python3 -ISB designs/tools/m7_needs.py --source designs/luau/beacon.luau --json
```

The Beacon module in Harbor Watch reports `namespace_mask = 0x0C10A001`. Follow `sites` to each member's one-based line and UTF-8 byte column. The preview includes unused branches. It accepts one strict Sim or Stage source up to 64 KiB and refuses unresolved uses such as dynamic module indexing. A failed single-file preview writes the diagnostic to standard error and returns no JSON, even with `--json`. Use [`--preview-many`](#review-several-edits) for structured failure reports. Neither preview runs the game or type-checks the edit. Confirm definitions, handler requirements, consent and ownership at cook and again at the host boundary.

For a direct `Rule.when` declaration, add each optional modifier at most once. The order is `:where`, `:cooldown`, `:priority`, `:confirmed_only`, `:atomic`, then the required `:run`. In a copy of [atomic Knell](knell_atomic.luau), try inserting `:cooldown(3):priority(1):confirmed_only()` immediately before `:atomic()`. Use the [combined check](#check-an-edit-and-preview-grants-together) with `--check-example atomic` for this edit.

Cooldown counts whole gameplay ticks from 0 through 4,294,967,295. The default is zero. Priority is 0 for critical, 1 for gameplay (default) and 2 for flavor. Confirmation waits for complete inputs. The preview checks modifier order, literal scheduling bounds and nested transactions. It follows direct paths through conditional branches and early returns.

Put one transaction around a query when all its commands must succeed. An inline `:each` callback may check commands through the outer `tx:check`. The source preview rejects a `Tx.run` inside that callback even for a one-row query. The `surge` starter exposes only the implicit `:atomic()` form.

The [combined check](#check-an-edit-and-preview-grants-together) adds the two-record limit for Knell and Ward Order. With literal numeric bounds and step it examines up to the first three loop iterations. Conditional bodies, computed bounds and helpers can hide excess work. Keep the runtime budget check.

The [Knell reference host](tests/sim.luau) tests cooldown publication on commit, rejected groups and retry after confirmation. Priority is metadata in this one-listener fixture. The [scheduling tests](../tools/test_m7_scheduling_edit.py) check all 32 modifier subsets and 15 reversed or repeated pairs in the preview and, when supplied, the strict analyzer. Type checking alone accepts a `number` without establishing its integer bounds.

For each [contested claim](../subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md#claim-results) the source preview requires a literal request key (1–96 ASCII letters, digits or underscores) and exactly one matching result registration. The pilot treats one file as one issuing scope. Registration order is free. Use `Events.mount_result` for mount and dismount, `Events.affordance_result` for an affordance reservation. Filter only by key. Branch inside the handler instead of adding `:where` or `:cooldown` to the registration. The name-only `--grants` command cannot check these pairs.

Use a whole number from 0 through 65,535 for a seat or slot. The preview checks literal ordinals for `Mounts.mount`, `Mounts.dismount` and `Ai.reserve_affordance`. Cook still checks membership on the target and the host must validate computed values.

### Keep registrations reachable

Keep module registrations before exits and loops. An early `return` in the handler affects only that invocation. An early `return` in the installer can skip a required listener. Follow [Saddle](saddle.luau) and put the condition inside the listener so the installer always registers `Events.mount_result`. The source preview and combined edit check report the exit and the skipped registration. They continue to count ordinary calls in unused branches.

Use an inline `:run` or `:each` callback, a directly bound local function or a direct alias of that function. A local alias retains the function it captured, even if the original changes. For a deferred `:each`, copy a function to an unchanged local before registration and keep that binding stable. A direct module-level function assignment replaces the old callback. Conditional writes or computed callbacks can leave an unresolved target. The preview reports that use rather than silently skipping the callback's transaction checks.

The preview follows direct syntax. It recognizes statement branches, literal truth including Luau’s truthy zero, unchanged boolean locals, literal zero-trip loops and endless loops without a reachable break. A possible return in an unknown branch before registration is enough to reject the edit. It cannot prove helper behavior, general termination or arbitrary computed guards.

Use a nonzero step that actually changes the numeric index. For example, `for i = 1, 1, 0 do` can repeat indefinitely. A step of one can also stop changing a sufficiently large floating-point index. The pilot checks the first three literal trips because Knell and Ward Order each reserve two commands per transaction. A guaranteed `break` or `return` can end a path earlier. Keep transaction bounds explicit even when a preview succeeds.

### Read a failed edit check

A syntax error reports its original position and a short Luau parser hint. For example, `&&` in Knell points to `and`. Fix the first syntax error before interpreting any authoring result. The checker does not issue grants.

Knell and Ward Order count a direct command where its call executes. Comparing the return value, testing it with `not`, or storing it in a local still runs the command. In `a and b` the second expression runs only if the first is truthy. In `a or b` it runs only if the first is false or nil. Check every branch that can reach a command. A declaration alone does not execute its body.

In a `repeat` loop, `continue` still runs the `until` test. A command in that test uses a slot. A `break` skips the test and exits. An early `return` leaves the callback. If a literal loop is guaranteed to run, a check inside that loop can account for an earlier result. Keep the result check next to the command when possible. A loop that never exits cannot install a listener written after it.

Ward Order checks the guard’s presence and life before the move, then records the answer after the move. In a directly bound helper, keep the command and return path explicit. If the checker cannot resolve which helper submits the command, simplify the call. Run the linked project and VM cases to verify the intended answer and the behavior on refusal.

Keep numeric parameters finite. The starter checker catches explicit values such as `math.huge`, `1e999` and division by literal zero in durations, priorities, seat and slot indices, quest increments, random bounds, proximity queries, damage, gauge amounts, scene scale and the foley distance and interval. In the scene example, `1.0` is the nominal rate. Even a finite scale can fall outside the cooked range. Check dynamic values at the host boundary before conversion and handle rejection. A successful type check cannot prove those runtime values.

When a rule listens for completion, `Quest.complete` is a command. Use `Events.quest_completed` in the registration. If you mistype the event or use the producer’s name in its place, check the suggested member and its required mode with `m7_api.py --members Events --json`. A suggestion never changes your code or grants access.

For a mistyped literal such as `habror_watch` in the Quest or Beacon filter, look for the location of the opening quote and the expected key. The analyzer can still check the type of a computed key. For behavioral coverage, test the intended provider, target and rejection path in your own host. The pilot’s VM checks always use the published examples.

## Run and type-check

Use Python 3.9+, POSIX and a C++17 compiler (`c++` or the executable named by `CXX`). The parser and VM both need the [Cargo-pinned Luau source](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/Cargo.lock#L2594-L2597) in `$CARGO_HOME/registry/src/*/luau0-src-0.22.0+luau740/luau`. The default Cargo home is `~/.cargo`. The [runner](../tools/luau_check.py) validates the source digest and caches the compiled helper in a private temporary directory.

If the source is missing, run `cargo +1.99.0 fetch --locked --manifest-path ../../Cargo.toml` once with network access and the installed Rust 1.99.0 toolchain. If the repository's `Cargo.lock` no longer pins `0.22.0+luau740`, use a checkout at `a73ae4f` instead. Keep the same `CARGO_HOME` for the offline checks. They never fetch dependencies.

From the kit root, choose one command. The second adds strict analysis with a separate [Luau 0.740 analyzer](https://github.com/luau-lang/luau/tree/c0e346edd89066b44dca174c9f54ce84c746a540). The Cargo package omits the analyzer.

```sh
python3 -ISB designs/tools/m7_api.py --check
python3 -ISB designs/tools/m7_api.py --check --analyzer /path/to/luau-analyze
```

Both commands compile and load the Luau blocks from D2, D35 and D37 in isolation. The D37 block is a handler excerpt. The runner inserts all `21` starters into typed fixtures and executes them, the ABI probe and the Harbor, Signal and Ward projects. The test host uses local tables for identity and exception handling for aborts. The production ABI requires validated handles and bounded command storage.

### What the reference hosts test

The [simulation test](tests/sim.luau) runs successful and rejected transactions, owner isolation, expired contexts, slot exhaustion, stale actor checks and 195 phase/health combinations. The [HUD test](tests/stage.luau) checks repeated draws, target loss and reacquisition at zero HP. The [witness test](tests/witness.luau) exercises eight deliveries, a failed command, malformed high bits and slot reuse with an unchanged low word. Two live facts survive an A → B → A sequence and independent saves. Changing the owner generation or withdrawing a grant ends the old mapping. During the gap a rejected save preserves both words of the previous value. After permission returns, the next authorized read issues a fresh token automatically.

The [quest test](tests/quest.luau) runs the patrol from D35 through failure and restart. A failed objective with an alternate route keeps the slot occupied. The host queues the first activation’s terminal failure and the second activation’s start before delivering either. It matches the event revision to the bound patrol, so the first slot releases before the restart. Replaying the old failure cannot cancel the new patrol. A separate test fills all 14 notification slots. A refused start consumes no revision and a refused completion leaves the quest active. Restore rejects gaps, unknown events, malformed revision words and invalid quarantine counts.

The [beacon rule](beacon.luau) uses a codex discovery from an earlier quest to unlock a shortcut after a failed objective. Its [test](tests/beacon.luau) follows three rewards across restarts and a restore. A completion can teach the diagram, but a second handler in the same step still sees the earlier snapshot. The host also restores a full five-notice queue. As earlier notices retire, the shortcut can reuse a freed slot for a new completion. Only the next step may deliver it. Restore rejects a repeated lens failure, inconsistent progress or a mismatched reward total.

The [receipt test](tests/receipts.luau) runs D35’s complete Stage example. Two static bindings install once. A redraw alone or a missing listener grant prevents dispatch. Six deliveries exercise a spectator, an absent mandate, hidden information, a revoked grant, lost disclosure and a valid request. Only the last request displays a local prompt. The fixture cannot issue a decision.

The [scene test](tests/scene.luau) runs [D2’s callback example](../subsystems/01-character-and-physics/m7-d2-multi-actor-scenes.md) with a failed reservation and four replies. A rejected start can still carry a valid handle. The two starts reuse ordinal 1 on different frames. After a restart the tick-3 reply retains the old outcome without a handle. Only the tick-5 reply can change tempo. The [offline ABI probe](tests/abi.luau) checks handle bits, district IDs, 32 FactId cases, wide actor masks, multiple return values and interpolation with separate multiply and add operations. Treat a FactId as an opaque reference. A copy does not keep the evidence alive or grant permission to read it. Further controls hold the sequence and scene births fixed across recast, owner and asset replacement, seek and rollback.

The [area effect test](tests/surge.luau) runs D35’s `rift_surge` rule with scripted draws and again with Philox4x32-10. Visibility, hostility and liveness narrow the ordered query before its eight-hit limit. The first Philox group deals `21, 19, 24, 22, 22, 18, 19, 20` damage in target order. The next group fails on the last gauge update. All eight pairs and charge increments roll back. A retry reuses the same words. The two committed groups leave 16 charges and a cursor of 16, but the host has spent 24 of 32 words. With two attempts allowed per hit, the remaining eight words cannot cover another group. The host refuses it before querying.

The reference host checks [three Random123 vectors](https://github.com/DEShawResearch/random123/blob/v1.14.0/tests/kat_vectors#L27-L29), lane order across blocks and the final legal block. It also checks unsigned scaling to `[0, 1)`, the full signed integer range, rejection and exhaustion for `2^31 + 1` outcomes, probability draws at zero and certainty, and one-based selection with zero weights and a total of `2^32`. The author only sees the named stream and `Rng.int` in this example. Cross-target parity and production quota enforcement still need the engine.

The analyzer must reject 100 starter edits at the expected sites. These include attempts to overwrite host methods or event fields, repeat `:where(...)` or `:atomic()`, or filter after `:atomic()`. Other cases cover misspelled names, invalid objectives, incorrect argument types, calls across modes and a missing fact annotation. A bare nil default fails at the later assignment. The riding lesson tests optional subjects, action keys and immutable results.

The 73 runtime controls check an extra HUD key, a rejected witness update, premature patrol release, a missing `:atomic()`, an inflated hit limit, a draw in a predicate, clock access and stock random use. Eight exercise the whistle project, including duplicate maps, a spoofed slot, a forged signal and the wrong action predicate. Four target the beacon rule. They catch a shortcut before discovery, an incorrect watch count, a stale quest advance and a missing fallback. Six cover the riding lesson, including premature success, swapped subjects and stale acceptance.

The [cook fixture](tests/cook.luau) resolves one synthetic dependency, changes the loot weight from 8 to 12 and validates a matching HUD template. The [test fixture](tests/case.luau) drives one simulation step and one Stage frame. It verifies the attempted interaction, denial cause, identities and assertion order. The tests reject an omitted step, wrong offer and stale tester. The allocation, budget and save assertions here check that the example requests the right evidence. They do not measure a game or qualify a shipping policy.

The runner’s `--pilot` mode removes `os`, `math.random`, `math.randomseed` and `math.noise` before loading assembled examples. Use only trusted fixtures. These narrow checks leave full sandbox verification to the SDK. Separate source checks preserve the final error branches on Knell, the receipt prompt, the whistle rule, the riding lesson and both scene submissions because omitting those returns produces the same VM behavior. The SDK still needs semantic checks for exact records and handle provenance, plus general error handling checks under `SAP013`.

The separate [two-mode frontend check](../tools/luau_types/README.md) loads test declaration files and checks three starters without the wrapper. Its 40 cases include six accepted inputs, 30 expected refusals and four known gaps in static checking. For example, strict Luau can accept a call that silently drops an outer `Tx.run` error. Use `tx:check` for each command and test the single outer result as Knell does. The [combined edit check](#check-an-edit-and-preview-grants-together) catches the four patterns in the pilot wrappers.

### Check event inference at catalogue scale

With `--analyzer`, the [signal fixture](tests/signals.luau) checks all four D35 Sim examples together. One generic signature preserves every `Rule.when` call as written. The event key tells the analyzer which callback payload and filter arguments to expect. For example, `Events.phase` takes no filter and `Events.field_reaction` accepts an optional reaction filter. The [Surge lesson](tests/surge.luau) checks that an unrelated reaction is ignored, so keep its `arcane_overload` filter to reproduce that behavior. A successful type check cannot prove the same behavior after removing it. The analyzer distinguishes `Events.quest_started` from `Events.quest_failed` even though both deliver a `QuestEvent`.

The check uses all 131 canonical Sim signal names and adds 125 placeholders to reach 256. Six registrations use the published payloads. Each of the other 250 callbacks reads a distinct synthetic tag. For `Events.mount_result` and `Events.affordance_result`, the fixture declares one request key per event. The analyzer rejects an omitted filter or an unknown key at either call site. The 28 negative cases also cover malformed signals, swapped keys, invalid filters, payload errors, read-only fields and methods, and the three invalid builder sequences above.

The full catalogue accepts the ordered [scheduling modifiers](#preview-grants-from-source) as well as the original short chains. The smaller edit wrappers expose only the calls supported by that starter. To check all 32 subsets and the invalid order, type and receiver controls, run `LUAU_ANALYZER=/path/to/luau-analyze python3 -ISB designs/tools/test_m7_catalogue_scheduling.py`. Always use direct colon calls. Luau can type a detached generic method reused on an otherwise compatible receiver.

The Surge host applies visibility and requested predicates before taking the hit limit. A missing relationship is excluded only when hostility is required. The example reserves 16 of its 32 step records before the handler enters, even for a query that turns out empty. With 15 free it refuses entry, while 16 free can fit. This bound and the two-record Knell limit describe their fixtures. Charge actual retained records and draws separately.

The [paired frontend measurements](../tools/luau_types/README.md#optional-cost-of-rechecking-one-edited-file) compare the generic declaration with grouped overloads and specialized declarations. To reproduce the original comparison, the benchmark keeps the earlier builder declaration and all 250 synthetic callbacks unfiltered. The generic signature was faster than grouped overloads in all 288 paired rechecks. This measures warm type checking only.

A separate check generates all eleven Stage registrations from D35 with distinct synthetic payloads. It requires the analyzer to reject a dialogue handler registered under the voice tier key.

The generated catalogue never runs or grants capabilities. Scripts need no access to metatables. In unrestricted Luau a table can imitate a signal’s structure and a valid filter can contain extra fields. The SDK must still resolve each host binding, check the literal key and exact fields against the IDL, and enforce permissions at cook and runtime.

These are trusted local fixtures. The runner is unsuitable for executing third-party mods.

---

<a id="sapphirehostapi-v50-aaa-quickstart--showcase-index"></a>
## `SapphireHostApi v5.9` AAA Quickstart & Showcase Index

`SapphireHostApi v5.9` / `WorldHostAbi v5.9` (Pillar-02 World, Rendering, Cinema, Animation, VFX, Nav, Tactical AI & Creatures Excellence Edition, [D35](../subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md)) builds directly atop `v5.8` across the full **`32/32` `--@sim` (`0xFFFF_FFFF`)** and **`24/32` `--@stage` (`0x00FF_FFFF`, `21` runtime `0x00F7_FAFF`)** AAA surface (`56` domains [`+0` new domain bits], `1,739` canonical entries = `1,528` non-event members + `211` events [`182` Sim + `29` Stage], `2,219` discovery keys, `789` unique `wire_cmd_id`s with `0` collisions, `294` contiguous logical fastcalls [`0..=293`] with `207` members bound to physical `luauF_table[200..=228]` and `[232..=235]` Sim & `luauF_table[236..=255]` Stage [`229` internal, `230..=231` spare, `133..=199` upstream runway untouched], `100%` runtime Sim + Stage `required_grants`, `0` `any`/`PodMap`/`PodView`/`DefinitionSpec`, `0` fixed-step `{ T }` table allocations, `11` canonical `LUTAG` tags `0..=10` [+24 living-world, +7 v5.6 Stage `143..=149`, +5 v5.7 `150..=154`, and +3 revived `56/141/142` + +6 v5.8 Pillar-02 `HandleKind`s `57..=59, 155..=157`], `67` frozen `[[wire_buffers]]` [`61` `align(16)` + `4` `align(8)` + `2` `align(4)`], `33` nominal units, `92` closed enums, `24` redirects, `72` SARIF rules `SAP001`–`SAP072`, `18` `<= 16 KiB` AI packs [max `15,762 B`, cap `16,384 B`] covering `100%` [`55/55`] non-legacy domains with `0` dropped Pillar-02 members) while preserving all `21` `v4.0` starters above (`55` total starters = `21` v4 + `34` v5), `v5.0`–`v5.8` scripts and `G1` `.sscript v1` replay parity verbatim. `15` Luau `0.740` benchmark gates and `86` native runtime tests check it.

### What `v5.9` adds to `v4.0` (Pillar-02 Excellence, `WorldRenderCore v2`, Procedural Graphics & PCG, UX/Audio/Studio/A11y/Co-op, Living-World, `AnimCore v2`, `RenderCore v2`, `PhysicsCore v2` & `SimJobs`/`StageJobs`)

| Capability | `v4.0` Baseline | `v5.9` Canonical Surface |
|---|---|---|
| **Rule registration** | 6-state ordered fluent chain (`Rule.when(...):where(...):cooldown(...):priority(...):confirmed_only():atomic():run(fn)`) + manual `if err then return end` guards | Atomic-by-default **`Rule.on(Events.<Domain>.<sig>, opts?, fn)`** + restored **6-state compile-time `Rule` FSM** on `Rule.when` (`RuleBuilder` -> `RuleFiltered` -> `RuleCooled` -> `RulePrioritized` -> `RuleConfirmed` -> `RuleAtomic`) |
| **Handles & `BitMask64<T>`** | `0x433` `f64` (`12`-bit gen) + 2-return `(lo, hi)` `BitMask64` | Unified canonical **`LUTAG 0..=10`** (`0..4`, `6` and `7` = `Handle64` `[kind:8 \| gen:24 \| slot:32]`, except a persistent `ObjectId` in tag `1` `[kind:8 = 193 \| zero:8 \| id:48]` and `FactId` in tag `2` `[kind:8 = 203 \| zero:8 \| gen:35 \| slot:13]`; `5` = raw query cursor, `8 = BitMask64`, `9 = StructRef64` `[dom:1 \| table:15 \| schema:12 \| gen:12 \| row:24]` 0-based hook-scoped, `10 = KernelHandle64`; +24 living-world, +7 v5.6 Stage, +5 v5.7, +3 revived `56/141/142`, and +6 v5.8 Pillar-02 `57..=59, 155..=157`; `LUTAG 5/8/9/10` rejected by `Handle64.index`/`gen`) |
| **Flags vs. counters** | Overloaded `World.flag` (signed `i32` truthy-zero trap vs. `boolean`) | **`World.flag` / `World.flag_bool` / `World.flag_i32`** + **`World.counter` / `World.set_counter` / `World.add_counter`** (`i32`) |
| **Zero-copy ECS & Physics** | Per-entity `QueryView` loop (`25` FFI calls) + allocating `{ T }` returns | Pinned reusable **`BatchView` / `PhysicsBatchView` / `QueryBuffer64`** userdata with direct Luau `buffer` columns (`.entity_buf`, `.hp_buf`, `.poise_buf`, `.pos_x_buf`, `.vel_buf`, `.flags_buf`), **`Combat.aoe_apply_batch`**, **`Physics.raycast_batch`**, **`Physics.submit_batch`**, **`Nav.find_path_buf`** / **`Nav.find_paths_batch`**, and **`Character`** controller (`0` fixed-step `{ T }` table returns!) |
| **Deterministic Timers & Events** | Closure-allocating `Timer.after(ticks, fn)` (`SAP003`/`SAP019` trap) | Module-scope **`Timer.define(key, handler)`** + **`Timer.arm(key, target, ticks, payload)`** (`0` closure allocs, 100% rollback/save-safe) + **`Define.event`** & **`Define.state_tree`** |
| **Full `Stage.anim` (`AnimCore v2`)** | `12` sparse ops (`8` missing grants) | **`65` zero-alloc `Stage.anim` ops** (all `Stage.anim`-granted): Motion Matching, Bitset Chooser, Warping, Dead Blending, Montages, PBIK/Foot-Lock, 52-FACS + `set_audio_to_facs`, rational `PoseCadence` (`set_cadence_rational`), `RigOp16` (`set_rig_param`), `trigger_getup_match`, creature IK/wings/slime (`set_creature_ik_target`, `set_wing_state`, `set_slime_impulse`), `FluidStrandHandle (141)` + `ClothPinHandle (142)` (`BitMask64<ClothPinSlot>`), 7-float `get_socket_pose_fast`, `anim_stats_fast`, and **`AnimCmd32`** (`pack_cmd` + `batch_submit`) |
| **AAA `RenderCore v2` & `WorldRenderCore v2` (`24/32` Stage)** | `6` coarse `Stage.render` ops; `125` empty Stage grants; no lighting/post/mesh/decal | **`Stage.light`** (`HeroLightRig16` batch, `LightClusterV2`, `AtmoLutV2` [`aerial_perspective_m`], `HI6 v2.1` post-F4/Hi-Z `Step 17B-pre`, `BI5`, `HI3 v2`, ocean state, `WindVolumeHandle`), **`Stage.post`** (`TonemapMode`, Karis bloom, `TSR v2` Zero-RT Inline F4 reactive synthesis [retiring `R8Unorm`], HDR10 BT.2087, `ST8` one-way strobe guard + `strobe_budget_fast`, `drr_stats_fast`), **`Stage.mesh`** (`InstanceXform48`, `MeshletDagV2`, `CrowdInstance32`, `SwarmInstanceData32`), **`Stage.decal`** (`DecalCmd48` `HI7`, pool-safe `try_spawn`, `stats_fast`), `MaterialParam` `0..27` + `Stage.material.{pack_param_cmd,set_batch,set_anisotropy,set_transmission,set_hair_marschner}`, `Stage.cinema` rational `i64` scrub/grammar shots/`ST8` cut-ins, WebGPU-Core `R16Float`/`Rg16Float`, **`+0` ML/MH compute PSOs (strictly `1` = `L6_SKINNING`)** |
| **Pillar-02 Nav, AI, Mounts, Env & Stage Batch (`v5.8`, Gate 15)** | `60/112` `v5_stage_noop_nil` stubs; `7` missing namespaces in `luau_runner.cpp`; bare `water_height`; `v4.0`-only `Mounts`; `72` dropped Pillar-02 pack members | **`15` new `align(16)` wire structs** (`AnimCmd32`, `VfxSpawnCmd32`, `CrowdInstance32`, `SwarmInstanceData32`, `NavPathReq32`, `NavPathPt16`, `EqsReq32`, `EqsScorePt16`, `SensoryReport32`, `SwarmState32`, `SwarmCmd32`, `WaterWindSample32`, `SpellImpulseCmd64`, `InteractSplat32`, `CinemaTrackCmd32`), `3` revived + `6` new `HandleKind`s (`56..=59, 141..=142, 155..=157`), `luau_runner.cpp` `B1`/`B2` hardened (`0` `v5_stage_noop_nil` stubs, all `7` namespaces wired), `AtmoSkySpec.aerial_perspective_m`, 4-state `WaterSurfaceState`, `LBF 224..=228/236/254/255`, **`10` new events** (`7` Sim + `3` Stage), security-hardened `St8StrobeGuard` / `Stage.audio.pack_cmd` / `--strict-sandbox` / `CutinPresetSpec` / slot `236`/`255` dispatch, and Real Luau `0.740` **Gate 15** (`576 -> 9` FFI = **`-98.44%`**, `18,000` VM fastcall hits, `0` GC [`v5_hook_onallocate=0`, `os_allocs=0`], `0` Sapphire FMA, `4/4` hostile negative controls PASS, digest `0x87cb0e8b0b604bd9`; its CPU time is `21.94 → 3.75 µs` (`−82.9%`)) |
| **AAA `PhysicsCore v2` (`v5.3` Physics Excellence)** | Unspecified batch strides; `639` empty Sim grants; S3-breaking `create_joint`; `f32` `platform_pose_f64`; raw string masks | `12` frozen `#[repr(C, align(16))]` **`32 B`/`48 B` binary buffers** (`RayReq32`, `RayHit32`, `RayReq48`, `RayHit48`, `SweepReq48`, `SweepHit48`, `PhysCmd32`, `BodyState48`, `WheelContact32`, `ContactEvent48`, `EntityXform48`, `PhysDebugCmd32`) + **`Physics.pack_*`/`unpack_*`**, **`Physics.submit_batch`**, canonicalized `buffer.readf32`/`writef32` (`-0.0 -> +0.0`, NaN -> `+qNaN`, `0` FMA), **`CollisionLayer.mask(...)`** (`BitMask64`), **`Vehicles.platform_pose_dvec3`** (`f64`), filtered contacts/sensors, `Stage.IS_DEV` `Stage.debug.set_physics_overlay`, `+86` additive ops, `+14` events, **`100%` Sim+Stage `required_grants`**, and **`[M]` Gate 10** (CPU `−76.0%`, label meets target; `400 -> 3` = **`99.25%`** FFI savings, `2,400` VM fastcall hits, `0` allocs, `0` Sapphire FMA) |
| **Compute Kernels, Value Types & L4/L5 Parallel Jobs (`v5.4`, `SC7`–`SC11`)** | Single-threaded Luau loops; heap-allocated entity tables; no custom parallel compute | **`SapphireKernelIr v1`** (`SkernelHeader64`, `KernelOp8`, `VmRegisterFile` `8,960 B`, `#![forbid(unsafe_code)]` **`SimKernelVM`** + optional zero-FMA **`KernelAot`**), **`Define.value_struct` / `Define.soa_table`** (`ChunkSoA64`, Opt-In Slice 26 `0 B` off / `256/2,048 KiB`), **`StructRef64`** (`LUTAG 9`, `luauF_table[223]`), L4 **`--@job`** (`Jobs.*`, `SimCmd32`, `luauF_table[222]`, Hot-Near `"delta_stripe"` + `"clamp_canonical"`, `ComputeJobFuel`), L5 **`--@stage --@job`** (`Stage.jobs.*` in `Stage.render` bit `7`, `StageSoaArena`, closed 8-op `StageCmd32` w/ `ST8` clamp & `+0` PSOs, `luauF_table[255]`, `StageJobFuel`), and **`[M]` Gate 11** (CPU `−89.5%`, label meets target; `1,026 -> 8` = **`99.22%`** FFI, `6,400` fastcalls, `0` allocs, `0` Sapphire FMA) |
| **Living-World Excellence (`v5.5`, Gate 12)** | Per-citizen table-return calls; S3 `record_fact` paradox; unguarded `time_skip`; blind Stage map/debug | **`10` frozen living-world wire buffers** (`CitizenState48`, `SocialEdge32`, `MarketRow32`, `TradeOrder32`, `PolityState48`, `ScheduleSlot32`, `HabitatRow32`, `FieldSample32`, `LivingCmd32` [rejects `op >= 0x8000` SO6-sealed!], `MapPinCmd32`), **`11` declarative `--@cook` builders** (`Define.{society,deontic_rule,routine,commodity,market,treaty_template,biome,species,field_channel,worldforge_preset,emergent_quest}`), zero-alloc `*_fast()`/`*_batch()` across `World`, `Social`, `Economy`, `Politics`, `Living`, `Fields`, `Query`, `Stage.{sim_read,map,debug,profiler}`, S3-safe keyed `Social.request_record_fact` -> `Events.Social.fact_result` & `Quest.spawn_emergent` -> `Events.Quest.emergent_result`, `World.time_skip_checked` (`seal_5_coop_vote` + `complete_input_barrier`), `Struct.bind_world_table` + `Jobs.dispatch_living_batch`, complete `24`-op `PredOp8 v2.2`, constant-time `DisclosureMapV2`, and Luau `0.740` **Gate 12** (synthetic all-table updates and a separate byte-checked district preview) |
| **UX, Audio, Loc, A11y, Studio, Co-op & LiveOps (`v5.6`, Gate 13)** | Scalar UI/Audio/Loc loops; allocating `*View` getters; missing A11y/Studio/LiveOps surface | **`10` frozen `align(16)` wire buffers** (`UiPatchCmd32`, `UiSpringCmd32`, `AudioCmd32`, `AudioRtpcCmd16`, `LocFormatReq32`, `A11yNodeCmd32`, `SdhCueCmd32`, `DebugTraceCmd32`, `StudioPatchCmd32`, `CoopPeerRow32`), **`11` declarative `--@cook` builders**, zero-alloc `Stage.{ui,audio,foley,loc,a11y,debug,profiler,studio,sim_read,platform}` & deterministic Sim `Coop`/`Save`/`LiveOps` (`+0` domain bits, `+7` Stage HandleKinds `143..=149` inside `LUTAG 4`), pause-immune Menu TTS (`Stage.a11y.speak_menu`), local-only HID haptics, `Stage.IS_DEV`-stripped Studio/Causal/Compact Columnar Snapshot (CCS)/SpeculativeDiff, `13` physical LBF slots (Sim `214..=216`, Stage `238..=247`), and Real Luau `0.740` **Gate 13** (`ui_audio_debug_coop_batch`) |
| **Procedural Graphics & Luau PCG (`v5.7`, Gate 14)** | Static meshes/textures only; non-deterministic float `math.noise`; no runtime dynamic meshes/textures or cook shader graphs | **`5` frozen `align(16)` wire buffers** (`DynMeshUploadCmd32`, `DynTexUploadCmd32`, `CustomDispatchCmd32`, `NoiseTileReq32`, `WfcCellOut16`) + `16 B` `align(4)` `CoreVertexMl16` (unsigned normalized `u16` positions inside the mesh bounds), **`9` declarative `--@cook` builders** (`Define.{terrain_graph,erosion_pass,scatter_rule,wfc_ruleset,grammar_rule}`, `Stage.define.{material_graph,vfx_graph,custom_shader,compute_kernel}`), cross-mode pure-integer `Q16` `KernelMath.noise_*`, async `Craft.solve_wfc` (`commit_tick = request_tick + K_lead`, `WfcOffStepScratch <= 16 KiB`, `0 B` Pool 5) + confirmed `Politics.stamp_modular_settlement`, pooled zero-PSO `DynamicMeshHandle` (`150`) & `DynamicTexHandle` (`151`), Desktop-only `DL`/`DH` audited WGSL compute/custom passes (`0` ML/MH custom slots, mandatory `mobile_fallback`, banned in `.sapphireugc`), `9` physical LBF slots (Sim `217..=219`, Stage `248..=253`), and Real Luau `0.740` **Gate 14** (`procgen_mesh_tex_noise_wfc_batch`) |
| **IDL-first SSOT, SARIF & AI Packs** | D35 Markdown regex scraping; 40 wire collisions; 4 packs > 18 KiB | **`designs/tools/luau_api_idl.toml` v5.9** (`56` domains, `1,739` entries = `1,528` members + `211` events, `2,219` discovery keys, `789` wire IDs, `67` `[[wire_buffers]]` [`61` `align(16)` + `4` `align(8)` + `2` `align(4)`; `v5.9` adds `SdfCarveCmd16`, `CoreVertexMl16`, `SpeculativeDiffReceipt64`, `QuestBindRow16`, `MemoryEpisodeRow16` and `RagPreviewRow16`], `11` `LUTAG`s, `294` logical fastcalls) generating strict zero-`any` `v5_{sim,stage,cook,test}.d.luau` with `33` nominal unit brands, `92` closed enums, unified short `--@grants`, SARIF **`SAP001`–`SAP072`** (`72` rules, `--sarif`), and **`18` `<= 16 KiB` progressive AI packs** (max **`15,762 B`**, `100%` `55/55` non-legacy domain coverage incl. `v5-diagnostics`, `v5-diagnostics-ext`, `v5-world-nav-creatures`, `v5-cinema-vfx-env`, `0` dropped Pillar-02 members) |

### Quickstart: write a `v5.9` atomic rule

```text
--!strict
--@sim
--@grants actor, combat, fields, query, save, events, flow
local state = Save.state_v2("boss_surge", 2, { charges = 0 })

Rule.on(Events.Fields.field_reaction, {
    where = function(ev) return ev.reaction == "arcane_overload" end,
    priority = "early",
    coalesce = "per_tick",
}, function(ev)
    local targets = Query.batch_view(ev.origin, 12.0, { max_hits = 8, hostile_only = true })
    if targets:count() == 0 then return end
    Combat.aoe_apply_batch(targets, targets:to_mask64(), { amount = 21, kind = "arcane", gauge = "arcane", gauge_amount = 128 }) -- signed Q8 delta: 256 is one gauge
    state.charges += targets:count()
end)
```

The Luau 0.740 analyzer infers the payload of `ev` when a handler passes it on or compares a field. `Rule.on` and `Stage.events.when` take the signal and the handler in one call, so there the analyzer refuses arithmetic on a payload field and a stored field after a nil check. Name the type of the field first, `local health: number = ev.health`, or write the payload type of the parameter, as [sim_nav_tactical_ai_batch](v5/sim_nav_tactical_ai_batch.luau) does. In the same two calls the analyzer accepts a misspelled field that is only tested, compared with `==`, passed to an optional or untyped parameter, or typed as optional, so `if ev.heath ~= nil then` passes there. `Rule.when(signal):run(handler)` has neither limit. The published starters are compared with the events of the IDL by [test_m7_luau_v5.py](../tools/test_m7_luau_v5.py).

### AAA `v5.9` Showcase Index (`designs/luau/v5/`)

All `34` standalone AAA showcase modules (`21` v4 + `34` v5 = `55` total starters) live under `designs/luau/v5/` with strict `--!strict`, mode, `--@grants` headers, `0` `any` escapes and `0` SARIF `SAP001`–`SAP072` warnings or errors. `30` of the `34` run end-to-end in `v5_{sim,stage,cook_test}_suite.luau` (`14` + `11` + `5`). `sim_nav_tactical_ai_batch`, `sim_world_weather_wyvern_swarm`, `stage_cinema_anime_hero_rig` and `stage_openworld_env_crowd_splats` load and run selected events only in `test_m7_luau_v5_native.py`:

| Showcase Module | Mode | Domains & `v5.9` Features Exercised |
|---|---|---|
| [combat_boss.luau](v5/combat_boss.luau) | `--@sim` | Multi-phase boss + nil-narrowed AoE `rift_surge`: `Rule.on(Events.Combat.phase, ...)`, pinned `QueryBuffer64`, `Combat.aoe_damage_and_gauge`, `World.add_counter`, `World.set_counter`, `Save.state_v2` |
| [physics_grapple.luau](v5/physics_grapple.luau) | `--@sim` | Co-op & rollback-safe Jolt grapple: `Save.state_v2` per-slot handles, `CollisionLayer.mask(...)`, `Physics.sweep_capsule`, S3-safe `Physics.request_joint` + `Events.Physics.joint_result`, `0`-ULP `Math.normalize`/`Math.lerp`, zero-alloc `Timer.define` + `Timer.arm` |
| [ai_squad.luau](v5/ai_squad.luau) | `--@sim` | Squad flanking & stealth reaction: `Rule.on(Events.Stealth.anomaly_spotted, { coalesce = "per_tick" }, ...)`, nil-narrowed `Entity.pos`, `Ai.eqs_best_point`, `Combat.command_squad`, 6-arg `Arcane.time_volume` |
| [inventory_trade.luau](v5/inventory_trade.luau) | `--@sim` | Sim bit `31` `Inventory.{has,add,remove,equip}`, `Economy.{home_district,market_quote_fast,execute_trade}`, `Craft.synthesize` -> `Events.Craft.item_synthesized`, `Entity.object_core` (`wear_q8`, `residue_mask`), transactional `Tx.run` |
| [dialogue_quest.luau](v5/dialogue_quest.luau) | `--@sim` | Branching narrative & fail-forward quest with inline `on_result` claim continuation (`Mounts.mount`), `Social.request_record_fact` -> keyed `Events.Social.fact_result`, and `Quest.advance` from `Events.Quest.objective_changed` once `Social.knows_fact` confirms the recorded oath |
| [coop_raid.luau](v5/coop_raid.luau) | `--@sim` | 4-player co-op raid: `confirmed_only = true`, exact `u48` `Progression.delta_resource_pool`, world-scoped `Progression.create_rollback_anchor`, `World.realm_hop`, `Events.Coop.coop_action_rpc` with one vote per slot in `Save.state_v2("coop_raid", 2)` (needs the save grant) |
| [anim_character_batch.luau](v5/anim_character_batch.luau) | `--@sim` | **AAA `v5.1`/`v5.3` showcase:** `Character.{ground_state,mantle_probe,dash,set_mode}`, zero-copy `Query.batch_view` (`buffer.readi32(view.hp_buf, ...)`), frozen `RayReq32`/`RayHit32` via `Physics.{pack_ray,raycast_batch,unpack_ray_hit}`, `Combat.{aoe_apply_batch,apply_hitstop}`, `Timer.define`/`Timer.arm`, `Events.Actor.anim_window` |
| [physics_batch_sensors.luau](v5/physics_batch_sensors.luau) | `--@sim` | **AAA `v5.3` `PhysicsCore v2` batch & sensor showcase:** Pre-allocated `RayReq32`/`RayHit32`/`PhysCmd32` buffers, `Events.Physics.post_step`, `CollisionLayer.mask(...)`, `Physics.{pack_ray,raycast_batch,unpack_ray_hit,pack_cmd,submit_batch}`, `Physics.set_contact_monitor`, filtered `Events.Physics.contact_enter`, `Physics.request_sensor`, `Physics.sample_water` |
| [physics_vehicles_contraption.luau](v5/physics_vehicles_contraption.luau) | `--@sim` | **AAA `v5.3` vehicles, contraptions & traversal showcase:** `Vehicles.{set_wheeled_controls,wheel_contacts,drivetrain_state,platform_pose_dvec3,set_traffic_tier_pin}` (`WheelContact32` + `f64` platforms), `Physics.{set_joint_drive,set_joint_break_threshold,damage_destructible}`, `Character.{wall_state,swing_attach,swing_release}` |
| [sim_jobs_seekers_struct.luau](v5/sim_jobs_seekers_struct.luau) | `--@sim` | **AAA `v5.4` L4 parallel compute & zero-GC value-struct showcase:** `ChunkSoA64` `SeekerState` with Hot-Near `"delta_stripe"` split, `StructRef64` (`LUTAG 9`) 0-based dot-syntax, `--@job` `Jobs.define`/`Jobs.enqueue_s2`, `KernelMath.*`, deterministic reductions, and `SimCmd32` emission (`0` GC allocs, `W=1..8` bit-exact) |
| [living_society_economy_batch.luau](v5/living_society_economy_batch.luau) | `--@sim` | **AAA `v5.5` Living-World batch showcase:** `World.calendar_fast`, `Social.{read_citizens_batch,read_edges_batch,dyadic_axes_fast,pack_cmd,submit_batch,request_record_fact}`, `Economy.{read_markets_batch,pack_trade_order,submit_orders_batch}`, `Politics.{jurisdiction_at_fast,read_polities_batch,eval_deontic_law}`, `Living.{read_schedules_batch,read_habitats_batch}`, `Fields.sample_batch`, `Quest.spawn_emergent`, keyed `Events.Social.fact_result` & `Events.Quest.emergent_result`, confirmed `World.time_skip_checked` |
| [living_kernel_vm_district.luau](v5/living_kernel_vm_district.luau) | `--@sim` | **District meal preview** uses `flow` and `social` to read `ws/citizens_hot`. The harness runs the callback. The native pilot binds `living/district_morale_step` to a fixed predicate. `Jobs.dispatch_living_batch` fills a preallocated buffer and the example reports its count (`-1` on failure), leaving citizen state unchanged. Applying those proposals requires a separate `Social.submit_batch`. |
| [coop_save_liveops_telemetry.luau](v5/coop_save_liveops_telemetry.luau) | `--@sim` | **AAA `v5.6` Co-op, Save & LiveOps showcase:** `CoopPeerRow32` `Coop.read_peers_batch`, `confirmed_only` `Coop.request_calendar_vote` / `Save.request_checkpoint` / `Save.kv_delete`, `Save.{snapshot_meta_fast,dirty_stripes_fast}`, deterministic `LiveOps.{content_revision_fast,feature_flag,event_schedule_active,ugc_quota_fast}` |
| [sim_pcg_wfc_settlement.luau](v5/sim_pcg_wfc_settlement.luau) | `--@sim` | **AAA `v5.7` deterministic L4 Sim PCG showcase:** `World.pcg_seed_fast`, pure-integer `Q16` `KernelMath.noise_*` & `NoiseTileReq32` `noise_fill_tile_buf`, async `Craft.solve_wfc` -> `Events.Craft.wfc_solve_ready` + `WfcCellOut16` `Craft.{wfc_status_fast,wfc_result_buf}`, confirmed `Politics.stamp_modular_settlement` -> `Events.Politics.settlement_stamped` |
| [sim_nav_tactical_ai_batch.luau](v5/sim_nav_tactical_ai_batch.luau) | `--@sim` | **AAA `v5.8` Pillar-02 L4 NavMesh, FlowField & 5-Sense Tactical AI showcase:** Keyed `NavCutHandle` (`Nav.request_nav_cut`/`release_nav_cut` -> `Events.Nav.nav_cut_result`), `NavPathReq32` -> `NavPathPt16` (`Nav.pack_path_req`/`find_paths_batch`), `FlowFieldHandle` (`subscribe_flow_field`/`sample_flow_batch`/`release_flow_field`), 5-channel `SensoryOcclusionBit` portals (`set_portal_occlusion`), `WaystoneId` (`waystone_state_fast`/`travel_waystone_id`), `Nav.{tile_stats_fast,set_offmesh_link_enabled,reachable_ex,distance_ex}`, `Ai.{eqs_query_batch,perception_batch,query_smart_objects_buf,emit_sound_band,request_attack_token,release_attack_token,set_alert_level,statetree_state_fast,light_gem_fast}`, `Events.Ai.perception_alert`, and `Events.Nav.{tile_rebuilt,goal_reached}` |
| [sim_world_weather_wyvern_swarm.luau](v5/sim_world_weather_wyvern_swarm.luau) | `--@sim` | **AAA `v5.8` Pillar-02 L4 World Env, Wyvern Flight, Swarms & Impulses showcase:** 4-state `WaterSurfaceState` `World.sample_water_fast` + `WaterWindSample32` `World.{sample_water_batch,sample_wind_batch}` + `sample_biome_shelter_fast` + `interior_at_fast`, `Living.set_crowd_density_bias`, confirmed `World.{set_weather,trigger_lightning}` -> `Events.World.lightning_strike`, `SpellImpulseCmd64` (`Fields.pack_spell_impulse`/`submit_spell_impulses_batch`) + confirmed `Fields.carve_sdf_batch`, `World.{set_flight_stream_hint,is_flight_corridor_ready}`, `Mounts.{set_flight_inputs,flight_state_fast,mount_state_fast,bond_action_v2,set_pet_stance,anatomy_zone_fast,damage_anatomy_zone}` -> `Events.Mounts.anatomy_broken`, and `SwarmHandle` (`Mounts.{spawn_swarm,pack_swarm_cmd,submit_swarm_cmds_batch,read_swarms_batch,despawn_swarm}` -> `Events.Mounts.swarm_event`) |
| [stage_hud_vfx.luau](v5/stage_hud_vfx.luau) | `--@stage` | Zero-VM `StageFastBindEngine`: `Stage.events.tick_receipts`, `Stage.ui.{bind_target,bind_panel,push_screen,show_toast}`, `Stage.vfx.{bind_receipt,spawn_beam}`, `Stage.camera`, `Stage.audio`, `Stage.foley.contacts`, zero-alloc `Stage.loc.format_args` |
| [stage_profiler_debug.luau](v5/stage_profiler_debug.luau) | `--@stage` | Dev-only `Stage.IS_DEV`-guarded `Stage.events.frame_ui`, `Stage.profiler.{begin_zone,scope_begin,scope_end,vm_stats_fast,assert_zero_allocs}` (Stage bit `19`), zero-alloc `Stage.debug.draw_text_id` |
| [stage_anim_v51.luau](v5/stage_anim_v51.luau) | `--@stage` | **AAA `AnimCore v2` showcase:** `Stage.anim.{set_motion_db,set_chooser_tags,set_trajectory_hint,force_pose_search,set_warp_target,play_montage,crossfade_inertial,set_ik_target,set_foot_lock,set_facial_weights_buf,set_cadence,trigger_smear,set_physics_profile,batch_submit}`, `Stage.ui.bind_viewmodel`, `Stage.audio.set_music_stem` |
| [stage_pbr_lighting_post.luau](v5/stage_pbr_lighting_post.luau) | `--@stage` | **AAA `v5.2`/`v5.8` `RenderCore v2` lighting & post showcase:** `Stage.events.display_changed`, `Stage.render.{capabilities,set_workflow_defaults,set_gi_params,set_shadow_params}`, `Stage.light.{set_sky_atmo [`aerial_perspective_m`],set_clouds,set_fog,pack_hero_rig,submit_hero_rigs_batch}` (`HeroLightRig16`), `Stage.post.{set_tonemap,set_bloom,set_upscaler,set_hdr_output,set_bokeh_dof,strobe_budget_fast,trigger_impact_frame}`, `Stage.material.set_emissive` |
| [stage_render_batch_256.luau](v5/stage_render_batch_256.luau) | `--@stage` | **AAA `v5.2`/`v5.6` zero-alloc batched render showcase:** `Stage.events.frame_render`, `Stage.render.pack_handle`, `MaterialParam.*`, `Stage.material.set_batch` (`MatParamCmd16`), `Stage.mesh.submit_instances_buf` (`InstanceXform48`), `Stage.decal.spawn_batch` (`DecalCmd48`), `Stage.profiler.{render_graph_stats_fast,counter_id,assert_zero_allocs}` |
| [stage_physics_debug_fx.luau](v5/stage_physics_debug_fx.luau) | `--@stage` | **AAA `v5.3`/`v5.6` physics debug & physical-FX showcase:** `Stage.IS_DEV`-guarded `Stage.debug.{set_physics_overlay,draw_physics_body,draw_polyline_buf}` (`PhysicsDebugFlag.mask`), `Stage.sim_read.physics_stats`, `Stage.foley.contact_count_fast`, `Stage.events.physics_contact_fx`, D3 `Stage.anim.{set_response_level,set_cloth_pin_mask}`, D9 `apply_soft_tissue_impulse`, D10 `spawn_fluid_strand` |
| [stage_parallel_visual_flock.luau](v5/stage_parallel_visual_flock.luau) | `--@stage` | **AAA `v5.4` L5 visual-only parallel flock/VFX showcase (`SC11`):** `--@stage --@job` `Stage.jobs.define`/`Stage.jobs.enqueue`, L5 `StageSoaArena` `StageParticle32` (`StructRef64` `dom == 1`), closed 8-op `StageCmd32` (`Stage.mesh`/`Stage.vfx`/`Stage.light` w/ `ST8` 3-flash/1s clamp, `+0` WebGPU PSOs, `0.00 µs` `FixedSim`) |
| [stage_living_world_map_debug.luau](v5/stage_living_world_map_debug.luau) | `--@stage` | **AAA `v5.5` Stage living-world map & debug showcase:** `Stage.events.living_world_receipts`, `Stage.sim_read.{calendar_fast,market_ticker_buf,polity_summary_buf}`, `Stage.map.{set_territory_overlay,submit_pins_batch}` (`MapPinCmd32`), `Stage.IS_DEV`-guarded `Stage.debug.{set_living_world_overlay,draw_living_batch}` (`LivingDebugFlag.mask`) & `Stage.profiler.worldsim_stats_fast` |
| [stage_kinetic_ui_audio_a11y_batch.luau](v5/stage_kinetic_ui_audio_a11y_batch.luau) | `--@stage` | **AAA `v5.6` UX, Kinetic UI, Audio, Foley, Loc & A11y showcase:** `UiPatchCmd32`/`UiSpringCmd32`, `AudioCmd32`/`AudioRtpcCmd16`, `LocFormatReq32`, `A11yNodeCmd32`/`SdhCueCmd32`, pause-immune `Stage.a11y.speak_menu`, local-only HID haptics, `Stage.audio.{beat_info_fast,mixer_stats_fast,quantize_cue,spawn_sound_patch}`, `Stage.a11y.{prefs_fast,strobe_budget_fast}` |
| [stage_studio_causal_debug_mcp.luau](v5/stage_studio_causal_debug_mcp.luau) | `--@stage` | **AAA `v5.6` dev-only Studio, Causal Blame, AI Compact Columnar Snapshot (CCS) & SpeculativeDiff showcase:** `Stage.IS_DEV` `0 B` shipping strip, `StudioTxHandle` + `StudioPatchCmd32`, `DebugTraceCmd32`, `Stage.debug.{causal_trace_buf,digest_diff_fast,mcp_query_ccs_buf,mcp_speculative_diff}`, `Stage.studio.mcp_invoke_tool`, zero-alloc `Stage.profiler.*_fast` + `counter_id` |
| [stage_procgen_mesh_tex_wfc.luau](v5/stage_procgen_mesh_tex_wfc.luau) | `--@stage` | **AAA `v5.7` zero-alloc L5 Stage Procedural Graphics showcase:** `Stage.events.procgen_ready`, `Stage.sim_read.wfc_result_buf`, pooled `DynamicMeshHandle` (`CoreVertexMl16`, `pack_vertex_ml16`, `upload_dynamic_mesh`, `extrude_spline_mesh`, `submit_dynamic_uploads_batch`, `release_dynamic_mesh`), pooled `DynamicTexHandle` (`KernelMath.noise_fill_tile_buf`/`noise_curl3_buf`, `upload_texture_rect`, `generate_texture_mips`, `Stage.material.{set,clear}_texture_override`), and tier-guarded Desktop `DL`/`DH` `dispatch_compute`/`submit_custom_pass` with deterministic mobile fallback |
| [stage_cinema_anime_hero_rig.luau](v5/stage_cinema_anime_hero_rig.luau) | `--@stage` | **AAA `v5.8` Pillar-02 L5 Cinema, Anime Hero Rig, `AnimCmd32`, `HairV2` & Slash Ribbon showcase:** `Stage.cinema.{set_aspect_preset,seek_rational_i64,shot_info_fast,set_playback_rate,set_paused,submit_track_batch,set_camera_grammar_shot,trigger_cutin,bind_cast_role,stop}` (`CinemaTrackCmd32`, `CinemaTrackHandle`, `ST8`-checked via `Stage.post.strobe_budget_fast()`), `Stage.events.cinema_cut`, `Stage.material.{try_create_instance,set_hair_marschner,set_anisotropy,set_transmission,pack_param_cmd,set_batch}`, `Stage.anim.{set_cadence_rational,set_rig_param,set_audio_to_facs,trigger_getup_match,set_creature_ik_target,set_wing_state,set_slime_impulse,set_cloth_pin_mask,try_spawn_fluid_strand,release_fluid_strand,try_attach_cloth_pin,release_cloth_pin,get_socket_pose_fast,anim_stats_fast,pack_cmd,batch_submit}` (`ClothPinSlot`, `FluidStrandHandle`, `ClothPinHandle`, `AnimCmd32`), `Stage.light.{pack_hero_rig,submit_hero_rigs_batch}` (`HeroLightRig16`), and `Stage.vfx.{try_spawn_ribbon_rail,set_ribbon_points_buf,release_ribbon,pack_cmd,spawn_batch,vfx_stats_fast}` (`RibbonHandle`, `VfxSpawnCmd32`) |
| [stage_openworld_env_crowd_splats.luau](v5/stage_openworld_env_crowd_splats.luau) | `--@stage` | **AAA `v5.8` Pillar-02 L5 Open-World Clipmap Splats, Crowds, Swarms & DRR/Waterline showcase:** `Stage.render.{caps_fast,set_kuwahara_v2,set_foliage_params,set_snow_params,pack_interact_splat,submit_interact_splats_batch}` (`RenderCapFlag`, `InteractSplat32`), `Stage.light.{set_ocean_state,spawn_wind_volume,release_wind_volume,try_spawn_point,try_spawn_spot,cluster_stats_fast}` (`WindVolumeHandle`), `Stage.mesh.{try_create_instance_batch,pack_crowd_instance,set_impostor_crowd_buf,submit_swarm_buf}` (`CrowdInstance32`, `SwarmInstanceData32`), `Stage.decal.{try_spawn,stats_fast,spawn_batch}`, `Stage.events.{waterline_changed,drr_tier_changed}`, `Stage.sim_read.{interior_state_fast,weather_env_fast,swim_state_fast}`, and `Stage.post.{strobe_budget_fast,drr_stats_fast}` |
| [cook_action_bundle.luau](v5/cook_action_bundle.luau) | `--@cook` | Single-file `Define.action`, `Define.quest`, `Define.boss`, SO6 Seal #4 `Define.experience_dials`, `Define.event`, `Ref.actor("core:knell_colossus")`, `Stage.define.ui` |
| [cook_living_world_valley.luau](v5/cook_living_world_valley.luau) | `--@cook` | **AAA `v5.5` declarative living-world cook showcase:** All `11` living-world builders (`Define.{society,deontic_rule,routine,commodity,market,treaty_template,biome,species,field_channel,worldforge_preset,emergent_quest}`) |
| [cook_ux_audio_a11y_studio.luau](v5/cook_ux_audio_a11y_studio.luau) | `--@cook` | **AAA `v5.6` declarative UX/Audio/A11y/Studio/LiveOps cook showcase:** All `11` Pillar 05 builders (`Stage.define.{ui_theme,motion_graph,audio_bus,mix_snapshot,music_graph,sound_patch,a11y_preset,studio_panel}`, `Define.{save_schema,coop_policy,liveops_schedule}`) |
| [cook_procgen_world_shaders.luau](v5/cook_procgen_world_shaders.luau) | `--@cook` | **AAA `v5.7` declarative Procedural Graphics & PCG cook showcase:** All `9` `v5.7` cook builders (`Define.{terrain_graph,erosion_pass,scatter_rule,wfc_ruleset,grammar_rule}`, `Stage.define.{material_graph,vfx_graph,custom_shader,compute_kernel}`) + pure-integer `KernelMath.noise_hash2_u32` |
| [test_combat_suite.luau](v5/test_combat_suite.luau) | `--@test` | Zero-boilerplate deterministic testing: `Test.case`, `t:mock_event`, `t:assert_rule_ir_lowered`, structured `t:assert_mobile_budget`, real `t:assert_zero_fixed_step_allocs`, `t:assert_so6_rejected`, `t:assert_stage_sim_invariant` |

### Verify IDL, SARIF, `<= 16 KiB` AI Packs & Migrate `v4.0` Scripts

Use [m7_api.py](../tools/m7_api.py) and the deterministic Luau `0.740` AST-backed codemod [m7_migrate_v5.py](../tools/m7_migrate_v5.py) to validate the `v5.9` SSOT, emit SARIF `SAP001`–`SAP072` diagnostics, inspect `18` `<= 16 KiB` AI context packs (max `15,762 B`, cap `16,384 B`, including `v5-render`, `v5-physics`, `v5-jobs-structs`, `v5-living-world`, `v5-polity-economy`, `v5-ui-audio-a11y`, `v5-studio-debug-coop`, `v5-procgen-graphics`, `v5-diagnostics`, `v5-diagnostics-ext`, `v5-world-nav-creatures`, and `v5-cinema-vfx-env`, with `0` dropped Pillar-02 members), run all `15` Luau `0.740` benchmark gates and the `test_m7_luau_v5_native.py` native runtime tests (`86`), or upgrade any `v4.0` module without mutating comments or string literals:

```sh
# Verify canonical v5.9 IDL parity (0 wire collisions, 100% Sim+Stage grants, 0 any/PodMap, all SO6 seals, <=16 KiB AI packs)
python3 -ISB designs/tools/m7_api.py --check-idl
python3 -ISB designs/tools/m7_api.py --ai-packs
python3 -ISB designs/tools/m7_api.py --sarif designs/luau/v5/*.luau

# Run the v5.9 IDL, showcase, migration, native runtime & compute-kernel suites
python3 -ISB designs/tools/test_m7_luau_idl.py
python3 -ISB designs/tools/test_m7_luau_v5.py
python3 -ISB designs/tools/test_m7_luau_v5_native.py
python3 -ISB designs/tools/test_m7_migrate_v5.py
python3 -ISB designs/tools/test_m7_sim_kernel_vm.py

# Preview a v4 -> v5 unified diff without touching the source file
python3 -ISB designs/tools/m7_migrate_v5.py --source designs/luau/knell.luau --diff
```

The codemod automatically:
1. Rewrites `Rule.when(Events.<sig>, filter?):where(...):cooldown(...):priority(...):confirmed_only():atomic():run(fn)` into `Rule.on(Events.<Domain>.<sig>, opts, fn)` (preserving `atomic = false` when non-atomic partial failure was explicit).
2. Removes redundant `local err = ...; if err then return end` guards inside atomic `Rule.on` blocks while keeping custom error-handling branches intact.
3. Converts integer `World.flag` / `World.set_flag(k, n)` calls to `World.counter` / `World.set_counter(k, n)` while preserving boolean `World.flag` calls.
4. Upgrades 2-return `local lo, hi = ...:to_mask64()` bindings to single-value `local mask = ...:to_mask64()`, applies canonical redirects (`Progression.evolve_entity -> Actor.evolve`, `Progression.possess_entity -> Actor.possess`, `Fsm.* -> StateMachine.*`, `Query.actors_in_radius -> Query.actors_near`), and emits `--@grants` headers. All `21` existing `v4.0` starters remain preserved for compatibility and `G1` replay checks.

### Pillar-02 M7 Hardening, Bug Fixes, WorldRenderCore v2 & SapphireHostApi v5.9 Reconciliation

- **WebGPU-Core Format & Reactive Alignment:** Replaces `R16Unorm` with WebGPU-Core `R16Float` (`VX4_SOFT_UNDER_1MRT` `1-MRT RGBA16F + D16Unorm` on DH/DL/MH; `VX4_SOFT_UNDER_2MRT` `2-MRT RGBA16F + R16Float` outward-floor `sqrt(z_ndc)*(1-2^-10)` on ML `1x`; `VX4_REFRACT_DOME_RG16F` DH/MH canonical, DL opt-in at `+1` key) and `Rg16Unorm` (`G3 @4` DFG LUT) with `32x32 Rg16Float` (`4.0 KiB` ROM in `SPBP v2.1` Seg 6) + ML `dfg_analytic_ml_v2`; retires `R8Unorm` reactive masks via **Zero-RT Inline F4 Reactive Synthesis** (`-3.52 MiB`, `+0` PSOs); routes `HI8 TR3` snow into `WL8_HI8_SPLAT_3MRT` (`Rgba8Unorm`) on DH/DL/MH and CPU `copy_buffer_to_texture` `256^2 R8Unorm` (`ShaderRead | COPY_DST`, `4`p as a `256×8×32` array, `0` `R8Unorm RENDER_ATTACHMENT`) on ML; runs `17D_BLOOM_KAWASE_AND_SHAFTS` as a single-PSO `blend = None` ping-pong (`M0'..M2'` return targets at the size of the levels they replace, `+4.614 / +2.596 / +1.482 / +0.448 MiB` on DH/DL/MH/ML, `0` read-write hazards, `0` uncounted additive PSO, boot-parameterized `Rgba16Float` on ML / non-R11 and `Rg11b10Ufloat` on capable DT/MH); and uses `paper_white_nits`-parameterized **PQ-10000 Shoulder** (default `203.0` nits, DH/DL) & **Bounded Sqrt-Reinhard-16k** (MH) for TSR history (`RenderCore v2 R8`).
- **Honest Pass Ordering, Bindings, Pool 5 & `1` ML/MH Compute PSO (`45 (51 ext) / 41 / 35 / 30`, ML `4x U 1x = 36 <= 45`, `L6_SKINNING`):** `17B` Opaque uses `CompareFunction::GreaterEqual` + `depth_write_enabled = false` (`depth_read_only = true`) on DH/DL/MH over completed `F4_OPAQUE_PREPASS` depth and `CompareFunction::Greater` + `depth_write_enabled = true` on ML `4x` (zero retired `Equal`); `Step 17B-pre` runs `HI6 v2.1` (`1-MRT RGBA16F`) + `17BPRE_XEGTAO_SSRC_2MRT` (DH/DL) / `17BPRE_XEGTAO_1MRT` (MH) post-`F4`/Hi-Z and pre-`17B`, with `HI6` composited later in `17C`; `17C` Hair (`slot 502`) uses unified `17C_CHAR_HAIR_AND_T02B_PREMULT` (`layout_id = 2`, `PremultOver`, zero `frag_depth`, zero `PipelineLayout` split) on DH/DL/MH (`B14` [`403`] + `17B_ML_CHAR_HAIR_EQUAL` [`502`] on ML `4x`; `17C_CHAR_HAIR_PREMULT` [`502`] on ML `1x`); `AN2` hulls execute in `F4_OPAQUE_PREPASS` + `17B` **before** `17B-post` `AN7 v2` Kuwahara; `VX4_ML_SOFT_COMPOSITE_OVER` uses `One / SrcAlpha + AlphaPreserve`; `C6` eye crop `texture_2d_array<u32>` moves to `G3 @7` / `G2 @4` (per-frame metadata in `G2 @1`); `MaterialStreamingV2` computes cluster texel density inside `ClusterCullV2` (`0` fragment SSBOs -> `4/4` legal); `VsmCacheV2` uses a `7,680 B` page-table uniform at `G0 @34` (`1,744` DH pages, `VsmPte64` for the `@5`/`@6` atlases, reverse-Z clamp); `CR3` pulls `DeltaVat16` from `G2 @2` (`vertex.buffers = &[]`, `+0` PSOs, `[Pure_A | Fade_AB | Pure_B]`, `48`-frame VAT `0..=47`); and Pool 5 Slice 15 (`BT`) stays `22.00 KiB` (`22,528 B`) ML / `140.0 KiB` DA (`19.00 KiB` `BT1` + named `3.00 KiB` [`3,072 B`] `CR3` persistent L4 `SwarmClusterProxy24` sub-slice ML / `128.0 + 12.0 KiB` DA) while Slice 17 (`CR/HI`) stays `5.50 KiB` (`5,632 B`) ML / `40.0 KiB` DA.
- **`M6 Line-77 (08a724504)` Baseline:** Line 77 is the reviewed baseline (`Mesh v19`, `Material v20`, `Zone v33`, `WaterMesh v5`, `TerrainLayers v5`). The line 47 pins remain as history. M7 first-writer targets are `Mesh v20`, `Material v21`, `Zone v34`, `WaterMesh v6` and `Foliage v9`. `TerrainLayers` stays at `v5`, and a later writer takes `v6`. Compare the `v0.3.0` tag before `D0` freezes migration. The design isolates M6 `G0 @26` `snow_trench` from M7 `CC @26`, retires M6 `1554ecb` `no_equal_twin`/`SHADOW_CLASSIFY`/eager `vfx_strip_light`, and adopts `e0608b2` glare weighting & `c572443`/`8919d02` controls.
- **Verified `[M]` Suites (correctness, exact counts and digests decide; `70%` savings is a target and only sets a label):** `SapphireHostApi v5.9` Gate 15 (`576 -> 9` FFI `-98.44%`, `18,000` VM fastcall hits, `0` GC [`v5_hook_onallocate=0`, `os_allocs=0`], `0` Sapphire FMA, `4/4` hostile negative controls PASS, digest `0x87cb0e8b0b604bd9`; its CPU time is `21.94 → 3.75 µs` (`−82.9%`)) and the native runtime tests (`86`), covering unified `St8StrobeGuard`, `Stage.audio.pack_cmd` handle tag check, `--strict-sandbox` `SapphireV5` probe lockdown, `CutinPresetSpec` validation and slot `236`/`255` target dispatch; `WorldRenderCore v2` (`G1..G18`, `117` compile-time ABI proofs, `287` Rust tests, `#![forbid(unsafe_code)]`, `0` FMA, `0` `libm`, digest `0x78caec93678cf852`); `RenderCore v2` (`R1..R12`, `92` Rust tests, `9/9` shaders accepted by Naga `30.0.2`, `0` FMA, `0` `libm`, digest `0xc492c69fcb506a98`); `AnimCore v2` (`K1..K8`, `32` ABI proofs, `114` Rust tests, `#![forbid(unsafe_code)]`, `0` FMA, `0` `libm`, digest `0x4ce524f15155165d`); `ProcGenCore v2` (`P1..P12`, `140` Rust tests, `0` FMA, `0` `libm`, digest `0xe68200c7a6e8fdf8`); `WorldSimCore v2` (`W1..W18`, `239` Rust tests, `0` FMA, `0` `libm`, digest `0x89188b34fc6063a0`); `SimKernelVM v1.1` (`53` Rust tests, digest `0x5776907a2bfd2081`, bit-exact at `W=1/2/4/8`); and `graphics/` (`16` tests), `transfer/` (`0` warnings) and the `m7_experiments.py` [ledger](../m7-systems.md). The [native scorecards](../m7-kernel-evidence.md) give each kernel’s measurements, baseline and label.
