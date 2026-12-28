/* Studio histories. A turn's receipts, carriers and supply proof are all read-only. */
"use strict";
function sapphireRack(root,book) {
  const pick=key=>root.querySelector(key);
  const all=key=>Array.from(root.querySelectorAll(key));
  const safe=s=>String(s).replaceAll("&","&amp;").replaceAll("<","&lt;").replaceAll(">","&gt;");
  root.innerHTML=`<div class="intro">
    <div><p class="kicker">The valley &nbsp; / &nbsp; Harvest work</p>
      <h1 id="hook-title">The fourth hook</h1>
      <p class="dek">A basket overflows on harvest 24. On harvest 56 the cook could serve another meal. What does the carpenter’s work change in between?</p>
    </div>
    <div class="choose"><label for="hire-day">Hire the carpenter</label>
      <select id="hire-day"><option value="four">At the first harvest</option><option value="later">After the first spill</option></select>
    </div></div>
    <div class="rack-time">
      <label for="rack-turn">Harvest <output id="turn-label" for="rack-turn"></output></label>
      <div class="travel"><button id="harvest-prev" aria-label="Previous harvest">←</button>
        <input type="range" id="rack-turn" min="1" max="56" value="24">
        <button id="harvest-next" aria-label="Next harvest">→</button></div>
      <div class="landmarks" aria-label="Key harvests">${[1,24,25,29,39,55,56].map(t=>`<button data-turn="${t}" aria-label="Harvest ${t}">${t}</button>`).join("")}</div>
    </div>
    <div class="racks"><figure id="rack-left"></figure><figure id="rack-right"></figure></div>
    <div class="rack-caption" aria-live="polite" aria-atomic="true" id="rack-note"></div>
    <details class="basket-path">
      <summary id="parcel-title">Trace the extra basket</summary>
      <p id="ride-explanation"></p>
      <div id="parcel-trace" role="group" aria-label="Trace each change of basket"></div>
      <p id="parcel-step"></p>
      <div class="purchase-windows">
        <div><h3>How late could the hook go up?</h3>
          <p class="mini">A hindsight check with the same orders and returns. No job or payment is authorized by this calculation.</p></div>
        <div id="parcel-windows"></div>
      </div>
    </details>
    <details class="shelf-study">
      <summary>When does a fifth hook help? Try a recall</summary>
      <p class="mini">A separate test with the same 38 second orders. All hooks are ready from the start.
        A basket lasts six harvests after it returns. Compare a normal run with one where the weaver
        recalls basket 37 before work on harvest 40.</p>
      <div class="shelf-control">
        <label>Rack size <select id="shelf-size">${book.shelf.sizes.map(k=>
          `<option value="${k}" ${k===5?"selected":""}>${k} hooks</option>`).join("")}</select></label>
        <label for="shelf-turn">Harvest <output id="shelf-day" for="shelf-turn">40</output></label>
        <input type="range" id="shelf-turn" min="1" max="56" value="40">
        <div class="landmarks" role="group" aria-label="Important days in the recall">
          ${[39,40,44,46,56].map(n=>`<button data-shelf="${n}" aria-label="Recall study, harvest ${n}">${n}</button>`).join("")}
        </div>
      </div>
      <div class="shelf-pair" id="shelf-both" aria-live="polite" aria-atomic="true"></div>
      <p id="shelf-caption"></p>
      <p class="mini">Numbers show when each spare came back. Read left to right, oldest first.
        Gold marks basket 39. The comparison measures available supplies only and leaves payments unchanged outside this study.</p>
    </details>
    <div class="fold-details">
      <details><summary>Who worked and where the money went</summary><div id="turn-books"></div></details>
      <details><summary>How to read the rack</summary>
        <p>Each morning the boat takes one crate in a fresh sling. A second order takes the oldest spare. The reinforced slings can make one more trip if they come back in the evening. A neighbor takes any that cannot fit. Numbers mark the harvest when each sling was made. The two opening spares are −1 and 0.</p>
        <p>Both histories start with the same healthy orchard, one lesson per term and the same freight. The crew takes other cargo on 18, 29, 42 and 54. A new hook costs two coins. The paid carpenter can only start on the next morning after a spill if you wait.</p>
      </details>
    </div>
    <div class="notebook">
      <div>
        <p class="kicker">Other histories &nbsp; / &nbsp; 300 harvests</p>
        <h2>If the keeper moves away</h2>
        <p class="work-intro">A spare basket buys time. Can Pia make the next one after Len takes another job? Change what she gets to see and try.</p>
        <label for="craft-case" class="caps">Workshop conditions</label>
        <select id="craft-case" class="wide">${book.cases.map(c=>`<option value="${c.id}" ${c.id==="leave"?"selected":""}>${safe(c.name)}</option>`).join("")}</select>
        <div id="craft-summary" aria-live="polite"></div>
      </div>
      <div>
        <p class="kicker">Supply proof &nbsp; / &nbsp; Any number of terms</p>
        <h2>How much room for a lesson?</h2>
        <p class="work-intro">Each term lasts 24 harvests. Promise a lesson on any working date in the window. The press needs service every fifth date.</p>
        <div class="proof-inputs">
          <label>Other cargo allowed<select id="contract-length" class="wide">${[1,8,9,10,128].map(k=>`<option value="${k}" ${k===9?"selected":""}>${k===1?"Every eligible trip":"Once in "+k+" eligible trips"}</option>`).join("")}</select></label>
          <label>Lesson window<select id="lesson-window" class="wide">
            <option value="0">Last working date</option>
            ${Array.from({length:23},(_,k)=>`<option value="${k+2}" ${k===22?"selected":""}>Last ${k+2} dates</option>`).join("")}</select></label>
        </div>
        <div id="proof-reading" aria-live="polite"></div>
      </div>
    </div>
    <p class="mini foot-rule">These are independent authored studies. The supply proof assumes two initial spares, willing staff, funding, fruit and timely returns. A missing teacher or a failed crop ends that guarantee.</p>`;

  // Four attachment points, with the carrier identities stamped on the weave.
  function carrier(x,n,recent) {
    const fill=recent?"#dc8a4e":"#dfa356",light=recent?"#ffce82":"#ffd48d";
    const weave=Array.from({length:5},(_,i)=>`<path d="M${-44+i} ${51+i*7}q${44-i} 9 ${88-2*i} 0" stroke="${i%2?"#aa622f":light}" stroke-width="3.3"/>`).join("");
    return `<g transform="translate(${x} 103)">
      <path fill="none" stroke="#362621" stroke-width="9" d="M-36 54Q-8 -40 36 54"/>
      <path fill="none" stroke="${light}" stroke-width="5" d="M-36 54Q-8 -40 36 54"/>
      <path fill="${fill}" stroke="#65432e" stroke-width="3" d="M-49 42Q0 31 49 42L39 91Q0 101 -39 91Z"/>
      <ellipse cx="0" cy="42" rx="48" ry="8" fill="#7e482d" stroke="#ffda94" stroke-width="3.4"/>
      <g fill="none">${weave}
      <path stroke="#814423" opacity=".7" stroke-width="3" d="M-34 48l8 44m-1-42 7 43m54-45-8 44m1-42-7 43"/></g>
      <path d="M-20 53H18L21 86H-18Z" fill="#ffedbf" stroke="#944e2c" transform="rotate(-6)"/>
      <text x="0" y="77" font-size="22" font-weight="700" text-anchor="middle" fill="#412d24">${n===-1?"−1":n}</text>
    </g>`;
  }

  function wall(row,side) {
    const id="shed-"+side, used=row.used;
    const slots=Array.from({length:4},(_,j)=>{
      const x=94+140*j;
      const hook=`<g transform="translate(${x} 92)">
        <ellipse cy="4" rx="10" ry="11" fill="#3c2823"/>
        <circle r="5" fill="#c8c6a0"/>
        <path d="M0 2V16q-1 16 10 11q7-3 4-11" stroke="#3e302d" stroke-width="9" fill="none" stroke-linecap="round"/>
        <path d="M0 1V16q-1 16 10 11q7-3 4-11" stroke="${j===3?"#ffd583":"#c1b69b"}" stroke-width="4" fill="none" stroke-linecap="round"/></g>`;
      return j>=row.places?`<circle cx="${x}" cy="92" r="6" fill="#624334" stroke="#97694d"/>`:
        (j<row.hooks.length?carrier(x,row.hooks[j],row.hooks[j]===row.turn):"")+hook;
    }).join("");
    const pin=row.hooks.length?row.hooks.map(n=>n===-1?"−1":n).join(", "):"empty";
    const busy=used===null?(row.demand===1?"One crate ordered":"No spare for crate two"):"Crate two in basket "+(used<0?"−1":used);
    const title=side==="left"?"Original rack":pick("#hire-day").value==="later"?"After the spill":"Early purchase";
    const sky=`<svg viewBox="0 0 608 260" role="img" aria-label="Closing rack, ${row.places} hooks. Stored baskets, ${pin}.">
      <defs><linearGradient id="${id}" x2="0" y2="1"><stop stop-color="#e6b96c"/><stop offset="1" stop-color="#f6dc9d"/></linearGradient></defs>
      <rect width="608" height="260" fill="url(#${id})"/>
      <circle cx="448" cy="138" r="44" fill="#fcebb6"/>
      <path fill="#86a888" d="M0 126L87 107L149 129L210 113L324 167L389 158L461 176L534 122L608 121V260H0Z"/>
      <path fill="#507d6b" d="M0 185L72 146L163 176L247 145L348 204L397 183L492 193L563 149L608 163V260H0Z"/>
      <path fill="#285646" d="M0 190Q27 143 73 193T172 201Q212 216 234 193Q283 153 337 194T439 204Q481 176 518 184T608 165V260H0Z"/>
      <path fill="#153e32" d="M0 213L108 211L193 218L257 203L356 216L477 201L526 208L597 179L608 184V260H0Z"/>
      <g fill="#f1bd66" opacity=".8">${Array.from({length:18},(_,i)=>`<circle cx="${(i*53+8)%608}" cy="${196+10*Math.cos(i*5)}" r="${i%3+2}"/>`).join("")}</g>
      <g fill="#4a3229"><path d="M0 0H608V69H0ZM0 88H32V260H0ZM608 88H576V260H608Z"/>
        <path d="M27 195V157L89 90H120ZM581 195V157L519 90H488Z"/></g>
      <path fill="#82583c" d="M0 86h18v171H0ZM608 86h-18v171h18Z"/>
      <path fill="#3b2a25" d="M0 71H608V115H0Z"/>
      <path fill="#8f583d" d="M0 70H608V103H0Z"/>
      <path fill="none" stroke="#ce9761" stroke-width="3" d="M0 72H608M0 80Q60 78 165 83T344 84T608 77" opacity=".65"/>
      <path fill="#402f26" d="M0 217H608V260H0Z"/>
      <path fill="#955c39" d="M0 217H608V229H0Z"/>
      <path stroke="#cc925b" stroke-width="2" d="M0 217H608"/>
      <g fill="#9bb16d"><path d="M0 183Q29 202 18 229Q-7 210 0 183M6 232Q22 175 73 194Q31 195 6 232M21 229Q96 202 122 241Q64 218 21 229"/>
        <path d="M588 230Q568 194 607 161Q598 213 588 230M594 236Q562 190 508 199Q567 174 594 236M568 215Q584 183 556 172Z"/></g>
      <g fill="#d87d40" stroke="#542e23" stroke-width="2"><circle cx="32" cy="222" r="16"/><circle cx="58" cy="227" r="12"/><circle cx="578" cy="222" r="15"/></g>
      <g fill="#fee1a5"><circle cx="28" cy="216" r="3"/><circle cx="55" cy="223" r="2"/><circle cx="573" cy="217" r="3"/></g>
      ${slots}
      <text x="23" y="43" fill="#fff4d9" font-size="27" font-family="Georgia,serif">${title}</text>
      <text x="584" y="41" text-anchor="end" font-size="19" font-weight="600" fill="#f9d89f">${row.hooks.length} of ${row.places} filled</text>
    </svg>`;
    return sky+`<figcaption><h3 class="${row.shipped<row.demand?"miss":""}">${busy}</h3>
      <p>${safe(row.opportunities.join(" ")||"No other orders this morning.")}</p>
      <div class="rack-receipts">
        <span>Crates today <b>${row.shipped} / ${row.demand}</b></span>
        <span>Cook to date <b>${row.earned.cook}</b></span>
        <span>Grower <b>${row.earned.grower}</b></span>
      </div></figcaption>`;
  }

  const paidName=k=>book.names[k]||k;
  const history=()=>book[pick("#hire-day").value];
  const table=(row,label)=>`<div><h3>${label}</h3>
    <p>Keeper &nbsp; <b>${paidName(row.keeper)}</b> · ${
      ({press:"Reinforce the rim",repair:"Service the press",teach:"Teach "+paidName(row.learner),plain:"Plain sling"})[row.bench]}</p>
    <p>${row.debt} returns still due. The carpenter has received ${row.earned.carpenter||0} coins so far.</p>
    <dl>${Object.entries(row.wages).map(([id,v])=>`<div><dt>${safe(paidName(id))}</dt><dd>${v}</dd></div>`).join("")}</dl>
    </div>`;
  function summary(t,a,b) {
    const late=pick("#hire-day").value==="later";
    const usedChanged=a.used!==b.used&&a.used!==null&&b.used!==null;
    const key={
      1:late?"The same opening stock. A carpenter will be hired only if a neighbor has already taken an overflow basket.":"The carpenter earns two coins. Both racks still have the same baskets tonight.",
      24:late?"Both sheds give basket 24 to a neighbor. The crew now knows an extra hook could help.":"Basket 24 comes back to a full shed. A neighbor can use it at home, or the boat can keep it on the fourth hook.",
      25:late?"The carpenter fits the extra hook today. Basket 24 stays with the neighbor. Nothing has filled the new place yet.":"The fitter services the press. Basket 24 is still waiting its turn.",
      29:late?"Both boats use basket 26. The extra hook is in place but has yet to save a basket.":"Basket 24 carries a crate. The fourth hook keeps basket 26 on the wall for a later trip.",
      39:late?"The crew hangs basket 39 on the new hook. At the original shed it goes to a neighbor.":"Both sheds let the neighbor take basket 39. The bigger rack already holds four others.",
      55:"The press is down for service. Only the larger rack still has a spare to send tomorrow.",
      56:"Basket 53 carries the extra crate. Both racks close with basket 56, but the cook and grower each earned one more coin. The fruit came from a meal that would have stayed at home."
    };
    return key[t]||(usedChanged?`Basket ${a.used} leaves on the left, ${b.used} on the right. Each boat has filled the same order with a different basket.`:
      a.hooks.join()===b.hooks.join()?"Both boats use the same supplies and close with the same stock today.":
        "The same number of meals reaches the Foundry today. The morning withdrawals leave different stock behind.");
  }

  function trace(n) {
    const path=book.stock[pick("#hire-day").value].changes;
    const index=path.reduce((v,x,i)=>x.turn<=n?i:v,-1);
    getTraceTitle(path);
    pick("#ride-explanation").textContent="Each number is a basket kept on the larger rack because an earlier one could go instead. Choose a number to see when it becomes the spare.";
    pick("#parcel-trace").innerHTML=path.map((r,i)=>`<button data-parcel="${i}"
      aria-label="Harvest ${r.turn}, ${r.spare!==null?"keep basket "+r.spare:"serve the extra meal"}"
      aria-pressed="${i===index}">${r.spare??"Meal"}</button>`).join("");
    const m=path[index];
    pick("#parcel-step").textContent=index<0?"The racks still hold the same baskets.":
      "Harvest "+m.turn+" · "+(m.take===null?"The fourth hook keeps basket "+m.spare+" at the shed.":
        m.spare===null?"A spare finally changes an order. Basket "+m.take+" takes a crate that would have stayed here.":
        "The boat takes "+m.take+" instead of "+m.spare+". Basket "+m.spare+" stays for a later order.");
  }
  function getTraceTitle(path) {
    pick("#parcel-title").textContent="Trace the extra basket · "+(path.length-2)+" substitutions and one more meal";
  }
  pick("#parcel-windows").innerHTML=book.stock.windows.map(r=>
    `<div><b>${r.start}–${r.end}</b><span>${r.saved?"Keep "+r.saved:"No spill left"}</span>
     <span>${r.served?"Meal on "+r.served:"No extra meal"}</span></div>`).join("");
  pick("#parcel-trace").onclick=e=>{
    const b=e.target.closest("[data-parcel]");
    if(!b)return;
    const path=book.stock[pick("#hire-day").value].changes;
    const i=+b.dataset.parcel;
    show(path[i].turn);
    pick('[data-parcel="'+i+'"]').focus({preventScroll:true});
  };
  function show(n) {
    const range=pick("#rack-turn");
    range.value=String(n);
    const a=book.three[n-1], b=history()[n-1];
    pick("#rack-left").innerHTML=wall(a,"left");
    pick("#rack-right").innerHTML=wall(b,"right");
    pick("#turn-label").textContent=n;
    trace(n);
    pick("#harvest-prev").disabled=n===1;
    pick("#harvest-next").disabled=n===56;
    all("[data-turn]").forEach(btn=>btn.setAttribute("aria-pressed",String(+btn.dataset.turn===n)));
    pick("#rack-note").innerHTML=`<h3>Harvest ${n}</h3><p>${summary(n,a,b)}</p>`;
    pick("#turn-books").innerHTML=`<p class="mini">Gross receipts today in coins. The reserve account is excluded.</p>
      <div class="receipts-grid">${table(a,"Original rack")}${table(b,"Carpenter booked")}</div>`;
  }
  const turn=()=>+pick("#rack-turn").value;
  pick("#rack-turn").oninput=()=>show(turn());
  pick("#harvest-next").onclick=()=>show(turn()+1);
  pick("#harvest-prev").onclick=()=>show(turn()-1);
  all("[data-turn]").forEach(b=>b.onclick=()=>show(+b.dataset.turn));
  pick("#hire-day").onchange=()=>show(turn());
  show(turn());



  function shelf() {
    const k=+pick("#shelf-size").value;
    const j=book.shelf.sizes.indexOf(k);
    const day=+pick("#shelf-turn").value;
    pick("#shelf-day").textContent=day;
    all("[data-shelf]").forEach(b=>b.setAttribute("aria-pressed",String(+b.dataset.shelf===day)));
    function view(run, name) {
      const row=run.frames[day-1], ids=row.before[j];
      const action=row.used[j]!==null?"Basket "+row.used[j]+" goes on the boat.":
        row.ordered?"No spare for today’s order.":"No second order today.";
      const start=row.recall&&k>=row.recall?"Basket 37 was recalled. ":
        row.expired&&k>=row.expired?"Basket "+(day-7)+" expired. ":"";
      const spots=Array.from({length:k},(_,i)=>{
        const n=ids[i], id=n===-1?"−1":n;
        const fill=n===39?"#e9ae4e":n===undefined?"none":"#f4ead4";
        return `<g transform="translate(${i*67+36} 12)">
          <path d="M-28 17Q0 8 28 17L21 52H-21Z" fill="${fill}" stroke="${n===undefined?"#79938b":"#533824"}"
            stroke-width="2" ${n===undefined?'stroke-dasharray="4 5"':""}/>
          ${n===undefined?"":`<path d="M-20 15Q0 -15 20 15" fill="none" stroke="#f4dfb5" stroke-width="3"/>
            <text x="0" y="42" font-size="23" font-weight="600" text-anchor="middle" fill="#3d291c">${id}</text>`}
        </g>`;
      }).join("");
      return `<div><div class="shelf-heading"><h3>${name}</h3>
        <span>${run.served[k]}/${run.orders} filled by 56</span></div>
        <svg viewBox="0 0 340 78" role="img" aria-label="Available before sailing, ${ids.length?ids.join(", "):"empty"}">
          <g transform="translate(${(5-k)*33.5} 0)">${spots}</g></svg>
        <p>${start}${action}</p>
        <div class="mini">At close &nbsp; ${row.after[j].join(" · ")||"empty"}</div></div>`;
    }
    pick("#shelf-both").innerHTML=view(book.shelf.plain,"Ordinary") + view(book.shelf.recall,"With recall");
    pick("#shelf-caption").textContent=k===5?
      "On harvest 44 the boat can use basket 39 after the recall. Otherwise it waits too long and expires on 46. The fifth hook protects the meal on 56 only when basket 37 has to go back.":
      k===4?"Four hooks keep every order on schedule until a recall costs the final meal. Try five and compare harvests 44 and 46.":
        "Three hooks leave the last order short even in an ordinary season. The recall costs a second order.";
  }
  pick("#shelf-size").onchange=shelf;
  pick("#shelf-turn").oninput=shelf;
  all("[data-shelf]").forEach(b=>b.onclick=()=>{
    pick("#shelf-turn").value=b.dataset.shelf;
    shelf();
  });
  shelf();

  const readings={
    default:"The crew agrees to nine-trip terms. Twelve teachers hand the work to a successor.",
    cost3:"After the first missed order on 266, a better offer passes on 268. Existing obligations still hold. Nine-trip terms first apply on 274.",
    cost3fixed:"The crew keeps the eight-trip agreement after the first shortfall.",
    cost4:"The crew declines. On harvest 5 a second offer buys eight-trip terms.",
    cost4fixed:"The crew declines. The original two spares carry the only two extra crates.",
    opposed:"The grower rejects the offer. The boat takes every free fare.",
    silent:"The grower never votes. The offer needs an affirmative vote.",
    leave:"Len takes a job at the Foundry. After harvest 24 the spares keep the kitchen going while the bench stands vacant.",
    edge:"The visible seam shows Pia the fold. She has to test the soak for herself.",
    revoke:"Permission ends before Pia tries the first seam. She has time for just two tests.",
    varied:"Without a sample, Pia changes the fold between attempts. The second try works for this material.",
    material:"Changing the fold alone no longer works. Neither of the two trials uses the right combination.",
    extra:"The grower cuts twice as much to buy a spare blank. Fruit fails on 28 and trade stops. After five untreated blooms no glasswings remain."
  };
  function craft() {
    const c=book.cases.find(row=>row.id===pick("#craft-case").value);
    const trials=c.trials.map(([day,fold,soak,pass])=>`<div><dt>Test ${day} · fold ${fold} · soak ${soak}</dt>
      <dd class="${pass?"status":"miss"}">${pass?"Passed":"Failed"}</dd></div>`).join("");
    pick("#craft-summary").innerHTML=`<div class="finding ${c.first||c.lost?"short":""}">
      <strong>${c.lost?"Crop lost on "+c.lost:(200-c.misses)+" of 200"}</strong>
      <span>${c.lost?"Remaining orders untested":"second orders filled"}</span></div>
      <p>${readings[c.id]}</p>
      <dl class="line-record">${trials}${c.lost?`<div><dt>Glasswings left after observation</dt><dd>${c.events.at(-1).moths}</dd></div>`:
      `<div><dt>First shortfall</dt><dd>${c.first?"Harvest "+c.first:"None"}</dd></div>`}
      <div><dt>Lessons / rims made</dt><dd>${c.taught} / ${c.pressed}</dd></div></dl>`;
  }
  function proof() {
    const k=+pick("#contract-length").value, w=+pick("#lesson-window").value;
    const row=book.proof.find(p=>p.k===k&&p.window===w);
    const group=book.proof.filter(p=>p.k===k);
    pick("#proof-reading").innerHTML=`<div class="finding ${row.hooks?"":"short"}">
      <strong>${row.hooks?row.hooks+" hooks":"No finite rack"}</strong><span>${row.hooks?"minimum capacity":"Demand outruns returns"}</span></div>
      <p>${row.firstThree?"With three hooks, the earliest possible shortfall is harvest "+row.firstThree+".":"Three hooks cover every permitted set of working dates."}
      ${!row.hooks?"At this rate, bigger racks can only postpone a shortage.":row.hooks===4?"Keeping all the lesson dates open takes a fourth.":"Two still fail."}</p>
      <div class="term-steps" role="group" aria-label="Select a lesson window">${group.map(r=>`<button type="button" data-window="${r.window}"
        aria-label="${r.window?"Last "+r.window+" dates":"Fixed date"}, ${r.hooks?r.hooks+" hooks":"unbounded"}"
        aria-pressed="${r.window===w}" data-size="${r.hooks||0}">${r.window||"F"}</button>`).join("")}</div>
      <p class="mini">F fixes the last working date. The other buttons widen the window.
        ${row.hooks?"Green needs three hooks. Gold needs four.":"Red means no finite rack suffices."}</p>
      <dl class="line-record">
        <div><dt>Four hooks</dt><dd>${row.firstFour?"Can miss on "+row.firstFour:"All dates covered"}</dd></div>
        <div><dt>States / transitions checked</dt><dd>${row.states} / ${row.edges}</dd></div>
      </dl>`;
  }
  pick("#craft-case").onchange=craft;
  pick("#contract-length").onchange=proof;
  pick("#lesson-window").onchange=proof;
  pick("#proof-reading").onclick=event=>{
    const button=event.target.closest("[data-window]");
    if(!button)return;
    pick("#lesson-window").value=button.dataset.window;
    proof();
    pick('[data-window="'+button.dataset.window+'"]').focus({preventScroll:true});
  };
  proof();
  craft();
}
