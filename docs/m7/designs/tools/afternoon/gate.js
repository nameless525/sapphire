// Author-only inspection of the same ticket and desk data as holds.py.
// Each piece has a closed interval of reopening ticks and five sets of
// affine starts. All schedules were fixed before the display was built.
window.openCrossing = (host, data) => {
  "use strict";
  const $ = name => host.querySelector("#g-" + name);
  const f = new Intl.NumberFormat("en-US").format;
  const last = data.unopposed.at(-1) + 1;
  const names = ["Shuttle", "Traveler", "Lap", "Awl"];
  const order = ["Town order · flag at 264", "Redirect · flag at 264", "Keep lap time · flag at 264",
                 "Limit each delay · flag at 792", "Fewer people waiting · flag at 792"];
  const category = ["All in", "Shuttle", "Lap", "", "Awl", "", "Lap + awl"];
  const palette = ["#d6e6cf", "#49858b", "#6072a2", "", "#efba61", "", "#b64b35"];
  const initial = { q: 0, d: 516, rule: 0, link: 400 };
  const state = {...initial};
  const presets = [[0,516,"516 ticks"], [0,517,"One tick later"], [97,528,"Late shuttle"], [last,0,"No hold"]];
  const preset = (q,d,label) => `<button type="button" data-pair="${q},${d}">${label}</button>`;
  const slider = (key,label,max,min) => `<div class="timing">
    <label for="g-${key}">${label}</label>
    <input id="g-${key}" type="number" min="${min}" max="${max}" step="1">
    <input id="g-${key}-bar" type="range" aria-label="${label} in ticks" min="${min}" max="${max}" step="1">
  </div>`;

  function morning(q,d) {
    let i = 0;
    while (i < data.unopposed.length && data.unopposed[i] < q) ++i;
    const clear = i > 0 && q < last ? data.unopposed[i-1]+data.clear : 0;
    const x = Math.max(clear,q) + d;
    const [lo,, base, steps] = data.pieces[i].find(([a,b]) => a <= x && x <= b);
    const ticks = base.map((t,j) => t+(x-lo)*steps[j]);
    return {x, ticks};
  }
  const stops = times => times.map((t,i) => t+data.ages[i]);
  function loss(times) {
    const when = stops(times);
    return Number(when[0]>data.doors[0]) + 2*(when[2]>data.doors[1]) + 4*(when[3]>data.doors[2]);
  }
  const picture = i => `<svg viewBox="0 0 144 96" aria-hidden="true"><use href="#${i===1 ? "fish" : names[i].toLowerCase()}" width="144" height="96"/></svg>`;

  const counter = host.querySelector("#counter");
  host.innerHTML = `
  <div class="intro">
    <div>
      <h1 id="gate-title">The gate opens <em>one tick early</em></h1>
      <p>What happens when you give the gangway back sooner? Check every interruption up to 8.8 seconds.</p>
    </div>
    <button id="g-reset" class="text-button">Start over</button>
  </div>
  <div class="g-layout">
    <section aria-labelledby="g-map-label">
      <div class="g-head">
        <b id="g-map-label">What misses setup?</b>
        <span>${f(data.count)} mornings</span>
      </div>
      <div id="g-legend"></div>
      <div id="g-map">
        <svg id="g-graph" viewBox="-25 -7 982 521" role="img" aria-labelledby="g-alt"></svg>
      </div>
      <div class="presets g-samples" role="group" aria-label="Try an interruption">${presets.map(x => preset(...x)).join("")}</div>
      ${slider("q","Request",last,0)}
      ${slider("d","Duration",data.held,1)}
      <p class="fine">Ticks from 11:59:20 at 60 per second. Select a point on the chart or use the two controls. Request 853 means no hold.</p>
    </section>

    <section aria-label="Dispatch and receiving desks">
      <div class="g-head"><b>Who goes first?</b><span id="g-start"></span></div>
      <select id="g-law" aria-label="Gate policy">
        ${order.map((name,j)=>`<option value="${j}">${name}</option>`).join("")}
      </select>
      <div id="g-visit" role="status"></div>
      <details>
        <summary>What would change across town?</summary>
        <p>In town order, the next safe traveler goes as soon as possible. The lower ticket wins a tie. After a short interruption, that can send the glasshouse and observatory carriers to the back of the queue.</p>
        <p>Redirect changes two sets of crossings after the player steps off. It restores the original packing advice. One person waits longer on each of 18,774 mornings, up to 16.8 seconds.</p>
        <p>The two 792 options only change the 15,204 mornings when two deliveries miss together. Every previously timely delivery stays on time. Limit each delay adds 8.4 seconds for two travelers. Fewer people waiting adds 9.8 seconds for just one and gets both kits in.</p>
        <p>Keep lap time lets the glasshouse carrier leave at the original time. A different bag is needed on dark mornings. This changes 56,322 starts across the study, down from 71,526 with Redirect.</p>
      </details>
    </section>
  </div>

  <section class="g-signal" aria-labelledby="g-why">
    <div>
      <p class="eyebrow">Keep the town order &nbsp; / &nbsp; Change the notice</p>
      <h2 id="g-why">What can the clerk say?</h2>
      <p>Each traveler sends a message on departure. All four messages arrive, each with its own delay. The clerk can see when they arrive. Can you recommend one of two bags and a break with Dad before you know who will be late?</p>
      ${slider("link","Max delay",546,0)}
      <div class="g-shortcuts" role="group" aria-label="Message delays">
        ${[0,400,545,546].map((n,i)=>`<button data-link="${n}">${["Instant","400","545","546"][i]}</button>`).join("")}
      </div>
    </div>
    <div>
      <div id="g-report" aria-live="polite"></div>
      <details>
        <summary>Why can’t we answer sooner?</summary>
        <div id="g-tight"></div>
        <p><a href="tools/afternoon/interrupt.md">Read the timing proof and the limits of the test</a></p>
      </details>
    </div>
  </section>`;


  // Lookup only the 2,292 reopenings in the policy. Each column below
  // indexes a consecutive range of them. Keep exact cells even on touch.
  const height = 376, left = 62, top = 29;
  const py = d => top + height * (data.held-d)/data.held;
  const px = q => left + q + 0.5;
  const cache = new Map();
  function chart(rule) {
    if (cache.has(rule)) return cache.get(rule);
    const hist = Array(7).fill(0), paths = palette.map(()=>"");
    const table = data.pieces.map((pieces,i) => {
      const cells = [];
      for (const [lo,hi,base,step] of pieces) {
        const begin = 4*rule;
        for (let x=lo; x<=hi; ++x)
          cells[x] = loss(base.slice(begin,begin+4).map((v,j) => v+(x-lo)*step[j+begin]));
      }
      return cells;
    });
    ++hist[loss(morning(last,0).ticks.slice(4*rule,4*rule+4))];
    let part = 0;
    for (let q=0; q<last; ++q) {
      if (data.unopposed[part] < q) ++part;
      const v = table[part], start = part ? Math.max(q,data.unopposed[part-1]+data.clear) : q;
      let i = 1;
      while (i <= data.held) {
        const mark = v[start+i];
        let j = i;
        while (j < data.held && v[start+j+1] === mark) ++j;
        hist[mark] += j-i+1;
        if (mark) paths[mark] += `M${q} ${data.held-j}h1v${j-i+1}h-1Z`;
        i = j+1;
      }
    }
    if (hist.reduce((a,b)=>a+b) !== data.count) throw Error("Incomplete gate projection");
    const art = `<title id="g-alt">Every hold by request tick and duration. The colors indicate what misses setup. Use the controls beneath to read any case.</title>
      <defs>
        <pattern id="g-twill" width="10" height="10" patternUnits="userSpaceOnUse" patternTransform="rotate(40)">
          <rect width="10" height="10" fill="${palette[6]}"/>
          <path d="M0 0v10" stroke="#f9c19e" stroke-opacity=".67" stroke-width="3"/>
        </pattern>
      </defs>
      <g shape-rendering="crispEdges" transform="translate(${left} ${top}) scale(1 ${height/data.held})">
        <rect width="${last}" height="${data.held}" fill="${palette[0]}"/>
        ${paths.map((p,i)=>p ? `<path d="${p}" fill="${i===6 ? "url(#g-twill)" : palette[i]}"/>` : "").join("")}
      </g>
      <g class="g-ticks" fill="#3e564d" font-size="21">
        ${[0,180,264,432,600,768,852].map(q => `
          <path stroke="#284e45" stroke-opacity=".22" d="M${px(q)} ${top}V${py(0)+8}"/>
          <text x="${px(q)}" y="${py(0)+40}" text-anchor="middle">${q}</text>`).join("")}
        ${[1,132,264,396,528].map(d=>`
          <path stroke="#284e45" stroke-opacity=".2" d="M${left-5} ${py(d)}h858"/>
          <text x="${left-19}" y="${py(d)+7}" text-anchor="end">${d}</text>`).join("")}
        <text x="${left}" y="${py(0)+76}">Duration ↑</text>
        <text x="${left+last}" y="${py(0)+76}" text-anchor="end">Request tick →</text>
      </g>
      <g id="g-pin" pointer-events="none"></g>`;
    const legend = category.map((name,i)=> name ? `<div><span class="g-swatch g-c${i}"></span>${name}<b>${f(hist[i])}</b></div>` : "").join("");
    const result = {art, legend};
    cache.set(rule,result);
    return result;
  }
  let shown = -1;
  function plot() {
    const {rule,q,d} = state;
    if (shown !== rule) {
      const {art,legend} = chart(rule);
      $("graph").innerHTML = art;
      $("legend").innerHTML = legend;
      shown = rule;
    }
    const x = px(q), y = py(d-.5);
    $("pin").innerHTML = q === last ? "" : `
      <path d="M${x} ${top}V${py(0)}M${left} ${y}h${last}" stroke="#163a33" stroke-width="2" stroke-dasharray="6 5"/>
      <circle cx="${x}" cy="${y}" r="12" fill="#fffbed" stroke="#173931" stroke-width="3"/>
      <circle cx="${x}" cy="${y}" r="6" fill="#173931"/>`;
  }

  function receive() {
    const {q,d,rule} = state;
    const {x,ticks} = morning(q,d);
    const starts = ticks.slice(rule*4,rule*4+4);
    const sequence = [0,1,2,3].sort((i,j)=>starts[i]-starts[j]);
    const missing = loss(starts);
    const ends = stops(starts);
    const sample = data.flags[rule], lit = starts[3] <= sample;
    const bag = lit ? 3 : rule===2 ? 6 : 5;
    const pack = lit ? "shuttle and lap" : rule===2 ? "lap and awl" : "shuttle and awl";
    const moved = starts.map((t,i)=>t-ticks[i]);
    const delayed = sequence.filter(i => moved[i]>0);
    const who = delayed.map(i=>`ticket ${i+1}`).join(" and ");
    const largest = Math.max(0,...moved);
    const title = {0:"All three deliveries make it.", 1:"The shuttle misses setup.", 2:"The lap misses setup.",
                   4:"The awl misses setup.", 6:"Two deliveries miss setup."}[missing];
    const note = !rule ? (missing===6 ? "Compare the 516 and 517 tick holds under the chart. That extra tick changes the order." :
      "The flag checks whether ticket 4 has left. A bag that works today can fail on another morning.") :
      !largest ? "This order keeps every start on this morning. Try the 516-tick hold to see the change." :
      `Compared with town order, ${who} ${delayed.length > 1 ? "each leave" : "leaves"} ${(largest/60).toFixed(1)} seconds later.${(loss(ticks.slice(0,4)) & missing) !== missing ? " The awl now misses setup." : ""}`;
    $("start").textContent = q===last ? "No interruption" : `Reopens at ${f(x)}`;
    $("visit").innerHTML = `
      <h2>${title}</h2>
      <table aria-label="Travelers in departure order, all times in ticks">
        <thead><tr><th>Ticket</th><th>Leaves</th><th>Stops</th><th>Setup</th></tr></thead>
        <tbody>${sequence.map(i => {
          const limit = [data.doors[0],null,data.doors[1],data.doors[2]][i];
          const late = limit && ends[i]>limit;
          return `<tr>
            <th scope="row"><span>${picture(i)}${i+1} · ${names[i]}</span></th>
            <td>${f(starts[i])}${moved[i] ? `<small>${moved[i]>0?"+":"−"}${f(Math.abs(moved[i]))}</small>` : ""}</td>
            <td>${f(ends[i])}</td>
            <td class="${late ? "g-late" : ""}">${!limit?"—":late?`${f(ends[i]-limit)} late`:"On time"}</td>
          </tr>`;
        }).join("")}</tbody>
      </table>
      <div class="g-note ${missing & ~bag ? "g-short" : ""}">
        <b>${lit?"Flag up":"Flag down"} at ${sample} · Pack ${pack}</b>
        <p>${missing & ~bag ? "The bag has no lap. The glasshouse turns you away." : "The bag keeps all three crafts open on this trip."}</p>
      </div>
      <p class="g-caption">${note}</p>`;
  }
  function explain() {
    const L = state.link;
    // In a hard pair, the later launch need only wait until the earlier
    // launch plus L. After that tick both histories cannot stay silent.
    function critical(advice) {
      if (L>=546) return [[115,528],[181,1]];
      if (L < (advice ? 445 : 337)) return [advice ? [97,528] : [0,517], [0,516]];
      const y = Math.min(708,180+L);
      return [[Math.max(0,y-528),Math.min(528,y)],[181,528]];
    }
    function when(pair) {
      const [a,b] = pair.map(([q,d])=>morning(q,d).ticks.slice(0,4));
      return Math.min(...a.map((v,i)=>Math.abs(v-b[i])>L ? Math.min(v,b[i])+L : Infinity));
    }
    const a = critical(true), b = critical(false);
    const reading = data.questions.find(([upper])=>L<=upper);
    const cost = reading ? `<p>To confirm the awl report using only yes or no questions about a message arriving by a given tick, the clerk needs <b>${reading[1]}</b> fixed ${reading[1]===1?"check":"checks"}. With permission to consult the saved record, at most <b>${reading[2]}</b> ${reading[2]===1?"answer":"answers"} would do.</p>` : "";
    const advice = when(a), fact = when(b);
    const witness = (p,n) => `<p>${n} &nbsp; ${p.map(([q,d])=>preset(q,d,`${q} / ${d}`)).join(" or ")}</p>`;
    $("report").innerHTML = !Number.isFinite(fact) ?
      `<h2>Even the full record can agree.</h2><p>These two crossings can produce identical arrival times. One needs an early break with Dad and the other a late one. The clerk has to leave the promise open.</p>` :
      `<dl>
        <div><dt>Bag and break</dt><dd>${f(advice)}<span> ticks</span></dd></div>
        <div><dt>Definite report</dt><dd>${f(fact)}<span> ticks</span></dd></div>
      </dl>
      <p>${fact===advice ? "Both messages can go out at the same tick." :
        `<b>${fact-advice} ticks sooner.</b> The clerk can recommend a safe bag and a break with Dad before saying whether the awl is late.`}
        Use the 12:59 first bell and ordinary walks in <a href="m7-bells.html">the garden</a>.</p>`;
    $("tight").innerHTML = `<p>Compare these mornings in town order. Each button gives the request and duration. ${Number.isFinite(fact) ? "Until the stated tick, the clerk could have seen exactly the same messages." : "Even after every report arrives, both trips can still fit the same record."}</p>` +
      witness(a, fact===advice?"Both":"Advice") + (fact===advice?"":witness(b,"Fact")) + cost;
  }

  function refresh(skip = null) {
    for (const key of ["q","d","link"]) {
      const none = key==="d" && state.q===last;
      for (const input of [$(key), $(key+"-bar")]) {
        if (input !== skip) input.value = String(none ? (input.type==="range"?1:"") : state[key]);
        input.disabled = none;
      }
    }
    $("law").value = String(state.rule);
    for (const b of host.querySelectorAll(".g-samples [data-pair]"))
      b.setAttribute("aria-pressed",String(b.dataset.pair === `${state.q},${state.d}`));
    for (const b of host.querySelectorAll("[data-link]"))
      b.setAttribute("aria-pressed",String(Number(b.dataset.link)===state.link));
    plot();
    receive();
    explain();
  }
  function set(q,d) {
    state.q = q;
    state.d = q===last ? 0 : (d || 516);
    refresh();
  }
  host.addEventListener("click", event => {
    const b = event.target.closest("button");
    if (!b) return;
    if (b.dataset.pair) {
      const tight = b.closest("#g-tight");
      if (tight) state.rule = 0;
      set(...b.dataset.pair.split(",").map(Number));
      if (tight) $("q").focus();
    } else if (b.dataset.link) {
      state.link = Number(b.dataset.link);
      refresh();
    } else if (b.id === "g-reset") {
      Object.assign(state, initial);
      resetDesk();
      refresh();
    }
  });
  host.addEventListener("input", e => {
    const x = e.target;
    if (x.tagName !== "INPUT" || !x.validity.valid || !x.value) return;
    const key = x.id.split("-")[1];
    state[key] = x.valueAsNumber;
    if (key==="q") state.d = state.q === last ? 0 : state.d || 516;
    refresh(x);
  });
  host.addEventListener("change", e => {
    if (e.target===$("law")) state.rule = Number(e.target.value);
    refresh();
  });
  const graph = $("graph");
  function point(e) {
    const p = new DOMPoint(e.clientX,e.clientY).matrixTransform(graph.getScreenCTM().inverse());
    const q = Math.floor(p.x-left);
    const d = data.held-Math.floor((p.y-top)*data.held/height);
    if (q>=0 && q<last && d>0 && d<=data.held) set(q,d);
  }
  let resetDesk = () => {};
  if (counter && data.counter && window.openLoanDesk) {
    host.append(counter);
    counter.hidden = false;
    resetDesk = window.openLoanDesk(counter, data.counter, picture, (q,d)=>{
      state.rule = 0;
      set(q,d);
      $("q").focus();
    });
  }
  graph.addEventListener("pointerdown", e=>{
    if (e.button!==0) return;
    graph.setPointerCapture(e.pointerId);
    point(e);
  });
  graph.addEventListener("pointermove", e=>{ if (graph.hasPointerCapture(e.pointerId)) point(e); });
  refresh();
};
