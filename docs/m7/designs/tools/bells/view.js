// Studio-only decisions. No later choice is available when quoting an early ticket.
(() => {
  "use strict";
  const day = window.sapphireAfternoon;
  if (day?.version !== 1 || !window.willowGarden || !window.gardenRules) return;
  const $ = key => document.getElementById(key);
  const $$ = q => Array.from(document.querySelectorAll(q));
  const draw = willowGarden($("willows"));
  const rules = gardenRules(day);
  const {time, names, labels, inside} = rules;
  const pages = {
    visit: [$("visit"), $("name").innerHTML, $("lead").textContent],
    studio: [$("planner"), "A promise you can <em>keep</em>", "Change one part of the town. Test all 854 possible crossings."],
    carts: [$("carts"), "A lamp at <em>each counter</em>", "Can two people coordinate without seeing what the other sees?"]
  };
  const fresh = () => ({
    request: 265, first: 55, grace: 0, ramp: false, extra: [0, 0, 0],
    want: [0, 0, 1], ticket: -1, stage: 0
  });
  let s = fresh();
  let page = "visit";
  let signal = false, side = 0, commands = [12, 12];
  const starts = () => rules.times(s).map(time);
  const sentence = terms => terms.length < 2 ? terms.join("") :
    terms.slice(0, -1).join(", ") + " and " + terms[terms.length - 1];
  const late = kits => !(kits & 1) ? "The shuttle missed setup. Anyone mending a sail must wash their borrowed tool during the sitting and finish by 13:10." :
    !(kits & 4) ? "The awl missed setup. If you choose stars, finish by 13:10 to return your loan." :
    "The shuttle and awl are ready. Everyone can stay until 13:15.";
  const tag = text => `<div class="location eyebrow">${text}</div>`;
  const pressed = active => `aria-pressed="${active}"`;
  const choice = (group, num, label, active, extra = "") =>
    `<button type="button" data-${group}="${num}" ${pressed(active)} ${extra}>${label}</button>`;
  const jump = () => { $("story").focus({preventScroll: true}); $("story").scrollIntoView({block: "nearest"}); };


  function displaySeats(v) {
    const seated = s.stage === 2;
    const chairs = seated ? v.chairs : [[], [], []];
    draw({chairs, selected: s.ticket, father: seated && s.ticket >= 0});
    $("seatings").innerHTML = starts().map((t, j) => {
      let who = s.ticket === j ? "Reserved" : v.room[j] > 1 ? v.room[j] + " places" : "One place";
      if (seated) {
        const people = chairs[j].map(id => names[id]);
        if (j === s.ticket) people.push("Dad");
        who = people.length ? sentence(people) : "Free";
      }
      return `<li class="${s.ticket === j ? "chosen" : ""}"><b>${t}</b><span>${who}</span></li>`;
    }).join("");
  }

  function opening(v) {
    const book = starts().map((t, j) => {
      const allowed = v.people[0].every(c => inside(c.seats, j));
      return `<button data-ticket="${j}" ${allowed ? "" : "disabled"}>
        <span>${t}</span><small>${allowed ? "Promise" : "Too late"}</small></button>`;
    }).join("");
    return tag("Day 7 &nbsp; · &nbsp; 12:20 &nbsp; / &nbsp; The square") +
      `<h2 id="chapter">“When can I join you?”</h2>
       <p>Dad can trade his break just once. Name a bell now and he’ll sit beside you on the grass.
          Three chairs open at different times, each for ten minutes.</p>
       <p>You want to keep two plans open. Paint a tile with the ochre you bought, or prick stars into paper at the tower.
          Rue and Otis will choose their outings later.</p>
       <p class="bulletin">${late(v.kits)}</p>
       <div class="bell-options" role="group" aria-label="Promise a time">${book}</div>
       <button class="wait" data-ticket="-1">Wait for a seat without Dad</button>
       <p class="next-stop">Try to keep the meeting without taking away either friend’s choice.</p>`;
  }

  function outing(v) {
    const title = s.ticket < 0 ? "“I’ll catch you at supper.”" : "“I’ll be there at " + starts()[s.ticket] + ".”";
    const desc = ["Prick stars into dark paper", "Paint the ferry tile"];
    return tag("Day 7 &nbsp; · &nbsp; 12:20 &nbsp; / &nbsp; Your turn") +
      `<h2 id="chapter">${title}</h2>
       <p>There’s time to do one thing before you head to the garden. The others are crossing to the east bank.</p>
       <div class="your-plan">${v.people[0].map((c, i) =>
        `<button data-outing="${i}"><span class="stamp" aria-hidden="true">${i ? "◈" : "✦"}</span>
        <span>${desc[i]}<small>Arrive ${time(c.arrival)} · finish by ${time(c.deadline)}</small></span>
        <span aria-hidden="true">→</span></button>`).join("")}</div>
       <button class="text-button" data-back="0">Change the meeting</button>`;
  }


  function fork(v) {
    const locals = [1, 2].map(i => {
      const opt = v.guests[i];
      const desc = opt ? `Arrive ${time(opt.arrival)} · finish by ${time(opt.deadline)}` : "No chair needed";
      return `<div class="person">
        <div><strong>${names[i]}</strong><small>${desc}</small></div>
        <div class="presets" role="group" aria-label="${names[i]}’s plan">
        ${["Sail", "Boat", "Pass"].map((x, n) => choice("plan", n, x, s.want[i] === n, `data-id="${i}"`)).join("")}
        </div></div>`;
    }).join("");
    const missed = v.missed.map(c => names[c.id]);
    const outcome = missed.length ? sentence(missed) + (missed.length > 1 || missed[0] === "You" ? " miss" : " misses") + " the sitting." :
      s.ticket >= 0 ? "You and Dad share the shade." : "The keeper finds room.";
    const note = missed.length ?
      "There’s no chair left for ten minutes in the shade. You can still rest on the grass. Try changing the timetable." :
      v.example ? "Everyone who asked gets a seat this time. A change at the fork can still break the plan." :
      "Every pair of choices at the fork still works, including two sailors and two paddlers.";
    return tag(`Day 7 &nbsp; · &nbsp; ${s.ramp ? "12:27" : "12:24"} &nbsp; / &nbsp; The east fork`) +
      `<h2 id="chapter">Which way will they go?</h2>
       <p>You’ve left for the ${s.want[0] ? "kiln" : "tower"}. Rue and Otis each have two coins.
          They can mend a sail, spend both coins on a boat, or pass. Try a different decision for either of them.</p>
       <div id="locals">${locals}</div>
       <div id="ending" class="${missed.length ? "short" : ""}" role="status">
         <strong>${outcome}</strong><p>${note}</p>
       </div>
       <div class="actions">
         <button class="primary" data-open="studio">Change the town</button>
         ${v.example && !missed.length ? '<button data-snag>Find the conflict</button>' :
           '<button data-back="0">Choose a new time</button>'}
       </div>
       <div class="rewind">
         <button class="text-button" data-back="1">Change your outing</button>
         ${s.ticket >= 0 ? '<button class="text-button" data-wait>Try waiting instead</button>' : ""}
       </div>`;
  }


  function visit() {
    const v = rules.play(s);
    displaySeats(v);
    $("story").innerHTML = [opening, outing, fork][s.stage](v);
  }

  $("story").addEventListener("click", event => {
    const el = event.target.closest("button");
    if (!el || el.disabled) return;
    const d = el.dataset;
    if ("open" in d) return go(d.open);
    if ("ticket" in d) { s.ticket = +d.ticket; s.stage = 1; }
    if ("outing" in d) { s.want[0] = +d.outing; s.stage = 2; }
    if ("plan" in d) s.want[+d.id] = +d.plan;
    if ("snag" in d) s.want = rules.play(s).example;
    if ("wait" in d) s.ticket = -1;
    if ("back" in d) { s.stage = +d.back; if (!s.stage) s.ticket = -1; }
    visit();
    if ("plan" in d) {
      document.querySelector(`[data-plan="${d.plan}"][data-id="${d.id}"]`).focus({preventScroll: true});
    } else jump();
  });

  const times = [0, 1, 2];
  $("places").innerHTML = times.map(j => `<div>
    <label for="plus-${j}"></label>
    <select id="plus-${j}"><option value="0">+0</option><option value="1">+1</option><option value="2">+2</option></select>
    </div>`).join("");
  function additions(extra) {
    return sentence(extra.map((n, j) => n ? n + " at " + starts()[j] : "").filter(Boolean));
  }

  function planner() {
    const bells = starts();
    const v = rules.play(s), a = rules.audit(s);
    const req = s.request === 853 ? "No pause" : "Tick " + s.request;
    $("opening").textContent = req + "  ·  " + (s.ramp ? "Step-free" : "Footbridge stairs");
    $("delay").textContent = late(v.kits);
    $("when").value = s.request;
    $("when-label").textContent = req;
    $("when").setAttribute("aria-valuetext", req);
    $("first").value = s.first;
    $("first-label").textContent = bells[0];
    $("first").setAttribute("aria-valuetext", bells[0]);
    $("grace").value = s.grace;
    const grace = s.grace + " ticks · " + (s.grace / 60).toFixed(2) + " s";
    $("grace-label").textContent = grace;
    $("grace").setAttribute("aria-valuetext", grace);
    $("ramp").checked = s.ramp;
    for (const b of $$("[data-tick]")) b.setAttribute("aria-pressed", String(+b.dataset.tick === s.request));
    const head = $("windows").tHead.rows[0];
    for (const j of times) {
      head.cells[j + 2].textContent = bells[j];
      $("plus-" + j).value = s.extra[j];
      $("plus-" + j).previousElementSibling.textContent = bells[j];
    }
    $("windows").tBodies[0].innerHTML = v.people.flat().map(c =>
      `<tr><th scope="row">${names[c.id]} · ${labels[c.route]}</th><td>${time(c.arrival)}</td>` +
      times.map(j => inside(c.seats, j) ? '<td class="yes" aria-label="Eligible">✓</td>' :
        '<td aria-label="Unavailable">—</td>').join("") + "</tr>").join("");


    const safe = bells.filter((_, j) => v.safe[j]);
    const guarantee = safe.length ? "You can promise " + sentence(safe) + "." :
      "No advance time protects every choice.";
    const answer = v.any.needed ? "Even if you wait, add " + additions(v.any.extra) + " to cover all choices." :
      "If you wait, the keeper can seat everyone whichever outing they choose.";
    $("proof").innerHTML = `<strong>${guarantee}</strong><p>${answer}</p>`;
    $("buy-seats").disabled = !v.any.needed;
    $("remove").disabled = !s.extra.some(Boolean);
    $("across").innerHTML = `<b>Across all ${a.count} crossings</b>
      <div><span>Promise after the bulletin</span><strong>${a.early} / ${a.count}</strong></div>
      <div><span>Wait for a chair</span><strong>${a.later} / ${a.count}</strong></div>
      <p>Both counts require all visitors to keep their options.
         ${a.early < a.count && !s.ramp ? "Try ringing the first bell at 12:59." :
           a.later < a.count ? "Try adding " + additions(a.paid) + " for all crossing delays." :
           a.early < a.count ? "Each bell may be essential to someone else." :
           "A safe promise can depend on the bulletin."}</p>`;
  }

  function edit() {
    s.stage = 0;
    s.ticket = -1;
    planner();
  }
  for (const key of ["when", "first", "grace"]) $(key).addEventListener("input", e => {
    s[key === "when" ? "request" : key] = +e.target.value;
    edit();
  });
  for (const b of $$("[data-tick]")) b.addEventListener("click", () => {
    s.request = +b.dataset.tick;
    edit();
  });
  for (const j of times) $("plus-" + j).addEventListener("change", e => {
    s.extra[j] = +e.target.value;
    edit();
  });
  $("ramp").addEventListener("change", e => { s.ramp = e.target.checked; edit(); });
  $("remove").addEventListener("click", () => { s.extra.fill(0); edit(); });
  $("buy-seats").addEventListener("click", () => {
    const v = rules.play(s);
    s.extra = v.any.extra.map((n, j) => n + s.extra[j]);
    edit();
  });
  $("try-day").addEventListener("click", () => { s.stage = 0; s.ticket = -1; go("visit"); });


  // No counter can see the other's lamp. Changing one local instruction
  // changes every history with that observation at once.
  const bits = ["West · dark", "West · lit", "East · dark", "East · lit"];
  $("local-rules").innerHTML = bits.map((label, k) =>
    `<div class="person"><b>${label}</b><div class="presets" role="group" aria-label="${label}">
     ${["First", "Second"].map((call, i) => choice("call", i, call, false, `data-key="${k}"`)).join("")}
     </div></div>`).join("");

  function carts() {
    const {wins, outcomes, total} = rules.tally(commands, signal);
    const max = rules.tally(rules.best(signal), signal).wins;
    $("signal").checked = signal;
    $("which-flag").hidden = !signal;
    $("flag-note").textContent = signal ?
      "The flag is up if carrier 4 left by the end of tick 264. Set the rules for each flag position." :
      "Each visitor gets just one lamp. Set a call for each possible reading.";
    for (const b of $$("[data-flag]")) b.setAttribute("aria-pressed", String(side === +b.dataset.flag));
    for (const b of $$("[data-call]")) {
      const on = +inside(commands[side], +b.dataset.key) === +b.dataset.call;
      b.setAttribute("aria-pressed", String(on));
    }
    $("cart-result").innerHTML = `<strong>${wins} of ${total}</strong> crossings give both visitors a kit.`;
    $("outcomes").tBodies[0].innerHTML = outcomes.map(o =>
      `<tr class="${signal && o.light !== side ? "other" : ""}">
         <td>${o.a ? "Lit" : "Dark"}</td><td>${o.b ? "Lit" : "Dark"}</td>
         <td>${signal ? o.light ? "Up" : "Down" : "—"}</td>
         <td>${o.late ? "Late" : "Ready"}</td><td>${o.count}</td>
         <td class="${o.ok ? "yes" : "clash"}">${o.ok ? "Both" : "Clash"}</td>
       </tr>`).join("");
    $("cart-advice").textContent = wins === total ?
      "Both visitors can keep the loan. Each acted on their own lamp and the shared flag." :
      wins === max ? "This is as good as two private lamps get. Raise the public flag when carrier 4 leaves early." :
      "A clash means both requested the same cart. Change a call and look for the rows that move together.";
  }

  $("signal").addEventListener("change", e => { signal = e.target.checked; side = 0; carts(); });
  for (const b of $$("[data-flag]")) b.addEventListener("click", () => { side = +b.dataset.flag; carts(); });
  for (const b of $$("[data-call]")) b.addEventListener("click", () => {
    const mask = 1 << +b.dataset.key;
    commands[side] = (commands[side] & ~mask) | (+b.dataset.call ? mask : 0);
    carts();
  });
  $("solve-carts").addEventListener("click", () => { commands = rules.best(signal); carts(); });


  function render() {
    for (const [key, [panel]] of Object.entries(pages)) panel.hidden = key !== page;
    for (const b of $$(".modes button")) b.setAttribute("aria-pressed", String(b.dataset.open === page));
    $("name").innerHTML = pages[page][1];
    $("lead").textContent = pages[page][2];
    document.title = $("name").textContent + " · Sapphire M7";
    ({visit, studio: planner, carts})[page]();
  }

  function go(key) {
    if (location.hash === "#" + key) render();
    else location.hash = key;
  }
  function route() {
    const key = location.hash.slice(1);
    page = Object.prototype.hasOwnProperty.call(pages, key) ? key : "visit";
    render();
    window.scrollTo(0, 0);
  }
  window.addEventListener("hashchange", route);
  for (const b of $$(".modes button")) b.addEventListener("click", () => go(b.dataset.open));
  $("restart").addEventListener("click", () => {
    if (page === "carts") { side = 0; signal = false; commands = [12, 12]; }
    else s = fresh();
    render();
    window.scrollTo(0, 0);
  });
  $("help").addEventListener("click", () => $("guide").showModal());
  route();
  $("missing").hidden = true;
  $("restart").hidden = false;
})();
