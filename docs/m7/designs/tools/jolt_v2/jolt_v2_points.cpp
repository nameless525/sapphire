// Sapphire Engine M7 — jolt_v2_points: the long tests of the restore points, one scene per call. run_points.py builds
// it, calls it and judges the numbers. J6 runs a short selection of the same sessions inside the FFI suite.
//
//   session  a peer with late inputs against the run without prediction, one JSON line per seed
//   gate     K, K + 1 and K + 60 for 1, 4 and 8 ticks, 21 cases
//   shake    the same steps on another broadphase tree in every tick
//   flips    every bit of the delta, the logs, the ring entries and the image, one at a time
//   refusals an image with right checksums and one wrong value: each check before a write, alone
//   sizes    the delta over 1 to 8 ticks, and with the contact stream coded at equal offsets
#include "jolt_v2_session.h"

#include <functional>
#include <map>
#include <string>

#include <signal.h>
#include <sys/wait.h>
#include <unistd.h>

using namespace sapphire::jolt_v2;

extern "C" uint32_t jolt_v2_init_runtime(void);

namespace {

void put_list(const char *name, const std::vector<uint32_t> &v, bool last = false) {
    std::printf("\"%s\":[", name);
    for (size_t i = 0; i < v.size(); ++i) std::printf("%s%u", i != 0 ? "," : "", v[i]);
    std::printf("]%s", last ? "" : ",");
}
unsigned long long ull(uint64_t v) { return v; }

int cmd_session(SessionConfig c, uint32_t seeds) {
    int code = 0;
    const uint64_t first = c.seed;
    for (c.seed = first; c.seed < first + seeds; ++c.seed) {
        const SessionResult o = run_session(c);
        std::printf("{\"seed\":%llu,\"wrong_ticks\":%u,\"refused_restores\":%u,\"reruns_different\":%u,\"update_errors\":%llu,\"rollbacks\":%u,\"overflows\":%u,\"wakes\":%u,\"awake_max\":%u,\"pairs_max\":%u,"
                    "\"ring_high\":%zu,\"image_high\":%zu,\"work_high\":%zu,\"steps\":%llu,\"wait_window\":%llu,\"wait_pool\":%llu,\"wait_image\":%llu,\"digest\":\"%016llx\",",
                    ull(c.seed), o.wrong_ticks, o.refused_restores, o.reruns_different, ull(o.update_errors), o.rollbacks, o.overflows, o.wakes, o.awake_max, o.pairs_max, o.ring_high, o.image_high,
                    o.work_high, ull(o.steps), ull(o.wait_window), ull(o.wait_pool), ull(o.wait_image), ull(o.digest));
        put_list("delay", o.delay), put_list("execs", o.execs), put_list("delta", o.delta), put_list("gap", o.gap), put_list("back", o.back), put_list("back_c", o.back_c), put_list("ring_used", o.ring_used);
        put_list("step_ns", o.step_ns), put_list("point_ns", o.point_ns), put_list("base_ns", o.base_ns), put_list("restore_ns", o.restore_ns, true);
        std::printf("}\n");
        if (!o.exact()) code = 1;
    }
    return code;
}

int cmd_gate(const SessionConfig &c, uint32_t at) {
    int bad = 0;
    for (const GateCase &g : run_gate(c.scene, c.tier, at, c.fault)) {
        std::printf("{\"spacing\":%u,\"m\":%u,\"lead\":%u,\"admitted\":%d,\"moved\":%d,\"restored\":%d,\"k\":%d,\"k1\":%d,\"k60\":%d,\"awake\":%u,\"wakes\":%u,\"state_bytes\":%zu,\"ring\":%zu,\"concurrency\":%d}\n", g.spacing, g.m,
                    g.lead, g.admitted, g.moved, g.restored, g.k, g.k1, g.k60, g.awake, g.wakes, g.state_bytes, g.ring_high, g.concurrency);
        bad += g.equal() ? 0 : 1;
    }
    return bad != 0 ? 1 : 0;
}

int cmd_shake(const SessionConfig &c, uint32_t seeds) {
    int code = 0;
    for (uint64_t seed = c.seed; seed < c.seed + seeds; ++seed) {
        const ShakeResult r = run_shake(c.scene, seed, c.ticks);
        std::printf("{\"seed\":%llu,\"first_wrong\":%u,\"errors\":%llu}\n", ull(seed), r.first_wrong, ull(r.errors));
        code |= r.first_wrong != 0 || r.errors != 0 ? 1 : 0;
    }
    return code;
}

int cmd_sizes(const SessionConfig &c) {
    SceneWorld w(c.scene);
    std::vector<std::unique_ptr<SessionMemory>> memory;
    std::vector<std::unique_ptr<SapphirePhysicsDeltaRecorder>> r;
    for (int i = 0; i < 9; ++i) {
        memory.push_back(std::make_unique<SessionMemory>(kPoolInRing, 1u << 21, 8u << 20));
        r.push_back(std::make_unique<SapphirePhysicsDeltaRecorder>(w.view, memory.back()->view));
        w.observers.push_back(r.back().get());
    }
    if (!r[0]->rebase(0)) return 1;
    std::vector<uint32_t> by[9], plain, image, awake, pairs, head, bodies, contacts, constraints, characters;
    std::vector<uint8_t> code(1u << 21);
    for (uint32_t t = 1; t <= c.ticks; ++t) {
        w.step(t, real_input(c.seed, t));
        for (uint32_t s = 1; s <= std::min(t, 8u); ++s) {
            SapphirePhysicsDeltaRecorder &o = *r[(t - s) % 9];
            if (!o.encode(1u << 21)) return 1;
            by[s].push_back(static_cast<uint32_t>(o.delta_bytes));
            if (s != 1) continue;
            const DeltaParts &p = o.parts;
            for (const auto &[list, n] : {std::pair{&head, p.head}, {&bodies, p.bodies}, {&contacts, p.contacts}, {&constraints, p.constraints}, {&characters, p.characters}}) list->push_back(static_cast<uint32_t>(n));
            size_t n = 0;
            const Span<const uint8_t> a = o.work.contacts(), b = o.image.contacts();
            if (!encode_xor_words(a.data, a.size, b.data, b.size, code.data(), code.size(), n)) return 1;
            plain.push_back(static_cast<uint32_t>(o.delta_bytes - p.contacts + 8 + n)); // the two lengths stay
        }
        SapphirePhysicsDeltaRecorder &n = *r[t % 9];
        if (!n.rebase(t)) return 1;
        image.push_back(n.image.header().front);
        pairs.push_back(contact_pairs(n.image));
        awake.push_back(w.sys.GetNumActiveBodies(EBodyType::RigidBody));
    }
    std::printf("{\"errors\":%llu,\"digest\":\"%016llx\",", ull(w.errors), ull(w.hash()));
    for (int s = 1; s <= 8; ++s) put_list(("d" + std::to_string(s)).c_str(), by[s]);
    put_list("equal_offsets", plain), put_list("image", image), put_list("awake", awake), put_list("pairs", pairs), put_list("head", head);
    put_list("bodies", bodies), put_list("contacts", contacts), put_list("constraints", constraints), put_list("characters", characters, true);
    std::printf("}\n");
    return w.errors != 0 ? 1 : 0;
}

// ---- damaged records -------------------------------------------------------------------------------
// With the checksums, every damage must be refused before the first write, so all cases run in this process. When the
// checksums are made again after the damage, the decoder stands alone. It may then accept a wrong state, whose digest
// differs, but it must never end by a signal or run without an end: each case runs in a child process.
struct FlipCount {
    uint32_t refused = 0, differs = 0, equal = 0, signals = 0;
};
int cmd_flips(SessionConfig c, uint32_t at, uint32_t stride, bool direct, bool remake) {
    const uint32_t wake = c.scene.wake_far;
    c.scene.wake_far = 0; // the far boxes sleep until the last tick
    RecordedScene s(c.scene, c.tier.pool, c.tier.image, c.tier.overlay);
    SceneWorld &w = s.world;
    SapphirePhysicsDeltaRecorder &rec = s.rec;
    for (uint32_t t = 1; t < at; ++t) w.step(t, real_input(c.seed, t));
    uint64_t good = w.hash();
    if (!rec.rebase(at - 1)) return 1;
    Input kick = real_input(c.seed, at);
    s.predicted_step(at, kick);
    kick.press[0] = 1; // wakes the sleepers after the point, so the image holds pose records
    if (!s.try_point(at, rec.ring.delta_room())) return 1;
    const uint32_t to = direct ? at : at - 1; // the newest point needs no delta, the older one does
    if (direct) good = w.hash();
    w.cfg.wake_far = wake;
    s.predicted_step(at + 1, kick);
    const uint64_t live = w.hash();
    const TickEntry e = rec.ring.at(0), last = rec.ring.at(1);
    const Span<uint8_t> block = rec.image.memory();
    const auto header = [&]() -> ImageHeader & { return *reinterpret_cast<ImageHeader *>(block.data); };
    const auto restore = [&] { // 1 refused, 2 another state, 3 the right state
        const uint64_t c2 = rec.rewind(to);
        return c2 == SapphirePhysicsDeltaRecorder::kNoPoint ? 1 : c2 == to && w.hash() == good ? 3 : 2;
    };
    const auto child = [&](auto &&f) {
        std::fflush(stdout);
        const pid_t pid = fork();
        if (pid == 0) {
            alarm(20);
            _exit(f());
        }
        int st = 0;
        if (pid < 0 || waitpid(pid, &st, 0) != pid) std::abort();
        return WIFSIGNALED(st) ? -WTERMSIG(st) : WEXITSTATUS(st);
    };
    if (child(restore) != 3) {
        std::fprintf(stderr, "the undamaged restore is wrong\n");
        return 1;
    }
    FlipCount n[4];
    uint64_t cases = 0;
    const auto damage = [&](FlipCount &k, const char *what, uint8_t *p, size_t bit, auto &&fix) {
        const uint8_t mask = static_cast<uint8_t>(1u << (bit % 8));
        int r;
        if (remake) {
            r = child([&] {
                *p ^= mask;
                fix();
                return restore();
            });
        } else {
            *p ^= mask;
            r = rec.rewind(to) == SapphirePhysicsDeltaRecorder::kNoPoint ? 1 : 2;
            *p ^= mask;
            if (r != 1 || (++cases % 101 == 0 && w.hash() != live)) {
                std::fprintf(stderr, "%s, bit %zu: not refused, or something was written\n", what, bit);
                std::exit(1);
            }
        }
        if (r < 0 && k.signals++ < 5) std::fprintf(stderr, "signal %d: %s, bit %zu\n", -r, what, bit);
        k.refused += r == 1 ? 1 : 0, k.differs += r == 2 ? 1 : 0, k.equal += r == 3 ? 1 : 0;
    };
    const auto ring_bits = [&](FlipCount &k, const char *what, uint64_t from, size_t bytes, size_t entry) {
        for (size_t b = 0; b < bytes * 8; b += stride) damage(k, what, rec.ring.byte(from + b / 8), b, [&] { rec.ring.at(entry).check = rec.ring.check(rec.ring.at(entry)); });
    };
    ring_bits(n[0], "delta", e.begin + e.game_len, e.phys_len, 0);
    ring_bits(n[1], "gameplay log", e.begin, e.game_len, 0);
    ring_bits(n[1], "gameplay log", last.begin, last.game_len, 1);
    for (size_t i = 0; i < 2; ++i) {
        for (size_t b = 0; b < offsetof(TickEntry, check) * 8 + (remake ? 0 : 32); ++b) {
            damage(n[2], "ring entry", reinterpret_cast<uint8_t *>(&rec.ring.at(i)) + b / 8, b, [&] {
                TickEntry &t = rec.ring.at(i); // a cursor or a length outside the pool cannot be summed
                if (t.begin + t.game_len + t.phys_len <= rec.ring.head && t.game_len <= rec.ring.size() && t.phys_len <= rec.ring.size()) t.check = rec.ring.check(t);
            });
        }
    }
    const size_t front = rec.image.header().front, low = block.size - rec.image.header().pose_count * RestoreImage::kPoseRecord;
    for (size_t b = 0; b < block.size * 8; b += b / 8 < rec.image.rows_at() ? 1 : stride) { // each bit of the header and the mask
        if (b / 8 >= front && b / 8 < low) continue; // free bytes
        damage(n[3], "restore image", block.data + b / 8, b, [&] {
            if (!rec.image.shaped()) return;
            header().front_check = rec.image.check_front();
            header().pose_check = 0;
            for (uint32_t i = 0; i < header().pose_count; ++i) header().pose_check ^= crc32c(0, block.data + block.size - (i + 1) * RestoreImage::kPoseRecord, RestoreImage::kPoseRecord);
        });
    }
    static const char *kNames[] = {"delta", "gameplay_log", "ring_entries", "restore_image"};
    uint32_t signals = 0, passed = 0;
    std::printf("{\"to\":\"%s\",\"checksums\":\"%s\",\"delta_bytes\":%u,\"log_bytes\":%u,\"image_bytes\":%zu,\"pose_records\":%u,\"stride\":%u", direct ? "newest" : "older", remake ? "made_again" : "kept", e.phys_len,
                e.game_len + last.game_len, front + block.size - low, rec.image.header().pose_count, stride);
    for (int i = 0; i < 4; ++i) {
        std::printf(",\"%s\":{\"refused\":%u,\"differs\":%u,\"equal\":%u,\"signals\":%u}", kNames[i], n[i].refused, n[i].differs, n[i].equal, n[i].signals);
        signals += n[i].signals, passed += n[i].differs + n[i].equal;
    }
    std::printf("}\n");
    // The world was not touched by any refused restore, and the undamaged record still works.
    return signals != 0 || (!remake && (passed != 0 || w.hash() != live || restore() != 3)) ? 1 : 0;
}

// ---- one wrong value, right checksums --------------------------------------------------------------
// A flipped bit reaches the checks of WorldPort::can_write() only by chance. Here each case breaks one of its rules and no
// other one. can_write() must refuse the image, and a restore from the image with new checksums must return kNoPoint and leave
// the world as it is. Each case runs in a child process, because without its check Jolt may read past its memory.
int cmd_refusals(const SessionConfig &c, uint32_t at) {
    using Bytes = std::vector<uint8_t>;
    RecordedScene s(c.scene, c.tier.pool, c.tier.image, c.tier.overlay);
    SceneWorld &w = s.world;
    SapphirePhysicsDeltaRecorder &rec = s.rec;
    WorkImage &work = rec.work;
    for (uint32_t t = 1; t <= at; ++t) w.step(t, real_input(c.seed, t));
    const uint64_t good = w.hash();
    if (!rec.rebase(at)) return 1; // `work` holds this state until the next restore
    s.predicted_step(at + 1, real_input(c.seed, at + 1));
    const Bytes contacts(work.contacts().data, work.contacts().data + work.contacts().size);
    // The first two pairs, the last one, and the first manifold with a point.
    std::vector<size_t> pairs;
    size_t manifold = 0;
    ContactPairs p(contacts.data(), contacts.size());
    while (p.left != 0) {
        const size_t n = p.length();
        if (n == 0) return 1;
        uint32_t manifolds;
        std::memcpy(&manifolds, contacts.data() + p.pos + 32, 4);
        if (manifold == 0 && manifolds != 0) manifold = p.pos + 36;
        pairs.push_back(p.pos);
        p.next(n);
    }
    const size_t keys = p.pos;
    size_t spare = 0; // a character with a free contact row
    while (spare < work.char_count && work.character(spare).state.contact_count == CharImage::kMaxContacts) ++spare;
    if (rec.image.header().pose_count != 0 || pairs.size() < 3 || manifold == 0 || w.constraints.empty() || work.count == 0 || spare == work.char_count) {
        std::fprintf(stderr, "this scene has not all parts at tick %u\n", at);
        return 1;
    }
    const auto get32 = [](const uint8_t *b, size_t i) {
        uint32_t v;
        std::memcpy(&v, b + i, 4);
        return v;
    };
    const auto put32 = [](uint8_t *b, size_t i, uint32_t v) { std::memcpy(b + i, &v, 4); };
    const auto edit = [&](auto &&f) { // of the contact stream
        Bytes b = contacts;
        f(b);
        if (b.size() > work.contact_space().size) std::abort();
        std::copy(b.begin(), b.end(), work.contact_space().data);
        work.keep_contacts(b.size());
    };
    const auto points = [&](uint16_t n) {
        edit([&](Bytes &b) {
            uint16_t had;
            std::memcpy(&had, b.data() + manifold + 16, 2);
            std::memcpy(b.data() + manifold + 16, &n, 2);
            const auto first = b.begin() + static_cast<ptrdiff_t>(manifold + 42);
            if (n < had) b.erase(first, first + (had - n) * 28);
            else b.insert(first, static_cast<size_t>(n - had) * 28, uint8_t(0));
        });
    };
    const auto move_row = [&](uint32_t slot) { // the first row names another body
        std::vector<uint16_t> slots(work.count);
        for (size_t i = 0; i < slots.size(); ++i) slots[i] = work.slot(i);
        const Bytes rows(work.row(0), work.row(0) + slots.size() * kRowBytes);
        slots[0] = static_cast<uint16_t>(slot);
        work.clear_rows();
        for (size_t i = 0; i < slots.size(); ++i) std::memcpy(work.add_row(slots[i]), rows.data() + i * kRowBytes, kRowBytes);
    };
    const uint32_t nobody = static_cast<uint32_t>(w.ids.size() - 1);
    if (!w.ids[nobody].IsInvalid() || !w.body(w.ids[0])->IsStatic()) return 1;
    uint8_t *const constraints = work.constraints.data;
    Bytes longer(constraints, constraints + work.constraints_n);
    longer.push_back(0);
    constexpr uint32_t kSequence = 1u << 24; // the next body in the same slot
    struct Case {
        const char *name;
        std::function<void()> damage;
        bool fits_an_image = true;
    };
    const Case cases[] = {
        {"contacts: another part", [&] { edit([](Bytes &b) { b[0] = 2; }); }},
        {"contacts: a dead body A", [&] { edit([&](Bytes &b) { put32(b.data(), pairs.back(), get32(b.data(), pairs.back()) + kSequence); }); }},
        {"contacts: a dead body B", [&] { edit([&](Bytes &b) { put32(b.data(), pairs.back() + 4, get32(b.data(), pairs.back() + 4) + kSequence); }); }},
        {"contacts: two pairs in the wrong order", [&] { edit([&](Bytes &b) { std::rotate(b.begin() + static_cast<ptrdiff_t>(pairs[0]), b.begin() + static_cast<ptrdiff_t>(pairs[1]), b.begin() + static_cast<ptrdiff_t>(pairs[2])); }); }},
        {"contacts: one pair twice", [&] { edit([&](Bytes &b) {
            const Bytes one(b.begin() + static_cast<ptrdiff_t>(pairs[0]), b.begin() + static_cast<ptrdiff_t>(pairs[1]));
            b.insert(b.begin() + static_cast<ptrdiff_t>(pairs[0]), one.begin(), one.end());
            put32(b.data(), 1, get32(b.data(), 1) + 1);
        }); }},
        {"contacts: a manifold without a point", [&] { points(0); }},
        {"contacts: a manifold with five points", [&] { points(5); }},
        {"contacts: one pair too many", [&] { edit([&](Bytes &b) { put32(b.data(), 1, get32(b.data(), 1) + 1); }); }},
        {"contacts: one key too many", [&] { edit([&](Bytes &b) { put32(b.data(), keys, get32(b.data(), keys) + 1); }); }},
        {"contacts: one byte too many", [&] { edit([](Bytes &b) { b.push_back(0); }); }},
        {"contacts: one byte too few", [&] { edit([](Bytes &b) { b.pop_back(); }); }},
        {"constraints: another part", [&] { constraints[0] = 4; }},
        {"constraints: the count is one too high", [&] { put32(constraints, 1, get32(constraints, 1) + 1); }},
        {"constraints: the count is one too low", [&] { put32(constraints, 1, get32(constraints, 1) - 1); }},
        {"constraints: another index", [&] { put32(constraints, 5, 1); }},
        {"constraints: one byte too few", [&] { --work.constraints_n; }},
        {"constraints: one byte too many", [&] { work.constraints = {longer.data(), longer.size()}, work.constraints_n = longer.size(); }},
        {"bodies: a slot that no body has", [&] { move_row(nobody); }},
        {"bodies: the slot of a static body", [&] { move_row(0); }},
        {"bodies: a body that left the world", [&] { w.sys.GetBodyInterfaceNoLock().RemoveBody(w.ids[work.slot(0)]); }},
        {"characters: a flag without a meaning", [&] { work.character(0).state.flags = 4; }},
        {"characters: one too few", [&] { --work.char_count; }},
        {"characters: a row past the count", [&] { CharImage &q = work.character(spare); q.contacts[q.state.contact_count].flags = 1; }, false}, // an image stores no such row
    };
    enum : int { kDirect = 1, kNoRestore = 2, kUntouched = 4, kRight = 8 };
    const auto run = [&](const Case *one) {
        std::fflush(stdout);
        const pid_t pid = fork();
        if (pid == 0) {
            alarm(20);
            if (one != nullptr) one->damage();
            int seen = rec.port.can_write(work) ? 0 : kDirect;
            if (one == nullptr || one->fits_an_image) {
                size_t asleep = w.view.movers;
                for (size_t i = 0; i < work.count; ++i) asleep -= work.row(i)[141];
                if (!rec.image.store(work, at, asleep) || !rec.image.intact()) _exit(0);
                const uint64_t live = w.hash();
                const uint64_t back = rec.rewind(at);
                seen |= back == SapphirePhysicsDeltaRecorder::kNoPoint ? kNoRestore : 0;
                seen |= w.hash() == live ? kUntouched : back == at && w.hash() == good ? kRight : 0;
            } else {
                seen |= kNoRestore | kUntouched;
            }
            _exit(seen);
        }
        int st = 0;
        if (pid < 0 || waitpid(pid, &st, 0) != pid) std::abort();
        return WIFSIGNALED(st) ? -WTERMSIG(st) : WEXITSTATUS(st);
    };
    const bool control = run(nullptr) == kRight; // the undamaged image goes back to `at`, which is another state than now
    size_t refused = 0;
    std::printf("{\"control\":%d,\"missed\":[", control);
    for (const Case &one : cases) {
        const int r = run(&one);
        if (r == (kDirect | kNoRestore | kUntouched)) ++refused;
        else std::printf("%s\"%s (%d)\"", &one - cases == static_cast<ptrdiff_t>(refused) ? "" : ",", one.name, r);
    }
    std::printf("],\"refused\":%zu,\"cases\":%zu}\n", refused, std::size(cases));
    return control && refused == std::size(cases) ? 0 : 1;
}

int usage(const char *what) {
    std::fprintf(stderr, "jolt_v2_points: %s\nusage: jolt_v2_points session|gate|shake|flips|refusals|sizes --scene <name> [--tier ml|mh|desktop] [--<option> <number>]...\n", what);
    return 2;
}

} // namespace

int main(int argc, char **argv) {
    const std::string cmd = argc > 1 ? argv[1] : "";
    std::map<std::string, std::string> text{{"scene", "fight"}, {"tier", "ml"}, {"fault", "none"}};
    std::map<std::string, uint64_t> num{{"ticks", 600}, {"lag", 5}, {"jitter", 0}, {"every", 0}, {"seed", 0}, {"seeds", 1}, {"workers", 1}, {"bodies", 0}, {"contacts", 0}, {"rubble", 32}, {"crates", 200},
                                        {"stir", 5}, {"tester", 0}, {"sleepers", 0}, {"wake_far", 1}, {"push_far", 0}, {"log_records", 0}, {"barrier", 0}, {"teleport", 0}, {"toggle", 0}, {"listener", 0}, {"prime", 1},
                                        {"pool", 0}, {"image", 0}, {"overlay", 0}, {"at", 60}, {"stride", 1}, {"direct", 0}, {"remake", 0}};
    for (int i = 2; i < argc; i += 2) { // an option that is not understood is an error, never ignored
        const std::string key = std::string(argv[i]).rfind("--", 0) == 0 ? argv[i] + 2 : "";
        if (i + 1 >= argc || (text.count(key) == 0 && num.count(key) == 0)) return usage(argv[i]);
        if (text.count(key) != 0) {
            text[key] = argv[i + 1];
            continue;
        }
        char *end = nullptr;
        num[key] = std::strtoull(argv[i + 1], &end, 10);
        if (end == argv[i + 1] || *end != '\0') return usage(argv[i + 1]);
    }
    const auto u32 = [&](const char *k) { return static_cast<uint32_t>(num[k]); };
    SessionConfig c;
    if (text["tier"] == "ml") c.tier = kTierML;
    else if (text["tier"] == "mh") c.tier = kTierMH;
    else if (text["tier"] == "desktop") c.tier = kTierDesktop;
    else return usage(text["tier"].c_str());
    const auto set = [&](const char *k, size_t &v) { v = num[k] != 0 ? static_cast<size_t>(num[k]) : v; };
    set("pool", c.tier.pool), set("image", c.tier.image), set("overlay", c.tier.overlay), set("bodies", c.tier.bodies), set("contacts", c.tier.contacts);
    c.tier.pool = align8(c.tier.pool), c.tier.image = align8(c.tier.image), c.tier.overlay = align8(c.tier.overlay);
    if (c.tier.bodies > kMaxSlots || c.tier.pool < kGameReserve || c.tier.image < 4096) return usage("a size out of range");
    bool known = false;
    for (size_t i = 0; i < std::size(kSceneNames); ++i) {
        if (text["scene"] == kSceneNames[i]) c.scene.scene = static_cast<Scene>(i), known = true;
    }
    if (!known) return usage(text["scene"].c_str());
    known = false;
    for (size_t i = 0; i < std::size(kFaultNames); ++i) {
        if (text["fault"] == kFaultNames[i]) c.fault = static_cast<Fault>(i), known = true;
    }
    if (!known) return usage(text["fault"].c_str());
    SceneConfig &s = c.scene;
    s.bodies = static_cast<uint32_t>(c.tier.bodies), s.contacts = static_cast<uint32_t>(c.tier.contacts), s.workers = u32("workers"), s.rubble = u32("rubble"), s.crates = u32("crates"), s.stir = u32("stir");
    s.tester = u32("tester"), s.sleepers = u32("sleepers"), s.wake_far = u32("wake_far"), s.log_records = u32("log_records"), s.barrier = u32("barrier");
    s.teleport = u32("teleport"), s.toggle = num["toggle"] != 0, s.listener = num["listener"] != 0, s.prime = num["prime"] != 0, s.push_far = num["push_far"] != 0;
    c.seed = num["seed"], c.ticks = u32("ticks"), c.lag = u32("lag"), c.jitter = u32("jitter"), c.every = u32("every");
    if (s.workers == 0 || s.workers > 16 || s.stir == 0 || s.tester > 2 || c.lag == 0 || c.ticks == 0 || num["stride"] == 0) return usage("a number out of range");
    if (jolt_v2_init_runtime() == 0) return 3;
    ScopedDeterministicFpMode fp;
    if (cmd == "session") return cmd_session(c, u32("seeds"));
    if (cmd == "gate") return cmd_gate(c, u32("at"));
    if (cmd == "shake") return cmd_shake(c, u32("seeds"));
    if (cmd == "flips") return cmd_flips(c, u32("at"), u32("stride"), num["direct"] != 0, num["remake"] != 0);
    if (cmd == "refusals") return cmd_refusals(c, u32("at"));
    if (cmd == "sizes") return cmd_sizes(c);
    return usage(cmd.c_str());
}
