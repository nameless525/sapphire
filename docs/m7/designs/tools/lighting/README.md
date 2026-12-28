# M7 lighting probes

[RenderCore v2](../render_core_v2.rs) includes two lighting checks outside its timed fixtures. R11 compares a texture-free mobile split sum and a 4 KiB table against the same physical integral. R7 checks a desktop indoor probe receiver. These are executable references for [D17](../../subsystems/02-rendering-and-world/m7-d17-stylized-vfx-material-graph.md) and [D39](../../subsystems/02-rendering-and-world/m7-d39-open-world-gi-upscaling-flight-underwater.md#gi1-visible-share).

## Reproduce

Run from the repository root. The bake requires Rust alone. The Python suites also check the arithmetic, packed bytes and Naga reflection using the kit's normal [native prerequisites](../../m7-checks.md#native-checks).

```sh
out=$(mktemp -d)
rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings designs/tools/render_core_v2.rs -o "$out/render"
"$out/render" --dump-dfg "$out"
"$out/render" --dump-wgsl "$out/wgsl"
python3 -ISB designs/tools/test_m7_pbr_workflows.py
python3 -ISB designs/tools/test_m7_render_core_v2.py
python3 -ISB designs/tools/test_m7_wgsl_naga.py
```

`dfg.rg16f` is the little-endian ROM payload. `dfg.csv` contains the reference and five paths at every physical sample. Recook the payload and matching shader together before packing `SPBP v2.1` Seg 6. Invalidate earlier DFG payloads even when the byte count matches. The bake uses a 16 KiB scratch array of binary64 pairs per table. The CSV and control tables are offline only.

## Quality

The [Rust integral](dfg.rs) uses height-correlated Smith visibility. The [Python oracle](oracle.py) checks it with a different sampling measure. The regular grid contains 33×33 points including all endpoints. A 32×32 grid samples half steps. A third grid uses 33 roughness rows and 32 grazing-biased views `v=((i+0.5)/32)⁴`. All paths receive the same 3,169 pairs. The three grids carry equal weight per sample. This stress distribution is independent of frame content.

| Path | Pooled RMS of A and B | Peak channel error | Peak error in E | Peak direct metal error |
|---|---:|---:|---:|---:|
| Prior native [3/2] fit | 0.093808 | 0.375682 | 0.405245 | 68.136% |
| New ML fit | 0.001473 | 0.007388 | 0.007539 | 0.789% |
| Uniform 32² correlated table | 0.003666 | 0.083848 | 0.104128 | 10.414% |
| Warped 32² without correction | 0.000441 | 0.002841 | 0.002676 | 0.298% |
| Warped and corrected 32² | 0.000193 | 0.001450 | 0.000906 | 0.114% |

RMS is `sqrt(sum((A'−A)²+(B'−B)²)/(2N))`. Here `E=A+B`, and the direct column is `max |E/E'−1|` for **unclipped isotropic** GGX and white metal. These are sample maxima. The old native fit approximated a separable Schlick visibility table using 256 samples per cell and `NoV ≥ 0.05`. The previous Python test used a different, seven-special-function analytic model, which reaches RMS `0.009889` here. The current controls keep those two models separate. The uniform control uses the new physical reference, endpoints and half encoding, so its comparison isolates coordinate placement and interpolation.

Restricting all paths to the 2,544 samples with `NoV ≥ 0.05` still gives lower error. The earlier native fit, earlier Python model and new ML fit have RMS values of `0.066355`, `0.006232` and `0.001295`. The uniform table, uncorrected warp and corrected warp give `0.000398`, `0.000452` and `0.000197`. The uncorrected warp alone increases RMS in this subset.

The [material tests](../test_m7_pbr_workflows.py) distinguish three questions.

- **Closure.** The [Fdez-Agüera IBL extension](https://jcgt.org/published/0008/01/03/paper.pdf) closes algebraically for white metal and white substrate when single scatter and compensation use the same estimated split. An inaccurate table can pass this identity.
- **Accuracy.** Replace the single-scatter term with an independently integrated value, keep the estimated compensation and test physical error. The direct fixture also checks the `D ≤ 60,000` peak cap. At the polished floor `r=0.045` it loses about 1.46% at normal incidence. The separate 63-point visible-normal QMC sweep gives ML channel RMS `0.001626` against the `0.0040` target and peak sampled capped direct error `1.572%`. The existing `furnace=0.9415` figure belongs to the separate Burley diffuse test.
- **Integration.** The R11 fragment entries expose `(D,A,B,HUD)` for checking. The material rotation uses header bit 22, strength in slot 15 and a unit direction in slots 16–17. The probes exercise constant material parameters. The DFG remains isotropic. Full anisotropic visibility, extension maps, coats, color and view-dependent lighting require the production shader and glTF fixtures.

## Reference integral

Let `v=NoV ∈ [0,1]`, `r ∈ [0.045,1]`, `a=r²`, `l=NoL`, `T(x)=sqrt(a²+(1−a²)x²)`. Use [height-correlated masking](https://jcgt.org/published/0003/02/03/paper.pdf). For `l>0`, integrate `D l / (2(l T(v) + v T(l)))` over solid angle to get E. Multiply the integrand by `(1−VoH)⁵` to obtain B. A is E−B. At `a=1`, E reduces to `1−v log(1+1/v)` with limit 1 at zero. At `a=1,v=0`, B is `1/21`.

- Rust changes variables to slopes of the GGX half vector. Put `ρ=a t/(1−t)`, `u=sqrt(1−v²)`, `p=v+uρ cos φ`. The radial density is `2t(1−t)/(t²+(1−t)²)²`. The reflection Jacobian leaves weight `2 p l/(l T(v)+v T(l))`. The integrand stays defined at grazing incidence. Split the radial range at the two horizon tangencies, `ρ=a` and `ρ=1`. On the visible azimuth interval use `z=tan(φ/4)`. Apply 16-point Gauss–Legendre quadrature per dimension with quadratic endpoint clustering. This costs at most 1,024 integrand evaluations per point offline.
- Python samples [visible normals](https://jcgt.org/published/0007/04/01/paper.pdf) by the [spherical-cap method](https://doi.org/10.1111/cgf.14867). Its independent weight is `l(v+T(v))/(l T(v)+v T(l))` above the horizon and zero below. The checks use 8,192 samples per selected pair. Analytic endpoint identities and the prior wrong-visibility model serve as controls.

## Mobile approximation

Fit the lost energy `1−E` and conditional Fresnel weight `C=B/E`. The reconstruction `B=E·clamp(C,0,1)`, `A=E−B` prevents a separately fitted pair from exceeding unit energy. Both denominators depend on the inputs. The loss numerator vanishes at grazing incidence. A factor `(1−v)⁴` suppresses the bias near normal incidence, where it approximates a small nonzero B by zero. The shader uses two divisions, no square root and no LUT. Its scalar source has 38 multiplies, 27 additions or subtractions and 3 clamps. The earlier native expression has 41 multiplies, 28 additions, 4 clamps, 2 maxima, 2 divisions and a square root. These counts include repeated source expressions before compiler optimization. The 2-SFU target denotes two variable reciprocals. No cycle, occupancy or speedup measurement follows from it.

The frozen coefficients appear as power-basis terms in [oracle.py](oracle.py) and in evaluation order in [dfg.rs](dfg.rs). The fit used 44 uniform roughnesses and 41 uniform plus 24 geometric views from `1e−5` to `0.35` for the extra views. Its 8,192-point visible-normal quadrature used half-bin offsets on both Hammersley axes and half the azimuth by symmetry. Start from total degrees 3–5 for loss and 1–4 over 1–3 for C, fix each pure leading view denominator coefficient to one, and protect the lowest pure roughness denominator term. Minimize `Σ(e²+0.5 e⁴/0.003²)` with residuals weighted by `1/E` for loss and E for C. Remove the term with least local quadratic penalty and refit until each rational has 14 coefficients including its fixed coefficient. The roughness variable in these polynomials is a. The bake uses the frozen fit directly.

For the loss denominator Q and numerator P, all degree-(8,8) Bernstein coefficients of `Q−0.4(v³+a³)` and `0.70Q−P` are nonnegative. The test computes these coefficients as exact rationals. Since Bernstein weights form a convex partition, `Q≥0.4(v³+a³)` and `E≥0.30` in exact arithmetic. A forward error allowance of 32 binary32 roundings on each term still leaves Q above `3e−9` on the physical domain. The C denominator has only positive coefficients and contains a positive multiple of a². No per-pixel denominator clamp is needed.

## Table

For `s=√v` and `t=(r−0.045)/0.955`, set

```text
x = 0.5 s (1 + (1+r)/(s+r))
y = 0.5 t (3−t)
uv = (31 (x,y) + 0.5) / 32
```

The first coordinate combines broad view-angle resolution with resolution near `v≈a`, where the horizon cuts a narrow lobe. The second gives polished materials more rows. Both maps are monotonic and the inverse quadratics place knots at the exact domain endpoints. Sample level zero once with the existing linear clamp sampler. Relative to a linear parameterization, the address requires one square root, one variable division and scalar arithmetic.

For each interior axis the leading interpolation error is `f″ u(1−u)/2` in texel units. Its mean over a cell is `f″/12`. Subtract the second difference divided by 12 independently along each axis with both neighbors, using the original knot values. Clamp to `0 ≤ B ≤ E ≤ 1`, then round E and B to binary16. Store x fastest in the red and green channels. Reconstruct A after filtering. The correction adds no per-fragment work. The [native tests](../test_m7_render_core_v2.py) pin all 4,096 bytes and filter the unpacked values independently. The [M5 readback](../metal/backend/README.md#r7-and-r11-fragment-readback) measures RMS 0.000222 with physical linear filtering. Retest interpolation precision on each adapter.

## Desktop C0 probes

The R7 diagnostic reads an already validated desktop indoor footprint in the reference `32×36×32` plane layout. Apply receiver bias before selecting the cell. The C0 lattice has `32×12×32` probes at 2 m spacing. Bind the exact scene range at `G0 @2` so its final 12,288 words are the packed moments. Each word contains binary16 mean in the low half and standard deviation in the high half. This is 48 KiB. The previous padded 16-byte record would have occupied 192 KiB. Read two texture words per corner from `G0 @12` and `G0 @29`. At eight corners that means sixteen texture loads and eight moment loads per gated indoor receiver. The producer supplies inward-quantized SNORM directions and visibility-attenuated RGB9E5.

Wrap addresses within C0 while keeping distances and weights local to the cell. Evaluate the directional polynomial per corner, accumulate both open and visibility-weighted RGB, then apply the [visible-share fill](../../subsystems/02-rendering-and-world/m7-d39-open-world-gi-upscaling-flight-underwater.md#gi1-visible-share) to numerator and denominator. The former two-corner example normalized a single color by both weights and halved a uniform field. The new test crosses all three ring seams, isolates each corner and retains constant light even when the visible share tends to zero. The same fallback can admit a bright occluded room. The existing leak controls stay active.

For equal weights, opposite unit dipoles and normal aligned with one of them, the gains are 3.4 and 0.2. Equal unit light gives 1.8. Darkening the second side gives 1.7. Interpolating the direction and color first, as in the inexpensive outdoor and mobile path, gives 1.0 and 0.5. The diagnostic makes no claim of parity between these two reconstruction orders. Shipping still needs the indoor mask, clipmap publication, adapter-selected layouts, GPU captures and timing.

## Evidence boundary

Expanded R7 and R11 WGSL changed R12’s audited corpus and the suite digest. The [current suite](../m7_core_truth.py) has 92 tests and digest `0xc492c69fcb506a98`. R7 and R11 timed fixture digests are unchanged. Their timings exclude these checks. [Naga](../test_m7_wgsl_naga.py) validates types and resource use. The separate [Metal probe](../metal/backend/README.md#r7-and-r11-fragment-readback) runs both fragment modules. Its results cover one M5 and the diagnostic inputs. Final pipeline limits remain open.

The opt-in [bounded-lobe experiment](lobe.md) compares the current hard cap with mass-preserving isotropic alternatives. It runs separately from all renderer paths.
