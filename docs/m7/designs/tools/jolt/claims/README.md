# What the documents say about Jolt

The M7 documents print sizes, limits and rules that were measured with Jolt 5.7.0 in the D7 profile. [check.py](check.py) measures them again. Use it before a Jolt upgrade: it lists each claim that changes and the places in the documents that print it.

```sh
python3 designs/tools/jolt/claims/check.py                                   # documents against recorded.json
python3 designs/tools/jolt/claims/check.py --archive JoltPhysics.tar.gz      # and against the pinned archive
python3 designs/tools/jolt/claims/check.py --source NEW_JOLT --save NEW.json # and against another version
```

It works offline and never changes the Jolt that you pass. The measurements need CMake 3.22, Ninja and a C++17 compiler. Without a Jolt they are skipped, with a message, and the documents are still compared. The exit code is 1 for any difference. `--sha256` accepts the archive of another release.

| Part | What it measures |
| --- | --- |
| [sizes.cpp](sizes.cpp) | Sizes of types and cache entries, fixed limits, defaults |
| `read_source` in `check.py` | The two tree stacks. They are local arrays, so their sizes are read in `QuadTree.cpp`, together with the assert beside each |
| [streams.cpp](streams.cpp) | Bytes that each body, constraint and character saves, and the sleep test in them |
| [contacts.cpp](contacts.cpp) | Layout and order of the saved contacts, equal states for 1 to 8 workers, unequal ones after a contact overflow, and what a listener changes |
| [restore.cpp](restore.cpp) | What a restore needs: sleep test, inactive constraints, global state, a sleeping body that was moved, and body or constraint identity |
| [character.cpp](character.cpp) | The contact limit of `CharacterVirtual` with 255 and with 256 |
| [swing.cpp](swing.cpp) | Where a `SwingTwist` stops, with a plain and with a turned frame |
| [codec.cpp](codec.cpp) | Bytes of the contact stream of a pile, raw and as a delta: with pairs matched by key, and at equal offsets. It uses the codec of [jolt_v2](../../jolt_v2/jolt_v2_delta.h) |
| [jobs.cpp](jobs.cpp) | Finished jobs that stay in the queue while the workers are late, and the steps until the job pool is full |

`CLAIMS` in `check.py` names each claim, its meaning and the text that prints it. A claim without a text is only recorded. A pattern for `EVERY` looks in all Markdown files of `designs/`. Some texts state a rule and no number. They are true only for the recorded value, so the check fails when the sentence is gone or when the measured value changes. Each program runs twice, and values that differ between the runs are an error.

**After an upgrade.** Decide for each changed claim whether the documents or the design must change. Then edit the texts and `recorded.json` together. A program that no longer builds means that Jolt renamed or removed something that the claims use. The other programs still run.

[recorded.json](recorded.json) holds the values with the date, compiler and machine of the run. x86-64 was not run.

## Not covered

- **Computed values.** The check finds a printed size or limit, but not a total that was computed from it, such as the 434,176 B of two contact caches. Follow the arithmetic from each place that it lists.
- **The version number.** Only the Jolt version of the D40 facts is a claim. Links to the source and other pages name the version too, so search for the old one.
- **How often the sleep test of an awake body changes.** D40 says on nearly every tick.
- **Restore points.** The bytes that D40 prints for its scenes, and the four patches behind them, come from [run_points.py](../../jolt_v2/run_points.py).
- **What other fixtures measure.** These are allocations and scratch peaks ([probe.py](../probe.py), [patches](../patches/README.md)), the counts of a fragmented contact cache ([queue](../queue/README.md)) and the scratch of a character move ([jolt_v2](../../jolt_v2/README.md)). Run them again after an upgrade.
- **Patched Jolt and time.** [patches](../patches/README.md) tests the patches, with the lean state of a motorcycle that stock Jolt does not save.

`test_m7_jolt_controls.py` looks for the known spellings of the main sizes and limits in all documents and fails for a place that `CLAIMS` does not name. Add the pattern there when a page prints a value in a new way.
