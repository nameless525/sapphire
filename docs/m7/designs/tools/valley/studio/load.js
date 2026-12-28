// Studio projection of the inn trace. All decisions, poses, contact sites and
// shares have already been recorded. Playback only selects discrete samples.
function sapphireLoad(root) {
  "use strict";
  const data = sapphireInn;
  const colors = ["#176653", "#ad4e2c", "#bc832a"];
  const paints = [0x27826d, 0xc6653a, 0xe8ae46];
  const bone = 0xf2d6aa, hinge = 0x3e5047;
  const up = [0, 1, 0], across = [0, 0, 1], along = [1, 0, 0];
  const add = (a, b, k = 1) => [a[0] + b[0]*k, a[1] + b[1]*k, a[2] + b[2]*k];
  const delta = (a, b) => add(a, b, -1);
  const unit = a => {
    const length = Math.hypot(...a);
    return a.map(x => x/length);
  };
  const cross = (a, b) => [a[1]*b[2]-a[2]*b[1], a[2]*b[0]-a[0]*b[2], a[0]*b[1]-a[1]*b[0]];
  const poses = data.poses.concat(sapphireSwivel.poses).map(row => {
    const points = [];
    for (let i=0; i<row.length; i+=3) points.push(row.slice(i, i+3).map(x => x/data.unit));
    const n = data.names.length;
    return { joints:Object.fromEntries(data.names.map((k,i) => [k, points[i]])),
             hinges:points.slice(n,n+2), strips:points.slice(n+2) };
  });

  // Orthographic software rasterizer. A depth test per pixel keeps the
  // passing forearms, opposing pads and rotating box correctly occluded
  // even on machines with hardware acceleration disabled.
  function raster() {
    const target = document.createElement("canvas");
    const context = target.getContext("2d");
    let width, height, depth, bitmap;
    function begin(w, h) {
      if (w !== width || h !== height) {
        target.width = width = w;
        target.height = height = h;
        bitmap = context.createImageData(w, h);
        depth = new Float32Array(w*h);
      }
      depth.fill(-Infinity);
      bitmap.data.fill(0);
    }
    function triangle(a, b, c, paint) {
      const x0 = Math.max(0, Math.ceil(Math.min(a[0], b[0], c[0])));
      const y0 = Math.max(0, Math.ceil(Math.min(a[1], b[1], c[1])));
      const x1 = Math.min(width-1, Math.floor(Math.max(a[0], b[0], c[0])));
      const y1 = Math.min(height-1, Math.floor(Math.max(a[1], b[1], c[1])));
      if (x0>x1 || y0>y1) return;
      // Keep the inner loop scalar. Each pair of frames can contain
      // thousands of faces and has no need to allocate edge vectors.
      const bx=b[0]-a[0], by=b[1]-a[1], bz=b[2]-a[2];
      const cx=c[0]-a[0], cy=c[1]-a[1], cz=c[2]-a[2];
      const nx=by*cz-bz*cy, ny=bz*cx-bx*cz, nz=bx*cy-by*cx;
      if (Math.abs(nz)<1e-7) return;
      const light = (0.72*ny + 0.42*nx) * Math.sign(nz);
      const tone = 0.79 + (0.27*Math.abs(nz) - 0.33*light) / Math.hypot(nx,ny,nz);
      const r = (paint >> 16)*tone, g = ((paint >> 8)&255)*tone, blue = (paint&255)*tone;
      const pixels = bitmap.data;
      const du = cy/nz, dv = -by/nz;
      for (let y=y0; y<=y1; ++y) {
        let u = (x0-a[0])*du - (y-a[1])*cx/nz;
        let v = (x0-a[0])*dv + (y-a[1])*bx/nz;
        for (let x=x0, i=y*width+x; x<=x1; ++x, ++i, u+=du, v+=dv) {
          if (u < -1e-6 || v < -1e-6 || u+v > 1.000001) continue;
          const z = a[2] + bz*u + cz*v;
          if (z <= depth[i]) continue;
          depth[i] = z;
          pixels[i*4] = r;
          pixels[i*4+1] = g;
          pixels[i*4+2] = blue;
          pixels[i*4+3] = 255;
        }
      }
    }
    function finish(ctx, w, h) {
      context.putImageData(bitmap, 0, 0);
      ctx.drawImage(target, 0, 0, w, h);
    }
    function hidden(x,y,z) {
      return depth[Math.round(y)*width+Math.round(x)] > z;
    }
    return { begin, triangle, finish, hidden };
  }

  // A profile is a stack of cross sections along a traced limb. The two
  // radii, in metres, describe an illustrative shell around its joint axis.
  function geometry(project, triangle) {
    const ring = (n) => Array.from({length:n}, (_,i) => {
      const a = 2*Math.PI*(i+.5)/n;
      return [Math.cos(a), Math.sin(a)];
    });
    const circles = {6:ring(6), 8:ring(8), 12:ring(12), 16:ring(16)};
    const square = [[-1,-1],[-1,1],[1,1],[1,-1]];
    function profile(origin, axis, tangent, sections, paint, shape = circles[12]) {
      const lateral = cross(axis, tangent);
      let prev;
      for (const [h, rx, ry=rx, color=paint, offset=0] of sections) {
        const center = add(add(origin, axis, h), tangent, offset);
        const next = new Array(shape.length);
        for (let i=0; i<shape.length; ++i) {
          const x=shape[i][0]*rx, y=shape[i][1]*ry;
          next[i]=project([center[0]+tangent[0]*x+lateral[0]*y,
                           center[1]+tangent[1]*x+lateral[1]*y,
                           center[2]+tangent[2]*x+lateral[2]*y]);
        }
        if (prev) {
          for (let i=0; i<next.length; ++i) {
            const j = (i+1)%next.length;
            triangle(prev[i],next[i],next[j],color);
            triangle(prev[i],next[j],prev[j],color);
          }
        }
        prev = next;
      }
    }
    function box(p, half, paint, x = along) {
      const [w,h,d] = half;
      profile(p,up,x,[[-h,0],[-h,w,d],[h,w,d],[h,0]],paint,square);
    }
    function ball(p, r, paint, fine=false) {
      const levels=fine ? [[-1,0],[-.86,.5],[-.5,.866],[0,1],[.5,.866],[.86,.5],[1,0]]
                        : [[-1,0],[-.63,.78],[0,1],[.63,.78],[1,0]];
      profile(p,up,along,levels.map(([y,x])=>[r*y,r*x]),paint,fine ? circles[16] : circles[8]);
    }
    function link(a, b, r, s, paint) {
      const vector = delta(b,a), h = Math.hypot(...vector);
      const axis = unit(vector);
      const side = unit(cross(axis, Math.abs(axis[2])>.95 ? along : across));
      profile(a,axis,side,[[0,0],[0,r*.8],[h*.16,r],[h*.9,s],[h,s*.85],[h,0]],paint,circles[8]);
    }
    function body(actor, i) {
      const j=actor.joints, color=paints[i], front=i ? -1 : 1;
      const x=[front,0,0];
      const waist=add(j.pelvis,up,.05);
      const torso=delta(j.chest,waist), h=Math.hypot(...torso);
      const axis=unit(torso);
      const dark=i ? 0x743724 : 0x164c40;
      profile(waist,axis,cross(axis,across),[
        [0,0],[0,.078,.10,dark],[.043,.081,.108,dark],
        [.05,.088,.115,bone],[.155,.095,.125],[h-.025,.114,.155],
        [h+.059,.097,.168],[h+.084,.074,.141],[h+.097,.055,.07],[h+.097,0]
      ],color);
      profile(j.pelvis,up,x,[
        [-.067,0],[-.05,.074,.103],[.01,.087,.133],[.058,.081,.118],[.058,0]
      ],dark);
      link(add(j.chest,up,.08),j.head,.049,.052,bone);
      // Neutral turned-wood head and a simple facing mark.
      profile(j.head,up,x,[
        [-.104,0,0,bone,.028],[-.082,.072,.059,bone,.019],
        [-.025,.097,.081],[.018,.1,.085],[.059,.092,.079],
        [.095,.067,.058],[.117,0]
      ],bone,circles[16]);
      profile(j.head,up,x,[
        [-.03,0,0,bone,.09],[-.021,.016,.012,bone,.096],[.021,0,0,bone,.094]
      ],bone,circles[6]);
      for (const side of ["_l","_r"]) {
        const shoulder=j["shoulder"+side], elbow=j["elbow"+side];
        const wrist=j["wrist"+side], hand=j["hand"+side];
        const hip=j["hip"+side], knee=j["knee"+side], ankle=j["ankle"+side];
        const foot=j["sole"+side];
        ball(hip,.061,hinge);
        link(hip,knee,.069,.05,dark);
        ball(knee,.051,bone);
        link(knee,ankle,.052,.034,color);
        ball(ankle,.034,hinge);
        profile(foot,up,x,[
          [0,0],[0,.109,.048],[.024,.11,.05],[.043,.101,.047],
          [.066,.065,.041,dark,-.019],[.066,0,0,dark,-.019]
        ],hinge,circles[8]);
        ball(shoulder,.054,bone);
        link(add(shoulder,delta(elbow,shoulder),.11),elbow,.049,.039,color);
        ball(elbow,.05,hinge);
        link(elbow,wrist,.04,.026,bone);
        ball(wrist,.026,bone);
        if (side==="_l") link(wrist,hand,.03,.023,bone);
      }
    }
    function grasp(actor,i,closed,detail) {
      const {joints:j, hinges, strips} = actor;
      const r=data.radius;
      link(j.wrist_r, j.hand_r,.022,.012,bone);
      for (let s=0; s<2; ++s) {
        const h=hinges[s], a=strips[s*2+i], b=strips[s*2+1-i];
        link(j.hand_r,h,.012,r,paints[i]);
        ball(h,r,hinge);
        link(h,b,r,r,paints[i]);
        const out=unit(cross(i===s ? delta(h,b) : delta(b,h),up));
        for (const p of [a,b]) {
          ball(p,r,paints[i],detail);
          if (detail) {
            // End marks are drawn on the visible outside of each pad.
            profile(p,out,up,[[r*.72,r*.51],[r,r*.51],[r,r*.34],[r,0,0,closed ? 0xffedb2 : hinge]],
                    hinge,circles[8]);
          }
        }
      }
    }
    function counter(frame, p, detail) {
      const t=data.table, top=t.center[1]+t.half_extent_m[1];
      if (!detail) {
        const [w,h,d]=t.pedestal_half_extent_m;
        profile(t.pedestal_center,up,along,[
          [-h,0],[-h,w,d],[-h+.035,w,d,0x797d66],
          [-h+.04,w,d,0xd0c3a4],[h-.07,w,d],[h,w,d,0x929376],[h,0]
        ],0xb2ae94,square);
      }
      box(t.center,t.half_extent_m,0xd6c8a6);
      box(add(t.center,up,-.017),[.311,.002,.361],0xa48a62);
      // A contact shadow follows the cup, darkening as it reaches the plane.
      const gap=p[1]-data.item.half_extent_m[1]-top;
      for (let n=0; n<4; ++n) {
        const r=.105+gap*.3-n*.02;
        const shade=[0xcebf9e,0xc2b592,0xb2a684,0x9b8a69][n];
        profile([p[0]+gap*.35,top+.0001*(n+1),p[2]-.012],up,along,[
          [0,r,r*.78],[0,0]
        ],shade,circles[16]);
      }
    }
    function model(frame, detail) {
      const [c,s]=frame.yaw;
      const x=[c,0,-s], p=frame.cup.map(v=>v/data.unit);
      const [w,h,d]=data.item.half_extent_m;
      counter(frame,p,detail);
      profile(p,up,x,[
        [-h,0],[-h,w,d],[-h+.009,w,d,0xab6822],
        [h-.012,w,d],[h,w,d,0xf8d879],[h,w-.005,d-.005,0xffedb2],
        [h,0,0,0x905222]
      ],paints[2],square);
      frame.actors.forEach((index,i) => {
        const actor=poses[index];
        if (!detail) body(actor,i);
        else {
          const j=actor.joints;
          link(j.elbow_r,j.wrist_r,.04,.026,bone);
          ball(j.wrist_r,.026,bone,true);
        }
        grasp(actor,i,frame.strength[i]===data.full,detail);
      });
      if (frame.tip) ball(frame.tip,sapphireSwivel.trace.ball_radius_m,0xffb323,true);
    }
    return Object.assign(model,{profile,ball,box,grasp,circles});
  }

  function camera(canvas, detail) {
    const ctx = canvas.getContext("2d");
    const mesh = raster();
    const sample=2;
    let scale, width, height, center, dx, dy, c, s;
    const lift = detail ? .42 : .43;
    const flat = Math.sqrt(1-lift*lift);
    function project(p) {
      const x=p[0]-center[0], y=p[1]-center[1], z=p[2]-center[2];
      const depth=x*s+z*c;
      return [dx + scale*(x*c-z*s), dy + scale*(depth*lift-y*flat), scale*(y*lift+depth*flat)];
    }
    const model = geometry(project, mesh.triangle);
    function line(a,b,stroke,w=1) {
      ctx.beginPath();
      ctx.moveTo(a[0],a[1]);
      ctx.lineTo(b[0],b[1]);
      ctx.strokeStyle=stroke;
      ctx.lineWidth=w;
      ctx.stroke();
    }
    function shadow(p,rx,rz) {
      const [x,y]=project(p);
      ctx.save();
      ctx.translate(x,y);
      ctx.scale(1,lift);
      ctx.rotate(Math.atan2(s,c));
      ctx.scale(rx*scale,rz*scale);
      const blur=ctx.createRadialGradient(0,0,.22,0,0,1);
      blur.addColorStop(0,"#42503c42");
      blur.addColorStop(1,"#42503c00");
      ctx.fillStyle=blur;
      ctx.fillRect(-1,-1,2,2);
      ctx.restore();
    }
    function floor(frame) {
      ctx.save();
      const fade=ctx.createLinearGradient(0,project([0,0,0])[1]-scale*.63,0,height);
      fade.addColorStop(0,"#4e6f5a00");
      fade.addColorStop(.66,"#4e6f5a40");
      fade.addColorStop(1,"#4e6f5a18");
      for (let i=-14; i<=14; i++) {
        const k=i*.2;
        line(project([k,0,-3]),project([k,0,3]),fade,.8);
        line(project([-3,0,k]),project([3,0,k]),fade,.8);
      }
      const edge=ctx.createLinearGradient(width*.8,0,width,0);
      edge.addColorStop(0,"#fff");
      edge.addColorStop(1,"#fff0");
      ctx.globalCompositeOperation="destination-in";
      ctx.fillStyle=edge;
      ctx.fillRect(0,0,width,height);
      ctx.globalCompositeOperation="source-over";
      shadow([0,0,0],.53,.57);
      shadow([0,0,0],.21,.37);
      for (const id of frame.actors) {
        const j=poses[id].joints;
        for (const p of [j.sole_l,j.sole_r]) shadow([p[0],0,p[2]],.21,.11);
      }
      ctx.restore();
    }
    function labels(frame) {
      frame.actors.forEach((id,i) => {
        const [x,y] = project(poses[id].joints.head);
        const right = x > dx;
        const text = data.legend[i];
        ctx.font="600 13px -apple-system, BlinkMacSystemFont, sans-serif";
        const length = ctx.measureText(text).width;
        const start = right ? width-15-length : 15;
        const mark = right ? start : start+length;
        ctx.fillStyle=colors[i];
        ctx.fillText(text,start,25);
        const end = [x+(right ? 1 : -1)*scale*.085,y-scale*.075];
        line([mark,31],end,colors[i]+"aa");
        ctx.beginPath();
        ctx.arc(end[0],end[1],2.4,0,Math.PI*2);
        ctx.fill();
      });
      // Disc area tracks vertical reaction at each planted sole corner.
      // Ignore its own shoe shell, but hide the disc behind the pedestal.
      data.supports.forEach((p,i) => {
        const force=frame.vertical[i];
        if (force===null || i===16) return;
        const [x,y,z]=project(p);
        if (mesh.hidden(x*sample,y*sample,(z+.135*scale)*sample)) return;
        ctx.beginPath();
        ctx.arc(x,y,Math.sqrt(force/1e6)*.38,0,Math.PI*2);
        ctx.fillStyle=colors[i<8 ? 0 : 1];
        ctx.fill();
        ctx.lineWidth=.8;
        ctx.strokeStyle="#fffef9";
        ctx.stroke();
      });
    }
    function reticle() {
      const x=width/2, y=height/2;
      for (let i=0; i<36; ++i) {
        const a=i*Math.PI/18;
        const p=r=>[x+r*Math.cos(a),y+r*Math.sin(a)];
        line(p(x-3),p(x-(i%9 ? 7 : 14)),"#7f978880");
      }
    }
    return (frame,angle) => {
      width=canvas.clientWidth;
      height=canvas.clientHeight;
      if (!width || !height) return;
      const dpr=Math.min(devicePixelRatio || 1,2);
      const w=Math.round(width*dpr), h=Math.round(height*dpr);
      if (canvas.width !== w || canvas.height !== h) {
        canvas.width=w;
        canvas.height=h;
      }
      ctx.setTransform(w/width,0,0,h/height,0,0);
      ctx.clearRect(0,0,width,height);
      c=Math.cos(angle*Math.PI/180);
      s=Math.sin(angle*Math.PI/180);
      center=detail ? frame.cup.map(v=>v/data.unit) : [0,.82,0];
      dx=width/2;
      dy=height*(detail ? .5 : .49);
      scale=detail ? Math.min(width,height)/.29 : Math.min(width/1.74,(height-30)/1.96);
      if (!detail) floor(frame);
      mesh.begin(width*sample,height*sample);
      dx*=sample;
      dy*=sample;
      scale*=sample;
      model(frame,detail);
      dx/=sample;
      dy/=sample;
      scale/=sample;
      mesh.finish(ctx,width,height);
      if (detail) reticle();
      else labels(frame);
    };
  }

  const phases = {
    step:["Approach","The resident steps forward. Maren supports the cup and braces one elbow against the counter."],
    offer:["The offer","Maren moves the cup within reach. The resident aligns an open hand with its lower half."],
    close:["Closing the grip","The resident’s two pressure strips close in sequence. Maren still bears the full load."],
    share:["First lift","Both grips stay closed as the resident starts to support the cup."],
    speech_hold:["Speech hold","The cup stays still for 24 frames. Both grips are fully engaged. Maren carries more of the load."],
    resume:["The handoff","The resident takes the remaining load. Custody changes one frame before the cup switches to the new hand."],
    keep_shared:["Shared descent","The wet grip cannot support the cup alone. Both hands stay on the cup."],
    reverse:["Offer declined","Maren takes back the load before the resident opens their hand."],
    seat:["First contact","The cup rests against the counter. The hands keep the load until the surface contact is fully engaged."],
    set_down:["Setting down","Support shifts to the counter. The cup changes location while custody stays with the last holder."]
  };
  function describe(f,take) {
    if (f.action==="resume" && f.share[1]===data.denominator) {
      if (f.custody===0) return ["Full load","The resident carries the whole load. Maren still has custody and both grips are closed."];
      if (f.socket===0) return ["Custody","The inventory records the transfer to the resident. The cup stays attached to Maren for this frame."];
      return ["Attachment","The cup now follows the resident’s hand. Maren can open the upper grip."];
    }
    if (f.location===2 && f.socket!==2) {
      return ["Placement","The inventory places the cup on the counter. Its attachment switches on the next frame."];
    }
    if (f.action==="release") {
      if (f.socket===2) return ["Letting go","The counter bears the full load before the remaining grips open."];
      return ["Letting go",f.socket===1
        ? "The resident has the cup. Maren opens the upper grip."
        : "Maren keeps custody as the resident opens the lower grip."];
    }
    if (f.action==="lower") return ["Lowering",take.name==="wet"
      ? "Both hands lower the cup together. The resident’s wet grip can carry a share of the load."
      : "Maren pulls back. The resident lowers the cup alone, rotating it slightly."];
    if (f.action==="withdraw") return ["Withdrawal",take.name==="cancel"
      ? "Maren draws the cup back. No transfer was recorded."
      : "The hands move away. The cup stays on the counter. "+(f.custody ? "The resident" : "Maren")+" keeps custody."];
    return phases[f.action];
  }

  root.innerHTML = `
    <div class="intro">
      <div>
        <p class="kicker">The inn &nbsp; / &nbsp; Shared weight</p>
        <h1 id="load-title">A pause in the handoff</h1>
        <p class="dek">Maren offers a 2 kg cup. Switch takes at the same frame to see who supports it and who keeps custody.</p>
      </div>
      <div class="load-picker">
        <p class="kicker">Recorded take</p>
        <div class="load-takes" role="group" aria-label="Recorded take">
          <button type="button">Dry hand</button>
          <button type="button">Wet hand</button>
          <button type="button">Cancelled</button>
        </div>
      </div>
    </div>
    <div class="load-layout">
      <div class="load-playback">
        <figure class="load-figure">
          <div class="load-board">
            <div class="load-rig">
              <canvas class="load-actors" role="img" aria-label="Maren and the resident at the counter. Dots on each sole show ground reactions."></canvas>
              <label class="load-orbit">Orbit <input type="range" min="-65" max="65" value="24" step="1" aria-label="Orbit both views in degrees"><span></span></label>
            </div>
            <div class="load-detail">
              <p class="kicker">Grip detail</p>
              <canvas class="load-grip" role="img" aria-label="Close view of the box-shaped cup and the two opposing pressure strips on each right hand."></canvas>
              <div class="load-readings">
                <span>Cup yaw <b></b></span>
                <span>Clearance <b></b></span>
              </div>
            </div>
          </div>
          <figcaption class="load-caption"><strong></strong><span></span></figcaption>
        </figure>
        <div class="load-transport">
          <button class="solid load-play" type="button">Play</button>
          <button class="load-step" type="button" aria-label="Previous frame">←</button>
          <button class="load-step" type="button" aria-label="Next frame">→</button>
          <select class="load-rate" aria-label="Playback speed">
            <option value=".25">¼×</option>
            <option value=".5" selected>½×</option>
            <option value="1">1×</option>
          </select>
          <div class="load-time"><span></span> <span></span></div>
        </div>
        <div class="load-key" aria-hidden="true">
          ${data.legend.map(n=>`<span>${n} <b></b></span>`).join("")}
        </div>
        <div class="load-track">
          <svg viewBox="0 0 256 30" preserveAspectRatio="none" aria-hidden="true">
            <rect width="256" height="30" fill="#cf993d"></rect>
            <path fill="#b85734"></path><path fill="#247760"></path>
          </svg>
          <input type="range" min="0" max="256" value="102" aria-label="Frame of the load share timeline">
        </div>
        <div class="load-jumps" role="group" aria-label="Jump to a key frame"></div>
      </div>
      <aside class="load-ledger" aria-label="Frame measurements">
        <p class="kicker">Cup support</p>
        <h2>Who carries it?</h2>
        <table class="load-shares" aria-label="Vertical lift, share of load and engagement at each support">
          <thead><tr><th scope="col">Support</th><th scope="col">Share</th><th scope="col">Lift</th><th scope="col">Contact</th></tr></thead>
          <tbody>${data.legend.map(n=>`<tr><th scope="row">${n}</th><td></td><td></td><td></td></tr>`).join("")}</tbody>
        </table>
        <p class="load-note">Contact measures grip or surface engagement. A closed hand can carry zero weight.</p>
        <dl class="load-book">
          <div><dt>Custody</dt><dd></dd></div>
          <div><dt>Inventory location</dt><dd></dd></div>
          <div><dt>Cup attachment</dt><dd></dd></div>
        </dl>
        <div class="load-verdict">
          <p class="kicker">Resident · solo grip</p>
          <h3></h3><p></p>
        </div>
        <label class="load-trial">
          <input class="load-planned" type="checkbox"> Add the obstacle and elbow turn
        </label>
      </aside>
    </div>
    <details class="load-research">
      <summary>Inspect the support forces and the next frame’s loads</summary>
      <div class="load-evidence">
        <table aria-label="Support reactions and mass allocations">
          <thead><tr><th scope="col">Support</th><th scope="col">Lift</th><th scope="col">Now</th><th scope="col">Next</th></tr></thead>
          <tbody>${["Maren · L foot","Maren · R foot","Resident · L foot","Resident · R foot","Maren · L elbow","Cup · counter"].map(n=>
            `<tr><th scope="row">${n}</th><td></td><td></td><td></td></tr>`).join("")}</tbody>
        </table>
        <div>
          <h3>Reading the rig</h3>
          <p>The dots at each foot show upward forces. Larger dots mean more force. The lift column sums the vertical contact forces in newtons. A dash marks an absent contact.</p>
          <p>The mass columns show the current and pending allocations to the six supports. Each totals 122 kg before rounding. The next frame applies the pending allocation.</p>
          <p>Each right hand has two pressure strips. Pale dots mark full engagement. Clearance measures the gap below the cup’s base. Drag either view to orbit.</p>
          <p>This 60 Hz experiment uses a rigid box for the cup. The mannequin shells illustrate recorded joints. Display positions round to 0.1 mm per axis.</p>
        </div>
      </div>
    </details>
    <section class="swivel-study" aria-labelledby="swivel-title"></section>`;

  const $ = selector => root.querySelector(".load-"+selector);
  const all = selector => [...root.querySelectorAll(".load-"+selector)];
  const buttons=all("takes button"), jumps=$("jumps"), play=$("play"), [prev,next]=all("step");
  const speed=$("rate"), timeline=$("track input"), orbit=$("orbit input");
  const drawActors=camera($("actors"),false), drawDetail=camera($("grip"),true);
  const contactRows=all("shares tbody tr"), supportRows=all("evidence tbody tr"), key=all("key b");
  const [custody, location, attachment]=all("book dd");
  const [yaw, clearance]=all("readings b"), [stamp,counter]=all("time span");
  const phase=$("caption strong"), note=$("caption span");
  const maximum=Number(timeline.max);
  let take, tick=Number(timeline.value), animation=null;

  const planned=$("planned"), {knots}=sapphireSwivel.trace;
  const withinTurn=()=>tick>=knots[0].tick && tick<=knots[knots.length-1].tick;
  function frameAt() {
    const f=take.frames[tick];
    if (!planned.checked || !withinTurn()) return f;
    return {...f,...sapphireSwivel.changes[take.name][tick],tip:knots[tick-knots[0].tick].ball};
  }
  function redraw() {
    const frame=frameAt(), angle=Number(orbit.value);
    drawActors(frame,angle);
    drawDetail(frame,angle);
    $("orbit span").textContent=angle+"°";
  }

  const lift = list => list.every(n=>n===null) ? "—" :
    (list.reduce((sum,n)=>sum+(n || 0),0)/1e6).toFixed(2)+" N";
  const pct = n => (100*n).toFixed(1).replace(/\.0$/,"")+"%";
  function display(index) {
    tick=index;
    const f=frameAt();
    timeline.value=String(tick);
    prev.disabled=tick===0;
    next.disabled=tick===maximum;
    stamp.textContent=(tick/data.hz).toFixed(2)+" s";
    counter.textContent="Frame "+tick+"/"+maximum;
    const [title,text]=describe(f,take);
    phase.textContent=title;
    note.textContent=text;
    timeline.setAttribute("aria-valuetext","Frame "+tick+", "+title+". Custody with "+data.legend[f.custody]);
    yaw.textContent=(Math.atan2(f.yaw[1],f.yaw[0])*180/Math.PI).toFixed(1)+"°";
    const top=data.table.center[1]+data.table.half_extent_m[1];
    clearance.textContent=Math.round((f.cup[1]/data.unit-data.item.half_extent_m[1]-top)*1000)+" mm";
    contactRows.forEach(({cells},i) => {
      key[i].textContent=cells[1].textContent=pct(f.share[i]/data.denominator);
      cells[2].textContent=lift(f.vertical.slice(17+i*4,21+i*4));
      cells[3].textContent=pct(f.strength[i]/data.full);
    });
    custody.textContent=data.legend[f.custody];
    location.textContent=data.legend[f.location];
    attachment.textContent=data.legend[f.socket];
    if ($("research").open) supportRows.forEach(({cells},i) => {
      const start=i===5 ? 25 : i*4;
      cells[1].textContent=lift(f.vertical.slice(start,start+(i<4 ? 4 : 1)));
      cells[2].textContent=(f.grams[i]/1000).toFixed(3)+" kg";
      cells[3].textContent=(f.pending[i]/1000).toFixed(3)+" kg";
    });
    for (const button of jumps.children) {
      if (Number(button.value)===tick) button.setAttribute("aria-current","step");
      else button.removeAttribute("aria-current");
    }
    redraw();
  }

  function pause() {
    if (animation!==null) cancelAnimationFrame(animation);
    animation=null;
    play.textContent=tick===maximum ? "Replay" : "Play";
  }
  function seek(index) {
    display(index);
    pause();
  }
  function run() {
    if (tick===maximum) display(0);
    const start=performance.now(), initial=tick;
    const step=time => {
      const elapsed=Math.max(0,time-start)*Number(speed.value)/1000;
      const index=Math.min(maximum,initial+Math.floor(elapsed*data.hz));
      if (tick!==index) display(index);
      if (tick===maximum) pause();
      else animation=requestAnimationFrame(step);
    };
    play.textContent="Pause";
    animation=requestAnimationFrame(step);
  }

  function changeTake(i) {
    take=data.takes[i];
    buttons.forEach((b,j)=>b.setAttribute("aria-pressed",String(j===i)));
    const staticLoad=(data.item.mass_kg*9.81).toFixed(2);
    const outcome={
      dry:["Direct handoff","The dry hand can take the full load."],
      wet:["Direct handoff denied","Both hands must lower the cup together in this take."],
      cancel:["Handoff cancelled","The resident backs out during speech. Maren keeps the cup."]
    }[take.name];
    $("verdict h3").textContent=outcome[0];
    $("verdict p:last-child").textContent="With friction μ = "+take.mu.toFixed(2)+
      ", the solo limit is "+take.limit.toFixed(2)+" N. The stationary cup needs "+staticLoad+" N. "+outcome[1];
    const paths=all("track path");
    for (const k of [0,1]) {
      const curve=take.frames.map((f,x)=>{
        const n=k===0 ? f.share[0]+f.share[1] : f.share[0];
        return x+","+(30*(1-n/data.denominator)).toFixed(3);
      }).join(" ");
      paths[k].setAttribute("d","M0,30 L"+curve+" L"+maximum+",30 Z");
    }
    const first=fn=>take.frames.findIndex(fn);
    const beats=[
      [0,"Start"],[first(f=>f.strength[1]===data.full),"Grip"],[first(f=>f.action==="speech_hold"),"Speech"],
      ...({
        dry:[[first(f=>f.share[1]===data.denominator),"Full load"],[first(f=>f.custody===1),"Custody"],
             [first(f=>f.socket===1),"Attachment"],[first(f=>f.socket===2),"Counter"]],
        wet:[[first(f=>f.action==="lower"),"Lower"],[first(f=>f.strength[2]===data.full),"Seated"],
             [first(f=>f.location===2),"Location"],[first(f=>f.socket===2),"Attachment"]],
        cancel:[[first(f=>f.action==="reverse"),"Reverse"],[first(f=>f.action==="release"),"Release"],
                [first(f=>f.action==="withdraw"),"Withdraw"],[maximum,"End"]]
      })[take.name]
    ];
    jumps.replaceChildren(...beats.map(([index, label])=>{
      const b=document.createElement("button");
      b.type="button";
      b.value=String(index);
      b.textContent=label;
      b.setAttribute("aria-label",label+", frame "+index);
      b.addEventListener("click",()=>seek(index));
      return b;
    }));
    seek(tick);
  }

  buttons.forEach((b,i)=>b.addEventListener("click",()=>changeTake(i)));
  prev.addEventListener("click",()=>seek(Math.max(0,tick-1)));
  next.addEventListener("click",()=>seek(Math.min(maximum,tick+1)));
  play.addEventListener("click",()=>animation===null ? run() : pause());
  speed.addEventListener("change",()=>{ if (animation!==null) { pause(); run(); } });
  timeline.addEventListener("pointerdown",pause);
  timeline.addEventListener("input",()=>seek(Number(timeline.value)));
  orbit.addEventListener("input",redraw);
  $("research").addEventListener("toggle",()=>display(tick));
  planned.addEventListener("change",()=>seek(planned.checked && !withinTurn() ? 113 : tick));
  document.addEventListener("visibilitychange",()=>{ if (document.hidden) pause(); });
  for (const canvas of root.querySelectorAll("canvas")) {
    let angle, start;
    canvas.addEventListener("pointerdown",event=>{
      if (event.button!==0 || !event.isPrimary) return;
      start=event.clientX;
      angle=Number(orbit.value);
      canvas.setPointerCapture(event.pointerId);
    });
    canvas.addEventListener("pointermove",event=>{
      if (!event.isPrimary || !canvas.hasPointerCapture(event.pointerId)) return;
      orbit.value=String(Math.round(angle+(event.clientX-start)*.45));
      redraw();
    });
  }
  changeTake(0);
  const observer=new ResizeObserver(redraw);
  observer.observe($("actors"));
  observer.observe($("grip"));
  const extra=sapphireArmStudy(root.querySelector(".swivel-study"),
    {raster,geometry,add,delta,unit,cross,poses}, index=>{
      planned.checked=true;
      seek(index);
      $("actors").scrollIntoView({block:"center"});
      timeline.focus({preventScroll:true});
    });
  return ()=>{pause();extra.pause();};
}
