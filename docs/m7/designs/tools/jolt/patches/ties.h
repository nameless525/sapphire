// Four tiles that meet in one corner, on a different broadphase tree each time. The tests of the tie patches use it.
#pragma once

#include "common.h"

// Calls inQuery(world, tiles) for every order in which the four tiles can enter the broadphase, with and without
// OptimizeBroadPhase, and returns the different results. The body IDs are the same in every world.
template <class Query>
std::set<uint32> ResultsOnAllTrees(Query &&inQuery)
{
	std::set<uint32> results;
	for (bool optimize : { false, true })
	{
		int order[] = { 0, 1, 2, 3 };
		do
		{
			World world(1);
			BodyID tiles[4];
			RefConst<Shape> tile = new BoxShape(Vec3(1, 0.5f, 1), 0.0f);
			for (int i = 0; i < 4; ++i)
			{
				Body *body = world.Bodies().CreateBody(BodyCreationSettings(tile, RVec3(i & 1? 1.0f : -1.0f, -0.5f, i & 2? 1.0f : -1.0f), Quat::sIdentity(), EMotionType::Static, Layers::STATIC));
				CHECK(body != nullptr);
				tiles[i] = body->GetID();
				CHECK(tiles[i].GetIndex() == uint32(i));
			}
			for (int i : order)
				world.Bodies().AddBody(tiles[i], EActivation::DontActivate);
			if (optimize)
				world.mSystem.OptimizeBroadPhase();
			results.insert(inQuery(world, tiles));
		}
		while (std::next_permutation(std::begin(order), std::end(order)));
	}
	return results;
}

// The patched code gives the tile with the lowest ID on every tree. Stock does not.
inline void CheckLowestWins(const char *inName, const std::set<uint32> &inResults)
{
	printf("%s: %d different results on 48 trees, the lowest body is %u\n", inName, int(inResults.size()), *inResults.begin());
#ifdef STOCK
	CHECK(inResults.size() > 1); // Negative control
#else
	CHECK(inResults.size() == 1 && *inResults.begin() == 0);
#endif
}
