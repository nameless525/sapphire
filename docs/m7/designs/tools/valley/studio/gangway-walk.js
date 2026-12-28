// Presentation only. Sample a committed prefix of [ticket, launch tick] pairs.
// Queues are in immutable FIFO order. Each row holds ticket, release, latest
// launch, reaction lag and optionally the owner ID. Preserve large keys as
// decimal strings. A trace binds one service and one history only.
function sapphireMakeWalk(queues, launches) {
  const pitch = 0.8, half = 36, length = 12, width = 0.095;
  const ankleY = 0.075, bone = 0.47, extension = 0.930;
  const fail = () => { throw new RangeError("Invalid gangway trace"); };
  function key(ticket) {
    if (typeof ticket === "number" && !Number.isSafeInteger(ticket)) fail();
    const s = String(ticket);
    if (!/^[1-9][0-9]{0,19}$/.test(s) ||
        (s.length === 20 && s > "18446744073709551615")) fail();
    return s;
  }
  if (!Array.isArray(queues) || queues.length !== 2 || !Array.isArray(launches)) fail();
  const seats = new Map(), owners = new Set();
  const lanes = queues.map((queue, side) => {
    if (!Array.isArray(queue) || queue.length > 64) fail();
    let delay = 0, last = "";
    const people = queue.map(([ticket, release, latest, lag, owner], j) => {
      const id = key(ticket);
      if (seats.has(id) || id.length < last.length || (id.length === last.length && id <= last)
          || ![release, latest, lag].every(Number.isInteger) || release < 0
          || latest < release || latest > 21600 || lag < 8 || lag > 18) fail();
      last = id;
      if (j) delay += lag;
      const actor = {ticket, release, latest, lag, side, j, delay};
      if (owner !== undefined) {
        const identity = key(owner);
        if (owners.has(identity)) fail();
        owners.add(identity);
        actor.id = owner;
      }
      seats.set(id, actor);
      return actor;
    });
    return {people, starts: [], pulses: []};
  });
  if (owners.size && seats.size !== owners.size) fail();
  let previous = -1, lastTick = -504;
  for (const [ticket, tick] of launches) {
    const seat = seats.get(key(ticket));
    if (!seat || !Number.isInteger(tick) || tick < seat.release || tick > seat.latest
        || tick - lastTick < (previous === seat.side ? 72 + seat.lag : 504)) fail();
    const lane = lanes[seat.side];
    if (seat.j !== lane.starts.length) fail();
    lane.starts.push(tick);
    lane.pulses.push(tick - seat.delay);
    previous = seat.side;
    lastTick = tick;
  }

  // q is the actor's forward coordinate in queue pitches. Its derivative
  // remains positive through both cubic turns. Each foot gets its OWN frame.
  function lanePoint(side, q, offset) {
    const sign = side === 0 ? 1 : -1;
    const w = Math.max(0, Math.min(1, Math.min(q, length - q) / 3));
    const slope = (q < length / 2 ? -1.5 : 1.5) * w * (1 - w);
    const factor = Math.hypot(1, slope);
    const dx = sign / factor, dz = slope * dx;
    const x = pitch * (side === 0 ? q : length - q) + offset * dz;
    const z = sign * 0.6 * (1 - w*w*(3 - 2*w)) - offset * dx;
    return {x, z, dx, dz, factor};
  }

  // The knee lies in the plane through the hip, ankle and forward axis.
  // Both segments keep their length. A smooth upper bound on hip height
  // leaves room for this solve without ever moving a planted foot.
  function hinge(hip, foot, forward) {
    const x = foot.x - hip.x, y = foot.y - hip.y, z = foot.z - hip.z;
    const d2 = x*x + y*y + z*z;
    const along = (x*forward.dx + z*forward.dz) / d2;
    const ax = forward.dx - x*along, ay = -y*along, az = forward.dz - z*along;
    const bend = Math.sqrt(bone*bone - d2/4) / Math.hypot(ax, ay, az);
    return {x: hip.x+x/2+ax*bend, y: hip.y+y/2+ay*bend, z: hip.z+z/2+az*bend};
  }

  return function sample(side, j, tick) {
    if (!Number.isInteger(side) || !Number.isInteger(j) || !lanes[side]
        || !lanes[side].people[j] || !Number.isFinite(tick) || tick < 0) fail();
    const {people, starts, pulses} = lanes[side];
    const person = people[j];
    let base, distance, age, phase;
    if (j < starts.length && starts[j] <= tick) {
      base = 0;
      distance = length + people.length - j;
      age = tick - starts[j];
      phase = "cross";
    } else {
      const local = tick - person.delay;
      let lo = 0, hi = Math.min(j, pulses.length);
      while (lo < hi) {
        const mid = (lo + hi) >>> 1;
        if (pulses[mid] <= local) lo = mid + 1;
        else hi = mid;
      }
      base = lo - j - 1;
      distance = 1;
      age = lo ? local - pulses[lo-1] : 72;
      phase = "step";
    }
    let q, speed = 0, moving = -1, lift = 0;
    const anchors = [0, 0];
    if (age >= (distance + 1) * half) {
      q = base + distance;
      anchors[0] = anchors[1] = q;
      phase = phase === "cross" ? "arrived" : "waiting";
    } else {
      const k = Math.floor(age / half), u = (age - k*half)/half;
      const first = k === 0, final = k === distance;
      q = base + (first ? u*u/2 : final ? distance-(1-u)*(1-u)/2 : k+u-0.5);
      speed = pitch * 60 / half * (first ? u : final ? 1-u : 1);
      const swing = (k + side) & 1;
      const from = first ? 0 : k-1, to = final ? k : k+1;
      anchors[1-swing] = base + k;
      anchors[swing] = base + from + (to-from)*u*u*(3-2*u);
      if (u > 0) moving = swing;
      lift = 0.068 * 16 * u*u*(1-u)*(1-u);
    }
    const root = lanePoint(side, q, 0);
    const hips = [], feet = [], ceiling = [];
    for (let f = 0; f < 2; ++f) {
      const offset = f === 0 ? width : -width;
      const h = lanePoint(side, q, offset), a = lanePoint(side, anchors[f], offset);
      const y = ankleY + (moving === f ? lift : 0);
      hips.push({x:h.x, y:0, z:h.z});
      feet.push({x:a.x, y, z:a.z, dx:a.dx, dz:a.dz, planted:moving !== f});
      ceiling.push(y + Math.sqrt(extension*extension - (h.x-a.x)**2 - (h.z-a.z)**2));
    }
    const hipY = (ceiling[0]+ceiling[1]-Math.hypot(ceiling[0]-ceiling[1],0.008))/2;
    hips[0].y = hips[1].y = hipY;
    const knees = [hinge(hips[0],feet[0],root), hinge(hips[1],feet[1],root)];
    const pose = {ticket:person.ticket, x:root.x, z:root.z, dx:root.dx, dz:root.dz, phase,
                  hipY, hips, knees, feet, speed:speed*root.factor, arm:anchors[1]-anchors[0]};
    if (person.id !== undefined) pose.id = person.id;
    return pose;
  };
}
