// Made by `SAPPHIRE_BAKE_SCRIPTS=1 cargo test -p sapphire_pipeline --test scripts_baked`. Don't edit.
// `crates/sapphire_script/src/baked.rs` includes it.

pub(super) const LUAU: &str = "0.740";
pub(super) const SCAN: u32 = 1;

pub(super) const PRELUDE: Baked = Baked {
    path: "crates/sapphire_script/src/prelude.luau",
    #[cfg(feature = "compile")]
    source: "4eafb3393581d1fdce636107d316a60b513b16d8ea68d63d204a4a1c253e7c11",
    chunk: include_bytes!("prelude.luauc"),
    #[cfg(feature = "compile")]
    text: include_str!("../../crates/sapphire_script/src/prelude.luau"),
};

pub(super) const SCRIPTS: &[Baked] = &[
Baked {
    path: "content/combat/knell_colossus/knell_colossus.luau",
    #[cfg(feature = "compile")]
    source: "370eea55d66bfad9c775284bed6602a2e3e83ee6971fc1eb4dfe540d86d4f06d",
    chunk: include_bytes!("knell_colossus.luauc"),
    #[cfg(feature = "compile")]
    text: include_str!("../../content/combat/knell_colossus/knell_colossus.luau"),
},
Baked {
    path: "crates/sapphire_script/test_content/arena-scripted.luau",
    #[cfg(feature = "compile")]
    source: "a952191b1a760f337dfc72537f2bbffb6ebca6e18281eb50179186b271b7a8c9",
    chunk: include_bytes!("arena-scripted.luauc"),
    #[cfg(feature = "compile")]
    text: include_str!("../../crates/sapphire_script/test_content/arena-scripted.luau"),
},
Baked {
    path: "crates/sapphire_script/test_content/dialogue-flag.luau",
    #[cfg(feature = "compile")]
    source: "b22555ba374a9e2613cbb721f8421a34e723382d5f3bbaed9c5d9a4c1bbdf859",
    chunk: include_bytes!("dialogue-flag.luauc"),
    #[cfg(feature = "compile")]
    text: include_str!("../../crates/sapphire_script/test_content/dialogue-flag.luau"),
},
];

pub(super) const CONDITIONS: &[BakedConditions] = &[
// content/dialogue/ward_guide.dialogue.ron
BakedConditions {
    source: "8de3b5a709bfdfbdc09734ef63572c0bffb24dafc5562bb00b4e4a574c258a94",
    chunk: include_bytes!("ward_guide.conditions.luauc"),
},
];
