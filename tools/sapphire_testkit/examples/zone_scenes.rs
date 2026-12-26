//! List the golden images to review after changing a zone, including named arrivals.
use std::path::Path;

use sapphire_testkit::scenes::scenes;

#[allow(clippy::print_stdout, reason = "the list is the example's output")]
fn main() -> Result<(), String> {
    let zone = std::env::args().nth(1).ok_or("give a zone name, for example district")?;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden");
    let mut found = false;
    for scene in scenes(&dir)? {
        if scene.value("--zone").and_then(|arg| arg.split(':').next()) == Some(zone.as_str()) {
            println!("{} {:?}", scene.name, scene.cook);
            found = true;
        }
    }
    if !found {
        return Err(format!("no golden scene selects {zone}"));
    }
    Ok(())
}
