//! Run only with the native v32 writer, in its own temporary archive.
mod shared;
use sapphire_reflect::Versioned;
use sapphire_zone::Zone;
use shared::{ZONES, checked, controls, load, migrate};
use std::{fs, path::PathBuf};

fn main() {
    assert_eq!(Zone::VERSION, 32);
    let root = PathBuf::from(std::env::args_os().nth(1).unwrap());
    let mut count = 0;
    for version in 8..=32 {
        let dir = root.join(version.to_string());
        for stem in ZONES {
            let selected = migrate(load(dir.join(format!("{stem}.szone"))), version);
            fs::write(dir.join(format!("{stem}.via32")), &selected).unwrap();
            count += 1;
        }
    }
    let mut invalid = 0;
    controls(|name, bytes, error| {
        sapphire_serialize::access::<Zone>(&bytes).unwrap();
        assert!(Zone::upgrade(&bytes).unwrap().is_none());
        if error.is_empty() {
            checked(&bytes).unwrap();
        } else {
            assert!(checked(&bytes).unwrap_err().to_string().contains(error));
            invalid += 1;
        }
        fs::write(root.join(format!("{name}.v32")), &bytes).unwrap();
    });
    println!("v32 staged={count} populated=1 invalid={invalid}");
}
