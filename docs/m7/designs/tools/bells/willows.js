// The willow garden from An afternoon of your own, seen from under the tree.
// The picture knows only the visitors on show and the promise on the ground.
function willowGarden(host) {
  "use strict";

  // A 1200 × 1000 print. Each copy has a private set of inks and woodblocks.
  const serial = willowGarden.serial = (willowGarden.serial || 0) + 1;
  const id = name => "willow-" + serial + "-" + name;
  const ink = name => "url(#" + id(name) + ")";
  const shape = (d, fill, stroke, width = 2) =>
    `<path d="${d}" fill="${fill}"${stroke ? ` stroke="${stroke}" stroke-width="${width}"` : ""}/>`;
  const pen = (d, color, width = 2) => shape(d, "none", color, width);
  const oval = (x, y, rx, ry, color) =>
    `<ellipse cx="${x}" cy="${y}" rx="${rx}" ry="${ry}" fill="${color}"/>`;
  const dot = (x, y, r, color) => oval(x, y, r, r, color);
  const group = (attributes, art) => `<g ${attributes}>${art}</g>`;
  const wash = (opacity, art) => group(`opacity="${opacity}"`, art);
  const place = (x, y, scale = 1, angle = 0) =>
    `transform="translate(${x} ${y}) rotate(${angle}) scale(${scale})"`;
  const at = (x, y, art, scale, angle) => group(place(x, y, scale, angle), art);
  const mirror = art => group('transform="scale(-1 1)"', art);
  const block = (name, art) => group(`id="${id(name)}"`, art);
  const print = (name, x, y, scale, angle) => `<use href="#${id(name)}" ${place(x, y, scale, angle)}/>`;
  const copies = (name, points) => points.map(p => print(name, ...p)).join("");
  const repeat = (n, draw) => Array.from({length: n}, (_, i) => draw(i)).join("");
  const gold = "#ffc650", light = "#fff6c6", teak = "#6a382b", sea = "#28525a", dusk = "#283947";
  let seed = 7319;
  function roll(n) {
    seed = seed * 16807 % 2147483647;
    return Math.floor(seed * n / 2147483647);
  }

  function blend(name, colors, x = 0, y = 1) {
    const stops = colors.map((color, i) =>
      `<stop offset="${i / (colors.length - 1)}" stop-color="${color}"/>`).join("");
    return `<linearGradient id="${id(name)}" x2="${x}" y2="${y}">${stops}</linearGradient>`;
  }

  function vignette(name, color) {
    return `<radialGradient id="${id(name)}"><stop stop-color="${color}"/>
      <stop offset="1" stop-color="${color}" stop-opacity="0"/></radialGradient>`;
  }

  function colors() {
    // Keep the paper texture off the individual objects. A pair of paths on
    // one little printing tile gives the whole scene the same broken grain.
    const grain = (n, color, width) => pen(repeat(n, () =>
      `M${roll(127)} ${roll(121)}l${1 + roll(4)} -1`), color, width);
    return blend("sky", ["#56b3cb", "#aee2d6", "#fff1be", "#ffdc9f"]) +
      blend("bay", ["#c9ebc7", "#83dacc", "#39bfb9", "#209599", "#227681"]) +
      blend("hill", ["#72b299", "#37767c"]) +
      blend("roof", ["#ffb75f", "#e96b3f", "#c44533"], .14) +
      blend("dome", ["#73ceae", "#26939a", "#205e72", "#284355"], .56) +
      blend("meadow", ["#e7d76e", "#9cc05e", "#669d53", "#316f51"], .27) +
      blend("trunk", ["#51313a", "#834835", "#bd713f", "#f6b655"], 1, .14) +
      blend("bell", ["#b95422", "#f69f22", "#fff39a", "#ffc33d", "#c56624", "#ffda55"], 1, .1) +
      blend("wood", ["#ffe38e", "#fcae50", "#d87a38", "#ae4d2e"], .18) +
      blend("straw", ["#fff396", "#ffd149", "#f8962e"], .38) +
      vignette("sunlight", "#fff8b4") + vignette("lamp", "#ffbe2b") +
      `<pattern id="${id("paper")}" width="127" height="121" patternUnits="userSpaceOnUse">` +
      grain(548, "#ffe6b6", 1.7) + grain(371, "#592d32", 1.4) + "</pattern>";
  }

  function sky() {
    const gull = shape("M-26 -6Q-12 -11 0 -2Q13 -14 27 -10Q9 -6 1 4Q-9 -4 -26 -6", "#45757d");
    return shape("M0 0H1200V354H0Z", ink("sky")) +
      oval(462, 255, 282, 208, ink("sunlight")) +
      wash(.86, shape("M163 182L236 178Q245 162 261 164Q284 125 325 154Q347 150 361 170Q387 174 420 178Z M302 194L456 190L517 194Z M575 213L680 206Q706 185 730 191Q744 152 789 162Q820 129 862 146Q896 139 912 178Q941 180 952 199L1063 210Z M671 229L819 224L905 229Z M361 262L481 254L529 259Z", "#fffce4")) +
      shape("M0 86L249 172L313 225L390 246L412 264L498 294L557 285L611 255L650 250L721 217L780 210L822 175L944 122L1200 87V358H0Z", "#a6cdb6") +
      shape("M0 160L222 209L330 234L373 265L420 274L452 294L510 307L591 291L671 269L755 236L790 242L879 198L995 170L1200 152V358H0Z", "#7bb2a7") +
      shape("M0 180L312 266L404 295L432 310L519 327L618 314L647 302L755 277L875 215L943 204L1200 180V356H0Z", "#538b8b") +
      pen("M307 231L359 248L376 260M606 263L638 256M689 241L721 223L761 218M762 280L784 267L800 266L875 220", "#bfd3a8", 4) +
      wash(.74, oval(463, 311, 341, 166, ink("sunlight"))) +
      wash(.15, dot(462, 216, 143, ink("lamp"))) +
      wash(.31, dot(462, 216, 74, light)) + dot(462, 216, 58, "#fffde1") +
      pen("M349 242L444 239M474 249L552 246", "#fffde1", 3.5) +
      at(583, 193, gull, .83, 7) + at(536, 163, gull, .55, -7) +
      at(624, 167, gull, .45, 3) + at(639, 216, gull, .36, -12);
  }

  function water() {
    // Fine glancing strokes become longer as they approach the near bank.
    const ripples = (n, color, width, opacity) => wash(opacity, pen(repeat(n, () => {
      const y = roll(304), length = 3 + roll(16 + Math.round(y / 8));
      return `M${roll(1200)} ${344 + y}l${length} ${roll(3) - 1}`;
    }), color, width));
    return shape("M0 342H1200V675H0Z", ink("bay")) +
      oval(461, 349, 299, 205, ink("sunlight")) +
      shape("M303 345L476 341L709 344L442 349Z", light) +
      wash(.31, shape("M0 380L435 390L397 403L426 406L367 420L403 426L266 441L290 453L97 474L119 486L0 497Z M1200 340L820 370L890 384L835 393L970 412L907 417L1049 435L998 448L1115 466L1067 475L1200 501Z", "#287d86")) +
      wash(.21, shape("M0 535Q152 508 364 537T766 548Q875 537 918 515Q982 498 1200 493V587Q1013 551 929 574T720 602Q344 520 0 601Z", "#a6e6b3")) +
      ripples(174, "#206c83", 2.6, .31) + ripples(180, "#ccfbd2", 2.7, .68) +
      ripples(97, "#fffbd5", 2.6, .74) +
      wash(.87, pen(repeat(59, () => {
        const y = roll(238), width = Math.round(104 + .49 * y);
        return `M${452 - Math.floor(width / 2) + roll(width)} ${350 + y}h${4 + roll(40)}`;
      }), "#fffde1", 3.2)) +
      copies("glint", [[447, 383, .79], [487, 424, 1.4], [413, 463, .62], [385, 512],
        [433, 547, .47], [525, 478, .65], [708, 404, .52], [823, 494], [869, 456, .58]]);
  }

  function sail() {
    return wash(.5, shape("M-82 0L79 2L53 12L66 18L35 21L41 27L-16 38L-6 29L-41 28L-59 14Z", "#277485")) +
      pen("M-87 2h37M41 8h43M-38 20h31M6 32h31", "#b8efd3", 3) +
      pen("M-9 -7V-150M-70 -16L-9 -136L59 -21", teak, 3) +
      shape("M-8 -149Q9 -159 37 -144L16 -144L21 -138L-8 -137Z", "#df513b", "#ac4931", 1) +
      shape("M-14 -131Q-29 -83 -16 -29L-71 -23Q-44 -55 -14 -131", "#ffedb7", teak) +
      shape("M-4 -136Q49 -91 62 -32L-4 -24Q-17 -78 -4 -136", "#ffface", teak) +
      shape("M-9 -79L47 -78L55 -57L-8 -54Z", "#ef7648") +
      pen("M-2 -128Q27 -85 30 -31M-7 -45L59 -51", "#fbc278", 2.8) +
      shape("M-77 -19Q0 -7 77 -23L50 -1Q-5 9 -57 0Z", "#1c5365", dusk, 3) +
      pen("M-70 -16Q-6 -5 69 -20", "#ffd276", 5) +
      pen("M-89 -1L-54 2M51 1L91 -5M-34 9h41", light, 2.9);
  }

  function cottage() {
    return shape("M-30 0V-40L-13 -67L7 -40H35V0Z", "#ffc977", "#92654c") +
      shape("M-29 -38L-13 -64L5 -38V0H-29Z", "#fff1b1") +
      shape("M-13 -67H24L42 -38H5Z", ink("roof"), "#9e5339", 2.6) +
      pen("M-34 -39L-13 -69H23M-13 -68L5 -38H41", "#ba4e34", 5) +
      pen("M-26 -39L-13 -60M-10 -64H21M-3 -65L10 -43M9 -65L21 -43", "#ffb363", 2.5) +
      pen("M-20 -27v11M-6 -27v11M16 -24v9M27 -24v9", "#407277", 5) +
      dot(-13, -43, 4, "#428084");
  }

  function observatory() {
    // Brass ribs, the west-bank star sign and its outsized telescope.
    const ribs = "M-61 -57Q-55 -120 0 -137Q51 -121 60 -57M-28 -51Q-23 -116 0 -137Q23 -109 26 -51";
    return shape("M-69 -3V-75H69V-3Q15 10 -69 -3", "#ffe0a0", "#906445", 3) +
      shape("M-68 -73H-8V5L-67 -3Z", "#db8e5a") +
      pen("M-71 -45Q-8 -22 70 -45", "#b16943", 6) +
      repeat(5, i => at(-54 + 27 * i, -4 - Math.abs(i - 2) * 2,
        shape("M-7 0V-17Q0 -30 7 -17V0Z", sea, "#ffe3a0", 2) +
        pen("M0 -17v15", "#7dac94", 2))) +
      shape("M-80 -72C-80 -161 77 -161 80 -72Q0 -35 -80 -72Z", ink("dome"), sea, 3) +
      shape("M-63 -72Q-44 -127 7 -132Q-26 -121 -40 -62Z", "#63bfa6") +
      pen(ribs, "#154c57", 5) + pen(ribs, "#f8c95c", 2.5) +
      pen("M-81 -72Q-5 -36 81 -72", sea, 12) +
      pen("M-81 -74Q-5 -38 81 -74M-74 -56Q-8 -28 72 -56", "#ffcf64", 5) +
      pen("M0 -133V-149", teak, 4) + dot(0, -149, 5, gold) +
      shape("M-14 -135Q-1 -154 14 -135Z", gold, teak) +
      at(26, -87,
        oval(2, 0, 23, 15, sea) +
        shape("M-6 -9L75 -16V16L-6 9Z", ink("wood"), sea, 3) +
        pen("M-1 -6L66 -11", light, 4) + pen("M10 -9V9M38 -11V12M59 -14V14", teak, 3.5) +
        oval(75, 0, 13, 19, sea) + oval(75, 0, 11, 17, gold) +
        oval(77, 0, 9, 13, sea) + oval(78, 0, 7, 10, "#3187a0") +
        oval(79, -5, 4, 5, "#b5f3d1"), 1, -31) +
      shape("M-32 -106L-27 -95L-16 -93L-26 -87L-26 -74L-34 -83L-46 -80L-41 -91L-47 -101L-36 -97Z", "#ffec9b");
  }

  function lighthouse() {
    return oval(3, 3, 53, 7, "#537d74") + oval(4, 0, 49, 6, "#9db554") +
      shape("M-17 -2L-11 -79H11L17 -2Q0 3 -17 -2Z", "#fff1bd", sea, 2.7) +
      shape("M-15 -27L-13 -49H13L15 -27Z", "#e7553b") +
      wash(.52, shape("M4 -79L11 -79L17 -2L6 -1Z", "#924233")) +
      shape("M-12 -78V-99H12V-78Z", "#ffdd78", sea, 3) +
      shape("M-17 -98L0 -114L17 -98Z", "#df573f", sea, 2.5) +
      pen("M-17 -77H17M0 -114v-10M0 -3v-10", sea, 4) +
      pen("M-6 -94v9", light, 4) + dot(0, -123, 3, gold);
  }

  function harbor() {
    const roofs = (x, y, scale, n) => at(x, y, repeat(n, i =>
      print("cottage", 49 * i, roll(14) - 7, (73 + roll(48)) / 100)), scale);
    const cypress = shape("M0 0Q-22 -10 -11 -48Q-12 -77 -1 -104Q11 -68 11 -45Q23 -9 0 0Z", "#26695d") +
      shape("M-4 -10L1 -49L-2 -44L0 -99Q-10 -74 -8 -41Q-15 -21 -4 -10", "#6e9f4e");
    return shape("M0 136L224 239L322 284L366 316L421 337L434 355H0Z M639 347L709 318L776 308Q840 266 905 273L984 232L1200 218V361H693Z", ink("hill")) +
      roofs(175, 343, .49, 10) + roofs(687, 339, .39, 16) +
      shape("M0 260Q144 228 246 321Q337 295 368 340L420 354L456 366H0Z M648 348Q709 324 763 344L880 326L1012 258L1200 243V369L970 356L743 348Z", "#438577") +
      pen("M597 346H672M385 365H459M703 352H765M810 360H880", light, 3) +
      at(844, 352, lighthouse(), .85) +
      at(167, 356, cypress, 1.24) + at(141, 349, cypress) + at(326, 374, cypress, .81) +
      at(917, 364, cypress, .96) + at(942, 367, cypress, .68) + at(1073, 347, cypress, 1.04) +
      roofs(29, 376, .93, 5) + roofs(295, 378, .7, 4) +
      roofs(955, 370, .81, 6) + roofs(1082, 383, 1.17, 4) +
      at(253, 377, observatory(), .9) +
      copies("copse", [[119, 380], [149, 372, .82], [177, 382, .59], [327, 377, .67],
        [365, 379, .57], [411, 381, .34], [903, 379, .53], [953, 381, .82], [1076, 377, .79]]) +
      shape("M0 373Q148 383 214 378Q274 369 432 382L450 394L0 404Z M1200 369Q1032 382 907 377L871 388L1200 398Z", "#7b9e51") +
      shape("M0 388Q235 381 450 389V404L0 420Z M1200 384L871 386V399L1200 413Z", "#b48161", "#7d6c58") +
      pen("M0 388Q235 381 450 389M1200 384L871 386", "#ffdfa2", 6) +
      pen("M334 410h86M447 407h18M858 402h75M967 411h103", "#dff2bf", 4) +
      pen("M209 390v22M301 390v18M394 393v11M925 390v10M1038 389v16M1130 389v18", "#926252", 2.5) +
      pen("M127 422l89 -3M227 418h52M934 407h12M1007 413l59 2", "#b2ebcb", 3) +
      print("sail", 557, 374, .32) + print("sail", 667, 392, .23) +
      print("sail", 756, 462, .72, 3) + print("sail", 391, 487, .48, -4);
  }

  // One cut per colour, from the shaded underside to the sunlit tips.
  function copse() {
    function leaves(x, y, rx, ry, count, size, paint) {
      return shape(repeat(count, () => {
        const a = roll(360) * Math.PI / 180, r = Math.sqrt(roll(100) / 100);
        const dx = Math.round(x + rx * r * Math.sin(a)), dy = Math.round(y + ry * r * Math.cos(a));
        const w = size + roll(7), h = 2 + roll(size);
        return `M${dx} ${dy}q-4 -${h} ${w} -${h}q2 ${h} -${w} ${h}`;
      }), paint);
    }
    return shape("M-37 1Q-52 -14 -39 -26Q-43 -44 -19 -43Q-2 -60 13 -47Q37 -46 35 -32Q55 -20 43 -8Q36 6 24 1Q15 9 5 3Q-12 11 -18 2Z", "#1c6152") +
      leaves(-3, -17, 46, 25, 78, 8, "#1c6152") +
      leaves(-6, -25, 42, 21, 70, 8, "#398455") +
      leaves(-14, -33, 35, 17, 52, 9, "#78a944") +
      leaves(-18, -42, 28, 13, 28, 6, "#c0d857") +
      leaves(13, -12, 20, 10, 12, 4, "#8fb849");
  }

  function blossom(edge, petal, center) {
    return shape("M-9 1C-22 -2 -15 -14 -6 -9C-9 -21 6 -22 6 -10C13 -16 21 -5 10 1C22 10 11 17 4 10C3 20 -11 19 -8 8C-15 14 -22 4 -9 1", edge) +
      shape("M-10 1Q-23 -11 -5 -9Q-9 -19 1 -18Q8 -16 4 -9Q13 -17 15 -8Q18 -4 8 0Q13 7 7 7Q1 8 1 3Q-3 12 -9 7Q-12 4 -10 1", petal) +
      dot(-1, -1, 5, center) + dot(-3, -3, 2, light);
  }

  function spray() {
    return pen("M-40 15Q-9 -4 35 -19M-5 -2L-15 -25M15 -8L33 1", "#486835", 3) +
      shape("M-23 6Q-44 16 -56 -9Q-33 -9 -23 6M-20 6Q-9 9 -9 29Q-27 23 -20 6M14 -6Q12 17 0 23Q-1 7 14 -6M23 -14Q40 -14 55 -31Q35 -33 23 -14M37 -8Q58 -18 62 -3Q46 -1 37 -8", "#81aa41") +
      print("peach", -28, 3, .75, 23) + print("rose", -8, -19, .86, -10) +
      print("rose", 19, -15, 1.02, 21) + print("peach", 34, 2, .67, -21) +
      print("peach", 3, -2, .66, 9) + dot(-36, -17, 5, "#ffb869");
  }

  function rushes() {
    return shape(repeat(20, () => {
      const x = roll(90) - 45, h = 30 + roll(62);
      return `M${x} 7Q${x + 1} -19 ${x + roll(40) - 19} -${h}Q${x + 11} -19 ${x + 6} 3`;
    }), "#387444") +
      pen("M-32 5L-48 -66M-16 -3L-22 -82M12 5L18 -100M37 4L50 -83M28 -2L23 -47M-4 -2L2 -64", "#a4bf51", 4) +
      pen("M-48 -68L-52 -82M-22 -82L-24 -102M18 -100L20 -121M50 -83L53 -96", "#be682f", 8) +
      pen("M-50 -70L-53 -82M-24 -90L-26 -101M17 -106L18 -119M50 -89L51 -95", "#ffe7a0", 3);
  }

  function lilies() {
    return repeat(10, i => {
      const flower = shape("M0 0Q-14 -1 -15 -11L-6 -7L-3 -19L3 -8L12 -15Q12 0 0 0", "#ff927e", "#f37861") +
        shape("M-13 -10L-4 -5L-2 -18L3 -8L10 -14L6 -4L-3 -2Z", "#fff1b7");
      return at(roll(135) - 74, roll(51) - 23,
        oval(0, 3, 22, 7, "#206f6c") + oval(0, 0, 22, 7, "#93bd4a") +
        shape("M2 1L21 -3L21 4Z", "#227f7d") +
        (i % 4 === 0 ? flower : pen("M-17 -1L-9 -4", "#ccda6c", 2.5)));
    });
  }

  function grass() {
    // Broad pools of light, then smaller spaces between the willow leaves.
    function dapple(n, paint, opacity, y, height) {
      return wash(opacity, shape(repeat(n, () => {
        const x = roll(1220) - 22, w = 6 + roll(30), h = 2 + roll(5);
        return `M${x} ${y + roll(height)}q${w} -${h} ${w + 14} 0q-${w} ${h * 2} -${w + 14} 0`;
      }), paint));
    }
    return copies("lilies", [[114, 532, 1.08], [372, 587, .82], [463, 610, .6], [763, 604, .85], [1070, 553, 1.28]]) +
      copies("rushes", [[37, 590, 1.53], [148, 617, 1.26], [247, 613, .95], [391, 644, .83],
        [719, 650, .61], [861, 625, .86], [987, 609], [1102, 593, 1.4]]) +
      shape("M0 502Q124 556 220 586Q392 639 634 628Q831 621 973 587Q1104 561 1200 506V1000H0Z", ink("meadow")) +
      shape("M0 517Q91 535 232 619T526 660Q631 631 721 655Q851 658 1121 559L1200 535V655Q1052 658 961 709Q884 737 746 702Q624 685 503 712Q263 758 0 668Z", "#acc358") +
      wash(.73, shape("M0 541Q165 636 360 669Q317 690 188 672Q210 712 53 682L0 659Z M1200 590Q1055 598 913 650Q775 675 674 661Q781 710 896 680Q1010 661 1035 691L1200 642Z M0 782Q158 755 237 780Q281 802 348 803Q268 837 169 816Q111 801 0 835Z M767 814Q812 771 924 782Q1015 770 1049 727L1200 686V822Q1036 825 1006 803Q948 778 896 802Q857 823 767 814Z", "#619450")) +
      wash(.72, shape("M172 746Q358 671 460 696Q526 705 612 673Q678 653 757 697Q805 710 909 697Q926 729 755 718Q708 707 597 742Q492 752 395 735Q297 724 172 746M18 855Q182 813 338 861Q437 873 515 837Q529 867 416 887L298 903Q181 872 18 855M588 827Q716 806 831 842Q943 870 1121 846Q1080 875 938 884Q848 883 724 861Q671 848 588 827", "#e6d86c")) +
      wash(.52, shape("M0 910Q146 817 369 923Q432 951 576 892Q675 867 866 917Q1014 954 1200 848V1000H0Z", "#326c47")) +
      dapple(130, "#fff599", .56, 643, 260) + dapple(103, "#246750", .38, 703, 273) +
      dapple(48, "#fffeb1", .52, 823, 114) +
      wash(.7, shape(repeat(138, () => {
        const x = roll(1200), y = 650 + roll(350), h = 4 + roll(11);
        return `M${x} ${y}l-6 -${h} 8 ${h - 4} 5 -${h} -3 ${h + 4}`;
      }), "#3d7f43"));
  }

  // The trunk leans out over the water and sends a second branch across
  // the top. Long, cut-out streaks trace the twist in the bark.
  function bough() {
    return shape("M-30 716L-11 367Q-12 293 24 237Q59 134 -13 52L-13 -15H115L106 80Q193 6 290 -9H476Q315 8 242 64Q150 110 107 224Q46 339 103 463Q97 471 76 448Q66 536 160 594Q196 607 225 652Q185 628 133 636Q74 639 44 588Q58 635 105 657L-30 716", ink("trunk"), "#4d3832", 5) +
      shape("M-9 286Q48 244 61 191Q54 258 22 301Q-5 365 15 474Q-5 448 -9 379Z M10 426Q34 528 100 565L76 528Q109 555 132 588L174 617Q105 609 86 578Q16 548 10 426Z M21 120Q44 187 29 225Q36 199 12 176L-10 162V18Z", "#573339") +
      shape("M19 309Q57 247 59 180Q124 91 185 74Q133 119 100 204Q79 256 70 291L81 352Q52 318 54 281L26 346Z M23 538Q22 577 35 613L64 646Q26 628 20 610Q3 550 23 538Z", "#a46034") +
      pen("M13 418Q9 342 23 321M45 294Q28 372 57 444Q46 369 65 371Q73 376 63 398M47 472Q63 533 97 557M83 597Q104 617 141 620M53 181Q90 117 84 72", "#cf8040", 7) +
      pen("M93 219Q116 137 157 106M75 396Q80 440 96 455M83 518Q123 576 163 595", "#ffd075", 6) +
      shape("M1205 557Q1161 512 1179 388Q1199 279 1133 195Q1056 110 920 70Q791 44 686 -8H1062L1141 88L1212 -19Z", "#623737", "#473036", 6) +
      pen("M1175 283Q1143 128 931 65Q816 43 792 11M1070 87Q1127 133 1184 144", "#b56a37", 15) +
      pen("M1155 224Q1112 129 960 81M1181 420Q1197 309 1169 258", "#ffbd5a", 6);
  }

  // Alternate narrow leaves on curving stems. The tips curl to the right
  // in the breeze, the same direction as the ribbons and the boats' flags.
  function frond(height, base, tip, sunward) {
    const point = t => Math.round(35 * t - 28 * Math.sin(Math.PI * t));
    const n = Math.round(height / 14), leaves = ["", "", ""];
    for (let j = 0; j < n; j++) {
      const t = (j + .25) / n, x = point(t), y = Math.round(height * t);
      for (const sign of [-1, 1]) {
        const w = sign * (13 + roll(15)), h = 26 + roll(22);
        const color = sign === 1 ? 1 + roll(2) : roll(2);
        leaves[color] += `M${x} ${y}q${w} 7 ${w + 6} ${h}q${-Math.round(.8 * w)} -13 ${-w - 6} -${h}Z`;
      }
    }
    return pen(`M0 0q-36 ${height / 2} 35 ${height}`, base, 4) +
      shape(leaves[0], base) + shape(leaves[1], tip) + shape(leaves[2], sunward) +
      shape(`M34 ${height - 5}q21 14 20 42q-18 -13 -20 -42`, tip);
  }

  function willow() {
    return copies("shadow", [[0, 78, 1.6], [86, 41, 1.43], [156, -23, 1.11], [237, -46, .82],
      [965, -39, 1.1], [1049, 76, 1.2], [1116, 117, 1.55], [1147, 113, 1.92]]) +
      bough() +
      copies("copse", [[58, 243, 3.68], [157, 177, 3.07], [249, 107, 3.21], [368, 57, 2.8],
        [509, 28, 2.27], [761, 22, 2.55], [870, 71, 2.72], [988, 130, 3.34], [1132, 174, 3.95]]) +
      copies("shadow", [[-27, 31, 1.63], [47, 34, 1.28], [99, -5, 1.19], [127, -22, 1.04],
        [273, -82, .96], [309, -82, .82], [919, -59, .8], [981, -79, 1.16], [1068, 10, 1.34], [1113, 5, 1.37], [1163, 48, 1.62]]) +
      copies("willow", [[-34, 84, 1.71], [18, 32, 1.39], [64, 80, 1.17], [97, 17, 1.23], [132, -13, 1.11],
        [187, -66, 1.04], [246, -64, .87], [285, -55, 1.03], [328, -87, .89], [403, -84, .76], [527, -103, .85],
        [683, -119, .91], [739, -109, .97], [826, -64, .91], [897, -71, 1.03], [956, -68, 1.1], [1016, -15, 1.08],
        [1045, -4, 1.47], [1096, 72, 1.11], [1128, 54, 1.72], [1171, 95, 1.54]]) +
      copies("lit", [[-17, 71, 1.53], [32, 36, 1.3], [77, 79, 1.09], [122, 25, .95], [175, -19, .93],
        [224, -34, .8], [281, -6, .79], [305, -87, 1.04], [365, -54, .95], [468, -75, .88], [548, -92, .9],
        [634, -96, 1.02], [706, -108, 1.14], [771, -58, .99], [806, -39, .77], [873, -25, .92], [927, -58, 1.02],
        [971, -56, .93], [1014, 18, 1.03], [1065, 39, 1.24], [1119, 68, 1.54], [1170, 50, 1.61]]) +
      copies("strand", [[17, 198, 1.14], [94, 65, .88], [132, 113, 1.06], [171, 101, .55],
        [300, 33, .65], [366, -63, .79], [835, -64, .84], [901, 13, .57],
        [1031, 74, .98], [1081, 97, 1.29], [1153, 143, 1.31]]) +
      copies("spray", [[9, 57, 1.12, -12], [71, 78, .85, 24], [118, 36, 1.15, -24], [204, 11, .67],
        [285, 31, .84, -23], [357, 14, .59, 12], [758, 5, .76], [840, 30, .94, 25], [910, 18, .65, -4],
        [1039, 50, .93, 21], [1096, 100, .79, 62], [1162, 84, 1.28, -16]]) +
      copies("peach", [[47, 112, .7], [79, 102, .51], [124, 66, .59], [166, 30, .41], [268, 51, .43],
        [1010, 72, .45], [1082, 128, .54], [1124, 161, .67], [1157, 139, .49]]);
  }

  function strand() {
    return pen("M3 0C-24 96 13 103 8 195", "#709336", 3.4) +
      shape("M-3 20Q-27 29 -23 72Q-10 44 -3 20M-6 64Q-25 81 -13 121Q-6 89 -6 64M-2 99Q-19 136 -4 165Q3 140 -2 99M8 163Q23 179 16 221Q4 206 8 163", "#91b540") +
      shape("M-4 14Q17 32 12 60Q-5 47 -4 14M-6 55Q18 77 17 101Q0 93 -6 55M2 107Q26 132 24 151Q6 142 2 107M7 142Q-6 175 2 193Q12 184 7 142", "#d0d959") +
      pen("M-6 45Q-9 86 6 120M8 133L10 168", "#d4d362", 2.5);
  }

  function bell(angle) {
    return pen("M0 -176V4", "#6d472c", 7) + pen("M-1 -176V4", "#ffdb80", 2.8) +
      at(0, 0,
        pen("M-11 34Q-19 2 0 2Q20 2 11 34", teak, 12) +
        pen("M-11 34Q-19 2 0 2Q20 2 11 34", gold, 6) +
        shape("M0 22C16 -14 30 -5 60 -11L46 1L57 8Q17 3 10 28Z", "#c3332b", teak, 2.7) +
        shape("M1 21C40 -2 46 29 83 14L71 28L82 32C51 45 32 15 5 32Z", "#f35537", teak, 2.7) +
        pen("M13 19C34 10 42 28 63 23", "#ffae59", 3.5) +
        shape("M-12 19Q-43 8 -38 29Q-34 45 -8 28L1 27Q-6 14 -12 19", "#e64027", teak, 3) +
        shape("M-13 29L-16 18L-11 13L6 14L12 25L8 32Z", "#ff7040", teak, 3) +
        pen("M-8 17L3 18M-32 23L-24 23", "#ffca68", 4) +
        shape("M-46 91Q-34 81 -31 59Q-29 31 -4 30Q30 28 32 64Q34 82 45 89L49 98H-50Z", ink("bell"), teak, 4) +
        shape("M-26 68Q-24 42 -11 41L-15 69Z M-29 75L-16 77L-20 88L-37 86Z", "#fff5a7") +
        pen("M-32 73Q2 66 34 74M-28 52Q0 46 28 52", "#ae5826", 3.5) +
        pen("M-33 70Q0 63 34 71M-29 49Q0 43 27 49", "#ffe382", 2.7) +
        oval(0, 98, 52, 15, teak) + oval(0, 98, 49, 12, "#ffcb48") +
        oval(0, 99, 43, 8.5, "#804225") + oval(5, 100, 32, 6, "#502f2a") +
        pen("M2 99L0 111", "#c6782b", 7) +
        dot(-2, 113, 11, teak) + dot(-2, 113, 8, "#e99330") + dot(-5, 110, 4, light) +
        pen("M-44 95Q-29 87 -3 88", "#fff7bd", 3.8) +
        print("glint", -30, 62, 1.22), 1, angle);
  }

  function bells() {
    return at(228, 81, bell(8), 1.06) + at(600, 34, bell(-6), .97) +
      at(972, 90, bell(7), 1.09);
  }

  function rays() {
    return wash(.15, shape("M429 232L51 895L231 864L466 244Z M462 245L335 721L400 684Z M470 230L736 837L923 869L495 233Z M480 222L1136 732L1085 749Z", "#fff8bb")) +
      copies("glint", [[104, 252, .92], [304, 140, .82], [956, 238, .65], [1107, 293, .96], [1153, 271, .46]]) +
      wash(.83, repeat(57, () => {
        const x = roll(1200), y = 85 + roll(510);
        return dot(x, y, 1 + roll(4), light);
      })) +
      copies("petal", [[136, 256], [190, 237, .6, 17], [381, 184, .76, 57], [477, 84, .74, 16],
        [827, 148, .77, -41], [1053, 216, .84, 21], [951, 267, .71, -31], [1154, 365, .93, 8],
        [86, 432, .76, -8], [281, 423, .7, 24], [713, 496, .9, 47], [1098, 489, .96, -29]]);
  }

  function backLeg() {
    return shape("M-97 -195L-80 -197L-72 99L-90 103Z", "#9d512f", teak, 4) +
      pen("M-92 -183L-87 78", "#ed9f46", 6) +
      pen("M-85 -48L-84 -87M-90 -155V-183", "#ffcf6e", 3) +
      pen("M-86 80L-103 133", teak, 13) + pen("M-86 78L-103 131", "#d88a41", 6) +
      shape("M-101 -183H-78V-204H-101Z", ink("wood"), teak, 3.5) +
      dot(-90, -211, 15, teak) + dot(-90, -211, 12, ink("bell")) + dot(-94, -216, 4, light);
  }

  function frontLeg() {
    return shape("M-112 37H-86L-84 57Q-94 85 -92 95Q-79 108 -93 123L-95 153Q-104 160 -114 153L-110 124Q-123 115 -112 96Q-106 83 -115 58Z", "#ac552f", teak, 4) +
      pen("M-109 59Q-100 84 -107 98M-108 126L-109 149", "#f5a64b", 6) +
      shape("M-115 95Q-104 100 -89 96L-88 105Q-103 110 -117 104Z", ink("bell"), teak, 3) +
      pen("M-109 112L-107 117", "#ffdc85", 5) +
      pen("M-112 140L-95 141", "#6d382b", 6) + pen("M-111 138L-96 139", gold, 4);
  }

  function chair() {
    const back = backLeg(), front = frontLeg();
    const rail = shape("M-12 -175L13 -177L9 -53H-9Z", ink("wood"), teak, 3.8) +
      pen("M-6 -148L-5 -79", "#ffc964", 5) +
      pen("M4 -116L4 -140M4 -78V-99", "#bf642e", 2.7);
    return back + mirror(back) +
      repeat(5, i => at((i - 2) * 29, 0, rail, 1, (i - 2) * 1.4)) +
      shape("M-99 -69Q-5 -73 96 -69L94 -40Q3 -38 -97 -40Z", ink("wood"), teak, 4) +
      pen("M-96 -66Q-16 -70 91 -66", "#ffda7e", 4) +
      shape("M-101 -194C-56 -196 -51 -224 0 -225C47 -226 59 -198 100 -195L99 -159Q55 -160 4 -152Q-36 -160 -100 -159Z", ink("wood"), teak, 5) +
      pen("M-96 -189C-52 -191 -50 -219 0 -219Q27 -219 54 -204Q77 -190 96 -190", "#fff2a2", 5) +
      pen("M-71 -172Q-43 -174 -20 -185M71 -172Q43 -174 20 -185", "#9d4e2b", 3.4) +
      shape("M-65 -176Q-55 -193 -37 -184Q-47 -175 -65 -176M-42 -186Q-43 -201 -24 -201Q-25 -188 -42 -186M65 -176Q55 -193 37 -184Q47 -175 65 -176M42 -186Q43 -201 24 -201Q25 -188 42 -186", "#ffe389") +
      shape("M0 -212Q5 -194 20 -190Q7 -185 0 -166Q-7 -184 -21 -190Q-5 -194 0 -212Z", "#fbe479", "#974a2c", 3) +
      shape("M0 -200L7 -190L0 -181L-7 -190Z", "#258985", "#74452c") +
      repeat(2, i => at(i ? 89 : -89, -177, dot(0, 0, 6, teak) + dot(-1, -1, 4, gold) + dot(-2, -2, 2, light))) +
      shape("M-104 47H101V67Q5 55 -103 67Z", "#7d4129", teak, 4) +
      front + mirror(front) +
      shape("M-124 20L-103 -41Q-4 -47 103 -41L124 20V43Q-2 56 -124 43Z", "#a94d2b", teak, 5) +
      shape("M-124 20L-103 -41Q-4 -47 103 -41L124 20Q3 32 -124 20Z", "#ffd477", teak, 4) +
      shape("M-101 -39Q-19 -44 100 -39L104 -28Q-3 -32 -103 -26Z M-121 16L-109 -18L-36 -19L-83 19Z", "#eea347") +
      pen("M-111 -22Q-2 -20 110 -22M-117 -2Q4 3 116 -2", "#b06532", 3.6) +
      pen("M-108 -19Q-2 -16 109 -19M-115 2Q4 7 113 2M-117 17Q0 26 117 17", "#fff0a5", 4) +
      pen("M-116 29Q-30 38 115 29", "#ec9340", 6) +
      pen("M-77 -10h33M60 11l18 -1M40 -32h39M10 38l30 -1", "#ed9741", 2.6) +
      repeat(2, i => at(i ? 102 : -102, 34, dot(0, 0, 5.5, teak) + dot(-1, -1, 3.4, gold)));
  }

  function shade() {
    return wash(.27, shape("M-130 96Q-80 45 106 74Q132 66 142 95Q207 137 100 158Q13 183 -100 160Q-191 152 -130 96", dusk)) +
      wash(.33, oval(0, 113, 131, 36, "#273b39")) +
      wash(.45, oval(-100, 153, 27, 7, dusk) + oval(103, 154, 28, 7, dusk));
  }

  function sunspots() {
    return wash(.29, shape("M68 811Q119 788 160 806Q133 818 68 811M83 825Q161 808 208 826Q173 846 83 825M259 847Q295 829 363 844Q330 858 259 847M381 885Q426 866 486 879Q450 898 381 885M455 835Q550 816 568 834Q526 846 455 835M565 823Q612 795 641 814Q616 826 565 823M641 854Q711 832 782 845Q718 872 641 854M773 876Q814 857 868 868Q833 886 773 876M925 851Q965 827 1024 847Q984 860 925 851M987 809Q1088 784 1147 810Q1093 828 987 809", "#ffef7e")) +
      wash(.52, shape("M161 861Q192 839 217 849Q196 862 161 861M591 881Q623 864 634 876Q626 885 591 881M803 839Q819 824 847 836Q823 844 803 839M1052 863Q1111 848 1131 860Q1085 871 1052 863", "#fff3ad"));
  }

  function promise() {
    const ring = "M-162 135A162 65 0 1 0 162 135A162 65 0 1 0 -162 135";
    return oval(0, 122, 201, 160, ink("lamp")) +
      wash(.65, oval(0, 135, 159, 62, "#ffdf47")) +
      pen(ring, "#d3771e", 15) + pen(ring, "#ffcc30", 11) + pen(ring, light, 5) +
      pen("M-122 186Q-11 230 118 188", "#fff8c1", 3) +
      copies("glint", [[-157, 125, 1.55], [153, 110, 1.95], [121, 179, 1.28], [-103, 185, .8]]);
  }

  function butterfly() {
    return shape("M-2 0C-43 -22 -24 -38 -2 -12C6 -44 29 -43 13 -14Q29 -8 13 2Q6 5 1 -4Q-17 15 -17 -1Z", "#f77a32", "#793b2c", 3) +
      shape("M-7 -9Q-24 -14 -23 -23Q-13 -20 -7 -9M3 -7Q9 -27 17 -30Q18 -17 3 -7", "#ffdc4e") +
      pen("M0 1L-2 -14M-2 -12L-6 -23M-2 -13L1 -24", "#502e30", 2.8) +
      dot(10, -6, 3, light) + dot(-12, -1, 2.7, light);
  }

  function bouquet() {
    return shape("M7 4Q-48 -27 -45 -75Q-17 -68 7 4M12 1Q2 -54 33 -85Q43 -43 12 1M-8 2Q-48 1 -75 -32Q-42 -42 -8 2M18 1Q30 -48 78 -51Q66 -25 18 1", "#267151") +
      shape("M-4 4L-45 -75Q-37 -17 -4 4M12 0L33 -85Q8 -58 12 0M-21 -10L-75 -32Q-43 -44 -21 -10M11 6Q34 -35 78 -51Q36 -55 11 6", "#84ad42") +
      pen("M-4 4L-14 -85M12 5Q18 -44 51 -69M0 0Q-30 -46 -59 -52", "#426a33", 5) +
      print("daisy", -14, -85, 1.06) + print("rose", 51, -69, 1.35, -13) + print("peach", -59, -52, .9, 15);
  }

  function border() {
    return copies("copse", [[38, 651, 2.1], [114, 658, 1.1], [191, 654, .84], [335, 678, 1.2],
        [445, 686, .81], [722, 672, 1.12], [823, 663, 1.47], [1073, 665, 1.44], [1183, 660, 2.01]]) +
      copies("spray", [[44, 580, 1.55, 6], [86, 631, .87], [340, 626, .94], [408, 657, .51, 17],
        [741, 640, .62], [846, 619, .84, 29], [1113, 602, 1.12, -15], [1195, 575, 1.25, -3]]) +
      copies("bouquet", [[5, 723, .95, -8], [120, 683, .52, 8], [411, 701, .68, -7], [801, 695, .79, -2], [1177, 694, 1.12, 18]]) +
      copies("butterfly", [[436, 552, .84, 23], [795, 564, .72, -21], [1122, 391, .86, 18]]) +
      repeat(61, i => print(["daisy", "peach", "daisy", "rose"][i % 4],
        roll(1200), 692 + roll(291), (24 + roll(28)) / 100, roll(60)));
  }

  function floor() {
    return shape("M76 843L50 807L78 830L74 797L92 838L113 826L96 850Z M382 897L356 871L380 884V856L394 885L406 869L398 900Z M715 868L692 851L711 855L703 835L725 852L746 839L730 866Z M875 957L843 926L876 943L865 909L886 939L904 924L894 957Z", "#437a3d") +
      pen("M77 837L61 819M387 892L381 867M720 860L710 846M883 948L870 922", "#b6c84e", 4) +
      copies("petal", [[149, 881], [253, 909, .84, -27], [312, 846, .77, 13], [460, 917, 1.19, -10],
        [537, 902, .86, 22], [656, 930, 1.17, -19], [775, 875, .91, 33], [949, 886], [1042, 933, 1.1, -24]]);
  }

  function foreground() {
    return copies("copse", [[24, 981, 2.62], [164, 1025, 1.92], [275, 1028, 1.63], [495, 1041, 1.38],
        [664, 1041, 1.31], [868, 1034, 1.81], [1008, 1029, 1.92], [1168, 983, 2.81]]) +
      copies("bouquet", [[39, 928, 1.23, -18], [82, 1008, 1.26, -8], [195, 1016, .94, 9],
        [347, 1026, .96, -19], [628, 1027, .73, 13], [845, 1032, .84, -7],
        [1056, 1011, 1.09, 12], [1140, 980, 1.21, 24], [1187, 903, 1.23, -8]]) +
      copies("spray", [[0, 971, 1.51, 18], [135, 985, 1.24, 20], [304, 993, .73, -6],
        [738, 994, .9, -6], [941, 987, 1.14, 6], [1167, 968, 1.65, -12]]);
  }

  // Portraits are drawn around a common seat line. This lets the smaller
  // chairs take any of the three visitors without changing their costume.
  const umber = "#472730";
  const costumes = [
    {skin: "#ffbe80", blush: "#f38158", hair: "#502934", sheen: "#974438",
      coat: "#ec462c", trim: "#ff903b", shade: "#b73028", socks: "#ffde65"},
    {skin: "#b96746", blush: "#b4413d", hair: "#352235", sheen: "#67314a",
      coat: "#774583", trim: "#bd75a0", shade: "#492f61", socks: "#ffb572"},
    {skin: "#ffcc91", blush: "#f38c57", hair: "#963c2a", sheen: "#dc6728",
      coat: "#208e88", trim: "#69d9ae", shade: "#155964", socks: "#fff0ae"},
    {skin: "#e8a06a", blush: "#d57352", hair: "#48333a", sheen: "#ada18b",
      coat: "#356898", trim: "#729cb2", shade: "#25466a", socks: "#eb9633"}
  ];

  function hat() {
    // Broad yellow brim and red bow from the market, up close.
    return shape("M-109 -42Q-110 -62 -55 -70L60 -75Q101 -70 111 -54C113 -28 27 -30 4 -29Q-94 -26 -109 -42Z", "#ef972c", teak, 5) +
      shape("M-109 -47Q-104 -60 -58 -69L62 -73Q99 -67 110 -54Q64 -42 4 -42Q-55 -37 -109 -47", "#ffe46b") +
      shape("M-68 -56Q-68 -88 -53 -111Q-6 -132 46 -115Q61 -108 66 -63Q27 -48 -68 -56", ink("straw"), teak, 5) +
      pen("M-45 -107Q-19 -116 4 -114M-53 -96Q-41 -101 -17 -102M11 -106L34 -103M13 -96L47 -92", "#fff09e", 5) +
      shape("M-67 -80Q-24 -68 63 -83L68 -59Q13 -42 -69 -56Z", "#ed4325", "#963529", 3.5) +
      pen("M-42 -71Q8 -66 37 -74", "#ff8841", 4) +
      shape("M-64 -67Q-110 -72 -107 -102Q-98 -119 -82 -106Q-64 -90 -64 -67M-67 -66Q-106 -47 -115 -69Q-107 -88 -67 -66", "#d6332b", "#852b2b", 4) +
      pen("M-73 -78Q-96 -99 -99 -92M-82 -68Q-92 -72 -103 -69", "#ff9152", 5) +
      dot(-65, -68, 13, "#862d2a") + dot(-65, -69, 10, "#f6562f") +
      pen("M-105 -49Q-35 -38 34 -48M62 -52L95 -56", "#fff5ae", 4);
  }

  function cap() {
    return shape("M-68 -45Q-91 -58 -76 -83Q-64 -104 -27 -95Q13 -116 52 -98Q86 -91 79 -64Q75 -53 59 -51L60 -39L-62 -33Z", "#fff1ba", sea, 5) +
      shape("M-69 -63Q-77 -88 -30 -90Q4 -112 43 -94Q1 -96 -15 -72Z", "#fffde8") +
      shape("M-66 -60Q0 -73 64 -62L63 -42L-61 -31Z", "#207976", sea, 3.8) +
      shape("M-44 -35Q9 -61 65 -46Q97 -38 68 -29Q41 -34 -44 -25Z", "#234455", umber, 4) +
      pen("M-39 -31Q12 -39 68 -35", gold, 4) +
      dot(19, -66, 16, sea) + dot(19, -66, 13, gold) +
      shape("M19 -76L22 -69L29 -67L23 -62L25 -56L18 -60L11 -55L13 -63L9 -68L16 -69Z", light);
  }

  function curls() {
    const puff = shape("M-28 -17C-32 -31 -13 -39 -4 -34Q10 -45 23 -27Q35 -28 36 -6Q51 3 34 20Q32 37 10 34Q-4 46 -23 36Q-41 32 -34 13Q-52 6 -42 -10Q-37 -17 -28 -17Z", "#302035", umber, 4) +
      pen("M-28 -7Q-31 -19 -19 -22M-8 -22Q-3 -31 6 -26M19 -18Q28 -17 26 -10M-16 3Q-12 -6 -5 -4", "#61364e", 6);
    return at(-58, -54, puff, .96) + at(53, -61, puff, .81, 28) +
      shape("M-60 17Q-90 21 -77 -18Q-94 -43 -65 -61Q-56 -84 -29 -79Q-9 -98 15 -83Q37 -91 53 -65Q79 -61 70 -36Q89 -8 62 13Z", "#352235", umber, 4);
  }

  function fringe(who, hair, sheen) {
    if (who === 1) {
      return shape("M-65 12Q-75 -35 -45 -56Q-9 -84 40 -59Q70 -44 64 -11Q46 -16 41 -38Q34 -24 17 -28Q5 -24 0 -38Q-8 -19 -25 -24Q-40 -10 -46 -21Q-41 6 -59 14Z", hair) +
        pen("M-38 -39Q-32 -53 -24 -43M-17 -47Q-14 -60 1 -58M11 -53Q23 -61 30 -49M-61 -21Q-59 -33 -51 -32", sheen, 6) +
        print("daisy", -63, -42, 1.11, -18) + print("peach", -39, -62, .71, 15) +
        shape("M-61 -59Q-73 -75 -61 -85Q-53 -70 -61 -59M-49 -49Q-33 -53 -27 -38Q-45 -35 -49 -49", "#9ac949");
    }
    const sweep = shape("M-69 0Q-78 -47 -44 -60Q6 -93 47 -56Q74 -42 66 1L52 -7Q43 -18 40 -36Q25 -16 3 -20Q10 -25 9 -36Q-18 -10 -37 -20Q-55 -16 -50 10L-61 17Z", hair) +
      pen("M-36 -31Q-23 -28 -10 -44M9 -35Q15 -40 17 -47M48 -36Q53 -25 57 -25", sheen, 6);
    if (who !== 3) return sweep;
    return sweep + shape("M-70 7Q-85 -10 -71 -41Q-98 -57 -82 -68Q-70 -61 -54 -67Q-39 -94 -25 -92L-17 -80Q25 -105 59 -65Q88 -49 65 4L57 -29Q47 -55 27 -62Q-33 -39 -49 -26L-60 7Z", hair, umber, 4) +
      shape("M-64 4Q-71 -10 -71 -36Q-65 -22 -56 -25Q-67 -42 -57 -52Q-44 -37 -19 -47Q-39 -28 -52 -25L-53 11Z M56 -40Q75 -35 66 -1L60 -10Z", sheen) +
      pen("M-29 -71Q-9 -88 16 -81M-43 -65Q-35 -61 -22 -64M27 -76Q37 -74 42 -68", "#876666", 6);
  }

  function features(who, skin, blush) {
    const eye = oval(0, 0, 6.5, 9, "#2e2028") + dot(-1, -4, 2.6, "#fffce1");
    let eyes = at(-17, 6, eye) + at(39, 5, eye, .94);
    if (who === 1) {
      eyes += pen("M-20 1L-26 -2M40 0L45 -2", "#302030", 4) +
        dot(-53, 27, 6.5, gold) + dot(62, 23, 5, gold);
    }
    if (who === 2) {
      eyes += shape("M-25 25h1M-31 20h1M-36 25h1M46 17h1M43 24h1M52 21h1", "none", "#b35232", 4.5);
    }
    const smile = pen("M1 31Q12 43 25 29", "#6c2d29", 4.5);
    const cheeks = wash(.84, oval(-34, 22, 15, 8, blush) + oval(50, 19, 10, 7, blush));
    const brows = pen("M-29 -12Q-21 -18 -11 -14M32 -15Q39 -20 46 -14", umber, 4);
    if (who !== 3) {
      return cheeks + eyes + brows + smile +
        pen("M14 13L17 18L12 19", who === 1 ? "#8a3b30" : "#dc7247", 3.5);
    }
    const glasses = "M-34 7a18 18 0 1 0 36 0a18 18 0 1 0 -36 0 M23 6a16 17 0 1 0 32 0a16 17 0 1 0 -32 0 M2 5Q11 -3 23 5 M-57 -1L-35 4 M54 3L64 -2";
    return cheeks + pen("M-25 10Q-17 -1 -9 9M32 9Q39 -2 46 8", umber, 4.7) +
      pen("M-32 -15Q-22 -23 -8 -19M29 -20Q39 -26 49 -18", "#493031", 7) +
      pen(glasses, "#442939", 6) + pen(glasses, "#ebad58", 2.7) +
      pen("M-30 6L-23 -2M26 4L31 -3", light, 3.5) +
      pen("M0 38Q12 50 24 36", "#6c2d29", 4.5) +
      shape("M12 31Q-3 44 -22 30Q-14 32 -7 24Q-2 15 12 19Q21 15 30 23Q35 28 43 28Q25 42 12 31Z", "#51343a") +
      pen("M-12 32L-4 28M31 29L35 30", "#9d8980", 3) +
      oval(12, 15, 9, 7, "#d86c4e") + oval(11, 12, 7, 4, skin);
  }

  function head(who) {
    const {skin, blush, hair, sheen} = costumes[who];
    const ear = dot(0, 0, 17, umber) + dot(0, -1, 13, skin) + pen("M-6 1Q-3 -7 4 0", blush, 4.5);
    return (who === 1 ? curls() :
      shape("M-49 48Q-68 40 -65 24Q-81 19 -73 -6Q-87 -38 -56 -63Q-20 -95 31 -71Q82 -60 72 -12Q84 2 63 25Q59 43 48 46Z", hair, umber, 5)) +
      at(61, 11, ear, .78) +
      shape("M-60 9Q-73 -31 -42 -52Q1 -82 48 -47Q67 -31 63 5Q70 20 60 34Q49 58 10 62Q-25 64 -44 43Q-56 31 -60 9Z", skin, umber, 4.6) +
      wash(.34, shape("M-60 2Q-56 -48 6 -52L55 -28Q-16 -30 -40 1Q-45 42 0 60Q-54 55 -60 2", blush)) +
      at(-57, 12, ear) +
      fringe(who, hair, sheen) + features(who, skin, blush) +
      (who === 0 ? hat() : who === 2 ? cap() : "");
  }

  function boots() {
    return shape("M-16 1Q-18 11 -13 18Q4 24 29 16Q39 11 35 0Q32 -10 16 -11L14 -20L-13 -21Z", "#813e29", umber, 4.5) +
      shape("M-12 -2Q-6 -15 10 -12L16 -5Q1 -4 -5 9L-12 9Z", "#a85a32") +
      pen("M-13 13Q25 15 33 5", "#43262c", 6) +
      pen("M-8 -12L9 -10M-6 -6L11 -4M21 -5L27 -4", "#ffc86d", 3.7);
  }

  function legs(who) {
    const boot = shape("M-15 38H15V90H-15Z", costumes[who].socks, umber, 4.2) +
      pen("M-12 71H12", "#d46f37", 5) + at(0, 100, boots()) +
      shape("M-21 4C-24 -26 23 -27 21 4L19 53H-20Z", "#284457", umber, 4.5) +
      shape("M-21 46H20V59Q-1 63 -21 59Z", "#527080", umber, 4) +
      pen("M-14 3Q-11 -8 -2 -8M-14 8V36", "#53717b", 5);
    return oval(0, -5, 52, 24, umber) +
      at(-28, 2, mirror(boot), 1, [8, -6, 13][who]) +
      at(28, 2, boot, .97, [-11, 5, -4][who]);
  }

  function crossedLegs() {
    return shape("M-8 8C-56 -32 -110 -2 -79 33Q-55 57 -8 52Q50 55 73 30C111 -4 49 -32 -8 8Z", "#2a4655", umber, 5) +
      at(-40, 52, mirror(boots()), 1, -10) +
      pen("M61 16L-14 51", umber, 39) + pen("M61 16L-14 51", "#2a4655", 31) +
      at(41, 53, boots()) +
      pen("M-60 16Q-38 42 14 53", umber, 40) +
      pen("M-60 16Q-38 42 14 53", "#304d61", 32) +
      pen("M-66 14Q-52 29 -33 34M7 41L2 58M56 4L47 7", "#587682", 7);
  }

  function lap(who) {
    // At the square the visitor folded a paper fish to bring to Dad.
    if (who === 0) return at(2, -46,
      shape("M-47 -2L-9 -30L26 -12L49 -24L43 0L49 18L24 10L-6 26Z", "#1d807b", umber, 4) +
      shape("M-44 -2L-9 -28L-6 2L23 -10L-6 23Z", "#68dbb6") +
      shape("M-9 -28L23 -11L-6 1ZM26 -9L45 -19L36 -2Z M-22 -4L-4 -6L-14 5Z", "#fff6c4") +
      dot(-29, -6, 3.7, umber), .94, -8);
    if (who === 1) return pen("M-19 -6L5 -38L30 -62M-12 -10L10 -61", "#204d44", 5) +
      shape("M-5 -24Q-27 -26 -21 -48Q-2 -45 -5 -24M3 -34Q16 -50 29 -33Q20 -22 3 -34", "#7eb448") +
      print("daisy", 11, -65, 1.05, -12) + print("peach", 29, -58, .84, 16);
    return "";
  }

  function collar(who) {
    if (who === 0) return shape("M-42 -102Q6 -85 42 -107L39 -87Q0 -71 -39 -89Z", "#ffed9b", "#a13e2b", 3.6) +
      pen("M-31 -95Q1 -85 31 -98", "#fffde0", 5) +
      pen("M-46 -8L34 -90", "#692e2b", 13) + pen("M-46 -8L34 -90", "#ab5028", 7);
    if (who === 1) return shape("M-39 -99L-5 -88L33 -104C49 -85 23 -65 1 -84Q-30 -63 -39 -99Z", "#fff3bd", umber, 3.9) +
      dot(1, -85, 7, gold);
    if (who === 2) return shape("M-39 -101L32 -101L17 -62L-9 -65Z", "#fff9ce", sea, 4) +
      pen("M-21 -88H24M-12 -76H18M-41 -51H40M-43 -31H42", "#ffebb2", 8) +
      shape("M-40 -102Q12 -79 40 -108L12 -62L4 -65L-6 -58Z", "#1e6370", umber, 3) +
      pen("M-34 -96L-6 -66M35 -99L12 -70", light, 4) +
      shape("M-9 -65L8 -67L15 -38L5 -42L-4 -31Z", "#f15a30", teak, 3);
    return shape("M-29 -98L29 -98L0 -29Z", "#fff1b2", dusk, 3) +
      pen("M-24 -84H21M-17 -70H15M-8 -54H10", "#cf6946", 6) +
      pen("M-41 -98L-3 -24M38 -96L1 -24", "#759daa", 9);
  }

  function jacket(who) {
    const {skin, coat, trim, shade} = costumes[who];
    const arm = shape("M-44 -87Q-64 -76 -69 -33Q-73 -19 -55 -12L-30 -9L-23 -42L-37 -49L-35 -69", coat, umber, 5) +
      pen("M-43 -73Q-56 -63 -60 -41", trim, 6) +
      shape("M-51 -20Q-27 -4 -20 -15Q-5 -34 -32 -40Q-44 -42 -51 -20", skin, umber, 4.5) +
      shape("M-49 -44L-33 -38L-43 -11L-61 -17Z", shade, umber, 4) +
      pen("M-40 -37L-48 -17", trim, 4.5);
    const scarf = shape("M-33 -89Q-84 -75 -111 -101L-102 -79L-119 -69Q-78 -49 -26 -81Z", "#fff0a4", teak, 4) +
      pen("M-109 -70Q-102 -67 -96 -67L-88 -87M-79 -68L-75 -85", "#f05a35", 4);
    return (who === 0 ? scarf : "") +
      shape("M-44 -88Q-25 -112 -10 -116H15Q41 -111 50 -79L55 -7Q16 7 -51 -6Z", coat, umber, 5) +
      shape("M-50 -7L-39 -75Q-34 -20 -24 -13L46 -15L51 -6Z", shade) +
      pen("M0 -90L3 -3", shade, 4.5) + collar(who) +
      repeat(3, i => dot(7, -59 + i * 20, 4, gold)) +
      lap(who) + arm + mirror(arm);
  }

  function portrait(who) {
    const x = who === 3 ? 5 : 0;
    return (who === 3 ? crossedLegs() : legs(who)) +
      jacket(who) + at(x, -165, head(who), who === 3 ? 1.05 : 1, [-4, 5, -3, -8][who]);
  }

  function blocks() {
    return colors() +
      block("glint", shape("M0 -14Q2 -1 13 0Q1 2 0 15Q-2 1 -14 0Q-2 -2 0 -14", "#fffdeb")) +
      block("petal", shape("M-11 4Q-5 -9 11 -7Q7 8 -11 4", "#ffae7b", "#df6550", 1.4) +
        pen("M-5 1L6 -4", light, 2.7)) +
      block("copse", copse()) + block("cottage", cottage()) + block("sail", sail()) +
      block("rushes", rushes()) + block("lilies", lilies()) +
      block("peach", blossom("#ff8760", "#ffdda0", "#f07b28")) +
      block("rose", blossom("#c83835", "#ff6042", "#ffcc39")) +
      block("daisy", blossom("#ffda73", "#fffcd7", "#ffac25")) +
      block("spray", spray()) + block("bouquet", bouquet()) + block("butterfly", butterfly()) +
      block("shadow", frond(214, "#154e4b", "#207254", "#468b49")) +
      block("willow", frond(182, "#20654e", "#528e41", "#8db040")) +
      block("lit", frond(126, "#549044", "#9bbf44", "#d6da55")) +
      block("strand", strand()) +
      block("chair", chair()) + block("shade", shade()) +
      repeat(4, i => block("portrait-" + i, portrait(i)));
  }

  const positions = [228, 600, 972], seat = 690;
  host.innerHTML = `<svg xmlns="http://www.w3.org/2000/svg" aria-hidden="true" focusable="false"
    viewBox="0 0 1200 1000" width="100%" height="100%" preserveAspectRatio="xMidYMid slice"
    stroke-linecap="round" stroke-linejoin="round">
    <defs>${blocks()}</defs>
    ${sky() + water() + harbor() + grass() + willow() + rays() + bells() + border()}
    ${positions.map(x => print("shade", x, seat)).join("")}
    ${sunspots()}
    <g data-promise="" display="none">${promise()}</g>
    ${positions.map((x, i) => print("chair", x, seat, 1, i - 1)).join("")}
    ${floor()}
    <g data-portraits=""></g>
    ${foreground()}
    ${wash(.095, shape("M0 0H1200V1000H0Z", ink("paper")))}
  </svg>`;

  // Keep the print intact on each move. Only a handful of references to
  // the portraits and the gold pool around a promised chair ever change.
  const glow = host.querySelector("[data-promise]");
  const portraits = host.querySelector("[data-portraits]");
  function visitor(who, facingLeft) {
    if (!Number.isInteger(who) || !costumes[who]) return "";
    const picture = print("portrait-" + who, 0, 0);
    return facingLeft ? mirror(picture) : picture;
  }

  function sitting(people, index, father) {
    if (!people.length) return "";
    const dad = father && people.includes(0);
    const side = index === 2 ? -1 : 1;
    let art = wash(.36, oval(0, 4, 87, 16, teak)) + visitor(people[0], side < 0);
    // Extra portraits form a row just in front of the first one. Dad takes
    // no portrait place and sits cross-legged on the grass beside the family.
    const extras = people.slice(1);
    extras.forEach((who, i) => {
      const offset = (i === 0 ? 1 : -1) * (dad ? -side : side) * 101;
      art += at(offset, 75, print("shade", 0, 0) + print("chair", 0, 0) +
        visitor(who, offset > 0), .68);
    });
    if (dad) {
      const full = extras.length === 2;
      art += at(full ? 0 : side * 119, full ? 222 : 172,
        wash(.35, oval(0, 60, 111, 19, dusk)) + visitor(3, side > 0), full ? .81 : .91);
    }
    return at(positions[index], seat, art);
  }

  return function update({chairs = [[], [], []], father = false, selected = -1}) {
    const crowded = chairs[selected]?.length > 1;
    glow.setAttribute("display", positions[selected] ? "inline" : "none");
    glow.setAttribute("transform", `translate(${positions[selected] || 0} ${seat + (crowded ? 32 : 0)}) scale(${crowded ? 1.12 : 1})`);
    portraits.innerHTML = chairs.map((people, i) => sitting(people, i, father)).join("");
  };
}
