/* Counterfactual reader. The Python owners replay and check every leaf.
 * The order of choices comes from the catalogue. No plans are decided here. */
function sapphireKettle(host, book) {
  "use strict";
  const find = selector => host.querySelector(selector);
  const set = (key, html) => { find(".kt-"+key).innerHTML = html };
  const bit = name => 1 << book.axes.indexOf(name);
  const changes = {
    seconds:"Kit stays 3,841 seconds instead of 3,842",
    mist:"Mist hides the last second of day five’s watch",
    freight_due:"A prior freight order needs day seven",
    fuel:"There is no spare charcoal",
    teach:"Lise keeps the bench for freight",
    study:"Nell declines the lesson",
    fit:"Nell’s test loop slips",
    shutter:"A shutter blocks one second on day six",
    offer:"Nell declines relief duty",
    cleared:"The workshop withdraws clearance",
    elsewhere:"Nell is away on day seven",
    returns:"Kit skips late tea",
    speak:"Lise chooses to say nothing",
    buy:"Yuni keeps the two coins",
    player_order:"You pass on the ochre",
  };
  const examples = [
    ["The usual week"],["One second less","seconds"],["Mist at the quay","mist"],
    ["Freight comes first","freight_due"],["No spare fuel","fuel"],
    ["A failed fitting","fit"],["A lesson without a shift","offer"],
    ["Permission withdrawn","cleared"],["An empty bench","elsewhere"],
    ["One blind second at the easel","shutter"],["A cold second cup","returns"],
    ["Tea in silence","speak"],["Yuni saves the wages","buy"],
    ["The last lot stays put","buy","player_order"],
  ];
  function resolve(mask) {
    let ref = book.root;
    while (ref >= 0) {
      const [axis, a, b] = book.nodes[ref];
      ref = mask & (1 << axis) ? b : a;
    }
    return book.outcomes[-1-ref];
  }
  const cases = examples.map(([, ...names]) => names.reduce((n, k) => n | bit(k), 0));
  let mask = 0, player = false, day = 2;
  const has = name => !!(mask & bit(name));
  host.innerHTML = `<div class="intro">
    <div><span class="kicker">Quayside &nbsp; / &nbsp; A week in seven watches</span>
    <h1 id="kettle-title">Who bought the last ochre?</h1>
    <p class="dek">You arrive at noon with two coins for a packet of pigment. Trace the sale back to a cup of tea, a packing lesson and a chance meeting five days ago.</p></div>
    <div class="choose"><label for="kt-case">Replay a week</label>
    <select id="kt-case">${examples.map(([title], i)=>`<option value="${i}">${title}</option>`).join("")}
    <option value="-1" disabled>Custom week</option></select></div>
  </div>
  <div class="kt-band">
    <div class="kt-toggle"><button id="kt-author" type="button">Studio story</button>
    <button id="kt-player" type="button">Player receipt</button></div>
    <div class="kt-toggle"><button id="kt-second" type="button">Shorten Kit’s visit by 1 s</button>
    <button id="kt-reset" type="button">Reset</button></div>
  </div>
  <div class="kt-grid">
    <div class="kt-left">
      <figure class="kt-still">
        <div class="kt-illustration"></div>
        <figcaption class="kt-caption" role="status" aria-atomic="true"></figcaption>
      </figure>
      <div class="kt-watches">
        <div class="kt-who"><h2>Who saw whom?</h2><span>Choose a day to inspect</span></div>
        <div class="kt-notes"></div>
        <p class="kt-legend"><span><i>+</i> Two minutes together</span><span><i>−</i> No such meeting</span><span><i>?</i> Couldn’t tell</span></p>
        <div class="kt-day"></div>
        <p class="kt-rule">A regular becomes noticeable after three meetings in four watches, including the fourth, then two fully witnessed misses. A gap in sight can spoil a miss. It can’t erase a meeting already seen.</p>
      </div>
    </div>
    <section class="kt-story" aria-label="Sequence of events"></section>
  </div>
  <details class="kt-writer">
    <summary>Change the week <span class="kt-count"></span></summary>
    <p>Each box changes one circumstance or decision. Some only matter if a previous event happened. The player controls the order alone.</p>
    <div>${[["Days 1–5 · The quay",["seconds","mist","freight_due","fuel"]],
      ["Day 6 · The lesson",["teach","study","fit","shutter"]],
      ["Day 7 · The shift",["offer","cleared","elsewhere","returns"]],
      ["Day 7 · The stall",["speak","buy","player_order"]]].map(([title, keys]) =>
        `<fieldset><legend>${title}</legend>${keys.map(k => `<label><input type="checkbox" data-kt="${k}">${changes[k]}</label>`).join("")}</fieldset>`).join("")}</div>
  </details>
  <p class="kt-tail">Offline Studio study &nbsp; · &nbsp; 3,598 earlier watches &nbsp; · &nbsp; ${(1 << book.axes.length).toLocaleString("en-US")} weeks checked &nbsp; · &nbsp; ${book.nodes.length} decisions &nbsp; · &nbsp; ${book.outcomes.length} distinct records</p>`;


  // An illustration of late service. The receipt uses only the public tea field.
  function still(tea, together) {
    const cup = (x,y,color) => `<g transform="translate(${x} ${y})">
      <ellipse cy="14" rx="34" ry="6" fill="#402925" opacity=".48"/>
      <path d="M19-9c30-7 18 21-7 16" stroke="#f3dbc1" stroke-width="5" fill="none"/>
      <path d="M-26-13Q-22 19-2 15Q20 19 26-13" fill="${color}"/>
      <path d="M-25-13Q-24 9 0 15Q-22 18-26-13" fill="#224b43" opacity=".55"/>
      <ellipse cy="-13" rx="26" ry="6" fill="#fff2d7"/>
      <ellipse cy="-12" rx="22" ry="4.3" fill="${tea?"#773720":"#bc9772"}"/>
      <path d="M-19-4q19 7 39 0" fill="none" stroke="#fff2d7" stroke-width="3"/>
      </g>`;
    const steam = tea ? `<g fill="none" stroke="#fff5dc" opacity=".82" stroke-width="3" stroke-linecap="round">
      <path d="M288 115q-14-7-4-18t-2-18M274 114q-8-6-6-13M354 183q-10-9 0-18t0-16"/>
      ${together ? '<path d="M434 194q-9-12 1-20t-3-23"/>' : ""}
      </g>` : "";
    set("illustration", `<svg viewBox="0 0 760 268" role="img" aria-label="A copper kettle on the quay. ${tea?"Late tea was served.":"The kettle is cold."}">
      <defs>
        <linearGradient id="kt-sky" x2="0" y2="1">
          <stop stop-color="${tea?"#eab27d":"#87a9a8"}"/><stop offset=".57" stop-color="${tea?"#ffe6b3":"#d6ddd0"}"/>
        </linearGradient>
        <linearGradient id="kt-copper">
          <stop stop-color="#7e3525"/><stop offset=".38" stop-color="#c46236"/><stop offset=".71" stop-color="#ef9956"/><stop offset=".92" stop-color="#faad63"/><stop offset="1" stop-color="#b54c29"/>
        </linearGradient>
        <g id="kt-tree">
          <path d="m0 -43 -10 22 5 -1 -10 13 7 -1 -9 12h34l-9 -13 7 2 -11 -15 5 2Z"/>
        </g>
        <g id="kt-pier">
          <rect width="8" height="48" fill="#644236"/><path d="M-2 0h12v5H-2z" fill="#c59364"/><path d="M-1 7h10M-1 10h10" stroke="#e7bb82"/>
        </g>
      </defs>
      <path fill="url(#kt-sky)" d="M0 0h760v268H0z"/>
      <circle cx="503" cy="87" r="38" fill="#fff4c4"/>
      <path fill="#fff5d6" opacity=".65" d="M174 60h197l-84-5q-19-11-43 0Zm310-4h183l-71-4-12-8-8 6-31 3Z"/>
      <path fill="#9bb9ab" d="M0 135 83 83l69 22L297 58l41 26 19-1 9-6 88 48 102-36 36-23 32 23 136-55V158H0Z"/>
      <path fill="#f4e5c8" d="m248 74 49-16 41 26-38-11 16 15-35-16-20 12 9-11ZM555 90l37-24 32 23-27-9 8 13-20-16z"/>
      <path fill="#518c82" d="M0 103 69 74l86 45 147-29 103 44 60-6 72-18 20 5 99-29 28-30 76-9v110H0z"/>
      <path fill="#31665d" d="M0 109Q187 103 253 142L380 158H0ZM423 157l91-23 39 3 72-25 135-4v54Z"/>
      <g fill="#2d6459">${Array.from({length:34},(_,i)=>`<use href="#kt-tree" transform="translate(${537+i*7} ${143-i*.93}) scale(${.27+.13*(i%5)})"/>`).join("")}</g>
      <g fill="#fff0c6">
        <path d="M492 145v-11h20v11zM519 141v-19h15v19zM536 142v-13h27v13zM567 136v-20h32v20z"/>
        <path d="M525 121V96h3v25Z"/>
      </g>
      <path fill="#a4472d" d="M486 134l16-8 14 8zM519 122l7-25 8 25zM532 129l14-9 22 9zM562 116l9-10h21l11 10Z"/>
      <path stroke="#243f3a" stroke-width="3" d="M498 138v5m6-5v4m22-14v7m19-2v6m11-6v6m21-16v11m10-11v6"/>
      <path fill="#74aca0" d="M0 149H760v70H0z"/>
      <path fill="#fbdf9d" d="M465 149h76l-50 4 31 3-15 1 32 2-63 2 21-3-23-4zm-23 19h78l-61 3Zm42 12h62l-57 2Zm-68 9h110l-77 4z"/>
      <path stroke="#bdd6b8" stroke-width="2" d="M11 164h50m151 17h101m41-27h56m-26 11h52m-50 17h29m160-18h65m-78 26h97m-360 0h42"/>
      <path d="M371 161h74l-14 7h-51z" fill="#382f2d"/><path d="M409 160v-53" stroke="#4d3f36" stroke-width="2"/>
      <path fill="#fbeacc" d="M405 156h-32l32-44Z"/><path fill="#c66035" d="M413 157h23l-23-38Z"/>
      <path fill="#28514b" d="m589 153 171-33v74l-151-27z"/>
      <path fill="none" stroke="#304d48" stroke-linecap="round" stroke-width="2" d="M390 81q5-1 8 4 1-6 7-7M415 68q6 0 9 5 0-5 8-6"/>
      <g><use href="#kt-pier" x="560" y="155"/><use href="#kt-pier" x="641" y="163"/>
        <path d="M564 163q39 38 80 8l27 19" stroke="#775244" fill="none" stroke-width="3"/></g>

      <g fill="#4b382b">
        <path d="M61 0h26v219H61zm617 0h21v218h-21zM0 9h760v17H0z"/>
        <path d="M83 90 153 26h-23L83 67Zm596-6-76-58h25l51 38Z"/>
      </g>
      <path d="M64 0h4v205h-4zM680 0h4v206h-4z" fill="#99613c"/>
      ${Array.from({length:14},(_,i)=>`<path d="M${i*56-11} 0h56v29q-28 25-56 0z" fill="${i%2?"#b85632":"#eee0af"}"/>`).join("")}
      <path d="M0 0h760v11Q523 5 205 20T0 19Z" fill="#412a1e" opacity=".18"/>
      <path d="M0 197H760v71H0Z" fill="#b5764c"/>
      <path d="M0 197H760v6H0Zm0 26 760-5v5L0 226zm0 33 760-8v3L0 261z" fill="#6c3e31"/>
      <path d="M0 201h760M512 225h248M21 257l179-2m151-7 167-2" stroke="#df9b63" stroke-width="2"/>
      <path d="M0 115q58 1 105 55l29 68L0 248z" fill="#3d4e38"/>
      <path d="M0 221q104 0 151-69-64-2-97 35 35-52 26-79-38 4-46 44L0 115Z" fill="#557348"/>
      <path d="M19 244q59-87 175-74-58 66-175 74Z" fill="#21413a"/>
      <path fill="#fee1a7" d="m502 217 129-19 80 37-157 23z"/>
      <path stroke="#62786b" d="m543 221 33-4m-22 9 30-4m-25 9 34-4m-26 9 32-5m5 11 59-12m-54-10 7-6 12 3 3-7 31 15-48 8Z" fill="none" stroke-width="2"/>
      <path d="m551 251 92-43 3 5-87 40-14 1Z" fill="#493a2b"/>
      <path d="m604 232 103-25 53 22v39H586Z" fill="#935139" opacity=".46"/>
      <path d="M655 227 674 172l35-3 29 52-42 12z" fill="#bc652d"/><path d="M675 172 709 169 696 234Z" fill="#d78737"/>
      <path d="m670 170 47-5-3 10-40 4Z" fill="#eab558"/><path d="M686 174l9 60m-34-26 67-6" stroke="#5c422c" stroke-width="2"/>
      <ellipse cx="249" cy="221" rx="114" ry="15" fill="#5b3429"/>
      <path d="M156 211h153l-9 16H169Z" fill="#332621"/>
      <path d="M177 159Q164 90 228 89T293 162" fill="none" stroke="#2a2d28" stroke-width="10"/>
      <path d="M188 103Q212 78 252 91" stroke="#7e4833" stroke-width="14" fill="none" stroke-linecap="round"/>
      <path d="M294 204Q332 196 337 151l10-8-19-2Q315 160 290 164Z" fill="#a84c29"/>
      <path d="M295 177q24-5 34-31l8-1-6 7q-4 27-36 37Z" fill="#e08643"/>
      <path d="M182 139Q130 176 168 212Q221 228 295 212Q333 172 275 139Z" fill="url(#kt-copper)"/>
      <path d="M165 207q69 12 135-2l-7 10q-76 13-124-1Zm15-70h97v8h-97Z" fill="#733b2b"/>
      <path d="M173 142q28-33 111-5l-7 6z" fill="#d7703d"/>
      <path d="M183 139q30-18 85-6l14 5z" fill="#ffaa59"/>
      <path d="M223 127q-19-18 6-17t5 17Z" fill="#302a25"/>
      <path d="M247 151q26 4 25 36M263 152q14 6 14 18" stroke="#ffca74" fill="none" stroke-width="5" stroke-linecap="round"/>
      <circle cx="186" cy="159" r="7" fill="#653624"/><circle cx="185" cy="157" r="3" fill="#ef9351"/>
      ${cup(355,209,"#73a790") + cup(433,222,"#eee0bf") + steam}
    </svg>`);
  }


  const classify = {"+":"met", "-":"miss", "?":"gap"};
  const spell = {"+":"two minutes together", "-":"no two-minute meeting", "?":"incomplete watch"};
  function watches(row) {
    const columns = ["Day", ...Array.from({length:7},(_,i)=>i+1)];
    set("notes", `<div class="kt-eyes">Witness</div>${columns.slice(1).map(i=>{
      const signs = [row.quay[i-1], row.sketch[i-1]];
      return `<button data-day="${i}" aria-label="Day ${i}. Lise and Kit, ${spell[signs[0]]}. Yuni and Nell, ${spell[signs[1]]}.">
        <span>${i}</span>${signs.map(s => `<i class="kt-${classify[s]}">${s === "-" ? "−" : s}</i>`).join("")}</button>`;
    }).join("")}<div class="kt-pair">Lise &amp; Kit</div><div class="kt-pair">Yuni &amp; Nell</div>`);
    host.querySelectorAll(".kt-notes button").forEach(button=>{
      button.onclick=()=>{day=Number(button.dataset.day);detail(row)};
    });
    detail(row);
  }
  function detail(row) {
    host.querySelectorAll(".kt-notes button").forEach(b=>b.setAttribute("aria-pressed",String(day===Number(b.dataset.day))));
    const intervals = book.spans[has("seconds") ? 1 : 0][day-1];
    const duration = Math.max(0, ...intervals.map(([a,b])=>b-a));
    const clock = t=>`07:${String(Math.floor(t/60)).padStart(2,"0")}:${String(t%60).padStart(2,"0")}`;
    const visits = intervals.map(([a,b])=>clock(a)+"–"+clock(b)).join(", ");
    const symbol = row.sketch[day-1];
    const mist = row.quay[day-1]==="?";
    const remark = day===4?"Yuni earns two coins installing the bench and misses the whole sketch break.":
      symbol==="?"?"A shutter blocks one second. Yuni’s rule requires a complete watch to count a miss.":
      symbol==="+"?"Nell and Yuni share the sketch break.":
      day===6?"Nell is learning to pack. Yuni sees no two-minute visit.":
      row.late?"Nell is covering the bench. Yuni sees no two-minute visit.":
      "Nell is away. Yuni sees no two-minute visit.";
    set("day",`<span class="caps">Day ${day} &nbsp; / &nbsp; Lise watches from 07:00 to 07:40</span>
      <p>${duration?`<strong>${duration.toLocaleString("en-US")} s</strong> &nbsp;·&nbsp; ${visits}. ${duration===119?"One second short.":duration===120?"Just long enough.":"The full watch."}`:
        mist?"Mist hides one second. A gap leaves the watch unresolved.":"No visit from Kit during the full morning watch."}</p>
      <span class="caps">Yuni watches from 09:30 to 10:00</span><p>${remark}</p>`);
  }
  function step(when, title, body, lit=false) {
    return `<li class="${lit?"kt-live":""}"><span class="caps">${when}</span>
      <h3>${title}</h3><p>${body}</p></li>`;
  }
  function board(row) {
    const p = row.player;
    const learns = "After two mornings without Kit, Lise wants to serve tea later. Nell agrees to learn packing so she can cover. " +
      (row.trained ? "She passes the loop test. Practice uses tomorrow’s extra freight slot.":
       "The test loop slips. Practice still costs tomorrow’s extra freight slot.");
    const barriers = [
      has("freight_due") && "A previous order holds the slot.",
      has("fuel") && "There’s no charcoal.",
      has("teach") && "Lise keeps packing.",
      has("study") && "Nell declines."
    ].filter(Boolean).join(" ");
    const lesson = row.lesson ? learns : !row.lise ?
      (has("seconds")?"With just two meetings on days one to four, Lise has no reason to move tea.":
       "Mist broke the sequence. Lise can’t count the gap as a miss.") :
      `Lise notices Kit’s absence. ${barriers}`;
    const shift = row.late ?
      (row.together?"Kit returns. ":"Kit stays away. ") +
      "Lise spends the charcoal to open from 09:00 to 11:00." :
      row.missing?"The bench confirms a missed shift. Lise holds her post and keeps the charcoal.":
      row.relief?"The workshop withdraws clearance. Lise holds her post. This is no missed appointment.":
      row.trained?"Nell chooses against relief duty. The qualification stands.":
      "Lise stays at the bench. There’s no trained relief packer.";
    const talk = row.invite ? " With Kit willing and alone, Lise can offer the last cup." :
      row.together ? " Lise keeps the moment to herself." : "";
    const plan = row.yuni ?
      "Two missed breaks complete Yuni’s own pattern. " + (row.ochre ?
        "Yuni spends both installation coins on the last ochre for a solo sketch." :
        "Yuni keeps both installation coins.") :
      (row.sketch[5]==="?"?"Yuni can’t count day six as a miss. ":
        "Yuni hasn’t missed Nell twice in succession. ")+"The two installation coins stay in Yuni’s pocket.";
    const order = has("player_order") ? "You pass on the pigment." :
      p.ochre ? "You pay two coins for the last lot." : "You ask for the last lot. The shelf is empty.";
    const outcome = p.ochre ? "The ochre is yours." :
      p.stock ? "One packet is left." : player ? "Sold out." : "Yuni has the ochre.";
    const chips = `<div class="kt-totals"><span>Your coins <b>${p.coins}</b></span><span>Your packets <b>${+p.ochre}</b></span>
       <span>Stock <b>${p.stock}</b></span></div>`;
    set("caption",`<div><span class="caps">Noon &nbsp; / &nbsp; Day seven</span>
      <strong>${outcome}</strong></div><p>${order}</p>`);
    if (player) {
      set("story", `<span class="kicker">Your receipt &nbsp; / &nbsp; Day ${p.as_of}</span><h2>At the market</h2>
        ${chips}<dl>${[
          ["Last order",has("player_order")?"Passed":p.ochre?"Filled":"Unfilled"],
          ["Price paid",p.ochre?"2 coins":"0 coins"],
          ["Crew on duty",p.crew.join(" and ")],
          ["New qualification",p.qualified.map(q=>`${q.role}, ${q.pattern} on day ${q.day}`).join(", ")||"None posted"],
          ["Extra freight dates",p.slots.join(" · ")],
          ["Late tea",p.tea ? "Day "+p.tea : "Closed"]
        ].map(([name,v])=>`<div><dt>${name}</dt><dd>${v}</dd></div>`).join("")}</dl>
        <p class="kt-plain">These are your purchases and public postings. The stall reports remaining stock. It supplies no buyer identity or private reason.</p>`);
      return;
    }
    set("story", `<span class="kicker">Studio &nbsp; / &nbsp; Behind the counter</span><h2>How the week turns</h2>
      <ol>
        ${step("Day 6 · 07:40",row.lesson?"Lise offers a lesson":row.lise?"No lesson is booked":"Tea stays put",lesson,row.lesson)}
        ${step("Day 7 · 09:00",row.late?"Nell takes the bench":row.missing?"Nell misses the shift":row.relief?"The shift is cancelled":"Lise keeps packing",shift+talk,!!row.late)}
        ${step("Day 7 · 11:00",row.ochre?"Yuni buys pigment":"Yuni saves the wages",plan,row.ochre)}
        ${step("Day 7 · Noon",has("player_order")?"No order":p.ochre?"Sale at the stall":"Your order goes unfilled",order,p.ochre)}
      </ol>${chips}`);
  }


  function render() {
    const row = resolve(mask);
    find("#kt-case").value=String(cases.indexOf(mask));
    find("#kt-reset").disabled=!mask;
    find("#kt-player").setAttribute("aria-pressed", String(player));
    find("#kt-author").setAttribute("aria-pressed", String(!player));
    find("#kt-second").setAttribute("aria-pressed", String(has("seconds")));
    find("#kt-second").textContent=has("seconds")?"Restore the second":"Shorten Kit’s visit by 1 s";
    find(".kt-watches").hidden=player;
    find(".kt-writer").hidden=player;
    find(".kt-tail").hidden=player;
    host.querySelectorAll("[data-kt]").forEach(e=>e.checked=has(e.dataset.kt));
    const count=book.axes.filter(has).length;
    set("count",count?`${count} of ${book.axes.length} altered`:`${book.axes.length} switches`);
    still(row.player.tea, !player && row.together);
    board(row);
    if (!player) watches(row);
  }
  find("#kt-second").onclick=()=>{mask^=bit("seconds");day=2;render()};
  find("#kt-reset").onclick=()=>{mask=0;day=2;render()};
  find("#kt-player").onclick=()=>{player=true;render()};
  find("#kt-author").onclick=()=>{player=false;render()};
  find("#kt-case").onchange=e=>{
    const i=Number(e.target.value);
    if (i < 0 || i >= cases.length) return;
    mask=cases[i];
    day=has("mist")?5:has("shutter")?6:i>2?7:2;
    render();
  };
  host.querySelectorAll("[data-kt]").forEach(input=>input.onchange=()=>{
    mask^=bit(input.dataset.kt);
    render();
  });
  render();
}
