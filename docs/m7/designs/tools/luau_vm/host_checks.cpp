// Behaviour checks of the host kernels in slab_alloc.hpp, without a VM. test_m7_luau_hosts.py builds and runs
// them. Prints one line for each check: "ok <name>", or "FAIL <name> line <n>: <condition>". Exit 1 on any FAIL.
#include "slab_alloc.hpp"

#include <cstdio>
#include <limits>
#include <memory>

using namespace sapphire_v5;

namespace
{
int g_fail_line = 0;
const char* g_fail_text = nullptr;

#define EXPECT(cond) \
    do \
    { \
        if (!(cond)) \
        { \
            g_fail_line = __LINE__; \
            g_fail_text = #cond; \
            return; \
        } \
    } while (0)

bool same(const char* a, const char* b)
{
    return a && b && std::strcmp(a, b) == 0;
}
template<typename T>
const uint8_t* bytes(const T* p)
{
    return reinterpret_cast<const uint8_t*>(p);
}
const float kNaN = std::numeric_limits<float>::quiet_NaN();

void fp_guard()
{
    ScopedDeterministicFpMode guard;
    EXPECT(ScopedDeterministicFpMode::is_deterministic());
#if defined(__aarch64__)
    // DN = 1: an operation on a NaN with a payload gives the default quiet NaN.
    EXPECT((ScopedDeterministicFpMode::current_control_word() >> 25) & 1u);
    const uint32_t payload = 0x7FC12345u;
    volatile float x = 0.0f;
    float in = 0.0f;
    std::memcpy(&in, &payload, 4);
    x = in;
    const float out = x + 1.0f;
    uint32_t bits = 0;
    std::memcpy(&bits, &out, 4);
    EXPECT(bits == 0x7FC00000u);
#endif
}

void material_params()
{
    auto r = std::make_unique<StageRenderCmdRing>();
    uint64_t a = 0, b = 0;
    EXPECT(r->alloc_material(a) && r->alloc_material(b) && a != b);
    const uint32_t s = handle64_index(a);
    EXPECT(r->apply_mat_scalar(s, 8u, 0.75f) && r->apply_mat_scalar(s, 9u, 0.5f));
    EXPECT(r->mat_params[s][8] == 0.75f && r->mat_params[s][9] == 0.5f);
    EXPECT(clamp_material_param_f32(10u, 100.0f) == 2.0f);
    EXPECT(clamp_material_param_f32(23u, 100.0f) == 4.0f);
    EXPECT(clamp_material_param_f32(27u, 7.0f) == 7.0f && clamp_material_param_f32(27u, 99.0f) == 15.0f);
    EXPECT(clamp_material_param_f32(9u, 0.0f) == 0.045f);
    // Wetness darkens the roughness and gives it back.
    EXPECT(r->apply_mat_wetness(s, 1.0f) && r->mat_params[s][9] < 0.5f);
    EXPECT(r->apply_mat_wetness(s, 0.0f) && r->mat_params[s][9] == 0.5f);
    // A freed handle is stale, also after its slot is used again.
    EXPECT(r->free_material(a) && !r->material_live(a) && !r->free_material(a));
    uint64_t c = 0;
    EXPECT(r->alloc_material(c) && handle64_index(c) == s && c != a && !r->material_live(a) && r->material_live(c));
    EXPECT(!r->apply_mat_scalar(StageRenderCmdRing::kMaterialSlots, 8u, 1.0f));
}

void render_batch_validation()
{
    auto r = std::make_unique<StageRenderCmdRing>();
    uint64_t m = 0;
    EXPECT(r->alloc_material(m));
    const uint32_t s = handle64_index(m);
    uint64_t light = 0;
    for (int i = 0; i < 4; ++i)
        EXPECT(r->lights.spawn(light));
    EXPECT(handle64_index(light) == 3u);
    const uint64_t d0 = r->state_digest();
    RenderCmd16 c[2] = {{StageRenderCmdRing::kWireMatSetScalar, 8u, s, 0.75f, 0.0f},
                        {StageRenderCmdRing::kWireLightUpdate, 0u, 3u, 5.0f, 2.0f}};
    EXPECT(r->validate_render_batch(bytes(c), 2, kGrantAll) == nullptr);
    // Each record needs the grant of its own domain.
    EXPECT(same(r->validate_render_batch(bytes(c), 2, kGrantStageMaterial), "invalid_arg"));
    EXPECT(same(r->validate_render_batch(bytes(c), 2, kGrantStagePost), "invalid_arg"));
    c[0].sub_arg = 0x0108u; // not parameter 8
    EXPECT(same(r->validate_render_batch(bytes(c), 2, kGrantAll), "invalid_arg"));
    EXPECT(r->drain_render_batch_bytes(bytes(c), 1) == 0u && r->state_digest() == d0);
    c[0].sub_arg = 8u;
    c[0].target_or_a0 = s + 1u; // not allocated
    EXPECT(same(r->validate_render_batch(bytes(c), 2, kGrantAll), "stale_handle"));
    c[0].target_or_a0 = s;
    c[1].target_or_a0 = 4u; // a slot with no light
    EXPECT(same(r->validate_render_batch(bytes(c), 2, kGrantAll), "stale_handle"));
    c[1].target_or_a0 = 3u;
    EXPECT(r->drain_render_batch_bytes(bytes(c), 2) == 2u && r->state_digest() != d0);
}

void light_slots()
{
    auto p = std::make_unique<LightSlotPool>();
    uint64_t first = 0, h = 0;
    EXPECT(p->spawn(first));
    for (uint32_t i = 1; i < LightSlotPool::kCap; ++i)
        EXPECT(p->spawn(h));
    EXPECT(!p->spawn(h) && h == 0u);
    uint32_t out[5]{};
    p->cluster_stats(out);
    EXPECT(out[0] == LightSlotPool::kCap && out[1] == LightSlotPool::kCap && out[4] == 1u);
    EXPECT(p->remove(first) && !p->remove(first) && !p->remove(0) && p->active == LightSlotPool::kCap - 1u);
    EXPECT(p->spawn(h) && h != first && !p->is_live(first));
}

void hero_rig_cap()
{
    auto p = std::make_unique<Pillar02BatchHost>();
    p->init_scene();
    const uint64_t actor = pack_handle64(1u, 1u, KIND_ACTOR);
    HeroLightRig16 rig{};
    rig.w1 = pack_rgb9e5(1.0f, 1.0f, 1.0f);
    rig.w3 = (1u << 31) | (127u << 24); // active, full catchlight: bit 30 is a catchlight bit
    p->st8.set_strict(true);
    EXPECT(p->submit_hero_rigs_batch_bytes(bytes(&actor), 8, bytes(&rig), 16, 1) == nullptr);
    const uint64_t d = p->state_digest();
    rig.w1 = pack_rgb9e5(p->st8.max_light_intensity * 2.0f, 0.0f, 0.0f);
    EXPECT(same(p->submit_hero_rigs_batch_bytes(bytes(&actor), 8, bytes(&rig), 16, 1), "strobe_clamped"));
    EXPECT(p->st8.strobe_clamped && p->state_digest() == d); // refused: nothing written
    p->init_scene();
    EXPECT(p->submit_hero_rigs_batch_bytes(bytes(&actor), 8, bytes(&rig), 16, 1) == nullptr); // not strict
}

PhysCmd32 phys(uint16_t op, uint64_t target, float x, float y, float z, float s0 = 0.0f, uint32_t aux = 0u)
{
    PhysCmd32 c{};
    c.op = op;
    c.aux_u32 = aux;
    c.target = target;
    c.vx = x;
    c.vy = y;
    c.vz = z;
    c.s0 = s0;
    return c;
}

void phys_handles()
{
    auto p = std::make_unique<PhysicsBatchHost>();
    p->init_scene();
    EXPECT(p->body_index(pack_handle64(5u, 1u, KIND_RIGID_BODY)) == 5u);
    EXPECT(p->body_index(pack_handle64(5u, 1u, KIND_ACTOR)) == 5u);
    EXPECT(p->body_index(0) == UINT32_MAX);
    EXPECT(p->body_index(pack_handle64(5u, 2u, KIND_RIGID_BODY)) == UINT32_MAX);        // stale
    EXPECT(p->body_index(pack_handle64(256u + 5u, 1u, KIND_RIGID_BODY)) == UINT32_MAX); // low 8 bits name body 5
    EXPECT(p->body_index(pack_handle64(5u, 1u, KIND_CITIZEN)) == UINT32_MAX);
    const uint64_t ids[3] = {pack_handle64(5u, 1u, KIND_RIGID_BODY), pack_handle64(5u, 2u, KIND_RIGID_BODY), 0};
    BodyState48 rows[3], zero{};
    std::memset(rows, 0xFF, sizeof(rows));
    EXPECT(p->read_bodies_batch_bytes(bytes(ids), reinterpret_cast<uint8_t*>(rows), 3) == 3u);
    EXPECT(rows[0].entity == ids[0]);
    EXPECT(std::memcmp(&rows[1], &zero, sizeof(zero)) == 0 && std::memcmp(&rows[2], &zero, sizeof(zero)) == 0);
}

void phys_all_or_nothing()
{
    auto p = std::make_unique<PhysicsBatchHost>();
    p->init_scene();
    const uint64_t b = pack_handle64(5u, 1u, KIND_RIGID_BODY);
    const uint64_t d0 = p->state_digest();
    PhysCmd32 c[2] = {phys(PHYS_CMD_IMPULSE, b, 1, 2, 3), phys(PHYS_CMD_IMPULSE, 0, 1, 2, 3)};
    EXPECT(p->drain_phys_batch_bytes(bytes(c), 2) == 0u && p->state_digest() == d0 && p->cmds_rejected == 1u);
    c[1] = phys(99, b, 1, 2, 3);
    EXPECT(p->drain_phys_batch_bytes(bytes(c), 2) == 0u && p->state_digest() == d0);
    c[1] = phys(PHYS_CMD_IMPULSE, b, kNaN, 2, 3);
    EXPECT(p->drain_phys_batch_bytes(bytes(c), 2) == 0u && p->state_digest() == d0);
    c[1] = phys(PHYS_CMD_IMPULSE, b, 1, 2, 3);
    EXPECT(p->drain_phys_batch_bytes(bytes(c), 2) == 2u && p->state_digest() != d0);
}

void phys_exported_ops()
{
    auto p = std::make_unique<PhysicsBatchHost>();
    p->init_scene();
    const uint64_t b = pack_handle64(5u, 1u, KIND_RIGID_BODY);
    PhysicsBatchHost::Body& body = p->bodies[5];
    body.collision_mask = 0xABCD000000000000ULL | 0xFFu;
    PhysCmd32 c[7] = {
        phys(PHYS_CMD_IMPULSE_AT_PT_HDR, b, 0, 8, 0),
        phys(PHYS_CMD_IMPULSE_AT_PT_POINT, b, body.pos[0] + 1.0f, body.pos[1], body.pos[2]),
        phys(PHYS_CMD_MOVE_KINEMATIC_ROT, b, 0, 1, 0, 0),
        phys(PHYS_CMD_SET_DAMPING, b, 0.25f, 0.5f, 0),
        phys(PHYS_CMD_SET_LAYER_MASK_LO, b, 0, 0, 0, 0, 0x55u),
        phys(PHYS_CMD_SET_JOINT_MOTOR, b, 1, 2, 3, 40, 2u),
        phys(PHYS_CMD_SET_ACTUATOR, b, 0, 0, 0, 7, 3u),
    };
    EXPECT(p->drain_phys_batch_bytes(bytes(c), 7) == 7u && p->cmds_rejected == 0u);
    EXPECT(body.lin_vel[1] == 8.0f * body.inv_mass && body.ang_vel[2] == 8.0f * body.inv_mass);
    EXPECT(body.rot[1] == 1.0f && body.rot[3] == 0.0f && body.lin_damping == 0.25f && body.ang_damping == 0.5f);
    EXPECT(body.collision_mask == (0xABCD000000000000ULL | 0x55u)); // layers 32..63 keep their value
    EXPECT(body.motor_axis == 2u && body.motor_vel[2] == 3.0f && body.motor_limit == 40.0f);
    EXPECT(body.actuator_index == 3u && body.actuator_power == 7.0f);
    // Op 6 without its point record, and a point record on its own, are refused.
    EXPECT(p->drain_phys_batch_bytes(bytes(c), 1) == 0u && p->drain_phys_batch_bytes(bytes(c + 1), 1) == 0u);
}

void phys_kinematic_refit()
{
    auto p = std::make_unique<PhysicsBatchHost>();
    p->init_scene();
    const auto ray_hits = [&](float x, uint64_t want) {
        const RayReq32 q{x, 60.0f, 90.0f, 0.0f, 0.0f, 20.0f, ~0ULL};
        RayHit32 hit{};
        p->raycast_batch_bytes(bytes(&q), reinterpret_cast<uint8_t*>(&hit), 1);
        return want ? hit.entity == want : hit.entity == 0u;
    };
    const uint64_t b = pack_handle64(5u, 1u, KIND_RIGID_BODY);
    EXPECT(ray_hits(200.0f, 0));
    PhysCmd32 c = phys(PHYS_CMD_MOVE_KINEMATIC_POS, b, 200.0f, 60.0f, 100.0f);
    EXPECT(p->drain_phys_batch_bytes(bytes(&c), 1) == 1u);
    EXPECT(ray_hits(200.0f, b));
    c.vx = 300.0f;
    EXPECT(p->drain_phys_batch_bytes(bytes(&c), 1) == 1u);
    EXPECT(ray_hits(200.0f, 0) && ray_hits(300.0f, b));
}

void wheel_contacts()
{
    auto p = std::make_unique<PhysicsBatchHost>();
    p->init_scene();
    WheelContact32 out[24];
    std::memset(out, 0xEE, sizeof(out));
    auto* raw = reinterpret_cast<uint8_t*>(out);
    EXPECT(p->read_wheel_contacts(pack_handle64(9u, 1u, KIND_VEHICLE), raw, 16) == 0u && raw[0] == 0xEE);
    EXPECT(p->read_wheel_contacts(pack_handle64(0u, 2u, KIND_VEHICLE), raw, 16) == 0u && raw[0] == 0xEE);
    EXPECT(p->read_wheel_contacts(pack_handle64(0u, 1u, KIND_RIGID_BODY), raw, 16) == 0u && raw[0] == 0xEE);
    EXPECT(p->read_wheel_contacts(pack_handle64(0u, 1u, KIND_VEHICLE), raw, 24) == 16u);
    EXPECT(raw[16 * sizeof(WheelContact32)] == 0xEE); // nothing past the 16 wheels of the vehicle
}

void living_ops_by_domain()
{
    auto p = std::make_unique<LivingWorldBatchHost>();
    p->init_scene();
    const uint64_t d0 = p->full_state_digest();
    LivingCmd32 flagged{};
    flagged.op = LW_OP_NEED_DELTA;
    flagged.subject = pack_handle64(1u, 1u, KIND_CITIZEN);
    EXPECT(p->living_cmds_error(bytes(&flagged), 1, 1u << LW_OP_NEED_DELTA) == nullptr);
    for (uint32_t bit = 0; bit < 16u; ++bit)
    {
        flagged.flags = uint16_t(1u << bit);
        EXPECT(same(p->living_cmds_error(bytes(&flagged), 1, 1u << LW_OP_NEED_DELTA), "invalid_arg"));
    }
    LivingCmd32 c[2]{};
    c[0].op = LW_OP_FIELD_INJECT;
    c[0].subject = pack_handle64(1u, 1u, KIND_ZONE);
    c[1].op = LW_OP_POLITY_STRAIN;
    c[1].subject = pack_handle64(1u, 1u, KIND_POLITY);
    c[1].val0_i32 = 10;
    const uint32_t fields = LivingWorldBatchHost::ops_for_grant(kGrantSimFields);
    EXPECT(same(p->living_cmds_error(bytes(c), 2, fields), "invalid_arg"));
    EXPECT(p->drain_living_cmds_bytes(bytes(c), 2, fields) == 0u && p->full_state_digest() == d0);
    c[1].op = LW_OP_SO6_SEALED;
    EXPECT(same(p->living_cmds_error(bytes(c), 2, fields), "so6_denied"));
    std::memcpy(&c[0].val0_i32, &kNaN, 4);
    EXPECT(same(p->living_cmds_error(bytes(c), 1, fields), "invalid_arg"));
    EXPECT(LivingWorldBatchHost::ops_for_grant(kGrantSimPolitics) == (1u << LW_OP_POLITY_STRAIN));
    EXPECT(LivingWorldBatchHost::ops_for_grant(kGrantStageLight) == 0u);
}

void market_price()
{
    auto p = std::make_unique<LivingWorldBatchHost>();
    p->init_scene();
    // Large buys must raise the price: the old int32 ratio wrapped and dropped it to the floor.
    int32_t last = p->markets[0].price_q16;
    for (int i = 0; i < 8; ++i)
    {
        const int32_t now = p->step_market_order(0u, 0u, 65535u, INT32_MAX);
        EXPECT(now >= last);
        last = now;
    }
    EXPECT(last > 65536);
    p->markets[1].demand = 0xFFFFFFFFu;
    p->markets[1].supply = 0u;
    p->markets[1].price_q16 = 65536;
    EXPECT(p->step_market_order(1u, 1u, 0u, INT32_MAX) == 65536 / 4 * 19); // the ratio is capped at 16
}

void living_reads_by_id()
{
    auto p = std::make_unique<LivingWorldBatchHost>();
    p->init_scene();
    const uint64_t ids[4] = {pack_handle64(7u, 1u, KIND_CITIZEN), pack_handle64(3u, 1u, KIND_CITIZEN),
                             pack_handle64(3u, 2u, KIND_CITIZEN), 0};
    CitizenState48 rows[4], zero{};
    EXPECT(p->read_citizens_batch_bytes(bytes(ids), reinterpret_cast<uint8_t*>(rows), 4) == 4u);
    EXPECT(std::memcmp(&rows[0], &p->citizens[7], 48) == 0 && std::memcmp(&rows[1], &p->citizens[3], 48) == 0);
    EXPECT(std::memcmp(&rows[2], &zero, 48) == 0 && std::memcmp(&rows[3], &zero, 48) == 0);
    // District 2 commodity 5 for mint 0 (the district's currency), 1 and 2. District 9 and mint 2 name no market.
    const uint16_t keys[8] = {2u, 5u, 9u, 0u, 2u, 5u | 1u << 8, 2u, 5u | 2u << 8};
    MarketRow32 mk[4], mz{};
    EXPECT(p->read_markets_batch_bytes(bytes(keys), reinterpret_cast<uint8_t*>(mk), 4) == 4u);
    EXPECT(std::memcmp(&mk[0], &p->markets[21], 32) == 0 && std::memcmp(&mk[1], &mz, 32) == 0);
    EXPECT(std::memcmp(&mk[2], &p->markets[21], 32) == 0 && std::memcmp(&mk[3], &mz, 32) == 0);
    const uint64_t pol = pack_handle64(4u, 1u, KIND_POLITY);
    PolityState48 pr{};
    EXPECT(p->read_polities_batch_bytes(bytes(&pol), reinterpret_cast<uint8_t*>(&pr), 1) == 1u);
    EXPECT(std::memcmp(&pr, &p->polities[4], 48) == 0);
}

void ui_ops()
{
    auto p = std::make_unique<Pillar5BatchHost>();
    p->init_scene();
    const UiWidgetState before = p->ui[3];
    UiPatchCmd32 c{};
    c.widget_id = 3u;
    c.op = UI_OP_COLOR;
    c.x_q13_2 = 999;
    c.val1_u32 = 0x11223344u;
    EXPECT(p->drain_ui_patch_batch_bytes(bytes(&c), 1) == nullptr);
    UiWidgetState want = before;
    want.rgba32 = 0x11223344u;
    EXPECT(std::memcmp(&p->ui[3], &want, sizeof(want)) == 0); // the color and nothing else
    const float half = 0.5f;
    c.op = UI_OP_OPACITY;
    std::memcpy(&c.val0_bits, &half, 4);
    EXPECT(p->drain_ui_patch_batch_bytes(bytes(&c), 1) == nullptr);
    want.opacity = 0.5f;
    EXPECT(std::memcmp(&p->ui[3], &want, sizeof(want)) == 0);
    UiPatchCmd32 two[2] = {c, c};
    two[0].op = UI_OP_RECT;
    two[1].op = 9u;
    EXPECT(same(p->drain_ui_patch_batch_bytes(bytes(two), 2), "invalid_arg"));
    EXPECT(std::memcmp(&p->ui[3], &want, sizeof(want)) == 0);
    two[1].op = UI_OP_SO6_SEALED;
    EXPECT(same(p->drain_ui_patch_batch_bytes(bytes(two), 2), "so6_denied"));
}

void audio_ops()
{
    auto p = std::make_unique<Pillar5BatchHost>();
    p->init_scene();
    AudioCmd32 c{};
    c.handle_or_ent_h64 = pack_handle64(5u, 1u, KIND_AUDIO);
    c.op = AUD_OP_POST;
    c.asset_or_bus_id = 77u;
    c.px = 1.0f;
    c.param_f32 = 0.5f;
    EXPECT(p->drain_audio_batch_bytes(bytes(&c), 1) == nullptr);
    EXPECT(p->voices[5].active == 1u && p->voices[5].asset_id == 77u && p->voices[5].gain == 0.5f);
    const AudioVoiceState posted = p->voices[5];
    c.op = AUD_OP_BUS_GAIN;
    c.asset_or_bus_id = 2u;
    c.px = 9.0f;
    c.param_f32 = 0.25f;
    EXPECT(p->drain_audio_batch_bytes(bytes(&c), 1) == nullptr && p->bus_gain[2] == 0.25f);
    EXPECT(std::memcmp(&p->voices[5], &posted, sizeof(posted)) == 0); // a bus gain leaves the voice alone
    c.op = AUD_OP_DUCK;
    EXPECT(same(p->drain_audio_batch_bytes(bytes(&c), 1), "invalid_arg"));
    c.op = AUD_OP_BUS_GAIN;
    c.asset_or_bus_id = Pillar5BatchHost::kNumBuses;
    EXPECT(same(p->drain_audio_batch_bytes(bytes(&c), 1), "invalid_arg"));
}

// Every range of a batch is checked before the first byte is written.
void loc_text_ranges()
{
    auto p = std::make_unique<Pillar5BatchHost>();
    p->init_scene();
    uint8_t text[16], clean[16];
    std::memset(clean, '#', sizeof(clean));
    std::memcpy(text, clean, sizeof(text));
    LocFormatReq32 r[2]{};
    r[0].loc_id = 12u;
    r[0].out_cap_bytes = 8u;
    r[1] = r[0];
    r[1].out_offset = 8u;
    const auto format = [&](size_t len) { return p->format_loc_batch_bytes(reinterpret_cast<uint8_t*>(r), 2, text, len); };
    const LocFormatReq32 good = r[1];
    const uint64_t d0 = p->state_digest();
    const struct { uint32_t offset; uint16_t cap; size_t len; } refused[] = {
        {0xFFFFFFF0u, 32u, 16u}, {9u, 8u, 16u}, {8u, 8u, 15u}, {7u, 8u, 16u}, {0u, 8u, 16u}, {17u, 0u, 16u}};
    for (const auto& bad : refused)
    {
        r[1] = good;
        r[1].out_offset = bad.offset;
        r[1].out_cap_bytes = bad.cap;
        const LocFormatReq32 before[2] = {r[0], r[1]};
        EXPECT(format(bad.len) == 0u && std::memcmp(text, clean, 16) == 0 && std::memcmp(r, before, sizeof(r)) == 0);
        EXPECT(p->state_digest() == d0);
    }
    r[1] = good;
    EXPECT(format(16u) == 10u && r[0].out_written_len == 5u && r[1].out_written_len == 5u);
    EXPECT(std::memcmp(text, "L12:0###L12:0###", 16) == 0);
}

// One byte less than the rows of the call need: no texel and no vector is written.
void noise_buffers_are_whole()
{
    NoiseTileReq32 tile[2]{};
    for (NoiseTileReq32& t : tile)
    {
        t.tile_w = t.tile_h = 2u;
        t.step_q16 = 16384;
        t.octaves = 1u;
        t.lacunarity_q16 = 65536u;
    }
    tile[1].out_offset_bytes = 16u;
    uint8_t out[32]{}, zero[32]{};
    EXPECT(noise_fill_tile_buf_bytes(bytes(tile), sizeof(tile) - 1u, out, sizeof(out), 2u) == 0u);
    EXPECT(std::memcmp(out, zero, sizeof(out)) == 0);
    EXPECT(noise_fill_tile_buf_bytes(bytes(tile), sizeof(tile), out, sizeof(out), 2u) == 8u);
    const float at[6] = {0.5f, 1.25f, 2.0f, 3.5f, 0.75f, 1.0f};
    std::memset(out, 0, sizeof(out));
    EXPECT(noise_curl3_buf_bytes(7u, bytes(at), 23u, out, 24u, 2u, 65536) == 0u);
    EXPECT(noise_curl3_buf_bytes(7u, bytes(at), 24u, out, 23u, 2u, 65536) == 0u && std::memcmp(out, zero, sizeof(out)) == 0);
    EXPECT(noise_curl3_buf_bytes(7u, bytes(at), 24u, out, 24u, 2u, 65536) == 2u && std::memcmp(out, zero, 24) != 0);
}

// The lanes of SeekerState48 in the order of D35, the read-only row key and the read-only world rows.
void seeker_lanes()
{
    auto p = std::make_unique<SimJobsHost>();
    p->init_scene();
    const float* const lane[11] = {p->l4_px, p->l4_py, p->l4_pz, p->l4_vx, p->l4_vy, p->l4_vz, p->l4_hp,
                                   p->l4_armor, p->l4_penetration, p->l4_speed_limit, p->l4_threat_acc};
    const uint64_t row = pack_struct_ref64(0u, SimJobsHost::kSimTableId, SimJobsHost::kSimSchemaId, p->l4_gen, 5u);
    float v = 0.0f;
    for (uint32_t f = 0; f < 11u; ++f)
    {
        EXPECT(p->write_field_f32(0u, row, f, 40.0f + float(f)) && lane[f][5] == 40.0f + float(f));
        EXPECT(p->read_field_f32(0u, row, f, v) && v == 40.0f + float(f));
    }
    const uint64_t d0 = p->state_digest();
    EXPECT(!p->write_field_f32(0u, row, 11u, 1.0f) && !p->read_field_f32(0u, row, 11u, v));
    EXPECT(!p->write_field_f32(0u, row, 6u, kNaN));
    const uint64_t citizen = pack_struct_ref64(0u, SimJobsHost::kWorldTableId, SimJobsHost::kWorldSchemaId, p->l4_gen, 5u);
    EXPECT(struct_ref64_table(citizen) == 0x4000u && struct_ref64_schema(citizen) == 0x800u && struct_ref64_row(citizen) == 5u);
    EXPECT(!p->write_field_f32(0u, citizen, 0u, 1.0f) && !p->read_field_f32(0u, citizen, 0u, v));
    const uint64_t gone = pack_struct_ref64(0u, SimJobsHost::kSimTableId, SimJobsHost::kSimSchemaId, uint16_t(p->l4_gen + 1u), 5u);
    EXPECT(p->struct_row_live(0u, row) && !p->struct_row_live(0u, gone) && !p->write_field_f32(0u, gone, 0u, 1.0f));
    EXPECT(p->state_digest() == d0);
}

void dynamic_mesh_generations()
{
    auto p = std::make_unique<ProcGenBatchHost>();
    p->init_scene();
    uint64_t h = 0, again = 0;
    EXPECT(p->create_dynamic_mesh(4u, 6u, h) == nullptr);
    const uint32_t slot = handle64_index(h);
    CoreVertexMl16 v[8]{};
    uint16_t idx[6]{};
    const float lo[3] = {0, 0, 0}, hi[3] = {1, 2, 3}, bad[3] = {-1, 2, 3};
    const auto upload = [&](uint64_t m, uint32_t nv, const float* mx) {
        return p->upload_dynamic_mesh_bytes(m, bytes(v), sizeof(v), nv, bytes(idx), sizeof(idx), 6u, lo, mx);
    };
    EXPECT(upload(h, 4u, hi) == nullptr && p->mesh_bounds[slot][5] == 3.0f);
    EXPECT(same(upload(h, 5u, hi), "invalid_arg")); // more vertices than the mesh was created for
    EXPECT(same(upload(h, 4u, bad), "invalid_arg"));
    EXPECT(p->release_dynamic_mesh(h) == nullptr && same(p->release_dynamic_mesh(h), "stale_handle"));
    for (uint32_t i = 0; i < ProcGenBatchHost::kMaxPoolSlots && handle64_index(again) != slot; ++i)
        EXPECT(p->create_dynamic_mesh(4u, 6u, again) == nullptr);
    EXPECT(handle64_index(again) == slot && again != h);
    EXPECT(same(upload(h, 4u, hi), "stale_handle") && upload(again, 4u, hi) == nullptr);
    uint64_t t = 0;
    EXPECT(p->create_dynamic_texture(8u, 8u, 0u, t) == nullptr && p->tex_live(t));
    EXPECT(p->release_dynamic_texture(t) == nullptr && !p->tex_live(t));
}

// The offsets, the index width, the row stride and the format of the two upload records.
void upload_records()
{
    auto p = std::make_unique<ProcGenBatchHost>();
    p->init_scene();
    uint64_t m = 0, t = 0;
    EXPECT(p->create_dynamic_mesh(4u, 6u, m) == nullptr && p->create_dynamic_texture(4u, 4u, 1u, t) == nullptr);
    CoreVertexMl16 v[4]{};
    uint32_t wide[4] = {9u, 1u, 2u, 3u};
    DynMeshUploadCmd32 mc{};
    mc.mesh_h64 = m;
    mc.vtx_count = 4u;
    mc.idx_offset = 1u;
    mc.idx_count = 3u;
    mc.flags = 1u; // 4 B indices
    const auto mesh = [&] {
        return p->submit_dynamic_uploads_batch_bytes(bytes(&mc), sizeof(mc), bytes(v), sizeof(v), bytes(wide), sizeof(wide), 1u);
    };
    EXPECT(mesh() == nullptr && p->indices[0] == 1u && p->indices[1] == 2u && p->indices[2] == 3u);
    mc.idx_count = 4u; // inside the buffer as 2 B indices, outside as 4 B indices
    EXPECT(same(mesh(), "invalid_arg"));
    mc.flags = 0u;
    EXPECT(mesh() == nullptr);
    mc.flags = 1u;
    mc.idx_count = 3u;
    wide[3] = 0x10000u;
    EXPECT(same(mesh(), "invalid_arg"));

    uint32_t px[8] = {1u, 2u, 0u, 0u, 3u, 4u, 0u, 0u}; // two rows of 2 texels, 16 B apart
    DynTexUploadCmd32 tc{};
    tc.tex_h64 = t;
    tc.w = 2u;
    tc.h = 2u;
    tc.src_row_stride = 16u;
    tc.format_u16 = 1u;
    const auto tex = [&](size_t len) {
        return p->submit_texture_uploads_batch_bytes(bytes(&tc), sizeof(tc), bytes(px), len, 1u);
    };
    EXPECT(tex(24u) == nullptr); // the last row needs no padding
    EXPECT(p->tex_rgba[0] == 1u && p->tex_rgba[1] == 2u);
    EXPECT(p->tex_rgba[ProcGenBatchHost::kTexW] == 3u && p->tex_rgba[ProcGenBatchHost::kTexW + 1u] == 4u);
    EXPECT(same(tex(23u), "invalid_arg"));
    tc.src_row_stride = 4u; // below one row of 8 B
    EXPECT(same(tex(sizeof(px)), "invalid_arg"));
    tc.src_row_stride = 0u;
    tc.format_u16 = 0u; // not the format of the texture
    EXPECT(same(tex(sizeof(px)), "invalid_arg"));
    tc.format_u16 = 1u;
    EXPECT(tex(16u) == nullptr);

    // A range that ends one row past its buffer, or that wraps in 32 bits, changes nothing.
    const uint64_t d0 = p->state_digest();
    wide[3] = 3u;
    const DynMeshUploadCmd32 mesh_good = mc;
    const struct { uint32_t vo, vc, io, ic; } ranges[] = {{1u, 4u, 0u, 3u}, {0u, 5u, 0u, 3u}, {0u, 4u, 2u, 3u}, {UINT32_MAX - 3u, 4u, 0u, 3u},
        {0u, 4u, UINT32_MAX - 1u, 3u}, {0u, UINT32_MAX, 0u, 3u}, {0u, 4u, 0u, UINT32_MAX}, {UINT32_MAX, UINT32_MAX, 0u, 3u}};
    for (const auto& r : ranges)
    {
        mc.vtx_offset = r.vo;
        mc.vtx_count = r.vc;
        mc.idx_offset = r.io;
        mc.idx_count = r.ic;
        EXPECT(same(mesh(), "invalid_arg") && p->state_digest() == d0);
    }
    mc = mesh_good;
    EXPECT(mesh() == nullptr);
    const DynTexUploadCmd32 tex_good = tc;
    const uint64_t d1 = p->state_digest();
    for (int bad = 0; bad < 4; ++bad)
    {
        tc = tex_good;
        (bad == 0 ? tc.x : bad == 1 ? tc.y : bad == 2 ? tc.w : tc.h) = bad < 2 ? 3u : 0xFFFFu;
        EXPECT(same(tex(sizeof(px)), "invalid_arg") && p->state_digest() == d1);
    }
}

void texture_overrides()
{
    auto p = std::make_unique<ProcGenBatchHost>();
    auto r = std::make_unique<StageRenderCmdRing>();
    p->init_scene();
    uint64_t m[StageRenderCmdRing::kMaterialSlots]{}, t = 0;
    for (uint64_t& h : m)
        EXPECT(r->alloc_material(h));
    EXPECT(p->create_dynamic_texture(8u, 8u, 0u, t) == nullptr);
    const uint64_t d = p->state_digest();
    EXPECT(same(p->set_texture_override(m[70], 0, t), "stale_handle")); // no material owner
    p->materials = r.get();
    EXPECT(same(p->set_texture_override(pack_handle64(70u, 9u, KIND_CITIZEN), 0, t), "stale_handle"));
    EXPECT(same(p->set_texture_override(pack_handle64(5000u, 1u, KIND_STAGE_MATERIAL_INST), 0, t), "stale_handle"));
    EXPECT(same(p->set_texture_override(m[70], 4, t), "invalid_arg") && same(p->set_texture_override(m[70], 0, m[1]), "invalid_arg"));
    EXPECT(p->state_digest() == d);
    // Each of the 256 materials has its own row.
    EXPECT(p->set_texture_override(m[70], 0, t) == nullptr && p->state_digest() != d);
    EXPECT(p->mat_tex_overrides[70][0] == t && p->mat_tex_overrides[6][0] == 0u);
    EXPECT(p->release_dynamic_texture(t) == nullptr && same(p->set_texture_override(m[255], 0, t), "stale_handle"));
}

void vertex_positions_are_unorm16()
{
    static_assert(sizeof(CoreVertexMl16) == 16, "vertex stride");
    CoreVertexMl16 v{};
    ProcGenBatchHost::pack_vertex_lane(v, 0.0f, 1.0f, 0.5f, 0x1234u, 0xAABBCCDDu, 7u);
    EXPECT(v.pos[0] == 0u && v.pos[1] == 65535u && v.pos[2] == 32768u && v.rgba8 == 7u);
    ProcGenBatchHost::pack_vertex_lane(v, -3.0f, 9.0f, kNaN, 0u, 0u, 0u);
    EXPECT(v.pos[0] == 0u && v.pos[1] == 65535u && v.pos[2] == 0u);
}

void wfc_sessions()
{
    auto p = std::make_unique<ProcGenBatchHost>();
    p->init_scene();
    p->current_tick = 100u;
    uint64_t a = 0, b = 0;
    EXPECT(p->solve_wfc(1u, 104u, a) == nullptr && p->wfc_status(a) == 0u);
    const ProcGenBatchHost::WfcSession before = *p->wfc_session(a);
    EXPECT(p->solve_wfc(2u, 110u, b) == nullptr && a != b);
    EXPECT(std::memcmp(before.cells, p->wfc_session(a)->cells, sizeof(before.cells)) == 0); // own cells
    p->current_tick = 104u;
    EXPECT(p->wfc_status(a) == 1u && p->wfc_status(b) == 0u);
    EXPECT(p->wfc_status(0) == 3u && p->wfc_status(pack_handle64(0u, 99u, KIND_WFC_SESSION)) == 3u);
    p->current_tick = 0u;
    const char* err = nullptr;
    for (uint32_t i = 0; i <= ProcGenBatchHost::kWfcSessions && !err; ++i)
        err = p->solve_wfc(i, 1000u, b);
    EXPECT(same(err, "capacity_full"));
}

void noise_extreme_coordinates()
{
    // The test builds this file with -fsanitize=undefined, which stops the run on a signed overflow.
    for (uint8_t kind = 0; kind < 8; ++kind)
        for (const int32_t x : {INT32_MIN, INT32_MAX, 0})
        {
            const uint32_t a = noise_sample_rgba8(7u, x, INT32_MAX, kind, 8u, 0x7FFFu, 0xFFFFFFFFu);
            EXPECT(a == noise_sample_rgba8(7u, x, INT32_MAX, kind, 8u, 0x7FFFu, 0xFFFFFFFFu));
        }
}

CinemaTrackCmd32 cine(uint64_t h, uint16_t op, float param = 0.0f)
{
    CinemaTrackCmd32 c{};
    c.track_or_seq_h64 = h;
    c.op_grammar = op;
    c.param_f32 = param;
    return c;
}

void cinema_tracks()
{
    auto p = std::make_unique<Pillar02BatchHost>();
    p->init_scene();
    const auto submit = [&](const CinemaTrackCmd32& c) { return p->submit_cinema_track_batch_bytes(bytes(&c), 32, 1); };
    uint64_t t = 0, u = 0;
    EXPECT(p->start_cinema_track(1.5f, t) == nullptr && p->cinema_track_live(t));
    EXPECT(submit(cine(t, CIN_OP_STOP)) == nullptr && !p->cinema_track_live(t)); // a cut-in can be cancelled
    EXPECT(same(p->stop_cinema(t), "stale_handle") && same(submit(cine(t, CIN_OP_PAUSE)), "stale_handle"));
    EXPECT(p->start_cinema_track(1.0f, u) == nullptr && submit(cine(u, CIN_OP_PAUSE)) == nullptr);
    p->advance_cinema(5.0f);
    EXPECT(p->cinema_track_live(u)); // paused
    EXPECT(submit(cine(u, CIN_OP_RESUME)) == nullptr && submit(cine(u, CIN_OP_SET_RATE, 2.0f)) == nullptr);
    p->advance_cinema(0.25f);
    EXPECT(p->cinema_track_live(u));
    p->advance_cinema(0.25f);
    EXPECT(!p->cinema_track_live(u) && p->active_cinema_tracks == 0u);
    // A track that a command stops is stale for the rest of its batch: no write, and never the main sequence.
    const auto submit2 = [&](const CinemaTrackCmd32& a, const CinemaTrackCmd32& b) {
        const CinemaTrackCmd32 two[2] = {a, b};
        return p->submit_cinema_track_batch_bytes(bytes(two), sizeof(two), 2);
    };
    EXPECT(p->start_cinema_track(1.0f, t) == nullptr && p->start_cinema_track(1.0f, u) == nullptr);
    p->cinema_seq_playing = 1u;
    const uint64_t d = p->state_digest();
    EXPECT(same(submit2(cine(t, CIN_OP_STOP), cine(t, CIN_OP_PAUSE)), "stale_handle"));
    EXPECT(same(submit2(cine(t, CIN_OP_STOP), cine(t, CIN_OP_STOP)), "stale_handle"));
    EXPECT(p->state_digest() == d && p->cinema_track_live(t));
    EXPECT(submit2(cine(t, CIN_OP_PAUSE), cine(t, CIN_OP_STOP)) == nullptr && !p->cinema_track_live(t));
    const uint64_t seq = pack_handle64(1u, 1u, KIND_STAGE_SEQUENCE);
    EXPECT(submit2(cine(u, CIN_OP_STOP), cine(seq, CIN_OP_RESUME)) == nullptr);
    EXPECT(!p->cinema_track_live(u) && p->cinema_seq_playing == 1u);
    EXPECT(submit2(cine(seq, CIN_OP_STOP), cine(seq, CIN_OP_RESUME)) == nullptr && p->cinema_seq_playing == 1u);
    EXPECT(submit(cine(seq, CIN_OP_PAUSE)) == nullptr);
    EXPECT(same(submit(cine(seq, 7u)), "invalid_arg") && same(submit(cine(seq, CIN_OP_SEEK)), "invalid_arg"));
    EXPECT(same(submit(cine(0, CIN_OP_PAUSE)), "invalid_arg"));
    CinemaTrackCmd32 c = cine(seq, CIN_OP_PAUSE);
    c.flags_shutter = 0x4000u;
    EXPECT(same(submit(c), "so6_denied"));
    c.flags_shutter = 0x8000u;
    EXPECT(same(submit(c), "strobe_clamped"));
    EXPECT(same(p->start_cinema_track(0.0f, t), "invalid_arg"));
}

void spell_impulses_expire()
{
    auto p = std::make_unique<Pillar02BatchHost>();
    p->init_scene();
    p->advance_sim_tick(10u);
    SpellImpulseCmd64 c[2]{};
    c[0].radius_m = c[1].radius_m = 1.0f;
    c[0].ttl_ticks = 2u;
    c[1].ttl_ticks = 5u;
    c[1].owner_id = 42u;
    EXPECT(p->submit_spell_impulses_batch_bytes(bytes(c), sizeof(c), 2) == nullptr && p->impulses_active == 2u);
    p->advance_sim_tick(11u);
    EXPECT(p->impulses_active == 2u);
    p->advance_sim_tick(12u);
    EXPECT(p->impulses_active == 1u && p->spell_impulses[0].owner_id == 42u);
    p->advance_sim_tick(15u);
    EXPECT(p->impulses_active == 0u);
    // The cap is a limit on live impulses, not on the session.
    for (uint64_t t = 16; t < 16 + 4 * Pillar02BatchHost::kDaImpulseCap; ++t)
    {
        p->advance_sim_tick(t);
        EXPECT(p->submit_spell_impulses_batch_bytes(bytes(c), sizeof(c), 1) == nullptr);
    }
}

void sdf_carve_rows()
{
    auto p = std::make_unique<Pillar02BatchHost>();
    p->init_scene();
    const uint64_t d0 = p->state_digest();
    SdfCarveCmd16 c[2] = {{{1, 2, 3}, 0.5f}, {{4, 5, 6}, 0.0f}};
    EXPECT(same(p->carve_sdf_batch_bytes(bytes(c), sizeof(c), 2), "invalid_arg") && p->state_digest() == d0);
    c[1].radius_m = 2.0f;
    EXPECT(same(p->carve_sdf_batch_bytes(bytes(c), sizeof(c) - 1, 2), "invalid_arg"));
    EXPECT(p->carve_sdf_batch_bytes(bytes(c), sizeof(c), 2) == nullptr && p->sdf_carves_total == 2u);
    EXPECT(p->state_digest() != d0);
}

void nav_point_count()
{
    auto p = std::make_unique<Pillar02BatchHost>();
    p->init_scene();
    NavPathReq32 r{};
    r.to_xyz[0] = 5.0f;
    r.area_mask_u16_max_pts_u16 = 1u | (8u << 16);
    NavPathPt16 pts[2];
    std::memset(pts, 0xEE, sizeof(pts));
    uint16_t n = 0;
    EXPECT(p->find_paths_batch_bytes(bytes(&r), 32, reinterpret_cast<uint8_t*>(pts), sizeof(pts),
                                     reinterpret_cast<uint8_t*>(&n), 2, 1) == 1u);
    EXPECT(n == 1u && bytes(pts)[16] == 0xEE); // the count is the number of points written
}

void digests_cover_state()
{
    auto p = std::make_unique<Pillar02BatchHost>();
    p->init_scene();
    uint64_t d = p->state_digest(), h = 0;
    const auto changed = [&] { const uint64_t n = p->state_digest(); const bool c = n != d; d = n; return c; };
    EXPECT(p->start_cinema_track(1.0f, h) == nullptr && changed());
    p->st8.set_strict(true);
    EXPECT(changed());
    p->weather_intensity += 0.25f;
    EXPECT(changed());
    p->lights.spawn(h);
    EXPECT(changed());
    p->active_tier = 0u;
    p->init_scene();
    EXPECT(p->active_tier == 3u); // the tier of one script does not reach the next
    auto j = std::make_unique<SimJobsHost>();
    j->init_scene();
    const uint64_t j0 = j->state_digest();
    j->l4_hp[3] += 1;
    EXPECT(j->state_digest() != j0);
}

// --- Refused input. Each check names a bad field in the last record of a batch, where a check that runs while the
// batch is applied would already have written the first record. ---

void living_subjects()
{
    auto p = std::make_unique<LivingWorldBatchHost>();
    p->init_scene();
    const struct { uint16_t op; uint8_t kind; uint32_t rows; } ops[8] = {
        {LW_OP_NEED_DELTA, KIND_CITIZEN, 256u}, {LW_OP_SFDB_DELTA, KIND_CITIZEN, 256u},
        {LW_OP_RUMOR_QUEUE, KIND_CITIZEN, 256u}, {LW_OP_SCHEDULE_EXC, KIND_CITIZEN, 256u},
        {LW_OP_POLITY_STRAIN, KIND_POLITY, 32u}, {LW_OP_HABITAT_DELTA, KIND_ZONE, 64u},
        {LW_OP_FIELD_INJECT, KIND_ZONE, 64u}, {LW_OP_ECON_TARIFF, KIND_DISTRICT, 64u}};
    const uint64_t d0 = p->full_state_digest();
    for (const auto& o : ops)
    {
        const uint32_t mask = 1u << o.op;
        LivingCmd32 c[2]{};
        c[0].op = c[1].op = o.op;
        c[0].subject = c[1].subject = pack_handle64(o.rows - 1u, 1u, o.kind);
        EXPECT(p->living_cmds_error(bytes(c), 2, mask) == nullptr);
        c[0].val0_i32 = 5;
        const uint64_t good = c[1].subject;
        const uint64_t bad[] = {0u, 0xDEADBEEFFFFFFFC3ull, pack_handle64(o.rows, 1u, o.kind),
                                pack_handle64(UINT32_MAX, 1u, o.kind), pack_handle64(0u, 0u, o.kind),
                                pack_handle64(0u, 2u, o.kind), pack_handle64(0u, 1u, KIND_ACTOR)};
        for (uint64_t b : bad)
        {
            c[1].subject = b;
            EXPECT(same(p->living_cmds_error(bytes(c), 2, mask), "invalid_arg"));
            EXPECT(p->drain_living_cmds_bytes(bytes(c), 2, mask) == 0u && p->full_state_digest() == d0);
        }
        for (uint32_t bit = 0; bit < 64u; ++bit) // every damaged kind, generation or slot that leaves the table
        {
            c[1].subject = good ^ (1ull << bit);
            const bool in_table = bit < 32u && handle64_index(c[1].subject) < o.rows;
            EXPECT((p->living_cmds_error(bytes(c), 2, mask) == nullptr) == in_table);
        }
    }
}

// A delta may have any int32 value: the sum is clamped, it does not wrap.
void living_delta_sums()
{
    auto p = std::make_unique<LivingWorldBatchHost>();
    p->init_scene();
    const auto send = [&](uint16_t op, uint64_t subject, int32_t v0, int32_t v1) {
        LivingCmd32 c{};
        c.op = op;
        c.subject = subject;
        c.val0_i32 = v0;
        c.val1_i32 = v1;
        return p->drain_living_cmds_bytes(bytes(&c), 1, 1u << op) == 1u;
    };
    const uint64_t citizen = pack_handle64(3u, 1u, KIND_CITIZEN), polity = pack_handle64(3u, 1u, KIND_POLITY);
    const uint64_t market = pack_handle64(3u, 1u, KIND_DISTRICT);
    for (int32_t v : {INT32_MAX, INT32_MIN, 40000, -40000})
    {
        const bool up = v > 0;
        for (int i = 0; i < 2; ++i) // the second sum starts at the limit
        {
            CitizenState48 expected[LivingWorldBatchHost::kNumCitizens];
            std::memcpy(expected, p->citizens, sizeof(expected));
            expected[3].needs_wealth_u64 = (expected[3].needs_wealth_u64 & ~uint64_t(0xFFu)) | (up ? 255u : 0u);
            EXPECT(send(LW_OP_NEED_DELTA, citizen, v, -999));
            EXPECT(std::memcmp(p->citizens, expected, sizeof(expected)) == 0);
            EXPECT(send(LW_OP_SFDB_DELTA, citizen, v, v));
            // Two deltas of 40000 pass from one limit to the other.
            EXPECT(i == 0 || (p->edges[3].axes_q15[0] == (up ? 32767 : -32768) && p->edges[3].axes_q15[1] == (up ? 32767 : -32768)));
            EXPECT(send(LW_OP_POLITY_STRAIN, polity, v, v) && p->polities[3].tax_bps == (up ? 10000u : 0u));
            EXPECT(i == 0 || p->polities[3].strain_i16 == (up ? 32767 : -32768));
            EXPECT(send(LW_OP_ECON_TARIFF, market, v, 0) && p->markets[3].tariff_bps == (up ? 10000u : 0u));
        }
    }
    const uint64_t d0 = p->full_state_digest();
    EXPECT(!send(LW_OP_SCHEDULE_EXC, citizen, 65536, 0) && !send(LW_OP_SCHEDULE_EXC, citizen, -1, 0) && p->full_state_digest() == d0);
    EXPECT(send(LW_OP_SCHEDULE_EXC, citizen, 65535, 0) && p->schedules[3].activity_id == 65535u);
}

// One record above the cap gives "batch_overflow"; a buffer that is too short for the count gives "invalid_arg" first.
void batch_caps()
{
    EXPECT(whole_i32(0.0) == 0 && whole_i32(-3.0) == -3 && whole_i32(2147483647.0) == INT32_MAX);
    for (double bad : {1.5, 2147483648.0, -2147483649.0, double(kNaN), double(INFINITY), -double(INFINITY)})
        EXPECT(whole_i32(bad) == -1);
    EXPECT(batch_size_error(0, 0, 32, 4) == nullptr && batch_size_error(4, 128, 32, 4) == nullptr);
    EXPECT(same(batch_size_error(5, 160, 32, 4), "batch_overflow") && same(batch_size_error(5, 159, 32, 4), "invalid_arg"));
    EXPECT(same(batch_size_error(-1, 160, 32, 4), "invalid_arg"));
    static const uint8_t zero[257 * 64]{};
    auto g = std::make_unique<ProcGenBatchHost>();
    g->init_scene();
    auto p = std::make_unique<Pillar02BatchHost>();
    p->init_scene();
    const uint64_t d0 = g->state_digest(), d1 = p->state_digest();
    const auto sizes = [&](uint32_t cap, size_t stride, auto submit) {
        return same(submit(size_t(cap + 1u) * stride, cap + 1u), "batch_overflow") &&
               same(submit(size_t(cap + 1u) * stride - 1u, cap + 1u), "invalid_arg") &&
               g->state_digest() == d0 && p->state_digest() == d1;
    };
    EXPECT(sizes(256u, 32u, [&](size_t len, uint32_t n) { return g->submit_dynamic_uploads_batch_bytes(zero, len, zero, 64, zero, 64, n); }));
    EXPECT(sizes(256u, 32u, [&](size_t len, uint32_t n) { return g->submit_texture_uploads_batch_bytes(zero, len, zero, 64, n); }));
    EXPECT(sizes(64u, 32u, [&](size_t len, uint32_t n) { return p->submit_swarm_cmds_batch_bytes(zero, len, n); }));
    EXPECT(sizes(64u, 32u, [&](size_t len, uint32_t n) { return p->submit_interact_splats_batch_bytes(zero, len, n); }));
    EXPECT(sizes(64u, 32u, [&](size_t len, uint32_t n) { return p->submit_cinema_track_batch_bytes(zero, len, n); }));
    EXPECT(sizes(64u, 64u, [&](size_t len, uint32_t n) { return p->submit_spell_impulses_batch_bytes(zero, len, n); }));
    EXPECT(sizes(64u, 16u, [&](size_t len, uint32_t n) { return p->submit_hero_rigs_batch_bytes(zero, sizeof(zero), zero, len, n); }));
    EXPECT(sizes(512u, 16u, [&](size_t len, uint32_t n) { return p->carve_sdf_batch_bytes(zero, len, n); }));
}

void trade_orders()
{
    auto p = std::make_unique<LivingWorldBatchHost>();
    p->init_scene();
    const uint64_t d0 = p->full_state_digest();
    TradeOrder32 good{};
    good.actor_or_ent = pack_handle64(3u, 1u, KIND_CITIZEN);
    good.district_id = 1u;
    good.commodity_id = 1u;
    good.qty = 4u;
    good.limit_price_q16 = 256 << 16;
    good.expected_gen = p->markets[9].last_gen;
    const auto refused = [&](auto change) {
        TradeOrder32 o[2] = {good, good};
        change(o[1]);
        return same(p->trade_orders_error(bytes(o), 2), "invalid_arg") && p->drain_trade_orders_bytes(bytes(o), 2) == 0u &&
               p->full_state_digest() == d0;
    };
    EXPECT(refused([](TradeOrder32& o) { o.district_id = 8u; }));
    EXPECT(refused([](TradeOrder32& o) { o.commodity_id = 8u; }));
    EXPECT(refused([](TradeOrder32& o) { o.mint_id = 2u; }));
    EXPECT(refused([](TradeOrder32& o) { o.side_flags = 4u; }));
    EXPECT(refused([](TradeOrder32& o) { o.expected_gen += 1u; }));
    EXPECT(refused([](TradeOrder32& o) { o.actor_or_ent = 0u; }));
    EXPECT(refused([](TradeOrder32& o) { o.actor_or_ent = pack_handle64(256u, 1u, KIND_CITIZEN); }));
    EXPECT(refused([](TradeOrder32& o) { o.actor_or_ent = pack_handle64(3u, 2u, KIND_CITIZEN); }));
    EXPECT(refused([](TradeOrder32& o) { o.actor_or_ent = pack_handle64(3u, 1u, KIND_AUDIO); }));
    // Two orders for one market are both made for its generation before the batch.
    const TradeOrder32 two[2] = {good, good};
    EXPECT(p->drain_trade_orders_bytes(bytes(two), 2) == 2u && p->full_state_digest() != d0);
}

// Each reader with one buffer for ids and rows: 0 rows, and the buffer is as before.
void readers_need_two_buffers()
{
    alignas(16) uint8_t buf[256];
    const auto refused = [&](uint8_t kind, uint32_t out_at, auto read) {
        std::memset(buf, 0xA5, sizeof(buf));
        for (uint32_t i = 0; i < 3u; ++i)
        {
            const uint64_t h = pack_handle64(i + 1u, 1u, kind);
            std::memcpy(buf + i * 8u, &h, sizeof(h));
        }
        uint8_t was[sizeof(buf)];
        std::memcpy(was, buf, sizeof(buf));
        return read(buf, buf + out_at) == 0u && std::memcmp(was, buf, sizeof(buf)) == 0;
    };
    auto lw = std::make_unique<LivingWorldBatchHost>();
    lw->init_scene();
    for (uint32_t at : {0u, 16u}) // the same range, and rows that start inside the ids
    {
        EXPECT(refused(KIND_CITIZEN, at, [&](uint8_t* a, uint8_t* o) { return lw->read_citizens_batch_bytes(a, o, 3); }));
        EXPECT(refused(KIND_CITIZEN, at, [&](uint8_t* a, uint8_t* o) { return lw->read_schedules_batch_bytes(a, o, 3); }));
        EXPECT(refused(KIND_POLITY, at, [&](uint8_t* a, uint8_t* o) { return lw->read_polities_batch_bytes(a, o, 3); }));
        EXPECT(refused(KIND_ZONE, at, [&](uint8_t* a, uint8_t* o) { return lw->read_habitats_batch_bytes(a, o, 3); }));
    }
    EXPECT(refused(0u, 0u, [&](uint8_t* a, uint8_t* o) { return lw->read_markets_batch_bytes(a, o, 3); }));
    // Ranges that only touch do not overlap.
    const uint64_t one = pack_handle64(7u, 1u, KIND_CITIZEN);
    std::memcpy(buf, &one, sizeof(one));
    EXPECT(lw->read_citizens_batch_bytes(buf, buf + 8, 1) == 1u && std::memcmp(buf + 8, &lw->citizens[7], 48) == 0);

    auto ph = std::make_unique<PhysicsBatchHost>();
    ph->init_scene();
    EXPECT(refused(KIND_RIGID_BODY, 0u, [&](uint8_t* a, uint8_t* o) { return ph->read_bodies_batch_bytes(a, o, 3); }));

    auto p2 = std::make_unique<Pillar02BatchHost>();
    p2->init_scene();
    EXPECT(refused(KIND_ACTOR, 0u, [&](uint8_t* a, uint8_t* o) { return p2->perception_batch_bytes(a, 24, o, 96, 3); }));
    EXPECT(refused(KIND_SWARM, 0u, [&](uint8_t* a, uint8_t* o) { return p2->read_swarms_batch_bytes(a, 24, o, 96, 3); }));
    std::memset(buf, 0, sizeof(buf));
    uint8_t other[256]{};
    EXPECT(p2->find_paths_batch_bytes(buf, 96, buf, 96, other, 96, 3) == 0u);
    EXPECT(p2->find_paths_batch_bytes(buf, 96, other, 96, buf, 96, 3) == 0u);
    EXPECT(p2->find_paths_batch_bytes(buf, 96, other, 96, other, 96, 3) == 0u);
    EXPECT(p2->find_paths_batch_bytes(buf, 96, other, 96, other + 96, 96, 3) == 3u);

    auto p5 = std::make_unique<Pillar5BatchHost>();
    p5->init_scene();
    EXPECT(p5->format_loc_batch_bytes(buf, 2, buf, sizeof(buf)) == 0u);
    NoiseTileReq32 tile[2]{};
    tile[0].tile_w = tile[0].tile_h = 4u;
    tile[0].step_q16 = 16384;
    tile[0].octaves = 1u;
    tile[0].lacunarity_q16 = 65536u;
    EXPECT(noise_fill_tile_buf_bytes(bytes(tile), sizeof(tile), reinterpret_cast<uint8_t*>(tile), sizeof(tile), 2u) == 0u);
}

// The row of swarm i must not be the handle of swarm i + 1, so each handle is read once and one buffer is refused.
void swarm_handles_are_read_once()
{
    auto p = std::make_unique<Pillar02BatchHost>();
    p->init_scene();
    alignas(16) uint8_t buf[64]{};
    const uint64_t h[2] = {pack_handle64(0u, p->swarm_gen[0], KIND_SWARM), pack_handle64(1u, p->swarm_gen[1], KIND_SWARM)};
    SwarmState32 rows[2]{};
    EXPECT(p->read_swarms_batch_bytes(bytes(h), 16, reinterpret_cast<uint8_t*>(rows), 64, 2) == 2u);
    EXPECT(std::memcmp(rows, p->swarms, sizeof(rows)) == 0);
    std::memcpy(buf, h, sizeof(h));
    const uint32_t forged = 0x7FFFFFFFu; // this word of row 0 lands on the slot of handle 1
    std::memcpy(reinterpret_cast<uint8_t*>(&p->swarms[0]) + 8, &forged, sizeof(forged));
    EXPECT(p->read_swarms_batch_bytes(buf, 16, buf, 64, 2) == 0u && std::memcmp(buf, h, sizeof(h)) == 0);
}

void field_sample_masks()
{
    auto p = std::make_unique<LivingWorldBatchHost>();
    p->init_scene();
    p->fields[0].channel_mask = 0x0Fu;
    const float vals[4] = {1.0f, 2.0f, 3.0f, 4.0f};
    std::memcpy(p->fields[0].vals, vals, sizeof(vals));
    const auto sample = [&](uint32_t mask, FieldSample32& s) {
        s = FieldSample32{};
        s.px = p->fields[0].px; s.py = p->fields[0].py; s.pz = p->fields[0].pz;
        s.channel_mask = mask;
        return p->sample_fields_batch_bytes(reinterpret_cast<uint8_t*>(&s), 1);
    };
    FieldSample32 s;
    for (uint32_t mask : {0u, 0x1Fu, 0xFFu, 0x100u, 0x101u, UINT32_MAX})
    {
        EXPECT(sample(mask, s) == 0u && s.channel_mask == mask && s.vals[0] == 0.0f);
    }
    for (uint32_t mask = 1u; mask < 256u; ++mask)
    {
        float want[4]{};
        uint32_t used = 0;
        for (uint32_t c = 0; c < 8u; ++c)
            if ((mask >> c) & 1u)
            {
                if (used < 4u && c < 4u)
                    want[used] = vals[c];
                ++used;
            }
        EXPECT(sample(mask, s) == (used <= 4u ? 1u : 0u));
        EXPECT(used > 4u || (s.channel_mask == mask && std::memcmp(s.vals, want, sizeof(want)) == 0));
    }
    FieldSample32 two[2]{};
    two[0].channel_mask = 1u;
    two[0].px = 5.0f;
    EXPECT(p->sample_fields_batch_bytes(reinterpret_cast<uint8_t*>(two), 2) == 0u && two[0].px == 5.0f);

    // No value can be read there: each used value is the canonical quiet NaN, the rest is 0 and the mask stays.
    const float inf = std::numeric_limits<float>::infinity();
    const float off[][3] = {{-16.5f, 0.0f, 0.0f}, {240.0f, 0.0f, 0.0f}, {0.0f, 0.0f, 240.0f}, {0.0f, inf, 0.0f}, {-inf, 0.0f, 0.0f}};
    for (const auto& at : off)
    {
        two[0] = FieldSample32{};
        two[0].px = at[0]; two[0].py = at[1]; two[0].pz = at[2];
        two[0].channel_mask = 0x21u;
        EXPECT(p->sample_fields_batch_bytes(reinterpret_cast<uint8_t*>(two), 1) == 1u);
        uint32_t bits[4];
        std::memcpy(bits, two[0].vals, sizeof(bits));
        EXPECT(two[0].channel_mask == 0x21u && two[0].px == at[0] && two[0].pz == at[2]);
        EXPECT(bits[0] == 0x7FC00000u && bits[1] == 0x7FC00000u && bits[2] == 0u && bits[3] == 0u);
    }
}

void light_and_pin_records()
{
    auto r = std::make_unique<StageRenderCmdRing>();
    uint64_t h = 0;
    EXPECT(r->lights.spawn(h));
    LightCmd32 good{};
    good.stable_source_id = handle64_index(h);
    good.radius_m = 8.0f;
    good.intensity_f16 = 0x3C00u;
    good.light_kind = 2u;
    good.flags = 7u;
    EXPECT(r->light_cmds_error(bytes(&good), 1) == nullptr);
    const auto refused = [&](auto change) {
        LightCmd32 c[2] = {good, good};
        change(c[1]);
        return same(r->light_cmds_error(bytes(c), 2), "invalid_arg");
    };
    EXPECT(refused([](LightCmd32& c) { c.stable_source_id = LightSlotPool::kCap; }));
    EXPECT(refused([](LightCmd32& c) { c.stable_source_id |= 0xFFFFFF00u; })); // the old mask found a slot here
    EXPECT(refused([](LightCmd32& c) { c.stable_source_id ^= 1u; }));          // a slot with no light
    EXPECT(refused([](LightCmd32& c) { c.pos_y = kNaN; }));
    EXPECT(refused([](LightCmd32& c) { c.radius_m = 0.0f; }));
    EXPECT(refused([](LightCmd32& c) { c.radius_m = kNaN; }));
    EXPECT(refused([](LightCmd32& c) { c.intensity_f16 = 0x7C00u; }));
    EXPECT(refused([](LightCmd32& c) { c.intensity_f16 = 0xBC00u; }));
    EXPECT(refused([](LightCmd32& c) { c.light_kind = 3u; }));
    EXPECT(refused([](LightCmd32& c) { c.flags = 8u; }));
    RenderCmd16 light{StageRenderCmdRing::kWireLightUpdate, 0u, handle64_index(h), 5.0f, 2.0f};
    EXPECT(r->validate_render_batch(bytes(&light), 1, kGrantAll) == nullptr);
    light.target_or_a0 = LightSlotPool::kCap - 1u;
    EXPECT(same(r->validate_render_batch(bytes(&light), 1, kGrantAll), "stale_handle"));
    light.target_or_a0 = LightSlotPool::kCap;
    EXPECT(same(r->validate_render_batch(bytes(&light), 1, kGrantAll), "invalid_arg"));

    MapPinCmd32 pin[2]{};
    EXPECT(LivingWorldBatchHost::map_pins_error(bytes(pin), 2) == nullptr);
    pin[1].flags = 1u;
    EXPECT(same(LivingWorldBatchHost::map_pins_error(bytes(pin), 2), "invalid_arg"));
    pin[1].flags = 0u;
    pin[1].pz = kNaN;
    EXPECT(same(LivingWorldBatchHost::map_pins_error(bytes(pin), 2), "invalid_arg"));

    EXPECT(LivingWorldBatchHost::living_dispatch_ok(12u, 64u, 2));
    EXPECT(!LivingWorldBatchHost::living_dispatch_ok(11u, 64u, 2) && !LivingWorldBatchHost::living_dispatch_ok(12u, 63u, 2));
    EXPECT(!LivingWorldBatchHost::living_dispatch_ok(12u, 64u, 0) && !LivingWorldBatchHost::living_dispatch_ok(12u, 64u, INT32_MAX));
    EXPECT(!LivingWorldBatchHost::living_dispatch_ok(12u, 64u, 1.25) && !LivingWorldBatchHost::living_dispatch_ok(12u, 64u, kNaN));

    // An independent scalar writer checks identity, signed thresholds, empty lanes,
    // word boundaries, untouched suffixes and rejection before the very last row.
    auto world = std::make_unique<LivingWorldBatchHost>();
    world->init_scene();
    const uint64_t kernel = pack_kernel_handle64(false, LivingWorldBatchHost::kDistrictSchema, 7u);
    uint8_t uniforms[12]{};
    std::array<uint8_t, 257 * sizeof(LivingCmd32)> received{}, expected{};
    for (const int32_t price : {INT32_MIN, -1, 0, 1, INT32_MAX})
    {
        std::memcpy(uniforms + 4u, &price, sizeof(price));
        for (uint32_t round = 0; round < 32; ++round)
        {
            uint32_t n = 0;
            received.fill(0xCF);
            expected.fill(0xCF);
            for (uint32_t i = 0; i < 256; ++i)
            {
                auto& row = world->citizens[i];
                const bool live = round == 0 || ((i + round) % 7 != 0);
                const uint32_t hunger = round == 0 ? 255u : 199u + ((i ^ round) & 3u);
                const int32_t wealth = (round == 0 || (i + round) % 3 == 0) ? price : (i % 2 ? INT32_MIN : INT32_MAX);
                row.citizen = live ? pack_handle64(i, 1u, KIND_CITIZEN) : 0u;
                row.needs_wealth_u64 = uint64_t(uint32_t(wealth)) << 32 | hunger;
                if (live && hunger > 200 && wealth >= price)
                {
                    const LivingCmd32 cmd{1, 0, 0, row.citizen, 0, -48, price};
                    std::memcpy(expected.data() + size_t(n++) * sizeof(cmd), &cmd, sizeof(cmd));
                }
            }
            const auto before = world->full_state_digest();
            const auto over = world->district_commands(kernel, uniforms, 12, received.data(), received.size(), n - 1);
            EXPECT(n > 1 && over.rows == 0 && same(over.error, "batch_overflow"));
            for (auto b : received) EXPECT(b == 0xCF);
            const auto ok = world->district_commands(kernel, uniforms, 12, received.data(), received.size(), n);
            EXPECT(ok.rows == n && !ok.error && received == expected && world->full_state_digest() == before);
            EXPECT(world->living_cmds_error(received.data(), n, LivingWorldBatchHost::kOpsSocial) == nullptr);
        }
    }
    // A target can leave between preview and submission. Even the last disappearance
    // must reject all 256 proposals before the first hunger byte changes.
    world->init_scene();
    for (auto& c : world->citizens) c.needs_wealth_u64 |= 255u;
    int32_t zero = 0;
    std::memcpy(uniforms + 4u, &zero, sizeof(zero));
    EXPECT(world->district_commands(kernel, uniforms, 12, received.data(), received.size(), 256).rows == 256);
    for (uint64_t replacement : {uint64_t(0), pack_handle64(255, 2, KIND_CITIZEN)})
    {
        world->citizens[255].citizen = replacement;
        const auto before = world->full_state_digest();
        EXPECT(same(world->living_cmds_error(received.data(), 256, LivingWorldBatchHost::kOpsSocial), "invalid_arg"));
        EXPECT(world->drain_living_cmds_bytes(received.data(), 256, LivingWorldBatchHost::kOpsSocial) == 0);
        EXPECT(world->full_state_digest() == before);
    }
    received.fill(0xCF);
    EXPECT(same(world->district_commands(kernel, uniforms, 12, received.data(), received.size(), 256).error, "invalid_arg"));
    EXPECT(same(world->district_commands(kernel, received.data() + 16, 12, received.data(), 32, 1).error, "invalid_arg"));
    for (auto b : received) EXPECT(b == 0xCF);
}

void pillar5_record_limits()
{
    auto p = std::make_unique<Pillar5BatchHost>();
    p->init_scene();
    const uint64_t d0 = p->state_digest();
    // `drain` runs a batch of a good record and a changed copy of it.
    const auto refused = [&](auto good, auto change, auto drain) {
        decltype(good) c[2] = {good, good};
        change(c[1]);
        return same(drain(bytes(c)), "invalid_arg") && p->state_digest() == d0;
    };
    const auto spring = [&](const uint8_t* b) { return p->drain_ui_spring_batch_bytes(b, 2); };
    UiSpringCmd32 sp{};
    sp.widget_id = 127u;
    sp.prop_id = 6u;
    sp.target = 1.0f;
    sp.stiffness = 120.0f;
    sp.damping = 14.0f;
    sp.mass = 1.0f;
    EXPECT(refused(sp, [](UiSpringCmd32& c) { c.widget_id = 128u; }, spring));
    EXPECT(refused(sp, [](UiSpringCmd32& c) { c.widget_id = UINT32_MAX; }, spring));
    EXPECT(refused(sp, [](UiSpringCmd32& c) { c.prop_id = 7u; }, spring));
    EXPECT(refused(sp, [](UiSpringCmd32& c) { c.flags = 4u; }, spring));
    UiPatchCmd32 patch{};
    patch.widget_id = 127u;
    patch.op = UI_OP_COLOR;
    patch.val1_u32 = 5u;
    const auto patches = [&](const uint8_t* b) { return p->drain_ui_patch_batch_bytes(b, 2); };
    EXPECT(refused(patch, [](UiPatchCmd32& c) { c.widget_id = 128u; }, patches));
    EXPECT(refused(patch, [](UiPatchCmd32& c) { c.widget_id = UINT32_MAX; }, patches));
    for (const uint32_t bits : {0x7F800000u, 0xFF800000u, 0x7FC00000u})
        for (const uint16_t op : {uint16_t(UI_OP_OPACITY), uint16_t(UI_OP_SCALE), uint16_t(UI_OP_ROT)})
            EXPECT(refused(patch, [&](UiPatchCmd32& c) { c.op = op; c.val0_bits = bits; }, patches));
    EXPECT(refused(patch, [](UiPatchCmd32& c) { c.flags = 1u; }, patches) && refused(patch, [](UiPatchCmd32& c) { c.flags = 0x8000u; }, patches));
    AudioCmd32 audio{};
    audio.op = AUD_OP_POS_VEL;
    audio.param_f32 = 0.5f;
    const auto sounds = [&](const uint8_t* b) { return p->drain_audio_batch_bytes(b, 2); };
    EXPECT(refused(audio, [](AudioCmd32& c) { c.flags = 1u; }, sounds) && refused(audio, [](AudioCmd32& c) { c.flags = 0x8000u; }, sounds));
    AudioRtpcCmd16 rt{};
    rt.rtpc_id = 63u;
    rt.value_f32 = 0.25f;
    const auto rtpc = [&](const uint8_t* b) { return p->drain_rtpc_batch_bytes(b, 2); };
    EXPECT(refused(rt, [](AudioRtpcCmd16& c) { c.rtpc_id = 64u; }, rtpc));
    A11yNodeCmd32 n{};
    n.node_id = 127u;
    n.parent_id = 127u;
    n.role_u16 = 12u;
    n.state_flags = 0x3Fu;
    const auto nodes = [&](const uint8_t* b) { return p->drain_a11y_nodes_batch_bytes(b, 2); };
    EXPECT(refused(n, [](A11yNodeCmd32& c) { c.node_id = 128u; }, nodes));
    EXPECT(refused(n, [](A11yNodeCmd32& c) { c.parent_id = 128u; }, nodes));
    EXPECT(refused(n, [](A11yNodeCmd32& c) { c.role_u16 = 13u; }, nodes));
    EXPECT(refused(n, [](A11yNodeCmd32& c) { c.state_flags = 0x40u; }, nodes));
    SdhCueCmd32 cue{};
    cue.priority = 3u;
    const auto sdh = [&](const uint8_t* b) { return p->drain_sdh_batch_bytes(b, 2); };
    EXPECT(refused(cue, [](SdhCueCmd32& c) { c.priority = 4u; }, sdh));
    // Finite records can take a spring out of the f32 range, in one step or after many. The state stays finite.
    UiSpringCmd32 stiff = sp;
    stiff.stiffness = stiff.target = 1e30f;
    EXPECT(p->drain_ui_spring_batch_bytes(bytes(&stiff), 1) == nullptr && p->ui[127].pos == 1e30f && p->ui[127].vel == 0.0f);
    stiff.widget_id = 126u;
    stiff.stiffness = 1e6f;
    stiff.target = 1.0f;
    for (int i = 0; i < 200; ++i)
        EXPECT(p->drain_ui_spring_batch_bytes(bytes(&stiff), 1) == nullptr && std::isfinite(p->ui[126].pos) && std::isfinite(p->ui[126].vel));
    // The last id of each table is a row of its own.
    EXPECT(p->drain_a11y_nodes_batch_bytes(bytes(&n), 1) == nullptr);
    EXPECT(p->a11y[127].role_u16 == 12u && p->a11y[63].role_u16 == 63u % 13u && p->state_digest() != d0);
    EXPECT(p->drain_ui_spring_batch_bytes(bytes(&sp), 1) == nullptr && p->drain_ui_patch_batch_bytes(bytes(&patch), 1) == nullptr);
    EXPECT(p->drain_sdh_batch_bytes(bytes(&cue), 1) == nullptr);
    EXPECT(p->ui[127].rgba32 == 5u && p->drain_rtpc_batch_bytes(bytes(&rt), 1) == nullptr && p->rtpcs[63] == 0.25f);
}

void audio_targets()
{
    auto p = std::make_unique<Pillar5BatchHost>();
    p->init_scene();
    const uint64_t start = p->state_digest();
    uint64_t first = p->mint_voice(), h = first;
    EXPECT(p->state_digest() != start); // the count decides which handles are live
    EXPECT(first == pack_handle64(0u, 1u, KIND_AUDIO));
    AudioCmd32 c{};
    c.op = AUD_OP_POST;
    c.param_f32 = 0.5f;
    const auto send = [&](uint16_t op, uint64_t target) {
        c.op = op;
        c.handle_or_ent_h64 = target;
        return p->drain_audio_batch_bytes(bytes(&c), 1);
    };
    EXPECT(send(AUD_OP_POST, first) == nullptr && send(AUD_OP_POST, 0u) == nullptr);
    EXPECT(send(AUD_OP_POST, pack_handle64(1000u, 3u, KIND_ACTOR)) == nullptr); // an entity that makes a sound
    const uint64_t d0 = p->state_digest();
    for (uint64_t bad : {pack_handle64(64u, 1u, KIND_AUDIO), pack_handle64(0u, 2u, KIND_AUDIO), uint64_t(5u),
                         pack_handle64(0u, 1u, KIND_DYNAMIC_MESH), pack_handle64(5u, 0u, KIND_ACTOR)})
        EXPECT(same(send(AUD_OP_POST, bad), "invalid_arg") && p->state_digest() == d0);
    for (uint32_t i = 0; i < Pillar5BatchHost::kNumAudio; ++i) // the slot of the first voice is used again
        h = p->mint_voice();
    EXPECT(handle64_index(h) == 0u && h != first && p->voice_live(h) && !p->voice_live(first));
    const uint64_t d1 = p->state_digest();
    EXPECT(same(send(AUD_OP_POST, first), "invalid_arg"));
    EXPECT(send(AUD_OP_STOP, first) == nullptr && p->state_digest() == d1); // a voice that is gone stays stopped
    EXPECT(send(AUD_OP_STOP, h) == nullptr && p->voices[0].active == 0u);
}

void procgen_record_limits()
{
    auto p = std::make_unique<ProcGenBatchHost>();
    p->init_scene();
    p->active_tier = 3u;
    uint64_t m = 0, t = 0;
    EXPECT(p->create_dynamic_mesh(4u, 6u, m) == nullptr && p->create_dynamic_texture(4u, 4u, 1u, t) == nullptr);
    const uint64_t d0 = p->state_digest();
    CoreVertexMl16 v[4]{};
    v[0].pos[0] = 7u;
    const float lo[3] = {0, 0, 0}, hi[3] = {1, 1, 1};
    for (uint32_t last : {3u, 4u, 0xFFFFu, 0x10000u, UINT32_MAX})
    {
        const uint16_t narrow[3] = {0u, 1u, uint16_t(last)};
        const uint32_t wide[3] = {0u, 1u, last};
        DynMeshUploadCmd32 mc{};
        mc.mesh_h64 = m;
        mc.vtx_count = 4u;
        mc.idx_count = 3u;
        for (uint16_t width : {uint16_t(0u), uint16_t(1u)})
        {
            if (width == 0u && last > 0xFFFFu)
                continue;
            mc.flags = width;
            const char* err = p->submit_dynamic_uploads_batch_bytes(bytes(&mc), sizeof(mc), bytes(v), sizeof(v),
                width ? bytes(wide) : bytes(narrow), width ? sizeof(wide) : sizeof(narrow), 1u);
            EXPECT(last < 4u ? err == nullptr : same(err, "invalid_arg"));
        }
        if (last <= 0xFFFFu)
        {
            const char* err = p->upload_dynamic_mesh_bytes(m, bytes(v), sizeof(v), 4u, bytes(narrow), sizeof(narrow), 3u, lo, hi);
            EXPECT(last < 4u ? err == nullptr : same(err, "invalid_arg"));
        }
    }
    EXPECT(p->state_digest() != d0);
    DynMeshUploadCmd32 mc{};
    mc.mesh_h64 = m;
    mc.vtx_count = 4u;
    mc.flags = 0x10u;
    EXPECT(same(p->submit_dynamic_uploads_batch_bytes(bytes(&mc), sizeof(mc), bytes(v), sizeof(v), bytes(v), 6, 1u), "invalid_arg"));
    const uint32_t px[1] = {9u};
    DynTexUploadCmd32 tc{};
    tc.tex_h64 = t;
    tc.w = tc.h = 1u;
    tc.format_u16 = 1u;
    for (int bad = 0; bad < 3; ++bad)
    {
        DynTexUploadCmd32 c[2] = {tc, tc};
        c[1].mip_level = bad == 0 ? 1u : 0u;
        c[1].flags = bad == 1 ? 4u : bad == 2 ? 0x4000u : 0u;
        EXPECT(same(p->submit_texture_uploads_batch_bytes(bytes(c), sizeof(c), bytes(px), sizeof(px), 2u), "invalid_arg"));
    }
    EXPECT(p->submit_texture_uploads_batch_bytes(bytes(&tc), sizeof(tc), bytes(px), sizeof(px), 1u) == nullptr);

    const char key[] = "proc:erosion_normal_dt";
    const uint8_t params[272]{};
    CustomDispatchCmd32 cmd{};
    cmd.param_bytes = 16u;
    const auto compute = [&](uint32_t x, uint32_t y, uint32_t z, size_t bind_len, size_t param_len) {
        return p->dispatch_compute_bytes(key, sizeof(key) - 1u, x, y, z, bytes(&cmd), bind_len, params, param_len);
    };
    const auto pass = [&](size_t bind_len, size_t param_len) {
        return p->submit_custom_pass_bytes(key, sizeof(key) - 1u, m, bytes(&cmd), bind_len, params, param_len);
    };
    EXPECT(compute(1u, 1u, 1u, 32u, 16u) == nullptr && compute(65535u, 1u, 1u, 32u, 16u) == nullptr);
    const uint32_t groups[][3] = {{65536u, 1u, 1u}, {4194304u, 2097152u, 2097152u}, {0x10000u, 0x10000u, 0x10000u},
                                  {0u, 1u, 1u}, {256u, 257u, 1u}, {UINT32_MAX, UINT32_MAX, UINT32_MAX}};
    for (const auto& g : groups)
        EXPECT(same(compute(g[0], g[1], g[2], 32u, 16u), "invalid_arg"));
    for (size_t len : {size_t(0), size_t(31)})
        EXPECT(same(compute(1u, 1u, 1u, len, 16u), "invalid_arg") && same(pass(len, 16u), "invalid_arg"));
    EXPECT(same(compute(1u, 1u, 1u, 32u, 15u), "invalid_arg") && same(compute(1u, 1u, 1u, 32u, 272u), "invalid_arg"));
    EXPECT(same(pass(32u, 16u), "invalid_arg")); // a compute record
    cmd.pass_kind = 1u;
    EXPECT(same(compute(1u, 1u, 1u, 32u, 16u), "invalid_arg") && pass(32u, 16u) == nullptr && same(pass(32u, 17u), "invalid_arg"));
    cmd.pass_kind = 3u;
    EXPECT(same(pass(32u, 16u), "invalid_arg"));
    cmd.pass_kind = 1u;
    cmd.param_bytes = 257u;
    EXPECT(same(pass(32u, 257u), "invalid_arg"));

    // A field that repeats an argument is 0 or the value of the argument, and flag bits 2..13 are not defined.
    uint64_t m1 = 0;
    EXPECT(p->create_dynamic_mesh(4u, 6u, m1) == nullptr);
    m = m1;
    const uint32_t slot = handle64_index(m);
    EXPECT(slot != 0u);
    const uint64_t kernel = pack_handle64(5u, 1u, KIND_COMPUTE_KERNEL), surface = pack_handle64(5u, 1u, KIND_CUSTOM_PASS);
    const auto record = [&](bool is_pass, uint64_t target, uint32_t x, uint32_t y, uint32_t z, uint16_t flags) {
        cmd = CustomDispatchCmd32{};
        cmd.target_h64 = target;
        cmd.groups_x_or_mesh_slot = x;
        cmd.groups_y = y;
        cmd.groups_z = z;
        cmd.pass_kind = is_pass ? 1u : 0u;
        cmd.flags = flags;
        cmd.param_bytes = 16u;
        return is_pass ? pass(32u, 16u) : compute(2u, 3u, 4u, 32u, 16u);
    };
    EXPECT(record(false, 0u, 0u, 0u, 0u, 3u) == nullptr && record(false, kernel, 2u, 3u, 4u, 0u) == nullptr);
    EXPECT(record(true, 0u, 0u, 0u, 0u, 3u) == nullptr && record(true, surface, slot, 0u, 0u, 0u) == nullptr);
    const uint64_t d2 = p->state_digest();
    EXPECT(same(record(false, 0u, 3u, 3u, 4u, 0u), "invalid_arg") && same(record(false, 0u, 2u, 4u, 4u, 0u), "invalid_arg") &&
           same(record(false, 0u, 2u, 3u, 5u, 0u), "invalid_arg") && same(record(false, surface, 0u, 0u, 0u, 0u), "invalid_arg") &&
           same(record(false, pack_handle64(5u, 0u, KIND_COMPUTE_KERNEL), 0u, 0u, 0u, 0u), "invalid_arg"));
    EXPECT(same(record(true, 0u, slot + 1u, 0u, 0u, 0u), "invalid_arg") && same(record(true, 0u, slot, 1u, 0u, 0u), "invalid_arg") &&
           same(record(true, 0u, slot, 0u, 1u, 0u), "invalid_arg") && same(record(true, kernel, 0u, 0u, 0u, 0u), "invalid_arg"));
    for (uint32_t bit = 2u; bit < 16u; ++bit)
    {
        const char* code = bit < 14u ? "invalid_arg" : "so6_denied";
        EXPECT(same(record(false, 0u, 0u, 0u, 0u, uint16_t(1u << bit)), code) && same(record(true, 0u, 0u, 0u, 0u, uint16_t(1u << bit)), code));
    }
    (void)record(true, 0u, 0u, 0u, 0u, 0u);
    cmd.bind_crc32 = 1u;
    EXPECT(same(pass(32u, 16u), "invalid_arg"));
    cmd.pass_kind = 0u;
    EXPECT(same(compute(2u, 3u, 4u, 32u, 16u), "invalid_arg"));
    EXPECT(p->state_digest() == d2);
}

void swarm_and_anim_records()
{
    auto p = std::make_unique<Pillar02BatchHost>();
    p->init_scene();
    SwarmCmd32 s[2]{};
    s[0].swarm_h64 = s[1].swarm_h64 = pack_handle64(0u, p->swarm_gen[0], KIND_SWARM);
    s[0].cmd_kind = s[1].cmd_kind = 5u;
    EXPECT(p->submit_swarm_cmds_batch_bytes(bytes(s), sizeof(s), 2) == nullptr);
    const uint64_t d0 = p->state_digest();
    s[0].cmd_kind = 1u;
    for (uint16_t kind : {uint16_t(6u), uint16_t(0xFFFFu)})
    {
        s[1].cmd_kind = kind;
        EXPECT(same(p->submit_swarm_cmds_batch_bytes(bytes(s), sizeof(s), 2), "invalid_arg") && p->state_digest() == d0);
    }
    for (float x : {3e38f, -3e38f, 3e38f}) // each leg is longer than the f32 range
    {
        s[0].dest_xyz[0] = x;
        EXPECT(p->submit_swarm_cmds_batch_bytes(bytes(s), sizeof(s[0]), 1) == nullptr && std::isfinite(p->swarms[0].centroid_xyz[0]));
    }
    AnimCmd32 a[2]{};
    a[0].op = a[1].op = ANIM_OP_SET_IK_TARGET;
    for (uint8_t kind : {KIND_ENTITY, KIND_ACTOR, KIND_CITIZEN})
    {
        a[0].target_h64 = a[1].target_h64 = pack_handle64(5u, 1u, kind);
        EXPECT(p->submit_anim_batch_bytes(bytes(a), sizeof(a), 2) == nullptr);
    }
    const uint64_t d1 = p->state_digest();
    a[0].op = ANIM_OP_SET_LAYER_WEIGHT;
    for (uint32_t op = 0; op <= 0xFFFFu; ++op)
    {
        a[1].op = uint16_t(op);
        EXPECT((p->anim_cmd_error(a[1]) == nullptr) == (op >= 1u && op <= 4u));
    }
    a[1].op = 5u;
    EXPECT(same(p->submit_anim_batch_bytes(bytes(a), sizeof(a), 2), "invalid_arg") && p->state_digest() == d1);
    a[1].op = ANIM_OP_SET_RIG_PARAM;
    for (uint32_t bit = 16u; bit < 32u; ++bit)
    {
        a[1].flags_blend_ticks = (1u << bit) | 4u;
        EXPECT(same(p->submit_anim_batch_bytes(bytes(a), sizeof(a), 2), bit == 30u ? "so6_denied" : "invalid_arg") && p->state_digest() == d1);
    }
    a[1].flags_blend_ticks = 4u;
    EXPECT(p->anim_cmd_error(a[1]) == nullptr);
    for (uint64_t bad : {uint64_t(0), pack_handle64(5u, 0u, KIND_ACTOR), pack_handle64(5u, 1u, KIND_SWARM)})
    {
        a[1].target_h64 = bad;
        EXPECT(same(p->submit_anim_batch_bytes(bytes(a), sizeof(a), 2), "invalid_arg") && p->state_digest() == d1);
    }
}

struct Check
{
    const char* name;
    void (*run)();
};
const Check kChecks[] = {
    {"fp_guard", fp_guard},
    {"material_params", material_params},
    {"render_batch_validation", render_batch_validation},
    {"light_slots", light_slots},
    {"hero_rig_cap", hero_rig_cap},
    {"phys_handles", phys_handles},
    {"phys_all_or_nothing", phys_all_or_nothing},
    {"phys_exported_ops", phys_exported_ops},
    {"phys_kinematic_refit", phys_kinematic_refit},
    {"wheel_contacts", wheel_contacts},
    {"living_ops_by_domain", living_ops_by_domain},
    {"market_price", market_price},
    {"living_reads_by_id", living_reads_by_id},
    {"ui_ops", ui_ops},
    {"audio_ops", audio_ops},
    {"loc_text_ranges", loc_text_ranges},
    {"noise_buffers_are_whole", noise_buffers_are_whole},
    {"seeker_lanes", seeker_lanes},
    {"dynamic_mesh_generations", dynamic_mesh_generations},
    {"upload_records", upload_records},
    {"texture_overrides", texture_overrides},
    {"vertex_positions_are_unorm16", vertex_positions_are_unorm16},
    {"wfc_sessions", wfc_sessions},
    {"noise_extreme_coordinates", noise_extreme_coordinates},
    {"cinema_tracks", cinema_tracks},
    {"spell_impulses_expire", spell_impulses_expire},
    {"sdf_carve_rows", sdf_carve_rows},
    {"nav_point_count", nav_point_count},
    {"digests_cover_state", digests_cover_state},
    {"living_subjects", living_subjects},
    {"living_delta_sums", living_delta_sums},
    {"batch_caps", batch_caps},
    {"trade_orders", trade_orders},
    {"readers_need_two_buffers", readers_need_two_buffers},
    {"swarm_handles_are_read_once", swarm_handles_are_read_once},
    {"field_sample_masks", field_sample_masks},
    {"light_and_pin_records", light_and_pin_records},
    {"pillar5_record_limits", pillar5_record_limits},
    {"audio_targets", audio_targets},
    {"procgen_record_limits", procgen_record_limits},
    {"swarm_and_anim_records", swarm_and_anim_records},
};
} // namespace

int main()
{
    int failed = 0;
    for (const Check& c : kChecks)
    {
        g_fail_line = 0;
        c.run();
        if (g_fail_line)
        {
            ++failed;
            std::printf("FAIL %s line %d: %s\n", c.name, g_fail_line, g_fail_text);
        }
        else
            std::printf("ok %s\n", c.name);
    }
    return failed ? 1 : 0;
}
