# Generated audio

The fight's placeholder score (M3 A1), a zone's ambience (M6 U7, `ambience/`), the weather's thunder (M6 W8b, `ambience/thunder.ogg`) and what slides and rolls (M7 D3b, `props/`); its voice lines moved to [`content/vo/`](../../vo) as masters
(M6 U11). Not third-party: every sound here is the project's own work, synthesized by
[`tools/sapphire_soundgen`](../../../tools/sapphire_soundgen) from a spec each in
[`tools/sounds/`](../../../tools/sounds) (M4 R4), with no recordings, samples, downloads or
text-to-speech voices. Licensed with the rest of the workspace.

| | |
|---|---|
| **Author** | The Sapphire project |
| **Made by** | `cargo run -p sapphire_soundgen`, from the workspace root: `tools/sounds/*.sound.ron` into `content/` |
| **Made on** | macOS on arm64, 2026-11-09 (UTC); the ambience 2026-11-30; the thunder 2026-12-07 and the pulse, drums, bells and toll 2026-12-18; the props' 2026-12-30 |
| **Format** | Ogg Vorbis, mono, 24 kHz, quality 0.3 (`vorbis_rs`, a fixed stream serial for each file) |
| **License** | The workspace's |

Each file is a pure function of its spec: its noise is a seeded xorshift and each stream's serial
is fixed, so a run writes the same bytes as the last on the same machine. Another machine's floating
point may differ in the last bits, so the generator writes only missing files unless given `--force`,
and its tests hold these to their specs byte for byte on macOS on arm64. A new sound needs its row
here: the tests check that this table names every file a spec makes.

## What is here

| File | What it is | SHA-256 |
|---|---|---|
| `music/lantern_pad.ogg` | Held chords (A minor, F, C, G), four bars of 4/4 at 120 beats a minute (192,000 frames) | `0fcec9e374a4234ed23c39abd1ccb73531f5f5f8d21bbbd9ac470a8105f40992` |
| `music/lantern_pulse.ogg` | An eighth-note bass pulse, the same length | `dccd16195b894bc123958560f04a931b1ad8c85a7a09abbd397de4f3ba14445e` |
| `music/lantern_drums.ogg` | Synthesized kick, snare and hat, the same length | `537f04ed94a250c8e23a8d12d2b2c4e36bbed132acdbf2b291be92f73cbcfbf8` |
| `music/lantern_bells.ogg` | A pentatonic bell tune, the same length | `42dbe581fb82f10ef63a11d2b0a4a7c7cfe89f546c2cd7bf70e76bb07c14891e` |
| `music/lantern_toll.ogg` | A great bell tolled on each bar's root, the same length, for a boss's `tolling` phase (M3 Z5a) | `3fdc21ec76afae7da1138ee4fa99d5cb391807bef62fea53fad7cadee8d2c69a` |
| `ambience/breeze.ogg` | A breeze's low hush of softened noise, swelling once a bar, eight bars of 4/4 at 120 (16 s): a zone's bed (M6 U7) | `8355f78e571ad485e605c3dfb7cc2f28355af5ae0ed0f1accd953cfcb5407356` |
| `ambience/rain.ogg` | Rain's bright, steady hiss, four bars (8 s): a zone's bed (M6 U7) | `0fbbfe27ec969a641b335a2e4011bc5190f69d48e6c89019a9fe15c25588ff12` |
| `ambience/trickle.ogg` | A trickle of water's mid hush, two bars (4 s): a zone's emitter (M6 U7) | `8fec42756c326755cec4fab1fed94873ce767a3592cee17ca2ad96e8948fab0f` |
| `ambience/chirp.ogg` | A bird's call, four pairs of quick upward chirps in one bar (2 s): a scatterer's one-shot (M6 U7) | `63ebd895395be75e5976087bf028991ac8355ff0956ed0d4a318ef1f8ddc668a` |
| `ambience/thunder.ogg` | A thunderclap's crack and a low rumble rolling four times as it dies away, three bars (6 s): a lightning strike's one-shot (M6 W8b) | `b543a7929584a6963d4bba1ebc208fa33d740259d96b65a6bc79a91605acd3f2` |
| `props/scrape.ogg` | A wooden crate dragged over stone, a rasp that catches ten times a second, two bars of 5/4 at 150 (4 s): looped on a prop while it slides (M7 D3b) | `f5bfe04aaa14987d6a0f09ecbab09ae3c365e961a5719e699a5e8b64111d9323` |
| `props/roll.ogg` | A barrel rolling over stone, a low rumble with five hollow knocks a second, the same length: looped on a prop while it rolls (M7 D3b) | `a3f9ac6045823bf36b89dc794a046f0437bb253fee1c6d39758fde47f470af1b` |

The score's `.ron` document beside them, the ambience's cues (`content/audio/ambience/`), the props' (`content/audio/prop_scrape.cue.ron` and `prop_roll.cue.ron`) and every `.meta` sidecar
are written by hand, not by the generator.

Nobody has listened to these. They prove the music path with numbers; every level, note and timbre is a
guess for someone who can hear them, and a real score replaces them. The two of props are placeholders in the same
way, for a recording of each.
