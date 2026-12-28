// Read-only companion to day.py. The visitor and Studio use the same four
// receipts, five walks and supply records. Only Studio inspects a request.
(() => {
  "use strict";
  const book = window.sapphireAfternoon;
  if (book?.version !== 1 || !window.afternoonScenery) return;
  const byId = id => document.getElementById(id);
  const story = byId("story"), studio = byId("studio");
  const updateMap = window.afternoonScenery(byId("quay"), choose);
  const workshops = [
    { tool: "shuttle", ticket: 1, place: "Sail loft", bank: "East", action: "Mend a sail",
      memory: "Mended a sail", prose: "Pass the shuttle through the split seam. A row of green stitches runs out to the edge of the canvas." },
    { tool: "lap", ticket: 3, place: "Glasshouse", bank: "East", action: "Polish a sea-glass lens",
      memory: "Polished a lens", prose: "Turn a piece of sea glass against the polishing lap. Through the clear patch in the middle you can see the boats." },
    { tool: "awl", ticket: 4, place: "Observatory", bank: "West", action: "Prick a constellation",
      memory: "Pricked a constellation", prose: "Prick the points of a constellation through dark paper with the awl. Hold it to the sun and the stars come out." },
  ];
  const outings = workshops.concat([
    { tool: "tile", place: "Kiln", bank: "West", action: "Paint a ferry tile",
      memory: "Painted a ferry tile", prose: "Mix your ochre with a drop of water. On the little clay tile, a ferry sails into a sky the colour of honey." },
    { tool: "paddle", place: "Dock", bank: "East", action: "Paddle among the reeds",
      memory: "Paddled among reeds", prose: "Two coins for a boat. Take a slow turn along the bank, then let the paddle trail in the water on the way back." },
  ]);
  const steps = ["market", "square", "visit", "garden"];
  const time = mins => (12 + Math.floor(mins / 60)) + ":" + String((720 + mins) % 60).padStart(2, "0");
  const has = (mask, i) => Boolean(mask & (1 << i));
  const count = mask => workshops.filter((_, i) => has(mask, i)).length;
  const names = mask => workshops.filter((_, i) => has(mask, i)).map(w => w.tool).join(" + ") || "Empty bag";
  const cap = word => word[0].toUpperCase() + word.slice(1);
  const stock = (record, config) => config.extra ? record.extra : record.stock;
  const art = (id, cls = "sketch") => {
    const box = { coins: "90 55", stall: "398 156", tile: "148 110", fish: "110 75", willow: "385 123" }[id] || "144 96";
    return `<svg class="${cls}" viewBox="0 0 ${box}" aria-hidden="true"><use href="#${id}" width="100%" height="100%"/></svg>`;
  };
  const next = '<span class="arrow" aria-hidden="true">→</span>';
  let morning = { tick: 264, buyer: true, flag: false, extra: false };
  let stage, receipt, bag, selected;

  function putInView(node) {
    node.focus({ preventScroll: true });
    if (node === byId("main")) {
      window.scrollTo(0, 0);
      return;
    }
    const rect = node.getBoundingClientRect();
    if (rect.top < 0 || rect.bottom > innerHeight)
      node.scrollIntoView({ block: rect.height > innerHeight ? "start" : "nearest" });
  }

  function restart(focus = true) {
    receipt = null;
    selected = null;
    bag = 0;
    show("market", focus);
  }

  // Before the square, even the pins get no list of available workshops.
  function choices() {
    if (stage === "market" || stage === "pack") return null;
    const mask = stock(book.supply[morning.tick], morning) | receipt.options | bag;
    return outings.map((_, i) => i).filter(i => has(mask, i));
  }

  function paint(hover = null) {
    updateMap({ stage: stage === "pack" ? "market" : stage, open: choices(), selected, hover });
  }

  function choose(i) {
    if (byId("visitor").hidden || stage !== "square" || !choices().includes(i)) return;
    selected = i;
    show("visit");
  }

  function chapter(mins, place, title, side = "") {
    return `<div class="location"><span class="eyebrow">Day 7 &nbsp; · &nbsp; ${time(mins)} &nbsp; / &nbsp; ${place}</span>${side}</div>
            <h2 id="chapter">${title}</h2>`;
  }

  function market() {
    return chapter(-1, "West market", "Ochre or a paddle?", `<span class="balance">${art("coins")}2 coins</span>`) +
      `<p>There’s a blank ferry tile at the kiln. The last packet of ochre to paint it costs both your coins.</p>
       ${art("stall", "still")}
       <p>Order for noon or save your coins for a paddle among the reeds. If the stall sells out, you pay nothing.</p>
       <div class="actions">
         <button id="order" class="primary">Ask for ochre ${next}</button>
         <button id="save">Save both coins</button>
       </div>
       <p class="next-stop">Next, borrow tools for the workshops. You can wait until after the paper fish procession to choose your outing.</p>`;
  }

  function pack() {
    const result = receipt.ochre ? "You bought the ochre. The tile is yours to paint."
      : receipt.stock ? "You kept both coins. One packet remains." : "Sold out. You have both coins.";
    const early = morning.flag && book.supply[morning.tick].flag;
    const signal = morning.flag ? `
      <details class="signal"><summary>Public flag &nbsp; · &nbsp; ${early ? "Yes" : "No"}</summary>
        <p>Had the second carrier from the east set off by the end of tick 264? ${early ? "Yes. The observatory can count on its awl." : "No. The glasshouse can count on its lap."}</p>
      </details>` : "";
    return chapter(0, "West market", "Pack your bag") + `
      <p class="receipt">${art(receipt.ochre ? "tile" : "coins")}${result}</p>
      <p>Borrow up to two tools for free. A workshop needs its own tool or one you bring. You’ll see the deliveries at the square.</p>
      ${signal}
      ${morning.extra ? '<p class="signal">The sail loft has extra time to set up. Its shuttle is assured.</p>' : ""}
      <div class="loans" role="group" aria-label="Loan tools" aria-describedby="slots">
        ${workshops.map((w, i) => `
          <button type="button" data-tool="${i}">${art(w.tool)}
            <span><b>${cap(w.tool)}</b><small>${w.place} · ${w.action}</small></span>
            <span class="mark" aria-hidden="true"></span>
          </button>`).join("")}
      </div>
      <p id="slots" role="status"></p>
      <button id="leave" class="primary">Leave for the square at 12:02 ${next}</button>`;
  }

  function refreshLoans() {
    const n = count(bag);
    for (const button of story.querySelectorAll("[data-tool]")) {
      const held = has(bag, Number(button.dataset.tool));
      button.setAttribute("aria-pressed", String(held));
      button.setAttribute("aria-disabled", String(!held && n === 2));
      button.querySelector(".mark").textContent = held ? "✓" : n === 2 ? "–" : "+";
    }
    byId("slots").textContent = n + " of 2 packed" + (n === 2 ? " · Return one to swap tools." : "");
  }

  function square() {
    const open = choices(), here = stock(book.supply[morning.tick], morning);
    const ready = count(here | bag);
    function requirement(i) {
      if (i === 3) return receipt.ochre ? "Your ochre" : "No ochre";
      if (i === 4) return receipt.coins === 2 ? "2 coins" : "No coins";
      const tool = workshops[i].tool;
      if (has(here, i)) return cap(tool) + " on site";
      if (has(bag, i)) return "Your " + tool;
      return "No " + tool;
    }
    return chapter(20, "West square", "Where next?", art("fish", "fold")) +
      `<p>Five minutes on foot, thirteen folding paper. Your fish joins the procession. Choose one outing from the map or the list.</p>
       <p class="posting"><b>${ready} of 3 workshops open</b><span>${cap(names(bag))}</span></p>
       <div class="outings">
         ${outings.map((w, i) => `
           <button type="button" data-choice="${i}" ${open.includes(i) ? "" : "disabled"}>
             <span class="pin">${i + 1}</span>
             <span><b>${w.action}</b><small>${w.place} · ${w.bank} bank</small></span>
             <span class="cost">${requirement(i)}</span>
           </button>`).join("")}
       </div>`;
  }

  function visit() {
    const w = outings[selected], route = book.routes[selected];
    return chapter(20 + route.walk, w.bank + " · " + w.place, w.action) +
      `${art(w.tool, "souvenir")}
       <p>${w.prose}</p>
       <p class="travel">You walked ${route.walk} minutes from the square. Spend ${route.do} minutes here, then walk ${route.back} minutes to the willow garden.</p>
       <button class="primary" id="to-garden">Walk to the willows ${next}</button>`;
  }

  function garden() {
    const route = book.routes[selected];
    const pocket = receipt.ochre && selected !== 3 ? "You still have the ochre."
      : receipt.coins && selected !== 4 ? "You kept both coins." : "";
    return chapter(route.finish, "Willow garden", "Ten quiet minutes") +
      `${art("willow", "willow")}
       <p>You took ten minutes under the willows with ${75 - route.finish} minutes to spare before the garden closes at 13:15. ${pocket}</p>
       <dl class="daybook">
         <div><dt>12:02</dt><dd>Left with ${bag ? names(bag) : "an empty tool bag"}</dd></div>
         <div><dt>12:07</dt><dd>Folded a paper fish</dd></div>
         <div><dt>${time(20 + route.walk)}</dt><dd>${outings[selected].memory}</dd></div>
         <div><dt>${time(route.finish - 10)}</dt><dd>Arrived in the garden</dd></div>
       </dl>
       <p>Would your bag keep all three workshops open on another morning?</p>
       <button class="primary" id="inspect">Test my bag in Studio ${next}</button>`;
  }

  function show(where, focus = true) {
    stage = where;
    story.dataset.stage = stage;
    const current = steps.indexOf(stage === "pack" ? "market" : stage);
    [...byId("itinerary").children].forEach((item, i) => {
      if (i === current) item.setAttribute("aria-current", "step");
      else item.removeAttribute("aria-current");
      item.classList.toggle("passed", i < current);
    });
    story.innerHTML = ({ market, pack, square, visit, garden })[stage]() +
      (stage === "market" ? "" : `<div class="rewind">
         <button id="restart" class="text-button">Restart this day</button>
         ${selected !== null ? '<button id="rewind" class="text-button">Rewind to the square</button>' : ""}
       </div>`);
    if (stage === "pack") refreshLoans();
    paint();
    if (focus) putInView(story);
  }

  story.addEventListener("click", e => {
    const button = e.target.closest("button");
    if (!button || button.getAttribute("aria-disabled") === "true") return;
    if (button.id === "order" || button.id === "save") {
      receipt = book.market[Number(button.id === "order") + 2 * Number(morning.buyer)];
      show("pack");
    } else if (button.hasAttribute("data-tool")) {
      const i = Number(button.dataset.tool);
      if (has(bag, i) || count(bag) < 2) bag ^= 1 << i;
      refreshLoans();
    } else if (button.id === "leave") show("square");
    else if (button.hasAttribute("data-choice")) choose(Number(button.dataset.choice));
    else if (button.id === "to-garden") show("garden");
    else if (button.id === "inspect") openStudio();
    else if (button.id === "restart") restart();
    else if (button.id === "rewind") {
      selected = null;
      show("square");
    }
  });
  function preview(event) {
    if (stage !== "square") return;
    const button = event.target.closest("[data-choice]");
    if (!button || button.disabled || button.contains(event.relatedTarget)) return;
    paint(event.type === "focusin" || event.type === "pointerover" ? Number(button.dataset.choice) : null);
  }
  for (const type of ["focusin", "focusout", "pointerover", "pointerout"]) story.addEventListener(type, preview);

  // Studio alone may inspect future records. Its settings are a draft until
  // the visitor starts a fresh trip. A pack is fixed per *public* answer.
  const last = book.supply.length - 1;
  const packs = [0, 1, 2, 4, 3, 5, 6];
  let draft;
  function rule(id, label) {
    return `<div id="${id}-rule" class="rule">
      <label for="${id}">${label}</label>
      <select id="${id}">${packs.map(mask => `<option value="${mask}">${cap(names(mask))}</option>`).join("")}</select>
      <p id="${id}-result"></p>
    </div>`;
  }

  function openStudio() {
    if (!studio.hidden) return;
    if (!gate.hidden && draft) {
      setMode(true);
      putInView(byId("main"));
      return;
    }
    draft = { ...morning };
    studio.innerHTML = `
      <div class="intro">
        <div>
          <h1 id="study-title">Can you decide <em>after lunch?</em></h1>
          <p>Studio can see the supply crossings. A visitor must pack before the workshops post their stock.</p>
        </div>
        <div class="launch">
          <button class="primary" id="apply">Visit this morning ${next}</button>
          <small>Start over and pack at the market.</small>
        </div>
      </div>
      <div class="study">
        <section aria-labelledby="gangway-title">
          <p class="eyebrow">One morning &nbsp; / &nbsp; Supply gangway</p>
          <h2 id="gangway-title">Who makes setup?</h2>
          <p>Request an 8.8-second hold. Anyone already on the deck can finish crossing. Compare ticks 264 and 265 to see one more carrier set off.</p>
          <div class="presets" role="group" aria-label="Supply request">
            ${[264, 265, 769, last].map(q => `<button data-tick="${q}">${q === last ? "No hold" : "Tick " + q}</button>`).join("")}
          </div>
          <div class="timing">
            <label for="tick">Request tick</label>
            <input type="number" id="tick" min="0" max="${last}" step="1" placeholder="None" aria-describedby="tick-help">
            <input type="range" id="scrub" min="0" max="${last}" step="1" aria-label="Request tick or no hold">
          </div>
          <p id="tick-help" class="fine">60 ticks per second from 11:59:20. Enter ${last} for no hold.</p>
          <div id="deliveries" aria-live="polite" aria-atomic="true"></div>
          <label class="setting"><input id="extra" type="checkbox">Give the sail loft 84 extra ticks to set up</label>
          <p class="fine">Each bar runs from launch to rest. A tool counts if the carrier stops at the desk by the gold mark. Ticket 2 carries no tool.</p>
        </section>
        <section aria-labelledby="packing-title">
          <p class="eyebrow">All ${book.supply.length} timings &nbsp; / &nbsp; Loan tools</p>
          <h2 id="packing-title">What can you guarantee?</h2>
          <p>One bag must work for every timing the visitor cannot tell apart. Try one public clue before packing.</p>
          <label class="setting"><input id="flag" type="checkbox">Fly the crossing flag at the market</label>
          <p class="fine" id="answer"></p>
          <div class="rules">
            ${rule("blind", "One bag")}
            ${rule("early", "Flag says yes")}
            ${rule("late", "Flag says no")}
          </div>
          <div id="guarantee" role="status"></div>
          <div class="comparisons">
            <button id="example" aria-controls="deliveries"></button>
            <button id="solve">Use bags that cover all three</button>
          </div>
          <details id="proof">
            <summary>Why can a pair fall short?</summary>
            <p>With ordinary setup times the awl misses at 264, the shuttle at 265 and the lap at 769. You can protect any pair of workshops by borrowing both tools. A single bag for all three would need three slots.</p>
            <p>The flag separates a possible awl delay from a possible lap delay. Or extend setup at the sail loft by 84 ticks. Then the shuttle always makes it, leaving two tools for two slots.</p>
          </details>
        </section>
      </div>
      <section class="sale" aria-labelledby="sale-title">
        ${art("stall")}
        <div><h2 id="sale-title">The other choice at noon</h2>
          <label class="setting"><input type="checkbox" id="buyer">An earlier buyer takes the ochre</label>
          <p id="sale-result" role="status"></p>
        </div>
      </section>
      <p class="fine">These timings cover one hold at ticks 0 through ${last - 1}, plus the uninterrupted crossing. Use Gate for shorter holds. Counts describe the study. They do not predict how often a delivery will be late.</p>`;
    for (const field of ["extra", "flag", "buyer"]) byId(field).checked = draft[field];
    // Before a visitor packs, start the experiment with the first two tools.
    for (const id of ["blind", "early", "late"]) byId(id).value = String(receipt ? bag : 3);
    setMode(true);
    loadTick(draft.tick);
    readSale();
    putInView(byId("main"));
  }

  const gate = byId("gate"), gateButton = byId("gate-mode");
  const available = Boolean(window.sapphireGate && window.openCrossing);
  gateButton.hidden = !available;
  function openGate() {
    if (!available || !gate.hidden) return;
    if (!byId("g-visit")) window.openCrossing(gate, window.sapphireGate);
    gate.hidden = false;
    studio.hidden = true;
    byId("visitor").hidden = true;
    for (const id of ["visitor-mode", "studio-mode"]) byId(id).setAttribute("aria-pressed", "false");
    gateButton.setAttribute("aria-pressed", "true");
    putInView(byId("main"));
  }

  function setMode(editing) {
    gate.hidden = true;
    gateButton.setAttribute("aria-pressed", "false");
    byId("visitor").hidden = editing;
    studio.hidden = !editing;
    byId("studio-mode").setAttribute("aria-pressed", String(editing));
    byId("visitor-mode").setAttribute("aria-pressed", String(!editing));
    if (!editing) {
      studio.replaceChildren();
      draft = null;
    }
  }

  function readSale() {
    const result = book.market[1 + 2 * Number(draft.buyer)];
    byId("sale-result").textContent = result.ochre
      ? "An order spends both coins on ochre for the tile. Passing keeps the coins for the paddle boat."
      : "The stall has sold out. With or without an order, the visitor keeps both coins for the paddle boat.";
  }

  function loadTick(q, typing = false) {
    draft.tick = q;
    const record = book.supply[q];
    if (!typing) byId("tick").value = q === last ? "" : String(q);
    byId("scrub").value = String(q);
    byId("scrub").setAttribute("aria-valuetext", q === last ? "No hold" : "Tick " + q);
    for (const button of studio.querySelectorAll("[data-tick]"))
      button.setAttribute("aria-pressed", String(q === Number(button.dataset.tick)));
    byId("deliveries").innerHTML = workshops.map((w, i) => {
      const cut = book.cut[i] + (draft.extra && i === 0 ? 84 : 0);
      const start = record.depart[i], end = record.rest[i], ready = has(stock(record, draft), i);
      const delta = cut - end;
      const timing = delta === 0 ? "At cutoff" : Math.abs(delta) + (Math.abs(delta) === 1 ? " tick" : " ticks") + (ready ? " early" : " late");
      return `<div class="delivery${ready ? "" : " missed"}">
        ${art(w.tool)}
        <div><div class="line"><b>${cap(w.tool)}</b><strong>${timing}</strong></div>
          <svg viewBox="0 0 2400 18" preserveAspectRatio="none" aria-hidden="true">
            <path d="M0 9H2400" stroke="#d9dccc" stroke-width="3"/>
            <path d="M${start} 9H${end}" stroke="currentColor" stroke-width="8"/>
            <path d="M${cut} 0V18" stroke="#cc8b27" stroke-width="24"/>
          </svg>
          <small>Ticket ${w.ticket} &nbsp; · &nbsp; ${start} → ${end} &nbsp; · &nbsp; Due ${cut}</small>
        </div>
      </div>`;
    }).join("");
    testBags();
  }

  function groups() {
    if (!draft.flag) return [["blind", book.supply]];
    return [["early", book.supply.filter(s => s.flag)], ["late", book.supply.filter(s => !s.flag)]];
  }

  function always(records) {
    return records.reduce((mask, s) => mask & stock(s, draft), 7);
  }

  function testBags() {
    const record = book.supply[draft.tick];
    byId("answer").textContent = "Had the second carrier from the east launched by the end of tick 264? " +
      (draft.flag ? "Today’s answer is " + (record.flag ? "yes." : "no.") : "Without a flag the visitor gets no answer.");
    byId("blind-rule").hidden = draft.flag;
    byId("early-rule").hidden = byId("late-rule").hidden = !draft.flag;
    let guaranteed = 7, solvable = true;
    const bags = {};
    for (const [id, rows] of groups()) {
      const carried = Number(byId(id).value), onsite = always(rows);
      bags[id] = carried;
      const covered = onsite | carried;
      guaranteed &= covered;
      solvable = solvable && count(onsite) >= 1;
      const here = rows.includes(record);
      const today = here ? "Today " + count(stock(record, draft) | carried) + " of 3 open. " : "";
      const risks = workshops.filter((_, i) => !has(covered, i)).map(w => w.tool);
      byId(id + "-result").textContent = today + (covered === 7
        ? "All three stay open for all " + rows.length + " timings."
        : "Across " + rows.length + " timings you could lack the " + risks.join(" or the ") + ".");
    }
    // Count the workshops that are always there separately from the number
    // open on the worst day. Even an empty bag leaves two open every day.
    const menus = book.supply.map(s => stock(s, draft) | (draft.flag ? bags[s.flag ? "early" : "late"] : bags.blind));
    const successful = menus.filter(m => m === 7).length;
    const promised = workshops.filter((_, i) => has(guaranteed, i)).map(w => w.place.toLowerCase());
    const note = !guaranteed ? "At least two open every day. Which two can change."
      : promised.length < 3 ? "You can count on the " + promised.join(" and the ") + "." : "";
    byId("guarantee").innerHTML = `<b>${count(guaranteed)} of 3 workshops guaranteed</b>
      ${note ? "<p>" + note + "</p>" : ""}
      <p>All three open together in ${successful} of ${book.supply.length} timings.</p>
      ${solvable ? "" : "<p>Only one tool can be late at a time, but it could be any of the three. Try the flag or the extra setup time.</p>"}`;
    const full = menus[draft.tick] === 7;
    const differs = menu => (menu === 7) !== full;
    const q = [264, 265, 769, 97, last].find(i => differs(menus[i])) ?? menus.findIndex(differs);
    byId("example").hidden = q < 0;
    if (q >= 0) {
      byId("example").dataset.example = String(q);
      byId("example").textContent = (full ? "See a loss" : "See all three") + (q === last ? " with no hold" : " at tick " + q);
    }
    byId("solve").hidden = !solvable;
    byId("solve").disabled = guaranteed === 7;
  }

  studio.addEventListener("input", e => {
    const field = e.target;
    if (field.id === "scrub") loadTick(field.valueAsNumber);
    if (field.id === "tick" && field.value !== "" && field.validity.valid) loadTick(field.valueAsNumber, true);
  });
  studio.addEventListener("change", e => {
    const field = e.target;
    if (field.id === "tick") {
      loadTick(draft.tick);
    } else if (field.type === "checkbox") {
      draft[field.id] = field.checked;
      if (field.id === "buyer") readSale();
      else loadTick(draft.tick);
    } else if (field.tagName === "SELECT") {
      if (field.id === "blind") byId("early").value = byId("late").value = field.value;
      testBags();
    }
  });
  studio.addEventListener("click", e => {
    const button = e.target.closest("button");
    if (!button) return;
    if (button.hasAttribute("data-tick")) loadTick(Number(button.dataset.tick));
    if (button.id === "example") {
      loadTick(Number(button.dataset.example));
      putInView(byId("tick"));
    }
    if (button.id === "solve") {
      for (const [id, rows] of groups()) byId(id).value = String(7 ^ always(rows));
      testBags();
    }
    if (button.id === "apply") {
      morning = draft;
      setMode(false);
      restart(false);
      putInView(byId("main"));
    }
  });
  byId("studio-mode").addEventListener("click", openStudio);
  byId("visitor-mode").addEventListener("click", () => {
    if (studio.hidden && gate.hidden) return;
    setMode(false);
    paint();
    putInView(byId("main"));
  });
  byId("help").addEventListener("click", () => byId("guide").showModal());
  byId("dismiss").addEventListener("click", () => byId("guide").close());
  byId("missing").remove();
  setMode(false);
  restart(false);
  gateButton.addEventListener("click", openGate);
  function followLink() {
    if (location.hash === "#gate") openGate();
    if (available && location.hash === "#counter") {
      openGate();
      putInView(byId("counter"));
    }
    if (location.hash === "#studio") openStudio();
  }
  window.addEventListener("hashchange", followLink);
  followLink();
})();
