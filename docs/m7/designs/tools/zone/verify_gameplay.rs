use sapphire_gameplay::replay::baked_zone;
fn main() {
    let cases = std::env::args().nth(1).unwrap();
    for (stem, digest) in [("proving_ground", 0xa718805421f1f279), ("proving_hub", 0xf86cfde088b0ae1b)] {
        let baked = baked_zone(stem).unwrap();
        for (ext, data) in [("szone", baked.zone), ("scol", baked.colliders), ("snav", baked.navmesh)] {
            assert!(std::fs::read(format!("cases/{cases}/{stem}.{ext}")).unwrap() == data);
        }
        let actual = baked.load().unwrap().digest();
        println!("{cases} {stem} {actual:016x}");
        assert_eq!(actual, digest);
    }
}
