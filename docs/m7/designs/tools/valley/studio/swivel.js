// Two synchronized views of the same 24 knots. The chart uses analytic
// distances in 3D, never screen pixels or the visual shell of a character.
function sapphireArmStudy(root,geometryTools,jump) {
  "use strict";
  const {raster,geometry,add,delta,unit,cross,poses}=geometryTools;
  const {trace,gaps_mm:gaps}=sapphireSwivel;
  const {knots,shoulder,wrist,neutral}=trace;
  const take=sapphireInn.takes[0].frames[knots[0].tick];
  const resident=poses[take.actors[1]];
  const first=knots[0].tick, last=knots[knots.length-1].tick;
  const examples=[[104,"Start turning"],[107,"Reactive stop"],[108,"Last clear rest"],
                  [113,"Closest pass"],[125,"Ready for either choice"]];
  const outcomes=["Hold still","Turn the elbow"];
  root.innerHTML=`
    <div class="intro">
      <div>
        <p class="kicker">The inn &nbsp; / &nbsp; A closer look</p>
        <h2 id="swivel-title">When is it too late to move?</h2>
        <p class="dek">A small brass tip sweeps past the resident’s arm during the pause. Both hands stay on the cup. Only the right elbow has room to move.</p>
      </div>
      <label class="swivel-angle">Tilt both views <input type="range" min="-38" max="38" value="0"><span></span></label>
    </div>
    <div class="swivel-pair">
      ${outcomes.map((s,i)=>`
        <figure>
          <figcaption><h3>${s}</h3><strong></strong></figcaption>
          <canvas role="img" aria-label="${s}. The gold ring follows the tip, including when it passes behind the arm."></canvas>
          <p>${i===0 ? "Fixed right arm" : "Planned swivel"} <span></span></p>
        </figure>`).join("")}
    </div>
    <div class="swivel-slots">
      <div>
        <div class="swivel-bar">
          <button type="button" class="swivel-play solid">Play ⅛×</button>
          <b class="swivel-stamp"></b>
          <button type="button" class="swivel-jump">See full pose ↑</button>
        </div>
        <div class="swivel-graph">
          <span>mm</span>
          <canvas role="img" aria-label="Gap to the obstacle. The fixed arm dips below zero. The planned arm stays above 11.5 mm at all 24 samples."></canvas>
          <input type="range" min="${first}" max="${last}" step="1" value="113" aria-label="Frame of the elbow comparison">
        </div>
        <div class="swivel-beats">
          ${examples.map(([t,s])=>`<button type="button" value="${t}">${t} · ${s}</button>`).join("")}
        </div>
      </div>
      <div class="swivel-explain">
        <p class="kicker">Frame <span></span> &nbsp; / &nbsp; 60 per second</p>
        <h3></h3><p></p>
        <dl>
          <div><dt>Swivel speed</dt><dd></dd></div>
          <div><dt>Shoulder torque</dt><dd></dd></div>
          <div><dt>Elbow torque</dt><dd></dd></div>
        </dl>
      </div>
    </div>
    <details>
      <summary>How far can the arm turn in one frame?</summary>
      <p>At frame 108 the resting arm still has 1.69 mm of space. Even an acceleration of 10,800°/s² from rest buys just 1.5° in the next 1/60 second. A point nine tenths of the way from wrist to elbow would already cut into the planner’s tapered clearance envelope by more than 1 mm.</p>
      <p>The one-step planner stops earlier, at frame 107. Its conservative check cannot find a safe next move. The path that looks ahead starts accelerating at 104 and needs four speed changes. The arm returns to its starting pose at rest before the resident decides whether to take the cup.</p>
      <p>Both drawings show a test obstacle of radius 17 mm and two round-ended arm segments of radii 43 and 38 mm. The ring marks the tip even when it is hidden. The traces show the signed gap at recorded frames. A separate continuous check covers the motion between them with a thicker forearm near the elbow. The support readout above uses each foot’s recomputed forces.</p>
    </details>`;
  const $=s=>root.querySelector(s), all=s=>[...root.querySelectorAll(s)];
  const slider=$(".swivel-graph input"), tilt=$(".swivel-angle input"), play=$(".swivel-play");
  const graph=$(".swivel-graph canvas"), stamps=all("figcaption strong");
  const tones=["#a64525","#176653"];
  const dot=(x,y)=>x[0]*y[0]+x[1]*y[1]+x[2]*y[2];
  // View along the forearm/gap plane at the closest approach. Use one
  // camera and one scale so an elbow displacement has the same sign in both.
  const fore=unit(delta(neutral,wrist));
  const u=unit(add(fore,unit(delta(shoulder,wrist)),.48));
  const hit=delta(knots[113-first].ball,wrist);
  const normal=unit(cross(u,add(hit,fore,-dot(hit,fore))));
  const sky=unit(cross(normal,u));
  const cupAxis=[take.yaw[0],0,-take.yaw[1]];
  // Fit every knot and every corner of the cup, once per tilt. Sharing
  // the fit avoids camera movement during playback and clips no shoulder.
  const extent=[[shoulder,.043],[wrist,.038],[neutral,.043]];
  for (const k of knots) extent.push([k.ball,trace.ball_radius_m],[k.elbow,.043]);
  const [a,b,c]=sapphireInn.item.half_extent_m;
  for (const x of [-a,a]) for (const y of [-b,b]) for (const z of [-c,c])
    extent.push([add(trace.cup,[cupAxis[0]*x-cupAxis[2]*z,y,cupAxis[2]*x+cupAxis[0]*z]),0]);
  const fits=new Map();
  function fit(angle) {
    if (fits.has(angle)) return fits.get(angle);
    const a=angle*Math.PI/180;
    const v=add(sky.map(c=>c*Math.cos(a)),normal,Math.sin(a));
    let lo=Infinity, hi=-Infinity;
    for (const [p,r] of extent) {
      const h=dot(delta(p,wrist),v);
      lo=Math.min(lo,h-r);
      hi=Math.max(hi,h+r);
    }
    const result={v,z:cross(u,v),height:(hi-lo)*1.19,center:(hi+lo)*.5};
    fits.set(angle,result);
    return result;
  }
  let index=Number(slider.value)-first, animation=null;

  function prepare(canvas,ratio) {
    const w=canvas.clientWidth, h=canvas.clientHeight;
    if (!w || !h) return;
    if (canvas.width!==w*ratio || canvas.height!==h*ratio) {
      canvas.width=w*ratio;
      canvas.height=h*ratio;
    }
    const ctx=canvas.getContext("2d");
    ctx.setTransform(ratio,0,0,ratio,0,0);
    ctx.clearRect(0,0,w,h);
    return {ctx,w,h};
  }

  function closeup(canvas,arm) {
    const mesh=raster();
    let v,z,scale,dx,dy;
    function project(p) {
      const x=p[0]-wrist[0], y=p[1]-wrist[1], d=p[2]-wrist[2];
      return [dx + 2*scale*(x*u[0]+y*u[1]+d*u[2]),
              dy - 2*scale*(x*v[0]+y*v[1]+d*v[2]),
              2*scale*(x*z[0]+y*z[1]+d*z[2])];
    }
    function xy(p) {
      const q=project(p);
      return [q[0]/2,q[1]/2];
    }
    const {profile,ball,box,grasp,circles}=geometry(project,mesh.triangle);
    return ()=>{
      const screen=prepare(canvas,2);
      if (!screen) return;
      const {ctx,w,h}=screen;
      const camera=fit(Number(tilt.value));
      v=camera.v;
      z=camera.z;
      scale=Math.min(w/.64,h/camera.height);
      dx=w-2*scale*.145;
      dy=h+2*scale*camera.center;
      const limb=arm ? 0x318778 : 0xc8653f;
      const knot=knots[index];
      const elbow=arm ? knot.elbow : neutral;
      function capsule(start,end,r,color) {
        const d=delta(end,start), axis=unit(d);
        const tangent=unit(cross(axis,Math.abs(axis[2])>.95 ? [1,0,0] : [0,0,1]));
        profile(start,axis,tangent,[[0,r],[Math.hypot(...d),r]],color,circles[16]);
        ball(start,r,color,true);
        ball(end,r,color,true);
      }
      mesh.begin(canvas.width,canvas.height);
      capsule(shoulder,elbow,trace.radii_m[0],limb);
      capsule(wrist,elbow,trace.radii_m[2],arm ? 0x58a68b : 0xd77e55);
      box(trace.cup,sapphireInn.item.half_extent_m,0xc0aa7e,cupAxis);
      grasp(resident,1,true,true);
      ball(knot.ball,trace.ball_radius_m,0xffba21,true);
      mesh.finish(ctx,w,h);
      ctx.beginPath();
      knots.forEach(({ball:p},j)=>{
        const [x,y]=xy(p);
        if (j) ctx.lineTo(x,y); else ctx.moveTo(x,y);
      });
      ctx.setLineDash([2,4]);
      ctx.lineWidth=1.6;
      ctx.strokeStyle="#715517";
      ctx.stroke();
      ctx.setLineDash([]);
      function circle(p,r,paint,line) {
        const [x,y]=xy(p);
        ctx.beginPath();
        ctx.arc(x,y,r,0,2*Math.PI);
        if (line) {
          ctx.strokeStyle=paint;ctx.lineWidth=line;ctx.stroke();
        } else {ctx.fillStyle=paint;ctx.fill();}
      }
      for (const p of [wrist,elbow,shoulder]) {
        circle(p,4,"#fff9e7",1.5);
        circle(p,2,"#243e35");
      }
      const radius=trace.ball_radius_m*scale;
      circle(knot.ball,radius+1,"#6e490d",3);
      circle(knot.ball,radius+1,"#ffdf85",1.5);
      circle(knot.ball,2,"#ffda61");
    };
  }
  const views=all("figure canvas").map(closeup);


  function chart() {
    const screen=prepare(graph,2);
    if (!screen) return;
    const {ctx,w,h}=screen;
    const x=i=>24+(w-34)*i/(gaps.length-1), y=g=>8+(h-16)*(60-g)/84;
    ctx.fillStyle="#f5e6db";
    ctx.fillRect(x(0),y(0),w-34,y(-24)-y(0));
    ctx.fillStyle="#58685f";
    ctx.font="11px monospace";
    ctx.textAlign="right";
    ctx.textBaseline="middle";
    ctx.strokeStyle="#a6b2a5";
    ctx.lineWidth=1;
    for (const g of [-20,0,20,40,60]) {
      ctx.fillText(String(g),20,y(g));
      ctx.beginPath();ctx.moveTo(x(0),y(g));ctx.lineTo(w-10,y(g));
      ctx.setLineDash(g ? [3,4] : []);ctx.stroke();
    }
    ctx.setLineDash([]);
    ctx.beginPath();ctx.moveTo(x(index),0);ctx.lineTo(x(index),h);
    ctx.strokeStyle="#2e4a3c";ctx.stroke();
    for (const j of [0,1]) {
      ctx.strokeStyle=tones[j];
      ctx.lineWidth=2.5;
      ctx.beginPath();
      gaps.forEach((pair,i)=>ctx.lineTo(x(i),y(pair[j])));
      ctx.stroke();
      ctx.beginPath();
      ctx.arc(x(index),y(gaps[index][j]),4.5,0,Math.PI*2);
      ctx.fillStyle="#fffef9";ctx.fill();ctx.stroke();
    }
  }
  function draw() {
    for (const render of views) render();
    chart();
  }
  function caption(t) {
    if (t<104) return ["The cup is steady","The hands and shoulder are pinned. The tip is still far enough away that the two postures match."];
    if (t<107) return ["The first move looks unnecessary","At frame 104 there are almost 34 mm to spare. The plan starts accelerating here to make room while the wrist stays fixed."];
    if (t===107) return ["The reactive planner stops","It has stayed at rest until now. Its conservative test cannot certify any next move. The arm that started early is already 5° into the turn."];
    if (t===108) return ["Still clear, already too late","Start at rest here and even the hardest permitted turn cannot avoid the tip on the next frame. The planned arm has already turned 7°."];
    if (t<113) return ["The tip enters the resting arm","The fixed arm now overlaps the tip. The moving elbow gives it room to pass without breaking the grip."];
    if (t<115) return ["The narrowest pass","Holding still would let the tip cut 19.7 mm into the arm. A 12° turn leaves 11.6 mm of space at this sample. The wrist and cup stay put."];
    if (t<123) return ["The elbow can come back","Once the tip has passed, the resident reverses the turn. The hands still share the weight of the cup."];
    return ["The next choice is still open","The resident has returned to the original pose at rest. The same motion fits the dry hand, wet hand and cancellation takes before they diverge."];
  }
  function update(t) {
    index=t-first;
    slider.value=String(t);
    const k=knots[index], pair=gaps[index];
    const [title,body]=caption(t);
    const millimetres=g=>Math.abs(g).toFixed(3)+" mm "+(g<0 ? "overlap" : "clear");
    $(".swivel-stamp").textContent="Frame "+t;
    $(".swivel-explain .kicker span").textContent=String(t);
    $(".swivel-explain h3").textContent=title;
    $(".swivel-explain h3+p").textContent=body;
    all(".swivel-explain dd").forEach((field,i)=>{
      field.textContent=[k.speed_dps+"°/s",k.shoulder_Nm.toFixed(2)+" N·m",k.elbow_Nm.toFixed(2)+" N·m"][i];
    });
    for (const [i,stamp] of stamps.entries()) stamp.textContent=millimetres(pair[i]);
    all("figure p span").forEach((elem,i)=>elem.textContent=(i ? k.angle_deg : 0)+"°");
    for (const button of all(".swivel-beats button")) {
      if (t===Number(button.value)) button.setAttribute("aria-current","step");
      else button.removeAttribute("aria-current");
    }
    slider.setAttribute("aria-valuetext",`Frame ${t}. Fixed arm ${millimetres(pair[0])}. Planned arm ${millimetres(pair[1])}. ${title}.`);
    draw();
  }
  function pause() {
    if (animation!==null) cancelAnimationFrame(animation);
    animation=null;
    play.textContent=index===knots.length-1 ? "Replay ⅛×" : "Play ⅛×";
  }
  play.addEventListener("click",()=>{
    if (animation!==null) return pause();
    if (index===knots.length-1) update(first);
    const start=performance.now(), from=first+index;
    function step(now) {
      const t=Math.min(last,from+Math.floor(Math.max(0,now-start)*trace.hz/8000));
      if (index!==t-first) update(t);
      if (t===last) pause(); else animation=requestAnimationFrame(step);
    }
    play.textContent="Pause";
    animation=requestAnimationFrame(step);
  });
  function seek(t) {update(t);pause();}
  slider.addEventListener("input",()=>seek(Number(slider.value)));
  slider.addEventListener("pointerdown",pause);
  graph.addEventListener("pointerdown",event=>{
    if (!event.isPrimary || event.button!==0) return;
    const fraction=(event.clientX-graph.getBoundingClientRect().left-24)/(graph.clientWidth-34);
    seek(first+Math.round(Math.max(0,Math.min(1,fraction))*(last-first)));
    slider.focus({preventScroll:true});
  });
  for (const b of all(".swivel-beats button")) b.addEventListener("click",()=>seek(Number(b.value)));
  $(".swivel-jump").addEventListener("click",()=>{pause();jump(first+index);});
  function turn() {$(".swivel-angle span").textContent=tilt.value+"°";draw();}
  tilt.addEventListener("input",turn);
  document.addEventListener("visibilitychange",()=>{ if (document.hidden) pause(); });
  const observer=new ResizeObserver(draw);
  for (const canvas of all("canvas")) observer.observe(canvas);
  $(".swivel-angle span").textContent=tilt.value+"°";
  update(first+index);
  return {pause};
}
