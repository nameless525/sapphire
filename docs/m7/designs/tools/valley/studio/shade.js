/* A dry fit, a paid repair and 12 return visits have independent histories. */
"use strict";
function sapphireCloth(root,book) {
  const get=selector=>root.querySelector(selector);
  const all=selector=>Array.from(root.querySelectorAll(selector));
  const safe=v=>String(v).replaceAll("&","&amp;").replaceAll("<","&lt;").replaceAll(">","&gt;");
  const name=["Rising wing","Diving wing","Moon","Sun"];
  const cuts=book.fits;
  const at=[0,178,326,474,622];
  const colors={brace:"#fa9e55",wing:"#fffcde",sky:"#81ddcf"};
  function disc(kind) {
    if(kind==="sun")return `<g transform="translate(534 216)">
      ${Array.from({length:16},(_,i)=>`<path d="M-3 -55L0 ${i%2?-64:-72}L3 -55Z" fill="#f7be6c" transform="rotate(${i*22.5})"/>`).join("")}
      <circle r="48" fill="#efe6bb"/><circle r="40" fill="#e77747"/><path d="M-38 9Q0 8 37 -4" stroke="#fca55d" stroke-width="3" fill="none"/></g>`;
    if(kind==="moon")return `<g transform="translate(534 216)">
      <circle r="57" stroke="#cbdbbd" stroke-width="2.5" stroke-dasharray="4 6" fill="none"/>
      <circle r="50" fill="#fff1c3"/><circle cy="-1" r="48" fill="#9cd4ca"/>
      <circle cy="-6" cx="4" r="37" fill="#fff0be"/>
      <path d="M-46 10Q-25 -3 -7 11Q9 25 47 4A48 48 0 0 1 -46 10" fill="#54899b"/>
      <path d="M-29 17Q-9 23 30 17M-16 26H17M-2 34H12" stroke="#cce2ce" stroke-width="3"/>
      </g>`;
    return `<g transform="translate(534 216)">
      <circle r="52" stroke="#93afbe" stroke-width="2" stroke-dasharray="5 7" fill="#274662"/>
      <path d="M-47 -18Q5 -26 50 -14L43 20L-20 41Q-40 30 -47 -18" fill="#344f72"/>
      <path d="M-42 -16Q-28 -2 -18 37L47 -13Z" fill="#567891"/>
      <path d="M-42 -16L46 -13L-18 39" stroke="#adbfbd" fill="none" stroke-width="2" stroke-dasharray="4 6"/></g>`;
  }
  function bird(kind) {
    const wing=kind==="rise"?
      `<path d="M248 235L265 133L335 263L280 282Z" fill="#ccddcf"/>
        <path d="M237 259L164 157L321 258L277 281Z" fill="#fdf5da"/>
        <path d="M164 157L277 281L242 265Z" fill="#e7d7b3"/>
        <path d="M281 279L265 133L301 240Z" fill="#95bab9"/>`:
      kind==="dive"?`<path d="M261 251L152 307L302 283L338 255Z" fill="#d9ddc5"/>
        <path d="M242 256L198 369L322 273L280 253Z" fill="#fbf3d3"/>
        <path d="M198 369L271 277L322 273Z" fill="#a7c1b5"/>`:
      `<path d="M245 236L193 257L276 291L313 259Z" fill="#8dafb1"/>
        <path d="M205 252L281 277L257 241Z" fill="#e2ebd6"/>`;
    const y=kind==="dive"?37:kind==="rise"?-14:3;
    return `<g>
      <path d="M278 274L119 237L203 273L167 280L253 284Z" fill="#ecdfbf"/>
      <path d="M242 262L143 255L222 281L280 278Z" fill="#c2d4c3"/>
      ${wing}
      <g transform="rotate(${y} 319 259)">
        <path d="M306 272L370 193L404 199L376 207L340 269Z" fill="#fbf5d8"/>
        <path d="M370 193L333 266L318 268Z" fill="#d4d9c4"/>
        <path d="M398 196L449 203L391 205Z" fill="#ffaf62"/>
        <path d="M378 194L389 195L387 187Z" fill="#de6b47"/>
        <circle cx="385" cy="199" r="2.7" fill="#173343"/>
      </g>
      <path d="M223 264L287 247L337 256L282 300Z" fill="#fffbe6"/>
      <path d="M223 264L282 300L265 275Z" fill="#bbcec3"/>
      <path d="M337 256L282 300L266 276Z" fill="#eadcb9"/>
      <path d="M284 291L215 312L234 312L203 325M279 292L246 323L222 329" fill="none" stroke="#e7a064" stroke-width="3.5" stroke-linecap="round"/>
    </g>`;
  }

  function cloth({brace,wing,sky,pose,light}) {
    const ties=[[brace,"brace",667,148],[wing,"wing",267,pose==="dive"?260:149],[sky,"sky",532,165]];
    const loops=at.slice(1).map((x,i)=>{
      const item=ties.find(c=>c[0]===i+1);
      const tone=item?colors[item[1]]:"#6a887d";
      return `<g data-peg="${i+1}" transform="translate(${x} 75)">
        <path fill="none" stroke="#1c2f37" stroke-width="14" d="M-12 -30C-28 16 30 16 12 -30"/>
        <path fill="none" stroke="${tone}" stroke-width="9" d="M-12 -33C-28 16 30 16 12 -33"/>
        <circle fill="${tone}" r="19" stroke="#203644" stroke-width="3"/>
        <text y="7" font-size="22" font-weight="700" fill="${item?"#183948":"white"}" text-anchor="middle">${i+1}</text>
      </g>`;
    }).join("");
    const cords=ties.filter(c=>c[0]).map(([id,key,x,y])=>{
      const path=`M${at[id]} 85 Q${(at[id]+x)/2} ${y+12} ${x} ${y}`;
      return `<path d="${path}" stroke="#172f42" stroke-width="9" fill="none"/>
        <path d="${path}" stroke="${colors[key]}" stroke-width="5" fill="none"/>
        <circle cx="${x}" cy="${y}" r="7" fill="${colors[key]}" stroke="#173543" stroke-width="2"/>`;
    }).join("");
    const stars=Array.from({length:19},(_,i)=>`<path d="M0 -7L2 -2L6 0L2 1L0 7L-1 2L-6 0L-2 -1Z"
      fill="${i%4?"#98bdb4":"#ffdea2"}" transform="translate(${132+(i*97)%535} ${147+(i*51)%168}) scale(${.46+(i%3)/3})"/>`).join("");
    const fray=Array.from({length:39},(_,i)=>`<path d="M${94+i*16} ${411+Math.sin(i)*2}q3 22 ${3*(i%3)} ${20+(i%4)*3}" stroke="${i%3===0?"#db8761":"#96bdb3"}" stroke-width="5" fill="none"/>`).join("");
    const folds=Array.from({length:6},(_,i)=>`<path d="M${117+i*98} 93Q${162+i*98} 208 ${128+i*98} 411L${169+i*98} 413Q${181+i*98} 320 ${153+i*98} 93" fill="#8098b0" opacity=".09"/>`).join("");
    const caption=`Cord at ${brace||"no loop"}, wing at ${wing||"no loop"}, sky at ${sky||"no loop"}.`;
    return `<svg viewBox="0 0 800 465" role="img" aria-label="Courtyard shade. ${caption}">
      <defs>
        <linearGradient id="dye" x2=".24" y2="1"><stop stop-color="#152b49"/><stop offset=".55" stop-color="#264f6d"/><stop offset="1" stop-color="#297370"/></linearGradient>
        <linearGradient id="daylight" x2="0" y2="1"><stop stop-color="#f3b878"/><stop offset=".68" stop-color="#ffe3a1"/><stop offset=".68" stop-color="#9bc7ad"/><stop offset="1" stop-color="#699888"/></linearGradient>
        <pattern id="stitches" width="28" height="20" patternUnits="userSpaceOnUse">
          <path d="M0 10L14 2L28 10L14 18Z" fill="none" stroke="#a4c6b2" stroke-width="2"/>
          <circle cx="14" cy="10" r="2.5" fill="#eab779"/>
        </pattern>
        <pattern id="cloth-grain" width="5" height="5" patternUnits="userSpaceOnUse">
          <path d="M1 0V5M0 2.5H5" fill="none" stroke="#fee8be" stroke-width=".35" opacity=".2"/>
        </pattern>
      </defs>
      <rect width="800" height="465" fill="url(#daylight)"/>
      <path d="M0 223L70 169L223 225L512 240L728 203L800 186V300H0Z" fill="#c97850"/>
      <path d="M0 237L75 179L156 215M752 216L800 193" fill="none" stroke="#a5513b" stroke-width="11"/>
      <path d="M0 260L89 200L281 300L750 250L800 220V321H0Z" fill="#e3a16c"/>
      <path d="M0 263H37V314H0M752 265H800V317H752Z" fill="#754934"/>
      <path d="M0 334L167 329M611 350H800M687 390H795M0 368H122M10 398H220" stroke="#efd493" stroke-width="4"/>
      <path d="M0 20H800V55H0Z" fill="#56382d"/><path d="M0 21H800V37H0Z" fill="#995b36"/>
      <path d="M42 0H71V465H42ZM728 0H757V465H728Z" fill="#623e30"/>
      <path stroke="#ab7043" stroke-width="9" d="M48 0V465M749 0V465"/>
      <path d="M0 0H800V11H0Z" fill="#3f2a26"/>
      ${fray}
      <path d="M92 43Q400 60 708 43Q686 201 710 408Q602 430 470 413T89 412Q105 225 92 43" fill="url(#dye)"/>
      ${folds}
      <path d="M110 81Q400 97 689 81L696 393Q597 408 468 393T105 394Z" fill="none" stroke="#639898" stroke-width="2" stroke-dasharray="7 5"/>
      <path d="M127 124L151 150L127 176L103 150ZM665 124L689 150L665 176L641 150Z" stroke="#84b0a5" stroke-width="2" fill="none"/>
      <path d="M94 59H706V86H94Z" fill="url(#stitches)"/>
      ${stars}
      <path d="M111 326L232 295L295 326L414 271L459 297L517 268L566 283L627 240L693 283L696 390H108Z" fill="#315f72"/>
      <path d="M331 328L415 270L460 297L420 285L390 302L396 292ZM566 283L627 240L689 280L626 255L609 270L606 263Z" fill="#96b5ad"/>
      <path d="M107 330Q155 297 242 334T430 316Q475 293 566 314T693 298V391H106Z" fill="#1c465d"/>
      <path d="M112 357Q170 331 274 351Q335 367 408 339T581 329Q650 344 691 316" fill="none" stroke="#77b0a8" stroke-width="5"/>
      <path d="M112 372Q174 348 267 365Q334 382 409 356T580 346Q634 362 691 334" fill="none" stroke="#f6c985" stroke-width="3"/>
      <path d="M116 383Q162 366 254 382T438 363M454 363Q506 346 590 363T690 351" fill="none" stroke="#74a6a2" stroke-width="2"/>
      ${disc(light)}${bird(pose)}
      <path d="M100 90H700V405H100Z" fill="url(#cloth-grain)"/>
      <path d="M91 391Q320 379 485 394T708 389V407Q612 428 484 412T90 412Z" fill="url(#stitches)"/>
      ${cords}${loops}
      <g fill="#345c48">
        <path d="M0 329Q66 359 39 465H0ZM768 465Q698 357 800 331V465ZM0 75Q94 117 56 202Q56 144 0 152"/>
        <path d="M744 451Q673 397 754 374Q751 424 744 451M40 418Q43 350 89 351Q81 403 40 418"/>
      </g>
      <g fill="#c3623b"><circle cx="36" cy="396" r="13"/><circle cx="59" cy="414" r="12"/><circle cx="756" cy="414" r="16"/><circle cx="782" cy="407" r="12"/></g>
    </svg>`;
  }


  const descriptions=[
    ["seen","Milo saw Iva work"],["missed","He arrived too late"],
    ["withdrawn","Iva withdrew permission"],["substitute","Sol took Iva’s place"],["dive","Milo folded a dive"]
  ];
  root.innerHTML=`<div class="intro">
      <div><p class="kicker">The valley &nbsp; / &nbsp; Courtyard above the ovens</p>
        <h1 id="shade-title">Leave me the moon</h1>
        <p class="dek">Iva has two lengths of cord. Milo wants to lift the white wing. Can he leave Rin free to choose a moon or a sun when she arrives tomorrow?</p>
      </div>
      <div class="choose"><label for="cloth-cut">Cloth pattern</label>
        <select id="cloth-cut">${cuts.map((p,i)=>`<option value="${i}">${safe(p.label)}</option>`).join("")}</select></div>
    </div>
    <div class="cloth-study">
      <div>
        <figure class="loom">
          <div id="loom-art"></div>
          <figcaption><span><i class="key-cord"></i>Iva’s brace <b id="pin-brace"></b></span>
            <span><i class="key-wing"></i>Milo’s wing <b id="pin-wing"></b></span>
            <span><i class="key-sky"></i>Rin’s sky <b id="pin-sky"></b></span>
          </figcaption>
        </figure>
        <div class="cloth-answer" id="knot-note" aria-live="polite"></div>
      </div>
      <div class="cloth-side">
        <div class="lineup"><h2>Four loops</h2><button class="link" id="reset-cloth">Start over</button></div>
        <p class="mini">One knot per loop. A knot stays tied until someone does the work to move it.</p>
        <fieldset><legend>1 &nbsp; Secure the edge</legend>
          <div class="choice-pair">
            <button data-tie="0" aria-pressed="true">Short tie</button><button data-tie="1" aria-pressed="false">Long tie</button>
          </div>
          <p class="mini" id="brace-effect"></p>
        </fieldset>
        <fieldset><legend>2 &nbsp; Choose who folds first</legend>
          <select id="first-fold" class="wide" aria-label="First fold">
            ${name.map((n,i)=>`<option value="${i}">${i<2?"Milo":"Rin"} · ${n}</option>`).join("")}
          </select>
          <div class="loop-buttons">${at.slice(1).map((_,i)=>`<button data-knot="${i+1}" aria-label="Loop ${i+1}">${i+1}</button>`).join("")}</div>
          <p class="mini" id="reach-list"></p>
        </fieldset>
        <fieldset><legend id="reply-label">3 &nbsp; Try the second fold</legend>
          <div class="choice-pair" id="replies"></div>
          <p class="mini" id="skies"></p>
        </fieldset>
      </div>
    </div>
    <div class="notebook">
      <div><p class="kicker">Private memory &nbsp; / &nbsp; Twelve visits</p>
        <h2>Three weeks later</h2>
        <p class="work-intro">Milo now holds the cord across the river. The loops have changed places. Which choice can he return to the next maker?</p>
        <label class="caps" for="cloth-memory">What happened on the first visit?</label>
        <select id="cloth-memory" class="wide">${descriptions.map(([k,l])=>`<option value="${k}">${l}</option>`).join("")}</select>
        <div id="visits-grid" aria-label="Choose a courtyard visit"></div>
        <div id="visits-reading" aria-live="polite"></div>
      </div>
      <div><p class="kicker">Repair &nbsp; / &nbsp; One coin</p>
        <h2>When the flap stays folded</h2>
        <p class="work-intro">A different visit. Milo has tied the wing in the moon’s last loop. Can Iva recover it without moving his knot?</p>
        <div class="repair-tile">
          <div class="repair-sketch" id="repair-art"></div>
          <div class="repair-reading" id="repair-log" aria-live="polite"></div>
          <div class="repair-travel">
            <button id="repair-back" aria-label="Previous repair step">←</button>
            <span id="repair-count"></span>
            <button id="repair-next">Next step →</button>
          </div>
        </div>
      </div>
    </div>
    <details class="research">
      <summary>Compare five ways to decide who goes first</summary>
      <p>Each entry counts independent first turns for the bird maker and the cord spent over twelve visits. All makers attend. Each appointment starts with two fresh lengths. The plain short tie has five possible arrangements if both makers know the final design in advance. So does the long tie.</p>
      <div class="table-scroll"><table class="cloth-table"><thead><tr><th>Rule</th><th>Always rise</th><th>Always dive</th></tr></thead>
        <tbody>${book.trials.map(t=>`<tr><td>${safe(t.rule)}</td><td>${t.rise.join(" / ")}</td><td>${t.dive.join(" / ")}</td></tr>`).join("")}</tbody></table></div>
      <p>The test reads the last two folds the bracer actually made. Missing a preparation or losing permission can change the next choice. A different fold can leave both options open with less cord. The dry fit, the visits and the paid repair are separate experiments.</p>
    </details>
    <p class="mini foot-rule">A schematic of four shared loops. The underlying records contain private, authored histories for Studio. No real person or live campaign is involved.</p>`;

  const garment={method:0,loop:1,ending:-1};
  const labels=["rise","dive","moon","sun"];
  const plain=list=>list.join(" or ");
  const mark=(button,active)=>button.setAttribute("aria-pressed",String(active));
  function draw() {
    const cut=cuts[+get("#cloth-cut").value], m=cut.methods[garment.method];
    const first=+get("#first-fold").value, knots=m.first[first];
    const current=knots.find(k=>k.loop===garment.loop)||knots[0];
    garment.loop=current.loop;
    const who=first<2?"Milo":"Rin", next=first<2?"Rin":"Milo", base=first<2?2:0;
    const open=current.reply.map(r=>r.length>0);
    const later=garment.ending;
    const lastLoop=later<0?0:current.reply[later][0];
    const wing=first<2?garment.loop:lastLoop, sky=first<2?lastLoop:garment.loop;
    const pose=first<2?labels[first]:later>=0?labels[later]:"";
    const light=first<2?(later>=0?labels[later+2]:""):labels[first];
    get("#loom-art").innerHTML=cloth({brace:m.loop,wing,sky,pose,light});
    for(const k of knots) {
      get('#loom-art [data-peg="'+k.loop+'"]').classList.add("live-peg");
    }
    get("#pin-brace").textContent=m.loop;
    get("#pin-wing").textContent=wing||"—";
    get("#pin-sky").textContent=sky||"—";
    all("[data-tie]").forEach(b=>mark(b,+b.dataset.tie===garment.method));
    all("[data-knot]").forEach(b=>{
      const n=+b.dataset.knot;
      mark(b,n===garment.loop);
      b.disabled=!knots.some(k=>k.loop===n);
      b.setAttribute("aria-label","Loop "+n+(m.loop===n?", braced":b.disabled?", out of reach":""));
    });
    get("#brace-effect").textContent=m.effect;
    get("#reach-list").textContent=who+" can reach "+plain(cut.reach[first])+". Loop "+m.loop+" holds the brace.";
    get("#reply-label").textContent="3   Try "+next+"’s fold";
    get("#replies").innerHTML=current.reply.map((r,i)=>`<button data-ending="${i}" aria-pressed="${later===i}" ${r.length?"":"disabled"}>
        ${name[base+i]}<small>${r.length?"Loop "+plain(r):"Blocked"}</small></button>`).join("");
    get("#skies").textContent=later<0?"Try a free fold to see the finished design.":"Press the selected fold again to undo the preview.";
    const want=base===0?"wings":"skies";
    const opener=open.every(Boolean)?`Both ${want} stay open.`:
      `${name[base+(open[0]?1:0)]} is blocked.`;
    const reason=open.every(Boolean)?
      `${who} can tie loop ${garment.loop} now. ${next} can still choose either design later.`:
      m.safe[first].length?`To keep both ${want} possible, try loop ${plain(m.safe[first])} instead.`:
      `None of the available knots gives ${next} both choices. Try a different brace, a wider cut or let ${next} go first.`;
    get("#knot-note").innerHTML=`<h3 class="${open.every(Boolean)?"status":"miss"}">${opener}</h3>
      <p>${reason}</p><span class="mini">${m.pairs.reduce((u,v)=>u+v,0)} finished arrangements if both designs are known in advance.</span>`;
  }
  function start() {garment.ending=-1;draw()}
  all("[data-tie]").forEach(b=>b.onclick=()=>{garment.method=+b.dataset.tie;start()});
  all("[data-knot]").forEach(b=>b.onclick=()=>{garment.loop=+b.dataset.knot;start()});
  get("#loom-art").onclick=e=>{
    const knot=e.target.closest(".live-peg");
    if(knot)get('[data-knot="'+knot.dataset.peg+'"]').click();
  };
  get("#cloth-cut").onchange=start;
  get("#first-fold").onchange=start;
  get("#reset-cloth").onclick=()=>{
    garment.method=0; garment.loop=1;
    get("#cloth-cut").value="0"; get("#first-fold").value="0"; start();
  };
  get("#replies").onclick=e=>{
    const b=e.target.closest("[data-ending]");
    if(!b||b.disabled)return;
    const i=+b.dataset.ending;
    garment.ending=garment.ending===i?-1:i;draw();
    get('[data-ending="'+i+'"]').focus({preventScroll:true});
  };
  draw();


  let visit=1;
  const notes={
    seen:"Milo saw how Iva prepared the cloth, then used the first turn.",
    missed:"Milo arrived after Iva left. He never saw her tie the cord.",
    withdrawn:"The preparation happened. Its use as evidence is withdrawn before the next visit.",
    substitute:"Sol comes in Iva’s place on the second visit. The remembered favor belongs to Iva.",
    dive:"Milo first folded a diving wing. That turn can be returned with the short tie."
  };
  get("#visits-grid").innerHTML=Array.from({length:12},(_,i)=>`<button data-occasion="${i}">${i+1}</button>`).join("");
  function remember() {
    const key=get("#cloth-memory").value, h=book.histories[key], r=h[visit];
    all("[data-occasion]").forEach((b,i)=>{
      mark(b,visit===i);
      b.classList.toggle("sky-first",h[i].first==="sky");
      b.setAttribute("aria-label","Visit "+(i+1)+", day "+h[i].day+", "+(h[i].first==="wing"?h[i].wing:h[i].sky)+" first");
    });
    const cost=h.reduce((v,l)=>v+l.cost,0), turns=h.filter(l=>l.first==="wing").length;
    const actor=r.first==="wing"?r.wing:r.sky;
    get("#visits-reading").innerHTML=`<p class="mini">${notes[key]}</p>
      <div class="finding"><strong>Day ${r.day}</strong><span>${safe(actor)} folds first</span></div>
      <p>${safe(r.bracer)} uses the ${r.method} tie at loop ${r.loop}. ${safe(r.effect.replace(/^Day \d+\. /,""))}</p>
      <dl class="line-record">
        <div><dt>Earlier turns considered</dt><dd>${r.credit.length?"Day "+r.credit.join(", "):"None"}</dd></div>
        <div><dt>${safe(r.wing)} · ${r.pose==="rise"?"rising":"diving"} wing</dt><dd>Loop ${r.wingLoop}</dd></div>
        <div><dt>${safe(r.sky)} · ${r.disc}</dt><dd>Loop ${r.skyLoop}</dd></div>
        <div><dt>Wing first across all visits</dt><dd>${turns} / 12</dd></div>
        <div><dt>Cord tied across all visits</dt><dd>${cost} lengths</dd></div>
      </dl>`;
  }
  all("[data-occasion]").forEach(b=>b.onclick=()=>{visit=+b.dataset.occasion;remember()});
  get("#cloth-memory").onchange=()=>{visit=1;remember()};
  remember();

  let step=3;
  function repair() {
    const r=book.repair[step], end=step===book.repair.length-1;
    // Separate IDs keep both cloth illustrations stable under a partial redraw.
    get("#repair-art").innerHTML=cloth({brace:r.brace,wing:r.wing,sky:r.sky,
      pose:r.wing?"rise":"",light:r.sky?"moon":""}).replaceAll('id="','id="r-').replaceAll('url(#','url(#r-');
    get("#repair-log").innerHTML=`<h3>Day ${r.day} · ${safe(r.title)}</h3>
      <p>${safe(r.text)}</p>
      <div class="repair-cost">
        <span>${r.minutes} min spent</span><span>${r.cord} cord left</span>
        <span>${r.coin} coin left</span><span>${r.scrap} scrap</span>
      </div>`;
    get("#repair-count").textContent=`${step+1} / ${book.repair.length}`;
    get("#repair-back").disabled=step===0;
    get("#repair-next").textContent=end?"Start again":"Next step →";
  }
  get("#repair-back").onclick=()=>{step=Math.max(0,step-1);repair()};
  get("#repair-next").onclick=()=>{step=(step+1)%book.repair.length;repair()};
  repair();
}
