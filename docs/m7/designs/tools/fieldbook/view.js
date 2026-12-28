// One index for the design notes, work graph and paired revisions. Everything is local.
(() => {
  "use strict";

  const book = window.sapphireFieldbook;
  if (!book || book.version !== 1) return;
  const $ = id => document.getElementById(id);
  const query = $("query"), group = $("group"), comparison = $("comparison");
  const browse = $("browse"), index = $("index"), entry = $("entry");
  const narrow = matchMedia("(max-width: 53rem)");
  const suites = new Map(book.suites.map(s => [s.key, s]));
  if (/Mac/.test(navigator.platform)) document.querySelector("kbd").textContent = "⌘ K";

  function node(tag, cls, text) {
    const el = document.createElement(tag);
    if (cls) el.className = cls;
    if (text != null) el.textContent = text;
    return el;
  }

  function link(label, href, cls) {
    const el = node("a", cls, label);
    el.href = href;
    return el;
  }

  function drawing(tag, attributes) {
    const el = document.createElementNS("http://www.w3.org/2000/svg", tag);
    for (const [key, value] of Object.entries(attributes)) el.setAttribute(key, value);
    return el;
  }

  function title(text, cls) {
    const el = node("h2", cls, text);
    el.id = "entry-title";
    return el;
  }

  function designPage(d) {
    const intro = node("div", "intro");
    const plate = drawing("svg", {viewBox: "0 0 288 185", "aria-hidden": true});
    plate.append(drawing("use", {href: "#plate-" + d.pillar}));
    intro.append(plate, title(d.title), node("p", "question", d.question));
    const notes = node("dl", "notes");
    for (const [label, field] of [["Method", "change"], ["Result", "result"], ["Limit", "limit"]]) {
      const line = node("div", field);
      line.append(node("dt", "", label), node("dd", "", d[field]));
      notes.append(line);
    }
    const sources = node("div", "sources");
    for (const [i, item] of d.links.entries()) {
      const label = item.label === "Study" ? "Open study" : item.label;
      sources.append(link(i === 0 ? "Read design" : label, item.href, i === 0 ? "primary" : ""));
    }
    const related = node("p", "related");
    related.append(link("D" + d.id + " implementation →", "#owners/" + d.id));
    const suite = suites.get(d.suite);
    if (suite) related.append(link(suite.label + " suite timings →", "#suite/" + suite.key));
    entry.replaceChildren(intro, notes, sources, related);
  }

  // Do not derive a ratio from the two medians. Only the capture can supply a
  // paired change. A changed output or workload suppresses even a supplied one.
  function paired(r) {
    return r.pins !== "changed" && r.times && r.wins && Number.isFinite(r.delta);
  }

  function percent(delta) {
    if (delta === 0) return "0%";
    const magnitude = Math.abs(delta);
    const amount = magnitude < .01 ? magnitude.toPrecision(1) : magnitude.toFixed(2);
    return (delta < 0 ? "−" : "+") + amount + "%";
  }

  function timingFigure(r) {
    const figure = node("figure", "pairs");
    const result = node("figcaption");
    result.append(node("strong", r.delta > 0 ? "rise" : "", percent(r.delta)), "Median paired change in time");
    const plot = node("div");
    const [faster, slower] = r.wins;
    const counts = [faster, book.runs - faster - slower, slower];
    const bar = drawing("svg", {width: "100%", height: 14, "aria-hidden": true});
    const legend = node("div", "legend");
    let start = 0;
    counts.forEach((n, i) => {
      const word = ["faster", "tied", "slower"][i];
      bar.append(drawing("rect", {x: start / book.runs * 100 + "%", y: 0,
        width: n / book.runs * 100 + "%", height: 14, class: word}));
      legend.append(node("span", word, n + " " + word));
      start += n;
    });
    plot.append(node("p", "", "Current kit across " + book.runs + " pairs"), bar, legend);
    figure.append(result, plot);
    return figure;
  }

  function timingPage(r, suite) {
    const comparable = paired(r);
    entry.replaceChildren(title(r.name, "kernel"));
    if (comparable) {
      entry.append(timingFigure(r));
    } else {
      const notice = node("div", "notice");
      notice.append(node("strong", "", r.times ? "Timing comparison withheld" : "No elapsed time recorded"));
      if (r.pins === "changed") notice.append("The fixture, control or recorded output changed between revisions.");
      entry.append(notice);
    }

    const data = node("table");
    data.append(node("caption", "", "Candidate measurements across M7 revisions"));
    const head = data.createTHead().insertRow();
    for (const label of ["Measure", "Earlier kit", "Current kit"]) head.append(node("th", "", label));
    const body = data.createTBody();
    function metric(label, values, format) {
      if (!values) return;
      const tr = body.insertRow();
      const th = node("th", "", label);
      th.scope = "row";
      tr.append(th);
      for (const v of values) tr.append(node("td", "", format(v)));
    }
    const time = x => x.toLocaleString("en-US", {minimumFractionDigits: 2, maximumFractionDigits: x < 10 ? 4 : 2});
    const count = x => x.toLocaleString("en-US");
    metric("Median time (µs)", r.times, time);
    metric("MAD (µs)", r.mad, time);
    metric("Counted work", r.work, count);
    metric("Counted bytes", r.bytes, count);
    metric("Suite tests", suite.tests, count);

    const pins = node("p", "basis");
    if (r.pins === "same") {
      pins.append("The fixture name, control, counters and state digest match. Coverage can still differ.");
    } else if (r.pins === "recounted") {
      pins.append("The control and state digest match. The candidate counters changed, so check how each revision counts work and bytes.");
    } else {
      pins.append("Read the two sets of measurements separately.");
    }
    const method = node("p", "method");
    if (comparable) method.append("Each process pair gives one percentage change. The figure shows their median. Negative means faster. ");
    if (r.times) method.append("MAD is the median absolute deviation. ");
    method.append("Work and bytes cover only this fixture. These results give no estimate of game speed.");
    const host = ["Shared host", book.machine, book.arch, book.compiler].join(" · ");
    const sources = node("div", "sources");
    sources.append(link("Revision notes", "m7-kernel-delta.md", "primary"), link("Rust source", suite.source),
      link("M6 and standard baselines", "m7-kernel-evidence.md"));
    const owners = node("div", "work-meta timing-owners");
    owners.append(node("strong", "", "Work packages"));
    for (const w of book.work) {
      if (w.implementation?.timings.includes(suite.key + "/" + r.id)) {
        owners.append(link(w.id, "#work/" + w.id));
      }
    }
    entry.append(data, pins, method, owners, node("p", "host", host), sources);
  }

  function valleyPage() {
    if ($("walks").childElementCount) return;
    for (const study of book.studies) {
      const featured = study.href === "m7-afternoon.html";
      const item = featured ? $("afternoon").querySelector(".caption") : link("", study.href);
      item.append(node("strong", "", study.label), node("span", "", study.hint));
      if (!featured) $("walks").append(item);
    }
    // Borrow just the painted harbor. The walk, buttons and game state stay in the study.
    if (typeof window.afternoonScenery === "function") {
      const scene = node("div");
      window.afternoonScenery(scene, () => {});
      const art = scene.querySelector(".noon-harbor");
      if (art) $("harbor").append(art);
    }
  }

  function fold(text) {
    return text.normalize("NFKD").toLowerCase().replace(/[\u0300-\u036f]/g, "")
      .replace(/[^\p{L}\p{N}]+/gu, " ").trim();
  }

  // IDs in different suites can coincide. The suite key is part of a row's address.
  const designs = {
    key: "designs", noun: "design", category: "pillar",
    groups: book.pillars.map((p, i) => [String(i + 1), p]),
    items: [...book.designs].sort((a, b) => a.pillar - b.pillar || a.id - b.id).map(d => {
      const tag = "D" + d.id, label = book.pillars[d.pillar - 1];
      const text = [tag, d.title, d.role, label, d.question, d.change, d.result, d.limit,
        suites.get(d.suite)?.label, ...d.links.flatMap(l => [l.label, l.href])];
      return {tag, hash: tag, name: d.title, group: String(d.pillar), label, text: fold(text.join(" ")), design: d};
    })
  };
  const timings = {
    key: "timings", noun: "row", category: "suite",
    groups: book.suites.map(s => [s.key, s.label]),
    items: book.suites.flatMap(s => s.rows.map(r => ({
      tag: r.id, hash: "timings/" + s.key + "/" + r.id, name: r.name, group: s.key,
      label: s.label, text: fold([r.id, s.label, s.key, r.name].join(" ")), row: r
    })))
  };
  const work = fieldbookWork(book, {node, title, link, fold, address});
  const all = new Map([...designs.items, ...work.items, ...timings.items].map(item => [item.hash, item]));
  const totals = {designs: designs.items.length, work: work.items.length, timings: timings.items.length, studies: book.studies.length};
  for (const a of $("sections").children) a.querySelector("small").textContent = totals[a.hash.slice(1)];

  let active, matches, current;
  const anchors = new Map();
  function matchRow(r) {
    switch (comparison.value) {
      case "less": return paired(r) && r.delta < 0;
      case "more": return paired(r) && r.delta > 0;
      case "untimed": return !r.times;
      default: return !comparison.value || comparison.value === r.pins;
    }
  }

  function visibleItems() {
    if (active === work) {
      const key = query.value.trim();
      const job = work.lookup.get(key.toLowerCase());
      const exact = job ? [job] : work.checkpoints.get(key.toUpperCase());
      if (exact) return exact.filter(item => !group.value || group.value === item.group);
    }
    const terms = fold(query.value).split(" ");
    const exact = active === designs ? /^d\d+$/ : active === timings ? /^[rkgpow]\d+$/ : null;
    return active.items.filter(item => (!group.value || group.value === item.group) &&
      (!item.row || matchRow(item.row)) &&
      terms.every(t => exact?.test(t) ? t === item.tag.toLowerCase() : item.text.includes(t)));
  }

  function setIndex(open) {
    browse.setAttribute("aria-expanded", String(open));
    if (open && current) reveal(anchors.get(current.hash));
  }

  function reveal(a) {
    const box = a.getBoundingClientRect(), frame = index.getBoundingClientRect();
    if (box.top > frame.bottom) index.scrollTop += box.top - frame.top - frame.height / 3;
    else if (box.bottom > frame.bottom) index.scrollTop += box.bottom - frame.bottom;
    else if (box.top < frame.top) index.scrollTop -= frame.top - box.top;
  }

  function updateList(items) {
    matches = items;
    const count = items.length + " " + active.noun + (items.length === 1 ? "" : "s");
    $("count").textContent = count;
    $("reset").hidden = !(query.value || group.value || comparison.value);
    browse.querySelector("span").textContent = "Browse " + count;
    index.replaceChildren();
    anchors.clear();
    let last;
    for (const item of items) {
      if (item.group !== last) {
        index.append(node("h2", "group", item.label));
        last = item.group;
      }
      const a = link("", "#" + item.hash);
      a.tabIndex = -1;
      if (item.work) {
        a.title = item.work.title;
        if (item.work.owner !== item.tag) a.className = "interface";
      }
      a.append(node("span", "tag", item.tag), node("span", "", item.name));
      index.append(a);
      anchors.set(item.hash, a);
    }
    index.scrollTop = 0;
    current = null;
  }

  function show(item, target) {
    const previous = current && anchors.get(current.hash);
    if (previous) {
      previous.removeAttribute("aria-current");
      previous.tabIndex = -1;
    }
    current = item;
    $("pager").hidden = !item;
    if (!item) {
      entry.replaceChildren(title("No matches"), node("p", "question", "Try another search or clear the filters."));
      document.title = "Research fieldbook · Sapphire M7";
      return;
    }
    active.selection = item;
    const a = anchors.get(item.hash);
    a.setAttribute("aria-current", "page");
    a.tabIndex = 0;
    const pos = matches.indexOf(item);
    $("section-name").replaceChildren(node("span", "", item.tag), item.kicker || item.design?.role || item.label);
    $("position").textContent = (pos + 1) + " of " + matches.length;
    $("prev").setAttribute("aria-disabled", String(pos === 0));
    $("next").setAttribute("aria-disabled", String(pos === matches.length - 1));
    if (item.design) designPage(item.design);
    else if (item.work) work.render(entry, item.work, target);
    else timingPage(item.row, suites.get(item.group));
    const heading = item.tag + " · " + item.name;
    document.title = heading + " · Sapphire M7";
    if (document.activeElement !== query) $("announcement").textContent = heading;
    reveal(a);
  }

  function controls(values = {}) {
    query.value = values.text || "";
    group.value = values.group || "";
    comparison.value = values.comparison || "";
  }

  function route(hash) {
    const [area, key, trace] = hash.split("/");
    const target = area === "work" ? work.lookup.get(key?.toLowerCase()) : all.get(hash);
    const suite = area === "suite" && suites.get(key);
    const owner = area === "owners" && all.has("D" + key) && key;
    const studies = hash === "studies";
    const mode = studies ? null : area === "work" || owner ? work :
      hash === "timings" || target?.row || suite ? timings : designs;
    const section = studies ? "studies" : mode.key;
    for (const a of $("sections").children) {
      if (a.hash === "#" + section) a.setAttribute("aria-current", "page");
      else a.removeAttribute("aria-current");
    }
    $("reader").hidden = studies;
    $("valley").hidden = !studies;
    setIndex(false);
    if (active) active.filters = {text: query.value, group: group.value, comparison: comparison.value};
    active = mode;
    if (studies) {
      valleyPage();
      document.title = "Valley studies · Sapphire M7";
      return;
    }
    const isTiming = active === timings;
    $("reader").classList.toggle("timings", isTiming);
    $("reader").classList.toggle("work", active === work);
    query.placeholder = isTiming ? "Search kernels" : active === work ? "ID, title or checkpoint" : "Search designs";
    query.setAttribute("aria-label", active === work ? "Search work by ID, slice, title or qualification checkpoint" : query.placeholder);
    group.setAttribute("aria-label", "Filter by " + active.category);
    group.replaceChildren(new Option("All " + active.category + "s", ""),
      ...active.groups.map(([value, label]) => new Option(label, value)));
    comparison.hidden = !isTiming;
    controls(suite || owner ? {group: owner || suite.key} : active.filters);
    let items = visibleItems();
    if (target && !items.includes(target)) {
      controls();
      items = visibleItems();
    }
    updateList(items);
    show(target || (!suite && !owner && items.includes(active.selection) ? active.selection : items[0]), trace);
    // Give the first entry a stable address too, so Back from entry two reads entry one.
    if (current && !target && !suite && !owner) address(current.hash, true);
  }

  function address(hash, replace) {
    if (location.hash === "#" + hash) return;
    try {
      if (replace) history.replaceState(null, "", "#" + hash);
      else history.pushState(null, "", "#" + hash);
    } catch {
      // Some browsers restrict history writes on file URLs.
      location.hash = hash;
    }
  }

  function filter() {
    updateList(visibleItems());
    show(matches.includes(active.selection) ? active.selection : matches[0]);
    address(current?.hash || active.key, true);
  }

  function choose(item, replace = false) {
    if (!item) return;
    address(item.hash, replace);
    show(item);
    if ($("reader").getBoundingClientRect().top < 0) $("reader").scrollIntoView();
  }

  function read() {
    setIndex(false);
    entry.focus({preventScroll: true});
  }

  function search() {
    setIndex(true);
    query.focus();
    query.select();
  }

  // Preserve ordinary link behavior for new tabs, copying and browser history.
  document.addEventListener("click", e => {
    const a = e.target.closest("a");
    if (!a || e.button !== 0 || e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return;
    const href = a.getAttribute("href");
    if (!href.startsWith("#")) return;
    e.preventDefault();
    if (href === "#main") {
      $("main").focus();
      return;
    }
    const hash = href.slice(1);
    if (index.contains(a)) {
      choose(all.get(hash));
      if (narrow.matches || e.detail === 0) read();
    } else {
      address(hash);
      route(hash);
      window.scrollTo(0, 0);
      if (entry.contains(a) || !a.isConnected) read();
    }
  });
  window.addEventListener("hashchange", () => route(location.hash.slice(1)));
  query.addEventListener("input", filter);
  group.addEventListener("change", filter);
  comparison.addEventListener("change", filter);
  $("reset").addEventListener("click", () => { controls(); filter(); search(); });
  browse.addEventListener("click", () => {
    if (browse.getAttribute("aria-expanded") === "true") setIndex(false);
    else search();
  });
  for (const [id, offset] of [["prev", -1], ["next", 1]]) {
    $(id).addEventListener("click", () => choose(matches[matches.indexOf(current) + offset]));
  }
  document.addEventListener("keydown", e => {
    if (!active || e.isComposing) return;
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
      e.preventDefault();
      search();
      return;
    }
    if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
    if (e.key === "Escape" && narrow.matches && $("directory").contains(e.target) &&
        (e.target !== query || !query.value)) {
      setIndex(false);
      browse.focus();
    }
    if (!current) return;
    if (e.target === query && e.key === "Enter") read();
    if (e.target === query && e.key === "ArrowDown") {
      e.preventDefault();
      anchors.get(current.hash).focus();
    }
    if (!index.contains(e.target)) return;
    const pos = matches.indexOf(current);
    const move = {ArrowUp: pos - 1, ArrowDown: pos + 1, Home: 0, End: matches.length - 1}[e.key];
    if (Number.isInteger(move)) {
      e.preventDefault();
      choose(matches[move], true);
      anchors.get(current.hash).focus({preventScroll: true});
    }
  });

  route(location.hash.slice(1));
  $("missing").hidden = true;
  $("sections").hidden = false;
})();
