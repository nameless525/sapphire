// The nearest points of a segment and something else, by formula and in double precision, for a round shape's core that all
// but touches what it met. Jolt's search is off by a few ten-thousandths along either, and between points nearer to each
// other than that the way from one to the other is any way at all.
#pragma once

#include <Jolt/Jolt.h>

#include <Jolt/Math/DVec3.h>

#include <algorithm>

struct Closest
{
    JPH::DVec3 on, other; // on the segment, and on what it's measured to

    JPH::DVec3 Way() const { return other - on; }

    void Take(JPH::DVec3Arg p, JPH::DVec3Arg q)
    {
        if ((q - p).LengthSq() < Way().LengthSq())
            on = p, other = q;
    }

    // One of the two is an end of a segment, or they're where the segments pass each other. Near parallel that place is
    // rough, but it's still on each, so it only ever loses to an end.
    void TakeSegments(JPH::DVec3Arg a, JPH::DVec3Arg b, JPH::DVec3Arg c, JPH::DVec3Arg d)
    {
        using namespace JPH;
        Take(a, Nearest(a, c, d));
        Take(b, Nearest(b, c, d));
        Take(Nearest(c, a, b), c);
        Take(Nearest(d, a, b), d);
        DVec3 way = b - a, edge = d - c, cross = way.Cross(edge), between = c - a;
        if (double squared = cross.LengthSq(); squared > 0.0)
        {
            double s = between.Cross(edge).Dot(cross) / squared, t = between.Cross(way).Dot(cross) / squared;
            if (s >= 0.0 && s <= 1.0 && t >= 0.0 && t <= 1.0)
                Take(a + s * way, c + t * edge);
        }
    }

    // The point of a segment nearest to `point`.
    static JPH::DVec3 Nearest(JPH::DVec3Arg point, JPH::DVec3Arg a, JPH::DVec3Arg b)
    {
        JPH::DVec3 way = b - a;
        double squared = way.LengthSq();
        return squared == 0.0 ? a : a + std::clamp((point - a).Dot(way) / squared, 0.0, 1.0) * way;
    }
};

// From the segment `a` to `b` to a triangle. A sliver with no plane is its edges.
inline Closest ToTriangle(JPH::DVec3Arg a, JPH::DVec3Arg b, const JPH::DVec3 (&corners)[3])
{
    using namespace JPH;
    DVec3 normal = (corners[1] - corners[0]).Cross(corners[2] - corners[0]);
    double squared = normal.LengthSq(), from = (a - corners[0]).Dot(normal), to = (b - corners[0]).Dot(normal);
    auto over = [&](DVec3Arg point) {
        for (uint i = 0; i < 3; ++i)
            if ((corners[(i + 1) % 3] - corners[i]).Cross(point - corners[i]).Dot(normal) < 0.0)
                return false;
        return squared > 0.0;
    };
    Closest nearest { a, corners[0] };
    if (from * to <= 0.0 && from != to)
        if (DVec3 through = a + from / (from - to) * (b - a); over(through))
            return { through, through };
    if (over(a))
        nearest.Take(a, a - from / squared * normal);
    if (over(b))
        nearest.Take(b, b - to / squared * normal);
    for (uint i = 0; i < 3; ++i)
        nearest.TakeSegments(a, b, corners[i], corners[(i + 1) % 3]);
    return nearest;
}

// From the segment `a` to `b` to a box round `centre`. How far a point is past the box, squared, is a convex curve along
// the segment, a parabola between the places where it crosses the plane of a face. So its slope is a line there, and the
// nearest point is where that's 0.
inline Closest ToBox(JPH::DVec3Arg a, JPH::DVec3Arg b, JPH::DVec3Arg centre, JPH::DVec3Arg half)
{
    using namespace JPH;
    DVec3 way = b - a;
    auto on_box = [&](DVec3Arg point) { return DVec3::sMax(centre - half, DVec3::sMin(centre + half, point)); };
    auto slope = [&](double t) {
        DVec3 point = a + t * way;
        return (point - on_box(point)).Dot(way);
    };
    double low = 0.0, high = 1.0, t = 0.0;
    if (slope(high) <= 0.0)
        t = high;
    else if (slope(low) < 0.0)
    {
        for (int axis = 0; axis < 3; ++axis)
            for (double side : { centre[axis] - half[axis], centre[axis] + half[axis] })
                if (double cut = way[axis] == 0.0 ? low : (side - a[axis]) / way[axis]; cut > low && cut < high)
                    (slope(cut) < 0.0 ? low : high) = cut;
        double falling = slope(low), rising = slope(high);
        t = low + falling / (falling - rising) * (high - low);
    }
    DVec3 on = a + t * way;
    return { on, on_box(on) };
}
