// Sizes, limits and defaults
#include "common.h"
#include <Jolt/Core/JobSystemWithBarrier.h>
#include <Jolt/Physics/Collision/BroadPhase/QuadTree.h>
#include <Jolt/Physics/Collision/Shape/MutableCompoundShape.h>
#include <Jolt/Physics/LargeIslandSplitter.h>
#include <Jolt/Physics/PhysicsUpdateContext.h>

int main()
{
	InitJolt();
	using Manager = ContactConstraintManager;
	Print("version", std::to_string(JPH_VERSION_MAJOR) + "." + std::to_string(JPH_VERSION_MINOR) + "." + std::to_string(JPH_VERSION_PATCH));
	Print("size.Body", sizeof(Body));
	Print("size.MotionProperties", sizeof(MotionProperties));
	Print("size.BodyPair", sizeof(BodyPair));
	Print("size.ObjectLayer", sizeof(ObjectLayer));
	Print("size.Step", sizeof(PhysicsUpdateContext::Step));
	Print("size.PhysicsSystem", sizeof(PhysicsSystem));
	Print("size.pair_entry", sizeof(Manager::BPKeyValue));
	Print("size.manifold_entry_1_point", sizeof(Manager::MKeyValue));
	Print("size.manifold_entry_4_points", sizeof(Manager::MKeyValue) + Manager::CachedManifold::sGetRequiredExtraSize(4));
	Print("size.cached_point", sizeof(Manager::CachedContactPoint));
	Print("size.max_constraint", Manager::cMaxConstraintSize);
	Print("size.cache_block", Manager::ManifoldCache::cAllocatorBlockSize);
	Print("size.CharacterVirtual", sizeof(CharacterVirtual));
	Print("size.CharacterContact", sizeof(CharacterContact));
	Print("size.CharacterContactKey", sizeof(CharacterContactKey));
	Print("size.character_constraint", sizeof(CharacterVirtual::Constraint));
	Print("size.tree_node", size_t(QuadTree::Allocator::ObjectStorageSize));
	Print("size.BoxShape", sizeof(BoxShape));
	Print("size.MutableCompoundShape", sizeof(MutableCompoundShape));
	Print("size.SubShape", sizeof(CompoundShape::SubShape));
	Print("limit.contact_constraints", Manager::cMaxContactConstraintsLimit);
	Print("limit.body_index_bits", CountBits(BodyID::cMaxBodyIndex));
	Print("limit.sequence_bits", CountBits(uint32(BodyID::cMaxSequenceNumber)));
	Print("limit.splits", LargeIslandSplitter::cNumSplits);
	Print("limit.large_island", LargeIslandSplitter::cLargeIslandTreshold);
	Print("limit.concurrency", PhysicsUpdateContext::cMaxConcurrency);
	Print("limit.barrier_jobs", JobSystemWithBarrier::BarrierImpl::cMaxJobs);
	Print("limit.physics_jobs", cMaxPhysicsJobs);
	Print("limit.physics_barriers", cMaxPhysicsBarriers);
	PhysicsSettings settings;
	Print("default.in_flight_pairs", settings.mMaxInFlightBodyPairs);
	Print("default.velocity_steps", settings.mNumVelocitySteps);
	Print("default.position_steps", settings.mNumPositionSteps);
	Print("default.time_before_sleep", settings.mTimeBeforeSleep);
	Print("default.sleep_velocity", settings.mPointVelocitySleepThreshold);
	CharacterVirtualSettings character;
	Print("default.character_hits", character.mMaxNumHits);
	Print("default.character_padding", character.mCharacterPadding);
	return 0;
}
