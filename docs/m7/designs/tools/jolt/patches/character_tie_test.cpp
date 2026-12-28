// Test of character-tie.patch: the first contact of a character's sweep onto the corner of four tiles. With -DSTOCK it must depend on the tree.
#include "ties.h"

int main()
{
	InitJolt();
	std::set<uint32> results = ResultsOnAllTrees([](World &ioWorld, const BodyID *) {
		CharacterVirtualSettings settings;
		settings.mShape = new CapsuleShape(0.6f, 0.3f);
		Ref<CharacterVirtual> character = new CharacterVirtual(&settings, RVec3(0, 1.5f, 0), Quat::sIdentity(), 0, &ioWorld.mSystem);
		CharacterContact contact;
		CharacterVirtual::IgnoredContactList ignored(ioWorld.mTemp);
		CHECK(character->GetFirstContactForSweep(character->GetPosition(), Vec3(0, -1, 0), contact, ignored, ioWorld.mSystem.GetDefaultBroadPhaseLayerFilter(Layers::MOVING), ioWorld.mSystem.GetDefaultLayerFilter(Layers::MOVING), {}, {}));
		CHECK(contact.mFraction > 0.5f && contact.mFraction < 0.65f);
		return contact.mBodyB.GetIndex();
	});
	CheckLowestWins("character sweep", results);
	printf("PASS character_tie_test\n");
	return 0;
}
