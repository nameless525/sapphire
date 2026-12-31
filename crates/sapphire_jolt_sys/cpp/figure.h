// A figure: up to 160 bodies held together by joints, in a world of its own. That's a ragdoll, or several people who
// touch. Part of the C ABI (bridge.h), with the same rules. src/figure.rs declares the same types and functions in Rust.
//
// A world made by sj_world_create holds one figure and the ground it falls on, and room for both is made once: after
// sj_figure_create nothing here touches the heap. Its parts and joints have places, some of which may stand empty, and
// everything tells a part or a joint by its place. Positions are floats, so keep the figure within some metres of the
// world's origin.
#pragma once

#include "bridge.h"

#ifdef __cplusplus
extern "C" {
#endif

#define SJ_MAX_PARTS 160u
#define SJ_MAX_JOINTS 160u
#define SJ_PART_WORDS 5u // SJ_MAX_PARTS bits
#define SJ_NONE 0xffffffffu // the shape of no part and the kind of no joint: an empty place, whose rest isn't read
#define SJ_MAX_PIECES 128u

#define SJ_LIMB 5u // the shape of a part that an SjLimb has

// One rigid body, its centre of mass at its shape's middle, or anywhere in a limb.
typedef struct SjPart
{
    // As SjBodyDesc::size, each from 0.1 mm to 100 m, but a capsule's half height may be less, to 0. A limb's are 0.
    float size[3];
    uint32_t shape;   // SJ_BOX..., SJ_LIMB or SJ_NONE
    float mass;       // kg, above 0
    float inertia[3]; // kg m² about the part's own axes, each above 0 and together over 1e-6
} SjPart;

// One capsule or two, each the hull of two balls: x, y, z in the part's own space, up to 100 m off, and the radius, from
// 0.1 mm to 100 m. One whose one ball holds the other is that ball.
typedef struct SjLimb
{
    uint32_t count; // 1 or 2
    float balls[2][2][4]; // with 1 the second's are all 0
} SjLimb;

enum { SJ_BALL = 0, SJ_HINGE = 1, SJ_LOOSE_HINGE = 2 };

// Holds two parts together at a point. Anchors, axes and references are in each part's own space. An axis and its
// reference are unit vectors at right angles.
typedef struct SjJoint
{
    uint32_t parent;
    uint32_t child;
    uint32_t kind; // SJ_BALL..., or SJ_NONE
    float anchor[2][3]; // the parent's, then the child's
    float axis[2][3];
    float reference[2][3];
    // Radians, within ±π.
    //   ball:        the child turns about its axis and then swings. The swing's rotation vector has a part about the
    //                reference and one about axis × reference: the least and greatest of the first, then of the second,
    //                each pair either side of 0, then the least and greatest turn about the axis. Between two axes a
    //                swing stops at the ellipse through their bounds. A bound under 0.01 is taken for that much
    //   hinge:       the least and greatest turn about the axis, and 0s
    //   loose hinge: those of the hinge, then how far the child's reference may stray toward the axis, either way, above
    //                0 and under a quarter turn, then the child's least and greatest turn about its own reference. The
    //                child turns about its reference first, strays next and turns about the parent's axis last
    float limit[6];
} SjJoint;

// What a figure is given room for: places for its parts, 1 to SJ_MAX_PARTS, and for its joints, at most SJ_MAX_JOINTS.
typedef struct SjFigureRoom
{
    uint32_t parts;
    uint32_t joints;
    uint32_t limbs; // how many of the parts' places, from the first on, may have a limb: at most `parts`
} SjFigureRoom;

typedef struct SjFigure
{
    const SjPart *parts;
    const SjLimb *limbs; // as many as the room has, or as many as there are parts if that's fewer: read where a part is one,
                         // and may be null if none is
    const SjJoint *joints;
    uint32_t part_count;  // places, 1 to its room's
    uint32_t joint_count; // places, at most its room's
    float friction;       // at least 0
    float restitution;    // 0 to 1
    float overlap;        // metres two shapes may stay inside each other, at least 0
    float parting;        // m/s two that are apart until they're clear are moved so, 0 to 10. Above 0, a start is that for all
    float max_speed;      // m/s, above 0 and at most 500
    float max_spin;       // rad/s, above 0 and at most 15π
} SjFigure;

typedef struct SjPartState
{
    float position[3]; // metres, each at most 10,000 either way
    float rotation[4]; // x, y, z, w: a unit quaternion, its squared length within 1e-3 of 1
    float linear[3];   // m/s, taken as the figure's max_speed if it's more
    float angular[3];  // rad/s, and its max_spin
} SjPartState;

enum { SJ_PLANE = 3, SJ_TRIANGLE = 4 };

// A piece of the ground, in the world's space. Its values, by its shape:
//   box:      middle, rotation (x, y, z, w), half extents
//   sphere:   middle, radius
//   capsule:  both ends of its segment, radius
//   plane:    unit normal, offset: solid where normal · p < offset
//   triangle: its corners, counter-clockwise seen from its solid side's outside. A part whose middle is behind it is lifted out
//             in front, if no triangle is nearer, it's over this one and no more than its inner radius and 5 cm behind;
//             deeper, it's let by.
typedef struct SjPiece
{
    uint32_t shape; // SJ_BOX...
    float values[10];
} SjPiece;

// Where a part is at the end of a step, whatever pushes it.
typedef struct SjLed
{
    uint32_t part;
    SjPlace place;
} SjLed;

typedef struct SjFigureStep
{
    float seconds;            // 1e-7 to 0.1
    float gravity[3];         // m/s²
    uint32_t velocity_passes; // 2 to 32
    // 0 to 32, and at least 12 for everybody who hangs together, by joints and touches, while one joint among them stands more
    // than 3° past its limit as the step begins.
    uint32_t position_passes;
    const SjLed *led;         // by rising number of their part. Every other part falls
    uint32_t led_count;
    float reach;              // how close two surfaces are whose touch it foresees, 0.02 to 0.2 m
} SjFigureStep;

// How hard one part was pushed by another of a higher number, or by the ground, over a step. On the other it's the opposite,
// at the same place.
typedef struct SjPush
{
    uint32_t part;
    uint32_t met;  // a part, or SJ_NONE for the ground
    float push[3]; // the sum on `part`, N s, without friction
    float impulse; // the sum of the sizes, N s
    float at[3];   // the middle of it, each point as heavy as its push
} SjPush;

// Is told of each, once for a pair, in no order. It may not call back in.
typedef void (*SjTell)(void *context, const SjPush *push);

typedef struct SjFigureReport
{
    uint32_t touching[SJ_PART_WORDS]; // the parts that touch the ground, a bit each
    uint32_t contacts;      // pairs of surfaces the solver took, the figure's own among them
    uint32_t overflow;      // as SjStepReport::overflow
    uint32_t joint_passes;  // the joints, once for each position pass that one took
    uint32_t waiting;       // pairs that will meet once they're clear of each other, and weren't
    uint64_t temp_peak;     // as SjStepReport's
    uint64_t temp_capacity;
} SjFigureReport;

// Puts a figure in a world that has none and no bodies, with room for as many as `room` has places for parts and one more,
// the ground. No other body goes in after it. States are one for each of the figure's places, and an empty one's isn't read.
// The figure stands as in `rest` until it's started. Two parts never meet if a joint holds them together, or if they
// overlap as they stand in `rest`.
SjStatus sj_figure_create(uint64_t world, const SjFigureRoom *room, const SjFigure *figure, const SjPartState *rest) noexcept;
// Starts it afresh from `states`, and nothing it did before changes what it does next. `figure` has the parts and joints
// it has now, in the same places, though perhaps of other sizes. With a `parting` above 0, two that are deeper in each other
// than `overlap` don't meet until they're not, and are moved apart meanwhile.
SjStatus sj_figure_start(uint64_t world, const SjFigure *figure, const SjPartState *states) noexcept;
// Changes who is in it while the rest goes on. `figure` has as many places as its room has at most. A part with its bit in
// `is_new` is put there as in `states`, as if it had just come. Any other must be the same as before, to the bit, and keeps
// where it is, its contacts and its joints' pulls: `states` isn't read for it. A joint is made anew if it isn't the same as
// before or holds a new part. `rest` says which pairs with a new part overlap, and so never meet.
SjStatus sj_figure_change(uint64_t world, const SjFigure *figure, const SjPartState *rest, const SjPartState *states, const uint32_t is_new[SJ_PART_WORDS]) noexcept;
// Gives a part that's a limb other capsules, from the next step on. It stays where it is, and so do its joints and who it
// doesn't meet. It forgets how it pushed whoever it touches.
SjStatus sj_figure_limb(uint64_t world, uint32_t part, const SjLimb *limb) noexcept;
// Moves every part by `by`. Nothing they know of each other is lost. The ground stays.
SjStatus sj_figure_shift(uint64_t world, const float by[3]) noexcept;
// All the pairs that don't meet from the next step on, besides those that never do: SJ_PART_WORDS words for each of the
// figure's places, with a bit for each part it doesn't meet. A pair counts if either says so. One that may meet again, here
// or because its joint went, does so once it's no deeper in each other than the figure's `overlap`, and until then is moved
// apart at its `parting`. A start empties it, and
// a change takes out every pair with a part that came or went.
SjStatus sj_figure_apart(uint64_t world, const uint32_t *apart) noexcept;
// Holds one of its joints to `joint`, the same two parts by the same kind of limit, from the next step on. The parts stay
// as they are, and so does all the solver has kept for the other joints. A start makes every joint anew.
SjStatus sj_figure_joint(uint64_t world, uint32_t index, const SjJoint *joint) noexcept;
// The ground, in place of what it was. At most SJ_MAX_PIECES. The parts forget how they pushed a piece that isn't the same as
// the one in its place before, and nothing else.
SjStatus sj_figure_ground(uint64_t world, const SjPiece *pieces, uint32_t count) noexcept;
// Moves the figure on. `states` holds each part's velocity to begin with, though a led part's isn't read, and gets how
// each part stands and moves after it. An empty place's stays as it was. SJ_STEP_OVERFLOW as in sj_world_step, with everything written.
// `tell`, if there is one, hears of every push in this step. It hears of none if the step overflowed. Not in them: friction,
// the joints, what puts places right after the speeds, a swept hit in the step it was swept in, and a led part on the ground.
SjStatus sj_figure_step(uint64_t world, const SjFigureStep *step, SjPartState *states, SjTell tell, void *context, SjFigureReport *out) noexcept;

#ifdef __cplusplus
}
#endif
