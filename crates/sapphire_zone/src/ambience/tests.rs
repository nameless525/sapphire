use super::*;
use crate::ZoneDocument;

const FIREFLIES: &str = r#"(
    type: "sapphire::zone::Ambience",
    version: 1,
    data: (
        effect: "fireflies",
        motes: 300,
        hours: Some((from: 19.5, to: 5.0)),
        shuns: [Rain, Snow, Hail],
        reach: 12.0,
    ),
)"#;

/// A document reads with its terms, writes only what it sets and reads back what it wrote; its cooked bytes are the
/// same every time and read back as the document.
#[test]
fn an_ambience_reads_writes_and_cooks() {
    let fireflies = Ambience::parse(FIREFLIES).expect("a good document");
    assert_eq!((fireflies.effect.as_str(), fireflies.motes, fireflies.reach), ("fireflies", 300, 12.0));
    assert_eq!(fireflies.shuns, [Falling::Rain, Falling::Snow, Falling::Hail]);
    let text = sapphire_serialize::to_ron(&fireflies).expect("writes");
    assert_eq!(Ambience::parse(&text).expect("reads back"), fireflies);
    let plain = Ambience { hours: None, shuns: Vec::new(), reach: 0.0, ..fireflies.clone() };
    let text = sapphire_serialize::to_ron(&plain).expect("writes");
    for absent in ["hours", "shuns", "reach"] {
        assert!(!text.contains(absent), "{absent} in {text}");
    }
    let bytes = fireflies.to_cooked().expect("cooks");
    assert_eq!(bytes.as_slice(), fireflies.to_cooked().expect("cooks").as_slice(), "the same bytes");
    assert_eq!(Ambience::read(&bytes).expect("reads").to_native(), fireflies);
    let spoiled = Ambience { motes: MAX_MOTES + 1, ..fireflies }.to_cooked().expect("writes");
    assert!(Ambience::read(&spoiled).is_err(), "the read checks its terms");
}

/// Every refusal names its field; a field no ambience has is refused by its name.
#[test]
fn a_bad_ambience_is_refused_by_its_field() {
    let cases = [
        (FIREFLIES.replace(r#""fireflies""#, r#""""#), "`effect`"),
        (FIREFLIES.replace("motes: 300", "motes: 0"), "`motes`"),
        (FIREFLIES.replace("motes: 300", "motes: 5000"), "`motes`"),
        (FIREFLIES.replace("from: 19.5", "from: 25.0"), "`hours`"),
        (FIREFLIES.replace("to: 5.0", "to: 19.5"), "`hours`"),
        (FIREFLIES.replace("[Rain, Snow, Hail]", "[Rain, Snow, Rain]"), "`shuns[2]`"),
        (FIREFLIES.replace("reach: 12.0", "reach: -1.0"), "`reach`"),
        (FIREFLIES.replace("reach: 12.0", "reach: 300.0"), "`reach`"),
        (FIREFLIES.replace("reach: 12.0", "reach: NaN"), "`reach`"),
    ];
    for (text, field) in cases {
        let message = Ambience::parse(&text).expect_err(field).to_string();
        assert!(message.contains(field), "`{message}` must name {field}");
    }
    let message = Ambience::parse(&FIREFLIES.replace("reach: 12.0", "reach: 12.0, colour: 1.0"))
        .expect_err("unknown")
        .to_string();
    assert!(message.contains("colour"), "{message}");
    assert!(Ambience::parse(&FIREFLIES.replace("Hail", "Sleet")).is_err(), "nor a weather that doesn't fall");
    // A window of no hours is refused in the ambience's words, not the sounds' it shares the check with.
    let message =
        Ambience::parse(&FIREFLIES.replace("to: 5.0", "to: 19.5")).expect_err("no window").to_string();
    assert!(message.contains("leave `hours` out for motes all day"), "{message}");
    assert!(!message.contains("sound"), "{message}");
}

/// Its hours and the weathers it shuns say when it plays.
#[test]
fn it_plays_in_its_hours_and_not_in_what_it_shuns() {
    let fireflies = Ambience::parse(FIREFLIES).expect("a good document");
    let dry = |_| false;
    let raining = |falling| falling == Falling::Rain;
    let dusty = |falling| falling == Falling::Dust;
    assert!(fireflies.plays(22.0, dry) && fireflies.plays(2.0, dry));
    assert!(!fireflies.plays(12.0, dry), "not by day");
    assert!(!fireflies.plays(22.0, raining), "not in the rain");
    assert!(fireflies.plays(22.0, dusty), "dust it doesn't shun");
    let always = Ambience { hours: None, shuns: Vec::new(), ..fireflies };
    assert!(always.plays(12.0, raining));
}

/// A zone's document names its own and its volumes' by ID, each once, and no more than [`MAX_KINDS`]: the field
/// past them is refused.
#[test]
fn a_zone_names_at_most_sixteen_ambiences() {
    let volume = |index: usize| {
        format!(
            r#"(id: "v{index}", name: "v{index}", position: (0.0, 0.0, 0.0), shape: Sphere(radius: 2.0), look: "cave.ron", blend: 1.0, ambience: Some("{:08x}-0000-4000-8000-000000000000"))"#,
            index + 1
        )
    };
    let zone = |own: &str, count: usize| {
        let volumes: Vec<String> = (0..count).map(volume).collect();
        ZoneDocument::from_ron(&format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 32.0), {own}volumes: [{}]))"#,
            volumes.join(", ")
        ))
    };
    let read =
        zone(r#"ambience: Some("00000002-0000-4000-8000-000000000000"), "#, 3).expect("a good document");
    let named: Vec<String> = read.named_ambience().into_iter().map(|(field, _)| field).collect();
    assert_eq!(
        named,
        ["ambience", "volumes[0].ambience", "volumes[2].ambience"],
        "the second volume's is the zone's"
    );
    let text = sapphire_serialize::to_ron(&zone("", 0).expect("none")).expect("writes");
    assert!(!text.contains("ambience"), "{text}");
    zone("", MAX_KINDS).expect("sixteen");
    let message = zone("", MAX_KINDS + 1).expect_err("seventeen").to_string();
    assert!(message.contains("volumes[16].ambience") && message.contains("16 ambiences"), "{message}");
}
