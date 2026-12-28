"""Naga over every WGSL module that the tools of this kit hold.

Sources:
  - each `*.wgsl` file, templates after each substitution that a program of the kit makes;
  - each raw string with an entry point in a Rust file;
  - the modules of `transfer/src/bin/an4.rs` for 1 to 9 lanes, written by the Rust lines of that file;
  - the material modules of the P5 kernel in `procgen_v2/proc_gfx.rs`, before and after pruning.
Short WGSL strings in tests that a gate must refuse are not modules of the kit and are not read. The modules of
`wgsl_gate_cases.txt`, which the gates R12 and P6 must judge as written there, have a test of their own.

Each module must parse and validate with all validation flags and the capabilities of the device floor. Each entry
point must stay within the floor of m7-capacity.md, which all four tiers share. wgpu 30.0.2 does not compare
workgroup memory with its limit, so this check is the only one of these shaders.

A crate in a temporary directory holds the checker. It builds offline with the Naga version that the lock file of
`tools/graphics` names. The tests that need Naga are skipped if cargo, that lock file or the crates in the local
registry are missing.
"""
from __future__ import annotations

import json
from pathlib import Path
import re
import shutil
import subprocess
from tempfile import TemporaryDirectory
import unittest

TOOLS = Path(__file__).resolve().parent
GRAPHICS = TOOLS / "graphics"
GATE_CASES = TOOLS / "wgsl_gate_cases.txt"
D17 = TOOLS.parent / "subsystems" / "02-rendering-and-world" / "m7-d17-stylized-vfx-material-graph.md"
AN4 = TOOLS / "transfer" / "src" / "bin" / "an4.rs"
SKIP_DIRS = frozenset({"target", "build", "scratch", "__pycache__"})

# Limits of one shader stage on every tier: m7-capacity.md, render pipeline and PSO budget.
FLOOR = {
    "groups": 4, "ssbo": 4, "ubo": 12, "textures": 16, "storage_textures": 4, "samplers": 16,
    "max_ubo": 16 << 10, "max_ssbo": 128 << 20, "workgroup_memory": 16_352,
}
# Locations in and out: vertex attributes, values between the stages, color attachments.
LOCATIONS = {"Vertex": (16, 15), "Fragment": (15, 4), "Compute": (0, 0)}
AXES, INVOCATIONS = (128, 128, 64), 128

RAW_STRING = re.compile(r'\br(#+)"(.*?)"\1', re.DOTALL)
ENTRY_POINT = re.compile(r"@(?:vertex|fragment|compute)\b[^{;]*?\bfn\s+(\w+)")

# Modules that must turn up. New ones need no entry here, but a source that is no longer found fails the test.
EXPECTED = frozenset({
    "fp_gate/folding/control.wgsl", "graphics/src/overlay.wgsl", "transfer/src/bloom.wgsl",
    "transfer/src/bin/animation.wgsl", "transfer/src/bin/cartography.wgsl", "transfer/src/bin/fog.wgsl",
    "transfer/src/bin/fog.wgsl rgba32float", "transfer/src/bin/glyphs.wgsl xy", "transfer/src/bin/glyphs.wgsl xz",
    "transfer/src/bin/glyphs/filter.wgsl", "transfer/src/bin/grid.wgsl", "transfer/src/bin/hud.wgsl",
    "transfer/src/bin/material.wgsl", "transfer/src/bin/receiver.wgsl",
    "render_core_v2.rs cs_cluster_cull_v2", "render_core_v2.rs fs_hero_rig_sample",
    "render_core_v2.rs fs_light_cluster_v2", "render_core_v2.rs fs_vsm_shadow_eval",
    "render_core_v2.rs fs_vsm_shadow_eval 2", "render_core_v2.rs fs_gi1_zh2_eval", "render_core_v2.rs fs_atmo_tsr_17d",
    "render_core_v2.rs vs_meshlet_pull", "render_core_v2.rs fs_pbr_vfx_ui_v2",
    "procgen_v2/proc_gfx.rs fs_main", "procgen_v2/proc_gfx.rs cs_main",
    "transfer/src/volume.rs scatter_bricks", "transfer/src/bin/hud.rs vs", "transfer/src/bin/an4.rs vs",
    "metal/backend/src/bin/strips.rs vs", "metal/backend/src/bin/strips.rs vs 2",
})

# The one file that is not a shader: a control of constant folding in half precision, which has no entry point.
FOLDING_CONTROL = "fp_gate/folding/control.wgsl"

CHECKER = r'''
use naga::proc::Layouter;
use naga::valid::{Capabilities, ModuleInfo, ValidationFlags, Validator};
use naga::{AddressSpace, Binding, ImageClass, Module, TypeInner};

fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out + "\""
}

fn locations(module: &Module, ty: naga::Handle<naga::Type>, binding: Option<&Binding>) -> usize {
    match (binding, &module.types[ty].inner) {
        (Some(Binding::Location { .. }), _) => 1,
        (None, TypeInner::Struct { members, .. }) => {
            members.iter().filter(|m| matches!(m.binding, Some(Binding::Location { .. }))).count()
        }
        _ => 0,
    }
}

fn entry_points(module: &Module, info: &ModuleInfo) -> Vec<String> {
    let mut layouts = Layouter::default();
    layouts.update(module.to_ctx()).unwrap();
    let report = |(i, ep): (usize, &naga::EntryPoint)| {
        let uses = info.get_entry_point(i);
        let (mut groups, mut ssbo, mut ubo, mut memory) = (0, 0, 0, 0);
        let (mut textures, mut storage_textures, mut samplers) = (0, 0, 0);
        let (mut max_ubo, mut max_ssbo) = (0, 0);
        for (_, var) in module.global_variables.iter().filter(|(handle, _)| !uses[*handle].is_empty()) {
            groups = groups.max(var.binding.as_ref().map_or(0, |b| b.group + 1));
            let size = layouts[var.ty].size;
            match (var.space, &module.types[var.ty].inner) {
                (AddressSpace::Storage { .. }, _) => (ssbo, max_ssbo) = (ssbo + 1, max_ssbo.max(size)),
                (AddressSpace::Uniform, _) => (ubo, max_ubo) = (ubo + 1, max_ubo.max(size)),
                (AddressSpace::WorkGroup, _) => memory += size.next_multiple_of(16),
                (_, TypeInner::Image { class: ImageClass::Storage { .. }, .. }) => storage_textures += 1,
                (_, TypeInner::Image { .. }) => textures += 1,
                (_, TypeInner::Sampler { .. }) => samplers += 1,
                _ => {}
            }
        }
        let inputs: usize = ep.function.arguments.iter().map(|a| locations(module, a.ty, a.binding.as_ref())).sum();
        let outputs = ep.function.result.as_ref().map_or(0, |r| locations(module, r.ty, r.binding.as_ref()));
        format!(
            "{{\"name\":{},\"stage\":\"{:?}\",\"size\":{:?},\"groups\":{groups},\"ssbo\":{ssbo},\"ubo\":{ubo},\"textures\":{textures},\
             \"storage_textures\":{storage_textures},\"samplers\":{samplers},\"max_ubo\":{max_ubo},\"max_ssbo\":{max_ssbo},\
             \"workgroup_memory\":{memory},\"inputs\":{inputs},\"outputs\":{outputs}}}",
            quote(&ep.name), ep.stage, ep.workgroup_size
        )
    };
    module.entry_points.iter().enumerate().map(report).collect()
}

fn check(source: &str, half: bool, all: bool) -> Result<String, String> {
    let module = naga::front::wgsl::parse_str(source).map_err(|e| e.emit_to_string(source))?;
    // pack2x16float and its kin work on every device of the plan. Half precision types are optional.
    let mut caps = if all { Capabilities::all() } else { Capabilities::SHADER_FLOAT16_IN_FLOAT32 };
    caps.set(Capabilities::SHADER_FLOAT16, half || all);
    let info = Validator::new(ValidationFlags::all(), caps).validate(&module).map_err(|e| e.emit_to_string(source))?;
    Ok(format!("\"overrides\":{},\"entries\":[{}]", module.overrides.len(), entry_points(&module, &info).join(",")))
}

/// Arguments: a folder of `*.wgsl` files. A name that ends in `.half.wgsl` may use half precision types, and one
/// that ends in `.all.wgsl` everything that Naga knows.
fn main() {
    let dir = std::env::args().nth(1).expect("folder");
    for file in std::fs::read_dir(dir).unwrap() {
        let path = file.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        let body = check(&std::fs::read_to_string(&path).unwrap(), name.ends_with(".half.wgsl"), name.ends_with(".all.wgsl"))
            .unwrap_or_else(|e| format!("\"error\":{}", quote(&e)));
        println!("{{\"name\":{},{body}}}", quote(name));
    }
}
'''

# Added to a copy of proc_gfx.rs, because the emitters of P5 are private.
P5_EXPORT = r'''
pub fn export_p5_modules(dir: &std::path::Path) {
    let assets = p5_build_128_assets();
    let mut text = [0u8; P5_SOURCE_WGSL];
    for (i, asset) in assets.iter().enumerate() {
        let (len, _) = emit_source_wgsl(&mut text, asset).unwrap();
        std::fs::write(dir.join(format!("source{i}.wgsl")), &text[..len]).unwrap();
    }
    let mut cook = P5V2State::new();
    cook.cook_all_pruned_dedup(&assets).unwrap();
    for slot in 0..cook.cache.count {
        std::fs::write(dir.join(format!("pruned{slot}.wgsl")), cook.module_text(slot)).unwrap();
    }
}
'''


def _find_cargo() -> str | None:
    fallback = Path.home() / ".cargo" / "bin" / "cargo"
    return shutil.which("cargo") or (str(fallback) if fallback.is_file() else None)


CARGO = _find_cargo()


def locked_naga(lock: str) -> str:
    """The one Naga version in the text of a Cargo.lock."""
    versions = re.findall(r'^name = "naga"\nversion = "([^"\n]+)"$', lock, re.MULTILINE)
    if len(versions) != 1:
        raise AssertionError(f"the lock file of tools/graphics must name one version of naga, found {versions}")
    return versions[0]


def gate_cases() -> list[tuple[list[str], str]]:
    """The fields of the head and the module of each case: name, R12, P6, Naga, reason."""
    cases = []
    for part in GATE_CASES.read_text(encoding="utf-8").split("\n== ")[1:]:
        head, _, text = part.partition("\n")
        cases.append((([field.strip() for field in head.split("|")] + [""])[:5], text))
    return cases


def _files(suffix: str) -> list[Path]:
    return sorted(p for p in TOOLS.rglob("*" + suffix)
                  if p.is_file() and SKIP_DIRS.isdisjoint(p.relative_to(TOOLS).parts))


def _variants(name: str, text: str) -> dict[str, str]:
    """The modules that the programs of the kit make from one file."""
    if name == "transfer/src/bin/glyphs.wgsl":
        def atlas(ty, texel, uv):
            return text.replace("ATLAS_TYPE", ty).replace("ATLAS_TEXEL", texel).replace("ATLAS_UV", uv)
        return {name + " xy": atlas("texture_2d", "xy", "uv"),
                name + " xz": atlas("texture_3d", "vec3u(xy.x, 0, xy.y)", "vec3f(uv.x, 0.5, uv.y)")}
    if name == "transfer/src/bin/fog.wgsl":
        return {name: text, name + " rgba32float": text.replace("rgba16float", "rgba32float")}
    if name == "graphics/src/overlay.wgsl":
        gates = ("false", "true", "draw[0].x != 0")
        return {name: text, **{f"{name} {gate}": text.replace(
            "// optional dissolve", f"if {gate} {{ color *= dissolve(input.uv); }}") for gate in gates}}
    return {name: text}


def kit_modules() -> dict[str, str]:
    """Name and text of each module in a WGSL file or in a raw string of a Rust file."""
    modules: dict[str, str] = {}
    for path in _files(".wgsl"):
        modules.update(_variants(path.relative_to(TOOLS).as_posix(), path.read_text(encoding="utf-8")))
    for path in _files(".rs"):
        for match in RAW_STRING.finditer(path.read_text(encoding="utf-8")):
            entry = ENTRY_POINT.search(match[2])
            if entry is None or path == AN4 and "{{" in match[2]:
                continue  # an4.rs fills this one in for each lane count
            key = f"{path.relative_to(TOOLS).as_posix()} {entry[1]}"
            same = sum(k == key or k.startswith(key + " ") for k in modules)
            modules[f"{key} {same + 1}" if same else key] = match[2]
    return modules


def an4_generator() -> str:
    """A Rust function with the lines of an4.rs that write the module for a lane count."""
    text = AN4.read_text(encoding="utf-8")
    start, end = text.index("    let mut code = String::from("), text.index("    let module = gpu.device")
    return "use std::fmt::Write;\nfn an4(lanes: usize) -> String {\n" + text[start:end] + "    code\n}\n"


class WgslSourceTests(unittest.TestCase):
    def test_every_known_module_is_found(self):
        self.assertEqual(sorted(EXPECTED - kit_modules().keys()), [])

    def test_the_gates_differ_only_where_d17_gives_the_reason(self):
        cases = gate_cases()
        self.assertEqual(len({head[0] for head, _ in cases}), len(cases), "two cases have one name")
        listed = set(re.findall(r"^    - \*\*([^*]+)\*\* \(`(?:R12|P6)`\):", D17.read_text(encoding="utf-8"), re.MULTILINE))
        for (name, r12, p6, _, reason), _ in cases:
            with self.subTest(case=name):
                self.assertEqual(bool(reason), r12 != p6)
                self.assertTrue(not reason or reason in listed, f"D17 gives no reason {reason!r}")
        self.assertEqual(listed, {head[4] for head, _ in cases} - {""}, "a reason of D17 has no case")

    def test_templates_are_filled_in(self):
        for name, text in kit_modules().items():
            with self.subTest(module=name):
                self.assertNotRegex(text, r"\bATLAS_\w+|\{\{")

    def test_substitutions_match_the_programs(self):
        glyphs = (TOOLS / "transfer/src/bin/glyphs.rs").read_text(encoding="utf-8")
        for part in ('"texture_2d", "xy", "uv"', '"texture_3d"', '"vec3u(xy.x, 0, xy.y)"', '"vec3f(uv.x, 0.5, uv.y)"'):
            self.assertIn(part, glyphs)
        self.assertIn('.replace("rgba16float", "rgba32float")',
                      (TOOLS / "transfer/src/bin/fog_float.rs").read_text(encoding="utf-8"))
        self.assertIn('format!("if {gate} {{ color *= dissolve(input.uv); }}")',
                      (GRAPHICS / "src/shader.rs").read_text(encoding="utf-8"))

    def test_each_substitution_changes_its_file(self):
        overlay = (GRAPHICS / "src/overlay.wgsl").read_text(encoding="utf-8")
        self.assertEqual(overlay.count("// optional dissolve"), 1)
        counts = {}
        for path in _files(".wgsl"):
            name = path.relative_to(TOOLS).as_posix()
            variants = _variants(name, path.read_text(encoding="utf-8"))
            counts[name] = len(variants)
            with self.subTest(file=name):
                self.assertEqual(len(set(variants.values())), len(variants), "two variants have the same text")
        self.assertEqual({name: count for name, count in counts.items() if count > 1}, {
            "graphics/src/overlay.wgsl": 4, "transfer/src/bin/fog.wgsl": 2, "transfer/src/bin/glyphs.wgsl": 2})

    def test_the_naga_version_comes_from_the_lock_file(self):
        entry = '[[package]]\nname = "naga"\nversion = "%s"\nsource = "registry"\n'
        other = '[[package]]\nname = "naga-types"\nversion = "9.0.0"\n'
        self.assertEqual(locked_naga(other + entry % "30.0.3"), "30.0.3")
        for lock in (other, entry % "30.0.2" + entry % "30.0.3"):
            with self.assertRaisesRegex(AssertionError, "one version of naga"):
                locked_naga(lock)


@unittest.skipUnless(CARGO and (GRAPHICS / "Cargo.lock").is_file(),
                     "cargo or the lock file of tools/graphics is missing, so Naga does not check the shaders")
class NagaTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temporary = TemporaryDirectory(prefix="sapphire_wgsl_all_")
        cls.addClassCleanup(temporary.cleanup)
        cls.crate = Path(temporary.name)
        generators = cls.crate / "src" / "bin" / "generators"
        generators.mkdir(parents=True)
        version = locked_naga((GRAPHICS / "Cargo.lock").read_text(encoding="utf-8"))
        (cls.crate / "Cargo.toml").write_text(
            '[package]\nname = "wgsl-check"\nversion = "0.0.0"\nedition = "2021"\npublish = false\n\n[workspace]\n\n'
            '[dependencies]\nnaga = { version = "=%s", default-features = false, features = ["wgsl-in"] }\n'
            % version, encoding="utf-8")
        for name in ("Cargo.lock", "rust-toolchain.toml"):
            shutil.copyfile(GRAPHICS / name, cls.crate / name)
        (cls.crate / "src" / "main.rs").write_text(CHECKER, encoding="utf-8")

        shutil.copytree(TOOLS / "procgen_v2", generators / "procgen_v2")
        shutil.copyfile(TOOLS / "wgsl_rules.rs", generators / "wgsl_rules.rs")
        with (generators / "procgen_v2" / "proc_gfx.rs").open("a", encoding="utf-8") as out:
            out.write(P5_EXPORT)
        kernel = (TOOLS / "procgen_core_v2.rs").read_text(encoding="utf-8")
        if kernel.count("\nfn main() {") != 1:
            raise AssertionError("procgen_core_v2.rs has no single main function")
        (generators / "main.rs").write_text(
            kernel.replace("\nfn main() {", "\n#[allow(dead_code)]\nfn kernel_main() {") + an4_generator()
            + 'fn main() {\n    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("folder"));\n'
            "    proc_gfx::export_p5_modules(&dir);\n"
            '    for lanes in 1..=9 {\n        std::fs::write(dir.join(format!("an4_{lanes}.wgsl")), an4(lanes)).unwrap();\n'
            "    }\n}\n", encoding="utf-8")

        build = subprocess.run([CARGO, "build", "--offline", "--quiet", "-j2", "--target-dir", str(cls.crate / "target")],
                               cwd=cls.crate, capture_output=True, text=True)
        if build.returncode:
            if re.search(r"no matching package|--offline|failed to download|is not installed", build.stderr):
                raise unittest.SkipTest(f"Naga {version} or its toolchain is not on this machine:\n" + build.stderr[-600:])
            raise AssertionError(build.stderr)

        generated = cls.crate / "generated"
        generated.mkdir()
        subprocess.run([cls.crate / "target" / "debug" / "generators", generated], check=True, capture_output=True)
        cls.modules = kit_modules()
        cls.generated = {p.stem: p.read_text(encoding="utf-8") for p in sorted(generated.iterdir())}
        cls.modules.update(cls.generated)
        cls.reports = cls.check(cls.modules, half=(FOLDING_CONTROL,))

    @classmethod
    def check(cls, modules, half=(), everything=False):
        with TemporaryDirectory(dir=cls.crate) as folder:
            names = {}
            for i, (name, text) in enumerate(modules.items()):
                file = f"{i}.all.wgsl" if everything else f"{i}.half.wgsl" if name in half else f"{i}.wgsl"
                names[file] = name
                (Path(folder) / file).write_text(text, encoding="utf-8")
            run = subprocess.run([cls.crate / "target" / "debug" / "wgsl-check", folder],
                                 check=True, capture_output=True, text=True)
        reports = {names[r["name"]]: r for r in map(json.loads, run.stdout.splitlines())}
        if reports.keys() != modules.keys():
            raise AssertionError("the checker did not report every module")
        return reports

    @staticmethod
    def over_floor(entry) -> list[str]:
        over = [key for key, limit in FLOOR.items() if entry[key] > limit]
        x, y, z = entry["size"]
        if x * y * z > INVOCATIONS or any(size > axis for size, axis in zip((x, y, z), AXES)):
            over.append("size")
        over += [key for key, limit in zip(("inputs", "outputs"), LOCATIONS[entry["stage"]]) if entry[key] > limit]
        return over

    def test_the_generators_wrote_their_modules(self):
        count = lambda prefix: sum(name.startswith(prefix) for name in self.generated)
        self.assertEqual((count("an4_"), count("source"), count("pruned")), (9, 128, 12))

    def test_every_module_validates(self):
        for name, report in self.reports.items():
            with self.subTest(module=name):
                self.assertNotIn("error", report, report.get("error"))
                self.assertEqual(report["overrides"], 0)
                self.assertEqual(bool(report["entries"]), name != FOLDING_CONTROL)

    def test_every_entry_point_fits_the_device_floor(self):
        for name, report in self.reports.items():
            for entry in report.get("entries", ()):
                with self.subTest(module=name, entry=entry["name"]):
                    self.assertEqual(self.over_floor(entry), [], entry)

    def test_r11_analytic_entry_has_no_lut_dependency(self):
        """Reflect entry-point use, since the two probes share a WGSL module."""
        report = self.reports["render_core_v2.rs fs_pbr_vfx_ui_v2"]
        fields = ("stage", "groups", "ssbo", "max_ssbo", "textures", "samplers", "inputs", "outputs")
        self.assertEqual({e["name"]: tuple(e[k] for k in fields) for e in report["entries"]}, {
            "fs_pbr_vfx_ui_v2": ("Fragment", 3, 1, 128, 0, 0, 5, 1),
            "fs_pbr_vfx_ui_lut_v2": ("Fragment", 4, 1, 128, 1, 1, 5, 1),
        })

    def test_r7_desktop_c0_receiver_uses_the_packed_suffix(self):
        (entry,) = self.reports["render_core_v2.rs fs_gi1_zh2_eval"]["entries"]
        # Naga reports the minimum binding size (one element for a runtime array).
        self.assertEqual((entry["ssbo"], entry["max_ssbo"], entry["textures"], entry["samplers"]), (1, 4, 2, 0))

    def test_naga_judges_the_gate_cases_as_listed(self):
        cases = {head[0]: (head[3], text) for head, text in gate_cases()}
        reports = self.check({name: text for name, (_, text) in cases.items()}, everything=True)
        for name, (answer, _) in cases.items():
            with self.subTest(case=name):
                self.assertEqual("refuse" if "error" in reports[name] else "accept", answer, reports[name].get("error"))

    def test_the_checker_refuses_wrong_modules(self):
        compute = "@compute @workgroup_size(8) fn main() { %s }"
        reports = self.check({
            "syntax": "fn main( {}",
            "types": compute % "let a = 1u + 1.0f;",
            "half precision": "enable f16; " + compute % "let a = 1.0h;",
            "uniform stride": "@group(0) @binding(0) var<uniform> u: array<u32, 4>; " + compute % "let a = u[0];",
        })
        self.assertEqual([name for name, report in reports.items() if "error" not in report], [])

    def test_the_floor_refuses_large_modules(self):
        compute = "@compute @workgroup_size(8) fn main() { %s }"
        five = "".join(f"@group(0) @binding({i}) var<storage> b{i}: array<u32>; " for i in range(5))
        reports = self.check({
            "size": "@compute @workgroup_size(129) fn main() {}",
            "size z": "@compute @workgroup_size(1, 1, 65) fn main() {}",
            "workgroup_memory": "var<workgroup> m: array<u32, 4089>; " + compute % "m[0] = 1u;",
            "ssbo": five + compute % "let a = b0[0] + b1[0] + b2[0] + b3[0] + b4[0];",
            "max_ubo": "@group(0) @binding(0) var<uniform> u: array<vec4u, 1025>; " + compute % "let a = u[0];",
            "outputs": "struct O { " + "".join(f"@location({i}) c{i}: vec4f, " for i in range(5)) + "} "
                       "@fragment fn main() -> O { return O(); }",
            "groups": "@group(4) @binding(0) var<uniform> u: vec4u; " + compute % "let a = u;",
        })
        for name, report in reports.items():
            with self.subTest(limit=name):
                self.assertEqual(self.over_floor(report["entries"][0]), [name.split()[0]])


if __name__ == "__main__":
    unittest.main()
