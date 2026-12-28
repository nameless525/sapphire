# R11 experiment in preserving energy at the GGX peak limit

The [CPU prototype](lobe.py) compares five isotropic single-scatter distributions. At minimum roughness, clipping the GGX peak to 60,000 drops about 1.46% of its projected mass. Redistributing that mass and adjusting the masking term together substantially reduce the integrated difference from unrestricted GGX. The **narrow cubic** also avoids a large error near the roughness cutoff. Individual highlights can become brighter. This experiment leaves [RenderCore](../render_core_v2.rs), the material profiles, glTF mapping, anisotropy, clearcoat, DFG tables and all shipping paths unchanged.

Run from the repository root with Python 3.9 or newer. The [tests](../test_m7_lobe.py) run short controls. The second command opts into the full binary64 sweep.

```sh
python3 -ISB designs/tools/test_m7_lobe.py
python3 -ISB designs/tools/lighting/lobe.py
```

## Observations

Here A and B are the split components of **each integrated lobe**, with E = A+B. The reference is unrestricted GGX with correlated Smith masking at the same roughness and view. No table, analytic fit, multiscatter model or denoiser participates. The [main R11 error table](README.md#quality) measures a different quantity over a wider material range.

| Distribution | RMS of A and B departures | Peak channel departure | Peak relative E departure |
|---|---:|---:|---:|
| Hard clip, current masking | 0.00327426 | 0.01459861 | 1.46827% |
| Quadratic | 0.00123326 | 0.00516646 | 0.41240% |
| Cubic | 0.00058608 | 0.00293472 | 0.25534% |
| Narrow cubic | 0.00043562 | 0.00293472 | 0.25534% |

Use 11 equally spaced roughness rows from 0.045 through the cutoff. Sample NoV at 193 logarithmic steps from 10⁻⁶ through 1 and 65 linear steps from 0 through 0.008. All 2,827 pairs have equal weight. RMS pools the two channels. The relative column measures the largest sampled `|E'/E−1|`. The two cubic peaks occur at `r=0.045`, `NoV≈0.000931`. These are sampled maxima.

- At `r=0.045` and normal incidence, the E shift is −0.01459861 with hard clipping and +0.000000117 with either cubic. At the same roughness and slope quantile `y=0.45`, both cubics raise D by 6.606%. A light near that angle can reveal a visible change.
- At `r=0.047875`, `NoV=0.001`, hard clipping shifts E by −0.00000958. The cubic shifts it by +0.00010059. Narrowing the correction reduces that shift to −0.00000101. This counterexample motivates the extra width parameter.
- At `r=0.045`, `NoV=0.002`, retaining the original masking projection for the cubic misses the modified T by 0.579% of the original T. Applying the redistribution after clipping also fails. It puts the central height below 47,000.

## Construction

Use `r∈[0.045,1]`, `a=r²`, `C=60000`, `δ=max(0,1−Cπa²)` and `δ₀=δ(0.045)≈0.2270504`. For `r≥(Cπ)^(−1/4)≈0.04799265`, select unchanged GGX. With a unit half-vector at angle θ to the normal, let `p=tan θ` and `y=p²/(a²+p²)`. The GGX projected measure is uniform in y and azimuth. Its density relative to projected solid angle is `D=(1−(1−a²)y)²/(πa²)`. The hard cap removes mass `(1−√(1−δ))²/(1−a²)` in the active range by integration up to the clip point `y=(1−√(1−δ))/(1−a²)`.

For the fixed-width choices multiply the **unclipped** D by `1+δP(y)`. Require `P(0)=−1` to hit the cap, `∫P dy=0` to preserve mass and `∫√(y/(1−y)) P dy=0` to preserve the projected grazing slope. Both integrals span [0,1]. The first three normalized moments of the grazing weight are 3/4, 5/8 and 35/64. Solving the two linear moment equations gives the quadratic. Adding a cubic with zero center value and both moments zero supplies a free parameter.

```text
P₂ = −1 + (14/3)y − 4y²
Q  = y(5/12 − 11y/8 + y²)
P₃ = P₂ + 5Q = −1 + y(6.75 + y(−10.875 + 5y))
```

The factor 5 keeps the slope near the largest monotone value at the origin. With `k=1−a²`, the sign of the derivative of the modified D in y is the sign of `δ(1−ky)P'−2k(1+δP)`. Both polynomials have minimum −1 and derivative at most 6.75 on the interval. Thus the derivative stays negative since `6.75δ₀<1.533` and `2k(1−δ₀)>1.545` throughout the active range. Both distributions remain positive and peak exactly at C.

### Narrowing the correction

A fixed correction changes the whole profile at first order in δ while the hard cap loses mass at second order. Let `β=δ/δ₀`, `b²=βa²`, `y_b=y/(β+(1−β)y)`, and `F=β/(β+(1−β)y)`. Use this formula only for positive β.

```text
D' = D_a [1 + δ F² P₃(y_b)] = D_a + δβ D_b P₃(y_b)
```

The second expression preserves both moments and bounds integrated absolute change by `δβ`, since `|P₃|≤1`. At minimum roughness this equals the original cubic. Positivity follows from `F≤1`. In the variable `y_b` write `F=1−(1−β)y_b` and `k_b=1−b²`. Differentiating `πa²D'=(1−k_b y_b)²(F⁻²+δP₃)` and dividing by `1−k_b y_b` gives an upper bound `−2β(1−a²)/F³ + 8.75δ`. This is negative because `8.75δ₀<1.987<2(1−a²)`. The maximum stays at the capped center.

### Matching the masking projection

For cosine v and width a, let `T_a=√(v²+a²(1−v²))`, `u_a=(v/T_a)²`. Apply the same choice to view and light in the [height-correlated Smith model](https://jcgt.org/published/0003/02/03/). Its visibility factor for positive cosines is `1/[2(l T'(v)+v T'(l))]`. The grazing limit is evaluated in the integrated expression.

```text
Quadratic     T' = T_a [1−δ u_a(1−u_a)/6]
Cubic         T' = T_a [1−δ u_a(1−u_a)(9−5u_a)/64]
Narrow cubic  T' = T_a − δβ T_b u_b(1−u_b)(9−5u_b)/64
```

To derive these terms, integrate the positive projected slope `max(v+√(1−v²)p_x,0)` against normalized planar densities `f_j=(j−1)(1+p²/a²)^(−j)/(πa²)`. The GGX integral for `f₂` is `(v+T_a)/2`. With `L=a∂/∂a`, direct differentiation gives `f_{j+1}=(1−L/[2(j−1)])f_j`. The same identity holds under the integral. Hold δ and β fixed in this operation. Expanding in `1−y` gives

```text
f₂ P₂ = −f₂/3 + 5f₃/3 − 4f₄/3          = (L−L²)f₂/6
f₂ Q  = f₂/24 − f₃/3 + 13f₄/24 − f₅/4 = (−2L+L²+L³)f₂/192
```

Use `LT=T(1−u)`, `L²T=T(1−u²)`, `L³T=T(1−u)(1+3u²)`. For the narrow version apply only the correction at width b with weight δβ.

## Verification and cost

Integrate reflected light using `p=a tan t`, `y=sin²t`, `h=1/√(1+p²)`, `q=v+√(1−v²)p cos φ`, `l=2qh²−v`. For l positive integrate `2ql(D'/D)/(l T'(v)+v T'(l))` over `dy dφ/π` on half the azimuth by symmetry. Weight by `(1−qh)⁵` for B. Split the radial panels at both widths, the hard-cap kink, p=1 and both horizon tangencies. Gauss–Legendre order 24 versus 48 on every 53rd pair changed E and B by at most 4.68×10⁻⁸ on the measured run.

The tests independently integrate projected area with a Simpson rule and closed azimuthal mean. They also reweight 16,384 [spherical-cap visible-normal samples](https://doi.org/10.1111/cgf.14867) at each of five pairs. Across all five lobes the latter differed from the quadrature by at most 0.000033. These checks include the ordinary GGX and hard-clip controls.

For a shader, a fixed cubic adds one density polynomial and two directional corrections. Narrowing requires a second width, a reciprocal for F and two additional directional roots. Use f32 throughout and avoid cancellation in `sin²θ` via tangent components. The unrestricted peak exceeds binary16 range. Recheck masking, IBL compensation, temporal highlights, profile transitions, reference images and device costs before considering any renderer change. The [M5 readback](../metal/backend/README.md#r7-and-r11-fragment-readback) exercised the existing hard cap only.
