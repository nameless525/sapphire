/* A view of the checked intervals in readable/studio.py. The moving
 * diagram projects the sign onto the openings for illustration only.
 * Read guarantees, receipts and crossing orders come from the export. */
function sapphireSight(host, data) {
  "use strict";
  const {eye, board, rooms, shutter, cases, ticks, dwell} = data;
  const find = selector => host.querySelector(selector);
  const value = ([n,d]) => n / d;
  const decimal = (v, places=3) => String(+v.toFixed(places)).replace("-", "−");
  const signed = (v, places) => (v > 0 ? "+" : "") + decimal(v, places);
  const ratio = ([n,d]) => decimal(n) + (d === 1 ? "" : "/" + d);
  const bandText = bands => bands.map(([a,b]) => signed(a)+" to "+signed(b)).join(" and ") || "None";
  const covers = (bands,q) => bands.some(([a,b]) => a <= q && q <= b);
  const fraction = v => (v[0]-eye[0]) / (board[0]-eye[0]);
  const escape = s => s.replaceAll("&","&amp;").replaceAll("<","&lt;").replaceAll(">","&gt;");
  const group = (label, key, choices) =>
    `<div class="bs-${key}" role="group" aria-label="${label}">${choices.map(([id,name]) =>
      `<button type="button" data-bs-${key}="${id}">${name}</button>`).join("")}</div>`;
  const limit = ["The pass boundary","The near opening","The far opening"];
  const halves = [shutter.slits[0][4], shutter.repair];
  const samples = shutter.views.filter(v => v.half === halves[0]);
  const exact = samples.findIndex(v => ratio(v.gear) === ratio(shutter.gear));
  let mode="rig", room=rooms[0], q=cases[0].q, worst=true, half=halves[0], sample=exact;
  let trace=cases[0], tick=30, timer=0, preview=true, plan;

  host.innerHTML=`
    <div class="bs-heading">
      <div><p class="kicker">Bronze Watch &nbsp; / &nbsp; At the signal window</p>
        <h2 id="bronze-sight-title">Can Kit read Ren’s warning?</h2></div>
      ${group("Sight study","mode",[["rig","Two openings"],["dark","One dark tick"],["replay","Crossing replay"]])}
    </div>
    <p class="dek">Ren’s marker travels 1.2 m in one second. Kit needs a clear, lit view of the whole marker for
      <b>${dwell} unbroken ticks</b> (0.2 s). Even touching an edge breaks the read. This study leaves the crossing above unchanged.</p>
    <div class="bs-layout">
      <div class="bs-stage">
        <figure>
          <div class="bs-strip"><span>Plan view · Width ×2</span><b class="bs-now"></b></div>
          <div class="bs-labels" aria-hidden="true"></div>
          <svg class="bs-plan" viewBox="0 0 880 336" role="img" aria-label="Kit looking through shutters at a moving marker">
            <defs>
              <pattern id="bs-grid" width="46" height="46" patternUnits="userSpaceOnUse" x="72" y="30">
                <path d="M0 46V0H46" fill="none" stroke="#89b7a3" opacity=".21"/>
                <path d="M20 23h6m-3 -3v6" stroke="#9ed5b9" opacity=".16"/>
              </pattern>
              <pattern id="bs-hatch" width="8" height="8" patternUnits="userSpaceOnUse">
                <path d="M0 8L8 0" stroke="#694829" stroke-width="2" opacity=".39"/>
              </pattern>
              <linearGradient id="bs-metal">
                <stop stop-color="#ab7846"/><stop offset=".28" stop-color="#f4cf8a"/>
                <stop offset=".82" stop-color="#c39358"/><stop offset="1" stop-color="#895332"/>
              </linearGradient>
            </defs>
            <path d="M0 0H880V336H0Z" fill="url(#bs-grid)"/>
            <path d="M0 168H880" stroke="#92b8ac" stroke-dasharray="4 7" opacity=".67"/>
            <g class="bs-fixture"></g>
            <g class="bs-sightline"></g>
          </svg>
          <div class="bs-measures" aria-hidden="true"></div>
          <figcaption class="bs-caption"></figcaption>
        </figure>
        <div class="bs-playback">
          <button type="button" class="solid bs-play">Play</button>
          <label for="bs-time">Tick <b class="bs-clock"></b> / ${ticks}</label>
          <div class="bs-sources" aria-hidden="true"></div>
          <div class="bs-track">
            <svg viewBox="0 0 ${ticks} 56" preserveAspectRatio="none" aria-hidden="true"></svg>
            <input id="bs-time" type="range" min="0" max="${ticks}" step="1" aria-label="Marker tick">
            <span class="bs-scale" aria-hidden="true"><span>0</span><span>15</span><span>30</span><span>45</span><span>60</span></span>
          </div>
        </div>
        <p class="bs-key mini"></p>
      </div>
      <div class="bs-desk">
        <div data-bs-panel="rig">
          <div class="bs-top"><label for="bs-lean">Kit’s lean</label><b class="bs-amount"></b></div>
          <div class="bs-adjust">
            <button type="button" data-bs-step="-1" aria-label="Lean one step left">−</button>
            <div class="bs-track">
              <svg viewBox="0 0 254 20" preserveAspectRatio="none" aria-hidden="true"></svg>
              <input id="bs-lean" type="range" min="-127" max="127" step="1" value="${q}">
            </div>
            <button type="button" data-bs-step="1" aria-label="Lean one step right">+</button>
          </div>
          <p class="bs-position mini"></p>
          <p class="bs-label">Compare designs</p>
          ${group("Compare designs","room",[["watch","Original"],["half157","Wider opening"],["rail92","92 mm rail"],["rail93","93 mm rail"]])}
          <p class="bs-label">Show gear positions</p>
          ${group("Show gear positions","gear",[["worst","Worst case"],["center","Centered"]])}
          <div class="bs-proof" role="status" aria-atomic="true"></div>
        </div>
        <div data-bs-panel="dark" hidden>
          <h3>One tick without light</h3>
          <p>Kit stands upright. A single shutter sits halfway to the marker. The lamp goes out at tick 30 and returns at 31.</p>
          <p class="bs-label">Distance to each edge</p>
          ${group("Opening half-width","half",halves.map(n => [n,n+" mm"]))}
          <p class="bs-label">Winch setting</p>
          ${group("Winch setting","sample",samples.map((v,i) => [i,i===exact ? ratio(v.gear) : signed(value(v.gear))]))}
          <div class="bs-blackout" role="status" aria-atomic="true"></div>
          <p class="mini">All ${shutter.samples.toLocaleString("en-US")} settings spaced 0.001 apart pass the narrower test.
            Try the exact fraction between its two neighbors, then widen each side by 1 mm.</p>
        </div>
        <div data-bs-panel="replay" hidden>
          <label for="bs-case">Recorded crossing</label>
          <select id="bs-case">${cases.map(c => `<option value="${c.id}">${escape(c.title)}</option>`).join("")}</select>
          <p class="mini">These eight replays use the original openings, centered gears, lean +47 and Oren’s lighter load. The design controls have no effect here.</p>
          <div class="bs-outcome" role="status" aria-atomic="true"></div>
        </div>
      </div>
    </div>
    <details class="bs-details"><summary>Inspect the measurements</summary><div></div></details>`;

  // All measurements are lateral millimetres. The drawing doubles that
  // axis so the projected marker and the difference between jambs are legible.
  const x = panel => 72 + fraction(panel)*736;
  const y = z => 168 + (z-eye[2])*.184;
  const clock = find("#bs-time"), lean = find("#bs-lean");
  const play = find(".bs-play"), planSvg = find(".bs-plan");
  const fixture = find(".bs-fixture"), light = find(".bs-sightline");
  const now = find(".bs-now"), tickText = find(".bs-clock");

  function apparatus() {
    const {u,slits,offsets,left,right} = plan;
    const cy=y(eye[2]+u);
    const side = (xx,yy,sign) => {
      const length = sign < 0 ? yy : 336-yy;
      return `<g transform="translate(${xx} ${yy}) scale(1 ${sign})">
        <path d="M-14 ${length}V6L-8 0H8L14 6V${length}" fill="#193329" stroke="#082d28" stroke-width="5"/>
        <path d="M-10 ${length}V6L-5 1H5L10 6V${length}" fill="url(#bs-metal)"/>
        <rect x="-6" y="30" width="12" height="${length-30}" fill="url(#bs-hatch)"/>
        <path d="M-12 6H12M-12 24H12" stroke="#70482e" stroke-width="3"/>
        <circle cy="15" r="5" stroke="#825330" fill="#ffe0a3"/><path d="M-3 18L3 12" stroke="#895529" stroke-width="2"/>
      </g>`;
    };
    const rail = (limit,sign) => `<g transform="translate(72 ${y(eye[2]+sign*(data.radius+limit))}) scale(1 ${sign})">
      <path d="M-47 0H32L39 7V14H-47Z" fill="#85a99a" stroke="#102f27" stroke-width="2"/>
      <path d="M-47 2H32" stroke="#d2ebcd" stroke-width="3"/><path d="M-39 9H24" stroke="#22493c" stroke-width="4" stroke-dasharray="5 8"/>
      </g>`;
    fixture.innerHTML = `
      <path d="M808 8V328" stroke="#0b3029" stroke-width="24"/>
      <path d="M797 8V328M819 8V328" stroke="#9bbba3" stroke-width="3"/>
      <path d="M808 10V326" stroke="#7a997e" stroke-width="7" stroke-dasharray="3 7"/>
      <path d="M843 120V216l-7 -10m7 10l7 -10" stroke="#b5d2c0" fill="none" stroke-width="2"/>
      ${slits.map((slit,i) => [-1,1].map(sign => side(x(slit),y(slit[2]+offsets[i+1]+sign*slit[4]),sign)).join("")).join("")}
      ${rail(left,-1)}${rail(right,1)}
      <g transform="translate(72 ${cy})">
        <ellipse rx="17" ry="33" fill="#c59b63" stroke="#5a412c" stroke-width="2"/>
        <path d="M-4 -31Q-17 -14-14 6T-3 31Q-7 12 0 0Q-7 -12-4 -31" fill="#885532"/>
        <path d="M-4 -19Q21 0-4 19Q-19 0-4 -19" fill="#ffefd3" stroke="#233e35" stroke-width="2"/>
        <circle r="8" fill="#143c33"/><circle cx="2" cy="-3" r="2" fill="#fff"/>
      </g>`;
    const labels = ["Kit",...slits.map((s,i) => slits.length===1 ? "Shutter" : i ? "Far" : "Near"),"Marker"];
    const parts = [eye,...slits,board];
    find(".bs-labels").innerHTML = parts.map((p,i) => `<span>${labels[i]} <b>${(p[0]-eye[0])/1000} m</b></span>`).join("");
    find(".bs-measures").innerHTML = [signed(u,1),...slits.map(s=>s[4]*2),board[4]*2].map(n=>`<span>${n} mm</span>`).join("");
  }

  // Trace both edge rays, stopping each at the first obstruction. A
  // dashed extension shows where the hidden corner would have been.
  function showTick(t) {
    tick=t;
    const {u,slits,offsets,dark,smoke}=plan;
    const ez=eye[2]+u, mz=board[2]+offsets[0]+board[6]*t;
    const off=dark.some(([a,b]) => a<=t && t<b);
    const dim=off||smoke;
    const beam=dim?"#95aaa1":"#ffda80";
    let blocked=0;
    const rays=[-1,1].map(sign => {
      const corner=mz+sign*board[4];
      const hit=slits.findIndex((p,i)=>Math.abs(ez+(corner-ez)*fraction(p)-p[2]-offsets[i+1])>=p[4]);
      const wall=hit<0?board:slits[hit], xx=x(wall), yy=y(ez+(corner-ez)*fraction(wall));
      if(hit>=0) blocked|=1<<hit;
      return `<path d="M72 ${y(ez)}L${xx} ${yy}" stroke="${beam}" stroke-width="2"/>`+
        (hit<0?"":`<path d="M${xx} ${yy}L808 ${y(corner)}" stroke="#ffae87" stroke-width="2" stroke-dasharray="6 6"/>
          <g transform="translate(${xx} ${yy})"><circle r="9" fill="#8e351f"/>
          <path d="M-4 -4L4 4M4 -4L-4 4" stroke="#fff0c7" stroke-width="3"/></g>`);
    });
    light.innerHTML = `${blocked?"":`<path d="M72 ${y(ez)}L808 ${y(mz-board[4])}V${y(mz+board[4])}Z" fill="${beam}" opacity=".43"/>`}
      ${rays.join("")}
      <g transform="translate(808 ${y(mz)})">
        <rect x="-16" y="-11.04" width="32" height="22.08" rx="2" fill="${beam}" stroke="#744326" stroke-width="2"/>
        <path d="M-8 0L0 -7L8 0L0 7Z" fill="#754329"/><circle r="3" fill="${beam}"/>
      </g>`;
    const where=slits.length===1?"Shutter":blocked===3?"Both openings":blocked===1?"Near edge":"Far edge";
    const state=off?"Lamp out":smoke?"Smoke blocks view":blocked?where+" in the way":"Full marker in view";
    now.textContent=state;
    tickText.textContent=t;
    clock.value=t;
    clock.setAttribute("aria-valuetext",`Tick ${t} of ${ticks}. ${state}.`);
    planSvg.setAttribute("aria-label",`At tick ${t}, Kit looks through ${slits.length===1?"one opening":"two openings"} at a moving marker 8 m away. ${state}.`);
  }

  function verdict(ok,title) {
    return `<h3 class="${ok?"":"miss"}">${title}</h3>`;
  }
  function measures(rows) {
    return `<dl>${rows.map(([k,v])=>`<div><dt>${k}</dt><dd>${v}</dd></div>`).join("")}</dl>`;
  }
  function bar(a,b,top,height,color) {
    return b>a?`<rect x="${a}" y="${top}" width="${b-a}" height="${height}" fill="${color}"/>`:"";
  }
  function pressed(name,selection) {
    const key="data-bs-"+name;
    host.querySelectorAll("["+key+"]").forEach(b=>b.setAttribute("aria-pressed",String(b.getAttribute(key)===String(selection))));
  }

  // The playback time never determines the verdict. The interval endpoints
  // can be fractional, and contacts at either jamb do not count.
  function rig(design,level,adverse) {
    const [u127,n,d,a,b,c,e,start,end,g0,g1,g2,na,nb,nc,ne,ns,nt]=design.poses[level+127];
    const gears=adverse?[g0,g1,g2]:[0,0,0];
    const offsets=[board,...design.slits].map((p,i)=>p[8]*gears[i]);
    return {
      ...design, u:u127/127, clipped:u127!==level*data.reach, offsets, dark:[], smoke:false,
      entry:adverse?[a,b]:[na,nb], exit:adverse?[c,e]:[nc,ne],
      start:adverse?start:ns, end:adverse?end:nt,
      duration:n/d, centered:Math.max(0,nc/ne-na/nb)
    };
  }
  function showRig() {
    const p=rig(room,q,worst);
    const safe=covers(p.bands,q);
    const {clipped}=p;
    const bands=(set,top,color)=>set.map(([a,b])=>bar(a+127,b+127,top,8,color)).join("");
    lean.value=q;
    lean.setAttribute("aria-valuetext",`Lean ${signed(q)}, eye moves ${signed(p.u)} millimetres${clipped?", stopped by rail":""}`);
    find(".bs-amount").textContent=signed(q);
    find(".bs-position").textContent=`Eye ${signed(p.u)} mm${clipped?" at the rail":""} · Right limit ${room.right} mm`;
    find(".bs-adjust svg").innerHTML=bar(0,254,0,20,"#e9ede4")+bands(p.nominal,1,"#af8031")+
      bands(p.bands,11,"#157054")+bar(126.5,127.5,0,20,"#44574e");
    for(const button of host.querySelectorAll("[data-bs-step]"))
      button.disabled=q===Number(button.dataset.bsStep)*127;
    pressed("room",room.id);
    pressed("gear",worst?"worst":"center");
    let note=safe?"This lean works for every allowed shift of the marker and both openings. The reading time can change.":
      covers(p.nominal,q)?"This lean works with the gears centered. A shift in the openings can spoil the read.":
      "Try leaning farther right or widening the near opening.";
    if(room.id==="rail92"||room.id==="rail93") {
      const other=rig(rooms.find(r=>r.id===(room.id==="rail92"?"rail93":"rail92")),q,true);
      note=other.u===p.u?"Both right rails give the same result here. Try +47 to compare the two limits.":
        `With the ${other.right} mm rail, the same lean gives ${decimal(other.duration)} ticks in the worst case. One millimeter changes the result.`;
    }
    find(".bs-proof").innerHTML=verdict(safe,safe?"A read is guaranteed":"No guaranteed read")+
      measures([
        ["Worst case",decimal(p.duration)+" ticks"],["Centered gears",decimal(p.centered)+" ticks"],
        ['<span class="bs-gold">Leans at zero shift</span>',bandText(p.nominal)],
        ['<span class="bs-green">Guaranteed leans</span>',bandText(p.bands)]
      ])+`<p class="mini">${note}</p>`;
    return p;
  }
  function showDark() {
    const s=shutter.views.filter(v=>v.half===half)[sample];
    const slit=shutter.slits[0].slice();
    slit[4]=half;
    const bands=half===shutter.repair?shutter.repaired:shutter.bands;
    const offset=board[8]*value(s.gear);
    pressed("sample",sample);
    pressed("half",half);
    find(".bs-blackout").innerHTML=verdict(s.read,s.read?"A full read fits":"No full read")+
      `<p>At ${sample===exact?ratio(s.gear):signed(value(s.gear))}, the marker runs ${decimal(Math.abs(offset))} mm ${offset<0?"behind":"ahead"}.
      ${s.witness?`Kit can read from tick <b>${decimal(value(s.witness[0]),5)} to ${decimal(value(s.witness[1]),5)}</b>.`:
        "Each glimpse spans 12 ticks, but Kit loses the first instant at 18 and the last at 43. The lamp also cuts out at 30."}</p>
       <p><b>Guaranteed leans</b><br>${bandText(bands)}</p>`;
    return {...rooms[0],...s,u:0,offsets:[offset,0],slits:[slit],dark:shutter.dark,smoke:false};
  }
  function showReplay() {
    const p=rig(rooms[0],trace.q,false);
    const receipt = name => trace.receipts.find(r=>r.name===name);
    const times = name => {
      const r=receipt(name);
      return r?`${decimal(value(r.start))}–${decimal(value(r.end))}`:"No read";
    };
    const rows=[["Ren → Kit",times("Kit")],["Kit → Sela",times("Sela")],["Kit → Oren",times("Oren")]];
    const orders=trace.orders.map(order=>[order.observed?order.observed+" weak":"Either tide",`Sela · ${order.Sela}<br>Oren · ${order.Oren}`]);
    find(".bs-outcome").innerHTML=`<p>${escape(trace.detail)}</p>
      <p class="bs-label">Confirmed reads · ticks per signal</p>${measures(rows)}
      ${verdict(trace.guaranteed,trace.guaranteed?"A plan works on both tides":"No guaranteed crossing")}
      <p>${escape(trace.reason)}</p>${orders.length?measures(orders):""}`;
    return {...p, dark:trace.dark, smoke:trace.smoke.reduce((a,b)=>a+b,0)>=128,
      witness:receipt("Kit")?[receipt("Kit").start,receipt("Kit").end]:null};
  }

  function timeline() {
    const {u,slits,offsets,entry,exit,dark,witness,smoke}=plan;
    const a=value(entry), b=value(exit);
    const names=mode==="rig"?["Near","Far","Both"]:["Fits","Light","Lit view"];
    find(".bs-sources").innerHTML=names.map(s=>`<span>${s}</span>`).join("");
    const gap=(top,h)=>dark.map(([lo,hi])=>bar(lo,hi,top,h,"#102f29")).join("");
    let tracks=[0,20,40].map(top=>bar(0,ticks,top,16,"#dde3db")).join("");
    if(mode==="rig") {
      // Individual rows illustrate the time the marker fits each opening.
      // The common interval below uses the published, exact limits.
      slits.forEach((slit,i)=>{
        const d=fraction(slit), speed=d*board[6];
        const gap=slit[2]+offsets[i+1]-((1-d)*(eye[2]+u)+d*(board[2]+offsets[0]));
        const room=slit[4]-d*board[4];
        tracks+=bar(Math.max(0,(gap-room)/speed),Math.min(ticks,(gap+room)/speed),i*20,16,"#659887");
      });
    } else {
      tracks+=bar(a,b,0,16,"#659887")+bar(0,ticks,20,16,smoke?"#102f29":"#659887")+gap(20,16);
    }
    if(!smoke) tracks+=bar(a,b,40,16,"#e5b25f")+gap(40,16);
    if(witness) tracks+=bar(value(witness[0]),value(witness[1]),44,8,"#155e4a");
    find(".bs-playback svg").innerHTML=tracks;
    const key=smoke?"Smoke obscures the whole pass.":a>=b?"The openings never clear together.":"Gold shows the lit view through every opening.";
    find(".bs-key").textContent=key+(witness?" Green marks a 12-tick read.":"")+" Playback runs at ⅙ speed.";
  }

  function refresh() {
    pause();
    pressed("mode",mode);
    for(const panel of host.querySelectorAll("[data-bs-panel]")) panel.hidden=panel.dataset.bsPanel!==mode;
    plan=mode==="rig"?showRig():mode==="dark"?showDark():showReplay();
    const {slits,offsets,entry,exit,start,end,dark,smoke}=plan;
    const a=value(entry), b=value(exit);
    const range=a<b?`Fits between ticks ${decimal(a,4)} and ${decimal(b,4)}`:"No overlap";
    const widths=slits.map(p=>p[4]*2+" mm").join(" and ");
    const gears=slits.map((_,i)=>signed(offsets[i+1])+" mm").join(" and ");
    const caption=mode==="dark"?`The ${widths} opening leaves ${decimal(dark[0][0]-a,4)} ticks before the outage and ${decimal(b-dark[0][1],4)} after it.`:
      mode==="replay"?`Kit’s view of Ren’s sign. ${smoke?"Smoke hides the marker.":dark.length?"The lamp goes out from tick "+dark[0].join(" to ")+".":"The lamp stays on throughout."}`:
      `${worst?"Worst case":"Centered gears"} · Near ${signed(offsets[1])} mm · Far ${signed(offsets[2])} mm · Marker ${signed(offsets[0])} mm`;
    find(".bs-caption").innerHTML=`<strong>${range}</strong><span>${caption}</span>`;
    timeline();
    const exactTimes=mode==="dark"?"Both limits come from the single opening.":
      `${limit[start]} sets the entry limit. ${limit[end]} sets the exit limit.`;
    const detail=mode==="dark"?
      `The winch setting ranges from −1 to +1 and moves the marker up to ${board[8]} mm either way.
       A read must start before tick 18 or from tick 31 onward to avoid the dark. With the narrower shutter at ${ratio(shutter.gear)},
       every possible start falls strictly between 18 and 31. Rounding the setting to a thousandth hides that miss.`:
      mode==="rig"?
      `The lean control covers ${data.reach} mm in ${lean.max} steps either way.
       Kit’s head has a radius of ${data.radius} mm. The right rail limits eye travel to ${plan.right} mm.
       The marker and openings can each shift independently by up to ${board[8]}, ${slits[0][8]} and ${slits[1][8]} mm respectively.
       Each stays at its chosen offset for the pass. The worst case shows one setting that leaves the least time.`:
      `Smoke readings of ${trace.smoke.join(", ")} total ${trace.smoke.reduce((m,n)=>m+n,0)}. At 128, smoke blocks the view.
       Each signal has its own 60-tick clock. After reading Ren’s marker, Kit raises a separate board.
       Sela and Oren need the warning by beat 1 unless the same routes work on either tide.`;
    find(".bs-details div").innerHTML=`<p>The marker is ${board[4]*2} mm wide and moves ${board[6]} mm per tick.
      The ${slits.length===1?"opening is":"openings are"} ${widths} wide. Gear play shifts ${slits.length===1?"it":"them"} by ${gears}.
      The eye is ${signed(plan.u)} mm from upright. Positive shifts are to Kit’s right, down the drawing.
      The two rays run to the marker’s edges. Dashes extend a blocked ray.</p>
      <p>${exactTimes} Entry is at ${ratio(entry)} ticks and exit at ${ratio(exit)} ticks.
      ${a>=b?"The limits leave no common view.":"The marker touches an edge at each limit, so neither instant counts."}
      ${detail}</p>`;
    apparatus();
    showTick(tick);
  }

  function pause() {
    if(!timer) return;
    clearInterval(timer);
    timer=0;
    play.textContent="Play";
  }
  play.addEventListener("click",()=>{
    if(timer) return pause();
    if(preview||tick===ticks) showTick(0);
    preview=false;
    play.textContent="Pause";
    timer=setInterval(()=>{
      if(document.hidden||host.closest("[hidden]")) return pause();
      showTick(tick+1);
      if(tick===ticks) pause();
    },100);
  });
  clock.addEventListener("input",()=>{pause();preview=false;showTick(clock.valueAsNumber)});
  lean.addEventListener("input",()=>{q=lean.valueAsNumber;refresh()});
  host.addEventListener("click",event=>{
    const b=event.target.closest("button");
    if(!b||b===play) return;
    const d=b.dataset;
    if(d.bsMode) mode=d.bsMode;
    if(d.bsStep) q+=Number(d.bsStep);
    if(d.bsRoom) room=rooms.find(r=>r.id===d.bsRoom);
    if(d.bsGear) worst=d.bsGear==="worst";
    if(d.bsHalf) half=Number(d.bsHalf);
    if(d.bsSample) sample=Number(d.bsSample);
    refresh();
  });
  // The original Watch exercise listens for changes on its whole section.
  host.addEventListener("change",event=>{
    event.stopPropagation();
    if(event.target.id==="bs-case") {
      trace=cases.find(c=>c.id===event.target.value);
      refresh();
    }
  });
  document.addEventListener("visibilitychange",()=>{if(document.hidden) pause()});
  refresh();
  return pause;
}
