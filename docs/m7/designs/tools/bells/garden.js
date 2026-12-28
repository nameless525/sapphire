// Three-chair study. Six interval tests replace the sweep in solver.rs.
// Use the same crossing, walking and shopping records as the afternoon.
function gardenRules(day) {
  "use strict";
  const {routes, supply, cut} = day;
  const choices = [[2, 3], [0, 4], [0, 4]];
  const clocks = [0, 1, 2];
  const names = ["You", "Rue", "Otis"];
  const labels = ["Sail", "Lens", "Stars", "Tile", "Boat"];
  const time = m => (12 + Math.floor(m / 60)) + ":" + String(m % 60).padStart(2, "0");
  const times = state => [state.first, 60, 65];
  const mask = (a, b) => (2 << b) - (1 << a);
  const inside = (set, j) => (set & (1 << j)) !== 0;

  function stock(row, grace) {
    return (row.rest[0] <= cut[0] + grace ? 1 : 0) |
      (row.rest[2] <= cut[2] ? 4 : 0);
  }

  function menu(state, kits) {
    const bells = times(state);
    return choices.map((options, id) => options.map(route => {
      const arrival = routes[route].finish - 10 + (id && state.ramp ? 6 : 0);
      const loan = (route === 2 || route === 0) && !inside(kits, route);
      const deadline = loan ? 70 : 75;
      const seats = bells.reduce((bits, start, j) =>
        bits | (arrival <= start && start + 10 <= deadline ? 1 << j : 0), 0);
      return {id, route, arrival, loan, seats, deadline};
    }));
  }

  // Every person counts at most once per interval. They may select a
  // different option in another counterexample, or withdraw entirely.
  function repair(people, room) {
    const extra = [0, 0, 0], cuts = [];
    for (const b of clocks) {
      for (let a = 0; a <= b; a++) {
        const interval = mask(a, b);
        const forced = people.map(options => options.find(c => !(c.seats & ~interval))).filter(Boolean);
        const places = room.slice(a, b + 1).reduce((x, y) => x + y, 0);
        const short = forced.length - places;
        const paid = extra.slice(a, b + 1).reduce((x, y) => x + y, 0);
        extra[b] += Math.max(0, short - paid);
        cuts.push({a, b, forced, places, short});
      }
    }
    return {extra, needed: extra.reduce((x, y) => x + y), cuts};
  }

  // An earlier ticket keeps its chair. Each bell considers only current
  // check-ins and their deadlines. Nobody is displaced.
  function serve(guests, room, ticket) {
    const chairs = [[], [], []], done = new Set();
    if (ticket >= 0) {
      if (!guests[0] || !inside(guests[0].seats, ticket)) throw Error("Impossible promise");
      chairs[ticket].push(0);
      done.add(0);
    }
    for (const j of clocks) {
      const line = guests.filter(c => c && !done.has(c.id) && inside(c.seats, j));
      line.sort((x, y) => x.deadline - y.deadline || x.id - y.id);
      for (const c of line) {
        if (chairs[j].length >= room[j]) break;
        done.add(c.id);
        chairs[j].push(c.id);
      }
    }
    return {chairs, missed: guests.filter(c => c && !done.has(c.id))};
  }

  function trial(state, kits) {
    const people = menu(state, kits);
    const room = state.extra.map(n => n + 1);
    const early = clocks.map(j => {
      const open = room.slice();
      open[j]--;
      return repair(people.slice(1), open);
    });
    const any = repair(people, room);
    const safe = early.map((v, j) => !v.needed && people[0].every(c => inside(c.seats, j)));
    return {people, room, early, any, safe};
  }


  // Solve after the bulletin. Different verified openings may support
  // different early promises. A fixed appointment has to pass every row.
  function audit(state) {
    const cache = new Map();
    let later = 0, early = 0;
    const guaranteed = [0, 0, 0], paid = [0, 0, 0];
    for (const row of supply) {
      const kits = stock(row, state.grace);
      if (!cache.has(kits)) cache.set(kits, trial(state, kits));
      const result = cache.get(kits);
      later += +!result.any.needed;
      early += +result.safe.some(Boolean);
      for (const j of clocks) {
        guaranteed[j] += +result.safe[j];
        paid[j] = Math.max(paid[j], result.any.extra[j]);
      }
    }
    return {later, early, guaranteed, paid, count: supply.length};
  }

  function play(state) {
    const row = supply[state.request];
    const kits = stock(row, state.grace);
    const base = trial(state, kits);
    const guests = base.people.map((m, i) => m[state.want[i]]);
    const result = serve(guests, base.room, state.ticket);
    const promises = state.ticket < 0 ? base.any : base.early[state.ticket];
    // The witness changes only later choices. The visitor's outing and
    // reservation stay fixed even when the two locals take another route.
    let example = null;
    for (const rue of [0, 1]) for (const otis of [0, 1]) {
      const alt = [guests[0], base.people[1][rue], base.people[2][otis]];
      const attempt = serve(alt, base.room, state.ticket);
      if (!example && attempt.missed.length) example = [state.want[0], rue, otis];
    }
    return {...base, ...result, row, kits, guests, promises, example};
  }

  // Each counter reads one local lamp. Each order is just one bit
  // selected by (counter, local bit, permitted common signal).
  function cartRows() {
    const groups = new Map();
    supply.forEach((row, request) => {
      const a = +(row.rest[0] <= cut[0]), b = +(row.rest[2] <= 1212);
      const late = +(row.rest[2] > cut[2]), light = +row.flag;
      const key = [a, b, late, light].join();
      if (!groups.has(key)) groups.set(key, {a, b, late, light, request, count: 0});
      groups.get(key).count++;
    });
    return [...groups.values()];
  }
  const carts = cartRows();
  function tally(rules, flag) {
    let wins = 0;
    const outcomes = carts.map(row => {
      const policy = rules[flag ? row.light : 0];
      const west = +inside(policy, row.a), east = +inside(policy, 2 + row.b);
      const ok = west !== (east ^ row.late);
      if (ok) wins += row.count;
      return {...row, west, east, ok};
    });
    return {wins, outcomes, total: supply.length};
  }

  // Exhaust all 16 local rule pairs in each permitted information set.
  function best(flag) {
    const result = [0, 0];
    for (let n = 0; n <= +flag; n++) {
      for (let p = 1; p < 16; p++) {
        const next = result.slice();
        next[n] = p;
        if (tally(next, flag).wins > tally(result, flag).wins) result[n] = p;
      }
    }
    return result;
  }
  return {time, times, names, labels, inside, stock, menu, trial, audit, play, tally, best};
}
