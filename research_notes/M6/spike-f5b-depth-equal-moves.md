# Spike F5b: why the depth-equal main pass moves Metal's captures

What M6 F5b had to find before a GPU family takes the depth-equal main pass (m6-plan's F5b row, F5's "A flip needs first" step 2): the cause of the captures that move when the main pass loads the scene prepass's depth and tests `Equal` against it (`MainDepth::FromPrepass`), or the evidence for a decision to re-baseline them. Run on 2026-12-07 at line 33's top (`ca43945d4`) on this project's Mac (Apple M5, Metal), under other agents' builds (load 10 to 22); nothing here was timed, and every comparison is of captured bytes.

## What was run

Two scenes that F5's override moved, each captured by the shipping sandbox with its golden's own arguments, at the length its golden captures and at one frame (`--capture-frames 1`, where temporal AA has no history to carry a difference), under five arms:

- **own:** `--main-depth own`, the pass as it ships.
- **prepass:** `--main-depth prepass`, the depth-equal pass with F5's tie bit.
- **prepass, `GreaterEqual`** (step 2's arm (b), as a read-only variant): the `Equal` twins built to test `GreaterEqual` instead, the same depth loaded read-only and the same tie bit. It kills every fragment behind the prepass's depth, as `Equal` does, and passes any fragment in front of it, which `Equal` would kill. The row's arm writes the pass's own depth while testing against the prepass's; a pass can't write a depth it samples, so this arm keeps the depth-equal pass's depth state (loaded read-only, no depth write) and shows only that `Equal` isn't the cause.
- **prepass, no bit:** the twins without the stencil's test and write (F5's control).
- **prepass, kept own:** a renderer built for the depth-equal pass (the scene's depth `Depth32FloatStencil8`, the twins built) whose frames keep their own depth: the format and the pipelines' presence without the pass.

The three experimental arms were temporary switches in `pipelines.rs` and `renderer.rs`, not landed.

| Scene | Frames | own vs prepass | `GreaterEqual` | no bit | kept own |
|---|---|---|---|---|---|
| `environment-day` | 32 | 25 px, at most 5 codes | = prepass, byte for byte | = prepass | = own, byte for byte |
| `environment-day` | 1 | 2 px, 1 code each | = prepass | = prepass | = own |
| `lookdev-move-dash` | 8 | 172 px, one at 102 codes, the rest at most 4 | = prepass | = prepass | = own |
| `lookdev-move-dash` | 1 | 25 px, at most 3 codes | = prepass | = prepass | = own |

And `render::killed_fragments`' probe draw, extended by F5b: two more shapes (a loop over storage-buffer lists that skips entries, the local lights' walk; a texture sampled at a coordinate a loop computes, whose level reads the quad's derivatives, a material's maps) beside the counted loop and the cascades' lookup, each with its far fragment killed three ways: by an occluder drawn first, by one drawn after it (the pass's own depth with a later occluder), and by depths an earlier pass wrote, tested `Equal` (the depth-equal pass). On Metal every shape is whole at every corner of the quad, every way.

Last, step 2's (a): the overdraw debug view of `environment-day`'s first frame under `own`, read around the two pixels that move there. The row names the tag view; the overdraw view, which counts each pixel's layers, was read instead.

## What it shows

- **Not ties:** the tie bit changes nothing (F5 found the same).
- **Not `Equal`, and not a fragment's depth:** `GreaterEqual` draws what `Equal` draws, byte for byte, so no fragment of the main pass lies in front of the prepass's depth, and none of the visible fragments fails the test: the prepass's depth is the main pass's exactly where it matters. No hole: at one frame the moved pixels move by one to three codes, never to the clear.
- **Not the format or the pipelines:** a renderer with the stencil format and the twins built, keeping its own depth, draws what the shipped one draws, byte for byte.
- **Not a quad's derivatives, in the shapes the engine's shaders use:** the probe is whole on Metal however the neighbour is killed. In `environment-day`'s first frame, one moved pixel sits in a quad whose four pixels each shade the same two layers under the pass's own depth; the other is the one pixel of its quad with a second layer. In neither does the quad's own work differ between the arms in a way the probe would miss.

So what moves them is which fragments the main pass runs, by elimination; the pass's depth state is not separated from it (every arm that differs from `own` also loads the prepass's depth read-only and writes none): the depth-equal pass shades only each pixel's visible surface, and that alone changes a few visible fragments' colours by a half-float step or two. Temporal AA carries such a step into later frames, and a step on a terminator or one that flips history's clamp grows (`lookdev-move-dash`'s 102 codes on one pixel at its eighth frame, where its first moved by 3).

The likeliest reading, **unproven:** it is an effect seen on this Mac since M4 and never traced: Metal's main pass varies on identical inputs by a half-float step on a small set of pixels, with bigger jumps on terminators, depending on what else the GPU runs. Here the work around a pixel changes deterministically, so the step is deterministic too. If so, nothing in the shaders chooses it, and no shader change could make two different sets of fragments round alike. That there is no shader fix is **unproven** too: scheduling beyond the quad is untested (below), and a shader could matter there. A flip re-baselines the captures it moves, by decision.

## Not verified

- That the step comes from scheduling beyond the quad (an Apple SIMD group or tile's makeup): no probe isolates it; the probe's shapes are whole within a quad, and a wider probe would have to reproduce an effect nobody has traced.
- Any GPU but this Mac's. The entry matches every integrated GPU on Metal: CI's paravirtual Metal device, which wgpu reports as integrated (Desktop-Low there by its RAM), so CI's `Golden images (metal)` takes it too and its re-baseline is this Mac's, proved only by the line's CI; and Intel Macs' integrated GPUs, matched and unmeasured. On CI's lavapipe the probe's looped shapes aren't whole within a quad (M5 D10), so there the depth-equal pass could move pixels for that reason too; no family off Metal flips in F5b.
- Every moved scene's cause: two scenes were taken apart this way. One full Metal golden run with the entry taking the pass on both desktops moved 212 of 490 scenes against the base's captures, every one on a desktop tier and every one within its FLIP gates (m6-plan's F5b row has the spread); the other 210 are read as the same kind of move, not shown to be.
