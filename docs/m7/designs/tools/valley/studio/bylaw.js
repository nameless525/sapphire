/* Read-only Studio. Each change selects one of the shop's recorded histories.
 * Crossing out a name inspects an alternate pairing at the hearing. It cannot
 * retract a statement, appoint a keeper or reopen an enacted law. */
function sapphireAlley(host, book) {
  "use strict";
  const {frontages, witnesses, schedules, keeper, days} = book;
  const $ = selector => host.querySelector(selector);
  const all = selector => Array.from(host.querySelectorAll(selector));
  const letters = "ICW";
  const stop = key => frontages[letters.indexOf(key)];
  const title = name => name[0].toUpperCase() + name.slice(1);
  const badge = {
    I: '<path d="M3 23V9m0 10h26v4M4 14h6v4H4zM13 18v-6h9q7 0 7 6Z"/>',
    C: '<path d="M16 28Q-1 19 3 9q5-8 13 0 8-8 13 0 4 10-13 19Z"/><path d="M8 16h4l3-4 3 8 2-4h4"/>',
    W: '<path d="M4 6h24M4 26h24M8 6v20m16-20v20M6 10h20M6 22h20M2 16q14-10 28 0-14 10-28 0Zm8 0h12"/>'
  };
  const examples = [
    ["IICCWW","The clinic on night four"],
    ["IICWCW","The weavers on night four"],
    ["IICWWC","The clinic waits until last"],
    ["ICCIWW","Oran signs twice at the clinic"],
  ];
  const cases = Object.keys(schedules);
  const shifts = {none:"Neither", four:"Night 4", five:"Night 5", both:"Both nights"};
  const coins = n => n + (n === 1 ? " coin" : " coins");
  const pressed = (button, on) => button.setAttribute("aria-pressed", String(on));
  const start = examples[0][0];
  let order = start, choice = "none", first = -1, omit = witnesses.length;

  host.innerHTML = `
    <div class="intro">
      <div>
        <p class="kicker">Street law &nbsp; / &nbsp; Six evenings on trial</p>
        <h1 id="alley-title">The Alley of Ovens</h1>
        <p class="dek">A baker needs help on two busy nights. Cover the stall for a coin and the baker leaves 20 minutes earlier. Can that keep the shortcut open for the next generation?</p>
      </div>
      <div class="choose">
        <label for="alley-order">Studio delivery schedule</label>
        <select id="alley-order">
          ${examples.map(([key,label])=>`<option value="${key}">${label}</option>`).join("")}
          <option value="" disabled>Custom schedule</option>
        </select>
      </div>
    </div>
    <div class="alley-bar">
      <div class="alley-shifts" role="group" aria-label="Which shifts will you cover at the stall?">
        <span class="kicker">Your shifts</span>
        ${book.choices.map(key=>`<button type="button" data-alley-shift="${key}">${shifts[key]}</button>`).join("")}
      </div>
      <div class="alley-purse">
        <span class="alley-pay" role="status"></span>
        <button type="button" id="alley-reset" aria-label="Reset the schedule, shifts and witness test">Reset</button>
      </div>
    </div>
    <div class="alley-grid">
      <div class="alley-left">
        <figure class="alley-still">
          ${illustration()}
          <figcaption class="alley-caption" role="status" aria-atomic="true"></figcaption>
        </figure>
        <section class="alley-schedule" aria-labelledby="alley-week-title">
          <div class="lineup">
            <h2 id="alley-week-title">Six trial passes</h2>
            <button type="button" id="alley-swap">Swap nights 4 and 5</button>
          </div>
          <p>Each pass lets one pie through the alley. The watch changes 30 minutes after dusk. The second bell sounds at 60 minutes.</p>
          <div class="alley-week" role="group" aria-label="Pick two nights to swap their stops">
            ${Array.from(start,(_,i)=>`<button type="button" data-alley-night="${i+1}"></button>`).join("")}
          </div>
          <p class="alley-pick" role="status"></p>
          <p class="alley-till"></p>
        </section>
      </div>
      <section class="alley-hearing" aria-labelledby="alley-ruling">
        <span class="kicker">Day seven &nbsp; / &nbsp; The keeper’s hearing</span>
        <h2 id="alley-ruling"></h2>
        <p class="alley-reason"></p>
        <h3>Who signed at each stop?</h3>
        <p>Each stop needs a different signer. For a lasting rule, that must still work if any one person withdraws.</p>
        <table class="alley-chart" aria-label="Public signatures by trial night and stop" aria-describedby="alley-how">
          <thead><tr><th scope="col">Stop</th>
            ${witnesses.map((name,i)=>`<th scope="col"><button type="button" aria-label="Test without ${name}" data-alley-omit="${i}">${name}</button></th>`).join("")}
          </tr></thead>
          <tbody>${frontages.map(place=>`<tr><th scope="row">${title(place)}</th>${witnesses.map(()=>"<td></td>").join("")}</tr>`).join("")}</tbody>
        </table>
        <p class="mini" id="alley-how">Numbers show nights. A check pairs a signer with a stop. Select a name to test without that person.</p>
        <div class="alley-test" role="status" aria-atomic="true"></div>
        <div class="alley-ledger">
          <h3>Two suppers at the clinic</h3>
          <p>Jun, the baker’s child, is seven at the hearing. At 28, Jun accepts the job and reads the current rule under a new keeper, Ro. A pie stays hot for 12 minutes on the way.</p>
          <table aria-label="Clinic deliveries and the shop balance after each sale">
            <thead><tr><th scope="col">Courier</th><th scope="col">Net sale</th><th scope="col">Shop balance</th></tr></thead>
            <tbody></tbody>
          </table>
        </div>
      </section>
    </div>
    <div class="notebook alley-notebook">
      <section aria-labelledby="alley-counter">
        <span class="kicker">Studio &nbsp; / &nbsp; All ${cases.length} schedules</span>
        <h2 id="alley-counter">Do two shifts always help?</h2>
        <p>Compare working both nights with taking both off. Mira and Tavi trade nights. Everyone signs just as often, but where they sign can change Jun’s route.</p>
        <div class="alley-tally"></div>
        <p class="mini">Each schedule visits every stop twice and counts once. The study makes no prediction about the odds in play.</p>
        <details class="alley-hint">
          <summary>How the baker decides when to ask for help</summary>
          <p>On night four, look at the first three signatures and tonight’s order. If Oran signed twice at the same stop, even a change of shift comes too late.</p>
          <p>Otherwise, work tonight if Mira signed at tonight’s stop, or if Mira’s stop and tonight’s are the same two that Oran visited. The earlier trip lets Tavi sign where another witness is needed. Keep night five free.</p>
          <p class="alley-advice"></p>
        </details>
      </section>
      <section class="alley-quiz" aria-labelledby="alley-dusk">
        <span class="kicker">Before night four &nbsp; / &nbsp; <span class="alley-progress"></span></span>
        <h2 id="alley-dusk">Will you take the shift?</h2>
        <p>Try to leave the shop with the most coins after Jun’s delivery. You have night five off. Tonight Mira signs if you stay free and Tavi signs if you work.</p>
        <p class="alley-question" role="status"></p>
        <div class="alley-answers" role="group" aria-label="Your decision before night four">
          <button type="button" data-alley-pick="four">Work tonight</button>
          <button type="button" data-alley-pick="none">Keep it free</button>
          <button type="button" id="alley-next">Next trial →</button>
        </div>
        <p class="alley-answer" role="status"></p>
        <div class="alley-endings" hidden>
          <table aria-label="Possible final shop balances after the last two orders">
            <thead><tr><th scope="col">Nights 5 and 6</th><th scope="col">Work</th><th scope="col">Stay free</th></tr></thead>
            <tbody></tbody>
          </table>
          <p class="mini">Select a balance to replay that schedule above.</p>
        </div>
      </section>
    </div>
    <p class="alley-foot mini">Offline Studio replay &nbsp; · &nbsp; ${cases.length * book.choices.length} shop histories &nbsp; · &nbsp; The years between deliveries are held fixed.</p>`;

  const shiftButtons = all("[data-alley-shift]");
  const nights = all("[data-alley-night]");
  const signers = all("[data-alley-omit]");
  const cells = all(".alley-chart td");
  const blocked = run => run.block.map(i=>frontages[i]).join(" and the ");

  function resetState() {
    $("#alley-reset").disabled = order===start && choice==="none" && first===-1 && omit===witnesses.length;
  }

  function pairing(run) {
    const match = run.match[omit];
    signers.forEach((button,i)=>pressed(button,i===omit));
    cells.forEach((cell,index)=>{
      const i = Math.floor(index / witnesses.length), j = index % witnesses.length;
      const dates = run.w.flatMap((w,n)=>w===j && stop(order[n])===frontages[i] ? [n+1] : []);
      const paired = match && match[i]===j;
      cell.className = j===omit ? "alley-away" : paired ? "alley-paired" : dates.length ? "alley-signed" : "";
      cell.textContent = dates.length ? dates.join(", ") : "–";
      cell.setAttribute("aria-label", (dates.length ? (dates.length>1?"Nights ":"Night ")+dates.join(" and ") : "No signature")+
        (j===omit?", set aside":paired?", paired":""));
    });
    const missing = witnesses[omit];
    const group = run.w.filter((w,n)=>run.block.includes(letters.indexOf(order[n])));
    const names = Array.from(new Set(group));
    const check = $(".alley-test");
    check.classList.toggle("alley-fail", !match);
    if (!missing) {
      check.textContent = names.length ? `The three stops can each name a signer. Try without ${witnesses[names[0]]}.` :
        "All four tests pass. Any three of the four signers can cover the street.";
      return;
    }
    const result = match ? "each stop still has its own signer." :
      !names.includes(omit) ? "the stops can’t find three different signers." :
      names.length===1 ? `no one can speak for the ${blocked(run)}.` :
      `the ${blocked(run)} both need ${witnesses[names.find(i=>i!==omit)]}.`;
    check.textContent = `Without ${missing}, ${result} Select ${missing} again to restore the signatures.`;
  }

  function schedule(run) {
    nights.forEach((button,i)=>{
      const key = order[i], time = run.minutes[i], name = witnesses[run.w[i]];
      button.setAttribute("aria-label", `Night ${i+1}. ${title(stop(key))}. At the gate ${time} minutes after dusk. ${name} signs.`);
      button.innerHTML = `<span>Night ${i+1}</span>
        <svg viewBox="0 0 32 32" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="2.3" aria-hidden="true">${badge[key]}</svg>
        <b>${title(stop(key))}</b><span>+${time} min</span><strong>${name}</strong>`;
    });
    $("#alley-swap").disabled = order[3]===order[4];
    pickNight();
    $(".alley-till").innerHTML = `<span>4 coins to start &nbsp; + 36 from pies &nbsp; − ${run.earned} in wages</span><strong>${coins(run.before)} left</strong>`;
  }

  function pickNight() {
    nights.forEach((button,i)=>pressed(button, first===i));
    $(".alley-pick").textContent = first===-1 ?
      "In Studio, pick two nights to trade stops. Cards show gate times after dusk and who signed." :
      `Night ${first+1} selected. Pick another night to swap stops, or the same night to cancel.`;
  }

  function replay() {
    const run = schedules[order].runs[choice], hot = run.jun==="lane";
    $("#alley-order").value = examples.some(([key])=>key===order) ? order : "";
    shiftButtons.forEach(button=>pressed(button,button.dataset.alleyShift===choice));
    $(".alley-pay").innerHTML = `<strong>${coins(run.earned)}</strong> earned &nbsp; · &nbsp; <strong>${run.free}</strong> evening${run.free===1?"":"s"} free`;
    resetState();
    const scene = $(".alley-still svg");
    scene.setAttribute("data-route", run.jun);
    scene.setAttribute("aria-label", hot ? "Jun carries a fresh pie towards the open alley gate." :
      "Jun turns away from the barred alley with the clinic’s pie.");
    $(".alley-caption").innerHTML = `<div>
      <span class="caps">21 years later &nbsp; / &nbsp; The clinic</span>
      <strong>Jun takes the ${hot?"alley":"toll road"}</strong></div>
      <p>${hot?"The pie arrives hot in 5 minutes. The clinic pays 6 coins.":"The pie arrives cold in 21 minutes. The clinic pays 3 coins and the toll costs 1."}</p>`;
    $("#alley-ruling").textContent = keeper + (run.standing ? " signs a lasting rule" : " grants just "+days+" days");
    const places = blocked(run);
    const issue = run.block.length===1 ?
      `The ${places} ${places==="weavers"?"have":"has"} only ${run.seen} signer. A lasting rule needs ${run.need} there.` :
      `The ${places} share only ${run.seen} signers. They need ${run.need} between them for lasting access.`;
    const limit = `To let the neighbors sleep, ${keeper} allows one parcel before the second bell. `;
    $(".alley-reason").textContent = limit + (run.standing ?
      "The witnesses cover every stop even if one leaves, so access lasts beyond the season." : issue);
    const meal = route => route==="lane" ? "Hot · +6" : "Cold · +2";
    $(".alley-ledger tbody").innerHTML = `<tr><th scope="row">Baker · Day 7</th><td>${meal(run.next)}</td><td>${coins(run.day7)}</td></tr>
      <tr><th scope="row">Jun · 21 years on</th><td>${meal(run.jun)}</td><td>${coins(run.cash)}</td></tr>`;
    schedule(run);
    pairing(run);
  }

  function swap(a,b) {
    first = -1;
    if (order[a]===order[b]) {
      pickNight();
      if (a!==b) $(".alley-pick").textContent = `Both pies go to the ${stop(order[a])}. Pick two different stops to change the schedule.`;
      resetState();
      return;
    }
    const list = Array.from(order);
    [list[a],list[b]] = [list[b],list[a]];
    order = list.join("");
    replay();
    const alley = schedules[order].runs[choice].jun==="lane";
    $(".alley-pick").textContent = `Nights ${a+1} and ${b+1} swapped. Jun takes the ${alley?"alley":"toll road"}. Pick any two nights to try another schedule.`;
  }
  nights.forEach((button,i)=>button.onclick=()=>{
    if (first!==-1) swap(first,i);
    else {
      first = i;
      pickNight();
      resetState();
    }
  });
  signers.forEach((button,i)=>button.onclick=()=>{
    omit = omit===i ? witnesses.length : i;
    pairing(schedules[order].runs[choice]);
    resetState();
  });
  shiftButtons.forEach(button=>button.onclick=()=>{
    choice = button.dataset.alleyShift;
    first = -1;
    replay();
  });
  $("#alley-swap").onclick=()=>swap(3,4);
  $("#alley-order").onchange=event=>{
    if (!schedules[event.target.value]) return;
    order = event.target.value;
    first = -1;
    replay();
  };
  function loadWeek(key,shift) {
    order = key;
    choice = shift;
    omit = witnesses.length;
    first = -1;
    replay();
  }
  $("#alley-reset").onclick=()=>loadWeek(start,"none");

  // Count the recorded routes. No votes, repairs or future events are inferred.
  const counts = [0,0,0];
  for (const key of cases) {
    const {none,both} = schedules[key].runs;
    counts[none.jun===both.jun ? 2 : both.jun==="lane" ? 0 : 1]++;
  }
  $(".alley-tally").innerHTML = ["Jun gains the alley", "Jun loses the alley", "Jun takes the same route"].map((text,i)=>
    `<div><strong>${counts[i]}</strong><span>${text}</span></div>`).join("");
  const advice = cases.map(key=>schedules[key].runs[schedules[key].ask]);
  $(".alley-advice").textContent = `Following the baker’s request costs ${advice.filter(run=>run.earned).length} shifts across these ${cases.length} schedules. Jun gets the alley in ${advice.filter(run=>run.jun==="lane").length} of them.`;

  // Group histories by exactly what the baker can know before night four.
  // The public signatures for nights two and three can arrive in either order.
  const questions = new Map();
  for (const key of cases) {
    const prefix = key[0]+[key[1],key[2]].sort().join("")+key[3];
    if (!questions.has(prefix)) questions.set(prefix,[]);
    questions.get(prefix).push(key);
  }
  const prompts = Array.from(questions.keys());
  let trial = 0;
  const answers = all("[data-alley-pick]");
  function ask() {
    const prefix = prompts[trial];
    $(".alley-progress").textContent = `Trial ${trial+1} of ${prompts.length}`;
    const locations = prefix[1]===prefix[2] ? "twice at the "+stop(prefix[1]) :
      `at the ${stop(prefix[1])} and the ${stop(prefix[2])}`;
    $(".alley-question").innerHTML = `${witnesses[0]} signed at the ${stop(prefix[0])}. ${witnesses[1]} signed ${locations}. <strong>Tonight’s pie goes to the ${stop(prefix[3])}.</strong>`;
    answers.forEach(button=>pressed(button,false));
    $(".alley-answer").textContent = "";
    $(".alley-endings").hidden = true;
  }
  answers.forEach(button=>button.onclick=()=>{
    const prefix = prompts[trial], options = questions.get(prefix);
    const chosen = button.dataset.alleyPick, best = schedules[options[0]].ask;
    answers.forEach(b=>pressed(b,b===button));
    const result = best==="four" ? "Taking the shift costs the shop one coin and brings in four more on Jun’s delivery." :
      schedules[options[0]].runs.none.standing ? "The shortcut already lasts. The baker can save the wage." :
      "Neither choice keeps the shortcut. The baker can save the wage.";
    $(".alley-answer").innerHTML = `<strong>${chosen===best?"Best for the shop.":"The other choice leaves more coins."}</strong> ${result}`;

    // Show one checked replay per ending. Swapping Oran’s two earlier visits
    // leaves the same public filings and exactly the same balances.
    const endings = options.filter(key=>key.startsWith(prefix));
    $(".alley-endings tbody").innerHTML = endings.map((key,i)=>{
      const tail = title(stop(key[4])) + " → " + title(stop(key[5]));
      return `<tr><th scope="row">${tail}</th>${["four","none"].map(shift=>{
        const run = schedules[key].runs[shift];
        const label = `Replay ${tail}, ${shift==="four"?"work":"stay free"}, ${coins(run.cash)} in the shop`;
        return `<td><button type="button" data-alley-replay="${i}" value="${shift}" aria-label="${label}">${coins(run.cash)}</button></td>`;
      }).join("")}</tr>`;
    }).join("");
    all("[data-alley-replay]").forEach(link=>link.onclick=()=>{
      loadWeek(endings[Number(link.dataset.alleyReplay)],link.value);
      $(".alley-shifts [aria-pressed=true]").focus();
    });
    $(".alley-endings").hidden = false;
  });
  $("#alley-next").onclick=()=>{
    trial = (trial+1)%prompts.length;
    ask();
  };
  ask();
  replay();

  // A cutaway of the bakery and the gate, seen from the toll road. Jun is
  // just leaving in both views. The sketch shows the route for this order.
  function illustration() {
    const repeat = (n, draw) => Array.from({length:n},(_,i)=>draw(i)).join("");
    const stone = i => {
      const point = (angle,r) => {
        const t = Math.PI * angle / 15;
        return [Math.round(406-r*Math.cos(t)),Math.round(145-r*Math.sin(t))].join(" ");
      };
      const radius = i===7 ? 142 : 131;
      return `<path d="M${point(i,113)}L${point(i,radius)} ${point(i+1,radius)} ${point(i+1,113)}Z"
        fill="${["#c78b6c","#d99c77","#dcaa7f","#eebe8d","#e4ab80"][i%5]}"/>`;
    };
    return `<svg viewBox="0 0 820 320" role="img" xmlns="http://www.w3.org/2000/svg">
      <defs>
        <linearGradient id="alley-sky" x2="0" y2="1">
          <stop stop-color="#637fa0"/><stop offset=".44" stop-color="#f3ab85"/><stop offset=".8" stop-color="#ffe8a8"/>
        </linearGradient>
        <linearGradient id="alley-path" x2="0" y2="1">
          <stop stop-color="#c38f78"/><stop offset="1" stop-color="#644e53"/>
        </linearGradient>
        <linearGradient id="alley-sunset" x2="0" y2="1">
          <stop stop-color="#ffdb88"/><stop offset="1" stop-color="#efa66c" stop-opacity="0"/>
        </linearGradient>
        <radialGradient id="alley-fire" cy="1" r=".85">
          <stop stop-color="#ffdc76"/><stop offset=".36" stop-color="#df5b27"/><stop offset="1" stop-color="#4b2728"/>
        </radialGradient>
        <radialGradient id="alley-glow">
          <stop stop-color="#ffb94c" stop-opacity=".89"/><stop offset="1" stop-color="#ffa732" stop-opacity="0"/>
        </radialGradient>
        <g id="alley-pie">
          <path fill="#7e3928" d="m-31-4 8 16q23 7 46-1l8-15Z"/>
          <path fill="#ae542c" d="m-25 0 5 9q16 4 40-1l5-8Z"/>
          <path fill="#eb903b" d="M-30-5Q-23-19-6-18Q17-22 30-5Q0 4-30-5"/>
          <path fill="#ffc56a" d="M-27-8Q-18-21 6-18L21-13Q-9-15-27-8"/>
          <path stroke="#91351e" stroke-width="2.5" stroke-linecap="round" d="m-13-9 3-4m8 5 2-6m9 1 3 4"/>
          <path stroke="#ffbf59" stroke-width="5" stroke-linecap="round" fill="none" d="M-30-5q30 8 60 0"/>
          <path stroke="#9e4926" stroke-width="2" stroke-dasharray="2 4" fill="none" d="M-29-5q29 8 58 0"/>
        </g>
        <g id="alley-lamp">
          <circle r="54" fill="url(#alley-glow)"/>
          <path fill="#203535" d="M-15-15-2-26h4l13 11v4h-2L9 12l-9 9-9-9-4-23h-2Z"/>
          <path fill="#ffb54e" d="M-10-11h20L6 9H-7Z"/>
          <path fill="#fff5ad" d="M-5-11H5L3 8h-7Z"/>
          <path fill="#dfa556" d="M-11-18-3-25-7-18Z"/>
        </g>
        <g id="alley-leaves">
          <path fill="#20473e" d="M0 0q-27-10-37-46 18 3 28 19-3-31 9-39 12 14 10 33 9-16 26-22Q33-19 0 0"/>
          <path fill="#699361" d="M0 0q-13-32-50-24Q-28-3 0 0m0 0Q6-33 45-34 32-6 0 0"/>
          <path fill="#367051" d="M0 0q-26-26-18-51Q6-36 0 0m0 0q18-25 47-15Q24 1 0 0"/>
          <path fill="#94ac6e" d="M0 0q-4-28 16-38Q18-19 0 0m-1 0q-11-17-26-13Q-16-1-1 0"/>
        </g>
        <g id="alley-window">
          <path fill="#233333" d="M-29 0v-58a29 29 0 1 1 58 0V0Z"/>
          <path fill="#ffaf58" d="M-23-6v-52a23 23 0 1 1 46 0v52Z"/>
          <path fill="#ffe199" d="M-19-6v-52q2-18 18-18L8-30 22-7Z"/>
          <path d="M-25-51h50M0-81V0M-25-26h50m-43-40 18 15 18-15" fill="none" stroke="#623937" stroke-width="4"/>
        </g>
        <g id="alley-gate">
          ${repeat(8,i=>`<path transform="translate(${i*14} 0)" d="M-2 0v-106l-3 1 5-12 5 12-3-1V0Z"/>`)}
          <path d="M-9-100h117v7H-9zm0 83h117v7H-9ZM99-114h7V0h-7z"/>
          <path d="M-5-95 47-56l56-39m-108 80L47-56l56 41" fill="none" stroke="#243535" stroke-width="4"/>
          <circle cx="47" cy="-56" r="9" stroke="#c47e46" stroke-width="2"/>
          <path fill="#efb366" d="m47-61 4 5-4 5-4-5Z"/>
        </g>
        <g id="alley-jun">
          <ellipse cx="1" cy="1" rx="49" ry="7" fill="#29252c" opacity=".6"/>
          <path fill="#193538" d="m-18-69 37-2 4 24 22 35-14 7L4-40l-12-4Z"/>
          <path fill="#21484c" d="m-24-70 33 6-15 25-17 34-17-1 10-43Z"/>
          <path fill="#4b6a68" d="m-25-50 17-8-13 13-13 31Z"/>
          <path fill="#322833" d="m-40-12 18 1-2 12h-34q-3-5 8-7Zm69 4 13-10 6 6L38 1H22q-4-4 7-9Z"/>
          <path d="m-56-4 9-3m72 4 7-3" stroke="#bc764b" stroke-width="2"/>
          <path fill="#9e4526" d="M-10-129Q20-130 23-94L35-54Q2-46-34-62l8-50Z"/>
          <path fill="#e88838" d="M-13-130Q14-132 15-91l12 36q-35 4-61-7l9-51Z"/>
          <path fill="#f6b74f" d="m-18-126 10-3-6 45 4 31-24-9 9-52Z"/>
          <path fill="#efdaaf" d="m-26-120 9-7-6 28 41 5v4l-38 1 4 35-20-7Z"/>
          <path fill="#814332" d="M-13-147 2-148l2 23-15 6-7-8Z"/>
          <path fill="#312834" d="M-28-151q-5-25 19-24 19 1 21 21 0 13-13 19l-16-21Z"/>
          <circle cx="13" cy="-170" r="11" fill="#322732"/>
          <path fill="#de8150" d="M-24-166q-3 10-8 16l5 2q2 18 12 15l12-7q8-4 4-11l-6 1q-13-4-19-16Z"/>
          <path fill="#ffb770" d="M-24-165q-3 10-8 15l5 2q1 11 5 13l6-4-4-12Z"/>
          <path fill="none" stroke="#302837" stroke-linecap="round" stroke-width="2" d="m-25-155 3-1m-3 13 4-1"/>
          <circle cx="-23" cy="-152" r="1.4" fill="#422730"/>
          <circle cx="-3" cy="-143" r="2.3" fill="#ffd271"/>
          <path fill="#418575" d="M-29-164Q-15-191 9-169l-7 11Q-12-168-29-164Z"/>
          <path fill="#80bda1" d="M-30-164q10-8 23-5l9 10q-11-6-32-5Z"/>
          <path fill="#c4462e" d="m-19-131 24-6 6 12-24 8Zm23-1q16 10 43 1-7 4-8 10l9 3q-25 6-44-14Z"/>
          <path fill="#ff8150" d="m-20-131 26-7-21 14Z"/>
          <path fill="#39313a" d="M-82-107h67l-6 6h-54Z"/>
          <use href="#alley-pie" transform="translate(-49 -116) scale(.81)"/>
          <path stroke="#ffebc7" stroke-width="2.5" stroke-linecap="round" fill="none" d="M-53-138q-7-7-1-12t-3-11m14 23q-5-5-2-9"/>
          <path fill="#f3a265" d="m-27-95-13 9-18-10q-7-6 2-6l14 1 9 4Z"/>
          <path fill="#ac4829" d="M-4-118q17 0 16 15L-4-83l-34-2-3-14 24-3Z"/>
          <path fill="#e77c34" d="M-5-120q14-1 12 13l-12 17-34-2-1-9 23-3Z"/>
          <path fill="#fff0c0" d="m-43-102 9-1 3 19-8 1Z"/>
        </g>
      </defs>

      <!-- Dusk over the clinic and the far side of the hill. -->
      <path fill="#86584e" d="M0 0h820v320H0Z"/>
      <path fill="url(#alley-sky)" d="M282 15h250v210H282Z"/>
      <circle cx="377" cy="105" r="32" fill="#fff2b6"/>
      <path fill="#ffe5bd" d="M304 83h109l-45-3-4-6-10 4-13-4-8 6Zm110 14h89l-10-8-18 4-12-3Zm-80 17h49l-29-3Z"/>
      <path fill="#ad7978" d="M286 118l26-24 26 21 6-4 37 21 34-20 10 6 37-25 67 29v94H285Z"/>
      <path fill="#756376" d="m288 147 53-22 24 10 41-8 22 7 62-25 43 12v97H288Z"/>
      <path fill="#485963" d="M284 134q46-5 102 20l79-28h62v94H283Z"/>
      <path fill="#f2b673" d="M373 167v-22h21v30m9 16v-46h30v-27h14v21h9v44Z"/>
      <path fill="#fff3bc" d="M409 183v-34h10v33m16-65v31h6v-31Z"/>
      <path fill="#a34c38" d="m368 145 16-9 15 9Zm28 3 21-16 18 16Zm33-29 11-26 10 26Z"/>
      <path stroke="#694046" stroke-width="2.8" d="M380 151v6m7-6v5m30-3v7m8-7v7m14-37v8"/>
      <path stroke="#433144" stroke-width="1.5" d="M440 97v-9"/>
      <path fill="#ffdeb0" d="M440 88h11l-4 3 3 2h-10Z"/>
      <path fill="#274b47" d="M349 186q-5-56 4-74 8 23 6 71-4-36 8-55 9 15 2 56Zm106-1q-2-67 7-79 7 14 4 77Z"/>
      <path fill="#926156" d="M292 122h42v71l-42 28Zm225 1h-46v68l46 27Z"/>
      <path fill="#ea9b66" d="M334 122l13 11v53l-13 7Zm137 1-12 14v48l12 7Z"/>
      <path fill="#343746" d="M288 120h50l17 20-23-10-47 1Zm235-10h-39l-30 31 19-13h45Z"/>
      <path fill="#fcce80" d="M314 141h9v12h-9zm0 25h9v11h-9zm168-32h8v14h-8zm0 28h8v11h-8Z"/>
      <path fill="#4d6056" d="M333 198q5-20 15-24 0-12 17-10 9-7 18 7l20-3 2 21Zm147-14q-4-22-21-16-16-16-23 10l-21 1 28 30Z"/>
      <path stroke="#2d343b" fill="none" stroke-width="1.8" stroke-linecap="round" d="M409 77q3 0 6 3 1-4 5-5m-27-7q3-1 5 2 3-5 7-4"/>

      <!-- Passage, steps and hand-set stone. -->
      <path fill="url(#alley-path)" d="M376 181h66l108 49 270 27v63H0v-60l272-32Z"/>
      <path fill="#eeb77e" d="M374 181h68l65 39-197-7Z"/>
      <path stroke="#9b6153" stroke-width="4" d="M368 185h81m-94 6h104m-118 8h134m-152 11h168"/>
      <path fill="#985f51" fill-rule="evenodd" d="M190 0h414v236H190Zm103 230V145a113 113 0 0 1 226 0v85Z"/>
      <path fill="#4b3a40" d="M303 229v-84q0-93 103-113-118 7-118 113v84Zm207-1v-83q0-93-104-113 118 7 118 113v83Z"/>
      <path fill="#b8765e" d="M247 73h37v16h-37Zm-1-41h50v17h-50Zm13-19h65v15h-65Zm280 57h55v17h-55Zm-14-38h42v14h-42Z"/>
      <g stroke="#865447" stroke-width="2">${repeat(15,stone)}</g>
      <path fill="#6e4a48" d="M260 146h33v91h-33Zm259 0h33v91h-33Z"/>
      ${repeat(4,i=>`<path fill="${i%2?"#cf8f70":"#dda579"}" d="M271 ${145+21*i}h22v19h-22Zm248 0h22v19h-22Z"/>`)}
      <path fill="#f0b981" d="M262 137h36v10h-36Zm252 0h36v10h-36Z"/>
      <path fill="#69433e" d="M264 146h32v4h-32zm252 0h32v4h-32Z"/>
      <path fill="#a3715f" d="M258 215h42v23h-42zm253 0h42v23h-42Z"/>
      <path fill="#ebaa79" d="M258 215h42v6h-42zm253 0h42v6h-42Z"/>
      <path fill="#554951" d="M127 226h173l55 94H0v-62Zm383 0h131l179 41v53H547Z"/>
      <path fill="#8a665e" d="M164 245h139l15 20H166Zm421-12h83l68 33h-98Z"/>
      <path class="alley-lane" fill="url(#alley-sunset)" d="M350 209h125l72 103H237Z"/>
      <path fill="none" stroke="#48363c" stroke-width="2.6" opacity=".7" d="M318 230h148m-197 14 68 2m23-1h220m-350 22 146-2m21 0 88 2m-334 34 110-3m31 0 308 1m44-17 119 3M334 229l-38 69m114-68-4 34m-33 0-3 35m97-68 11 14m111 18 54 35"/>
      <path fill="none" stroke="#f0b586" stroke-width="3" opacity=".65" d="M317 234h52m23-11h29m-59 26h65m-133 3h16m22 18h39m41 0h49m-58 34h46m-164-1h47m285-15h63m-18-18h24"/>
      <g class="alley-road" fill="#29393c">
        <use href="#alley-gate" transform="translate(300 231)"/>
        <use href="#alley-gate" transform="translate(512 231) scale(-1 1)"/>
        <path fill="#f0b45f" d="M394 168h24v14h-24Z"/>
        <circle cx="406" cy="175" r="3" fill="#543738"/>
      </g>
      <g class="alley-lane" fill="#29393c">
        <use href="#alley-gate" transform="translate(299 231) skewY(-26) scale(.32 1)"/>
        <use href="#alley-gate" transform="translate(513 231) skewY(26) scale(-.32 1)"/>
      </g>

      <!-- The bakery, its hanging sign and a still-hot oven. -->
      <path fill="#613b35" d="M0 0h253v242L0 284Z"/>
      <path fill="#b76a43" d="M0 0h212v243L0 275Z"/>
      <path fill="#d58b54" d="M0 12h179v76L0 100Z"/>
      <path fill="#94583d" d="M0 57h41v19H0Zm46-27h53v20H46Zm74 28h59v18h-59Zm39 34h37v21h-37zm15 47h30v20h-30Z"/>
      <path fill="#302d30" d="M198 0h21v256h-21ZM0 0h253v16H0Zm99 14h26l77 71v25Z"/>
      <path fill="#683c2f" d="M201 0h5v258h-5Z"/>
      <path fill="#724036" d="M-22 239v-65a93 93 0 1 1 186 0v65Z"/>
      <path stroke="#ce7646" stroke-width="19" stroke-dasharray="29 3" fill="none" d="M-9 221v-46a80 80 0 0 1 160 0v50"/>
      <path fill="#3b2428" d="M0 221v-44a70 70 0 0 1 140 0v44Z"/>
      <path fill="url(#alley-fire)" d="M7 217v-37a62 62 0 0 1 124 0v37Z"/>
      <path fill="#feb238" d="M29 211q-16-12-10-40 7 22 15 17-5-29 28-48-11 24 11 41 13-14 11-30 23 19 15 41 13-7 13-18 9 17-7 37Z"/>
      <path fill="#fff193" d="M51 211q-21-10-5-39 0 13 13 18 4-15 1-24 23 11 16 26 12-3 15-16 13 29-8 35Z"/>
      <path fill="#6c362a" d="m1 206 93 4 25-6 10 9-19 7H-1Z"/>
      <path stroke="#ffad46" stroke-width="3" d="m3 213 48 3m-2-8 51 6"/>
      <path fill="#e59654" d="M0 217h178l-6 9L0 237Z"/>
      <path fill="#482f2b" d="M0 232l173-9v14L0 248Z"/>
      <path fill="#743c2e" stroke="#332e2a" stroke-width="4" d="M195 236 178 138q-16-4-15-20 0-14 12-16 15 0 16 14 5 15-7 21l19 98Z"/>
      <path stroke="#2c2c2c" stroke-width="5" fill="none" d="M190 29h94q22-4 10-17t-17 11m-90 35 65-29m-30 3v23m52-23v23"/>
      <path fill="#203a36" stroke="#492c25" stroke-width="4" d="M197 55q49-26 97 0l-5 36q-42 28-87 0Z"/>
      <path stroke="#e9b96d" stroke-width="2" fill="none" d="M204 59q42-22 83 0l-4 28q-35 23-75 0Z"/>
      <use href="#alley-pie" transform="translate(245 78) scale(.84)"/>
      <path stroke="#ffd481" stroke-linecap="round" stroke-width="2" fill="none" d="M241 61q-5-4 0-8m8 8q5-4 0-8"/>
      <use href="#alley-leaves" transform="translate(76 1) rotate(170) scale(1.3)"/>
      <use href="#alley-leaves" transform="translate(13 -7) rotate(205) scale(1.8)"/>
      <use href="#alley-leaves" transform="translate(126 -9) rotate(165) scale(.9)"/>
      <path fill="#5b352c" d="M0 255h189l42 27v38H0Z"/>
      <path fill="#b86942" d="M0 250h187l45 31H0Z"/>
      <path stroke="#e49452" d="M0 281h228M86 255l23 21m38-18 13 11" stroke-width="3"/>
      <path fill="#33282a" d="M0 292h232v8H0Z"/>
      <ellipse cx="118" cy="270" rx="107" ry="9" fill="#753a2d"/>
      <use href="#alley-pie" transform="translate(121 244) scale(1.19)"/>
      <use href="#alley-pie" transform="translate(172 257) scale(1.24)"/>
      <use href="#alley-pie" transform="translate(51 254) scale(1.4)"/>

      <!-- A lantern in the weavers’ window and the turn to the toll road. -->
      <path fill="#2c4344" d="M556 0h264v282l-264-51Z"/>
      <path fill="#547674" d="M585 0h235v269l-235-42Z"/>
      <path fill="#739388" d="M583 18h237v116L583 96Z"/>
      <path fill="#223638" d="M578 0h14v237h-14ZM731 0h15v258h-15Zm-181 0h270v23H550Zm0 37 270 5v10L550 43Zm44 38 48-62h-19l-32 42Z"/>
      <path fill="#a16344" d="m561 27 259 6v8l-259-6Zm22 28h4v164h-4Z"/>
      <path fill="#344a45" d="m617 74 20 3v75l-20-5Zm76 9 30-2v81l-30 4Z"/>
      <path stroke="#a7b09b" stroke-width="3" d="${repeat(6,i=>`M622 ${89+i*9}l11 2m66 8 17-2`)}"/>
      <use href="#alley-window" transform="translate(665 155) scale(1.1)"/>
      <use href="#alley-window" transform="translate(799 174) scale(1.25)"/>
      <path stroke="#253837" stroke-width="8" d="m610 149 210 31"/>
      <path stroke="#b97d57" stroke-width="5" d="m609 145 211 31"/>
      <path fill="#bc653a" d="m690 141 37 6-7 12-25-4Z"/>
      <use href="#alley-leaves" transform="translate(709 142) scale(.55)"/>
      <path fill="#f3a355" d="M694 126q-8-10 2-7 2-10 7-3 7-2 4 5 8 4 0 8Zm14-7q-9-5-5-9 4-3 8-2 4-8 8 2 8-2 3 6l-5 6Z"/>
      <path fill="#dc573e" d="M717 132q-11-5-3-10-1-7 7-4 6-6 7 5 5 6-2 8Z"/>
      <path fill="none" stroke="#292d32" stroke-width="6" stroke-linecap="round" d="M655 145q-28-5-23 17t-9 20"/>
      <path fill="#262c31" d="M676 146q-17 6-34-2 1-27 18-31l-4-19 10 7 11-1 7-8v21l-9 7Z"/>
      <path fill="#d6c492" d="m661 109 5 1-2 3Zm15 1 5-2-3 4Z"/>
      <path fill="#fbebbf" d="m668 121 7-3-3 20Z"/>
      <path fill="#3c302c" d="M767 123h13v167h-13Z"/>
      <path fill="#6d4231" d="M715 174h70l28 16-28 16h-70l6-17Z"/>
      <path fill="#aa6a45" d="M715 168h70l28 16-28 16h-70l6-17Z"/>
      <circle cx="745" cy="184" r="11" fill="#704630" stroke="#ffc96b" stroke-width="3"/>
      <path fill="#ffcf73" d="m745 177 5 7-5 7-5-7Z"/>
      <path d="M767 184h24m-11-7 11 7-11 7" fill="none" stroke="#ffdda1" stroke-width="3"/>
      <path fill="#2d3531" d="M634 239q59-20 129 6l57 14v61H701Z"/>
      <path fill="#c37049" d="m635 215 74 6-16 53-41-2Z"/>
      <path fill="#7f4339" d="m674 224 34-4-15 54h-28Z"/>
      <use href="#alley-leaves" transform="translate(675 220)"/>
      <path fill="#de9263" d="m631 208 82 5-3 15-79-6Z"/>
      <use href="#alley-leaves" transform="translate(792 314) scale(1.8)"/>
      <use href="#alley-leaves" transform="translate(731 321) scale(1.35)"/>
      <use href="#alley-leaves" transform="translate(799 331) scale(1.15)"/>
      <path stroke="#2e3437" stroke-width="3" fill="none" d="M249 1q137 107 353-1M549 33v46m-264 16v23"/>
      ${[[316,36],[352,47],[390,51],[430,50],[471,46],[512,34]].map(([x,y])=>
        `<use href="#alley-lamp" transform="translate(${x} ${y+6}) scale(.34)"/>`).join("")}
      <use href="#alley-lamp" transform="translate(550 94) scale(1.25)"/>
      <use href="#alley-lamp" transform="translate(284 130) scale(.72)"/>
      <use class="alley-lane" href="#alley-jun" transform="translate(500 280)"/>
      <use class="alley-road" href="#alley-jun" transform="translate(550 280) scale(-1 1)"/>
    </svg>`;
  }
}
