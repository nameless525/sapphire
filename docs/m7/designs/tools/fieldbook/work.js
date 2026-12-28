"use strict";
// Work IDs and design IDs use separate namespaces. A slice is an alias for a
// package, whereas an early interface has its own prerequisites and users.
function fieldbookWork(book, {node, title, link, fold, address}) {
  const jobs = new Map(book.work.map(w => [w.id, w]));
  const calendar = book.calendar;
  const designs = new Map(book.designs.map(d => [d.id, "D" + d.id + " · " + d.role]));
  const groups = [...designs].sort(([a], [b]) => a - b).map(([id, label]) => [String(id), label]);
  const ordered = [...jobs.keys()].sort(new Intl.Collator("en", {numeric: true}).compare);
  const lookup = new Map();
  const checkpoints = new Map();

  function brief(text) {
    return text.length <= 62 ? text : text.slice(0, 60).replace(/\s+\S*$/, "") + "…";
  }
  const items = book.work.map(w => {
    const kind = w.id === w.owner ? "Package" : "Early interface";
    const item = {
      tag: w.id, hash: "work/" + w.id, name: brief(w.title), work: w,
      group: String(w.design), label: "Design " + designs.get(w.design),
      kicker: kind + " · Phase " + w.phase, text: fold([w.id, w.title, ...w.slices].join(" "))
    };
    for (const id of [w.id, ...w.slices]) lookup.set(id.toLowerCase(), item);
    if (w.qualification) {
      for (const id of [...w.qualification.gates, ...Object.keys(w.qualification.supplies)]) {
        if (!checkpoints.has(id)) checkpoints.set(id, []);
        checkpoints.get(id).push(item);
      }
    }
    return item;
  });

  // Map iteration visits new keys in insertion order, giving a breadth-first
  // traversal. Only a directly edited package seeds its owned interfaces.
  function trace(root) {
    const from = new Map([[root.id, null]]);
    for (const w of book.work) {
      if (w.owner === root.id && w.id !== root.id) from.set(w.id, root.id);
    }
    for (const id of from.keys()) {
      for (const user of jobs.get(id).after) {
        if (!from.has(user)) from.set(user, id);
      }
    }
    return from;
  }

  function reason(input, user) {
    const w = jobs.get(user);
    if (w.owner === input) return "owned interface";
    if (w.finish.includes(input)) return "finish only";
    const label = w.before.find(([id]) => id === input)[1];
    return label === "requires" ? "required by" : label;
  }

  function workLink(id) {
    const w = jobs.get(id);
    const a = link("", "#work/" + id);
    a.append(node("code", "", id), " ", brief(w.title));
    a.title = w.title;
    return a;
  }

  function pathPicker(root, requested, from) {
    const panel = node("div", "path");
    const line = node("div", "pick");
    const label = node("label", "", "Why recheck");
    const select = node("select");
    select.id = label.htmlFor = "trace-target";
    for (const id of ordered) {
      if (from.has(id)) select.append(new Option(id + " · " + brief(jobs.get(id).title), id));
    }
    const finish = root.after.find(id => jobs.get(id).finish.includes(root.id));
    const targets = [...from.keys()].slice(1);
    const indirect = targets.find(id => from.get(id) !== root.id);
    select.value = from.has(requested) ? requested : finish || indirect || targets[0];
    line.append(label, select);
    const chain = node("ol", "chain");
    chain.setAttribute("role", "list");
    chain.setAttribute("aria-live", "polite");
    chain.setAttribute("aria-label", "One shortest path");
    const note = node("p", "method");
    function draw() {
      const path = [];
      for (let id = select.value; id; id = from.get(id)) path.unshift(id);
      chain.replaceChildren();
      for (const id of path) {
        const step = node("li");
        if (from.get(id)) step.append(node("span", "edge", reason(from.get(id), id)));
        step.append(workLink(id));
        chain.append(step);
      }
      if (path.length === 1) {
        note.textContent = "The edit itself needs rechecking.";
      } else {
        const owned = jobs.get(path[1]).owner === root.id;
        note.textContent = "One shortest path from " + root.id + " to " + select.value + ". " +
          (owned ? "An edit to a package also affects its early interfaces. " : "") +
          "Use the impact report for retest order.";
      }
    }
    draw();
    select.addEventListener("change", () => {
      draw();
      address("work/" + root.id + "/" + select.value, true);
    });
    panel.append(line, chain, note);
    return panel;
  }

  function edges(w, inputs) {
    const rows = inputs ? w.before : w.after.map(id => [id, reason(w.id, id)]);
    const box = node("details");
    const kind = inputs ? "Prerequisites" : "Direct users";
    box.append(node("summary", "", kind + " · " + rows.length));
    const list = node("ul");
    for (const [id, relation] of rows) {
      const item = node("li");
      item.append(workLink(id), node("small", "", relation));
      list.append(item);
    }
    box.append(rows.length ? list : node("p", "method", "No direct work links here."));
    return box;
  }

  function commands(id) {
    const section = node("div", "commands");
    section.append(node("h3", "", "From the kit root"));
    for (const tool of ["m7_work.py ", "m7.py --impact "]) {
      const code = node("code", "command", "python3 -ISB designs/tools/" + tool + id);
      code.tabIndex = 0;
      const select = () => window.getSelection()?.selectAllChildren(code);
      code.addEventListener("focus", select);
      code.addEventListener("click", select);
      section.append(code);
    }
    return section;
  }

  function amount(n, unit) {
    return n + " " + unit + (n === 1 ? "" : "s");
  }

  function qualification(q) {
    const panel = node("div", "qualification");
    const intro = node("p", "method");
    intro.append(link("Qualification", q.record), " · ", q.instruction);
    if (q.production) intro.append(" ", link("Production handoffs", q.production));
    if (q.weeks_after_signed_S) intro.append(" Weeks after actual H start · [" + q.weeks_after_signed_S.join(", ") + ").");
    panel.append(intro);
    const gate = key => link(key, "m7-qualification.md#gate-" + key.toLowerCase().replace(".", "-"));
    if (q.gates.length) {
      const direct = node("p", "work-meta");
      direct.append(node("strong", "", "Direct checkpoints"), ...q.gates.map(gate));
      panel.append(direct);
    }
    for (const [sid, targets] of Object.entries(q.supplies)) {
      const row = node("p", "work-meta");
      row.append(link(sid, "m7-acceptance.md#checks-" + sid.toLowerCase()), "supplies", ...targets.map(gate));
      panel.append(row);
    }
    return panel;
  }

  function releaseCalendar() {
    const c = calendar, count = n => n.toLocaleString("en-US");
    const standard = c.cases.find(r => r.pace === c.default_hours);
    const details = node("details", "release");
    details.append(node("summary", "", "Release calendar · " + standard.release.join("–") +
      " weeks at " + standard.pace + " h/week"));
    const path = node("p");
    path.append(count(c.effort) + " owner-days over " + c.days + " engineering days. Allow " +
      c.content_days + " working days after signed S107.Q for production before ",
      link("LC8", "#work/LC8"), ". The plan puts ", link("LC9", "#work/LC9"), " and ", link("AK20", "#work/AK20"),
      " at S readiness on day " + c.before_S_days + ". Start ", link("L32", "#work/L32"),
      " only after signed S and all non-H approvals. Allow " + c.after_signed_S_days +
      " working days from actual H start through ", link("L36", "#work/L36"), ".");
    const table = node("table");
    table.append(node("caption", "", "Weeks from verified M6 handoff"));
    const head = table.createTHead().insertRow();
    for (const label of ["Continuity h/week", "Play per wave", "Signed S", "Final decision"]) {
      head.append(node("th", "", label));
    }
    const body = table.createTBody();
    for (const r of c.cases) {
      const row = body.insertRow();
      const hours = node("th", "", r.pace + (r.conditional ? " conditional" : " default"));
      hours.scope = "row";
      row.append(hours, node("td", "", r.play), node("td", "", r.signed.join("–")),
        node("td", "", r.release.join("–")));
    }
    details.append(path, table, node("p", "basis",
      "Only the three 300-hour Continuity histories can exceed ten hours a week. Each faster pace requires " +
      "independent validation and approval before recruitment and the common lock. Keep the same pace in both waves."),
      node("p", "method", c.exclusions));
    for (const stage of ["S", "H"]) {
      const s = c.staff[stage];
      const row = node("p", "method");
      row.append(node("strong", "", stage === "S" ? "S rehearsal" : "H final"),
        " · " + s.script_readers + " script readers over " + amount(s.script_days, "day") +
        " after references. After all recalls and joint admission, " + s.human_readers +
        " readers review " + s.histories + " histories over " + amount(s.human_days, "day") + ".");
      details.append(row);
    }
    details.append(node("p", "method", "Reserve " + count(c.reserved_reader_hours) + " reader-hours, including " +
      count(c.window_reader_hours) + " for " + count(c.review_hours) + " hours of core reads and " + c.standby_reader_hours +
      " on standby. Sign and book any weekly relief before dispatch."));
    const relief = node("p", "method");
    for (const stage of ["S", "H"]) {
      const r = c.relief[stage];
      relief.append(stage + " relief uses " + r.scripts + " script readers and " + r.readers +
        " human readers and adds " + amount(r.weeks, "week") + ". ");
    }
    details.append(relief);
    const links = node("p", "work-meta");
    links.append(link("Qualification plan", "m7-qualification.md"), link("Check timing", "release-study/calculator.html"));
    details.append(links);
    return details;
  }

  function assignment(w) {
    const job = w.delivery;
    if (!job || !calendar) return node("p", "notice", "The fieldbook data needs a rebuild to show the active assignment.");
    const slot = n => job.stage + String(n).padStart(2, "0");
    const span = ({start, end}) => "days [" + start + ", " + end + ")";
    const panel = node("section", "delivery");
    const row = node("p", "work-meta");
    row.append(link("Active " + calendar.strategy + " plan", w.delivery_record),
      node("strong", "", "Lead slot " + slot(job.lead) + " · " + span(job)),
      node("span", "", job.critical ? "Critical path" : "Total float · " + amount(job.total_float, "day")));
    panel.append(row);
    const effort = node("p", "method");
    if (w.id === w.owner) {
      effort.append(node("strong", "", amount(w.planned_days, "owner-day") + " planned"),
        " · " + w.days + " direct + " + job.coordination_days + " coordination.");
      if (w.planned_days !== job.effort) {
        effort.append(" This includes " + amount(w.planned_days - job.effort, "day") +
          " for early interfaces and " + amount(job.effort, "day") + " for this assignment.");
      }
    } else {
      effort.append("Paid interface · " + amount(w.planned_days, "owner-day") + " included in ",
        link("package " + w.owner, "#work/" + w.owner), ".");
    }
    panel.append(effort, node("p", "finish", w.release_hold));
    if (w.qualification) panel.append(qualification(w.qualification));
    const split = job.split;
    if (split) {
      const detail = node("details", "assignments");
      detail.append(node("summary", "", "Lead, " + amount(job.helpers.length, "helper") + " and merge check"));
      function task(label, text) {
        const p = node("p");
        p.append(node("strong", "", label + " · "), text);
        detail.append(p);
      }
      task("Lead slot " + slot(job.lead) + " · " + amount(split.head, "day") + " preparation + " +
        amount(split.main, "day") + " implementation", split.lead_work);
      for (const helper of job.helpers) {
        task("Helper slot " + slot(helper.slot) + " · " + span(helper), helper.work);
      }
      task("Merge check · " + amount(job.coordination_days, "day") + " coordination + " +
        amount(split.tail, "day") + " verification", split.merge_check);
      panel.append(detail);
    }
    panel.append(releaseCalendar());
    return panel;
  }

  function implementation(w) {
    const info = w.implementation;
    const panel = node("details", "implementation");
    panel.append(node("summary", "", "Implementation checks · " + Object.keys(info.scenarios).join(", ")));
    const cost = node("p");
    cost.append(link("Direct estimate", "m7-estimates.md#estimate-" + w.id.toLowerCase()),
      " · " + info.prior + " prior + " + info.build + " build + " + info.verify + " verification = " +
      amount(w.days, "owner-day") + ". " + info.basis);
    panel.append(cost);
    for (const [name, text] of Object.entries(info.tasks)) {
      const p = node("p");
      p.append(node("strong", "", name + " · "), text);
      panel.append(p);
    }
    const visits = node("div", "work-meta");
    for (const [sid, exits] of Object.entries(info.scenarios)) {
      visits.append(link(sid + " · " + exits.join(", "), "m7-acceptance.md#checks-" + sid.toLowerCase()));
    }
    const sources = node("div", "work-meta");
    sources.append(link("Implementation register", "m7-integration.md#work-" + w.id.toLowerCase()));
    for (const span of info.passages) sources.append(link("Design " + span, info.design + "#" + span));
    for (const test of info.tests) sources.append(link(test, "tools/" + test + ".py"));
    for (const row of info.timings) sources.append(link(row, "#timings/" + row));
    panel.append(node("strong", "", "Scenario · phase · exit"), visits, sources);
    if (info.groups.length) panel.append(node("p", "", "M6 line 78 · " + info.groups.join(", ")));
    return panel;
  }

  function render(entry, w, requested) {
    const meta = node("p", "work-meta");
    meta.append(link("Package plan", w.href), link("Design " + designs.get(w.design), "#D" + w.design));
    entry.replaceChildren(title(w.title, w.title.length > 90 ? "work-long" : "work-title"), meta, assignment(w));
    if (w.slices.length) entry.append(node("p", "slices", "Work slices in " + w.id + " · " + w.slices.join(", ")));
    if (w.finish.length) {
      const join = node("p", "finish", "Before completion, review ");
      w.finish.forEach((id, i) => {
        if (i) join.append(i === w.finish.length - 1 ? " and " : ", ");
        join.append(link(id, "#work/" + id));
      });
      join.append(". These inputs leave the private start unchanged.");
      entry.append(join);
    }
    if (w.implementation) entry.append(implementation(w));
    const adjacent = node("nav", "adjacent");
    adjacent.setAttribute("aria-label", "Direct work links");
    adjacent.append(edges(w, true), edges(w, false));
    entry.append(adjacent);

    const {nodes, packages, scenarios, exits} = w.impact;
    const from = trace(w);
    const scope = node("p", "scope");
    if (from.size === nodes) {
      const work = nodes === packages ? amount(nodes, "package") : amount(nodes, "item");
      const breakdown = nodes === packages ? "" :
        " (" + amount(packages, "package") + ", " + amount(nodes - packages, "early interface") + ")";
      scope.append(node("strong", "", work + " to recheck"), " including " + w.id + breakdown + ". " +
        "The edit touches " + amount(scenarios, "scenario") + " and " + amount(exits, "linked exit") + ".");
      entry.append(scope);
      if (nodes > 1) entry.append(pathPicker(w, requested, from));
    } else {
      entry.append(node("p", "notice", "The graph and impact counts disagree. Check the impact report."));
    }

    const context = node("div", "context");
    if (w.gates.length) context.append(node("span", "", "Ordering gates · " + w.gates.join(", ")));
    if (w.external.length) context.append(node("span", "", "M6 inputs · " + w.external.join(", ")));
    entry.append(context, node("p", "method", "Working days start after verified M6 handoff, still open. " +
      "The plan assumes no extra waits. H moves with signed S evidence. Check global invariants and final sign-off separately."), commands(w.id));
  }

  return {key: "work", noun: "work item", category: "design", groups, items, lookup, checkpoints, render,
    selection: lookup.get("r3")};
}
