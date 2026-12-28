// The desk gets only the local receipts. Studio attaches a checked outcome
// and a witness for each unsafe offer. No selected gate policy can alter them.
window.openLoanDesk = (node, stories, picture, showMorning) => {
  "use strict";
  const f = new Intl.NumberFormat("en-US").format;
  const tools = {1:"shuttle", 2:"lap", 4:"awl"};
  const names = ["Shuttle", "Traveler", "Lap", "Awl"];
  const pairs = {1:[2,4], 2:[1,4], 4:[1,2]};
  const icon = n => picture(n===1 ? 0 : n===2 ? 2 : 3);
  const buttons = (key, choices) => choices.map(([value, label]) =>
    `<button type="button" data-${key}="${value}" aria-pressed="false">${label}</button>`).join("");
  const bags = [4,2,1].map(bit=> {
    const [left,right] = pairs[bit];
    return [bit, `<span>${icon(left)}${icon(right)}</span>${names[left===1 ? 0 : 2]} &amp; ${tools[right]}`];
  });
  node.innerHTML = `
    <div>
      <p class="eyebrow">Your shift &nbsp; / &nbsp; Loan counter</p>
      <h2 id="g-desk-title">What would you lend?</h2>
      <p>Keep all three crafts open. Each workshop needs its own tool. If a delivery misses setup, your visitor must have that tool in their bag. This time you can offer any of three bags.</p>
      <div class="g-options">
        <b>How many messages can go missing?</b>
        <div class="g-shortcuts" role="group" aria-label="Maximum messages lost">
          ${buttons("lost", [[0,"None"], [1,"One"], [2,"Two"]])}
        </div>
      </div>
      <div class="g-options">
        <b>Try the last tick before a decision</b>
        <div class="g-shortcuts" role="group" aria-label="What reaches the counter">
          ${buttons("stage", [["before","Now"], ["arrival","One tick · new mail"],
                             ["quiet","One tick · silence"], ["later","Allow more delay"]])}
        </div>
      </div>
      <p id="desk-terms" class="g-caption"></p>
      <details id="desk-machine">
        <summary>Can two lamps remember enough?</summary>
        <div id="desk-rule"></div>
        <div id="desk-light" aria-live="polite" aria-atomic="true"></div>
        <a class="desk-proof" href="tools/afternoon/channels.md">Why a fourth name buys no time</a>
      </details>
    </div>
    <div>
      <div class="g-head"><b id="desk-time"></b><span>Arrival ticks</span></div>
      <div id="desk-mail"></div>
      <div id="desk-bags" role="group" aria-label="Your recommendation">
        ${buttons("omit", bags)}
        <button type="button" data-omit="0" aria-pressed="false">No safe bag</button>
      </div>
      <div id="desk-verdict" aria-live="polite" aria-atomic="true"></div>
      <button class="text-button" id="desk-see" type="button" hidden>See that crossing ↑</button>
      <a class="desk-proof" href="tools/afternoon/lost.md">How to check all three bags</a>
    </div>`;

  const $ = id => node.querySelector("#desk-" + id);
  let count, stage, witness;
  function mark(key, value) {
    node.querySelectorAll(`[data-${key}]`).forEach(b =>
      b.setAttribute("aria-pressed", String(b.dataset[key] === String(value))));
  }
  // The receiver reads only a local pulse and its arrival time. A is
  // shared by tickets 1 and 3. Do not use the backstage answer or witness.
  function lights(lost, lag, tick, pulses) {
    const limit = [696,228,84][lost];
    const cutoff = [516,792,1380][lost] + lag;
    const display = $("light");
    if (lag > limit) {
      $("rule").textContent = "The two lamps have a limit, just like the clerk. Here even a perfect log of the four names cannot guarantee a loan.";
      display.dataset.offer = "0";
      display.innerHTML = "<b>Out of service</b>";
      return;
    }
    const lines = [
      "A scores 3. C scores 2. Ignore B.",
      `A scores 3. C scores 2. B scores 1 through tick ${f(708+lag)}.`,
      "C through 876 or A after 1,380 scores 2. A from 1,213 through 1,380 scores 1. Ignore B.",
    ];
    $("rule").textContent = `Tickets 1 and 3 ring A, 2 rings B and 4 rings C. ${lines[lost]} Keep only the highest score through ${f(cutoff)}.`;
    let state = 0;
    for (const [kind, t] of pulses) {
      if (t > cutoff) continue;
      let score = 0;
      if (lost < 2) {
        if (kind === "A") score = 3;
        else if (kind === "C") score = 2;
        else if (lost && t <= 708 + lag) score = 1;
      } else if ((kind === "C" && t <= 876) || (kind === "A" && t > 1380)) score = 2;
      else if (kind === "A" && t >= 1213) score = 1;
      state = Math.max(state, score);
    }
    const decision = tick === cutoff ? [[2,0,4,1],[1,2,4,1],[1,2,4,0]][lost][state] : 0;
    const lamp = bit => `<i class="${state & bit ? "lit" : ""}" aria-hidden="true"></i>`;
    display.dataset.offer = decision;
    display.innerHTML = `<span>${lamp(2)}${lamp(1)}<b>Score ${state}</b></span><span>${decision ?
      "Pack the " + pairs[decision].map(i=>tools[i]).join(" and ") + "." : "Wait until " + f(cutoff) + "."}</span>`;
  }
  function show() {
    const story = stories[count], frame = story[stage];
    mark("lost",count);
    mark("stage",stage);
    mark("omit",-1);
    $("terms").textContent = `Town order. Each delivered message can be up to ${story.lag + Number(stage === "later")} ticks late. ${stage === "later" ?
      "With one extra tick of delay allowed, try the hardest case after every surviving message has arrived." :
      "The clerk sees the arrival tick of each report. A blank could mean late or lost."}`;
    $("time").textContent = `Tick ${f(frame.tick)} · ${stage === "later" ? "Final record" : stage === "before" ? "At the counter" : stage === "arrival" ? "New mail" : "Nothing new"}`;
    $("mail").innerHTML = frame.reports.map((t,i)=>`<div class="${t===frame.tick?"fresh":""}">
      <span>${i+1} · ${names[i]}</span><strong aria-label="${t < 0 ? "Pending or lost" : "Tick "+f(t)}">${t<0?"—":f(t)}</strong>
    </div>`).join("");
    lights(count, story.lag + Number(stage === "later"), frame.tick,
           frame.reports.flatMap((t,i)=> t < 0 ? [] : [["ABAC"[i],t]]));
    witness = null;
    $("see").hidden = true;
    $("verdict").className = "";
    $("verdict").textContent = "Choose a bag that works on every morning with this record.";
  }


  function advise(omit) {
    const frame = stories[count][stage];
    mark("omit",omit);
    const safe = omit ? Boolean(omit & frame.safe) : !frame.safe;
    witness = frame.refusals[omit] || null;
    $("see").hidden = !witness;
    let title, answer;
    if (witness) {
      title = "A missing " + tools[omit] + ".";
      answer = `With a request at tick ${f(witness[0])} lasting ${f(witness[1])} ticks, the ${tools[omit]} misses setup. The clerk could see exactly this record.`;
    } else if (omit) {
      title = "A safe loan.";
      answer = `The ${tools[omit]} makes setup on all ${f(frame.mornings)} compatible mornings. The bag covers the other two tools.`;
    } else if (safe) {
      title = "No bag works for everyone.";
      answer = stage === "later" ? "Even after the final message, this record still fits mornings that need different tools." :
        "Each tool is missing on at least one possible morning. Try waiting one tick, with or without new mail.";
    } else {
      title = "You can still help.";
      const yes = [4,2,1].find(bit => bit & frame.safe);
      answer = `The ${tools[yes]} always makes setup on the ${f(frame.mornings)} mornings that fit. Lend the other two tools.`;
    }
    $("verdict").className = "g-note" + (safe ? "" : " g-short");
    $("verdict").innerHTML = `<b>${title}</b><p>${answer}</p>`;
  }

  node.addEventListener("click", event => {
    const b = event.target.closest("button");
    if (!b) return;
    if (b.dataset.lost !== undefined) {
      count = Number(b.dataset.lost);
      stage = "before";
      show();
    } else if (b.dataset.stage) {
      stage = b.dataset.stage;
      show();
    } else if (b.dataset.omit !== undefined) {
      advise(Number(b.dataset.omit));
    } else if (b === $("see") && witness) {
      showMorning(...witness);
    }
  });

  function reset() {
    $("machine").open = false;
    count = 2;
    stage = "before";
    show();
  }
  reset();
  return reset;
};
