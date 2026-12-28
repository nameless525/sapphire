// Optional offline interaction test. Run node designs/tools/afternoon/check.cjs [chromium|webkit].
"use strict";
const playwright = require("playwright");
const assert = require("node:assert/strict");
const path = require("node:path");
const { pathToFileURL } = require("node:url");
const engine = process.argv[2] || "chromium";
const target = pathToFileURL(path.resolve(__dirname, "../../m7-afternoon.html")).href;
if (!["chromium", "webkit"].includes(engine) || process.argv.length > 3) throw Error("Choose chromium or webkit");

async function replay(page) {
  return page.evaluate(() => {
    const id = (name) => document.getElementById(name);
    const click = (name) => id(name).click();
    const tools = (index) => document.querySelector(`[data-tool="${index}"]`);
    const verify = (yes, at) => {
      if (!yes) throw Error(at);
    };
    const testValues = [0, 96, 97, 180, 181, 264, 265, 768, 769, 852, 853];
    const seen = new Map();
    let rows = 0;
    for (const tick of testValues) {
      for (const other of [true, false]) {
        for (const [flag, extra] of [[false, false], [true, false], [false, true], [true, true]]) {
          click("studio-mode");
          id("scrub").value = tick;
          id("scrub").dispatchEvent(new Event("input", { bubbles: true }));
          for (const [key, val] of Object.entries({ flag, extra, buyer: other }))
            if (id(key).checked !== val) click(key);
          if (flag || extra) {
            if (!id("solve").disabled) click("solve");
            verify(id("guarantee").innerText.includes("854 of 854"), "incorrect repair");
          }
          click("apply");
          // These cuts are computed from the independent chronological launch cases.
          const bad = tick <= 96 || tick === 853 ? 0 : tick <= 180 ? 1 :
            tick <= 264 ? 4 : tick <= 768 ? 1 : 2;
          const missing = extra && bad === 1 ? 0 : bad;
          for (const order of [true, false]) {
            for (let mask = 0; mask < 7; mask++) {
              click(order ? "order" : "save");
              const sale = order && !other;
              const view = id("story").textContent;
              const key = [sale, !(other || order), extra, flag, flag && tick >= 265].join(",");
              if (seen.has(key)) verify(view === seen.get(key), "undisclosed information affected a choice");
              seen.set(key, view);
              for (let i = 0; i < 3; i++) if (mask & (1 << i)) tools(i).click();
              if ([3, 5, 6].includes(mask)) {
                const spare = tools([6, 5, 3].indexOf(mask));
                verify(spare.getAttribute("aria-disabled") === "true", "missing limit");
                spare.click();
                verify(spare.getAttribute("aria-pressed") === "false", "accepted a third tool");
              }
              click("leave");
              const expected = ((7 ^ missing) | mask) + (sale ? 8 : 16);
              for (const selector of ["[data-choice]", "#quay button"]) {
                const buttons = Array.from(document.querySelectorAll(selector));
                const got = buttons.reduce((m, b, i) => m + (b.disabled ? 0 : 1 << i), 0);
                verify(buttons.length === 5 && expected === got, `${selector}, tick ${tick}, ${mask}: ${got} vs ${expected}`);
              }
              rows++;
              click("restart");
            }
          }
        }
      }
    }
    return rows;
  });
}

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
  async function layout(stage) {
    const data = await page.evaluate(() => {
      const ids = [...document.querySelectorAll("[id]")].map((node) => node.id);
      return {
        overflow: document.documentElement.scrollWidth - window.innerWidth,
        duplicates: ids.filter((id, i) => ids.indexOf(id) !== i),
        stage: !document.getElementById("gate").hidden ? "gate" : document.getElementById("visitor").hidden ? "studio" : document.getElementById("story").dataset.stage,
      };
    });
    assert.equal(data.stage, stage);
    assert.deepEqual(data.duplicates, []);
    assert.ok(data.overflow <= 1, stage + " width " + width + " overflow " + data.overflow);
  }
  await layout("market");
  const text = async (sel, re) => assert.match(await page.locator(sel).innerText(), re);
  const button = (i) => page.locator(`[data-tool="${i}"]`);
  await text(".location", /11:59/);
  await page.locator("#help").click();
  await page.keyboard.press("Escape");
  await page.locator("#save").press("Enter");
  await layout("pack");
  await button(0).press("Space");
  await button(1).click();
  await page.locator("#leave").click();
  await layout("square");
  await text(".posting", /2 of 3/);
  await page.locator("#quay button").first().click();
  await layout("visit");
  await page.locator("#to-garden").click();
  await layout("garden");
  await text(".location", /13:03/);
  await page.locator("#rewind").click();
  await page.locator('[data-choice="4"]').click();
  await page.locator("#to-garden").click();
  await text(".location", /13:09/);
  await page.locator("#inspect").click();
  await layout("studio");
  await text("#guarantee", /770 of 854/);
  const jump = page.locator("#example");
  const contrast = await jump.getAttribute("data-example");
  assert.match(contrast, /^\d+$/);
  await jump.click();
  assert.equal(await page.locator("#tick").inputValue(), contrast);
  await text("#blind-result", /Today 3 of 3/);
  await text("#example", /See a loss/);
  await jump.press("Enter");
  await text("#blind-result", /Today 2 of 3/);
  await text("#example", /See all three/);
  await page.locator("#flag").check();
  await page.locator("#solve").click();
  await text("#guarantee", /854 of 854/);
  assert.equal(await jump.isVisible(), false);
  await page.locator('[data-tick="265"]').click();
  await page.locator("#buyer").uncheck();
  await page.locator("#apply").click();
  await page.locator("#order").click();
  await text(".receipt", /bought/);
  await text(".signal summary", /Yes/);
  await button(0).click();
  await button(1).click();
  await page.locator("#leave").click();
  await text(".posting", /3 of 3/);
  for (const [i, finish] of [[1, /13:11/], [2, /13:02/], [3, /13:01/]]) {
    await page.locator(`[data-choice="${i}"]`).click();
    await page.locator("#to-garden").click();
    await text(".location", finish);
    await page.locator("#rewind").click();
  }
  await page.locator("#gate-mode").click();
  await layout("gate");
  await text("#g-legend", /15,204/);
  await text("#g-visit", /Two deliveries/);
  await text("#g-visit", /228 late/);
  await text("#g-report", /148 ticks sooner/);
  await page.locator("#g-d-bar").press("ArrowRight");
  await text("#g-visit", /All three deliveries/);
  await page.locator('[data-pair="0,516"]').first().click();
  const load = async rule => {
    await page.locator("#g-law").selectOption(String(rule));
    await layout("gate");
  };
  await load(1);
  await text("#g-visit", /9[.]8 seconds later/);
  await text("#g-legend", /300,774/);
  await load(2);
  await text("#g-legend", /50,484/);
  await text("#g-visit", /lap and awl/);
  await load(3);
  await text("#g-visit", /8[.]4 seconds later/);
  await text("#g-legend", /83,629/);
  await load(4);
  await text("#g-visit", /All three deliveries/);
  await page.locator('[data-pair="97,528"]').first().click();
  await text("#g-visit", /shuttle misses setup/);
  await load(1);
  await text("#g-visit", /awl now misses setup/);
  await text("#g-visit", /16[.]8 seconds later/);
  await page.locator('[data-pair="853,0"]').click();
  await text("#g-start", /No interruption/);
  assert.ok(await page.isDisabled("#g-d"));

  await page.locator('[data-link="545"]').click();
  await text("#g-report", /1,337/);
  await page.locator("#g-tight").locator("..").locator("summary").click();
  await text("#g-tight", /69 fixed checks/);
  await text("#g-tight", /7 answers/);
  await page.locator('[data-link="546"]').click();
  await text("#g-report", /identical/);
  await layout("gate");
  await page.locator("#g-tight button").first().click();
  assert.equal(await page.locator("#g-law").inputValue(), "0");
  assert.equal(await page.locator("#g-q").inputValue(), "115");
  assert.equal(await page.locator("#g-d").inputValue(), "528");
  await page.locator("#g-reset").click();
  await page.locator("#g-graph").click();
  assert.ok(Number(await page.locator("#g-q").inputValue())>300);
  await page.locator("#visitor-mode").click();
  await layout("square");
  if (width === 1416) assert.equal(await replay(page), 1232);
  await page.goto(target+"#counter");
  await page.waitForSelector("#desk-bags");
  await layout("gate");
  await text("#desk-time", /1,463/);
  await page.locator("#desk-machine summary").click();
  await text("#desk-light", /Wait until 1,464/);
  await layout("gate");
  await page.locator('[data-omit="0"]').press("Enter");
  await text("#desk-verdict", /No bag/);
  await page.locator('[data-stage="quiet"]').click();
  await text("#desk-time", /1,464/);
  await text("#desk-light", /lap and awl/);
  await page.locator('[data-omit="1"]').click();
  await text("#desk-verdict", /70,560/);
  await page.locator('[data-stage="arrival"]').click();
  await page.locator('[data-omit="4"]').press("Space");
  await text("#desk-verdict", /7,644/);
  await text("#desk-light", /shuttle and lap/);
  await page.locator('[data-stage="later"]').click();
  await page.locator('[data-omit="2"]').click();
  await text("#desk-verdict", /lap misses setup/);
  await layout("gate");
  await page.locator("#desk-see").click();
  assert.equal(await page.locator("#g-q").inputValue(), "769");
  assert.equal(await page.locator("#g-d").inputValue(), "109");
  await page.locator("#g-reset").click();
  const checked = await page.evaluate(() => {
    const choose = (key,value) => document.querySelector(`[data-${key}="${value}"]`).click();
    let n = 0;
    for (const [lost, story] of window.sapphireGate.counter.entries()) {
      choose("lost",lost);
      for (const key of ["before","arrival","quiet","later"]) {
        choose("stage",key);
        const decision = Number(document.getElementById("desk-light").dataset.offer);
        const required = {before:0, arrival:[1,4,4][lost], quiet:[4,1,1][lost], later:0}[key];
        if (decision !== required || (decision && !(decision & story[key].safe))) {
          throw Error(`bad lamp state ${lost} ${key} ${decision}`);
        }
        for (const choice of [1,2,4,0]) {
          choose("omit",choice);
          const verdict = document.getElementById("desk-verdict");
          const what = story[key].safe;
          if (!verdict.classList.contains("g-note") ||
            (choice ? Boolean(choice & what) : !what) === verdict.classList.contains("g-short"))
            throw Error(`bad desk answer ${lost} ${key} ${choice}`);
          n++;
        }
      }
    }
    return n;
  });
  assert.equal(checked,48);
  await layout("gate");
  await page.goto(target+"#gate");
  await page.waitForSelector("#g-map");
  await layout("gate");
  await page.locator("#studio-mode").click();
  await page.locator("#tick").fill("288");
  await page.locator("#gate-mode").click();
  await page.locator("#studio-mode").click();
  assert.equal(await page.locator("#tick").inputValue(),"288");
  assert.deepEqual(errors, []);
  console.log(engine, width, "passed the afternoon study");
}

async function main() {
  const browser = await playwright[engine].launch({
    headless: true,
    executablePath: process.env.M7_BROWSER_PATH || undefined,
  });
  try {
    for (const width of [1416, 980, 770, 390, 320]) {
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
