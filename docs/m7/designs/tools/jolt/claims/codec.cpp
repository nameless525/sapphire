// Bytes of the contact stream of a falling pile, as it is, and coded against the tick before with the byte code of D40: once with pairs matched by
// their key, as DeltaSnapshotV2 format 3 does it, and once at equal offsets. The code is the one of the jolt_v2 kit.
#include "common.h"
#include "../../jolt_v2/jolt_v2_delta.h"

namespace codec = sapphire::jolt_v2;
using Bytes = std::vector<uint8>;

int main()
{
	InitJolt();
	constexpr size_t cLengths = 8;	// D40 stores the length of the code and of the older stream beside the code
	EmptyListener listener;
	bool key_is_smaller = true;
	for (int bodies : { 24, 32, 64, 200 })
	{
		ClaimWorld world(4, &listener);
		world.Pile(bodies);
		auto contacts = [&world]() { return world.State(EStateRecorderState::Contacts); };	// The part of the state in one byte, then the pairs
		Bytes old = contacts(), code(1 << 20);
		size_t raw = 0, by_key = 0, equal_offsets = 0;
		for (int tick = 0; tick < 300; ++tick)
		{
			world.Step();
			Bytes now = contacts(), back(old.size());
			size_t size = 0;
			CHECK(codec::encode_contacts_by_key({ now.data(), now.size() }, { old.data(), old.size() }, code.data(), code.size(), size));
			CHECK(codec::apply_contacts_by_key(code.data(), size, { now.data(), now.size() }, { back.data(), back.size() }) && back == old);
			by_key = max(by_key, size + cLengths);
			CHECK(codec::encode_xor_words(now.data(), now.size(), old.data(), old.size(), code.data(), code.size(), size));
			std::fill(back.begin(), back.end(), uint8(0));
			CHECK(codec::decode_xor_words(code.data(), size, now.data(), now.size(), back.data(), back.size()) && back == old);
			equal_offsets = max(equal_offsets, size + cLengths);
			raw = max(raw, now.size() - 1);
			old.swap(now);
		}
		std::string key = "codec.pile_" + std::to_string(bodies);
		Print((key + ".raw").c_str(), raw);
		Print((key + ".by_key").c_str(), by_key);
		Print((key + ".equal_offsets").c_str(), equal_offsets);
		key_is_smaller &= by_key < equal_offsets;
	}
	Print("codec.by_key_is_smaller", int(key_is_smaller));
	return 0;
}
