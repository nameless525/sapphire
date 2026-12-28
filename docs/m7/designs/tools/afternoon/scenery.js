// A painted visitor map. The illustration is fixed across histories and the
// route overlays know only the stage and the choices the visitor has seen.
function afternoonScenery(host, onChoose) {
  "use strict";

  // Compact drawing primitives in a 1200 by 960 sketchbook. Make textures in
  // batches, so even the little glints and individual leaves cost few nodes.
  const line = "#29484b", brown = "#764936", sun = "#fff4c7", shade = "#3e3d53";
  const path = (d, fill, stroke, w = 2) =>
    `<path d="${d}" fill="${fill}"${stroke ? ` stroke="${stroke}" stroke-width="${w}"` : ""}/>`;
  const pen = (d, stroke, w) => path(d, "none", stroke, w);
  const oval = (x, y, rx, ry, fill) =>
    `<ellipse cx="${x}" cy="${y}" rx="${rx}" ry="${ry}" fill="${fill}"/>`;
  const dot = (x, y, r, fill) => oval(x, y, r, r, fill);
  const group = (attrs, art) => `<g ${attrs}>${art}</g>`;
  const move = (x, y, art, s = 1, angle = 0) =>
    group(`transform="translate(${x} ${y}) rotate(${angle}) scale(${s})"`, art);
  const wash = (opacity, art) => group(`opacity="${opacity}"`, art);
  const flatEnds = art => group('stroke-linecap="butt"', art);
  const url = key => `url(#noon-${key})`;
  const symbol = (name, art) => group(`id="noon-${name}"`, art);
  const use = (name, x, y, scale = 1, angle = 0) =>
    `<use xlink:href="#noon-${name}" transform="translate(${x} ${y}) rotate(${angle}) scale(${scale})"/>`;
  const repeat = (count, draw) => Array.from({length: count}, (_, i) => draw(i)).join("");
  let seed = 7123;
  function rand(n) {
    seed = (seed * 16807) % 2147483647;
    return Math.floor(seed / 2147483647 * n);
  }
  function ramp(name, colors, x2 = 0, y2 = 1) {
    return `<linearGradient id="noon-${name}" x2="${x2}" y2="${y2}">` +
      colors.map((color, i) => `<stop offset="${i / (colors.length - 1)}" stop-color="${color}"/>`).join("") +
      "</linearGradient>";
  }

  function light() {
    return ramp("sky", ["#8acdd2", "#f9e6c2", "#ffefc0"]) +
      ramp("tide", ["#bce5cf", "#51c7bc", "#46b7a9", "#149c9c", "#248591"]) +
      ramp("stone", ["#caa98d", "#877471", "#547272"]) +
      ramp("sand", ["#ffe4ac", "#edc590", "#ffdd99"], 0.4) +
      ramp("roof", ["#ffac59", "#de6748", "#b53d35"], 0.15) +
      ramp("copper", ["#69c8b4", "#25848a", "#245567", "#193e51"], 1, 0.45) +
      ramp("glass", ["#e9ffc4", "#88e4d0", "#3199ac", "#195775"], 0.7) +
      ramp("brass", ["#ffef87", "#eba538", "#ae5326"], 0.2) +
      ramp("cloth", ["#fffce1", "#fff2c2", "#f2c993"], 0.85) +
      ramp("grass", ["#e3d875", "#91b659", "#499261"], 0.65) +
      `<radialGradient id="noon-glare">
        <stop stop-color="#fffacd" stop-opacity=".94"/>
        <stop offset="1" stop-color="#fff1a1" stop-opacity="0"/>
      </radialGradient>` +
      // A small tile of flecks breaks up the colour fields like laid paper.
      `<pattern id="noon-fibre" width="91" height="95" patternUnits="userSpaceOnUse">` +
        pen(repeat(360, () => `M${rand(91)} ${rand(95)}l${rand(3) + 1} -.7`), "#ffe4ad", 1.4) +
        pen(repeat(260, () => `M${rand(91)} ${rand(95)}l1.1 -1`), "#572833", 1.1) +
      "</pattern>";
  }

  function horizon() {
    const gull = path("M-23 -7Q-10 -10 0 -2Q10 -11 23 -8Q7 -6 1 4Q-9 -5 -23 -7", "#486e77");
    return path("M0 0H1200V135H0Z", url("sky")) +
      oval(476, 65, 222, 181, url("glare")) + dot(476, 63, 41, "#fffde2") +
      wash(.72, path("M93 34H229Q250 15 283 26Q328 28 342 31L434 34Z M588 60L638 57Q665 37 697 48Q728 47 758 59H870Z M589 69L845 67L912 71H611Z M365 78L476 74L526 77Z", "#fffce4")) +
      path("M0 0H207Q238 25 285 25L372 72L412 80L445 98L524 103L581 85L655 78L727 44L786 38L817 19L868 14L912 0H1200V122H0Z", "#a1c7b2") +
      path("M0 0H112L202 21L238 41L275 37L339 72L405 92L429 108L519 111L625 104L720 69L782 71L846 51L916 16L976 0H1200V121H0Z", "#77a8a1") +
      path("M0 0H68L156 34L253 58L282 81L351 93L398 117L604 118L713 95L819 72L880 42L989 27L1031 0H1200V123H0Z", "#508888") +
      pen("M153 33l67 19 38 2 15 10M307 65l65 23M817 72l55 -20 18 -1 51 -17M755 61l28 -9", "#a1c19a", 3) +
      move(555, 56, gull, .6, -9) + move(580, 39, gull, .4, 8) + move(537, 35, gull, .32);
  }

  function sea() {
    let water = path("M0 114H1200V960H0Z", url("tide")) +
      oval(480, 123, 186, 127, url("glare")) +
      pen("M205 114H870M464 124H601M638 137H796M525 142h39", sun, 3);
    // Patches of submerged rock and the reflected banks.
    water += wash(.34, path("M285 129L391 159L418 196L478 229L512 302L459 361L507 457L497 509L521 603L465 720L487 827L448 924L394 960H172Z M957 123L803 151L759 194L711 254L707 345L660 414L678 536L703 622L759 671L687 746L692 842L656 960H1047Z", "#266074")) +
      wash(.52, path("M379 416Q702 272 720 393Q741 446 570 478Q424 505 379 416M711 627Q605 735 504 766Q369 800 475 881Q650 930 755 793Q822 686 711 627", "#6cd3b3")) +
      wash(.38, path("M436 960Q483 898 607 911Q734 911 740 828Q847 773 831 912L809 960M592 710Q620 638 720 671Q765 702 695 713Q637 687 592 710", "#37aeb0"));
    for (const [paint, alpha, w] of [["#056b83", .24, 2], ["#beffdf", .54, 2], [sun, .75, 2.5]]) {
      water += wash(alpha, pen(repeat(135, () => {
        const y = 119 + rand(837), x = 300 + rand(605), len = 3 + rand(18 + Math.floor(y / 31));
        return `M${x} ${y}l${len} ${rand(4) - 2}`;
      }), paint, w));
    }
    water += wash(.88, pen(repeat(54, () => `M${406 + rand(98)} ${118 + rand(87)}h${5 + rand(47)}`), "#fffce3", 2.6));
    const glints = [[556, 233], [665, 307], [573, 415], [666, 431], [528, 721], [559, 730], [479, 813], [581, 870], [694, 901]];
    return water + glints.map(([x, y], i) =>
      move(x, y, group(`class="noon-flash noon-flash-${i % 3}"`, path("M0 -12Q1 0 12 0Q1 1 0 13Q-1 1 -11 0Q-1 -1 0 -12", "#fffde4")), i % 2 ? .5 : 1)
    ).join("");
  }

  function sailboat() {
    return wash(.48, path("M-49 4L48 3L37 15L23 14L32 22L8 19L11 26L-29 29L-20 19L-45 17Z", "#167488")) +
      pen("M-60 4h34M36 6h27M-20 24h43", "#d9ffde", 2) +
      pen("M-8 -2V-111M-51 -7L-8 -101L46 -10", brown, 2) +
      path("M-8 -111q16 -7 27 3l-15 1 -12 4Z", "#dd4642") +
      path("M-11 -94Q-21 -52 -12 -15L-49 -11Q-33 -41 -11 -94", "#fff5c8", brown, 1) +
      path("M-5 -104Q31 -64 41 -19L-5 -13Q-18 -55 -5 -104", url("cloth"), brown, 1) +
      path("M-10 -48L33 -52L39 -32L-8 -25Z", "#ef6e47") +
      pen("M-5 -95Q19 -51 21 -19M-4 -64L25 -67", "#f8cd83", 1.5) +
      path("M-52 -8Q0 -3 51 -11L35 5Q-9 11 -40 4Z", line, "#19384b") +
      pen("M-48 -6Q5 1 46 -8", "#feb95b", 4);
  }

  function distantTown() {
    const houses = (x, y, scale) => move(x, y, repeat(12, i => {
      const w = 8 + rand(14), h = 7 + rand(14);
      return move(16 * i, rand(9), path(`M0 0v-${h}h${w}v${h}`, i % 2 ? "#ffe3ab" : "#f4ac72") +
        path(`M-2 -${h}l4 -6h${w}l3 6Z`, "#cc704c") +
        pen("M5 -7v3m5 -3v3", "#617777", 2));
    }), scale);
    return path("M0 47Q222 42 347 111L363 130L404 150H0Z M715 141Q766 99 811 110Q880 49 973 64Q1172 21 1200 17V188Z", "#347976") +
      houses(163, 118, .94) + houses(241, 136, .71) + houses(834, 93, .92) + houses(755, 123, 1.04) +
      path("M886 83Q832 101 797 128L690 128L656 136L640 144L741 150L875 197Z", "#5a9381") +
      pen("M650 145H746M700 156H830M588 127H642", "#fff0bc", 2) +
      move(717, 137,
        oval(0, 0, 39, 7, "#647467") + oval(3, -3, 28, 7, "#a3b956") +
        path("M-13 -4L-8 -66H8L13 -4Q0 1 -13 -4", "#fff4cb", line) +
        path("M-11 -24L-10 -42H10L11 -24Z", "#e8563a") +
        path("M4 -66L8 -66L13 -4L4 -3Z", "#a76d57") +
        path("M-9 -66V-82H9V-66Z", "#ffd768", line, 3) +
        path("M-13 -81L0 -92L13 -81Z", "#da5e42", line) +
        pen("M-14 -65H14M-3 -4v-10M0 -90v-10", line, 3)
      ) +
      use("sailboat", 411, 150, .31) + use("sailboat", 596, 207, .67) +
      use("sailboat", 663, 177, .3);
  }

  function herringGull() {
    return path("M-48 -12Q-31 -26 -4 -6Q-2 -12 2 -12Q9 -11 7 -6Q32 -24 51 -7Q26 -10 6 6L10 16L-8 15L-6 5Q-22 -12 -48 -12", "#fffde4", "#467679", 1.6) +
      path("M-48 -12Q-36 -20 -25 -17L-31 -14L-23 -10Z M51 -7L30 -4L37 -8L31 -12Z", "#315467") +
      path("M4 -11L11 -10L4 -7Z", "#f7ab35") +
      pen("M-4 -3L1 5M12 -1L27 -8", "#b5d4bc", 2);
  }

  // The quay curves in and out between the terraces. Both crossings must
  // always read independently, even when viewed at phone scale.
  const west = [[-4, 89], [176, 113], [307, 150], [373, 192], [374, 203],
    [447, 230], [447, 302], [411, 352], [454, 389], [453, 467], [412, 503],
    [447, 544], [447, 625], [380, 658], [353, 708], [408, 761], [431, 815],
    [406, 881], [337, 944], [309, 991]];
  const east = [[1210, 119], [976, 134], [841, 155], [785, 187], [782, 225],
    [748, 248], [751, 325], [796, 347], [787, 386], [716, 420], [718, 483],
    [750, 516], [759, 566], [843, 607], [855, 635], [830, 679], [785, 711],
    [801, 775], [866, 815], [844, 855], [833, 900], [759, 980]];

  function quay(bank, side) {
    const shore = "M" + bank.join("L"), land = shore + "H" + bank[0][0] + "Z";
    let wall = "";
    for (let i = 1; i < bank.length; i++) {
      const [x, y] = bank[i - 1], [x1, y1] = bank[i];
      const dx = x1 - x, dy = y1 - y, blocks = Math.ceil(Math.hypot(dx, dy) / 26);
      const depth = dx * side < 0 ? 32 : 23;
      wall += path(`M${x} ${y}l${dx} ${dy}v${depth}l${-dx} ${-dy}Z`, url("stone")) +
        wash(.57, pen(repeat(blocks, j => `M${Math.round(x + j * dx / blocks)} ${Math.round(y + j * dy / blocks)}v12m${Math.round(dx / (blocks * 2))} ${Math.round(dy / (blocks * 2))}v12`) +
        `M${x} ${y + 13}l${dx} ${dy}`, shade, 1.6));
    }
    return wash(.34, move(8 * side, 38, path(land, "#184e64", "#184e64", 9))) +
      move(0, 25, path(land, "#355967", "#1a686c", 7)) + wall +
      move(0, 32, pen(shore, "#90d6bd", 2.7)) +
      path(land, url("sand"), "#886455", 3) +
      pen(shore, "#fff2bb", 8) +
      pen(shore, "#cd9e77", 5) +
      pen(shore, "#fde1a9", 3);
  }

  function paving() {
    const tiles = (fill, n) => path(repeat(n, i => {
      const x = i % 2 ? rand(390) : 857 + rand(368), y = rand(742) + 224;
      const w = rand(15) + 5;
      return `M${x} ${y}l${w} -2 5 4 -${w} 3Z`;
    }), fill);
    return path("M0 86L307 150L374 192L370 203L423 226Q313 209 316 274L210 317L0 376Z M1200 118L976 134L841 155L785 187L788 226L813 223Q863 195 883 226L1200 367Z", "#a2b959") +
      path("M0 681L86 691Q192 773 254 763Q321 786 363 742L403 767L426 815L401 878L333 937L305 980H0Z M1200 513Q1125 648 996 672L879 718L869 785L912 815L855 882L804 960H1200Z", url("grass")) +
      path("M0 740Q153 704 201 818Q258 881 346 836L395 885L302 960H0Z M1200 626Q1103 677 1004 686L941 776L1200 768Z", "#82a856") +
      pen("M271 269Q292 299 267 349Q221 425 280 489Q333 531 338 577Q361 628 276 702Q260 746 298 791Q343 832 244 867M291 606L89 675M787 516Q875 466 891 360L921 285M822 497Q890 611 989 609M972 620Q947 706 841 737", "#e9bb82", 53) +
      pen("M271 269Q292 299 267 349Q221 425 280 489Q333 531 338 577Q361 628 276 702Q260 746 298 791Q343 832 244 867M291 606L89 675M787 516Q875 466 891 360L921 285M822 497Q890 611 989 609M972 620Q947 706 841 737", "#ffdda1", 45) +
      wash(.52, tiles("#fff1ba", 227)) + wash(.36, tiles("#bb825f", 134)) +
      oval(287, 594, 128, 71, "#e2ad73") + oval(287, 594, 122, 67, "#f9d9a2") +
      oval(287, 594, 101, 55, "#fff0c3") + oval(287, 594, 98, 53, "#edba89") +
      oval(287, 594, 95, 51, "#f9d9a2") +
      wash(.63, pen(repeat(36, i => {
        const t = i * Math.PI / 18;
        const point = scale => `${Math.round(287 + 128 * scale * Math.sin(t))} ${Math.round(594 + 71 * scale * Math.cos(t))}`;
        return "M" + point(.79) + "L" + point(.98);
      }), "#ce8964", 1.6));
  }

  // Trees are built in tiers from shadow, middle leaves and sunlit tips.
  function leafCloud(x, y, rx, ry, color, count, size) {
    return move(x, y, path(repeat(count, () => {
      const a = rand(360) * Math.PI / 180, r = Math.sqrt(rand(101) / 100);
      const dx = Math.round(rx * r * Math.cos(a)), dy = Math.round(ry * r * Math.sin(a));
      const n = size + rand(size), d = rand(5) - 5;
      return `M${dx} ${dy}q2 -${n} ${n} ${d}q-2 ${n} -${n} ${-d}`;
    }), color));
  }

  function crown(colors) {
    const [dark, mid, light, tips] = colors;
    const lobes = path("M-36 0Q-47 -10 -36 -18Q-38 -31 -21 -30Q-9 -47 5 -37Q21 -42 25 -28Q37 -27 36 -16Q52 -3 38 7Q39 22 23 22Q15 35 -3 27Q-18 34 -27 22Q-46 19 -36 0", dark);
    return lobes + leafCloud(-2, 0, 39, 27, dark, 69, 7) +
      move(-5, -9, lobes.replace(dark, mid), .93) +
      leafCloud(-10, -8, 36, 27, mid, 55, 6) +
      leafCloud(-16, -20, 32, 19, light, 57, 7) +
      leafCloud(-23, -31, 22, 13, tips, 24, 5) +
      leafCloud(10, -1, 26, 26, light, 28, 3);
  }

  function tree() {
    return wash(.25, path("M-11 0L37 -5Q83 -12 77 -2Q112 0 98 10Q115 23 77 22Q38 23 43 12L-11 3Z", shade)) +
      path("M-13 3Q-1 -7 -5 -45L-26 -65L-3 -53L6 -91L6 -46L34 -69L7 -36Q3 -8 14 1Z", "#714635", line) +
      pen("M-6 -3Q0 -17 -2 -42L-16 -57", "#d89957", 4) +
      use("leaves", -27, -64, .93) + use("leaves", 28, -62, 1.11) +
      use("leaves", 4, -99, 1.09) + use("leaves", -18, -45, .66);
  }

  function cypress() {
    return wash(.28, oval(23, 2, 32, 6, shade)) +
      pen("M0 1V-55", brown, 7) +
      path("M1 -153Q15 -121 10 -105Q21 -82 17 -60Q29 -10 1 -12Q-30 -14 -16 -57Q-21 -71 -13 -89Q-11 -130 1 -153", "#155754") +
      path("M1 -153Q-17 -93 -10 -80Q-20 -57 -7 -33L-2 -72L4 -78L1 -89L6 -101Z", "#47885c") +
      pen("M-10 -77l-2 19M-7 -102l5 -31M-1 -37l4 -12", "#8cb558", 3);
  }

  function blossoms() {
    return wash(.27, oval(7, 3, 35, 10, shade)) +
      use("leaves", 0, -14, .72) + use("leaves", 26, -9, .38) +
      leafCloud(-2, -27, 24, 12, "#ed554a", 30, 5) +
      leafCloud(-7, -33, 23, 9, "#ffb565", 22, 4) +
      leafCloud(-9, -36, 19, 6, sun, 12, 3);
  }

  function reeds() {
    return path(repeat(30, () => {
      const x = rand(68) - 34, h = 20 + rand(42), lean = x + rand(20) - 10;
      return `M${x} ${rand(8)}Q${x} -12 ${lean} -${h}Q${x + 7} -12 ${x + 5} 3`;
    }), "#45804a") +
      pen("M-26 2l-11 -31M-18 2l-6 -50M-7 -3l-1 -58M4 -2l11 -38M9 2l18 -30M27 4l11 -16", "#aad055", 4) +
      pen("M-24 -48l-1 -11M-8 -61v-12M15 -40l2 -11M-37 -29l-4 -9", "#b8682d", 5) +
      pen("M-23 -52l-.7 -8M-8 -65v-8M15 -46l2 -6M-39 -32l-2 -6", sun, 2);
  }

  function resident(coat, face, hair, hat, bag = false) {
    return wash(.32, oval(9, 1, 16, 4, shade)) +
      pen("M-5 -14L-5 -1L-2 -1M4 -12L6 -2L10 -2", "#293340", 4.7) +
      path("M-8 -25Q0 -30 8 -24L11 -10Q3 -6 -10 -10Z", coat, line, 1.7) +
      path("M-8 -25Q-10 -19 -9 -12L-5 -12L-3 -23Z", "#ffde84") +
      pen("M-7 -22l-5 8M6 -22l6 6", coat, 5) +
      dot(-12, -14, 2.6, face) + dot(12, -16, 2.6, face) +
      oval(-1, -34, 10.5, 11.3, hair) + oval(2, -32, 9, 9, face) +
      path("M-10 -30Q-12 -46 -1 -46Q11 -46 10 -38Q5 -38 2 -41Q1 -36 -5 -35L-6 -29Z", hair) +
      dot(-.2, -32, 1.2, "#3e2929") + dot(8, -32, 1.3, "#3e2929") +
      pen("M4 -28q1 .8 2 0", "#83352d", 1.2) +
      (hat ?
        oval(0, -39, 15, 4.5, "#8f5333") +
        oval(-1, -40, 15, 5, hat) +
        path("M-11 -42L-8 -50Q-1 -54 7 -50L10 -41Q3 -37 -11 -42", hat, line, 1.2) +
        pen("M-10 -44Q-3 -40 9 -43", coat, 3) + pen("M-7 -49L1 -50", sun, 1.5) : "") +
      (bag ?
        pen("M8 -24L-5 -14", "#774129", 2.8) +
        path("M-11 -19L-3 -17L-4 -9L-13 -10Z", "#994627", line, 1.4) +
        pen("M-10 -17l5 1", "#ffcb5e", 2.4) : "");
  }

  function visitor() {
    const body = resident("#e8472f", "#f9b478", "#4b2b31", "#ffc747", true);
    return oval(0, 0, 30, 13, "#344348") + oval(0, -2, 29, 12, "#fffced") +
      oval(0, -2, 22, 7.8, "#eea43b") +
      path("M-9 1L-12 -13L-14 -28Q-37 -48 -16 -57Q-12 -76 9 -70Q19 -68 20 -59Q34 -52 19 -41L17 -26L21 -18L14 -13V-1Z", "#fffcdb", "#fffcdb", 5) +
      path("M-6 -35Q-21 -28 -34 -38L-29 -29L-36 -27Q-23 -20 -4 -30Z", "#f45533", "#fffce5", 3) +
      move(0, 0, body, 1.36) + pen("M-10 -33Q0 -29 10 -33", "#f8f1af", 4) +
      pen("M-10 -62Q-20 -81 -26 -71L-21 -65Z", "#c74434", 4);
  }

  function crate() {
    return wash(.3, oval(9, 0, 23, 5, shade)) +
      path("M-17 -22L12 -26L19 -20V0L-10 4L-17 -3Z", "#ad633f", brown) +
      path("M-17 -22L12 -26L19 -20L-11 -15Z", "#f5bc67", brown, 1.4) +
      path("M-11 -15L19 -20V0L-10 4Z", "#d48a43", brown, 1.4) +
      pen("M-8 -12L16 -1M-7 1L15 -17M-9 -13L14 -16", "#efb465", 3);
  }

  function barrel() {
    return wash(.24, oval(6, 1, 17, 4, shade)) +
      path("M-13 -32Q-19 -14 -12 -1Q2 6 12 -1Q19 -16 13 -32Z", "#ae5d39", line) +
      pen("M-9 -28Q-13 -14 -8 -4M-3 -26L-4 -3", "#e69a48", 3) +
      pen("M-14 -23Q0 -18 14 -23M-14 -9Q0 -4 14 -9", line, 3.5) +
      oval(0, -32, 14, 5, "#e7a65d") + oval(1, -32, 11, 3, brown);
  }

  function lamp() {
    return wash(.3, oval(19, 0, 26, 4, shade)) +
      path("M-7 0V-8L-4 -15L-3 -66H3L4 -15L7 -8V0Z", line) +
      path("M-6 -61L-11 -84L0 -95L11 -84L6 -61Z", "#ffe585", line, 3) +
      path("M-13 -83L0 -98L13 -83Z", line) +
      pen("M0 -83V-62M-9 -61H9M0 -97V-101", line, 3) + dot(0, -101, 3, "#f7c251") +
      pen("M-6 -81L-4 -68M-3 -47V-28", sun, 1.5);
  }

  function fish(main, back) {
    return path("M-25 0L-4 -14L14 -5L26 -14L23 -1L27 10L13 6L-2 14Z", main, brown, 1.5) +
      path("M-24 0L-4 -14L-1 -2L14 -5L-2 13Z", back) +
      path("M-11 0L0 -3L-4 6Z M14 -4L25 -13L22 -3Z", sun) +
      dot(-15, -3, 2.3, line);
  }

  function crossing() {
    // Sail loft deliveries use the narrow, roped timber deck.
    const rope = "M-4 -22" + "q31 20 62 0".repeat(6);
    return move(409, 283,
      wash(.42, path("M38 39H342V69H26Z", "#134d68")) +
      repeat(2, i => move(i ? 289 : 83, 9,
        oval(0, 52, 29, 5, "#196074") +
        pen("M-11 -4V52M11 -4V52M-13 34L12 -5M14 34L-9 -5", "#573839", 9) +
        pen("M-14 -4V47M15 34L-11 -4M9 0V47", "#bf743d", 3) +
        pen("M-24 52H-7M3 52H19M-7 60H21", "#7fdbca", 2)
      )) +
      flatEnds(pen("M-4 -2H371", "#582e29", 34) + pen("M0 0H371", "#945439", 38)) +
      repeat(31, i => move(i * 12, 0,
        path("M0 -18L11 -17V12L0 13Z", ["#ca7f43", "#edad5a", "#de9140"][i % 3]) +
        pen("M1 -18V11", "#ffd078", 1.7) + dot(6, 9, 1.25, brown)
      )) +
      repeat(2, side => move(0, side ? 12 : -13,
        repeat(7, i => move(62 * i - 4, 0,
          pen("M0 -26V3", brown, 7) +
          pen("M-2 -26V-2", "#da914f", 2) + oval(0, -26, 4, 2, sun)
        )) + pen(rope, line, 4.5) + pen(rope, "#f5ba6b", 1.9)
      )), 1, -4);
  }

  const arch = "M409 560Q591 442 792 514";
  function bridge() {
    const underside = "M467 661C475 556 638 499 677 605L723 637C711 493 461 508 467 661";
    const outer = "M413 593Q592 475 779 544L796 606L723 634C715 506 486 544 477 665L420 670Z";
    const course = "M409 585Q592 466 792 539";
    const voussoirs = repeat(19, i => {
      const t = i * Math.PI / 18;
      const points = r => `${Math.round(601 - r * Math.cos(t))} ${Math.round(646 + 17 * Math.cos(t) - .7 * r * Math.sin(t))}`;
      return "M" + points(123) + "L" + points(150);
    });
    const peak = (x, y) => move(x, y,
      path("M-13 6V-29H13V6L8 13H-7Z", "#947065", brown) +
      path("M-10 -24H4V11H-9Z", "#ebba80") +
      path("M-15 -24L-8 -33H14L7 -24Z", sun, "#ae7856", 1.8)
    );
    const steps = repeat(21, i => {
      const t = i / 20, x = Math.round(409 + 367 * t + 16 * t * t);
      const y = Math.round(560 - 236 * t + 190 * t * t);
      return `M${x} ${y - 32}l-3 61`;
    });
    return wash(.5, path("M446 551Q583 483 757 532L778 622L733 672L707 684L704 670Q631 567 532 624L498 659L526 690L413 708Z", "#1b5b70")) +
      wash(.43, path("M458 658L515 646L494 665L519 669L478 682L506 690L438 694Z M665 602L735 614L796 604L777 635L800 641L765 649L749 669L716 669L729 656L700 655L717 641L674 631Z", "#175363")) +
      pen("M441 696l61 -3m204 -26h49m-55 15h25M727 650l30 -2M475 680l19 -3M769 631h31", "#87d8c1", 3) +
      path(underside, "#4a4b56", line) +
      pen("M654 562L682 576M668 577L703 592M676 590L709 608", "#313c4c", 2) +
      path(outer, "#c98561", brown, 2.5) +
      pen("M417 606L481 583M417 626L464 610M419 648L459 639M430 603V620M445 642V667M729 566L785 558M735 587L788 576M742 610L793 593M769 561V580M754 608V620", "#ad6b50", 2.2) +
      flatEnds(pen("M478 660C486 547 714 507 725 629", "#e3aa74", 28)) +
      pen(voussoirs, "#a16954", 2.6) +
      pen("M477 663C486 544 715 506 725 632", "#ffe8a5", 4) +
      path("M573 534L605 530L601 566L584 569Z", "#ffe7a0", "#b3795b") +
      path("M415 655L482 647V665L417 675Z M718 617L795 591V608L719 638Z", "#8b6654", "#6a514a") +
      pen("M416 656L480 648M720 618L793 592", "#df9e68", 4) +
      pen("M425 676L484 666M727 638L795 610", "#a7e3cb", 3) +
      flatEnds(move(0, -4, pen(arch, "#9b6358", 74) + pen(arch, "#fbd698", 68))) +
      pen(steps, "#d79964", 1.7) +
      move(0, -39, pen(arch, brown, 11) + pen(arch, sun, 7)) +
      wash(.57, pen("M432 563L487 532M577 501L599 497M654 502H711", sun, 4)) +
      peak(410, 525) + peak(792, 479) +
      use("lamp", 411, 500, .89) + use("lamp", 791, 454, .89) +
      use("mint", 531, 499, .84) + use("plum", 555, 491, .73) + use("rust", 704, 484, .9) +
      pen(course, "#9f6656", 17) + pen(course, "#e2a575", 12) +
      move(0, -4, pen(course, sun, 6)) +
      peak(409, 596) + peak(792, 548) +
      use("flowers", 432, 613, .86) + use("flowers", 753, 574, .73) +
      use("leaves", 469, 604, .48) + use("leaves", 733, 580, .36) +
      use("leaves", 447, 625, .31) + use("leaves", 741, 588, .25);
  }

  function windowArch() {
    return path("M-11 0V-25A11 11 0 0 1 11 -25V0Z", "#224951", "#f8cf8f", 4) +
      pen("M-10 -20H10M0 -34V-1", "#c4874d", 2.6) +
      path("M-8 -6V-18H-2Z M3 -31L8 -27L3 -21Z", "#89c3ab") +
      pen("M-14 1H15", brown, 4);
  }

  function observatory() {
    return move(174, 255,
      wash(.28, path("M-100 -5L106 -40L203 -6L193 9L235 22L61 45L-102 14Z", shade)) +
      oval(0, -1, 115, 33, "#886860") + oval(0, -7, 114, 33, "#ffde9d") +
      path("M-95 -9V-104H95V-9Q12 43 -95 -9Z", "#f3b773", brown, 3) +
      path("M-90 -69Q-29 -47 4 -48L10 13Q-59 13 -90 -9Z", "#ffe5ae") +
      path("M38 -70L93 -82V-9Q76 3 39 10Z", "#b56850") +
      pen("M-96 -15Q-14 30 96 -15", "#864f3d", 6) +
      pen("M-92 -20Q-14 24 94 -19", "#fed07b", 4) +
      use("window", -70, -17, .8) + use("window", -39, -10, .93) + use("window", -4, -7) +
      path("M26 10V-32Q42 -59 60 -38V4Z", line, "#fff2c4", 4) +
      pen("M34 4V-30M42 4V-34M50 4V-36", "#9c6246", 3) +
      path("M21 8L71 1L100 21L43 33Z", "#bb7b5f", brown) +
      pen("M24 7L70 1M30 13L78 6M36 20L85 11M42 26L92 16M49 32L99 21", "#ffdc98", 4) +
      path("M-101 -84C-113 -202 99 -236 102 -86Q7 -22 -101 -84Z", url("copper"), line, 3) +
      path("M-96 -99Q-77 -180 5 -185Q-41 -154 -47 -82L-78 -88Z", "#66baa6") +
      pen("M-76 -77Q-74 -159 0 -185Q75 -150 71 -74M-42 -67Q-48 -125 0 -185Q31 -131 30 -64M-13 -61Q-19 -130 0 -185", "#174b58", 5) +
      pen("M-78 -77Q-75 -158 0 -186Q76 -150 73 -75M-44 -68Q-50 -125 0 -185Q32 -131 32 -64M-15 -62Q-21 -130 0 -186", "#e9c068", 2.3) +
      pen("M-101 -87Q-5 -37 102 -87", line, 13) +
      pen("M-104 -91Q-5 -41 102 -91", "#f5c95b", 6) +
      pen("M-101 -70Q-5 -22 100 -70", "#894a32", 8) +
      pen("M-107 -72Q-5 -25 106 -72", "#ffdb74", 4) +
      pen("M-1 -183V-218", brown, 4) + dot(-1, -206, 7, "#ffc954") +
      path("M-16 -183Q-9 -206 12 -185L17 -180Z", url("brass"), brown) +
      move(37, -115,
        oval(2, 2, 32, 24, line) +
        path("M-20 -12L103 -22V22L-20 11Z", url("brass"), line, 3) +
        pen("M-9 -6L99 -14", sun, 4) +
        pen("M13 -14V14M19 -15V15M62 -18V18M78 -19V19", brown, 4) +
        pen("M-12 -13V13M25 -14V14M67 -16V16", "#ffdd6a", 3) +
        oval(105, 0, 19, 27, line) + oval(105, 0, 16, 24, "#f9b348") +
        oval(108, 0, 13, 20, line) + oval(110, 0, 11, 17, "#297991") +
        path("M102 -5Q109 -23 118 -10L106 4Z", "#9ce0cb") + dot(106, -8, 3.7, sun),
        1, -35
      ) +
      path("M-57 -130L-51 -116L-37 -114L-49 -108L-55 -95L-59 -106L-72 -113L-59 -116Z", "#ffe98b") +
      dot(-65, -133, 3, sun) + dot(-34, -96, 2.6, sun) +
      use("flowers", -75, 9, .92) + use("flowers", 98, 1, .64)
    );
  }

  // Terracotta pantiles curling down over the eaves. The long edge of a
  // roof is the x axis here, before turning each house into its street.
  function roof(w, h, lean) {
    const vertices = `M${lean} -${h}h${w}l${-lean} ${h}H0Z`;
    const tiles = Math.ceil(w / 12), rows = Math.floor(h / 14);
    const ribs = repeat(tiles - 1, i => `M${Math.round(w * (i + 1) / tiles)} -1l${lean} ${-h + 1}`);
    return path(vertices, url("roof"), brown, 3) +
      wash(.52, pen(ribs, "#8a342d", 3.2) + move(2, 0, pen(ribs, "#ffac60", 2))) +
      wash(.59, pen(repeat(rows, i => `M${Math.round(lean * i / rows)} ${Math.round(-h * i / rows)}h${w}`), "#a83e30", 1.5)) +
      pen(`M${lean} -${h}h${w}`, brown, 8) +
      pen(`M${lean} -${h + 2}h${w}`, "#ffbb69", 4.5) +
      pen(`M-3 -1H${w + 3}`, "#753f36", 8);
  }

  function cottage() {
    return wash(.25, path("M0 1L-26 -13H94L157 6L129 14Z", shade)) +
      path("M0 2L-33 -19V-84L-10 -127L34 -78H102V2Z", "#d18a61", brown) +
      path("M0 -73H102V0H0Z", "#f6c882", brown) +
      pen("M0 -61H102", "#d19251", 17) +
      use("window", 23, -17) + use("window", 77, -17) +
      move(-7, -69, roof(118, 59, -16)) +
      pen("M-23 -125L-38 -81", brown, 6) +
      use("flowers", 2, 3, .68);
  }

  function loft() {
    return move(1024, 270,
      wash(.29, path("M-141 -10L-75 -72H100L193 -2L114 47L-59 33Z", shade)) +
      path("M-137 -28V-140L-66 -198L11 -121V5Z", "#f4bb77", brown, 3) +
      path("M-58 6V-126H129V-12L42 13Z", "#fff0b8", brown, 3) +
      path("M-55 -114H131V-84L-54 -73Z", "#e3a969") +
      path("M-147 -136L-103 -205L-81 -201L-133 -124Z", "#ae493d", brown, 3) +
      pen("M-59 -2V-119M-3 5V-119M68 6V-119M124 -10V-119M-58 -46L129 -49", "#84402e", 7) +
      use("window", -30, -51, .87) + use("window", 32, -51, .96) + use("window", 100, -54, .85) +
      path("M5 8V-28L33 -44L61 -30V7Z", line, brown, 4) +
      pen("M11 -24L11 7M50 -25V7M59 -23V6", "#946145", 4) +
      path("M-48 -37H-12V-3H-48Z M80 -39H117V-10H80Z", "#287b77", brown) +
      pen("M-45 -8L-16 -31M87 -14L113 -33", "#68ad87", 4) +
      move(-69, -115, roof(214, 88, -44)) +
      pen("M-148 -125L-112 -203M-104 -195L-69 -122", "#ffe1a1", 4) +
      move(10, -111, path("M-26 0V-32L0 -63L30 -33V0Z", "#ffdb93", brown, 3) +
        pen("M-36 -26L0 -64L38 -25", "#a03d36", 9) +
        pen("M-35 -29L0 -67L38 -29", "#ffae56", 4) +
        dot(1, -27, 15, line) + dot(1, -27, 10, "#569997") +
        pen("M-9 -27H11M1 -37V-17", sun, 2)
      ) +
      pen("M26 -201V-246", line, 3) +
      use("coral-fish", 27, -238, 1.17) +
      use("barrel", 119, 3) + use("crate", 89, 9) +
      use("leaves", -137, -16, .81) +
      // The loft's outdoor rig, with a loose panel of canvas hoisted up.
      pen("M-134 9L-138 -207M-163 -170L-31 -165M-157 -173L-138 -204L-34 -166", brown, 4) +
      pen("M-138 9L-142 -209M-159 -172L-33 -167", "#edab54", 2) +
      path("M-138 -204Q-112 -215 -92 -203L-112 -199L-104 -193L-138 -192Z", "#e44935", brown) +
      path("M-132 -165Q-77 -128 -31 -36Q-80 -23 -129 -34Q-148 -91 -132 -165", url("cloth"), "#965d3b", 2.6) +
      path("M-137 -70Q-102 -62 -52 -73L-41 -56Q-102 -43 -134 -53Z", "#e96443") +
      pen("M-131 -155Q-112 -127 -104 -33M-131 -158Q-89 -100 -73 -31", "#d69b6e", 2.2) +
      pen("M-125 -126L-115 -109L-130 -98Z", "#cf8f67", 2) +
      use("crate", -139, 20, 1.13) + use("plum", -54, 19, 1.01)
    );
  }

  function glasshouse() {
    const meridians = repeat(7, i => `M0 -219Q${(i - 3) * 36} -196 ${(i - 3) * 41} ${-86 - (i - 3) ** 2 * 4}`);
    const panels = repeat(9, i => {
      const x = (i - 4) * 30, y = -80 - (i - 4) ** 2 * 2.25;
      return `M${x} ${y}v68`;
    });
    return move(1021, 565,
      wash(.3, oval(44, -12, 176, 61, shade)) +
      oval(0, -19, 149, 54, "#955c4c") + oval(0, -27, 149, 54, "#ffde9e") +
      path("M-135 -52V-123H135V-52Q132 32 0 18Q-124 21 -135 -52Z", "#cc8959", line, 3) +
      path("M-129 -121V-55Q-7 31 129 -56V-121Z", url("glass"), line, 3) +
      pen(panels, line, 6) + move(-2, 0, pen(panels, "#f9d380", 2.5)) +
      pen("M-124 -95Q-7 -26 126 -95M-127 -59Q-8 24 127 -59", line, 5) +
      pen("M-124 -97Q-7 -28 126 -97M-127 -61Q-8 22 127 -61", "#ffe598", 2) +
      path("M-137 -120C-136 -257 136 -251 137 -120Q0 -35 -137 -120Z", url("glass"), line, 4) +
      wash(.75, path("M-119 -143Q-99 -195 -42 -207L-83 -137L-100 -128Z M-24 -182L-64 -114L-35 -101L1 -167Z M33 -149L10 -112L28 -115L49 -157Z", "#fffac5")) +
      pen(meridians, "#195761", 7) + move(-2, -1, pen(meridians, "#f3c771", 3)) +
      pen("M-119 -171Q-20 -124 119 -171M-137 -122Q-8 -31 137 -122", line, 7) +
      pen("M-119 -173Q-20 -126 119 -173M-137 -124Q-8 -33 137 -124", "#ffd477", 3) +
      pen("M0 -245V-216", line, 4) + dot(0, -245, 7, "#ffbf43") +
      path("M-27 -215L0 -239L27 -215Q-2 -205 -27 -215", url("brass"), brown, 3) +
      path("M-80 10V-55Q-46 -96 -15 -43V22Z", "#efd98c", line, 4) +
      path("M-72 9V-46Q-47 -85 -23 -39V17Z", "#174856", line) +
      pen("M-47 -58V12M-71 -33L-21 -25", "#388183", 3) +
      path("M-87 5L-9 18L-39 48L-123 30Z", "#a56e4d", brown, 2.5) +
      pen("M-88 5L-13 17M-99 13L-22 26M-110 21L-31 36M-122 29L-40 45", "#ffe49f", 5) +
      use("flowers", 86, 9, 1.18) + use("flowers", 123, -17, .72) +
      use("rust", 31, 31, .95) + use("barrel", 58, 22, .71) +
      // A giant lens sign on a gilded bracket.
      pen("M30 -80V-51L75 -64V-36", brown, 5) +
      dot(72, -32, 22, line) + dot(72, -32, 19, "#fabe46") +
      dot(72, -32, 15, "#1686a0") + dot(69, -35, 11, "#85e0cf") +
      pen("M62 -34Q65 -43 74 -43", "#ffffe4", 4) +
      path("M-76 -193Q-74 -173 -55 -170Q-72 -169 -76 -149Q-77 -167 -96 -170Q-77 -172 -76 -193", "white")
    );
  }

  function canopy(stripe, dark) {
    const slope = i => i * 18;
    return path("M-99 -47L-80 -90H82L99 -47Z", dark, brown, 3) +
      path("M-99 -47L-81 -90L-61 -47Z", "#ac4d3b", brown, 2) +
      repeat(9, i => move(slope(i) - 81, 0,
        path("M0 -90Q0 -66 18 -47H36Q18 -66 18 -90Z", i % 2 ? url("cloth") : stripe) +
        path("M18 -47H36V-38Q27 -27 18 -38Z", i % 2 ? "#ffcb88" : dark, brown, 1.2) +
        pen("M2 -88Q8 -63 19 -50", i % 2 ? sun : "#ffb363", 2)
      )) +
      pen("M-81 -91H82", brown, 5) + pen("M-80 -93H82", "#ffdc8d", 2);
  }

  function stall(ochre) {
    let goods;
    if (ochre) {
      // A droplet sign and a shelf of sample glazes. The receipt alone
      // records whether the last packet of ochre was sold.
      goods = repeat(5, i => move(-43 + i * 26, -16,
        path("M-11 -10L-6 -13V-21H6V-13L11 -10V-2L8 2H-8L-11 -2Z",
          ["#ad5534", "#218a8c", "#e79914", "#bf4b4b", "#438b75"][i], brown, 1.5) +
        oval(0, -21, 8, 3, brown) + oval(0, -21, 5, 1.4, "#432f2d") +
        pen("M-7 -8v4M-3 -17v4M-7 -2H6", "#ffe2a2", 2)
      ));
    } else {
      goods = move(-30, -10, path("M-22 -9Q0 -29 22 -9Q0 10 -22 -9", "#e7a551", line, 2.6) +
        oval(0, -9, 11, 4, line) + pen("M-8 -8H7", sun, 3), 1, -17) +
        oval(13, -20, 18, 10, "#204650") + oval(13, -24, 17, 9, "#6ab197") +
        pen("M3 -24L15 -29", sun, 3) +
        pen("M43 -12L70 -34", line, 3) + pen("M42 -12L53 -20", brown, 9) + pen("M42 -15L51 -22", "#e58f44", 4);
    }
    return wash(.29, path("M-94 -5L-77 -47L111 -31L150 4L119 24L-62 22Z", shade)) +
      path("M-88 -51H84V-5H-88Z", "#5f4441", brown) +
      pen("M-81 -88V0M79 -85V2", "#703732", 8) +
      pen("M-84 -85V2M76 -82V2", "#df8a44", 3) +
      use(ochre ? "mint" : "rust", -8, -1, 1.17) +
      use(ochre ? "gold-canopy" : "jade-canopy", 0, -16) +
      path("M-79 -31L-55 -18L-56 9L-77 0Z", "#8a4c35", brown) +
      path("M-56 -18H84V9H-56Z", "#c77439", brown) +
      path("M-79 -31H62L84 -18H-56Z", "#ffd281", brown) +
      pen("M-50 -10H81M-50 0H81", "#995634", 2.4) +
      pen("M-43 -15V11M72 -16V11", "#87432e", 6) +
      goods +
      path("M-12 -15H25L22 14L5 24L-10 15Z", ochre ? "#df6135" : "#238173", sun, 2) +
      (ochre ?
        path("M5 -10Q-11 11 5 13Q20 11 5 -10", "#ffd24f") :
        pen("M-3 -7L14 9M-3 9L14 -7", "#ffdd81", 5));
  }

  function square() {
    // Paper fish for the procession hang from a sagging blue cord.
    const kites = repeat(6, i => {
      const t = i / 5;
      const x = 182 + Math.round(204 * t);
      const y = 437 + Math.round(34 * t + 132 * t * (1 - t));
      return pen(`M${x} ${y}v14`, line, 1.6) +
        use(["coral-fish", "gold-fish", "jade-fish"][i % 3], x, y + 19, .72, -14 + (i * 23) % 32);
    });
    return pen("M156 525L155 406M413 524L414 442", brown, 6) +
      pen("M153 525L152 405M411 550L412 442", "#fcb449", 2) +
      dot(155, 406, 6, "#ffd15e") + dot(414, 442, 6, "#ffd15e") +
      pen("M155 411Q292 532 414 447", line, 2.3) + kites +
      use("mint", 221, 567, .95) + use("gold", 271, 564, 1.06) +
      move(250, 572,
        wash(.29, oval(22, 14, 75, 13, shade)) +
        pen("M-53 -19V14M45 -17V17", brown, 8) +
        path("M-60 -26H54L65 -5V3H-50L-60 -12Z", "#ad6035", brown) +
        path("M-60 -26H54L65 -5H-50Z", "#ffdc8d", brown) +
        path("M-39 -21H-13L-9 -9H-31Z", "#ed7048") +
        path("M-17 -22H3L9 -10H-10Z", "#fff9dd") +
        use("jade-fish", 30, -17, .74, 6)
      ) +
      use("plum", 214, 599, .81) +
      use("crate", 176, 576, .87) + use("gold-fish", 174, 545, .82, -22) +
      use("leaves", 425, 466, .47) + use("lamp", 383, 465, .74);
  }

  function kiln() {
    return move(74, 632,
      wash(.29, oval(20, 3, 119, 33, shade)) +
      // Brick chimney, curved oven and a shelf of painted ferry tiles.
      path("M-40 -84L-29 -171H8L20 -84Z", "#b44a30", brown, 3) +
      path("M-27 -169H-11L-4 -81H-37Z", "#e67942") +
      pen("M-31 -173H13M-36 -161H16", brown, 8) +
      pen("M-29 -148H11M-29 -136H12M-17 -149V-137M-4 -158V-149", "#f2a55f", 3) +
      oval(0, 0, 87, 30, "#9e5642") + oval(0, -8, 87, 29, "#ffd587") +
      path("M-74 -8C-98 -183 77 -175 79 -14Q43 25 -74 -8Z", url("roof"), brown, 3) +
      pen("M-70 -65Q6 -38 72 -65M-71 -39Q6 -13 75 -39M-54 -92Q6 -67 60 -92M-30 -111Q3 -100 35 -111M-31 -82V-58M29 -82V-58M-49 -56V-33M-9 -55V-30M44 -59V-35M11 -105V-82", "#f7a860", 3) +
      path("M-43 4V-29C-43 -83 38 -79 39 -24V5Z", "#673838", "#fac879", 13) +
      path("M-31 5V-22Q-8 -75 24 -28V5Z", "#452939") +
      path("M-24 2Q-34 -15 -17 -27Q-16 -17 -12 -16Q-5 -24 -6 -40Q11 -31 9 -15Q13 -19 15 -24Q31 -6 17 2Z", "#f97327") +
      path("M-11 3Q-4 -6 -4 -18Q6 -9 9 2Z", "#ffe46c") +
      pen("M-38 9L30 8", "#ffbe67", 5) +
      use("barrel", -59, 14, .91) +
      pen("M33 33H99M37 29V40M94 30V43", brown, 6) +
      repeat(2, i => move(48 + i * 33, 15,
        path("M-14 -16H15V15H-14Z", "#fff2c0", brown) +
        path("M-11 -2L0 -13V-2Z M2 -12L11 -2H2Z", i ? "#ed6644" : "#408787") +
        path("M-12 2H11L6 8H-6Z", line) +
        pen("M-10 11H10", "#43a2a2", 3)
      )) +
      use("rust", 94, -6, .89)
    );
  }

  function dinghy() {
    return wash(.55, oval(1, 7, 90, 25, "#1c6071")) +
      pen("M-96 -6L-69 1M-32 31L-4 32M58 20L92 16", "#a4f1d7", 3.5) +
      path("M-88 -16Q-16 -60 87 -10Q66 36 -65 18Z", "#bd4536", line, 4) +
      path("M-88 -16Q-9 -67 87 -10Q2 15 -74 2Z", "#f9bb73", brown, 3) +
      path("M-71 -14Q-6 -55 71 -11Q1 8 -64 -6Z", "#7a3f35") +
      pen("M-56 -13L42 -18M-50 -19L56 -13", "#ab613e", 3) +
      pen("M-40 -25L-35 -6M2 -32L7 -5M36 -23L41 -8", "#df8240", 12) +
      pen("M-42 -26L-37 -6M0 -33L5 -5M34 -23L39 -8", "#ffd58d", 4) +
      pen("M-71 6Q3 17 78 -2", "#ffd477", 4) +
      pen("M-55 -41L39 35", line, 6) + pen("M-55 -42L39 34", "#f9bb58", 3) +
      path("M31 30L41 24L66 39L53 48Z", "#ffd86f", brown, 2);
  }

  function skiff() {
    return move(575, 385,
      wash(.59, oval(4, 8, 74, 18, "#197080")) +
      pen("M-95 4h24M-59 21h31M43 29h24M67 1h15", "#d1f6ce", 2.4) +
      path("M-75 -15Q-5 -47 73 -12L51 14Q-1 23 -53 11Z", "#fff2bf", line, 3) +
      path("M-75 -15Q-5 -47 73 -12Q0 8 -75 -15Z", "#a14d30", line, 2.4) +
      pen("M-53 -14L27 -23M-43 -11L49 -16", "#d8874a", 3) +
      use("mint", 12, -3, .9) +
      pen("M-71 -11Q0 9 69 -11", "#1b6174", 7) +
      pen("M-70 -14Q0 5 70 -14", "#ffcb69", 3) +
      pen("M5 -24L-39 31", line, 6) + pen("M5 -24L-39 31", "#fcb359", 3) +
      path("M-24 14L-44 28L-36 35L-21 17Z", "#feb558", brown, 1.8) +
      path("M-51 -13Q-50 -44 -30 -45L-10 -43Q-29 -41 -26 -9Z", "#f69940", brown, 1.7) +
      path("M-26 -9Q-25 -62 -4 -39L2 -13Z", "#6e4336", brown) +
      pen("M-40 -14Q-36 -38 -24 -43", "#ffe7af", 6), .91, -13
    );
  }

  function dock() {
    return use("reeds", 802, 705, .74) + use("reeds", 798, 742) +
      move(667, 766,
        wash(.48, path("M-13 -12L176 -8V53H-12Z", "#154957")) +
        flatEnds(pen("M-8 -1H166", brown, 63)) +
        repeat(12, i => move(14 * i - 7, 0,
          path("M0 -34L12 -32V27L0 28Z", ["#eeac5e", "#c97440", "#d58c46"][i % 3], brown, 1.2) +
          pen("M1 -31V25M5 -17V0", "#ffcb75", 1.5) +
          dot(6, -27, 1.8, brown) + dot(6, 23, 1.8, brown)
        )) +
        [[0, -26], [60, -26], [151, -26], [0, 26], [60, 26], [151, 26]].map(([x, y]) => move(x, y,
          pen("M0 -19V12", "#7b4533", 12) + pen("M-3 -16V10", "#d68146", 3) +
          pen("M-5 -9H5M-6 -5H6", "#f3c475", 2.5) +
          oval(0, -19, 7, 3, "#ffd885")
        )).join("") +
        use("barrel", 109, 6, 1.06), 1, -9
      ) +
      pen("M650 769Q680 832 726 821", brown, 3) +
      use("dinghy", 721, 843, 1.13, -12) +
      use("reeds", 852, 866, 1.16) + use("reeds", 813, 892, .72) +
      use("reeds", 799, 926, 1.18) +
      use("reeds", 741, 961, .83) + use("reeds", 872, 813, .78);
  }

  function lilyBed(x, y, s) {
    return move(x, y, repeat(11, i => move(rand(120) - 62, rand(52) - 29,
      oval(1, 3, 15, 6, "#136963") + oval(0, 0, 16, 6.3, "#9dc359") +
      path("M0 0L16 -2V4Z", "#26847d") +
      (i % 5 ? "" :
        path("M0 0Q-10 0 -11 -10L-5 -6L0 -15L6 -6L12 -10Q9 0 0 0", "#ffaf94") +
        dot(-1, -6, 3, "#fff6ba"))
    )), s);
  }

  function willow() {
    // The strands bend out from the crown, dip and turn in the same breeze.
    function veil(x, y, height, color, light) {
      let stems = "", leaves = "";
      for (let i = 0; i < 9; i++) {
        const start = 9 * i - 36, lean = Math.round(start / 2) + rand(11) - 7;
        const h = height - rand(27) - Math.floor(Math.abs(start) * .48);
        const at = t => Math.round(start + lean * t - Math.sin(Math.PI * t) * 9);
        stems += `M${start} 0q${lean / 2 - 17} ${Math.floor(h / 2)} ${lean} ${h}`;
        for (let j = 1; j < 9; j++) {
          const t = j / 9;
          leaves += `M${at(t)} ${Math.round(h * t)}q-8 3 -7 15q6 -4 7 -15m1 0q8 2 9 13q-5 -2 -9 -13`;
        }
      }
      return move(x, y, pen(stems, color, 4) + path(leaves, color) +
        wash(.74, move(-3, -4, path(leaves, light))));
    }
    return move(88, 866,
      wash(.28, oval(68, 11, 144, 28, shade)) +
      veil(80, -127, 90, "#245e4c", "#438449") +
      path("M-64 20Q-16 -6 -20 -78L-72 -128Q-49 -126 -15 -100Q-18 -153 12 -159Q-4 -120 28 -102L102 -136Q82 -105 20 -85Q-8 -39 43 4L19 4L28 19L-11 7Z", "#7c4533", line, 3) +
      path("M-38 7Q-9 -12 -15 -89Q1 -60 -4 -18L11 8L-11 -2Z", "#bc7438") +
      pen("M8 -15Q-7 -60 11 -89L65 -119M-2 -72Q-3 -106 -26 -109", "#553734", 6) +
      use("willow", -12, -133, 1.23) + use("willow", -59, -118, .93) +
      use("willow", 71, -126, 1.07) + use("willow", 108, -111, .82) +
      veil(-51, -132, 121, "#306b49", "#528f40") +
      veil(24, -142, 89, "#428b49", "#71aa42") +
      veil(101, -121, 93, "#538d40", "#8cb346") +
      veil(-40, -138, 93, "#77ac42", "#a8c946") +
      veil(61, -137, 83, "#7cac45", "#b8ce51") +
      leafCloud(-10, -154, 60, 20, "#a6c64c", 68, 8) +
      leafCloud(-24, -163, 36, 14, "#e8df62", 26, 6) +
      leafCloud(93, -144, 34, 12, "#ced95d", 24, 6) +
      pen("M-74 -135Q-83 -93 -62 -63M-16 -157Q-30 -138 -19 -112M66 -143Q53 -120 68 -88M98 -141Q86 -123 101 -92M139 -121Q124 -100 140 -75", "#d9dc58", 3) +
      use("flowers", -42, 17, 1.74) + use("flowers", 58, 24, .97) +
      use("leaves", -91, -6, .92)
    );
  }

  function garden() {
    return use("cypress", 9, 786, .86) + use("cypress", 39, 750, .76) +
      use("flowers", 184, 756, .8) + use("flowers", 363, 782, .69) +
      use("flowers", 395, 811, .84) +
      willow() +
      move(219, 833,
        wash(.27, oval(11, 0, 59, 12, shade)) +
        pen("M-42 -43V8M38 -43V9", line, 7) +
        pen("M-51 -40H49M-51 -28H49M-48 -15H52M-44 -6H55", brown, 10) +
        pen("M-51 -43H49M-51 -31H49M-48 -18H52M-44 -9H55", "#e59043", 6) +
        pen("M-50 -45H48M-45 -19H51", "#fbcd73", 3), 1, -6
      ) +
      use("lamp", 353, 865, .94) + use("flowers", 336, 880, .77) +
      use("reeds", 379, 935, .86) + use("reeds", 347, 954, .83) +
      lilyBed(444, 912, .95) + lilyBed(626, 938, .83);
  }

  function landscape() {
    return horizon() + sea() + distantTown() + quay(west, 1) + quay(east, -1) + paving() +
      use("cypress", 57, 167, 1.2) + use("cypress", 21, 152, .74) +
      use("tree", 292, 205, .75) + use("tree", 356, 237, .54) +
      use("tree", 1190, 172, 1.14) + use("cypress", 829, 183, .8) +
      use("cypress", 857, 163, .9) + use("tree", 872, 200, .76) +
      use("leaves", 28, 205, 1.2) + observatory() + loft() +
      crossing() +
      use("crate", 373, 261) + use("crate", 404, 258, .93) + use("crate", 393, 238, .83) +
      use("barrel", 347, 262) + use("barrel", 779, 294) + use("crate", 808, 299) +
      use("crate", 837, 290, .8) + use("gold", 328, 294, .84) +
      use("tree", 39, 345, .86) + use("flowers", 65, 337) +
      use("cottage", 1124, 386, 1.11) + use("tree", 1160, 420, .77) +
      use("tree", 842, 399, .83) + use("leaves", 774, 423, .86) +
      use("gold", 826, 454, .97) + use("plum", 898, 349, .85) +
      use("leaves", 371, 333, .79) + use("flowers", 394, 361, .74) +
      move(95, 426, stall(true), 1.04, 3) + move(340, 407, stall(false), .94, -6) +
      use("barrel", 23, 453) + use("crate", 69, 451) +
      use("gold", 347, 443, .9) + use("plum", 290, 425, .81) +
      skiff() +
      square() + kiln() + bridge() + glasshouse() +
      use("flowers", 1178, 585, .98) + use("flowers", 1149, 626) +
      use("tree", 1129, 690, 1.08) + use("mint", 907, 645, .96) +
      use("tree", 1036, 727, .95) + use("leaves", 1155, 715, 1.16) +
      use("crate", 360, 635, .86) + use("barrel", 394, 631, .84) +
      use("gold", 253, 701, .93) + use("flowers", 329, 718, .79) +
      garden() + dock() +
      use("cottage", 1064, 940, 1.67) + use("tree", 960, 907, 1.2) +
      use("leaves", 931, 941, 1.34) + use("flowers", 877, 953, 1.38) +
      use("leaves", 1139, 954, 1.49) + use("flowers", 1049, 970, 1.42) +
      use("leaves", 49, 948, 1.65) + use("flowers", 108, 970, 1.77) +
      use("leaves", 246, 967, .99) + use("flowers", 297, 966, .88) +
      use("gull", 555, 796, .93, -20) + use("gull", 604, 730, .6, -4) +
      use("gull", 482, 770, .48, -24) +
      wash(.095, path("M0 0H1200V960H0Z", url("fibre")));
  }

  function palette() {
    return light() + symbol("sailboat", sailboat()) +
      symbol("leaves", crown(["#175c53", "#337e52", "#82ad46", "#c5d753"])) +
      symbol("willow", crown(["#226350", "#458641", "#8fba46", "#d6de6b"])) +
      symbol("tree", tree()) + symbol("cypress", cypress()) +
      symbol("flowers", blossoms()) + symbol("reeds", reeds()) +
      symbol("mint", resident("#229891", "#fdba77", "#5c3234", "#fff1c3")) +
      symbol("plum", resident("#5b436e", "#af5c3c", "#372736", null, true)) +
      symbol("gold", resident("#f3a622", "#f7a35d", "#90342c", null)) +
      symbol("rust", resident("#b74838", "#da8058", "#4f2e34", "#357779")) +
      symbol("crate", crate()) + symbol("barrel", barrel()) + symbol("lamp", lamp()) +
      symbol("coral-fish", fish("#ce4939", "#ff8860")) +
      symbol("jade-fish", fish("#267775", "#6ad2b6")) +
      symbol("gold-fish", fish("#ec8734", "#ffd654")) +
      symbol("gold-canopy", canopy("#ffb217", "#e66c20")) +
      symbol("jade-canopy", canopy("#268577", "#185c5a")) +
      symbol("window", windowArch()) + symbol("cottage", cottage()) +
      symbol("dinghy", dinghy()) + symbol("gull", herringGull());
  }

  // Routes are schematic. The one walk across the water follows the broad
  // public bridge in either direction. No carrier positions or timings enter
  // the drawing. Indices follow the story's sail, glass, stars, tile, paddle.
  const market = ["market", "Market", 235, 449];
  const squareStop = ["square", "Square", 303, 614];
  const gardenStop = ["garden", "Willow garden", 278, 838];
  const places = [
    ["loft", "Sail loft", 920, 297],
    ["glass", "Glasshouse", 970, 611],
    ["stars", "Observatory", 245, 288],
    ["kiln", "Kiln", 207, 675],
    ["dock", "Dock", 846, 741]
  ];
  const toSquare = "M235 449Q348 474 303 614";
  const toEast = "M303 614Q360 603 409 560Q591 442 792 514";
  const walks = [
    toEast + "Q898 474 920 297",
    toEast + "Q827 612 970 611",
    "M303 614Q381 558 302 481T245 288",
    "M303 614Q253 671 207 675",
    toEast + "Q921 639 846 741"
  ];
  const toWillow = "M303 614Q245 659 287 770Q310 816 278 838";
  const pins = places.map(([key, name], i) =>
    `<button type="button" class="noon-pin" data-place="${key}" aria-label="${name}" disabled>` +
    `<span aria-hidden="true">${i + 1}</span><span class="noon-caption" aria-hidden="true">${name}</span></button>`
  ).join("");

  host.innerHTML = `<div class="noon-view">
    <svg class="noon-harbor" xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"
      viewBox="0 0 1200 960" width="1200" height="960" stroke-linecap="round" stroke-linejoin="round"
      role="img" aria-label="The harbor seen from above. The market, square, observatory, kiln and willow garden are on the west bank. The sail loft, glasshouse and dock are on the east. A broad stone footbridge for visitors spans the channel below the narrow wooden gangway for supplies.">
      <defs>${palette()}</defs>
      ${landscape()}
      <g fill="none" class="noon-walk">
        <path stroke="#522836" stroke-width="15" opacity=".48"/>
        <path stroke="#fff9df" stroke-width="12"/>
        <path stroke="#c13b23" stroke-width="7" stroke-dasharray="8 17"/>
      </g>
      <g class="noon-guest">${visitor()}</g>
    </svg>
    <span class="noon-stop" aria-hidden="true"></span>
    <div class="noon-pins" role="group" aria-label="Visit a place on the map" hidden>${pins}</div>
  </div>`;

  const route = host.querySelectorAll(".noon-walk path");
  const guest = host.querySelector(".noon-guest");
  const label = host.querySelector(".noon-stop");
  const pinGroup = host.querySelector(".noon-pins");
  const buttons = Array.from(pinGroup.querySelectorAll("button"));
  let current = market, visited = null, preview = null;

  function trace(index) {
    const walking = current !== market;
    const target = Number.isInteger(index) && !buttons[index]?.disabled ? index : visited;
    const d = (walking ? toSquare : "") + (walks[target] || "") + (current === gardenStop ? toWillow : "");
    route.forEach(part => part.setAttribute("d", d));
    buttons.forEach((button, i) => button.classList.toggle("noon-tipped", i === target));
  }

  buttons.forEach((button, i) => {
    button.addEventListener("click", () => {
      if (!pinGroup.hidden && !button.disabled) onChoose(i);
    });
    for (const event of ["pointerenter", "focus"]) {
      button.addEventListener(event, () => {
        if (!pinGroup.hidden && !button.disabled) trace(i);
      });
    }
    for (const event of ["pointerleave", "blur"]) {
      button.addEventListener(event, () => trace(preview));
    }
  });

  function update({stage, open, selected, hover}) {
    const choosing = stage === "square" && Array.isArray(open);
    visited = stage === "visit" || stage === "garden" ? selected : null;
    current = stage === "market" ? market : stage === "garden" ? gardenStop : places[visited] || squareStop;
    const [key, name, x, y] = current;
    guest.setAttribute("transform", `translate(${x} ${y})`);
    label.dataset.place = key;
    label.textContent = name;
    pinGroup.hidden = !choosing;
    buttons.forEach((button, i) => {
      button.disabled = !choosing || !open.includes(i);
    });
    preview = choosing ? hover : null;
    trace(preview);
  }

  update({stage: "market"});
  return update;
}
