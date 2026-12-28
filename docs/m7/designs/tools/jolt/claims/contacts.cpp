// The contact stream, what a listener changes in it, and the number of workers
#include "common.h"

// The order of the calls for one pair
class OrderListener final : public ContactListener
{
public:
	void OnContactAdded(const Body &, const Body &, const ContactManifold &, ContactSettings &) override { mCalls += '+'; }
	void OnContactRemoved(const SubShapeIDPair &) override { mCalls += '-'; }
	std::string mCalls;
};

static size_t ContinuousKeys(ContactListener *inListener)
{
	ClaimWorld world(4, inListener);
	world.Pile(60);
	world.Bullets(30);
	size_t keys = 0;
	for (int tick = 0; tick < 200; ++tick)
	{
		world.Step();
		std::vector<uint8> data = world.State(EStateRecorderState::Contacts);
		keys += ContactStream(data.data() + 1, data.size() - 1).mKeys.size();	// The first byte says which parts are saved
	}
	return keys;
}

int main()
{
	InitJolt();
	EmptyListener listener;

	// The same digest of every state of 200 ticks for each number of workers
	uint64 first = 0;
	std::string equal;
	for (int workers : { 1, 2, 3, 4, 8 })
	{
		ClaimWorld world(workers, &listener);
		world.Pile(60);
		world.Bullets(30);
		uint64 digest = HashBytes({ });
		for (int tick = 0; tick < 200; ++tick)
		{
			world.Step();
			digest = HashBytes(world.State(), digest);
		}
		if (workers == 1)
			first = digest;
		if (digest == first)
			equal += (equal.empty()? "" : "/") + std::to_string(workers);
	}
	Print("workers.equal", equal);
	Print("workers.digest", Hex(first));

	// The same with too few contacts for the pile: the thread schedule decides which contacts are dropped
	bool overflow_equal = true;
	for (int workers : { 1, 2, 3, 4, 8 })
	{
		ClaimWorld world(workers, &listener, 64);
		world.Pile(60);
		uint64 digest = HashBytes({ });
		EPhysicsUpdateError errors = EPhysicsUpdateError::None;
		for (int tick = 0; tick < 200; ++tick)
		{
			errors |= world.mSystem.Update(1.0f / 60.0f, 1, &world.mTemp, &world.mJobs);
			digest = HashBytes(world.State(), digest);
		}
		CHECK(errors != EPhysicsUpdateError::None);
		if (workers == 1)
			first = digest;
		overflow_equal &= digest == first;
	}
	Print("workers.equal_after_overflow", overflow_equal);

	// Layout and order
	ClaimWorld world(4, &listener);
	world.Pile(60);
	world.Bullets(30);
	bool valid = true;
	size_t pairs_ba = 0, pairs_ab = 0, not_lower = 0, manifolds = 0, keys = 0;
	uint fewest = 99, most = 0;
	for (int tick = 0; tick < 200; ++tick)
	{
		world.Step();
		std::vector<uint8> data = world.State(EStateRecorderState::Contacts);
		ContactStream stream(data.data() + 1, data.size() - 1);
		valid &= stream.mValid;
		for (size_t i = 0; i < stream.mPairs.size(); ++i)
		{
			const ContactStream::Pair &p = stream.mPairs[i];
			not_lower += p.mBodyA >= p.mBodyB;
			if (i > 0)
			{
				const ContactStream::Pair &q = stream.mPairs[i - 1];
				pairs_ba += !(std::tie(q.mBodyB, q.mBodyA) < std::tie(p.mBodyB, p.mBodyA));
				pairs_ab += !(std::tie(q.mBodyA, q.mBodyB) < std::tie(p.mBodyA, p.mBodyB));
			}
			for (size_t j = 0; j < p.mManifolds.size(); ++j)
			{
				fewest = min(fewest, uint(p.mManifolds[j].mNumPoints));
				most = max(most, uint(p.mManifolds[j].mNumPoints));
				manifolds += j > 0 && !(p.mManifolds[j - 1].mKey < p.mManifolds[j].mKey);
			}
		}
		for (size_t i = 1; i < stream.mKeys.size(); ++i)
			keys += !(stream.mKeys[i - 1] < stream.mKeys[i]);
	}
	Print("contacts.pair_bytes", valid? int(ContactStream::cPair) : -1);
	Print("contacts.manifold_bytes", valid? int(ContactStream::cManifold) : -1);
	Print("contacts.point_bytes", valid? int(ContactStream::cPoint) : -1);
	Print("contacts.key_bytes", valid? int(ContactStream::cKey) : -1);
	Print("contacts.fewest_points", fewest);
	Print("contacts.most_points", most);
	Print("contacts.body_a_not_lower", not_lower);
	Print("contacts.pairs_out_of_order_b_a", pairs_ba);
	Print("contacts.order_a_b_differs", pairs_ab > 0);	// Control: the stream can tell the two orders apart
	Print("contacts.manifolds_out_of_order", manifolds);
	Print("contacts.keys_out_of_order", keys);
	Print("listener.keys_without", ContinuousKeys(nullptr));
	Print("listener.keys_with", ContinuousKeys(&listener));

	// A ball is above the floor in the first of two collision steps and back in the second
	OrderListener order;
	ClaimWorld apart(4, &order);
	BodyID ball = apart.Add(new SphereShape(0.5f), RVec3(0, 0.5f, 0));
	apart.Step();
	CHECK(order.mCalls == "+");
	order.mCalls.clear();
	apart.Bodies().SetPosition(ball, RVec3(0, 0.55f, 0), EActivation::Activate);
	apart.Bodies().SetLinearVelocity(ball, Vec3(0, -3, 0));
	apart.Step(2);
	Print("listener.calls_apart_and_back", order.mCalls);
	return 0;
}
