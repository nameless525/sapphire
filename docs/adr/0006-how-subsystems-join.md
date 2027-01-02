# ADR 0006: How subsystems join

- **Status:** accepted. Built so far: the rules `cargo xtask check-layers` holds, `sapphire_body`, a ragdoll's limits and masses from it alone, a ragdoll that doesn't reach the springs, [the frame](#2-the-frame-list-pose-solve-finish) for everyone who is in no group, [what a step tells presentation](#5-what-a-step-tells-presentation) for actors, [props](#6-props) in the simulation, on the ground that presentation asks, drawn and heard, the contact solver, groups with posing, which a handshake in the look-dev scene uses, and a response that has whoever is struck give way and come back, and with them whoever holds them or is held by them. The rest is M7's work, in the order [below](#how-we-get-there).
- **Date:** 2026-12-28

## Context

M7's first phase adds about a dozen subsystems to a frame: contacts between characters, posing and physical response to them, props, soft tissue, water around bodies. The [plan](../m7/README.md) names the records they share, but not who owns them.

The simulation's step is ready for that. It is one ordered list (`CombatSet`), and its channels are bounded, counted and free of allocation. The frame isn't:

- **A character's order is written three times.** Pose, ragdoll, figure, springs, palette: `GraphEvaluation::run` has it for fighters and crowds, `animate::Evaluation::run` for plain clips, `FixedBodyRenderer::publish` for bodies the simulation poses. Each is given one character, so nothing can solve two together.
- **Roots are worked out twice,** before posing and after it, and agree only because both call `ArenaActors::drawn`.
- **Four users of the ground each keep their own.** IK, ragdolls, floaters and the arena (its camera and footsteps) hold an `Arc<PhysicsWorld>` of statics and a filter each, so none of them can see a prop.
- **A body is described in 28 places,** about 11 of them typed in by hand with nothing to hold them to the rest. The ragdoll and the body profile disagree about thickness by up to 3 times (as of 28 December 2026).
- **What a step did reaches presentation as cues that need an actor,** and whoever counts hits must know which cues to skip.

I3, I2 and D3b's part B land around this document, as pull requests of their own. What follows says how they and the rest join. It takes no feature away.

M7's packages, by the names used here. Each links to its row in the plan, and beside it stands the design to read before starting:

| Package | What it is | Its design |
|---|---|---|
| [I2](../m7/designs/m7-plan.md#pkg-i2), [I3](../m7/designs/m7-plan.md#pkg-i3) | What a body is (its profile), and what touches what (the contact model) | [Contact posing](../m7/designs/subsystems/01-character-and-physics/m7-d1-contact-posing.md) |
| [I4](../m7/designs/m7-plan.md#pkg-i4), [I8](../m7/designs/m7-plan.md#pkg-i8), [I10](../m7/designs/m7-plan.md#pkg-i10), [I18](../m7/designs/m7-plan.md#pkg-i18) | Posing bodies in contact: the solve (I8 is in it), holds on things and the world, fingers | [Contact posing](../m7/designs/subsystems/01-character-and-physics/m7-d1-contact-posing.md) |
| [D5](../m7/designs/m7-plan.md#pkg-d5), [D6](../m7/designs/m7-plan.md#pkg-d6) | How a body in contact answers a push: driven bodies, then grips that break. Soft shells come with [D7](../m7/designs/m7-plan.md#pkg-d7) | [Physical response](../m7/designs/subsystems/01-character-and-physics/m7-d3-physical-response.md), on [Jolt physics](../m7/designs/subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md) |
| [I5](../m7/designs/m7-plan.md#pkg-i5), [I6](../m7/designs/m7-plan.md#pkg-i6), [I7](../m7/designs/m7-plan.md#pkg-i7) | A group's tick, how the game makes and changes groups, and the report of their contacts | [Contact posing](../m7/designs/subsystems/01-character-and-physics/m7-d1-contact-posing.md) |
| [I9](../m7/designs/m7-plan.md#pkg-i9), [I19](../m7/designs/m7-plan.md#pkg-i19), [R1](../m7/designs/m7-plan.md#pkg-r1) | What a prop offers to hold, chains that hang from a body, and springs that meet a partner | [Contact posing](../m7/designs/subsystems/01-character-and-physics/m7-d1-contact-posing.md), and for R1 [Physical response](../m7/designs/subsystems/01-character-and-physics/m7-d3-physical-response.md) |
| [D3b](../m7/designs/m7-plan.md#pkg-d3), [D4](../m7/designs/m7-plan.md#pkg-d4), [D8](../m7/designs/m7-plan.md#pkg-d8), [M11](../m7/designs/m7-plan.md#pkg-m11) | Rigid bodies in the step, the ragdoll, a body handed to it from a group, and ragdolls thrown by an impact | [Jolt physics](../m7/designs/subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md), and for M11 [Physics in the world](../m7/designs/subsystems/01-character-and-physics/m7-d8-ananta-world-physics.md) |
| [Q1](../m7/designs/m7-plan.md#pkg-q1), [Q5](../m7/designs/m7-plan.md#pkg-q5), [Q4](../m7/designs/m7-plan.md#pkg-q4), [Q7](../m7/designs/m7-plan.md#pkg-q7) | Scenes of two to six people: a timeline says who holds whom, whoever wants a hold asks for it each frame, a scene begins and goes on to another, and the first clips made for two | [Scenes of two to six people](../m7/designs/subsystems/01-character-and-physics/m7-d2-multi-actor-scenes.md) |
| [CB2](../m7/designs/m7-plan.md#pkg-cb2), [AK6](../m7/designs/m7-plan.md#pkg-ak6), [AK15](../m7/designs/m7-plan.md#pkg-ak15), [AK20](../m7/designs/m7-plan.md#pkg-ak20) | Later: defence decided in the simulation, hands that hold things, acting, and the long animation trial | [Combat](../m7/designs/subsystems/04-gameplay-and-scripting/m7-d36-action-combat-battalions-dungeons.md) for CB2, [Animation](../m7/designs/subsystems/02-rendering-and-world/m7-d16-studio-anime-animation.md) for the rest |

## Decision

### 1. The shape

```
 data          sapphire_body   sapphire_contact    (what a body is; what touches what)
                     \              /
 solvers       contact_solver   response   ragdoll                       never see each other
                     \              /
 groups        sapphire_interaction                (order, clock and membership of a group)
                          |
 frame         sapphire_stage::bodies              (order of everyone's frame)
                          |
 game          game_combat                         (who does what)
```

- **A solver takes plain data and gives plain data.** It names no other solver, no entity, no asset server and no scene. Springs are a module of `sapphire_anim` and stay one. The ragdoll's ground, reactions (`RagdollReactions`) and rules have moved from there into `sapphire_ragdoll`, so that it no longer reaches the springs. Its profile is in `sapphire_pose_formats`: the cook makes one, and the cook may not reach a solver.
- **Two places give order:** the simulation's step and the frame's `bodies`. `sapphire_interaction` is one line of the second, and orders only what happens inside a group.
- **One way.** The simulation reads nothing of presentation. A simulated prop that a group touches is an input to the group, which never pushes it.

The new crates, and what each takes away:

| Crate | Layer | Holds | Why it's a crate |
|---|---|---|---|
| `sapphire_body` | 2 | `SegmentId`, `AnchorId`, `EffectorId`, `ProxyId`, `Physique`, the way from joints to segments and back, the joint between two segments that a solver has bodies for, and a blow | Solvers read a body without linking the asset server and the 15 crates it names. It ends the second copy of the ids, and the test that holds the copies together |
| `sapphire_contact` | 2 | I3: contacts and their weights (`ContactSet`, its `propose` and the proposal's `rows()`), a group's clock with each tick's `Crossing`, and the buffer poses are solved in | Physics, posing and the stage share it, and it's plain data and rules, in whole numbers where they decide |
| `sapphire_contact_solver` | 3 | I4, I10 and I18: from targets and contact rows to segments | It builds and tests with the two data crates and the maths alone |
| `sapphire_ground` | 4 | `Ground`: the scenery round a scene and the props that lie in it, and what each purpose meets of them | `check-layers` can say who may not ask. The simulation and the solvers may not reach it, and the camera and the cues name it instead of physics, so neither can ask a world of its own |
| `sapphire_response` | 4 | D5 and D6, over `sapphire_physics`' general bodies and joints | Physics stays ignorant of characters |
| `sapphire_interaction` | 5 | Groups: members, clock, order, events. The only crate that knows both solvers | Groups run in tests with no renderer, and the stage gains two dependencies (this and `sapphire_body`) rather than five |

None arrives empty. `sapphire_contact` comes before its first user, because I2, I4 and I5 are written against it; the others come with theirs. The new edges within a layer, each named in `[allow]`: `sapphire_body` to `sapphire_serialize` and `sapphire_reflect`, `sapphire_contact` and `sapphire_assets` to `sapphire_body`, `sapphire_camera` to `sapphire_ground`, and `sapphire_stage` to `sapphire_interaction`.

### 2. The frame: list, pose, solve, finish

`sapphire_stage::bodies` replaces the three copies. Every frame, in this order:

| Stage | Does | Runs on |
|---|---|---|
| **List** | Each character's root, once, whether it's posed this frame or not; its level; the ragdolls asked for | The frame's thread |
| **Settle** | Joins and leaves ([section 3](#3-a-group)). From here the members are fixed for the frame | The frame's thread |
| **Pose** | The graph, clip or simulated body, then IK. For whoever is in no group also the ragdoll and **finish**, in the same job | Jobs, as today |
| **Solve** | Groups: the ticks owed, then the pose drawn, for all of a group's members | Jobs. Groups take turns in the memory for it, and a tier says how many are solved at once |
| **Finish**, for members | Figure, light rig, springs, palette, morphs, once all poses of the group are drawn | The job that solved the group |
| **Read** | Footsteps, strokes, blades, trails, sounds | The frame's thread |

- **Three passes, two calls each.** The stage's own characters, the game's and the crowd keep their own levels and turns for springs. Each first **lists** who it has, where, how detailed, and who leaves. After settling, each **poses** its own. All are posed before the one `solve`, so any two characters can share a group.
- **The types hold the order.** Passes list into a `List`. While they pose it's a `Posing`, which can't be added to and whose roots only `bodies` moves. Once all have posed it's `Posed`, and `finish` takes that, solves the groups, finishes their members and gives `Finished`. What needs the final pose takes `&Finished`, which the game gets in one callback, `SceneShow::posed`. For that to be true, `GraphDriver::player` and the writes to `RenderPose` become private to `bodies`.
- **One `finish`, and each source says what differs** in a small record: whether the pose moved, how far it ran on a treadmill, its springs' ticks, whether they run, wind, whether it's on the ground, and contact with the torso. Where it stands is read off the list. `RenderPose` is touched only when something moved. The cut-in's stand (`ClipPlayer::pose_at`) is a fourth source.
- **A frame with no group does what it does now:** the same jobs and the same allocations. A test holds both.
- **A group is paced as one,** at the level of its most detailed member.
- **Roots:** a solver may move a member's, and `bodies` alone writes `RenderTransform`. The camera follows a point of its own, without bobbing or staging, as today. The crowd steps aside for where the player stood last frame, which it's handed by name instead of reading whatever was written last.
- **What I5 added** (built, with a handshake in the look-dev scene), all in `bodies::joined`:
  - on a line, a character's own clock, whether or not it's posed this frame, and whether it falls;
  - who's gone, falls or was stood somewhere else leaves as a frame settles, before anyone is posed. Whose graph jumped by itself is known only once it's posed, and leaves then;
  - a member's job stops after its pose, and leaves its `FinishInput` with the character. **The job that solves a group puts everyone's joints where they're drawn and finishes them,** before it goes on to its next group. A job a member would have had to wait for every group;
  - a solve takes some 300 kB, so a tier has memory for few at once (`caps`), one for now. A job is one such memory with the groups that fall to it by place. So no group waits for a lock, and what's drawn is the same for any number of them. Whether Desktop-High gets two, a timing decides;
  - what a leaver keeps is laid on after IK and before a ragdoll, so a fall starts from the pose that was drawn;
  - springs are told when others alone moved the pose. Then the chains still hold the springs' own last result, and that isn't the animation's;
  - a group off screen isn't posed, and its time goes on all the same, or whoever lets go there would never be out.
- **What it left open:**
  - a character's level doesn't hear that a group posed it at another's, so after it leaves, its next turn can come one interval early or late;
  - the body of an impact's pair, which the simulation solves, posed and finished in two calls as well, once such bodies may join (CB2).
- **Bodies the simulation poses** join no group in M7-A (`NotNow::Solved`). Only the scenario `arena-fight` has any. CB2 lifts this.

### 3. A group

The words this section uses:

| Word | Means |
|---|---|
| **Target** | The pose a member's own graph or clip gives it for a moment, IK included, before the group changes anything |
| **Segment** | One of the 19 rigid parts a solver sees a body as, from pelvis to feet. A skeleton has many more joints |
| **Anchor** | A named place on a body or a prop that can be held or stood on, such as a palm or a sole |
| **Contact row** | One contact in force: its two ends, what it does (rests, grips, touches, keeps apart), and how firm it is this tick |
| **Drawn time** | The time a frame shows. It moves with the display, and the simulation's steps don't |
| **Ghost** | A place in a group that nobody has any more: its owner's last target, for partners to let go of |

**Time.** A graph is evaluated for the moment drawn, not for a step. So a group's clock runs on drawn time: a frame's span is the longest that any member's own clock moved (`GraphInput::ticks`, never negative). A scene has no tempo of its own. Pause, photo mode, slow motion and a held cutscene need no rule of their own, since nobody's clock moves, or it moves slower. A tick falls due when drawn time passes it. **Contacts tick, and the pose is solved once a frame,** after the last tick, for this frame's targets and for contacts as firm as they are at the moment drawn: their weights are blended between the last two ticks'.

A frame runs at most four ticks. What's owed beyond that is dropped, contacts stay, and the response starts afresh from the pose. That's ordinary: a slow frame, or a group coming back into view.

**In a frame** animation runs once before the group's ticks, and springs, cloth and reactions once after them, with every tick's events. Which of the plan's steps is which stands [in one table](../m7/designs/m7-architecture.md#presentation).

1. **Contacts,** for each tick owed: `ContactSet::propose` says which are in force and how firm each is, and that's committed, with its events.
2. **Pose** (`contact_solver`), once: from the targets and the rows to segments. A frame in which no tick fell due is solved too.
3. **Judge:** what the answer means for the contacts from the next tick on.
4. **Response** (`response`), for each tick owed, between the last two quiet poses, which are the solver's without the response's part. **Repair and fingers** (`contact_solver`), once: the root's correction, which way elbows bend, how far fingers curl, where palms and feet sit. The response is built: whoever is struck feels a blow, whoever holds them or is held by them, and so on. What a push opens in a hold is closed again by one more solve (`sapphire_interaction`'s `repair`). Fingers aren't built.

**If nobody has a new pose, moves or has time go by, nothing runs,** and what's drawn stays to the bit. If only time goes by, there's no solve once every weight is where it's going and nothing is being counted.

**A failed solve** is one without an answer, or with one that a body can't have: a limb through somebody, a joint more than 10° past its limit, or over 10 mm deep in somebody where the solver had no room for all that keeps them apart. A contact that can't be met is not a failure: the solver comes as near as it can, and the contact is reported with the gap that's left. When a solve does fail, the contacts still commit, because they follow from time and not from the solve, so the set and the clock never part. Without an answer everyone is drawn as far from their target as they last were. After 15 ticks of it every hold on whoever it's bad for is let go, and the group stays. A hold that requires a contact which is more than 20 mm open for 15 ticks, or more than 10 cm open once it was met, in the answer and as it was drawn last, lets go, and is tried again later.

**The same for any number of workers.** A group is solved in one job, wherever that falls, and what's split further inside it is joined in a fixed order. So a group's contacts, poses and events are the same bytes with one worker or eight, and a test holds that.

**The solver's warm start** is no second memory of it. The group keeps one for each member between frames, as a value it can't read. It only says where the solver starts looking for that member, by what the last solve added to their target. So it stays when others join or leave, when ticks were dropped, when the group's origin moves, and after a solve that gave up. After one that took a limb through another (`Report::crossing`) those whose limb it may have been go on from the start before it, and a failed solve makes none. It goes when that member leaves, as whoever is moved, trips, gets another body or has their clip cut to another place does, when a hold's next try is to begin at the clips, and at a restart.

- **The pose drawn** is the solve's own, so any refresh rate works, and a held hand is where it's held in every frame. Nothing is blended and nothing pinned after it. A test at 30, 60 and 144 frames a second holds a handshake to 5 mm. No solve takes anybody farther than 50 mm a tick from the last answer, beyond what their clip does, so none goes from one answer to another at once.
- **A graph that stood still** is no special case: the target is still the graph's, never the solver's last answer, wherever the character stands now. Partners move its arm all the same, and it's drawn so.
- **The response** goes between the last two quiet poses.

**Leaving** goes through `leave(member, why)`, matched exhaustively, and no other code ends a member's contacts:

| Why | Partners' contacts | The leaver |
|---|---|---|
| No hold names them any more | Let go first, at the pace of the hands (25 mm a tick) or as slowly as the hold says, five seconds at most. It leaves with the last | Keeps what it was drawn with |
| Forced (a knockback, a forced move), fell | Let go of its **ghost**, its last target, at the pace of the hands, over 18 ticks at most | Is out at once, and keeps what it was drawn with |
| Gone (despawned, swapped out, another mesh on the same entity) | As with forced | Has nothing left to keep |
| Moved (a restart, a zone trip, a teleport) | End at once | Keeps nothing |

- **What it was drawn with** is the difference between the pose drawn and the target, for each joint and the root, taken once as it leaves. From then on `bodies` owns it, not the group. It's applied after IK and before the ragdoll, and fades on the leaver's own clock.
- **A fall** applies it whole, to the pose and to both places a ragdoll measures speed from, until the ragdoll has started. A frozen body waits as it was drawn. Whoever gets no slot for a ragdoll hasn't fallen but been forced, so slots are asked for before anyone leaves.
- A member is known by its entity and its body's version, so a swap that reuses the entity counts as gone.

**Hits.** A light hit is the response's. One that forces a move is a leave. A member never has a ragdoll, so two things never answer one blow.

**Hitstop.** A frozen member's target stands still, and its joined arm goes along with whoever holds it: held stiff, its partner's hand jumped by up to 174 mm in one tick of a ramp. The group goes on by the others' clocks. If all of them stand still, a blow alone goes on, by the world's: whoever took it is bent by it in its first two ticks and held there.

**One way in.** `Scene::hold` begins a hold and `Scene::let_go` ends it, for the game and for scenes. Whoever wants holds says so each frame, and one keeper, `HoldKeeper`, makes the calls of it and answers (Q5, built). Nobody outside `bodies` sees a group, a member, a contact's number or a generation: who is posed with whom follows from the holds. `HoldEvent` says what became of each, and `GroupEvent` what became of single contacts, for the crate's tests and the report (I7). Saving and restoring a `ContactSet` stays I5's.

**Between joints and segments** there is one conversion, in `sapphire_body`, on plain slices. `bodies` calls it, so `sapphire_interaction` never sees a skeleton. Springs get their partners' capsules as they are this frame and were the last, and know nothing of groups.

### 4. One description of a body

`Physique` owns size, thickness, mass, limits, strength and anchors. Everything else is one of three kinds, and says which:

| Kind | What | Held by |
|---|---|---|
| **Derived** | The ragdoll (shapes, masses, limits), contact proxies, a kind's shadow radius | Code, with no numbers of its own. The ragdoll is made at load from the profile of the mesh drawn, by one table from 19 segments to its 13 or 14 bodies. The `.ragdoll.ron` document folds into `.body.ron` |
| **Authored, checked** | Hurtbox, controller capsule, drawn height, eyes | The cook, which compares each with the body and refuses one that misses it, unless the document says why |
| **An artist's** | Hair and cloth colliders | Nothing: they're left alone |

- The seeds of the limits are the body's cook's, and a ragdoll has no limits but its body's: a character with no body has no ragdoll. So are the seeds of mass, and a ragdoll weighs what its body does. So is how hard a segment pulls back to a pose (`Segment::strength`), for every solver that pulls one, and where a joint comes to rest that nobody holds (`Segment::rest`). A solver that pulls a body takes the first, and one that lets it lie the second, so nothing feels both at once.
- A fall that begins past a limit widens that limit to where it began, since a solver would yank the joint back.
- A total weight is authored per kind in `.body.ron`. `PERSON`, which props are knocked by, stays: it isn't a character's weight but that of whoever knockbacks were written for.
- One function maps bones to segments: `sapphire_assets::physique::segment_of`, since a bone is the skeleton's format's and `sapphire_body` doesn't name that. The ragdoll's own map goes with step 6.
- A reader has a `Body`, never a bare `Physique`: making one checks the profile against its skeleton, and gives none for a mesh the cook could make no body for.
- One function reads a limit, in `f64`, for the cook that widens it and the solver that keeps it.
- An arm's roll has one bound, held by the hand's limit: how far the forearm is turned about its length and the hand's twist, added. A skeleton may put that roll on either joint. So no joint's limit is read alone: `Body::read_limits` reads a whole body's, a forearm's before its hand's, and that turn is the one number that passes between two rows.

### 5. What a step tells presentation

`CueQueue` stays the one way out: fixed size, counted, ordered, hashed.

- `CueEvent::from` says who a cue is from. It's a `CueFrom::Actor`, or a `CueFrom::Prop` by the simulation's name for the prop. Each reader that matches on it doesn't compile when something else gets a cue, until it says what it does with one. One that only compares (`cue.from == CueFrom::Actor(player)`) goes on compiling and passes the others by, so whoever adds a variant looks for those.
- `CueEvent::about` is an `About::{Nothing, Hit, Outcome, PropHit, PropLanded}`. A prop's two say how hard, in kg·m/s, and where: it may have fallen out of the world in the same step, or be in a zone that isn't on stage. How hard comes from the change of the prop's velocity and not from the solver's contacts, so the order they were found in can't show. A character that knocks one, by a blow, a kick or a shove that sends it off, gives a `PropHit`, and anything else that stops it is a landing, told of from 1 m/s. A step tells of the eight strongest blows, and looks into its eight strongest touches, whatever those turn out to be: a landing, a kick, or one side of two props that meet. `About::landed` gives each hit once, for whoever counts them, and there's no list of cues to skip. A new fact is a new variant.
- **The bytes hashed for a cue are the ones recordings have always held,** and a test pins them. `Hit` and `Outcome` share a tag, and the order tells them apart: a hit's cue comes first and says what it did, and what it broke or ended follows at once. A name wouldn't, since an attack's own cue may be called `defeated`. A full queue can drop the outcome but never the hit alone, and the hashed length shows it. A new variant takes the next one. No actor is numbered 0, so a cue from something else begins with that.
- **What happens in a group isn't here.** A group's clock runs on drawn time, and this queue is hashed. Its events are `GroupEvent`s, in the group's own list ([section 3](#3-a-group)).
- **Script hooks stay apart.** They decide, in an order recordings depend on. Cues report. Both name the same moments, for two jobs.
- `sapphire_cues::CODE_CUES` lists the cues that code publishes, and the test that wants a row for every cue reads it. Another reads the two files that name such cues, and wants each of them in the list.
- `Simulation::run()` gives a `RunKey`, the world and which run of it this is. The eight places that worked out that a new run began compare that. It holds no tick: within a run the tick only goes up, so a step is a key and a tick.

### 6. Props

- **`PropId`** is a slot, a serial number and the zone it belongs to, made by the simulation. The serial is counted over the whole simulation and never goes back, not in a restart either, since the next zone takes a removed one's row on the shelf. So `PropId::serial()` alone is a key for a prop, for who shouldn't know what a `PropId` is.
- **`Simulation::props()`** gives the last two states, and `bodies` places props with the same `alpha` as characters.
- **`Ground`** (`sapphire_ground`) is the one thing presentation asks about surfaces: the scenery, and the props lying in it where they're drawn. IK, ragdolls, the camera, footsteps, floaters, water, springs and sound take a `&Ground`, not an `Arc` and a filter. A question names its `Purpose`, and that says in one place which groups and which props it meets.
- **The scene owns it, always.** A fight hands its scenery over as its fighters are stood, and a zone trip and a terrain push each change it by one call, which reaches everyone. A frame lends out the same one, so whoever asks the scene midway hears what the frame says. It changes between frames only. Midway a debug build panics. In a release build whoever is listed or posed stays on the one the frame began with, and whoever asks the scene (footsteps, the camera, floaters, water) gets the new one, with no props in it until the next frame places them.
- **One world, not two.** Props are bodies in the physics world that has the scenery, up to `GROUND_SLOTS` of them, so one question answers for both. Each question first tests its box against the props' own, which lie in one flat array: one such test a slot at the most, and only the scenery is asked if none meets. A grid can come when a count asks for one.
- **One number and one mark.** The most props a scene holds is `sapphire_zone::props::MAX_PROPS`, and only the zone states it: the cook, the documents and the simulation all take it from there. `GROUND_SLOTS` counts shapes, which a prop may have more of one day, and the build stops if there are fewer slots than props. A heavy prop has the mark `BEARS` in its groups, in the simulation's world and in the ground's alike, and a light one is a prop without it: `sapphire_colliders` says so once, and nobody marks a light one.
- **Props are placed first,** before anyone is listed, by `SceneShow::place_props`. Whoever isn't placed has gone. Sound alone asks earlier, between the steps and that, so it hears round the props where the last frame drew them, and round none in the first frame after a trip. One drawn within 0.1 mm, or a few of an `f32`'s steps where those are coarser, and 1e-4 radians of where it's held stays there and hasn't moved, since a blend of two equal steps isn't either of them to the bit. A placed prop has a number, its speed and spin, and whether it's heavy: feet, steps, the camera and sound take heavy ones, a fall takes all, and hands and floaters none. The number is never given twice. The simulation's are its `PropId::serial()` with a count that the show keeps of the runs it has drawn, since a fight that starts over puts a prop back where it was added, and it didn't move there. A `RunKey`'s own count wouldn't do: a new simulation begins at 0 again.
- **Its mesh follows the ground.** The streamer places a zone's props with the zone, for as long as that's on stage, and once they're on the ground each mesh goes where the prop of its name is held. So a mesh and the foot on it can't be apart, and one that sleeps costs what an instance does. One whose number has changed is taken out and put in again in the same packet, and has no motion vector over the way between. With no simulation they lie where the zone's document puts them, on the ground too.
- **What a prop is made of** comes from its zone's document, and a footstep on it, a knock and a landing play that case of their cues. `SurfaceMap` has it, beside what the zone's ground is.
- **What slides or rolls is no cue but a state:** `Prop::slides` and `Prop::rolls`, how fast its underside slips over what carries it, and how fast it rolls. `PropRubs` in `sapphire_cues` plays a loop on the two loudest, and asks for it each step, so one the mixer has no room for starts once it has. While something holds the simulation its loops wait where they are: `CueSounds::held`, which is the same fact that has fighters drawn on their latest step. A cue or a loop of a prop whose zone isn't on stage isn't played.
- **Whoever keeps an answer keeps a `Seen`,** a box as it was, and asks whether anything in it moved. A ragdoll gathers again then, and one asleep wakes when what it lies on or against has changed. A clip's held pose is solved again when a prop comes under a foot or leaves it. A graph's is solved every frame its clock runs, but for the defeated who lie still. Feet start over on other scenery by its revision, and nobody has to tell them. What's missed is a prop that came into the box and left it between two looks: whoever asks every frame misses only one that crosses the box whole in one.
- **Still to come:** a pinned foot rides on the prop it stands on (I10): it keeps its point in the prop's own space, and asks the ground where that is drawn now. A ragdoll meets a prop where it stands this frame, as if it didn't move, until D4 gives it the prop's speed.
- **A zone's props are in its simulation half,** beside its water, terrain and grapple anchors, and written the same way: the digest has a section for them only in a zone that has any. So that half's version stays 5, every zone without props keeps its digest, and so does every recording. They load with the zone, and a zone with more than the world has room for is refused.
- In a group, a prop is `Simulated(PropId)` or `Placed(Entity)`. The first moves only by the simulation.

### 7. Nothing is forgotten silently

| Adding | What stops you |
|---|---|
| A solver | `check-layers`: those in `[solvers]` may not reach each other, by any path, build dependencies included, nor the ground, which whoever runs a solver asks for it. Each carries the simulation crates' `clippy.toml`. A crate that's placed nowhere is refused, and told about the list. The ragdoll and the contact solver are in it now, and the others join as they arrive |
| A second copy of a body's ids, its profile or its hands and feet | `check-layers`: `[types]`, which names the one crate that may define each |
| Something that asks about surfaces | A question needs a `Purpose`, and a new one doesn't compile until it says what it meets. A test finds any other `Ground` or `PhysicsWorld` kept in the stage, the camera, the cues, the game or the apps, and lists the few that may have one, with why |
| A show with props | `SceneShow::place_props` is the one method with no default, so a show says that it has none or passes on another's |
| A dependency to a crate with many | `check-layers`: `[names]`, which lists them for each crate that names 12 or more of the workspace's. It counts normal dependencies that aren't optional |
| A stage that reads or changes the pose | It takes `Posing`, `Posed`, `Solved` or `&Finished` ([section 2](#2-the-frame-list-pose-solve-finish)) |
| A field in the frame packet | `Scene::frame_packet` and `Renderer::prepare` destructure it with no `..` |
| A resource of the simulation | Three tests on a fight with everything switched on (`crates/sapphire_simulation/src/fight/restart_tests.rs`). Each resource has a row that says whether a restart resets it or keeps it, and why. The reset has to touch the first kind and none of the second. It has to leave a fight that was played as it leaves one that wasn't, actors and all, before the new cast hides what's left. And once that's in, the fight has to match one that never started over. The checksum is held by tests of its own, which change each thing it should notice |
| A field of something a restart resets in place | Its `restart` or `reset` takes it apart with no `..`, so a field that's kept is named there, with why |
| A fact in a cue | Exhaustive matches, a cue's pinned bytes, and the table of the cues that code publishes |
| A character | The cook's checks of [section 4](#4-one-description-of-a-body), and a warning when a mesh has no humanoid map |
| Lines in `scene.rs`, `content.rs`, `renderer.rs` and, once it's there, `bodies` | `check-layers`: `[lines]`, a ceiling each, without their tests, in steps of 250 lines, so that parallel work seldom touches it. One is set at the next step that leaves 125 lines free |

The four tables of `check-layers` are in [xtask/layers.toml](../../xtask/layers.toml). `[names]` holds the names and not how many there are. With a count, two branches that each add a dependency both write 24, merge without a conflict and leave the main branch failing at 25. With names, two different ones both stay, or conflict where they can be seen. A name that's gone is refused too, so it can't come back unseen.

A list is required from 12 names and never refused for being short, because two changes can cross 12 together. Say a crate names 13 and each change takes one away: the merge has 11 and a list nobody was asked to remove. Upwards it's the list that helps: two changes that each add a name to a crate at 10 leave 11 apiece, which needs none, and 12 once merged, which does. So give a crate its list at 10. Nothing makes you, and `sapphire_debug`, the only one there today, has its own. A first list has a gap of its own: if another change adds or takes away a name meanwhile, it has no list to touch, and once both are in the list is out of date. `check-layers` then says which name.

`[solvers]` has to be in the file, since a merge that lost it would lose the rule and say nothing. No check can keep a list from growing or a ceiling from being raised, but either takes a line in the change that does it, where a reviewer sees it and asks why.

## Consequences

- **With no group and no props** the frame does what it does now, and a test holds the job count and the allocations.
- **With groups** a frame has up to two more rounds of jobs, for members only. Under 12 members they run on the frame's thread.
- **Three savings wait for a machine that can time them:** springs that finish only the joints below them instead of the whole skeleton, one copy less of the palette, and the palette's fingerprint, which only feeds a statistic, going behind that statistic.
- A pull request that adds a dependency to one of the large crates touches `xtask/layers.toml`, and two such in flight may conflict there. That is the price of seeing it.

## Alternatives

- **An event bus, or a registry of stages.** Order would come from who registers first, and nobody could read it in one place.
- **ECS systems for the frame.** They allocate and wake a worker each frame (`Scene::animate`'s docs), and hide the order in constraints.
- **Everything in the stage.** It names 25 workspace crates and has over 40,000 lines without its tests, and the tests of a group would need the renderer.
- **One queue for cues and hooks.** Their orders differ and hooks feed the simulation, so every recording with a script would move.

## How we get there

Each step is a pull request of its own. The first four move no picture and no checksum.

1. **Rules** (built)**:** this document, `[solvers]`, `[names]`, `[lines]`, and the plan's text.
2. **Body** (built)**:** `sapphire_body`, one set of ids, one bone map. After I2.
3. **Frame** (built)**:** `bodies` with list, pose, finish and read, private poses, the packet's destructuring. `settle` and `solve` came with I5.
4. **Cues** (built)**:** `from`, `about`, `RunKey`, the tables and tests.
5. **Props** (built)**:** `PropId`, two states, drawn and heard (D3b's part C).
6. **The ragdoll from the body** (D4), and the cook's checks. Its limits and its masses are, and nothing else says any (built). Its shapes aren't yet, nor where its middles of mass are. The masses have one fault to mend: as a body lands on a light foot, the foot goes past its ankle's limit, by 11° for one frame on the warrior and 19° for 14 on the lancer. At three times the mass it's 7° and 9°. At ten more passes, 10° and 2°. Falls look different, so their pictures are judged by eye. A fall already takes its first speeds from a pose kept with its time and place (`PosedAt`). `sapphire_anim` could join `[solvers]` now that the ragdoll no longer reaches the springs, but for the simulation's `clippy.toml`: the springs call glam's own turns and square roots in dozens of places, and mending each moves the last bits of what they draw.
7. **The group's three crates,** in the order the plan's edges give:
   1. I4 makes `sapphire_contact_solver`, on I2 and I3. It's built, I8 with it, and D5's repair calls the same solve.
   2. I5 makes `sapphire_interaction` on that, with posing and no response, and brings `settle` and `solve` to `bodies`. Both are built, and a handshake is what's shown, in front of a wall too. Props and keep-outs aren't.
   3. D5 makes `sapphire_response` and gives the group its second solver. Its first part is built: whoever is struck gives way, and so does whoever holds them. It needs I4, I5 and the group's world that D2 builds, and nothing of D3. I6 and I9 don't wait for it, and may land before or beside it.
   4. D6 comes last, on D5 and I6.

## What it changes in M7's plan

The [plan](../m7/designs/m7-plan.md)'s rows say the same.

- **Its frame** ran 13 of 17 steps on every tick a group owed. Now only contacts, what they rest on and the response do, and the pose is solved once a frame ([the table](../m7/designs/m7-architecture.md#presentation)). A stepped body (AN3) is a member whose clip stands still between two cels.
- **D4** is step 6. One world a ragdoll, on its owner's clock, driven body by body, stays. Falling on props comes with `Ground`, and so do two ragdolls that meet: each falls on the others as they lay last frame, so the order of the jobs doesn't matter and no two share a world or a clock. The plan's higher caps (16/8/4/2) wait for a measurement.
- **I5** is `sapphire_interaction`, not a module of the stage. What reads co-op's confirmed receipts leaves M7-A, and belongs to the first package that needs it for co-op.
- **I6** makes groups, and Q5's keeper, which is built, calls it.
- **D3b's part C** writes zone document 3 and Zone 34. Zone 35 is `D3`'s too, for props of several parts, and I9 moves to Zone 36. The simulation half stays 5.
- **I5 and D5:** "catch-up equals single ticks" becomes the same contacts and weights, and for a handshake and held hands poses within 2 mm at a contact and 5 mm anywhere else, until something hangs on the pose: a hold that stays open, a bad solve, a newcomer who waits. Those are judged once a frame and counted in ticks. The simulation reads none of it.
- **D8 and M11** hand a body to its owner's ragdoll, since there is no shared presentation world. Step 6 gives the ragdoll a start from each body's velocity, which D8 needs.
- **A scene of several people is a timeline,** with one lane that says who holds whom and when (Q1, built: `holds` in timeline version 5). It has no asset, clock, graph or fit of its own.
- **Q8** has a cup that changes hands in a picture. The inn's check of who bears it, and the runs S120 and S125, are AK6's, AK15's and AK20's.
- **Out of M7-A until something uses them:** soft slots, co-op receipts, parked tier-2 layers, prop handoff and mounts, slime state, and colliders for hands and for chains' tips (I19).
