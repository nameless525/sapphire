// Optional interaction checks. Requires the Playwright library and the selected browser.
// From the kit root run node designs/tools/valley/check-lab.cjs [chromium|webkit].
// Set M7_BROWSER_PATH only to use a separately installed trusted compatible browser.
"use strict";
const playwright = require("playwright");
const assert = require("node:assert/strict");
const { pathToFileURL } = require("node:url");
const path = require("node:path");
const target = pathToFileURL(path.resolve(__dirname, "../../m7-valley-lab.html")).href;
const engine = process.argv[2] || "chromium";
if (!["chromium", "webkit"].includes(engine) || process.argv.length > 3)
  throw Error("Select chromium or webkit");

async function sweep(page, width) {
  const errors = [];
  page.setDefaultTimeout(12000);
  page.on("console", (m) => {
    if (m.type() === "error") errors.push(m.text());
  });
  page.on("pageerror", (e) => errors.push(e.message));
  // A file URL is the only resource the study needs. Deny remote requests on both engines.
  await page.route(/^https?:/, async (route) => {
    errors.push(route.request().url());
    await route.abort();
  });
  page.on("request", (r) => {
    if (!r.url().startsWith("file:")) errors.push(r.url());
  });
  await page.goto(target, { waitUntil: "load" });
  for (const panel of [
    "winter",
    "kettle",
    "gangway",
    "alley",
    "trade",
    "hook",
    "shade",
    "watch",
    "load",
    "light",
  ]) {
    if (panel !== "winter") await page.locator('nav a[href="#' + panel + '"]').click();
    await page.waitForSelector("#" + panel + " h1");
    await page.waitForTimeout(90);

    const extra = await page.evaluate(() => {
      const selected = [...document.querySelectorAll("nav a[aria-current=page]")];
      if (selected.length !== 1 || !document.querySelector(selected[0].hash + ":not([hidden])"))
        throw Error("Navigation does not match study");
      return document.documentElement.scrollWidth - innerWidth;
    });
    assert.ok(extra <= 1, panel + " page overflow at " + width);
  }
  if (width === 1416) {
    // WebKit used to leave the first row of the article on top of the navigation
    // after reflowing the titles. Ask the browser what each click would actually hit.
    for (const w of [1440, 1391, 1346, 1345, 1200, 990, 890, 781, 630, 510, 480, 390, 340, 320, 1416]) {
      await page.setViewportSize({ width: w, height: 980 });
      await page.evaluate(
        () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))),
      );
      const failures = await page.evaluate(() => {
        const result = [];
        if (document.documentElement.scrollWidth > innerWidth + 1) result.push("width");
        for (const link of document.querySelectorAll("nav a")) {
          const r = link.getBoundingClientRect();
          if (
            r.bottom > document.querySelector("header").getBoundingClientRect().bottom + 1 ||
            document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2) !== link
          )
            result.push(link.hash);
        }
        return result;
      });
      assert.deepEqual(failures, [], "Overlapping navigation at " + w + "px: " + failures);
    }
  }
  await page.locator("#aperture").selectOption("paid_shut");
  assert.match(await page.locator(".opt-rooms figcaption").innerText(), /zero/);
  await page.locator("#weather").selectOption("2");
  await page.locator("#height").selectOption("1");
  assert.match(await page.locator(".opt-caption").innerText(), /submerged/);
  const assertText = async (selector, re) => assert.match(await page.locator(selector).innerText(), re);
  await winter();
  async function winter() {
    await page.locator('nav a[href="#winter"]').click();
    await page.waitForSelector("#winter h1");
    await assertText("#compare", /Delivered/);
    await page.locator("#swap").click();
    await assertText(".result:first-child", /Shortfall/);
    await page.locator('[data-factor="1"][data-level="1"]').click();
    await assertText(".result:first-child", /Delivered/);
    await page.locator("#preset").selectOption("3062");
    await page.locator('[data-date="5"]').click();
    await assertText("#journal", /loop and cross/);
    await page.locator("#perspective").selectOption("guest");
    await assertText("#journal", /Released/);
    assert.doesNotMatch(await page.locator("#journal").innerText(), /Kit|WS2|sacks/);
    await page.locator("#perspective").selectOption("operator");
    await assertText("#journal", /Kit/);
    await page.locator("#perspective").selectOption("studio");
    await page.locator("[data-parent]").first().click();
    await page.waitForSelector(".entry.chosen");
    await page.locator("#preset").selectOption("767");
    await page.locator('[data-visit="2"]').click();
    await assertText("#visits .reply", /Loaves 1/);
    await page.locator("#preset").selectOption("1012");
    await page.locator('#explain [data-case="1014"]').click();
    assert.equal(await page.locator("#number").inputValue(), "1014");
    await page.locator("#guide-open").click();
    await page.keyboard.press("Escape");
  }
  await kettle();
  async function kettle() {
    await page.locator('nav a[href="#kettle"]').click();
    const tea = page.locator(".kt-caption");
    assert.match(await tea.innerText(), /Yuni has/);
    assert.match(await page.locator(".kt-day").innerText(), /120 s/);
    await page.locator("#kt-second").click();
    assert.match(await tea.innerText(), /ochre is yours/);
    await page.locator(".skip").focus();
    await page.keyboard.press("Enter");
    assert.equal(await page.evaluate(() => document.activeElement.id), "main");
    assert.equal(new URL(page.url()).hash, "#kettle");
    assert.match(await page.locator(".kt-day").innerText(), /119 s/);
    await page.locator("#kt-case").selectOption("2");
    assert.match(await page.locator(".kt-day").innerText(), /Mist/);
    await page.locator("#kt-case").selectOption("8");
    assert.match(await page.locator(".kt-story").innerText(), /misses the shift/);
    await page.locator("#kt-case").selectOption("9");
    assert.match(await page.locator(".kt-day").innerText(), /shutter/);
    assert.match(await page.locator(".kt-story").innerText(), /spends the charcoal/);
    assert.match(await tea.innerText(), /ochre is yours/);
    await page.locator("#kt-reset").click();
    await page.locator(".kt-writer summary").click();
    await page.locator("[data-kt=returns]").check();
    assert.match(await page.locator(".kt-story").innerText(), /Kit stays away/);
    await page.locator("[data-kt=buy]").check();
    await page.locator("[data-kt=player_order]").check();
    assert.match(await tea.innerText(), /packet is left/);
    await page.locator("#kt-reset").click();
    await page.locator("#kt-player").click();
    assert.match(await tea.innerText(), /Sold out/);
    assert.doesNotMatch(await page.locator(".kt-grid").innerText(), /Kit|Yuni|charcoal|invitation/);
    assert.match(await page.locator(".kt-grid").innerText(), /Nell and Bram/);
    await page.locator("#kt-author").click();
    await page.locator('[data-day="4"]').click();
    assert.match(await page.locator(".kt-day").innerText(), /installing/);
    assert.ok(await page.locator('[data-day="4"][aria-pressed="true"]').isVisible());
    if (width === 1416) {
      const states = await page.evaluate(() => {
        const { nodes, root, outcomes } = sapphireWinter.kettle;
        const outcomesSeen = new Set(),
          branches = new Set();
        for (let mask = 0; mask < 32768; ++mask) {
          let ref = root;
          while (ref >= 0) {
            branches.add(ref);
            const [axis, a, b] = nodes[ref];
            ref = mask & (1 << axis) ? b : a;
          }
          outcomesSeen.add(~ref);
          const r = outcomes[~ref],
            p = r.player;
          if (
            +p.ochre + +r.ochre + p.stock !== 1 ||
            p.coins + 2 * p.ochre !== 2 ||
            r.wages + 2 * r.ochre !== 2
          )
            throw Error("asset conservation");
        }
        return [branches.size, outcomesSeen.size];
      });
      assert.deepEqual(states, [81, 79]);
    }
  }
  await gangway();
  async function gangway() {
    await page.locator('nav a[href="#gangway"]').click();
    const gangSet = page.locator(".gangway-presets button");
    const gangLaunch = () =>
      page
        .locator(".gangway-ledger tbody tr")
        .evaluateAll((rows) =>
          rows.map((r) => [+r.querySelector("th span").textContent, +r.querySelector("button").value]),
        );
    assert.deepEqual((await gangLaunch()).slice(0, 2), [
      [2, 180],
      [4, 264],
    ]);
    await gangSet.nth(1).click();
    assert.deepEqual(await gangLaunch(), [
      [2, 180],
      [1, 1212],
      [3, 1296],
      [4, 1800],
    ]);
    await page.locator(".gangway-ledger button").last().click();
    assert.equal(await page.locator(".gangway-view").inputValue(), "4");
    assert.equal(await page.locator(".gangway-track input").inputValue(), "1800");
    await page.locator(".gangway-live").click();
    await page.locator(".gangway-jumps button").first().click();
    await page.locator(".gangway-live").click();
    assert.equal((await gangLaunch())[0][1], 528);
    await page.locator(".gangway-play").click();
    await page.waitForFunction(() => +document.querySelector(".gangway-track input").value > 0);
    await page.locator(".gangway-play").click();
    assert.ok(Number(await page.locator(".gangway-track input").inputValue()) > 0);
    const adversary = page.locator(".gangway-orders button");
    assert.equal(await adversary.count(), 6);
    for (let o = 0; o < 6; o++) {
      await adversary.nth(o).click();
      assert.match(await page.locator(".gangway-attack h3").innerText(), /misses by/);
    }
    await gangSet.nth(2).click();
    await page.locator(".gangway-view").selectOption("0");
  }
  await alley();
  async function alley() {
    await page.locator('nav a[href="#alley"]').click();
    assert.equal(await page.locator("#alley-order").inputValue(), "IICCWW");
    await page.locator('[data-alley-shift="none"]').click();
    await assertText(".alley-caption", /toll road/);
    await page.locator('[data-alley-shift="both"]').click();
    await assertText(".alley-caption", /Jun takes the alley/);
    const hearing = await page.locator(".alley-test").innerText();
    await page.locator('[data-alley-omit="0"]').click();
    assert.notEqual(await page.locator(".alley-test").innerText(), hearing);
    await page.locator('[data-alley-night="4"]').click();
    await page.locator('[data-alley-night="5"]').click();
    assert.equal(await page.locator("#alley-order").inputValue(), "IICWCW");
    await assertText(".alley-caption", /toll road/);
    await page.locator('[data-alley-shift="none"]').click();
    await assertText(".alley-caption", /Jun takes the alley/);
  }
  await apprenticeship();
  async function apprenticeship() {
    await page.locator('nav a[href="#trade"]').click();
    await page.locator('#trade [data-input="absent"]').selectOption("0");
    await assertText(".calendar", /costs 1/);
  }
  await bronzeWatch();
  async function bronzeWatch() {
    await page.locator('nav a[href="#watch"]').click();
    await page.locator('#watch [data-input="channel"]').selectOption("private");
    await assertText(".route-sky h2", /No guaranteed/);
    await page.locator("#independent").click();
    await assertText(".route-sky h2", /plan works/);
    await assertText("#crossing", /High stair/);
    assert.equal(await page.locator("#bs-lean").inputValue(), "47");
    await page.locator('[data-bs-room="rail92"]').click();
    await assertText(".bs-proof", /No guaranteed read/);
    await page.locator('[data-bs-room="rail93"]').click();
    await assertText(".bs-proof", /A read is guaranteed/);
    await page.locator('[data-bs-mode="dark"]').click();
    await assertText(".bs-blackout", /No full read/);
    await page.locator('[data-bs-half="156"]').click();
    await assertText(".bs-blackout", /A full read fits/);
    await page.locator('[data-bs-mode="replay"]').click();
    await page.locator("#bs-case").selectOption("snuff");
    await assertText(".bs-outcome", /No guaranteed crossing/);
    await page.locator("#bs-case").selectOption("stair");
    await assertText(".bs-outcome", /plan works on both tides/);
    await assertText(".route-sky h2", /plan works/);
  }
  await rack();
  async function rack() {
    await page.locator('nav a[href="#hook"]').click();
    await assertText("#rack-left", /3 of 3/);
    await page.locator(".shelf-study summary").click();
    await page.locator('[data-shelf="44"]').click();
    await assertText("#shelf-both", /Basket 39 goes on the boat/);
    await page.locator('[data-shelf="46"]').click();
    await assertText("#shelf-both", /Basket 39 expired/);
    for (const s of [3, 4, 5]) {
      await page.selectOption("#shelf-size", String(s));
      await page.evaluate(() => {
        for (let d = 1; d <= 56; d++) {
          const r = document.querySelector("#shelf-turn");
          r.value = d;
          r.dispatchEvent(new Event("input"));
          const k = +document.querySelector("#shelf-size").value,
            j = k - 3;
          for (const [a, n] of ["plain", "recall"].entries()) {
            const f = sapphireWinter.hook.shelf[n].frames[d - 1],
              c = document.querySelectorAll("#shelf-both>div")[a];
            if (
              c.querySelector("svg").getAttribute("aria-label") !==
              "Available before sailing, " + (f.before[j].join(", ") || "empty")
            )
              throw Error("recall");
            if (f.used[j] !== null && !c.textContent.includes("Basket " + f.used[j] + " goes"))
              throw Error("customer");
          }
          if (document.documentElement.scrollWidth > innerWidth + 1) throw Error("shelf overflow");
        }
      });
    }
    await page.locator(".shelf-study summary").click();
    await page.locator("#parcel-title").click();
    await page.locator('[data-parcel="1"]').click();
    await assertText("#parcel-step", /24 instead of 26/);
    await page.locator('[data-parcel="19"]').click();
    await assertText("#parcel-step", /Basket 53/);
    await page.locator("#parcel-title").click();
    await page.locator('[data-turn="24"]').click();
    await assertText("#rack-right", /4 of 4/);
    await page.locator('[data-turn="56"]').click();
    await assertText("#rack-left", /No spare/);
    await assertText("#rack-right", /basket 53/);
    await assertText("#rack-note", /Basket 53/);
    await page.locator("#hire-day").selectOption("later");
    await page.locator('[data-turn="39"]').click();
    await assertText("#rack-note", /basket 39/);
    await page.locator("#craft-case").selectOption("edge");
    await assertText("#craft-summary", /199 of 200/);
    await page.locator("#craft-case").selectOption("extra");
    await assertText("#craft-summary", /Crop lost on 28/);
    await page.locator('[data-window="12"]').click();
    await assertText("#proof-reading", /3 hooks/);
    await page.locator('[data-window="13"]').click();
    await assertText("#proof-reading", /harvest 86/);
    await page.locator("#contract-length").selectOption("8");
    await assertText("#proof-reading", /No finite rack/);
  }
  await shade();
  async function shade() {
    await page.locator('nav a[href="#shade"]').click();
    await assertText("#knot-note", /Moon is blocked/);
    await page.locator('#loom-art [data-peg="2"] circle').click();
    await assertText("#knot-note", /Sun is blocked/);
    await page.locator('[data-tie="1"]').click();
    await assertText("#knot-note", /Both skies/);
    await page.locator('[data-ending="0"]').click();
    await assertText("#pin-sky", /4/);
    await page.locator("#cloth-memory").selectOption("missed");
    await assertText("#visits-reading", /11 . 12/);
    for (let k = 0; k < 3; k++) await page.locator("#repair-next").click();
    await assertText("#repair-log", /21 min/);
    await page.locator("#reset-cloth").click();
    await page.locator("#cloth-cut").selectOption("2");
    await page.locator('[data-knot="3"]').click();
    await assertText("#knot-note", /Both skies/);
    await page.locator("#first-fold").selectOption("2");
    await assertText("#knot-note", /Both wings/);
    if (width === 1416) {
      await page.evaluate(() => {
        const click = (sel) => document.querySelector(sel).click();
        const select = (sel, val) => {
          const node = document.querySelector(sel);
          node.value = val;
          node.dispatchEvent(new Event("change"));
        };
        for (const [f, fit] of sapphireWinter.shade.fits.entries()) {
          select("#cloth-cut", f);
          for (const [n, m] of fit.methods.entries()) {
            click('[data-tie="' + n + '"]');
            for (const [i, options] of m.first.entries()) {
              select("#first-fold", i);
              const loops = [...document.querySelectorAll("[data-knot]:enabled")].map(
                (b) => +b.dataset.knot,
              );
              if (loops.join() !== options.map((o) => o.loop).join()) throw Error("reach");
              for (const option of options) {
                click('[data-knot="' + option.loop + '"]');
                for (const [k, row] of option.reply.entries()) {
                  const e = document.querySelector('[data-ending="' + k + '"]');
                  if (e.disabled !== !row.length) throw Error("enabled");
                  if (row.length) {
                    e.click();
                    if (+document.querySelector(i < 2 ? "#pin-sky" : "#pin-wing").textContent !== row[0])
                      throw Error("reply");
                  }
                }
              }
            }
          }
        }
        for (const mode of ["four", "later"]) {
          select("#hire-day", mode);
          for (let t = 1; t <= 56; t++) {
            const n = document.querySelector("#rack-turn");
            n.value = String(t);
            n.dispatchEvent(new Event("input"));
            for (const [k, d] of [
              ["left", "three"],
              ["right", mode],
            ]) {
              const a = sapphireWinter.hook[d][t - 1],
                q = document.querySelector("#rack-" + k);
              if (
                !q.textContent.includes(a.earned.cook + "") ||
                !q.textContent.includes(a.hooks.length + " of " + a.places)
              )
                throw Error("rack");
            }
          }
        }
        const ids = [...document.querySelectorAll("[id]")].map((x) => x.id);
        if (ids.length !== new Set(ids).size) throw Error("id collision");
      });
    }
  }
  await sharedWeight();
  async function sharedWeight() {
    await page.locator('nav a[href="#load"]').click();
    await page.waitForSelector(".swivel-study canvas");
    await assertText(".swivel-pair figure:first-child strong", /19.723 mm overlap/);
    await assertText(".swivel-pair figure:last-child strong", /11.565 mm clear/);
    await page.locator('.swivel-beats button[value="108"]').click();
    await assertText(".swivel-explain h3", /too late/);
    await assertText(".swivel-pair figure:first-child strong", /1.686 mm clear/);
    await page.locator(".swivel-jump").click();
    assert.equal(await page.locator(".load-track input").inputValue(), "108");
    assert(await page.locator(".load-planned").isChecked());
    await page.locator(".load-research summary").click();
    await page.waitForFunction(
      () => document.querySelector(".load-evidence tbody td").textContent.length > 0,
    );
    const notes = await page.locator(".load-evidence table").innerText();
    const info = await page.locator(".load-book").innerText();
    await page.locator(".load-planned").uncheck();
    assert.notEqual(notes, await page.locator(".load-evidence table").innerText());
    assert.equal(info, await page.locator(".load-book").innerText());
    await page.locator(".load-planned").check();
    assert.equal(notes, await page.locator(".load-evidence table").innerText());
    await page.locator(".load-takes button").nth(1).click();
    await assertText(".load-verdict h3", /denied/);
    await page.locator(".load-takes button").nth(2).click();
    await assertText(".load-verdict h3", /cancelled/);
    await page.locator('.swivel-beats button[value="125"]').click();
    await page.locator(".swivel-play").click();
    await assertText(".swivel-play", /Pause/);
    await page.locator(".swivel-play").click();
    await page.locator(".swivel-angle input").focus();
    await page.keyboard.press("End");
    await assertText(".swivel-angle span", /^38°$/);
    if (width === 1416) {
      for (const angle of [0, -38, 38]) {
        await page.locator(".swivel-angle input").evaluate((n, v) => {
          n.value = v;
          n.dispatchEvent(new Event("input"));
        }, angle);
        for (let i = 0; i < 24; i++) {
          await page.locator(".swivel-graph input").evaluate((slider, i) => {
            const k = sapphireSwivel.trace.knots[i];
            slider.value = k.tick;
            slider.dispatchEvent(new Event("input"));
            if (document.querySelector(".swivel-explain .kicker span").textContent !== String(k.tick))
              throw Error("wrong tick");
            const pair = document.querySelectorAll(".swivel-pair strong");
            for (let j = 0; j < 2; j++) {
              const g = sapphireSwivel.gaps_mm[i][j];
              if (pair[j].textContent !== Math.abs(g).toFixed(3) + " mm " + (g < 0 ? "overlap" : "clear"))
                throw Error("gap");
              if (i === 0 || i === 11 || i === 23) {
                const c = document.querySelectorAll(".swivel-pair canvas")[j],
                  ctx = c.getContext("2d");
                // Subsample onto a thumbnail, outside the renderer.
                const tmp = document.createElement("canvas");
                tmp.width = 64;
                tmp.height = 32;
                const small = tmp.getContext("2d");
                small.drawImage(c, 0, 0, 64, 32);
                const d = small.getImageData(0, 0, 64, 32).data;
                let hits = 0;
                for (let t = 3; t < d.length; t += 4) hits += d[t] > 0;
                if (hits < 80) throw Error("empty model");
                if (d.slice(0, 64 * 4).some((x) => x) || d.slice(-64 * 4).some((x) => x))
                  throw Error("clipped comparison " + i);
              }
            }
          }, i);
        }
      }
      for (let i = 0; i < 3; i++) {
        await page.locator(".load-takes button").nth(i).click();
        for (let t = 101; t <= 126; t++) {
          await page.locator(".load-track input").evaluate(
            (slider, q) => {
              const [i, t] = q,
                take = sapphireInn.takes[i];
              slider.value = t;
              slider.dispatchEvent(new Event("input"));
              const d = sapphireSwivel.changes[take.name][t],
                f = take.frames[t];
              const force = d ? d.vertical : f.vertical;
              const actual = document.querySelector(
                ".load-evidence table tbody tr:nth-child(3) td",
              ).textContent;
              const expected = (force.slice(8, 12).reduce((x, y) => x + y) / 1e6).toFixed(2) + " N";
              if (actual !== expected) throw Error("force at " + t + ": " + actual + " vs " + expected);
              if (document.querySelector(".load-book dd").textContent !== sapphireInn.legend[f.custody])
                throw Error("custody");
            },
            [i, t],
          );
        }
      }
    }
    await page.locator(".swivel-play").click();
    await page.locator('nav a[href="#light"]').click();
    await page.waitForSelector("#light h1");
    assert.match(await page.locator(".swivel-play").textContent(), /Play|Replay/);
  }

  assert.deepEqual(errors, []);
  console.log(engine, width, "passed all ten studies");
}

async function main() {
  const browser = await playwright[engine].launch({
    headless: true,
    executablePath: process.env.M7_BROWSER_PATH || undefined,
  });
  try {
    for (const width of [1416, 1024, 860, 390, 340]) {
      const page = await browser.newPage({
        viewport: { width, height: width < 700 ? 844 : 980 },
        deviceScaleFactor: 1,
        reducedMotion: "reduce",
      });
      try {
        await sweep(page, width);
      } finally {
        await page.close();
      }
    }
  } finally {
    await browser.close();
  }
}
main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
