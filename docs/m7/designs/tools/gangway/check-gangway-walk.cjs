// Run node check-gangway-walk.cjs gangway-walk.js gate [--crew crew.txt]
"use strict";
const assert = require("node:assert/strict");
const {execFileSync} = require("node:child_process");
const {readFileSync} = require("node:fs");
const {runInNewContext} = require("node:vm");
const [source, gate] = process.argv.slice(2);
const walk = runInNewContext(readFileSync(source, "utf8") + "\nsapphireMakeWalk", {}, {filename:source});
const S = 4 * (3 * 2592)**3;
const four = [[[1,300,1320,12],[3,480,1860,12]],[[2,180,1020,12],[4,180,1800,12]]];
const metrics = {native:0, subframes:0, locked:0, causal:0, boundaries:0,
  slide:0, rootError:0, boneError:0, maxReach:0, maxSpeed:0,
  minProjectedBootGap:1, minDeckMargin:1, minHip:2, maxHip:0};
const dist = (a,b) => Math.hypot(a.x-b.x,a.y-b.y,a.z-b.z);

function native(mode, inputs) {
  const text = execFileSync(gate,[mode],{
    input:inputs.join("\n")+"\n", encoding:"utf8", maxBuffer:4*1024*1024
  });
  const out = text.trim().split("\n").map(row=>row.trim().split(/\s+/));
  assert.equal(out.length,inputs.length);
  return out;
}

function boot(foot) {
  const {x,z,dx,dz}=foot;
  const cx=x+0.045*dx, cz=z+0.045*dz;
  for (const along of [-0.115,0.115]) {
    for (const across of [-0.055,0.055]) {
      const a=cx+along*dx+across*dz;
      const b=cz+along*dz-across*dx;
      const t=Math.max(0,Math.min(1,Math.min(a,9.6-a)/2.4));
      const halfWidth=0.64+0.60*(1-t*t*(3-2*t));
      metrics.minDeckMargin=Math.min(metrics.minDeckMargin,halfWidth-Math.abs(b));
    }
  }
  return {x:cx,z:cz,dx,dz};
}

// Oriented rectangles enclosing both boots. Even a raised boot counts.
function footwear(boots) {
  boots.sort((a,b)=>a.x-b.x);
  for (let i=0;i<boots.length;++i) {
    const p=boots[i];
    for (let j=i+1;j<boots.length;++j) {
      const q=boots[j];
      // Full projected radii sum < 0.255 m, so larger gaps are irrelevant.
      if (q.x-p.x>0.50) break;
      function gap(x,z) {
        const radius=f=>0.115*Math.abs(x*f.dx+z*f.dz)+0.055*Math.abs(x*f.dz-z*f.dx);
        return Math.abs((q.x-p.x)*x+(q.z-p.z)*z)-radius(p)-radius(q);
      }
      const m=Math.max(gap(p.dx,p.dz),gap(p.dz,-p.dx),gap(q.dx,q.dz),gap(q.dz,-q.dx));
      metrics.minProjectedBootGap=Math.min(metrics.minProjectedBootGap,m);
      assert.ok(m>0,"overlapping boot footprints");
    }
  }
}

function anatomy(actor,before) {
  assert.ok(Math.abs(Math.hypot(actor.dx,actor.dz)-1)<1e-12);
  assert.ok(actor.feet.some(f=>f.planted));
  assert.ok(actor.hipY>0.8 && actor.hipY<1.02 && actor.speed>=0 && actor.speed<1.43);
  metrics.minHip=Math.min(metrics.minHip,actor.hipY);
  metrics.maxHip=Math.max(metrics.maxHip,actor.hipY);
  metrics.maxSpeed=Math.max(metrics.maxSpeed,actor.speed);
  for (let i=0;i<2;++i) {
    const h=actor.hips[i], k=actor.knees[i], a=actor.feet[i];
    assert.ok(k.y>a.y && k.y<h.y && a.y>=0.075);
    metrics.boneError=Math.max(metrics.boneError,Math.abs(dist(h,k)-0.47),Math.abs(dist(k,a)-0.47));
    metrics.maxReach=Math.max(metrics.maxReach,dist(h,a));
    if (a.planted) assert.equal(a.y,0.075);
    const b=before && before.feet[i];
    if (b && b.planted && a.planted) {
      metrics.slide=Math.max(metrics.slide,dist(a,b));
      assert.equal(a.dx,b.dx);
      assert.equal(a.dz,b.dz);
      ++metrics.locked;
    }
  }
}

function run(queues,budget,duration,requests,subticks) {
  const input=[...queues.map(q=>q.length),budget,duration,...queues.flat(2),
    requests.length,...requests].join(" ");
  const words=native("--trace",[input])[0];
  assert.notEqual(words[0],"DENY");
  const launches=[];
  for (let i=0;i<words.length;i+=2) launches.push([words[i],Number(words[i+1])]);
  const people=queues.flatMap((q,s)=>q.map(([id],j)=>[s,j,id]));
  assert.equal(launches.length,people.length);
  const sample=walk(queues,launches);
  const end=launches[launches.length-1][1]+36*(13+Math.max(...queues.map(q=>q.length)));
  const times=new Set([0,end,end+1,65535]);
  for (let t=0;t<=end;t+=subticks?1:211) times.add(t);
  for (const [,t] of launches) for (const d of [-1,0,1,35,36,37,71,72]) if (t+d>=0) times.add(t+d);
  const all=Array.from(times).reverse();
  for (let i=0;i<all.length;i+=256) {
    const block=all.slice(i,i+256);
    const coords=native("--sample",[[input,block.length,...block].join(" ")])[0];
    let at=0;
    for (const t of block) {
      const boots=[];
      for (const [s,j,id] of people) {
        const a=sample(s,j,t);
        assert.equal(a.ticket,id);
        const x=Number(coords[at++])*0.8/S, z=Number(coords[at++])*0.8/S;
        metrics.rootError=Math.max(metrics.rootError, Math.hypot(x-a.x,z-a.z));
        ++metrics.native;
        if (!subticks) {
          anatomy(a);
          boots.push(...a.feet.map(boot));
        }
      }
      if (!subticks) footwear(boots);
    }
    assert.equal(at,coords.length);
  }
  // At each cut the visible pose must already follow from the committed
  // prefix. Sampling later frames first cannot change the result.
  for (let l=0;l<launches.length;++l) {
    const prefix=walk(queues,launches.slice(0,l));
    const t=launches[l][1];
    for (const [s,j] of people) {
      for (const cut of [Math.max(0,t-0.25),Math.max(0,t-1)]) {
        if (t>0) {
          assert.deepEqual(prefix(s,j,cut),sample(s,j,cut));
          ++metrics.causal;
        }
      }
    }
  }
  if (!subticks) return;
  const prev=[];
  for (let t=0;t<=end;t+=0.25) {
    const boots=[];
    for (let i=0;i<people.length;++i) {
      const [s,j]=people[i], a=sample(s,j,t);
      anatomy(a,prev[i]);
      prev[i]=a;
      boots.push(...a.feet.map(boot));
      ++metrics.subframes;
    }
    footwear(boots);
  }
  // Probe both sides of every possible integral contact, including each
  // boundary where two delayed steps meet exactly.
  for (let t=1;t<=end;++t) for (const [s,j] of people) {
    const a=sample(s,j,t-1e-5), b=sample(s,j,t+1e-5);
    for (let k=0;k<2;++k) {
      assert.ok(dist(a.knees[k],b.knees[k])<5e-6);
      assert.ok(dist(a.feet[k],b.feet[k])<5e-6);
    }
    ++metrics.boundaries;
  }
}

for (const q of [[],[180],[181],[264],[265],[768],[769],[852]]) run(four,1,528,q,true);
for (const lag of [8,18]) {
  const make=(n,side)=>Array.from({length:n},(_,j)=>[
    String(2n**64n-128n+BigInt(2*j+side)),0,18000,lag
  ]);
  run([make(4,0),make(3,1)],2,528,[1,1],true);
  run([make(64,0),make(64,1)],2,528,[84,5040],false);
}
assert.ok(metrics.rootError<2e-12 && metrics.boneError<2e-12);
assert.ok(metrics.maxReach<=0.930001 && metrics.minDeckMargin>0.30);
assert.equal(metrics.slide,0);
assert.throws(()=>walk(four,[[1,300],[2,301]]));
assert.throws(()=>walk(four,[[3,480]]));
assert.throws(()=>walk([[[2**53,0,1,8]],[]],[]));
assert.throws(()=>walk(four,[])(0,0,-1));
console.log(JSON.stringify(metrics));

// Optional native commute replay. Read the owner at this exact visit rather
// than joining histories by ordinal, ticket or the nearest visible body.
function auditCrew(path) {
  const groups = new Map();
  let samples=0, total=0;
  for (const row of readFileSync(path,"utf8").trim().split("\n")) {
    const fields=row.trim().split(/\s+/);
    assert.equal(fields.length,12);
    const [branch,visit,block,side,rank,id,ticket,ready,last,lag,start,finish]=fields;
    assert.ok(["Protect","Sell","Withdraw","Decline"].includes(branch));
    assert.ok(visit==="12" || visit==="18");
    assert.equal(block,"0");
    const key=branch+visit;
    if (!groups.has(key)) groups.set(key,{queues:[[],[]],events:[],people:new Map()});
    const {queues,events,people}=groups.get(key);
    assert.equal(+rank,queues[+side].length);
    assert.ok(!people.has(id));
    assert.equal(+ready,15*(Number(id)%4));
    assert.equal(+lag,8+Number(id)%11);
    queues[+side].push([ticket,+ready,+last,+lag,id]);
    events.push([ticket,+start]);
    people.set(id,{side:+side,j:+rank,ticket,start:+start,finish:+finish});
    ++total;
  }
  assert.equal(groups.size,8);
  assert.equal(total,746);
  for (const {queues,events,people} of groups.values()) {
    const raw=queues.flat().flatMap(row=>row.slice(0,4));
    const input=[...queues.map(q=>q.length),2,528,...raw,2,84,5040].join(" ");
    assert.deepEqual(native("--trace",[input])[0],events.flat().map(String));
    const sample=walk(queues,events);
    const times=new Set([0,1,84,5040,21600]);
    for (const [id,{side,j,ticket,start,finish}] of people) {
      const a=sample(side,j,start), b=sample(side,j,finish);
      assert.equal(a.id,id); assert.equal(b.id,id);
      assert.equal(a.ticket,ticket); assert.equal(b.ticket,ticket);
      assert.equal(a.phase,"cross"); assert.equal(b.phase,"arrived");
      assert.equal(b.speed,0); assert.ok(b.feet.every(f=>f.planted));
      assert.equal(finish-start,36*(13+queues[side].length-j));
      for (const t of [start-1,start,start+37,finish-1,finish]) if (t>=0) times.add(t);
    }
    const all=[...times];
    for (let i=0;i<all.length;i+=256) {
      const block=all.slice(i,i+256);
      const coords=native("--sample",[[input,block.length,...block].join(" ")])[0];
      let at=0;
      for (const tick of block) {
        for (const side of [0,1]) {
          for (const [j,[ticket,,,,id]] of queues[side].entries()) {
            const a=sample(side,j,tick);
            assert.equal(a.id,id);
            assert.equal(a.ticket,ticket);
            const x=Number(coords[at++])*0.8/S, z=Number(coords[at++])*0.8/S;
            assert.ok(Math.hypot(x-a.x,z-a.z)<2e-12);
            ++samples;
          }
        }
      }
      assert.equal(at,coords.length);
    }
  }
  function compare(a,b) {
    const first=groups.get(a).people, second=groups.get(b).people;
    const counts=new Map();
    for (const [id,one] of first) {
      const other=second.get(id);
      if (!other) continue;
      assert.equal(one.ticket,other.ticket);
      const key=[one.start-other.start,one.finish-other.finish].join("/");
      counts.set(key,1+(counts.get(key)||0));
    }
    return Object.fromEntries(counts);
  }
  const original="2147486917", exchange="2147486918", relief="2147486969";
  assert.equal(groups.get("Protect12").people.get(original).ticket,"1287645");
  assert.equal(groups.get("Withdraw12").people.get(relief).ticket,"1287646");
  assert.ok(!groups.get("Withdraw12").people.has(original));
  assert.equal(groups.get("Sell18").people.get(exchange).ticket,"1887645");
  assert.equal(groups.get("Decline18").people.get(original).ticket,"1887645");
  const day5=compare("Protect12","Withdraw12"), day7=compare("Sell18","Decline18");
  assert.deepEqual(day5,{"0/36":29,"0/-36":29});
  assert.deepEqual(day7,{"0/0":58,"1/1":69});
  // Distinguish the two changes in this person's slot. These are synthetic
  // intervention checks only. None of the four combinations issues a grant.
  const sale=groups.get("Sell18"), refusal=groups.get("Decline18");
  for (const ready of [15,30]) for (const lag of [12,13]) {
    const raw=sale.queues.flat().flatMap(row=>{
      const [ticket,,due]=row;
      return ticket==="1887645" ? [ticket,ready,due,lag] : row.slice(0,4);
    });
    const input=[64,64,2,528,...raw,2,84,5040].join(" ");
    const reference=lag===12?refusal:sale;
    assert.deepEqual(native("--trace",[input])[0],reference.events.flat().map(String));
  }
  console.log(JSON.stringify({total,samples,day5,day7}));
}
assert.throws(()=>walk([[[1,0,1,8,42]],[[2,0,1,8,"42"]]],[]));
assert.throws(()=>walk([[[1,0,1,8,42]],[[2,0,1,8]]],[]));
if (process.argv.length>4) {
  assert.equal(process.argv[4],"--crew");
  auditCrew(process.argv[5]);
}
