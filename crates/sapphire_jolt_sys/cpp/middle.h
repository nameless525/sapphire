// Where two shapes touch along a line or over a flat patch, any point of it is as near as another, and which one a search
// ends at turns with the last bit of a rotation. So the middle of it is the point they touch at.
//
// What's nearly as near counts too, by `cFlat`. Without it, a capsule standing at a wall would touch it at its middle, and at
// one of its ends once it leans by the least there is. With it, one that leans touches along `cFlat` over the angle, so the
// point goes smoothly from the middle to the end as it leans further: a core of 1.1 m still touches along all its length at
// 9e-4 rad, and at one degree its point is 3 cm from the end. A millimetre is ten times what a cast's stop is off by, so
// that doesn't move the point, and it's too little to see.
#pragma once

#include "closest.h"
#include "wide.h"

#include <Jolt/Jolt.h>

#include <Jolt/Math/DVec3.h>

#include <algorithm>
#include <cfloat>
#include <cmath>

constexpr double cFlat = 1.0e-3; // metres

// ---- What a round shape's core is measured to
//
// `On` is its point nearest to another. `Cuts` hands over planes, as how far a point is past each to any scale, that part
// space into regions in each of which the way to `On` changes evenly along a line.

struct SegmentTarget
{
    JPH::DVec3 On(JPH::DVec3Arg point) const { return Closest::Nearest(point, a, b); }

    template <class Visit>
    void Cuts(Visit visit) const
    {
        JPH::DVec3 way = b - a;
        visit([&](JPH::DVec3Arg p) { return (p - a).Dot(way); });
        visit([&](JPH::DVec3Arg p) { return (p - b).Dot(way); });
    }

    JPH::DVec3 a, b;
};

struct BoxTarget
{
    JPH::DVec3 On(JPH::DVec3Arg point) const { return JPH::DVec3::sMax(centre - half, JPH::DVec3::sMin(centre + half, point)); }

    template <class Visit>
    void Cuts(Visit visit) const
    {
        for (int axis = 0; axis < 3; ++axis)
            for (double side : { centre[axis] - half[axis], centre[axis] + half[axis] })
                visit([&](JPH::DVec3Arg p) { return p[axis] - side; });
    }

    JPH::DVec3 centre, half;
};

struct TriangleTarget
{
    explicit TriangleTarget(const JPH::DVec3 (&of)[3]) : corners { of[0], of[1], of[2] }, normal((of[1] - of[0]).Cross(of[2] - of[0])) { }

    JPH::DVec3 On(JPH::DVec3Arg point) const
    {
        using namespace JPH;
        double squared = normal.LengthSq();
        bool over = squared > 0.0;
        for (uint i = 0; over && i < 3; ++i)
            over = Edge(i).Cross(point - corners[i]).Dot(normal) >= 0.0;
        if (over)
            return point - (point - corners[0]).Dot(normal) / squared * normal;
        DVec3 nearest = Closest::Nearest(point, corners[0], corners[1]);
        for (uint i = 1; i < 3; ++i)
            if (DVec3 on = Closest::Nearest(point, corners[i], corners[(i + 1) % 3]); (on - point).LengthSq() < (nearest - point).LengthSq())
                nearest = on;
        return nearest;
    }

    template <class Visit>
    void Cuts(Visit visit) const
    {
        for (JPH::uint i = 0; i < 3; ++i)
        {
            JPH::DVec3 edge = Edge(i), out = edge.Cross(normal);
            visit([&](JPH::DVec3Arg p) { return (p - corners[i]).Dot(edge); });
            visit([&](JPH::DVec3Arg p) { return (p - corners[(i + 1) % 3]).Dot(edge); });
            visit([&](JPH::DVec3Arg p) { return (p - corners[i]).Dot(out); });
        }
    }

    JPH::DVec3 Edge(JPH::uint i) const { return corners[(i + 1) % 3] - corners[i]; }

    JPH::DVec3 corners[3], normal;
};

// A point of a segment, and what of the target is as near as any to it.
struct Touching
{
    JPH::DVec3 of, on;
};

// The middle of where the segment `a` to `b`, whose nearest point to `target` is about `nearest`, is as near as there. For
// that the segment is moved until the two touch, and it's all of it that's then within `cFlat` of the target. Whichever of
// two is moved to the other, that's the same stretch, to about `cFlat`: it ends where either of them does, and either side
// of where they cross. By how much further each point's nearest is, it would be another one from each.
template <class Target>
Touching MiddleOfNearest(JPH::DVec3Arg a, JPH::DVec3Arg b, JPH::DVec3Arg nearest, const Target &target)
{
    using namespace JPH;
    DVec3 way = b - a;
    double length_squared = way.LengthSq();
    if (length_squared == 0.0)
        return { a, target.On(a) };
    double least = std::clamp((nearest - a).Dot(way) / length_squared, 0.0, 1.0);
    DVec3 from = a + least * way, moved = target.On(from) - from, start = a + moved, stop = b + moved;
    auto to_target = [&](double t) {
        DVec3 point = start + t * way;
        return target.On(point) - point;
    };
    StaticArray<double, 9> cuts;
    target.Cuts([&](auto past) {
        double here = past(start), there = past(stop), cut = here / (here - there);
        if (cut > 0.0 && cut < 1.0) // false for a plane it runs along
            cuts.push_back(cut);
    });
    // How far it goes toward one end: over whole regions at first, then part of one.
    auto until = [&](double end) {
        double in = least, out = end;
        DVec3 in_off = DVec3::sZero(), out_off = to_target(end);
        if (out_off.LengthSq() <= Square(cFlat))
            return end;
        for (;;)
        {
            double next = end;
            for (double cut : cuts)
                if ((cut - in) * (cut - next) < 0.0)
                    next = cut;
            if (next == end)
                break;
            DVec3 off = to_target(next);
            if (off.LengthSq() > Square(cFlat))
            {
                out = next, out_off = off;
                break;
            }
            in = next, in_off = off;
        }
        // Between those two it changes evenly.
        DVec3 change = out_off - in_off;
        double slope = in_off.Dot(change), left = Square(cFlat) - in_off.LengthSq();
        double under = slope + std::sqrt(max(slope * slope + change.LengthSq() * left, 0.0));
        return in + (under > 0.0 ? min(left / under, 1.0) : 1.0) * (out - in);
    };
    double middle = 0.5 * (until(0.0) + until(1.0));
    return { a + middle * way, target.On(start + middle * way) };
}

// ---- Two flat faces

// Cuts off what's past a plane, by how far past it a point is. What's least past it stays if everything is, so that rounding
// can't leave nothing. A face of four corners cut five times has nine at most.
template <class Past>
void CutOff(Piece &piece, Past past)
{
    Piece from = piece;
    piece.clear();
    for (JPH::uint i = 0; i < from.size(); ++i)
    {
        JPH::DVec3 p = from[i], q = from[(i + 1) % from.size()];
        double here = past(p), there = past(q);
        if (here <= 0.0 && piece.size() < Piece::Capacity)
            piece.push_back(p);
        // Along a line of corners rounding could cross the plane more than twice.
        if ((here <= 0.0) != (there <= 0.0) && piece.size() < Piece::Capacity)
            piece.push_back(p + here / (here - there) * (q - p));
    }
    if (piece.empty())
        piece.push_back(*std::min_element(from.begin(), from.end(), [&](JPH::DVec3Arg p, JPH::DVec3Arg q) { return past(p) < past(q); }));
}

// Its centre by area, or halfway along one with none.
inline JPH::DVec3 CentreOf(const Piece &piece)
{
    using namespace JPH;
    DVec3 first = piece[0], sum = DVec3::sZero(), last = first;
    double area = 0.0;
    for (uint i = 1; i < piece.size(); ++i)
    {
        if ((piece[i] - first).LengthSq() > (last - first).LengthSq())
            last = piece[i];
        if (i + 1 < piece.size())
        {
            double part = (piece[i] - first).Cross(piece[i + 1] - first).Length();
            area += part;
            sum += part / 3.0 * ((piece[i] - first) + (piece[i + 1] - first));
        }
    }
    return area > 1.0e-12 * (last - first).LengthSq() && area > 0.0 ? first + sum / area : 0.5 * (first + last);
}

// A box, by its centre, its axes and its half sides.
struct Sides
{
    JPH::DVec3 centre, axes[3];
    JPH::DVec3 half;

    // The axis of the face that faces most along `way`, and which end of it.
    JPH::uint Facing(JPH::DVec3Arg way, double &side) const
    {
        JPH::uint most = 0;
        for (JPH::uint axis = 1; axis < 3; ++axis)
            if (std::abs(axes[axis].Dot(way)) > std::abs(axes[most].Dot(way)))
                most = axis;
        side = axes[most].Dot(way) < 0.0 ? -1.0 : 1.0;
        return most;
    }

    Piece Face(JPH::DVec3Arg way) const
    {
        double side;
        JPH::uint axis = Facing(way, side);
        JPH::DVec3 u = half[(axis + 1) % 3] * axes[(axis + 1) % 3], v = half[(axis + 2) % 3] * axes[(axis + 2) % 3];
        JPH::DVec3 middle = centre + side * half[axis] * axes[axis];
        return Piece { middle - u - v, middle + u - v, middle + u + v, middle - u + v };
    }
};

// The middle of where a box touches `face`, on it, once it has come down on it along `into`: of what's in the way of the box's
// own nearest face, all that's nearly as near to it as the nearest.
inline JPH::DVec3 MiddleOfFaces(Piece face, const Sides &box, JPH::DVec3Arg into)
{
    using namespace JPH;
    double side;
    uint axis = box.Facing(into, side);
    DVec3 out = side * box.axes[axis], middle = box.centre + box.half[axis] * out;
    double facing = out.Dot(into);
    // Along `into`, from the box's face to a point.
    auto gap = [&](DVec3Arg p) { return (p - middle).Dot(out) / facing; };
    double rounding = 1.0e-5 + 1.0e-6 * box.half.Length();
    for (uint i = 1; i < 3; ++i)
    {
        uint across = (axis + i) % 3;
        for (double end : { -1.0, 1.0 })
            CutOff(face, [&](DVec3Arg p) { return end * (p - middle - gap(p) * into).Dot(box.axes[across]) - box.half[across] - rounding; });
    }
    double least = DBL_MAX;
    for (DVec3Arg corner : face)
        least = min(least, gap(corner));
    CutOff(face, [&](DVec3Arg p) { return gap(p) - least - cFlat; });
    return CentreOf(face);
}
