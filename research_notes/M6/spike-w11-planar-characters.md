# Spike W11: the characters mirrored in water on Mobile-High

What M6 W11 had to know (m6-plan's W11 row, "Kill if: over 0.3 ms, or over 5% of the frame"): Mobile-High traces no screen-space reflections, so a character standing by still water has no reflection there, the most visible thing a still lake shows. Is the cheapest answer, the characters alone drawn again through the water's plane at a quarter of the frame and read over the probe, worth its cost? The cost is the timed sitting's; this note is what was built and what it shows.

## What was built

- **One plane a frame.** The drawn body nearest the eye among those still and flat (bounds 5 cm high at most) whose top is under the eye, else the sea when it draws below the eye. Rivers and falls are never the plane: their surfaces move or stand up. An eye under 0.1 m over the plane mirrors nothing: the oblique depth along each ray falls by about h / (c·t) and crowds toward a constant as the eye's height h nears 0 (at 5 cm and 20 m, about a dozen f32 steps a centimetre).
- **Which characters.** Those whose body casts, standing over the plane with their bottom within 4 m of it and their capsule within 4 m of the body across. Only those instances draw (a walk of their own over the main view's list, so the main view's culling and levels hold).
- **The view.** The camera reflected through the plane is a mirror, which turns the winding over. Flipping the image left and right as well keeps the winding, so the tier's own pipelines draw it with their culling, and the water reads the picture at `1 − u` across. The projection's near plane is made the water's (an oblique near plane), so nothing under the water draws into the picture and no clip distance is needed.
- **The target.** Half the scene's size each way (a quarter of its pixels), `Rgba16Float`, drawn at the scene's MSAA and resolved, cleared to opaque black. The character pipelines write alpha as post's character mask, 0 where a character covers and its glow where it glows, so `1 − alpha` is the coverage and the resolved colour is premultiplied by it: W10's mix composes it over the probe as it does a trace. A glowing pixel reads as partly uncovered, the probe showing through by its glow. (The first build cleared to transparent and read alpha as coverage, which added the character over the probe instead of covering it: the review caught it, and the black ball's test holds it.) At Mobile-High's own scale on a 2532 × 1170 phone (0.632, a scene of 1601 × 740) it is 801 × 370, 2.26 MiB (counted below).
- **The read.** Through W10's binding 25: the world's group 0 binds the mirror on a renderer that mirrors, the stand-in elsewhere. Water's `PLANAR_REFLECTIONS` constant, on for Mobile-High's water alone, reads it at the pixel's screen position mirrored across, offset by the shading normal's tilt as W10's read is, before Fresnel. Only water whose rest height, before its waves, lies within 0.1 m of the plane reads it, fading out over the band's outer half: the plane's height and that width ride the water's ring-events header's second and third words, so water further than that from the plane shows nothing however its waves move, and a frame that mirrors nothing sets the width to 0. (An earlier cut gated the waves' moved surface on a 0.25 m band, which the pond's storm, about ±0.36 m, would have crossed and cut the image.) Until a frame mirrors, binding 25 holds a 1 × 1 opaque black stand-in, and the frame that makes the target clears it. No new binding, no new mesh pipeline.
- **The character prepass.** The oblique projection breaks the depth-to-distance reads the anime character shader makes from the character prepass (the rim's depth step and the bangs' shadow), and the mirror would need its own prepass at its own size. It binds 1 × 1 targets never drawn instead: the rim's depth step reads an empty background everywhere, so the rim is its Fresnel gate alone, grazing normals inside the silhouette included, and there is no bangs' shadow. In a small, darkened reflection neither shows.

## What it shows

The GPU test's ball stands 0.2 m over the lake, under a grey sky the water reflects. With the mirror its image covers the sky's reflection where the ray from the eye meets the water: a red ball takes the green out of it, a black one darkens it. Every pixel that differs from the frame without the mirror lies within the image's bounds as seen, the mirror builds no pipeline the frame without it doesn't, and a second body 0.3 m lower beside the pond, under the image on screen, draws as without the mirror to the byte. Desktop-High draws the same bytes with the setting on or off (a renderer that traces never mirrors), and Mobile-High with no water, or water and no character, makes no target and builds no pipeline more.

## What it can't do

- No lines: the line pass draws the main view alone.
- One plane, chosen by its distance to the eye without hysteresis: walking between two bodies, a character mirrored in one pops out when the other, more than 4 m from her, becomes the nearer. The other body shows no mirror.
- A tier whose lights go by object only: clustered lights slice by the view's depth, which the oblique projection bends.
- No blur by roughness: the picture is as sharp at any distance. The normal's tilt moves the read, which is the ripples' only effect on it.
- Characters only: the world in the water is still the probe's.
- A transparent character layer (a veil, sheer cloth) over nothing of her own blends over the clear and keeps its alpha, so its colour adds over the probe rather than covering it; only mirror-only pipelines would fix it.

## The counts

Counted on line 43's restack, with a dev sandbox and no time read (`Q_COUNTS=1`, `--bench 240`), on the
`planar-characters` probe's shot (the water garden's pond at noon on Mobile-High, the character at its north rim,
the camera over the water looking back at her), `--planar-reflection on` against `off`:

- At 2532 × 1170, the probe's phone: Mobile-High's own scale (0.632) makes a scene of 1601 × 740, and the mirror is
  801 × 370 (half of it, rounded up), 2,370,960 bytes (2.26 MiB). One character mirrored; 239 of the 240 timed
  frames mirrored. Off: no target, 0 bytes, no frame mirrored.
- At 640 × 360, the `water-lake-character-mobile-high` golden's size: a scene of 640 × 360 at scale 1, a mirror of
  320 × 180, 460,800 bytes. One character mirrored; 239 of 240 frames. Off: none.

## The kill line's reading

Owed to the timed sitting: `planar-characters` in `bench/probes.ron`, the water garden's pond at noon on Mobile-High with the character at its rim and the camera over the water looking back at her, `on` against `off`, reading `gpu_planar_us` (the pass) and `gpu_frame_us` and `gpu_main_us` between the arms (the water's read). Kill if over 0.3 ms, or over 5% of the frame.
