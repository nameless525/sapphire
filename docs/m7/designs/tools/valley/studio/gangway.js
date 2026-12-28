// Privileged Studio replay. Selecting a hold selects one checked history.
// Only departures through the current tick are given to the pose sampler.
function sapphireGangway(root) {
  "use strict";
  const data=sapphireGangwayData;
  const {queues,plain,duration,clear,hz,step}=data;
  const latest=plain[plain.length-1][1];
  const people=queues.flatMap((line,side)=>line.map(([id,ready,due,lag],j)=>
    ({id,side,j,ready,due,lag}))).sort((a,b)=>a.id-b.id);
  const person=id=>people[id-1];
  const ticket=id=>`<span class="gangway-ticket gangway-${person(id).side}" role="img" aria-label="Ticket ${id}">${id}</span>`;
  const lag=people[0].lag;
  const direction=id=>person(id).side ? "west" : "east";
  const ticks=n=>n+" tick"+(n===1 ? "" : "s");

  root.innerHTML=`
    <div class="intro">
      <div>
        <p class="kicker">The quay &nbsp; / &nbsp; Gangway</p>
        <h1 id="gangway-title">One tick changes the crossing</h1>
        <p class="dek">Four travelers share a narrow gangway. Request an 8.8-second closure and see who can still leave on time.</p>
      </div>
      <div class="gangway-compare">
        <p class="kicker">Compare requests</p>
        <div class="gangway-presets" role="group" aria-label="Compare requests at the same playback tick">
          <button type="button" value="">No hold</button>
          <button type="button" value="264">Tick 264</button>
          <button type="button" value="265">Tick 265</button>
        </div>
      </div>
    </div>

    <div class="gangway-layout">
      <div class="gangway-stage">
        <figure>
          <canvas class="gangway-scene" role="img" aria-label="Four ticket holders on a wooden gangway between two stone quays"></canvas>
          <div class="gangway-camera">
            <label>View
              <select class="gangway-view">
                <option value="0">Full span</option>
                ${people.map(p=>`<option value="${p.id}">Follow ${p.id}</option>`).join("")}
              </select>
            </label>
            <span class="gangway-contact"></span>
            <label class="gangway-orbit">Orbit
              <input type="range" min="-46" max="46" step="1" value="-20" aria-label="Orbit the gangway in degrees">
              <span></span>
            </label>
          </div>
          <figcaption class="gangway-caption"><strong></strong><span></span></figcaption>
        </figure>
        <div class="gangway-playback">
          <button type="button" class="gangway-play solid">Play</button>
          <button type="button" class="gangway-step" aria-label="Previous tick">←</button>
          <button type="button" class="gangway-step" aria-label="Next tick">→</button>
          <select class="gangway-rate" aria-label="Playback speed">
            <option value=".25">¼×</option><option value=".5">½×</option>
            <option value="1" selected>1×</option><option value="2">2×</option><option value="4">4×</option>
          </select>
          <button type="button" class="gangway-live" aria-describedby="gangway-live-help"></button>
          <div class="gangway-time"><span></span> <span></span></div>
        </div>
        <div class="gangway-chart">
          <div class="gangway-keys" aria-hidden="true"></div>
          <div class="gangway-track">
            <svg aria-hidden="true" preserveAspectRatio="none"></svg>
            <input type="range" min="0" step="1" aria-label="Playback tick">
          </div>
        </div>
        <div class="gangway-jumps" role="group" aria-label="Jump to a recorded event"></div>
        <p class="mini" id="gangway-live-help">Restart without a hold, then press <b>Hold now</b> by tick ${latest}. Each bar spans ${clear} ticks from departure to clearance. Gold marks the closure.</p>
      </div>

      <aside class="gangway-desk" aria-label="Choose a request and inspect the resulting departures">
        <div class="gangway-choice">
          <p class="kicker">Player hold &nbsp; / &nbsp; ${duration} ticks</p>
          <div class="gangway-heading"><h2>Request tick</h2><strong></strong></div>
          <div class="gangway-adjust">
            <button type="button" aria-label="Request one tick earlier">−</button>
            <input type="range" min="-1" max="${latest}" step="1" value="265" aria-label="Request a hold at this tick">
            <button type="button" aria-label="Request one tick later">+</button>
          </div>
          <div class="gangway-result" aria-live="polite" aria-atomic="true">
            <p></p>
            <dl>
              <div><dt>Close</dt><dd></dd></div>
              <div><dt>Reopen</dt><dd></dd></div>
            </dl>
          </div>
        </div>
        <div class="gangway-ledger">
          <p class="kicker">Studio &nbsp; / &nbsp; Whole replay</p>
          <h2>Departure order</h2>
          <table aria-label="Tickets in departure order, legal start window, actual departure and ticks left before the deadline">
            <thead><tr><th scope="col">Ticket</th><th scope="col">Window</th><th scope="col">Start</th><th scope="col">Spare</th></tr></thead>
            <tbody></tbody>
          </table>
          <p class="mini">Each window sets the earliest and latest departure, in ticks. Select a start to follow that traveler.</p>
        </div>
      </aside>
    </div>

    <details class="gangway-reading">
      <summary>Inspect the foot plants and queue movement</summary>
      <div>
        <table aria-label="Current body position in metres and stance of each foot">
          <thead><tr><th scope="col">Ticket</th><th scope="col">x (m)</th><th scope="col">z (m)</th><th scope="col">Left</th><th scope="col">Right</th></tr></thead>
          <tbody>${people.map(p=>`<tr><th scope="row">${p.id}</th><td></td><td></td><td></td><td></td></tr>`).join("")}</tbody>
        </table>
        <div>
          <p>The west gate sits at x = 0 m and the east gate at 9.6 m. The two queues curve into a single lane. A follower reacts after ${lag} ticks and takes ${step} ticks to move up one place.</p>
          <p>At ${hz} ticks a second, a planted foot keeps its position and heading as the body turns. Clearance permits a change of direction. The front traveler in each queue walks ${step/2} more ticks to come to rest.</p>
          <p>Drag the view to orbit. The tracking camera hides the near rail. Clothing, scenery and upper-body motion illustrate the trace. The replay gives no assurance of full-body collision clearance.</p>
        </div>
      </div>
    </details>

    <section class="gangway-proof" aria-labelledby="gangway-proof-title">
      <p class="kicker">Evidence &nbsp; / &nbsp; The longest guaranteed hold</p>
      <h2 id="gangway-proof-title">Why one more tick fails</h2>
      <p class="dek">A gate that can change the order handles a hold of <b>${duration} ticks</b> at any request time. The strongest fixed order guarantees <b>${Math.max(...data.attacks.map(a=>a.limit))} ticks</b>, even when the gate can change departure times.</p>
      <div class="gangway-proof-grid">
        <div>
          <h3>Pick a departure order</h3>
          <p class="mini">Each queue keeps its own order. The times show the longest hold each sequence can always handle.</p>
          <div class="gangway-orders" role="group" aria-label="All six possible departure orders">
            ${data.attacks.map(({order,limit},i)=>{
              const desc=limit===null ? "Impossible" : limit===0 ? "No hold" : ticks(limit);
              return `<button type="button" value="${i}" aria-label="${order.join(", ")}. ${desc}">
                <span>${order.map(ticket).join("")}</span>${desc}</button>`;
            }).join("")}
          </div>
        </div>
        <div class="gangway-attack" aria-live="polite" aria-atomic="true">
          <p class="kicker">Adversary &nbsp; / &nbsp; ${duration+1} ticks</p>
          <h3></h3><p></p>
          <table aria-label="Earliest possible departure after an adversarial hold">
            <thead><tr><th scope="col">Ticket</th><th scope="col">Earliest</th><th scope="col">Due by</th><th scope="col">Result</th></tr></thead>
            <tbody></tbody>
          </table>
        </div>
      </div>
      <p class="gangway-reason">The adversary waits for the first departure, then requests a hold one tick later. A follower needs at least ${step+lag} ticks to set off in the same direction. Reversing direction takes ${clear}. Starting later can only delay the others. Every order misses a deadline, even if the gate chooses the rest of the order after the request.</p>
      <details>
        <summary>What the guarantee covers</summary>
        <p>There are two queues of two travelers and a single optional hold. The player wins ties with departures. A request immediately blocks new starts. The closure clock begins once the last person already admitted clears the gangway. The request window ends at the last departure.</p>
        <p>The replay stores the no-hold run and all ${latest+1} request ticks for this policy at the maximum duration. The independent check considers waiting and both available queue heads at every eligible tick. A shorter closure can always be followed by waiting out the difference.</p>
        <p>The fixed-order limits allow waiting and retiming. “No hold” means only uninterrupted departures work. “Impossible” means a deadline fails even without a hold. The ${duration+1}-tick table shows lower bounds through the first failure. It never animates an invalid trip.</p>
      </details>
      <p class="mini">Privileged Studio preview only. This trial issues no crossing grants and writes nothing to a save.</p>
    </section>`;

  const $=name=>root.querySelector(".gangway-"+name);
  const all=name=>Array.from(root.querySelectorAll(".gangway-"+name));
  const presets=all("presets button"), view=$("view"), orbit=$("orbit input");
  const play=$("play"), live=$("live"), [prev,next]=all("step"), speed=$("rate");
  const timeline=$("track input"), [stamp,count]=all("time span"), jumps=$("jumps");
  const request=$("adjust input"), [less,more]=all("adjust button"), [close,open]=all("result dd");
  const ledger=$("ledger tbody"), canvas=$("scene"), render=sapphireGangwayScene(canvas);
  const poseRows=all("reading tbody tr"), reading=$("reading"), orders=all("orders button");
  const title=$("caption strong"), note=$("caption span"), contact=$("contact");
  const route=actor=>({waiting:"waiting",step:"moving up",cross:"walking "+direction(actor.ticket),arrived:"at rest"})[actor.phase];
  const foot=f=>f.planted ? "Planted" : "Lifted";
  let tick=420, asked, begin, end, launches, last, walkers, actors, animation=null;


  function chooseOrder(index) {
    orders.forEach((b,i)=>b.setAttribute("aria-pressed",String(i===index)));
    const {order,earliest}=data.attacks[index];
    const missed=earliest.length-1, id=order[missed];
    const late=earliest[missed]-person(id).due;
    $("attack h3").textContent="Ticket "+id+" misses by "+ticks(late);
    $("attack h3+p").textContent=`Ticket ${order[0]} leaves at ${earliest[0]}. The player asks at ${earliest[0]+1}. After clearance at ${earliest[0]+clear}, the gate stays closed until ${earliest[0]+clear+duration+1}.`;
    $("attack tbody").innerHTML=earliest.map((at,i)=>{
      const p=person(order[i]);
      return `<tr><th scope="row">${ticket(p.id)}</th><td>${at}</td><td>${p.due}</td><td>${at>p.due ? "Late" : "In time"}</td></tr>`;
    }).join("");
  }

  function requestNote() {
    if(asked===null) return "The gate sends both east-bank travelers first. Compare ticks 264 and 265 to see when ticket 4 loses that place.";
    if(asked<=plain[0][1]) return "Your hold precedes the first departure. Everyone waits for the gate to reopen.";
    if(asked<=plain[1][1]) return (asked===plain[1][1] ? "Your hold wins the tie with ticket 4. " : "Your hold stops ticket 4. ")+
      "Tickets 1 and 3 go next. Ticket 4 leaves exactly on deadline.";
    if(asked<=plain[2][1]) return (asked===plain[1][1]+1 ? "Ticket 4 left one tick before your request. " : "Ticket 4 has already left. ")+
      "Both east-bank travelers clear before the hold begins.";
    return "Ticket 1 has already followed the two east-bank travelers. Only ticket 3 remains to leave after the hold.";
  }

  function caption(through) {
    if(tick===last) return ["All across","All four travelers left inside their windows and have reached their places on the far banks."];
    if(asked!==null && tick>=asked && tick<begin) {
      const id=launches[through-1][0];
      return ["Clearing the span",`Your request stops new departures. Ticket ${id} must clear the gangway before the closure starts at tick ${begin}.`];
    }
    if(asked!==null && tick>=begin && tick<end) {
      return ["Gate closed",`The gangway is clear. Ticket ${launches[through][0]} can leave when the gate reopens at tick ${end}.`];
    }
    if(!through) return ["Two queues","Tickets 1 and 3 wait on the west bank. Tickets 2 and 4 wait on the east bank."];
    const [id,at]=launches[through-1];
    const actor=actors[id-1];
    const follower=actors.find(a=>a.phase==="step");
    if(follower) return ["Moving up",`Ticket ${follower.ticket} takes one step forward after a ${lag}-tick delay. Ticket ${id} leads the way ${direction(id)}.`];
    if(tick>=at+clear) return ["Final steps","The gangway is clear. The front traveler walks the last stretch on the quay."];
    if(through===launches.length) return ["Last departure",`Ticket ${id} set off at tick ${at}, ${person(id).due===at ? "exactly on deadline" : "with "+ticks(person(id).due-at)+" to spare"}.`];
    if(tick===end) return ["Gate reopens",`Ticket ${id} leaves as the hold ends. The next departure is ticket ${launches[through][0]}.`];
    const paired=through>1 && launches[through-2][1]+clear>tick;
    if(paired) return ["Traveling together",`Ticket ${id} follows ticket ${launches[through-2][0]} ${direction(id)}. Opposing traffic must wait until tick ${at+clear}.`];
    return [actor.dx>0 ? "Heading east" : "Heading west",`Ticket ${id} left at tick ${at}. A traveler from the other side can enter no earlier than tick ${at+clear}.`];
  }

  let idleView=null;
  function draw() {
    const focus=Number(view.value);
    const angle=Number(orbit.value);
    // During a long closure only the playhead and time need updating.
    const moving=actors.filter(a=>a.phase==="cross"||a.phase==="step").length;
    const key=moving ? null : [focus,angle,canvas.clientWidth,canvas.clientHeight,
      window.devicePixelRatio,...actors.map(a=>a.x)].join();
    if(key && key===idleView) return;
    idleView=key;
    $("orbit span").textContent=angle+"°";
    render(actors,focus,angle);
    const actor=actors[focus-1];
    let desc;
    if(actor) {
      const [l,r]=actor.feet.map(foot);
      contact.textContent="Left "+l.toLowerCase()+" · Right "+r.toLowerCase();
      desc=`Following ticket ${focus}, ${route(actor)}. ${contact.textContent}.`;
    } else {
      contact.textContent=moving ? moving+" walking" : "All standing";
      desc=actors.map(a=>"Ticket "+a.ticket+" "+route(a)+".").join(" ");
    }
    canvas.setAttribute("aria-label",desc);
  }

  function display(index) {
    tick=Math.min(index,last);
    timeline.value=String(tick);
    prev.disabled=tick===0;
    next.disabled=tick===last;
    count.textContent="Tick "+tick+"/"+last;
    stamp.textContent=(tick/hz).toFixed(2)+" s";
    const through=launches.filter(([,t])=>t<=tick).length;
    if(!walkers[through]) walkers[through]=sapphireMakeWalk(queues,launches.slice(0,through));
    actors=people.map(p=>walkers[through](p.side,p.j,tick));
    const [label,detail]=caption(through);
    if(title.textContent!==label) title.textContent=label;
    if(note.textContent!==detail) note.textContent=detail;
    timeline.setAttribute("aria-valuetext",`Tick ${tick}. ${label}. ${detail}`);
    const active=tick<=latest && (asked===null || tick<asked);
    if(live.textContent!==(active ? "Hold now" : "Restart")) {
      live.textContent=active ? "Hold now" : "Restart";
      live.setAttribute("aria-label",active ? "Hold now" : "Restart playback without a hold");
    }
    for(const b of jumps.children) {
      if(Number(b.value)===tick) b.setAttribute("aria-current","step");
      else b.removeAttribute("aria-current");
    }
    if(reading.open) poseRows.forEach(({cells},i)=>{
      const a=actors[i];
      cells[1].textContent=a.x.toFixed(3);
      cells[2].textContent=a.z.toFixed(3);
      cells[3].textContent=foot(a.feet[0]);
      cells[4].textContent=foot(a.feet[1]);
    });
    draw();
  }

  function pause() {
    if(animation!==null) cancelAnimationFrame(animation);
    animation=null;
    play.textContent=tick===last ? "Replay" : "Play";
  }
  function seek(index) {display(index);pause();}
  function run() {
    if(tick===last) display(0);
    const from=tick, start=performance.now();
    play.textContent="Pause";
    function frame(now) {
      const elapsed=Math.max(0,now-start)*Number(speed.value);
      const index=Math.min(last,from+Math.floor(elapsed*hz/1000));
      if(index!==tick) display(index);
      if(tick===last) pause();
      else animation=requestAnimationFrame(frame);
    }
    animation=requestAnimationFrame(frame);
  }

  function track() {
    const graph=$("track svg");
    graph.setAttribute("viewBox",`0 0 ${last} 64`);
    const band=asked===null ? "" : `<rect x="${begin}" width="${duration}" height="64" fill="#efcd83"></rect>
      <rect x="${asked}" width="6" height="64" fill="#9c6523"></rect>`;
    graph.innerHTML=band+launches.map(([id,t],i)=>
      `<rect x="${t}" y="${4+i*16}" width="${clear}" height="9" fill="${person(id).side ? "#ad4e2c" : "#197359"}"></rect>`).join("");
    $("keys").innerHTML=launches.map(([id])=>ticket(id)).join("");
    const events=asked===null ?
      launches.map(([id,t])=>[t,"Ticket "+id]) : [[asked,"Request"],[begin,"Close"],[end,"Reopen"]];
    jumps.replaceChildren(...[[0,"Start"],...events,[last,"End"]].map(([at,text])=>{
      const b=document.createElement("button");
      b.type="button"; b.value=String(at); b.textContent=text;
      b.setAttribute("aria-label",text+", tick "+at);
      b.addEventListener("click",()=>seek(at));
      return b;
    }));
  }

  function choose(at,index=tick) {
    asked=at;
    const selected=at===null ? null : data.runs.find(r=>r.through>=at);
    launches=selected ? selected.launches : plain;
    begin=selected ? selected.begin : null;
    end=selected ? begin+duration : null;
    last=Math.max(...launches.map(([id,t])=>t+data.travel[id]));
    walkers=[];
    presets.forEach(b=>b.setAttribute("aria-pressed",String(b.value===(at===null ? "" : String(at)))));
    request.value=at===null ? "-1" : String(at);
    $("heading strong").textContent=selected ? String(at) : "None";
    request.setAttribute("aria-valuetext",selected ? "Tick "+at : "No request. Adjust to add a hold.");
    less.disabled=at===null; more.disabled=at===latest;
    close.textContent=selected ? String(begin) : "—";
    open.textContent=selected ? String(end) : "—";
    $("result p").textContent=requestNote();
    ledger.innerHTML=launches.map(([id,start])=>{
      const {ready,due}=person(id);
      return `<tr>
        <th scope="row">${ticket(id)} <span role="img" aria-label="Heading ${direction(id)}">${person(id).side ? "←" : "→"}</span></th>
        <td>${ready}–${due}</td>
        <td><button type="button" value="${start}" aria-label="Follow ticket ${id} from tick ${start}">${start}</button></td>
        <td>${due-start}</td></tr>`;
    }).join("");
    all("ledger button").forEach((b,i)=>b.addEventListener("click",()=>{
      view.value=String(launches[i][0]);
      seek(Number(b.value));
      canvas.scrollIntoView({block:"nearest"});
      view.focus({preventScroll:true});
    }));
    timeline.max=String(last);
    track();
    seek(index);
  }

  presets.forEach(b=>b.addEventListener("click",()=>choose(b.value==="" ? null : Number(b.value))));
  // The first slider stop turns the hold off. A request at zero is a
  // different history, and must remain reachable with the plus button.
  function adjust(delta) {
    const at=Number(request.value)+delta;
    choose(at<0 ? null : at);
  }
  less.addEventListener("click",()=>adjust(-1));
  more.addEventListener("click",()=>adjust(1));
  request.addEventListener("input",()=>adjust(0));
  orders.forEach((b,i)=>b.addEventListener("click",()=>chooseOrder(i)));
  prev.addEventListener("click",()=>seek(tick-1));
  next.addEventListener("click",()=>seek(tick+1));
  play.addEventListener("click",()=>animation===null ? run() : pause());
  speed.addEventListener("change",()=>{if(animation!==null){pause();run();}});
  live.addEventListener("click",()=>{
    if(tick<=latest && (asked===null || tick<asked)) {
      const resume=animation!==null;
      choose(tick);
      if(resume) run();
    } else {
      choose(null,0);
      run();
    }
  });
  timeline.addEventListener("pointerdown",pause);
  timeline.addEventListener("input",()=>seek(Number(timeline.value)));
  reading.addEventListener("toggle",()=>display(tick));
  view.addEventListener("change",draw);
  orbit.addEventListener("input",draw);
  let down, initial;
  canvas.addEventListener("pointerdown",e=>{
    if(e.button!==0 || !e.isPrimary) return;
    down=e.clientX; initial=Number(orbit.value);
    canvas.setPointerCapture(e.pointerId);
  });
  canvas.addEventListener("pointermove",e=>{
    if(!e.isPrimary || !canvas.hasPointerCapture(e.pointerId)) return;
    orbit.value=String(Math.round(initial+(e.clientX-down)*.48));
    draw();
  });
  document.addEventListener("visibilitychange",()=>{if(document.hidden) pause();});
  choose(265);
  chooseOrder(data.attacks.findIndex(a=>a.order.join("")==="2134"));
  new ResizeObserver(draw).observe(canvas);
  return pause;
}
