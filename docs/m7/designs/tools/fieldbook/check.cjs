// Optional browser test. Run node designs/tools/fieldbook/check.cjs [chromium|webkit].
"use strict";
const assert = require("node:assert/strict");
const {pathToFileURL} = require("node:url");
const path = require("node:path");
const engine = process.argv[2] || "chromium";
if (process.argv.length > 3 || !["chromium", "webkit"].includes(engine)) throw Error("Choose chromium or webkit");
const url = pathToFileURL(path.resolve(__dirname, "../../m7-fieldbook.html")).href;

async function verify(page, openPage) {
  const id = key => page.locator("#" + key);
  const route = async hash => {
    await page.evaluate(next => {
      if (next !== location.hash) location.hash = next;
      else window.dispatchEvent(new Event("hashchange"));
    }, "#" + hash);
    await page.waitForFunction(next => location.hash === next &&
      (next === "#studies" ? !document.querySelector("#valley").hidden :
        !!document.querySelector('#index a[aria-current="page"]')), "#" + hash);
  };
  const on = hash => page.waitForFunction(v => document.querySelector('#index a[aria-current]')?.hash === v, "#" + hash);
  const heading = () => id("entry-title").innerText();
  const width = () => page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
  await page.goto(url);
  await id("sections").waitFor();
  assert.deepEqual(await page.locator("#sections small").allTextContents(),
    ["44", "486", "108", String(await page.evaluate(() => window.sapphireFieldbook.studies.length))]);
  const numbers = await page.evaluate(() => {
    const b = window.sapphireFieldbook, index = document.getElementById("index");
    const select = id => index.querySelector(`a[href="#${id}"]`).click();
    const expect = (condition, message) => { if (!condition) throw Error(message); };
    const read = selector => document.querySelector(selector).textContent;
    expect(b.work.filter(w => w.delivery.split).length === 28, "wrong number of parallel assignments");
    expect(b.work.reduce((n, w) => n + w.delivery.helpers.length, 0) === 39, "wrong number of helpers");
    expect(b.work.reduce((n, w) => n + w.delivery.effort, 0) === 3325.5, "job costs do not reconcile");
    expect(b.work.reduce((n, w) => n + (w.id === w.owner ? w.planned_days : 0), 0) === 3325.5,
      "package costs must include the interfaces exactly once");
    expect(b.calendar.days === 200.5 && b.calendar.effort === 3325.5 && b.calendar.strategy === "8/30/4",
      "wrong engineering calendar");
    expect(b.work.filter(w => ["AK20", "LC9"].includes(w.id)).every(w => w.delivery.end === 175),
      "S readiness no longer ties");
    for (const card of b.designs) {
      select("D" + card.id);
      expect(read("#entry-title") === card.title, "wrong title " + card.id);
      expect(read(".limit dd") === card.limit, "missing caveat " + card.id);
      expect(document.querySelector("#entry .primary").getAttribute("href") === card.links[0].href, "wrong owner");
      expect(document.documentElement.scrollWidth <= innerWidth, "overflow at D" + card.id);
    }
    document.querySelector('#sections a[href="#timings"]').click();
    let scored = 0, withheld = 0, untimed = 0;
    for (const suite of b.suites) {
      for (const row of suite.rows) {
        const tag = "timings/" + suite.key + "/" + row.id;
        select(tag);
        expect(read("#entry-title") === row.name, "wrong row " + tag);
        const figure = document.querySelector("#entry figure");
        const owners = document.querySelectorAll("#entry .timing-owners a");
        expect(owners.length > 0 && [...owners].every(a => b.work.some(w =>
          a.hash === "#work/" + w.id && w.implementation?.timings.includes(suite.key + "/" + row.id))),
          "wrong timing owners " + tag);
        if (row.pins === "changed" || !row.times) {
          expect(!figure && !/%/.test(read("#entry .method")), "unsupported ratio " + tag);
          row.times ? withheld++ : untimed++;
        } else {
          expect(figure && read("figcaption").includes("paired"), "no paired result " + tag);
          expect((row.delta < 0) === read("figcaption strong").startsWith("−"), "inverted sign " + tag);
          scored++;
        }
      }
    }
    return {scored, withheld, untimed};
  });
  assert.equal(numbers.scored + numbers.withheld + numbers.untimed, 108);
  assert(numbers.scored > 0 && numbers.withheld > 0);
  await id("query").fill("P1");
  assert.deepEqual((await page.locator("#index a").evaluateAll(aa => aa.map(a => a.hash))).sort(),
    ["#timings/physics_core_v2/P1", "#timings/procgen_core_v2/P1"]);
  await id("query").fill("");
  for (const item of ["changed", "untimed", "more", "less"]) {
    await id("comparison").selectOption(item);
    if (item === "changed" || item === "untimed")
      assert.equal(await page.locator("#index a").count(), numbers[item === "changed" ? "withheld" : "untimed"]
        + (item === "changed" ? await page.evaluate(() => window.sapphireFieldbook.suites
          .flatMap(s => s.rows).filter(r => r.pins === "changed" && !r.times).length) : 0));
  }
  await id("comparison").selectOption("");
  await page.locator('#sections a[href="#work"]').click();
  await on("work/R3");
  assert.equal(await id("trace-target").inputValue(), "I11");
  assert.match(await id("entry").innerText(), /R3\.mobile/);
  await id("query").fill("R3b");
  await on("work/CR1");
  assert.equal(await page.locator(".command").count(), 2);
  for (const command of await page.locator(".command").allTextContents()) assert(command.endsWith(" CR1"));
  await id("query").fill("never-a-package");
  assert.equal(await heading(), "No matches");
  await id("reset").click();
  await id("query").fill("s.read");
  assert.deepEqual((await page.locator("#index a").evaluateAll(aa => aa.map(a => a.hash))).sort(),
    ["#work/LC17", "#work/LC9"]);
  await id("query").fill("S108");
  assert.deepEqual(await page.locator("#index a").evaluateAll(aa => aa.map(a => a.hash)),
    await page.evaluate(() => window.sapphireFieldbook.work.filter(w => w.qualification?.supplies.S108)
      .map(w => "#work/" + w.id)));
  await id("reset").click();
  await route("work/LC9");
  await on("work/LC9");
  const delivery = page.locator(".delivery");
  assert.match(await delivery.innerText(), /Active 8\/30\/4 plan/);
  assert.match(await delivery.innerText(), /Lead slot B08 · days \[164\.5, 175\)/);
  assert.match(await delivery.innerText(), /16 owner-days planned · 15 direct \+ 1 coordination/);
  assert.match(await delivery.innerText(), /S108/);
  const qualification = delivery.locator(".qualification");
  for (const target of ["m7-qualification.md#owner-lc9", "m7-delivery.md#production-bookings", "m7-qualification.md#gate-s-read",
    "m7-qualification.md#gate-h-sign", "m7-acceptance.md#checks-s108", "m7-qualification.md#gate-h-anim"]) {
    assert.equal(await qualification.locator('a[href="' + target + '"]').count(), 1, target);
  }
  const release = delivery.locator(".release");
  assert.match(await release.innerText(), /104.7–106.7 weeks at 10 h\/week/);
  await release.locator("summary").click();
  assert.deepEqual(await release.locator("tbody tr").evaluateAll(rows => rows.map(r => [...r.cells].map(c => c.textContent))), [
    ["10 default", "30", "67.2–68.2", "104.7–106.7"],
    ["15 conditional", "20", "57.2–58.2", "84.7–86.7"],
    ["20 conditional", "15", "52.2–53.2", "74.7–76.7"],
    ["24 conditional", "13", "50.2–51.2", "70.7–72.7"],
    ["25 conditional", "12", "49.2–50.2", "68.7–70.7"]
  ]);
  const schedule = await release.innerText();
  assert.match(schedule, /3,325\.5 owner-days over 200\.5 engineering days/);
  assert.match(schedule, /34 working days after signed S107\.Q/);
  assert.match(schedule, /signed S and all non-H approvals.*25\.5 working days/);
  assert.match(schedule, /approval before recruitment and the common lock/);
  assert.match(schedule, /12 script readers over 2 days.*12 readers review 14 histories over 4 days/);
  assert.match(schedule, /24 script readers over 1 day.*28 readers review 44 histories over 6 days/);
  assert.match(schedule, /1,280 reader-hours.*1,056.*1,012.*224 on standby/);
  assert.match(schedule, /S relief uses 6 script readers and 10 human readers and adds 0\.8 weeks/);
  assert.match(schedule, /H relief uses 6 script readers and 18 human readers and adds 1\.6 weeks/);
  assert.equal(await release.locator('a[href="release-study/calculator.html"]').count(), 1);
  await delivery.locator(".assignments summary").click();
  const job = await page.evaluate(() => window.sapphireFieldbook.work.find(w => w.id === "LC9").delivery);
  for (const text of [job.split.lead_work, ...job.helpers.map(h => h.work), job.split.merge_check]) {
    assert((await delivery.innerText()).includes(text), "missing parallel assignment or merge check");
  }
  assert.match(await delivery.innerText(), /Helper slot B09 · days \[165\.5, 168\.5\)/);
  assert.equal(await delivery.locator('a[href="m7-delivery.md#job-lc9"]').count(), 1);
  await page.locator(".implementation summary").click();
  const checks = page.locator(".implementation");
  assert.match(await checks.innerText(), /Restore mid-walk/);
  assert.match(await checks.innerText(), /8 prior \+ 2\.5 build \+ 4\.5 verification = 15 owner-days/);
  assert.equal(await checks.locator('a[href="m7-estimates.md#estimate-lc9"]').count(), 1);
  assert.equal(await checks.locator('a[href="m7-acceptance.md#checks-s108"]').count(), 1);
  assert.equal(await checks.locator('a[href="tools/test_m7_afternoon.py"]').count(), 1);
  assert.equal(await width(), 0);
  await route("work/LC7");
  await on("work/LC7");
  await page.locator(".implementation summary").click();
  assert(await checks.locator('a[href*="m7-d44-living-campaigns.md#L"]').count() > 0);
  await route("work/R3.mobile");
  await on("work/R3.mobile");
  assert.equal(await page.locator(".implementation").count(), 0);
  assert.match(await delivery.innerText(), /Paid interface · 0\.5 owner-days included in package R3/);
  assert.equal(await delivery.locator('a[href="m7-delivery.md#job-r3.mobile"]').count(), 1);
  assert.equal(await qualification.count(), 0);
  await release.locator("summary").click();
  await release.locator('a[href="#work/LC8"]').click();
  await on("work/LC8");
  assert.match(await delivery.innerText(), /34 working days.*137\.5/);
  await release.locator("summary").click();
  await release.locator('a[href="#work/L32"]').click();
  await on("work/L32");
  assert.match(await delivery.innerText(), /S108.*S125/);
  assert.match(await qualification.innerText(), /Weeks after actual H start · \[0, 1\.4\)/);
  await release.locator("summary").click();
  await release.locator('a[href="#work/L36"]').click();
  await on("work/L36");
  assert.match(await qualification.innerText(), /Weeks after actual H start · \[4\.1, 5\.1\)/);
  await route("work/L33.stet_schema");
  await on("work/L33.stet_schema");
  assert.equal(await qualification.locator('a[href="m7-qualification.md#shift-h"]').count(), 1);
  assert.match(await qualification.innerText(), /Weeks after actual H start · \[1\.4, 1\.5\)/);
  await route("work/D3");
  await on("work/D3");
  assert.match(await id("entry").innerText(), /326 items/);
  assert.match(await id("entry").innerText(), /278 packages/);
  assert.match(await id("entry").innerText(), /D7/);
  await route("work/ED12/D3");
  await page.waitForFunction(() => document.querySelector("#trace-target")?.value === "D3");
  assert.match(await page.locator(".path").innerText(), /finish only/i);

  await route("D3");
  await on("D3");
  assert.match(await heading(), /decks/i);
  await page.keyboard.press("Control+k");
  assert(await id("query").evaluate(el => el === document.activeElement));
  await id("query").fill("D7");
  assert.equal(await page.locator("#index a").count(), 1);
  await page.keyboard.press("Enter");
  assert(await id("entry").evaluate(el => el === document.activeElement));
  await page.locator('#entry a[href="#owners/7"]').click();
  assert.equal(await id("group").inputValue(), "7");
  assert.equal(await page.locator('#index a[href="#work/D3"]').count(), 1);
  await route("studies");
  await id("valley").waitFor();
  assert(await page.locator("#harbor svg").count() > 0);
  assert.deepEqual(await page.locator("#afternoon, #walks a").evaluateAll(a => a.map(el => el.getAttribute("href"))),
    await page.evaluate(() => window.sapphireFieldbook.studies.map(s => s.href)));
  // The catalog sweep alone navigates 152 entries. Exercise the responsive
  // layout in a fresh tab so WebKit's rapid-navigation quota is independent.
  await page.close();
  page = await openPage();
  await page.goto(url + "#studies");
  await id("valley").waitFor();
  for (const w of [1416, 1024, 800, 390, 320]) {
    await page.setViewportSize({width: w, height: w < 500 ? 722 : 880});
    assert.equal(await width(), 0, "studies width " + w);
    for (const target of ["D44", "work/SC3.idl", "work/LC9", "work/ED12/D3", "timings/render_core_v2/R4"]) {
      await route(target);
      await on(target.split("/").length === 3 && target.startsWith("work/") ? "work/ED12" : target);
      if (target === "work/LC9") {
        await page.locator(".assignments summary").click();
        await page.locator(".release summary").click();
        await page.locator(".implementation summary").click();
      }
      assert.equal(await width(), 0, target + " width " + w);
      if (await id("browse").isVisible()) {
        await id("browse").click();
        await id("query").waitFor();
        assert.equal(await width(), 0, target + " search width " + w);
        await page.keyboard.press("Escape");
        assert.equal(await id("browse").getAttribute("aria-expanded"), "false");
      }
    }
    await route("studies");
    await id("valley").waitFor();
  }
  return numbers;
}

(async () => {
  const browser = await require("playwright")[engine].launch({
    headless: true, executablePath: process.env.M7_BROWSER_PATH || undefined
  });
  try {
    const issues = [];
    async function openPage() {
      const page = await browser.newPage({viewport: {width: 1416, height: 924}, reducedMotion: "reduce"});
      page.setDefaultTimeout(4500);
      page.on("pageerror", e => issues.push(e.message));
      page.on("console", msg => { if (msg.type() === "error") issues.push(msg.text()); });
      page.on("requestfailed", req => issues.push(req.url()));
      await page.route(/^https?:/, request => { issues.push(request.request().url()); return request.abort(); });
      return page;
    }
    const counts = await verify(await openPage(), openPage);
    assert.deepEqual(issues, []);
    console.log(engine, "44 designs, 486 work items, 108 measurements, five widths", counts);
  } finally {
    await browser.close();
  }
})().catch(e => { console.error(e); process.exitCode = 1; });
