"""Published test count and overall state digest of each native kernel suite.

The eight wrappers compare their results with this table. Update the documents
from it. "PENDING" marks a pair not yet taken from a final build. Fill the count
and the digest together, after the last kernel edit.
"""

PENDING = "PENDING"

# Suite name in the kernel's JSON: (native Rust tests, overall_state_digest).
CORE = {
    "render_core_v2": (92, "0xc492c69fcb506a98"),
    "anim_core_v2": (114, "0x4ce524f15155165d"),
    "world_render_core_v2": (287, "0x78caec93678cf852"),
    "physics_core_v2": (123, "0xa1b5b0aedaeff61a"),
    "world_sim_core_v2": (239, "0x89188b34fc6063a0"),
    "ops_studio_core_v2": (238, "0x14640506b7e1ec49"),
    "procgen_core_v2": (140, "0xe68200c7a6e8fdf8"),
    "sim_kernel_vm_v1": (53, "0x5776907a2bfd2081"),
}

# True until the pin step fills the table. Only then may a wrapper skip its comparison: a row that the pin step
# misses has to fail.
EMPTY = all(pair == (PENDING, PENDING) for pair in CORE.values())
