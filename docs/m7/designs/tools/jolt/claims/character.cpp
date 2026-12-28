// The contact limit of CharacterVirtual
#include "common.h"

struct TouchResult { uint mQuery, mMove; bool mFlag, mMoveFlag, mFlagAfterEmpty; };

// A capsule inside inCount thin boxes that all touch it, then MoveToContact with a contact that the query does not return
static TouchResult Touch(uint inLimit, int inCount)
{
	ClaimWorld world(1);
	for (int i = 0; i < inCount; ++i)
	{
		Quat rotation = Quat::sRotation(Vec3::sAxisY(), -2.0f * JPH_PI * i / inCount);
		world.Add(new BoxShape(Vec3(0.1f, 0.5f, 0.002f), 0.0f), RVec3(0, 10.9f, 0) + rotation * Vec3(0.4205f, 0, 0), EMotionType::Static, rotation);
	}
	BodyID far_away = world.Add(new BoxShape(Vec3::sReplicate(0.5f)), RVec3(30, 10, 0), EMotionType::Static);
	CharacterVirtualSettings settings;
	settings.SetEmbedded();
	settings.mShape = RotatedTranslatedShapeSettings(Vec3(0, 0.9f, 0), Quat::sIdentity(), new CapsuleShape(0.6f, 0.3f)).Create().Get();
	settings.mMaxNumHits = inLimit;
	settings.mHitReductionCosMaxAngle = -1.0f;
	Ref<CharacterVirtual> character = new CharacterVirtual(&settings, RVec3(0, 10, 0), Quat::sIdentity(), 0, &world.mSystem);
	TouchResult result;
	character->RefreshContacts({ }, { }, { }, { }, world.mTemp);
	result.mQuery = uint(character->GetActiveContacts().size());
	result.mFlag = character->GetMaxHitsExceeded();
	CharacterContact extra = character->GetActiveContacts()[0];
	extra.mBodyB = far_away;
	character->MoveToContact(character->GetPosition(), extra, { }, { }, { }, { }, world.mTemp);
	result.mMove = uint(character->GetActiveContacts().size());
	result.mMoveFlag = character->GetMaxHitsExceeded();
	character->SetPosition(RVec3(0, 60, 0));
	character->RefreshContacts({ }, { }, { }, { }, world.mTemp);
	result.mFlagAfterEmpty = character->GetMaxHitsExceeded();
	return result;
}

int main()
{
	InitJolt();
	for (uint limit : { 255u, 256u })
	{
		uint first_flag = 0, most = 0;
		bool after_empty = false;
		for (int count : { 254, 255, 256, 257 })
		{
			TouchResult r = Touch(limit, count);
			if (r.mFlag && first_flag == 0)
				first_flag = count;
			if (!r.mMoveFlag)
				most = max(most, r.mMove);
			after_empty |= r.mFlagAfterEmpty;
			CHECK(r.mQuery == min(uint(count), limit));
		}
		std::string key = "character.limit_" + std::to_string(limit);
		Print((key + ".first_refused_hits").c_str(), first_flag);
		Print((key + ".most_contacts_without_flag").c_str(), most);
		Print((key + ".flag_after_empty_query").c_str(), after_empty);
	}
	return 0;
}
