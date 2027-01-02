# D2 · Scenes of two to six people

[Master Plan](../../m7-plan.md) · [Architecture](../../m7-architecture.md) · [Capacity](../../m7-capacity.md) · [Acceptance](../../m7-acceptance.md)

## 1. What a scene is

Two who talk and shake hands, two who dance, somebody helped up, six in a ring, a cup that's handed over, a finisher. Each is a **timeline**. There is no second kind of asset for it. A [`Timeline`](../../../../../crates/sapphire_timeline/src/document.rs) already has roles, and each role's rows, places, looks and faces on one playhead. Who holds whom, from when to when, was missing. Track Q adds that, and then the calls that put a timeline on people who are on the stage. The lane is built ([Q1](../../m7-plan.md#pkg-q1)), with what's wanted at the playhead. The fight has them for its cutscenes through one keeper, which the greeting and the look-dev pair use as well ([Q5](../../m7-plan.md#pkg-q5)). The calls aren't built. The [groups, the book and the greeting](../../../../adr/0006-how-subsystems-join.md) that it stands on are.

- **How a hand takes hold stays in the book of holds** ([I6](../../m7-plan.md#pkg-i6)): who takes whom by which anchors, how far apart and how fast. How people move stays in their graphs. The timeline refers to both and repeats neither.
- **Whoever lists and poses a person goes on doing it:** the fight its fighters, the crowd its townspeople. A scene gives each of them only a cue, and all are in step because there is one playhead.
- **A scene is only drawn.** Nothing of it is in a digest, a checksum or a recording.

## 2. The document

<a id="holds"></a>Version 5 of the timeline gets one lane, in the half that only presentation reads:

```ron
characters: [(role: "a", plays: [(row: "sway_lead", from: 0.0, to: 4.0)],   places: [(at: 0.0, position: (0.0, 0.0, 0.0), ..)]),
             (role: "b", plays: [(row: "sway_follow", from: 0.0, to: 4.0)], places: [(at: 0.0, position: (0.0, 0.0, 0.45), ..)])],
holds: [(hold: "waltz", who: ["a", "b"], from: 0.0, to: 4.0)],
```

- **The cook checks it from the document alone.** A hold names 2 to 6 different roles, and each has a track. `from` is before `to`. One hold of the same people doesn't overlap itself. At most 8 are on at once. No hold joins two pairs who already hold each other apart: the groups refuse that (`NoHold::TwoGroups`), so the message says what to write instead, which is one hold of four, or the hold in the middle first. Nor do holds link a seventh person to six, since no group has room. Holds are listed in the order they begin, which is the order they're asked for in.
- **It's in the timeline** because `from` and `to` are times of the same playhead as the rows. Kept in the book or in the zone, they'd have to be moved by hand with every clip that's retimed. There's no loop section: a dance that begins, goes round and ends is three timelines, one after the other.
- **Things that change hands** get a second small lane, `items`, in version 7 ([Q8](../../m7-plan.md#pkg-q8)): a thing, and from when it's in whose hand or standing where. At a change it keeps its place in the world and eases into the new hand over 6 ticks. Version 6 is [O10](../../m7-plan.md#pkg-o10)'s, for faces.

## 3. One owner for each fact

| Fact | Owner | Who reads it |
|---|---|---|
| Where the scene is in its time | The playhead of `TimelinePlayer` | The host: a row's position is the playhead less the row's start |
| How fast, and which round | The clock it's given: the run's steps, real time or the world's ticks. One that goes round takes whole ticks modulo its length | The player |
| Who plays whom | The host's cast: the fight's, or the zone's scene | The host |
| Where each stands | In a fight the simulation, and `places` while a cutscene plays. In a zone the scene's place and `places` | The host, once a frame |
| Which hold is wanted | The timeline's `holds` at the playhead | `HoldKeeper` |
| Which hold is on, and how far a hand has come | The group, its contacts and its clock | Whoever reads `hold_events`, and the solve |
| What's drawn | The group's one answer, or the graph's pose for whoever is in no group | Everybody |

**The group's clock isn't the scene's.** It's its members' own drawn time and paces nothing but how hands close and open. A scene that wound it forward would write one fact twice, and hands would jump with the playhead.

## 4. A frame

<a id="frame"></a>A frame owes 0 to 4 contact ticks at 60 Hz, and there's one solve, at the moment drawn.

```
step, 60 Hz          Simulation: moves, hits, the run of a timeline.  In a cutscene: no step.
  │ facts, one way
between frames       the host: a run begins or ends
  │                  HoldKeeper::follow        wanted at the last playhead → Scene::hold / let_go
frame, at alpha
  list               TimelinePlayer::advance   the one playhead → a cue for each role
  │                  host: cue.placed → the person's root → listed
  settle             who is gone, cut or fallen is torn out; one pace for a group
  pose               host: cue.row → graph → feet
  solve              group: 0 to 4 ticks of ramps, one solve → the pose drawn
  finish, read       figure, springs; then held things are placed on their joints
```

**Nobody calls back.** The player knows no person, the group knows no timeline, and the simulation reads none of it. A hold begins at most one frame after its `from`, since it's asked for between frames by the last playhead. The greeting has the same today.

**The keeper** ([Q5](../../m7-plan.md#pkg-q5)) turns "these holds are wanted now" into `Scene::hold` and `Scene::let_go`, and answers. It's built, with three callers: the greeting, the look-dev pair and the fight's timelines. The hold that a fight asks for ([I6](../../m7-plan.md#pkg-i6)) will be the fourth.

```rust
pub struct WantedHold<'a> { pub hold: Name, pub who: &'a [Entity], pub number: u64 } // a tick or 0: what makes it another one
pub enum Wish { On, Waits(NotNow), Never(Never), Ended(Ending) }
impl HoldKeeper {
    pub fn new(by: Source) -> Self;
    pub fn follow(&mut self, wanted: &[WantedHold<'_>], scene: &mut Scene) -> Wishes; // once a frame, up to eight, in their order
    pub fn forget(&mut self); // a run started over, or a zone trip: every hold has ended already
}
```

**In which order.** What shares somebody with a hold that's on goes first, or "a b, c d, b c" makes two groups that never become one. But nothing overtakes a hold that waits for room or for two groups, if it's for one of the same people, or it would keep them where the other can't have them. The second rule is the stronger one: whatever shares somebody with such a hold waits behind it, for its reason. A hold that waits for somebody who isn't drawn, as whoever lies on the ground, keeps nobody waiting. So a hold that waits for room also keeps its people from one that would have taken them into a group that's on. On a phone, which has one group, write such a scene as a chain that begins at the group.

What can't be had now is asked for again next frame, and said once after a second of the world's. What can never be is said once. `Ended` is the answer once, in the frame after it happened, and whoever still wants it in the next has it asked for again. A scene does. The greeting doesn't, or a second hand would come after every cut. Whoever is wanted in a hold by the right palm has no blade drawn: one rule in one place, `HoldBook::has_right_hand`, for as long as the hold is wanted and can be had.

## 5. Beginning, going on and ending

<a id="calls"></a>The stage has the calls ([Q4](../../m7-plan.md#pkg-q4)). In code a scene is a *play*, since `Scene` is the whole stage there.

```rust
impl TimelinePlayer {
    pub fn holds(&self) -> impl Iterator<Item = HoldCue<'_>>;                    // on at the playhead, in the document's order
    pub fn looping(timeline: Arc<Timeline>, origin: Origin) -> Result<Self, ..>; // refused if a place at the end isn't the one at the start
    pub fn set_origin(&mut self, origin: Origin);                                // for a scene that moves: a boat, somebody who carries
}
impl Scene {
    /// `since` is a tick of the world, and 0 for a zone's own: two visits see the same. `follow_up` waits for this one's end or
    /// the end of its round, and cast, place and holds stay. Whoever lists somebody asks `cue_of`.
    pub fn play(&mut self, timeline: Arc<Timeline>, cast: &[(Name, Entity)], at: Origin, since: u64, goes_round: bool) -> Result<PlayKey, NoPlay>;
    pub fn follow_up(&mut self, play: PlayKey, timeline: Arc<Timeline>, goes_round: bool) -> Result<(), NoPlay>;
    pub fn place(&mut self, play: PlayKey, at: Origin);
    pub fn end(&mut self, play: PlayKey) -> bool;
    pub fn cue_of(&self, who: Entity) -> Option<CharacterCue<'_>>;
}
```

It owns the players, the casts and one keeper. Somebody is in one play at most, and a second is refused. Its callers are a zone's scenes, a cutscene that casts townspeople ([Q17](../../m7-plan.md#pkg-q17)), people who sit down somewhere ([WL3](../../m7-plan.md#pkg-wl3)), a hug that's picked while playing ([SO3](../../m7-plan.md#pkg-so3)), a shot of a film ([FM1](../../m7-plan.md#pkg-fm1)) and a script ([Q20](../../m7-plan.md#pkg-q20)).

**A round is counted in whole ticks before anything becomes an `f32`,** or it would be off by whole ticks after a few days. Each round is a new serial, so the graph blends into it with the row's `decay`. On a loop that closes, a hand at 1 m/s is then 4 mm off for one frame at 60 fps and 7 mm at 30. A mark in a round's last frame can be lost, so the cook allows none in its last two ticks. A play's count goes into the serial too, or the same row in the next timeline would jump.

| What happens | What the scene does |
|---|---|
| Hitstop, slow motion, a camera cut | Nothing for hitstop, which stops actors' clocks. A zone's people run on the world's and slow with it. A cut moves nobody |
| Somebody is put elsewhere at once | They're torn out, and the keeper asks again from the new place. A place that a timeline begins, ends or jumps counts as that by its distance, so a scene that begins where somebody stands tears nobody out |
| Skip, or the end | Every hold is let go at its own pace |
| The next timeline, by `follow_up` | The same hold of the same people stays. Two cutscenes have a frame between them, so there it's let go of and taken again |
| Somebody leaves or dies | Every hold they were in is over, for all in it. The others' holds and everybody's clips go on. So whoever may leave a ring holds their neighbours by holds of two. If a move was under the timeline, its run ends |
| A blow | Whoever is hit in a hold gives way and comes back ([D5](../../m7-plan.md#pkg-d5)). A body that the simulation solves is in no hold (`NotNow::Solved`) |
| The game wants a hand that a scene has | The game goes first. The scene's hold opens, waits and comes back |

**In a zone** (`ZoneAmbient` 3) the crowd is the host:

```ron
scenes: [(name: "talkers", timeline: "<id>", position: (-2.4, 0.0, 12.2), yaw_degrees: 70.0,
          cast: [("a", "lady"), ("b", "dockhand")])],
```

- **A scene is shown whole or not at all,** and goes round by the world's ticks for as long as the zone stands. The crowd is cut to a tier's count by cell and rank. A scene takes one rank, and one that the cut would split is left out.
- **Its people are played by the scene alone:** no gestures, no greeting, no stepping aside. They take one turn among them in the far bands, or two who spar would be up to three ticks apart. They have no foot IK, look, eyes or face. Loading warns of a timeline that has those, and refuses real time, a camera and time scales.
- **It asks for holds in the nearest band only, and only while a group and two members stay free for the game.** So on ML the crowd never holds hands, on MH one pair does, and on DL one group of up to four. Elsewhere the clip's own miss is what's seen, and a pair's bare clips are held to 20 mm on their own cast.

**In a fight the move is the fact.** The simulation has the attacker's move and the victim's, begun on one step, and where both stand, when it hurts and whether it kills. Who has seized whom is its fact too ([I6](../../m7-plan.md#pkg-i6)). Only drawn are the two clips, the hold that the move stands for, the camera and the faces. So **a move's cinematic may carry no `holds`,** and loading refuses it: a grab would have two owners. A finisher with two grips is two moves in a row. A clash is two moves without a hold, since blades have no anchors. What keeps both moves at the same tick is [CB2](../04-gameplay-and-scripting/m7-d36-action-combat-battalions-dungeons.md)'s.

## 6. People of other sizes

<a id="sizes"></a>A timeline is written for its cast, and nothing corrects it for another. Measured with holds of one contact, of two and of three, made on two equal bodies of 1.57 m and then played on other pairs, with the group's solve after it. The worst of the loop, as **gap left / hips moved / most turn of trunk and legs / of arms:**

| mm / mm / ° / ° | Both as made | Both 0.75 or both 1.25 | 0.75 or 1.25 with 1 | 0.75 with 1.25 | 1 with a broad 1.18 |
|---|---|---|---|---|---|
| Handshake, 0.70 m apart | 0 / 0 / 0 / 0 | 0.1 / 23 / 2 / 16 | 0 / 7 / 1 / 25 | 0 / 10 / 3 / 44 | 0.2 / 12 / 2 / 53 |
| A hand down, 0.45 m | 0 / 0 / 0 / 0 | 0.1 / 48 / 6 / 22 | 0.3 / 67 / 13 / 38 | 0.7 / 72 / 20 / 50 | 0.1 / 11 / 2 / 29 |
| Dancing, 0.45 m | 0.5 / 5 / 1 / 7 | 0.8 / 30 / 4 / 14 | 4.8 / 79 / 12 / 113 | **15.8 / 133 / 34** / 77 | 2.2 / 71 / 14 / 107 |
| Helped along, 0.42 m | 0.4 / 2 / 0 / 2 | 0.6 / 33 / 5 / 13 | 4.0 / 56 / 20 / 46 | 7.8 / 134 / **40** / 74 | **80.4** / 63 / 32 / 55 |

- **Between two of one build, up to a ratio of 1.33, a clip for two equals needs nothing.** The clips alone miss by up to 349 mm, and the solve closes that within 5 mm. Arms turn by up to 113°, and nobody has seen yet how that looks. Moving one of them to fit changes the gaps by 0.1 mm at most: what fails, fails for reach.
- **Breadth matters more than height.** An arm doesn't get over the far shoulder of somebody broad, and standing further apart doesn't help. They need another hold, a hand on the near shoulder, which is a line in the book.
- **These clips weren't an animator's.** They're a standing pose that the solver brought into the hold, with a small sway. Real dance clips move more. [Q7](../../m7-plan.md#pkg-q7) makes the first, and its test holds every shipped scene to 5 mm with the solve and 20 mm without.
- **What a solve can't help with.** A planted sole goes about 0.75 m a step under a body of 1.57 m. Somebody of size *s* who keeps pace with a pair of mean size *m* slips |*s* − *m*| × 0.75 m: 23 mm for 1.0 with 0.94, and 95 mm for 1.0 with 0.75. So two who walk arm in arm are of nearly one size, or each walks by their own locomotion and only hands are joined. At a table, hips are off a fixed seat by (*s* − 1) × its height, until [I9](../../m7-plan.md#pkg-i9) and [I10](../../m7-plan.md#pkg-i10) say what a prop offers.

## 7. Cost and limits

- **Counts, since nothing was timed. For each scene a frame:** one `advance`, one cue a person, at most 8 wanted holds against 8 kept. Nothing is allocated but as a scene begins. A tick of the simulation costs nothing for a zone's scene, and what it costs today for a timeline that it plays.
- **For each person:** one graph evaluation, as for a gesture today. At a round's start one blend, which reads no second clip.
- **For those in a hold:** what a [group](m7-d1-contact-posing.md) costs. That's at most 1.3 million operations a frame for six handshakes, and 3.8 million for a ring of six.

| Refused | When, and what's seen |
|---|---|
| What section 2 lists, or a zone's scene with a role that nobody plays or with more than six people | By the cook, with what to write |
| A timeline that goes round and whose places don't meet, or a move's cinematic with holds | As it's loaded: an error |
| A hold that the book lacks or has for another number of people, a row that the graph lacks, a clip shorter than its range | As it's loaded: a warning. The clip plays without the hold, and the last pose stays |
| No room, too far off, not drawn | The clip's own hands, asked again |
| Two bodies too unequal | Nobody refuses. The group opens a hold that stays over 20 mm for 15 ticks. `Q7`'s test finds it before a player does |

## 8. What stays out

- **An asset for scenes, with arrangements, entries, exits and a graph of transitions.** Whoever plays a scene starts the next timeline.
- **A tempo, an intensity, a lag or a leader.** Who comes after the other does so in the clip, and rowing faster is another clip.
- **A fit, corrections for each size, variants for a cast, and a detector that writes contacts.** The solve does the first two. With a handful of holds in a scene, a person writes them.
- **Breath and effort of a scene's own.** [O4](../../m7-plan.md#pkg-o4) has one breath for each character, and a scene plays over it.
- **One size for the places** of two who are both small or both tall, which would take their hips from 48 mm to 5: no shipped cast is so. And **an exporter for several people at once**, until somebody animates in Blender. M6's `export.py` writes plain clips, one a person.

## 9. Scripts

<a id="scripts"></a>Scripts get three of the calls above with [Q20](../../m7-plan.md#pkg-q20). The [interface](../../luau/README.md) still has four from before this design. `follow_up` takes the place of the two that set a tempo and an intensity, which no scene has. A [model in Python](../../tools/test_m7_scene_epoch.py) checks that a late answer never reaches the scene that came after. Until Q20 a script starts a scene like this. It needs the grants `Stage.events` and `Stage.anim`, `0x00000208` together:

```luau
--!strict
--@stage
Stage.events.when(Stage.events.sequence_ready, function(ev: StageSequenceReady)
    local err = Stage.anim.start_scene(ev.sequence, ev.binding)
    if err ~= nil then
        return -- Not taken. Everybody goes on with what they did.
    end
end)
Stage.events.when(Stage.events.scene_ack, function(ev: StageSceneAck)
    if ev.command ~= "start_scene" or ev.error ~= nil or ev.effective_tick == nil then return end
    local sequence = ev.sequence
    if sequence == nil then return end
    local err = Stage.anim.set_scene_tempo(sequence, 1.0)
    if err ~= nil then
        return -- It goes on as it is.
    end
end)
```

## 10. Packages

Days and prerequisites are in the [plan](../../m7-plan.md#track-q). [D11](m7-d11-audio-camera-lod-tooling.md) has `Q21`, sound, and `Q22`, the camera.

| ID | Scope & key mechanisms |
|---|---|
| **[Q1](../../m7-plan.md#pkg-q1)** | The lane `holds`, its checks, and what's wanted at the playhead |
| **[Q5](../../m7-plan.md#pkg-q5)** | `HoldKeeper`, with the greeting, the look-dev partner and the fight's timelines on it |
| **[Q4](../../m7-plan.md#pkg-q4)** | The calls, the player that goes round, and a zone's scenes |
| **[Q7](../../m7-plan.md#pkg-q7)** | The first clips made for two, the dance in the square, somebody helped up, and the test that holds close |
| **[Q9](../../m7-plan.md#pkg-q9)** | Six in a ring, and four more pairs: carried, arm wrestling, sparring, rowing |
| **[Q8](../../m7-plan.md#pkg-q8)** | The lane `items`: a cup changes hands |
| **[Q17](../../m7-plan.md#pkg-q17)** | A cutscene that casts the zone's people |
| **[Q20](../../m7-plan.md#pkg-q20)** | Three calls for scripts |
