// Sapphire Engine M7 — jolt_v2: one networked session over a scene, the gate at K, K + 1 and K + 60, and the
// comparison of a world with the same steps on another broadphase tree. J6 and the program jolt_v2_points use this file.
#pragma once

#include "jolt_v2_scenes.h"

#include <cstdio>
#include <string>

namespace sapphire::jolt_v2 {

// The blocks that a session leases when it opens.
struct SessionMemory {
    std::vector<uint64_t> words;
    RecorderMemory view;

    SessionMemory(size_t pool, size_t image, size_t overlay) {
        const size_t in_ring = std::min(pool, kPoolInRing), beside = pool - in_ring;
        words.assign((align8(image) + align8(in_ring) + align8(beside) + align8(overlay)) / 8, 0);
        uint8_t *at = reinterpret_cast<uint8_t *>(words.data());
        const auto take = [&](size_t n) {
            const Span<uint8_t> s{at, n};
            at += align8(n);
            return s;
        };
        view.image = take(image), view.pool = take(in_ring), view.extension = take(beside), view.overlay = take(overlay);
    }
};

// Controls. Each leaves out one rule or damages one record, and the session must then show it.
enum class Fault : uint32_t { None, LostWakes, LostMoves, LostLog, FlippedBit, StaleContacts, LiveFlag, KeptOverflow };
constexpr const char *kFaultNames[] = {"none", "lost_wakes", "lost_moves", "lost_log", "flipped_bit", "stale_contacts", "live_flag", "kept_overflow"};

// A scene with a recorder on it.
struct RecordedScene {
    SceneWorld world;
    SessionMemory memory;
    SapphirePhysicsDeltaRecorder rec;
    Fault fault;

    RecordedScene(const SceneConfig &c, size_t pool, size_t image, size_t overlay, Fault f = Fault::None)
        : world(c), memory(pool, image, overlay), rec(world.view, memory.view), fault(f) {
        world.recorder = &rec;
        world.lose_wakes = f == Fault::LostWakes, world.lose_moved = f == Fault::LostMoves;
    }
    ~RecordedScene() { world.recorder = nullptr; }
    RecordedScene(const RecordedScene &) = delete;
    RecordedScene &operator=(const RecordedScene &) = delete;

    void predicted_step(uint32_t t, const Input &in) {
        rec.begin_tick();
        if (fault == Fault::LostLog) rec.log.ring = nullptr;
        world.step(t, in);
        rec.end_tick(t);
    }
    bool try_point(uint32_t t, size_t limit) {
        if (fault == Fault::LiveFlag) use_live_flags();
        return rec.try_point(t, limit);
    }
    uint64_t rewind(uint64_t t) {
        if (fault == Fault::LiveFlag) use_live_flags();
        if (fault == Fault::FlippedBit) {
            for (size_t i = 0; i < rec.ring.count(); ++i) {
                const TickEntry &e = rec.ring.at(i);
                if (e.phys_len != 0) *rec.ring.byte(e.begin + e.game_len + e.phys_len / 2) ^= 4;
            }
        }
        if (fault != Fault::StaleContacts) return rec.rewind(t);
        FlatMemoryStateRecorder contacts(1u << 20);
        world.sys.SaveState(contacts, EStateRecorderState::Contacts);
        const uint64_t c = rec.rewind(t);
        contacts.SetIsLastPart(true);
        if (c != SapphirePhysicsDeltaRecorder::kNoPoint && !world.sys.RestoreState(contacts)) std::abort();
        return c;
    }

private:
    // As if a restore took allow_sleeping from the live body and not from the pose record.
    void use_live_flags() {
        if (!rec.image.valid) return;
        const Span<uint8_t> m = rec.image.memory();
        ImageHeader h;
        std::memcpy(&h, m.data, sizeof(h));
        h.pose_check = 0;
        for (uint32_t i = 0; i < h.pose_count; ++i) {
            uint16_t slot;
            bool allow;
            uint8_t *p = const_cast<uint8_t *>(rec.image.pose(i, slot, allow));
            const Body *b = rec.port.mover(slot);
            if (b != nullptr) slot = static_cast<uint16_t>(slot | (b->GetAllowSleeping() ? 0x8000u : 0u));
            std::memcpy(p + kPoseBytes, &slot, 2);
            h.pose_check ^= crc32c(0, p, RestoreImage::kPoseRecord);
        }
        std::memcpy(m.data, &h, sizeof(h));
    }
};

struct SessionConfig {
    SceneConfig scene;
    TierBudget tier = kTierML;
    uint64_t seed = 0;   // another set of player inputs
    uint32_t ticks = 600;
    uint32_t lag = 5;    // ticks until the inputs of the other players are known
    uint32_t jitter = 0; // up to so many more
    uint32_t every = 0;  // 0: paced points; n: a point every n ticks, without the pacing limit
    Fault fault = Fault::None;
    bool guard_allocations = false; // count what the recorder asks of the heap (J6 only: the guard is process-wide)
};

struct SessionResult {
    uint32_t wrong_ticks = 0;     // a confirmed tick, or a restored one, whose state differs from the reference
    uint32_t refused_restores = 0; // a restore that ended in the full resync path: the session stops
    uint32_t reruns_different = 0; // a confirmed tick that ran again with another result
    uint64_t update_errors = 0;   // steps in which PhysicsSystem::Update reported an error
    uint32_t rollbacks = 0, overflows = 0, wakes = 0;
    uint32_t awake_max = 0, pairs_max = 0;
    size_t ring_high = 0, image_high = 0, work_high = 0;
    uint64_t steps = 0, digest = 0, allocations = 0, arena_hits = 0;
    uint64_t wait_window = 0, wait_pool = 0, wait_image = 0;
    // Per frame: ticks behind and steps. Per point: bytes and distance. Per correction: ticks behind E, ticks before C.
    std::vector<uint32_t> delay, execs, delta, gap, back, back_c, ring_used;
    std::vector<uint32_t> point_ns, base_ns, restore_ns, step_ns;

    bool exact() const { return wrong_ticks == 0 && refused_restores == 0 && reruns_different == 0 && update_errors == 0; }
    uint32_t late_frames() const { return static_cast<uint32_t>(std::count_if(delay.begin(), delay.end(), [](uint32_t d) { return d > 0; })); }
    // Frames in which the player sees no predicted tick at all.
    uint32_t unpredicted_frames(uint32_t lag) const { return static_cast<uint32_t>(std::count_if(delay.begin(), delay.end(), [lag](uint32_t d) { return d >= lag; })); }
};
inline uint32_t max_of(const std::vector<uint32_t> &v) { return v.empty() ? 0 : *std::max_element(v.begin(), v.end()); }
inline uint32_t rank_of(std::vector<uint32_t> v, size_t pct) { // as rank() in run_points.py
    if (v.empty()) return 0;
    std::sort(v.begin(), v.end());
    return v[std::min(v.size() - 1, v.size() * pct / 100)];
}
inline uint32_t contact_pairs(const RestoreImage &image) {
    uint32_t n = 0;
    if (image.valid) std::memcpy(&n, image.contacts().data + 1, 4);
    return n;
}

// The state after every tick when all inputs are known at once. The last one is kept: many sessions share it.
inline const std::vector<uint64_t> &reference_states(const SessionConfig &c) {
    static std::string kept_key;
    static std::vector<uint64_t> kept;
    SceneConfig s = c.scene;
    s.workers = 1;
    char key[256];
    std::snprintf(key, sizeof(key), "%u %u %u %u %u %u %u %u %u %u %u %u %d %d %d %d %llu %u", static_cast<unsigned>(s.scene), s.bodies, s.contacts, s.rubble, s.crates, s.stir,
                  s.tester, s.sleepers, s.wake_far, s.log_records, s.barrier, s.teleport, s.toggle, s.listener, s.prime, s.push_far, static_cast<unsigned long long>(c.seed), c.ticks);
    if (kept_key != key) {
        SceneWorld w(s);
        kept.assign(1, w.hash());
        for (uint32_t t = 1; t <= c.ticks; ++t) {
            w.step(t, real_input(c.seed, t));
            kept.push_back(w.hash());
        }
        kept_key = key;
    }
    return kept;
}

// One peer. In each frame it learns the inputs up to now - lag, corrects, and runs up to eight steps.
inline SessionResult run_session(const SessionConfig &c) {
    SessionResult o;
    const std::vector<uint64_t> &ref = reference_states(c);
    RecordedScene s(c.scene, c.tier.pool, c.tier.image, c.tier.overlay, c.fault);
    SceneWorld &w = s.world;
    SapphirePhysicsDeltaRecorder &rec = s.rec;
    for (auto *v : {&o.delay, &o.execs, &o.delta, &o.gap, &o.back, &o.back_c, &o.ring_used, &o.point_ns, &o.base_ns, &o.restore_ns, &o.step_ns}) v->reserve(c.ticks * 8 + 64);
    std::vector<uint64_t> h(c.ticks + 1, 0);
    std::vector<Input> used(c.ticks + 1);
    h[0] = w.hash();
    uint32_t E = 0, C = 0, top = 0, seen = 0, refused = 0;
    const auto timed = [&](std::vector<uint32_t> &times, auto &&f) {
        const uint64_t t0 = now_wall_ns();
        if (c.guard_allocations) {
            ArmedAllocGuard armed(o.allocations, o.arena_hits);
            f();
        } else {
            f();
        }
        times.push_back(static_cast<uint32_t>(now_wall_ns() - t0));
    };
    const auto wrong = [&](const char *what, uint32_t t) {
        if (o.wrong_ticks++ == 0 && c.fault == Fault::None && w.errors == 0) std::fprintf(stderr, "%s, seed %llu: %s, tick %u\n", kSceneNames[static_cast<size_t>(c.scene.scene)], static_cast<unsigned long long>(c.seed), what, t);
    };
    const auto verify_to = [&](uint32_t to) {
        while (C < to) {
            ++C;
            if (h[C] != ref[C]) wrong("wrong confirmed tick", C);
        }
    };
    const auto go_back = [&](uint32_t to) { // false: the session is over
        uint64_t back = 0;
        timed(o.restore_ns, [&] { back = s.rewind(to); });
        if (back == SapphirePhysicsDeltaRecorder::kNoPoint) {
            ++o.refused_restores;
            return false;
        }
        w.slept.clear();
        o.back.push_back(E - static_cast<uint32_t>(back));
        E = static_cast<uint32_t>(back);
        o.back_c.push_back(C - std::min(C, E)); // confirmed ticks that run again
        if (w.hash() != h[E]) wrong("wrong restore", E);
        return true;
    };
    for (uint32_t now = 1; now <= c.ticks + c.lag + c.jitter && C < c.ticks && o.refused_restores == 0; ++now) {
        const uint32_t late = c.lag + (c.jitter == 0 ? 0 : static_cast<uint32_t>(mix64(c.seed * 31 + now * 7 + 11) % (c.jitter + 1)));
        seen = std::max(seen, now > late ? now - late : 0u); // inputs arrive in order; a late packet brings several
        const uint32_t known = std::min(seen, c.ticks), target = std::min(now, c.ticks);
        uint32_t bad = 0, budget = kPointWindow, fresh = 0, ex = 0;
        for (uint32_t t = C + 1; t <= std::min(known, E) && bad == 0; ++t) {
            if (!same_input(used[t], real_input(c.seed, t))) bad = t;
        }
        verify_to(bad != 0 ? bad - 1 : std::min(known, E));
        rec.confirm(C);
        if (bad != 0) {
            ++o.rollbacks;
            if (!go_back(bad - 1)) break;
        }
        while (E < target && budget != 0) {
            const uint32_t t = E + 1;
            const bool sure = t <= known;
            if (!sure && t == refused) break;
            if (t > top && fresh == 4) break;
            if (!sure) {
                if (t == c.scene.barrier) break; // a body is created or removed: wait for the inputs
                if (E == C) {
                    if (!rec.image.valid || rec.image.tick() != E || rec.ring.count() != 0) timed(o.base_ns, [&] { rec.rebase(E); });
                } else if (rec.image.valid && rec.image.tick() < E) {
                    const uint32_t age = E - static_cast<uint32_t>(rec.image.tick());
                    if (c.every == 0 || age >= c.every) {
                        bool stored = false;
                        timed(o.point_ns, [&] { stored = s.try_point(E, c.every != 0 ? rec.ring.delta_room() : rec.delta_limit(E)); });
                        if (stored) o.delta.push_back(static_cast<uint32_t>(rec.delta_bytes)), o.gap.push_back(age);
                    }
                }
                o.pairs_max = std::max(o.pairs_max, contact_pairs(rec.image));
                const PointAdmit a = rec.admit();
                if (a != PointAdmit::Ok) {
                    ++(a == PointAdmit::NoImage ? o.wait_image : a == PointAdmit::WindowFull ? o.wait_window : o.wait_pool);
                    break;
                }
            }
            used[t] = sure ? real_input(c.seed, t) : predicted_input(c.seed, t, known);
            bool overflow = false;
            const uint64_t t0 = now_wall_ns();
            if (sure) {
                rec.drop(); // no record: the next predicted tick takes a new base
                w.step(t, used[t]);
            } else {
                rec.begin_tick();
                if (c.fault == Fault::LostLog) rec.log.ring = nullptr;
                w.step(t, used[t]);
                overflow = rec.log.overflow;
                rec.end_tick(t);
            }
            o.step_ns.push_back(static_cast<uint32_t>(now_wall_ns() - t0));
            o.awake_max = std::max(o.awake_max, static_cast<uint32_t>(w.sys.GetNumActiveBodies(EBodyType::RigidBody)));
            ++o.steps, --budget, ++ex;
            if (overflow) {
                ++o.overflows;
                if (c.fault != Fault::KeptOverflow) {
                    // The log holds every write that was made, so the tick can be undone. It runs again on confirmed input.
                    E = t;
                    if (!go_back(t - 1)) break;
                    refused = t;
                    continue;
                }
            }
            if (!sure) o.ring_used.push_back(static_cast<uint32_t>(rec.ring.used()));
            fresh += t > top ? 1 : 0;
            top = std::max(top, t);
            E = t;
            const uint64_t now_hash = w.hash();
            if (t <= C && now_hash != h[t]) ++o.reruns_different; // a confirmed tick again: publish nothing, compare
            h[t] = now_hash;
            if (sure) verify_to(t);
        }
        if (now <= c.ticks) o.delay.push_back(target - E), o.execs.push_back(ex);
    }
    if (C < c.ticks && o.refused_restores == 0) ++o.wrong_ticks; // the session stood still
    o.ring_high = rec.ring.high, o.image_high = rec.image.high, o.work_high = rec.work.high;
    o.wakes = static_cast<uint32_t>(s.world.wakes_seen);
    o.update_errors = w.errors;
    o.digest = 1469598103934665603ULL;
    for (uint64_t x : h) o.digest = mix64(o.digest ^ x);
    return o;
}

// ---- the gate: K, K + 1 and K + 60 ------------------------------------------------------------------
inline bool equal_bytes(SceneWorld &a, SceneWorld &b) { // the full stock state, the characters and the gameplay words
    a.hash(), b.hash();
    return a.all.size == b.all.size && std::memcmp(a.all.buf.data, b.all.buf.data, a.all.size) == 0;
}
struct GateCase {
    uint32_t spacing = 0, m = 0, lead = 0; // ticks between points (9: none), predicted ticks, confirmed ticks after the base
    bool admitted = false, moved = false, restored = false, k = false, k1 = false, k60 = false;
    uint32_t awake = 0, wakes = 0;
    size_t state_bytes = 0, ring_high = 0;
    int concurrency = 0;
    bool equal() const { return admitted && moved && restored && k && k1 && k60; }
};
constexpr size_t kGateCases = 21;

// A world runs to K, predicts M ticks with other inputs, goes back, and is compared with one that never predicted.
inline std::vector<GateCase> run_gate(const SceneConfig &scene, const TierBudget &tier, uint32_t at, Fault fault = Fault::None) {
    std::vector<GateCase> out;
    for (uint32_t spacing : {1u, 2u, 3u, 4u, 9u}) {
        for (uint32_t m : {1u, 4u, 8u}) {
            for (uint32_t lead : {0u, 2u}) {
                if (lead + m > kPointWindow || (lead != 0 && spacing <= lead)) continue;
                SceneConfig one = scene;
                one.workers = 1;
                RecordedScene s(scene, tier.pool, tier.image, tier.overlay, fault);
                SceneWorld &w = s.world, clean(one);
                SapphirePhysicsDeltaRecorder &rec = s.rec;
                GateCase g;
                g.spacing = spacing, g.m = m, g.lead = lead;
                const uint32_t base = at - lead;
                std::vector<uint64_t> h(at + 1);
                const auto real = [](uint32_t t) { return real_input(0, t); };
                for (uint32_t t = 1; t <= base; ++t) w.step(t, real(t)), clean.step(t, real(t));
                g.admitted = rec.rebase(base);
                for (uint32_t t = base + 1; t <= at + m && g.admitted; ++t) {
                    Input in = real(t);
                    if (t > at) {
                        in = real(t + 5000); // other inputs
                        in.press[1] = t == at + 1 ? 1 : 0;
                    } else {
                        clean.step(t, in);
                    }
                    if (t > base + 1 && (t - 1 - base) % spacing == 0) g.admitted = s.try_point(t - 1, rec.ring.delta_room());
                    g.admitted = g.admitted && rec.admit() == PointAdmit::Ok;
                    if (!g.admitted) break;
                    s.predicted_step(t, in);
                    if (t <= at) h[t] = w.hash();
                }
                g.awake = w.sys.GetNumActiveBodies(EBodyType::RigidBody);
                g.moved = !equal_bytes(w, clean);
                const uint64_t c = g.admitted ? s.rewind(at) : SapphirePhysicsDeltaRecorder::kNoPoint;
                w.slept.clear();
                g.restored = c != SapphirePhysicsDeltaRecorder::kNoPoint && c <= at;
                rec.drop();
                w.recorder = nullptr;
                for (uint32_t t = static_cast<uint32_t>(g.restored ? c : at) + 1; t <= at; ++t) {
                    w.step(t, real(t));
                    g.restored = g.restored && w.hash() == h[t];
                }
                g.k = equal_bytes(w, clean);
                w.step(at + 1, real(at + 1)), clean.step(at + 1, real(at + 1));
                g.k1 = equal_bytes(w, clean);
                for (uint32_t t = at + 2; t <= at + 60; ++t) w.step(t, real(t)), clean.step(t, real(t));
                g.k60 = equal_bytes(w, clean) && w.errors == 0 && clean.errors == 0;
                g.state_bytes = clean.all.size, g.ring_high = rec.ring.high, g.concurrency = w.jobs->GetMaxConcurrency();
                g.wakes = static_cast<uint32_t>(w.wakes_seen);
                out.push_back(g);
            }
        }
    }
    return out;
}

// ---- the order in which the broadphase reports bodies must not reach the result ---------------------
// World b does the same steps as world a, but its tree is different in every tick: it is built again, or widened by
// steps with other inputs that a full stock restore takes back. Returns the first tick that differs, 0 for none.
struct ShakeResult {
    uint32_t first_wrong = 0;
    uint64_t errors = 0;
};
inline ShakeResult run_shake(const SceneConfig &scene, uint64_t seed, uint32_t ticks) {
    ShakeResult o;
    SceneConfig one = scene;
    one.workers = 1;
    SceneWorld a(one), b(scene);
    FlatMemoryStateRecorder keep{1u << 21};
    std::vector<uint32_t> game;
    for (uint32_t t = 1; t <= ticks && o.first_wrong == 0; ++t) {
        const uint64_t dice = mix64(seed * 7919 + t * 131 + 17);
        if (dice % 3 == 0) b.sys.OptimizeBroadPhase();
        if (dice % 3 == 1) {
            keep.Clear();
            keep.SetIsLastPart(true);
            b.sys.SaveState(keep, EStateRecorderState::All);
            for (const auto &c : b.chars) c->SaveState(keep);
            game = b.game;
            const uint32_t n = 1 + static_cast<uint32_t>((dice >> 8) % 3);
            for (uint32_t k = 0; k < n; ++k) b.step(t + k, real_input(seed, t + k + 7000));
            keep.Rewind();
            if (keep.failed || !b.sys.RestoreState(keep)) std::abort();
            for (const auto &c : b.chars) c->RestoreState(keep);
            std::copy(game.begin(), game.end(), b.game.begin());
            b.slept.clear();
        }
        a.step(t, real_input(seed, t)), b.step(t, real_input(seed, t));
        if (a.hash() != b.hash()) o.first_wrong = t;
    }
    o.errors = a.errors + b.errors;
    return o;
}

} // namespace sapphire::jolt_v2
