// A closed setup-only fixture. The M6 oracle owns the compiler and all source.
#[cfg(not(cooker))]
use sapphire_gameplay::replay::SCENARIOS as CASES;
use sapphire_gameplay::{
    ScriptScope,
    replay::{SCENARIOS, ScenarioReads},
};
#[cfg(cooker)]
use sapphire_script::scenarios::ALL as CASES;

const PATH: &str = "content/combat/knell_colossus/knell_colossus.luau";
const FILE: &str = "knell_colossus.luau";
const ID: &str = "a1ff800a-047f-4375-ac6c-aec395df870d";

#[cfg(not(cooker))]
fn preflight(
    row: &sapphire_gameplay::replay::document::DocumentScript,
) -> Result<u64, &'static str> {
    use sapphire_gameplay::StateHasher;
    use sha2::{Digest, Sha256};
    unsafe extern "C" {
        fn check_knell(bytes: *const u8, len: usize) -> bool;
    }
    if row.id.to_string() != ID || row.path != PATH || row.file != FILE {
        return Err("identity");
    }
    let code = std::fs::read(ID).map_err(|_| "missing")?;
    let digest: String = Sha256::digest(&code).iter().map(|b| format!("{b:02x}")).collect();
    if digest != env!("PIN") {
        return Err("digest");
    }
    sapphire_bytecode::check(&code).map_err(|_| "scan")?;
    // SAFETY: complete exact output from the trusted pinned cook, alive across the synchronous call.
    if !unsafe { check_knell(code.as_ptr(), code.len()) } {
        return Err("hook");
    }
    let mut hash = StateHasher::new();
    hash.bytes(&code);
    Ok(hash.finish())
}

fn main() {
    let mut docs = 0;
    for case in SCENARIOS.iter() {
        let Some(doc) = case.document() else { continue };
        docs += 1;
        let scenario = sapphire_gameplay::replay::find_scenario(&CASES, case.name).unwrap();
        let rows = match doc.scripts() {
            Ok(rows) => rows,
            Err(error) => {
                assert!(
                    error
                        .to_string()
                        .contains(&format!("this build holds no script {ID}"))
                );
                #[cfg(cooker)]
                {
                    let (sim, _) = scenario.start(scenario.config).unwrap();
                    assert!(sim.scripts().is_none());
                    println!("silent {}", case.name);
                }
                #[cfg(not(cooker))]
                println!("reject {} lookup", case.name);
                continue;
            }
        };
        if rows.is_empty() {
            continue;
        }
        let [row] = rows.as_slice() else {
            panic!("fixture changed")
        };
        let scope = ScriptScope::Kind(row.set);
        #[cfg(cooker)]
        let sim = {
            assert_eq!((row.path, row.file), (PATH, FILE));
            std::fs::write(ID, sapphire_script::cook(row.source).unwrap().as_ref()).unwrap();
            let (sim, _) = scenario.start(scenario.config).unwrap();
            let host = sapphire_script::host_of(&sim);
            assert!(host.scopes().eq([scope]) && host.source_names().eq([FILE]));
            sim
        };
        #[cfg(not(cooker))]
        let sim = {
            let hash = match preflight(row) {
                Ok(hash) => hash,
                Err(reason) => {
                    println!("reject {} {reason}", case.name);
                    continue;
                }
            };
            let (mut sim, _) = scenario.start(scenario.config).unwrap();
            sim.enable_scripts();
            let wants = sapphire_gameplay::HookWants {
                phases: true,
                ..Default::default()
            };
            sim.scripts_mut().unwrap().bind(wants, &[(scope, hash)]);
            sim
        };
        println!(
            "bound {} {} {:016x} {:016x}",
            case.name,
            row.set.raw(),
            sim.tables_hash(),
            sim.checksum()
        );
    }
    println!("documents {docs}");
}
