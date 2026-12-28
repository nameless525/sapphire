"""Strict frontend controls. Use the repository's trusted examples verbatim."""
from pathlib import Path
import subprocess
import sys


EXAMPLES = Path(__file__).resolve().parents[2] / "luau"
SIM = "--!strict\n--@sim\n"
STAGE = "--!strict\n--@stage\n"


def check(label, mode, source, status=0, *expected):
    result = subprocess.run([sys.argv[1], mode], input=source, text=True,
                            capture_output=True, timeout=10)
    if (result.returncode != status or (not status and result.stderr)
            or any(part not in result.stderr for part in expected)):
        raise SystemExit(f"{label}: expected exit {status} and {expected}, "
                         f"got {result.returncode}\n{result.stderr}")
    diagnostic = " ".join(result.stderr.split()) if status else "accepted"
    print(f"{label} · {diagnostic}")


def main():
    knell = (EXAMPLES / "knell.luau").read_bytes().decode()
    atomic = (EXAMPLES / "knell_atomic.luau").read_bytes().decode()
    hud = (EXAMPLES / "hud.luau").read_bytes().decode()
    check("Knell", "sim", knell)
    check("Knell atomic", "sim", atomic)
    check("HUD", "stage", hud)
    check("Stage type in Stage", "stage", STAGE + "local function describe(h: HudProjection) return h.hp end")
    check("optional bridge", "sim", SIM + """local function bridge(actor: Actor)
    local id: CitizenId? = Actor.citizen(actor)
    if id then
        local live: Actor? = Social.actor(id)
        if live then Actor.citizen(live) end
    end
end
""")

    # Both shards are present in each process. Only the selected one is visible.
    check("mismatched header", "sim", hud, 2, "expected --!strict and --@sim")
    check("disabled checking", "sim", knell.replace("--!strict", "--!nocheck"), 2, "expected --!strict")
    check("Stage in Sim", "sim", hud.replace(STAGE, SIM), 1, "example:3:1: Unknown global 'Stage'")
    check("Sim in Stage", "stage", knell.replace(SIM, STAGE), 1,
          "example:3:1: Unknown global 'Rule'", "Unknown global 'Events'", "Unknown global 'Tx'")
    check("Sim type in Stage", "stage", STAGE + "local a: Actor", 1, "Unknown type 'Actor'")
    check("Stage type in Sim", "sim", SIM + "local h: HudProjection", 1, "Unknown type 'HudProjection'")
    check("import", "sim", SIM + 'require("./stage.d.luau")', 1, "Unknown global 'require'")
    check("author declaration", "sim", SIM + "declare Stage: any", 1, "example:3:1: Incomplete statement")

    for statement, reason in [
        ("Actor.citizen(id)", "Expected this to be 'Actor', but got 'CitizenId'"),
        ("Social.actor(actor)", "Expected this to be 'CitizenId', but got 'Actor'"),
        ("Social.actor(Actor.citizen(actor))", "Expected this to be 'CitizenId', but got 'CitizenId?'"),
        ("Actor.citizen(id :: Actor)", "Cannot cast 'CitizenId' into 'Actor'"),
        ("Actor.citizen(77 :: Actor)", "Cannot cast 'number' into 'Actor'"),
        ("Actor.citizen(77)", "Expected this to be 'Actor', but got 'number'"),
        ('Actor.citizen({kind="Actor"})', "Expected this to be 'Actor', but got '{ kind: string }'"),
        ("local k = actor.kind", "Key 'kind' not found in external type 'Actor'"),
        ("local n = actor + 1", "Operator '+' could not be applied to operands of types Actor and number"),
    ]:
        body = f"local function probe(actor: Actor, id: CitizenId)\n    {statement}\nend"
        check(statement, "sim", SIM + body, 1, "example:4:", reason)

    check("payload typo", "sim", knell.replace("ev.health", "ev.heath"), 1,
          "example:5:34:", "does not have key 'heath'")
    check("immutable payload", "sim", atomic.replace("return ev.phase", "ev.health = 7\n        return ev.phase"),
          1, "example:5:9: Property health", "read-only")
    check("wrong move", "sim", atomic.replace("phase_shift", "phas_shift"), 1, '"phase_shift"', '"phas_shift"')
    check("wrong HUD field value", "stage", hud.replace("hp_ratio", "hp_foo"), 1,
          "example:4:10:", '"hp_ratio"', '"hp_foo"')

    # Two signals share a payload and optional filter but have distinct keys.
    quest = SIM + """Rule.when(Events.quest_started, {key = "harbor_watch"})
    :run(function(ev) local id: QuestId = ev.quest end)
Rule.when(Events.quest_failed)
    :run(function(ev) local id: QuestId = ev.quest end)
"""
    check("optional quest filter", "sim", quest)
    check("different key", "sim", SIM + "local a: typeof(Events.quest_started) = Events.quest_failed",
          1, '"quest_started"', 'but got `"quest_failed"`')
    check("unexpected argument", "sim", SIM + "Rule.when(Events.phase, nil)", 1, "Argument count mismatch")
    check("unknown quest", "sim", quest.replace("harbor_watch", "harbor_wotch"),
          1, "example:3:", '"harbor_wotch"', '"harbor_watch"')
    check("widened filter", "sim", quest.replace('"harbor_watch"', '"harbor_watch" :: string'),
          1, "example:3:", "but got 'string'")
    check("nominal payload", "sim", quest.replace("local id: QuestId = ev.quest", "Actor.citizen(ev.quest)", 1),
          1, "example:4:", "Expected this to be 'Actor', but got 'QuestId'")
    check("hidden signature", "sim", SIM + "local x = Events.phase.signature", 1, "does not have key 'signature'")
    check("fabricated signal", "sim", SIM + "Rule.when({})", 1, "but got '{  }'")
    check("construction", "sim", SIM + "setmetatable({}, {})", 1, "Unknown global 'setmetatable'")
    check("reflection", "sim", SIM + "getmetatable(Events.phase)", 1, "Unknown global 'getmetatable'")

    # Passing the type checker does not qualify these programs for the SDK.
    check("known gap · any cast", "sim", SIM + "Actor.citizen(77 :: any)")
    check("known gap · extra filter key", "sim", quest.replace("{key =", "{extra = true, key ="))
    discarded = knell.replace("local err = Tx.run", "Tx.run").replace("if err then return end", "")
    extra = hud.replace("hp = ", "hp_foo = 9, hp = ")
    if "local err" in discarded or "Tx.run(" not in discarded or "hp_foo" not in extra:
        raise SystemExit("starter changed, verify the known-gap examples")
    check("known gap · discarded error", "sim", discarded)
    check("known gap · extra HUD key", "stage", extra)

    # The v5 modes add the value globals that the script host registers, and no other.
    library = "local v: vector = vector.create(1, 2, 3)\nprint(math.floor(v.x), bit32.band(5, 4), buffer.create(8))\n"
    for mode in ("sim", "stage", "cook", "test"):
        check(f"v5 {mode} library", f"v5_{mode}", f"--!strict\n--@{mode}\n{library}")
    check("v5 Stage library", "v5_stage", STAGE + 'local t: { [string]: number } = { a = 1 }\n'
          'for k, v in pairs(t) do print(string.format("%s", k), utf8.len(k), math.sin(v), math.cos(v), math.fmod(v, 2)) end\n'
          "print(next(t), pcall(print, 1))")
    for statement, reason in [
        ("os.clock()", "Unknown global 'os'"),
        ("coroutine.running()", "Unknown global 'coroutine'"),
        ("setmetatable({}, {})", "Unknown global 'setmetatable'"),
        ("math.random()", "Key 'random' not found"),
        ("table.sort({ 2, 1 })", "Key 'sort' not found"),
    ]:
        check(f"v5 {statement}", "v5_sim", SIM + statement, 1, "example:3:", reason)
        check(f"v5 Stage {statement}", "v5_stage", STAGE + statement, 1, "example:3:", reason)
    for statement, reason in [
        ("pcall(print)", "Unknown global 'pcall'"),
        ("for k in pairs({ a = 1 }) do print(k) end", "Unknown global 'pairs'"),
        ("math.fmod(3, 2)", "Key 'fmod' not found"),
        ("math.sin(1)", "Key 'sin' not found"),
        ("math.cos(1)", "Key 'cos' not found"),
        ('string.format("%d", 1)', "Key 'format' not found"),
        ("utf8.len('a')", "Unknown global 'utf8'"),
        ("local n: number = vector.create(1, 2, 3)", "Expected this to be 'number', but got 'vector'"),
    ]:
        check(f"v5 {statement}", "v5_sim", SIM + statement, 1, "example:3:", reason)
    # Rule.on and Stage.events.when take the signal and the handler in one call. There the solver infers the payload from
    # the handler, so it accepts a misspelled field whose use fits any type. test_m7_luau_v5 compares the fields of the
    # starters with the IDL. Rule.when has the payload before it sees the handler.
    phase = SIM + "Rule.on(Events.Combat.phase, nil, function(ev%s) %s end)"
    for label, note, body in [
        ("tested field", "", "if ev.heath ~= nil then print(1) end"),
        ("compared field", "", 'if ev.phase == "x" then print(1) end'),
        ("optional field type", ": { read heath: number? }", "print(ev.heath)"),
    ]:
        check(f"known gap · v5 Rule.on {label}", "v5_sim", phase % (note, body))
    check("known gap · v5 Stage.events.when tested field", "v5_stage", STAGE
          + "Stage.events.when(Stage.events.display_changed, function(ev) if ev.heath ~= nil then print(1) end end)")
    check("v5 Rule.on field with a type", "v5_sim", phase % ("", "local h: number = ev.heath print(h)"), 1, "example:3:", "heath")
    check("v5 Rule.when field", "v5_sim", SIM + "Rule.when(Events.Combat.phase):run(function(ev) if ev.heath ~= nil then print(1) end end)",
          1, "example:3:", "Key 'heath' not found in table")
    check("v5 other library", "v5_cook", library, 2, "expected --!strict and --@cook")


if __name__ == "__main__":
    main()
