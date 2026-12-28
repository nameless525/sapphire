// Optional. Run node designs/tools/bells/check.cjs [chromium|webkit].
"use strict";
const assert = require("node:assert/strict");
const {pathToFileURL} = require("node:url");
const path = require("node:path");
const engine = process.argv[2] || "chromium";
if (!["chromium", "webkit"].includes(engine) || process.argv.length > 3) throw Error("Choose chromium or webkit");
const target = pathToFileURL(path.resolve(__dirname, "../../m7-bells.html")).href;

function histories() {
  const day = window.sapphireAfternoon;
  const g = window.gardenRules(day);
  const expect = (ok, what) => { if (!ok) throw Error(what); };
  const base = {ramp: false, first: 55, grace: 0, extra: [0, 0, 0]};
  const range = [0, 1, 2];
  const chairs = member => range.filter(i => member?.seats & (1 << i));
  // Exhaust every voluntary response, then seat it with full hindsight.
  function universal(people, places) {
    if (!people.length) return true;
    for (const guest of people[0]) {
      if (!chairs(guest).some(j => places[j] && assign(guest, people.slice(1), places, j))) return false;
    }
    return true;
  }
  function assign(guest, rest, places, j) {
    const left = places.slice();
    left[j]--;
    return universal(rest, left);
  }
  // Use singleton lists per realized combination. Permit different placements
  // for every completed day, even if they use knowledge before check-in.
  function everyDay(menus, places) {
    const can = (id, chosen) => id === menus.length ? universal(chosen, places) :
      menus[id].every(c => can(id + 1, [...chosen, [c]]));
    return can(0, []);
  }
  let days = 0;
  for (const ramp of [false, true]) for (const first of [55, 56, 57, 58, 59])
    for (const kits of [1, 4, 5]) for (const e of range) for (const m of range) for (const l of range) {
      const state = {...base, ramp, first, extra: [e, m, l]};
      const v = g.trial(state, kits);
      const room = state.extra.map(n => n + 1);
      const fits = everyDay(v.people, room);
      expect(fits === !v.any.needed, "at-service feasibility");
      expect(everyDay(v.people, room.map((n, i) => n + v.any.extra[i])), "recommended additions");
      for (const j of range) {
        const copy = room.slice();
        copy[j]--;
        const early = v.people[0].every(c => chairs(c).includes(j)) && everyDay(v.people.slice(1), copy);
        expect(early === v.safe[j], "early ticket");
      }
      days++;
    }
  expect(day.supply.length === 854, "missing crossing");
  for (let request = 0; request <= 853; request++) {
    const q = g.stock(day.supply[request], 0);
    const shuttle = request >= 97 && request <= 180 || request >= 265 && request <= 768;
    expect(q === (shuttle ? 4 : request >= 181 && request <= 264 ? 1 : 5), "delivery " + request);
  }
  expect(g.audit(base).early === 266 && g.audit(base).later === 854, "base");
  expect(g.audit({...base, first: 58}).early === 266 && g.audit({...base, first: 59}).early === 854, "time cut");
  expect(g.audit({...base, grace: 83}).early < 854 && g.audit({...base, grace: 84}).early === 854, "setup cut");
  const all = Array.from({length: 16}, (_, i) => g.tally([i, 0], false).wins);
  expect(Math.max(...all) === 770 && g.tally(g.best(true), true).wins === 854, "local instructions");
  return days;
}


async function test(page, width) {
  const errors = [];
  page.setDefaultTimeout(4300);
  page.on("pageerror", e => errors.push(e.message));
  page.on("console", m => { if (m.type() === "error") errors.push(m.text()); });
  page.on("requestfailed", q => errors.push(q.url()));
  await page.route(/^https?:/, q => { errors.push(q.request().url()); return q.abort(); });
  const ok = async () => {
    assert.deepEqual(errors, []);
    const problem = await page.evaluate(() => {
      const body = document.documentElement;
      if (body.scrollWidth > innerWidth) return "overflow " + body.scrollWidth;
      const ids = Array.from(document.querySelectorAll("[id]"), el => el.id);
      if (new Set(ids).size < ids.length) return "duplicate id";
      for (const b of document.querySelectorAll("button:not([hidden])")) {
        if (b.offsetWidth && b.scrollWidth > b.clientWidth + 1) return "button " + b.outerHTML;
      }
      return null;
    });
    assert.equal(problem, null, [width, page.url(), problem].join(" "));
  };
  const click = q => page.locator(q).click();
  const mode = name => click(`.modes [data-open="${name}"]`);
  const check = async (sel, pat) => {
    const el = page.locator(sel);
    await el.waitFor({state:"visible"});
    assert.match(await el.innerText(), pat);
  };
  await page.goto(target);
  await page.locator("#restart").waitFor();
  assert.equal(await page.locator("#willows svg").count(), 1);
  await ok();
  await click("#help");
  await check("#guide", /ten-minute/);
  await page.keyboard.press("Escape");
  await page.locator('[data-ticket="0"]').focus();
  await page.keyboard.press("Enter");
  await click('[data-outing="1"]');
  await check("#ending", /Dad/);
  await ok();
  await click("[data-snag]");
  await check("#ending", /misses/);
  await click("[data-wait]");
  await check("#ending", /Every pair/);
  await click('[data-id="1"][data-plan="2"]');
  await check("#locals", /No chair/);
  await click("#story [data-open=studio]");
  await check("#across", /266\s*\/\s*854/);
  await ok();
  await click('[data-tick="264"]');
  await check("#proof", /12:55/);
  await click('[data-tick="265"]');
  await check("#proof", /No advance/);
  await click("#ramp");
  await check("#proof", /13:00 and 1 at 13:05/);
  await click("#buy-seats");
  await check("#proof", /12:55/);
  await click("#remove");
  await page.locator("#first").focus();
  await page.keyboard.press("End");
  await check("#proof", /add 1 at 13:05/);
  await click("#ramp");
  await check("#across", /854\s*\/\s*854/);
  await check("#proof", /13:05/);
  await ok();
  await click("#try-day");
  await click('[data-ticket="2"]');
  await click('[data-outing="0"]');
  await check("#ending", /Every pair/);
  await ok();
  await mode("carts");
  await check("#cart-result", /770 of 854/);
  await ok();
  await click("#signal");
  await click("#solve-carts");
  await check("#cart-result", /854 of 854/);
  await click('[data-flag="1"]');
  await ok();
  await click("#signal");
  await click("#solve-carts");
  await check("#cart-result", /770 of 854/);
  if (width === 1416) assert.equal(await page.evaluate(histories), 810);
  assert.deepEqual(errors, []);
  console.log(engine, width, "garden, timetable, loan counters passed");
}


(async () => {
  const browser = await require("playwright")[engine].launch({
    headless:true, executablePath:process.env.M7_BROWSER_PATH || undefined
  });
  try {
    for (const width of [1416, 980, 770, 390, 320]) {
      const page = await browser.newPage({
        viewport: {width, height: width < 700 ? 844 : 970}, reducedMotion: "reduce"
      });
      try { await test(page, width); }
      finally { await page.close(); }
    }
  } finally {
    await browser.close();
  }
})().catch(e => { console.error(e); process.exitCode = 1; });
