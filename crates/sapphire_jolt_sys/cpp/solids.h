// Solids: numbered bodies that fall, are moved by the caller and stand on static shapes, each with groups, in a world of
// their own. Part of the C ABI (bridge.h), with the same rules. src/solids.rs declares the same types and functions in
// Rust.
//
// sj_solids_create makes the room for every solid a world will hold. After it nothing here touches the heap but
// sj_solids_static, if it lets go of the last hold on a shape.
//
// What a step gives depends on the solids and statics in the world, their numbers, and the steps they've been through
// together: contacts carry what held them into the next step, and a solid that has been still for a while sleeps. It
// doesn't depend on what else was in the world before, or on the order the solids went in, unless a step overflows: which
// contacts it drops then does. A solid put in, or a static changed, begins without the contacts of what had its number,
// and changes no other's.
#pragma once

#include "bridge.h"

#ifdef __cplusplus
extern "C" {
#endif

// A solid's alone, along y. Its size is half its height, its radius and 0. A kinematic one pushes level. What's under it goes
// aside, and so does what's against something that it doesn't push itself.
enum { SJ_CYLINDER = 5 };
// A solid of several parts, whose size is 0: sj_solids_put_parts has them.
enum { SJ_PARTS = 6 };

typedef struct SjSolid
{
    SjPose pose;     // as sj_solids_drive takes it
    float size[3];   // as SjBodyDesc::size, and none over SJ_MAX_SOLID_SIZE
    uint32_t shape;  // SJ_BOX... or SJ_CYLINDER
    uint32_t motion; // SJ_DYNAMIC or SJ_KINEMATIC
    // Two solids meet if each has a membership in the other's filter. A static has every group in its filter.
    uint32_t memberships;
    uint32_t filter;
    float mass; // kg, 0.1 to 1,000,000, spread evenly through the shape. 0 for a kinematic one
    // 0 to 100. Of two that touch it's the geometric mean, and a static's is SJ_STATIC_FRICTION.
    float friction;
    float restitution; // 0 to 1. Of two that touch it's the larger, and a static's is 0
    // The share of its speed a dynamic one loses in a second, as the solver takes it: v -= v * damping * seconds. 0 to 100.
    float linear_damping;
    float angular_damping;
} SjSolid;

// The most parts of a solid.
#define SJ_MAX_SOLID_PARTS 8

// One of a solid's parts. They hold together and never meet each other.
typedef struct SjSolidPart
{
    float position[3]; // m, of its middle, in the solid's own space
    float rotation[4]; // as SjPose::rotation, its squared length within 1e-3 of 1
    float size[3];     // as SjSolid::size
    uint32_t shape;    // SJ_BOX, SJ_SPHERE or SJ_CAPSULE
    // How much of the solid's mass it has, against the others' shares: 0 to 1,000,000. 0 for every part, and each has as much
    // as it has volume, so what two of them share counts twice. It's 0 for all of them or for none.
    float share;
} SjSolidPart;

#define SJ_STATIC_FRICTION 0.5f
// m. Past it, or with less mass, a small body that lands on a large one can leave Jolt with a place that isn't a number.
#define SJ_MAX_SOLID_SIZE 100.0f

// How a dynamic solid stands and moves.
typedef struct SjMoved
{
    SjPose pose;
    SjVelocity velocity;
    uint32_t number;
    uint32_t awake; // 1, or 0 for one that has gone to sleep
} SjMoved;

// The solids a world will hold, and how its bodies are numbered: those that fall from 0, the statics from first_static,
// and then the solids that are only ever driven. What a step gives depends on the numbers, and so on `falling` only if
// first_static does, and not on `driven` or `wholes`.
typedef struct SjRoom
{
    uint32_t falling;      // at least 1. A kinematic one may be among them
    uint32_t first_static; // at least `falling`. What's between them costs room and is no body's number
    uint32_t driven;       // kinematic ones
    uint32_t wholes;       // at most `falling`: how many of those that fall may be of several parts at once
} SjRoom;

// Makes that room in a world with no bodies, and puts in the statics, in their order. A world whose max_bodies is less than
// first_static, the statics and the driven together is SJ_WORLD_FULL. No other body goes in after it.
SjStatus sj_solids_create(uint64_t world, const SjRoom *room, const SjEntry *statics, uint32_t static_count) noexcept;
// Puts another static in the place of one, by its place among them, and wakes what's near either.
SjStatus sj_solids_static(uint64_t world, uint32_t number, const SjEntry *entry) noexcept;

// SJ_OK if sj_solids_put takes this solid, given room for it, and otherwise what it would say. Needs no world.
SjStatus sj_solid_check(const SjSolid *solid) noexcept;
// Puts a solid in, awake if it's dynamic and still if it isn't. SJ_TAKEN if there's one of that number, and SJ_BAD_BODY if
// there's no room of that number, or it's for a driven one and this is dynamic.
// A dynamic one too small for Jolt to turn is SJ_INVALID_VALUE, as in sj_body_add.
SjStatus sj_solids_put(uint64_t world, uint32_t number, const SjSolid *solid) noexcept;
// SJ_OK if sj_solids_put_parts takes this solid and these parts of it, given room for them, and otherwise what it would say.
// Needs no world. `middle` is given the middle of its mass, in its own space.
SjStatus sj_solid_check_parts(const SjSolid *solid, const SjSolidPart *parts, uint32_t count, float *middle) noexcept;
// Puts in a dynamic solid of 2 to SJ_MAX_SOLID_PARTS parts, as sj_solids_put does one of a single shape. None of them reaches
// further than SJ_MAX_SOLID_SIZE from the solid's place along any of its axes. Its own shape is SJ_PARTS. Where it is, here
// and in all that follows, is where its own space begins, wherever in it its mass lies. Its velocity is that of the middle of
// its mass, as it is for a solid of one shape. A kinematic cylinder pushes it wherever it touches it, not level or aside.
// SJ_WORLD_FULL if as many as the room's `wholes` are in.
SjStatus sj_solids_put_parts(uint64_t world, uint32_t number, const SjSolid *solid, const SjSolidPart *parts, uint32_t count) noexcept;
// Takes one out, and wakes what's near it. SJ_BAD_BODY if there's none.
SjStatus sj_solids_take(uint64_t world, uint32_t number) noexcept;
// Changes what a solid is in and what it meets, and wakes what's near it.
SjStatus sj_solids_groups(uint64_t world, uint32_t number, uint32_t memberships, uint32_t filter) noexcept;
// Changes a dynamic solid's velocity as a blow at `point` does, and wakes it. In N s, and in the world.
SjStatus sj_solids_push(uint64_t world, uint32_t number, const float *impulse, const double *point) noexcept;
// Puts a kinematic solid at a pose, to move on from there at a velocity until it's driven again. One that's driven to
// where it already is at no velocity is at rest: what lies on it may sleep. The pose's squared length may be off by 1e-3.
SjStatus sj_solids_drive(uint64_t world, uint32_t number, const SjPose *pose, const SjVelocity *velocity) noexcept;
// Every dynamic solid that's awake, or has been since this was last called, in the order of their numbers. `capacity` must be as
// many as the world has room for, whatever comes.
SjStatus sj_solids_moved(uint64_t world, SjMoved *out, uint32_t capacity, uint32_t *out_count) noexcept;

#ifdef __cplusplus
}
#endif
