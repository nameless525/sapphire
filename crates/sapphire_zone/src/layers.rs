//! A zone's layers (M6 T8b): `.zonelayer.ron` documents, each holding more of a zone's placements, instances and
//! lights, which the zone names in its `layers` by paths from its own directory. A cook appends each layer's lists to
//! the zone's own in `layers`' order, list by list ([`ZoneDocument::with_layers`]), so a zone split into layers by
//! runs of its lists cooks to what it did as one file. A team dressing one place edits its layer, and a team
//! dressing another edits another, so their branches meet in no file.
//!
//! ```ron
//! (
//!     type: "sapphire::zone::ZoneLayer",
//!     version: 1,
//!     data: (
//!         placements: [(id: "3fa91c07", prefab: "1ff3290e-5fa9-4f61-b891-2ca6d76b285f", at: (4.0, 0.0, -9.0), colliders: ["crate_0"])],
//!         lights: [(id: "e0a4f6b9", position: (0.3, 2.4, -35.4), color: (1.0, 0.7, 0.4), intensity: 6.0, range: 9.0, at_night: true)],
//!     ),
//! )
//! ```
//!
//! A layer holds nothing else, and a field it doesn't know is refused, as a zone's is. Its entries are a zone's
//! entries: each has an ID unique across the zone and every one of its layers (the [`ids`] module), and
//! a placement or an instance names the zone's colliders as one in the zone does. A layer has no colliders, day or
//! anything else of its own, and nothing but its zone reads it: it's no asset kind, and a cook reads it by the
//! zone's path, as it reads the zone's `day`.

use std::collections::BTreeMap;

use bevy_reflect::Reflect;
use sapphire_reflect::{Decoder, VersionError, Versioned};
use serde::{Deserialize, Serialize};

use crate::document::{Instance, Light, Placement, ZoneDocument, ZoneError, check_dressing, check_path};
use crate::ids::{self, IdList};

/// What a layer's file name ends with, in any case.
pub const LAYER_SUFFIX: &str = ".zonelayer.ron";

/// Whether a file named `name` is a zone's layer: it ends with [`LAYER_SUFFIX`], in any case, as the editor knows
/// one by.
#[must_use]
pub fn is_layer_file(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(LAYER_SUFFIX)
}

/// A zone's layer (see the [module docs](self)).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct ZoneLayer {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub placements: Vec<Placement>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub instances: Vec<Instance>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lights: Vec<Light>,
}

impl Versioned for ZoneLayer {
    /// 1: M6 T8b.
    const VERSION: u32 = 1;

    fn upgrade<D: Decoder>(version: u32, _data: D) -> Result<Self, VersionError<D::Error>> {
        Err(VersionError::TooOld { found: version, oldest: Self::VERSION })
    }
}

impl ZoneLayer {
    /// The lists a layer holds, in a zone's order.
    pub const LISTS: [IdList; 3] = [IdList::Placements, IdList::Instances, IdList::Lights];

    /// Reads a layer from RON text and checks it.
    pub fn from_ron(text: &str) -> Result<Self, ZoneError> {
        let layer: Self = sapphire_serialize::from_ron(text).map_err(Box::new)?;
        layer.check()?;
        Ok(layer)
    }

    /// Checks everything that needs no zone, naming the field: its entries as a zone checks its own, their IDs
    /// unique among themselves. Whether its zone names the colliders its entries name, and whether its IDs are
    /// unique across the zone, are [`ZoneDocument::with_layers`]' to say.
    pub fn check(&self) -> Result<(), ZoneError> {
        self.check_with(true)
    }

    /// [`Self::check`], as a layer of a zone that names its colliders or not.
    fn check_with(&self, colliders: bool) -> Result<(), ZoneError> {
        ids::check_ids(self.ids())?;
        check_dressing(&self.placements, &self.instances, &self.lights, colliders)
    }

    /// Every entry's ID, by its list and its place there, in the document's order.
    pub fn ids(&self) -> impl Iterator<Item = (IdList, usize, &str)> {
        fn of<'a>(
            list: IdList,
            ids: impl Iterator<Item = &'a String>,
        ) -> impl Iterator<Item = (IdList, usize, &'a str)> {
            ids.enumerate().map(move |(at, id)| (list, at, id.as_str()))
        }
        of(IdList::Placements, self.placements.iter().map(|entry| &entry.id))
            .chain(of(IdList::Instances, self.instances.iter().map(|entry| &entry.id)))
            .chain(of(IdList::Lights, self.lights.iter().map(|entry| &entry.id)))
    }

    /// Whether some entry of the layer is called `id`.
    #[must_use]
    pub fn has_id(&self, id: &str) -> bool {
        self.ids().any(|(_, _, taken)| taken == id)
    }

    /// Whether it holds nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.placements.is_empty() && self.instances.is_empty() && self.lights.is_empty()
    }
}

impl ZoneDocument {
    /// The zone whole (M6 T8b), each layer its `layers` name read by `text_of`, which is given the name as the zone
    /// writes it (a path from the zone's directory) and gives the layer's text, or why it has none; then
    /// [`Self::with_layers`]. What a tool that reads a zone from its file, like the editor's browser, reads it by,
    /// so it sees what the cook does; the cook reads its layers itself, keeping each one's parse. Refused by the
    /// field that names the layer that can't be read, or doesn't read as one.
    pub fn read_whole(
        self,
        mut text_of: impl FnMut(&str) -> Result<String, String>,
    ) -> Result<Self, ZoneError> {
        let layers = (self.layers.iter().enumerate())
            .map(|(at, named)| {
                let field = format!("layers[{at}]");
                let text = text_of(named).map_err(|why| {
                    ZoneError::invalid(field.clone(), format!("{named:?} can't be read: {why}"))
                })?;
                ZoneLayer::from_ron(&text).map_err(|error| {
                    ZoneError::invalid(field, format!("{named:?} doesn't read as a layer: {error}"))
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.with_layers(layers)
    }

    /// The zone whole (M6 T8b): its own placements, instances and lights, then each of `layers`' in turn, appended
    /// list by list, and checked as one zone. `layers` are what its `layers` name, read, in that order; `layers`
    /// stays, naming what the lists were taken from. Refused by the field of the zone's that names the layer
    /// (`layers[1]`), saying the layer's own field: a layer whose entries a zone would refuse, one naming colliders
    /// in a zone that names none, and an ID another entry of the zone or of a layer has.
    pub fn with_layers(mut self, layers: Vec<ZoneLayer>) -> Result<Self, ZoneError> {
        if layers.len() != self.layers.len() {
            let problem = format!("{} layers read for the {} it names", layers.len(), self.layers.len());
            return Err(ZoneError::invalid("layers", problem));
        }
        let colliders = self.colliders.is_some();
        // Where each ID is: the zone's own (`None`) or a layer's, its list and its place.
        let mut seen: BTreeMap<String, (Option<usize>, IdList, usize)> =
            self.ids().map(|(list, index, id)| (id.to_owned(), (None, list, index))).collect();
        for (at, layer) in layers.iter().enumerate() {
            let field = format!("layers[{at}]");
            let named = &self.layers[at];
            layer
                .check_with(colliders)
                .map_err(|error| ZoneError::invalid(field.clone(), format!("{named:?}: {error}")))?;
            for (list, index, id) in layer.ids() {
                if let Some((other, other_list, other_index)) =
                    seen.insert(id.to_owned(), (Some(at), list, index))
                {
                    let other = match other {
                        None => format!("the zone's `{}[{other_index}]`", other_list.field()),
                        Some(layer) => {
                            format!("{:?}'s `{}[{other_index}]`", self.layers[layer], other_list.field())
                        }
                    };
                    let problem = format!(
                        "{named:?}: `{}[{index}].id`: `{id}` is the ID of {other} too, and an ID names one thing \
                         in a zone and its layers: rename one",
                        list.field()
                    );
                    return Err(ZoneError::invalid(field, problem));
                }
            }
        }
        for layer in layers {
            self.placements.extend(layer.placements);
            self.instances.extend(layer.instances);
            self.lights.extend(layer.lights);
        }
        self.check()?;
        Ok(self)
    }
}

/// Whether a zone's `layers` name layers, each once, naming the field of the first that doesn't: a relative path to a
/// `.zonelayer.ron`. Two paths whose parts come to one path from the zone's directory, `.` and `..` walked, name it
/// twice: all a document alone can tell. Two that reach one file another way, by a link or by case on a file system
/// that ignores it, are the cook's to refuse, which reads the files.
pub(crate) fn check_paths(layers: &[String]) -> Result<(), ZoneError> {
    let mut seen: BTreeMap<Vec<&str>, usize> = BTreeMap::new();
    for (index, path) in layers.iter().enumerate() {
        let field = format!("layers[{index}]");
        check_path(path).map_err(|problem| ZoneError::invalid(field.clone(), problem))?;
        let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
        if !is_layer_file(name) {
            let problem = format!("{path:?} isn't a layer: a layer's file ends with `{LAYER_SUFFIX}`");
            return Err(ZoneError::invalid(field, problem));
        }
        if let Some(first) = seen.insert(lexical(path), index) {
            let problem = format!("{path:?} is `layers[{first}]` too: a zone names a layer once");
            return Err(ZoneError::invalid(field, problem));
        }
    }
    Ok(())
}

/// `path`'s parts as a file system would walk them from the zone's directory, `.` and empty parts left out and each
/// `..` taking back the part before it, if there's one: what two paths to one file share.
fn lexical(path: &str) -> Vec<&str> {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    const PREFAB: &str = "1ff3290e-5fa9-4f61-b891-2ca6d76b285f";
    const COLLIDERS: &str = "0aec06e8-ef8a-4f60-8dce-1e159cc277fa";

    fn zone(data: &str) -> Result<ZoneDocument, ZoneError> {
        ZoneDocument::from_ron(&format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 32.0), {data}))"#
        ))
    }

    fn layer(data: &str) -> Result<ZoneLayer, ZoneError> {
        ZoneLayer::from_ron(&format!(r#"(type: "sapphire::zone::ZoneLayer", version: 1, data: ({data}))"#))
    }

    fn placement(id: &str, x: f32) -> String {
        format!(r#"(id: "{id}", prefab: "{PREFAB}", at: ({x:?}, 0.0, 0.0))"#)
    }

    fn light(id: &str) -> String {
        format!(
            r#"(id: "{id}", position: (0.0, 2.0, 0.0), color: (1.0, 1.0, 1.0), intensity: 1.0, range: 4.0)"#
        )
    }

    /// A zone read whole reads each layer by its name and appends it; one that can't be read is refused by the field
    /// naming it.
    #[test]
    fn a_zone_read_whole_reads_each_layer_by_its_name() {
        let own =
            zone(&format!(r#"placements: [{}], layers: ["dressing.zonelayer.ron"]"#, placement("a", 1.0)));
        let own = own.expect("reads");
        let text = format!(
            r#"(type: "sapphire::zone::ZoneLayer", version: 1, data: (placements: [{}]))"#,
            placement("b", 2.0)
        );
        let mut asked = Vec::new();
        let whole = (own.clone())
            .read_whole(|named| {
                asked.push(named.to_owned());
                Ok(text.clone())
            })
            .expect("reads whole");
        assert_eq!(asked, ["dressing.zonelayer.ron"]);
        let ids: Vec<&str> = whole.placements.iter().map(|placement| placement.id.as_str()).collect();
        assert_eq!(ids, ["a", "b"]);
        let refused = own.read_whole(|_| Err("no such file".to_owned())).expect_err("unread");
        assert!(refused.to_string().contains("`layers[0]`") && refused.to_string().contains("no such file"));
    }

    /// A zone's lists, then each layer's in `layers`' order, list by list: so a zone split into runs of its lists
    /// comes back whole, and `layers` stays.
    #[test]
    fn a_zone_with_its_layers_appends_their_lists_in_order() {
        let whole = zone(&format!(
            "placements: [{}, {}, {}], lights: [{}, {}]",
            placement("a", 1.0),
            placement("b", 2.0),
            placement("c", 3.0),
            light("l0"),
            light("l1"),
        ))
        .expect("reads");
        let split = zone(&format!(
            r#"placements: [{}], layers: ["dressing/one.zonelayer.ron", "two.ZoneLayer.ron"]"#,
            placement("a", 1.0)
        ))
        .expect("reads");
        let one = layer(&format!("placements: [{}], lights: [{}]", placement("b", 2.0), light("l0")))
            .expect("reads");
        let two = layer(&format!("placements: [{}], lights: [{}]", placement("c", 3.0), light("l1")))
            .expect("reads");
        let merged = split.clone().with_layers(vec![one, two]).expect("merges");
        assert_eq!(merged.layers, split.layers);
        assert_eq!(ZoneDocument { layers: Vec::new(), ..merged }, whole);

        let none = whole.clone().with_layers(Vec::new()).expect("a zone with no layers is itself");
        assert_eq!(none, whole);
        let short = split.with_layers(Vec::new()).expect_err("two named, none read").to_string();
        assert!(short.starts_with("`layers`:"), "{short}");
    }

    /// Each refusal names the zone's field of the layer and the layer's own field in its message.
    #[test]
    fn a_layer_is_refused_by_the_zones_field_naming_its_own() {
        let refused = |zone_data: &str, layers: Vec<ZoneLayer>| {
            zone(zone_data).expect("reads").with_layers(layers).expect_err("refused").to_string()
        };
        // An ID the zone's own entry has.
        let message = refused(
            &format!(r#"lights: [{}], layers: ["a.zonelayer.ron"]"#, light("taken")),
            vec![layer(&format!("placements: [{}]", placement("taken", 0.0))).expect("reads")],
        );
        assert!(
            message.starts_with("`layers[0]`: \"a.zonelayer.ron\": `placements[0].id`: `taken`"),
            "{message}"
        );
        assert!(message.contains("the zone's `lights[0]`"), "{message}");
        // An ID another layer's entry has.
        let message = refused(
            r#"layers: ["a.zonelayer.ron", "b.zonelayer.ron"]"#,
            vec![
                layer(&format!("lights: [{}]", light("twice"))).expect("reads"),
                layer(&format!("lights: [{}]", light("twice"))).expect("reads"),
            ],
        );
        assert!(message.starts_with("`layers[1]`: \"b.zonelayer.ron\": `lights[0].id`"), "{message}");
        assert!(message.contains("\"a.zonelayer.ron\"'s `lights[0]`"), "{message}");
        // A placement naming colliders in a zone that names none.
        let named = format!(r#"(id: "p", prefab: "{PREFAB}", colliders: ["crate_0"])"#);
        let message = refused(
            r#"layers: ["a.zonelayer.ron"]"#,
            vec![layer(&format!("placements: [{named}]")).expect("a layer alone may name colliders")],
        );
        assert!(
            message.starts_with("`layers[0]`: \"a.zonelayer.ron\": `placements[0].colliders`"),
            "{message}"
        );
        let with_colliders = zone(&format!(r#"colliders: Some("{COLLIDERS}"), layers: ["a.zonelayer.ron"]"#))
            .expect("reads")
            .with_layers(vec![layer(&format!("placements: [{named}]")).expect("reads")]);
        assert_eq!(with_colliders.expect("held").placements.len(), 1);
    }

    /// A layer alone is checked as a zone's entries are, its IDs among themselves, and holds nothing but its three
    /// lists.
    #[test]
    fn a_layer_alone_is_checked_by_its_fields() {
        let message = layer(&format!("placements: [{}, {}]", placement("a", 0.0), placement("a", 1.0)))
            .expect_err("an ID twice")
            .to_string();
        assert!(message.starts_with("`placements[1].id`"), "{message}");
        let message = layer(r#"lights: [(id: "l", position: (0.0, 2.0, 0.0), color: (1.0, 1.0, 1.0), intensity: -1.0, range: 4.0)]"#)
            .expect_err("a light with no intensity")
            .to_string();
        assert!(message.starts_with("`lights[0].intensity`"), "{message}");
        let message = layer(r#"spawners: []"#).expect_err("not a layer's").to_string();
        assert!(message.contains("spawners"), "{message}");
        let empty = layer("").expect("an empty layer reads");
        assert!(empty.is_empty());
        let text = sapphire_serialize::to_ron(&empty).expect("writes");
        assert_eq!(ZoneLayer::from_ron(&text).expect("reads back"), empty);
    }

    /// A zone's `layers` are relative paths to `.zonelayer.ron` files, each named once however it's spelled.
    #[test]
    fn a_zones_layers_are_layers_each_named_once() {
        for (layers, field, says) in [
            (r#"["/abs/a.zonelayer.ron"]"#, "layers[0]", "isn't a path from the document's directory"),
            (r#"["a.zone.ron"]"#, "layers[0]", "isn't a layer"),
            (r#"["a.zonelayer.ron", "x/../a.zonelayer.ron"]"#, "layers[1]", "is `layers[0]` too"),
            (r#"["d/a.zonelayer.ron", "./d//a.zonelayer.ron"]"#, "layers[1]", "is `layers[0]` too"),
        ] {
            let message = zone(&format!("layers: {layers}")).expect_err(layers).to_string();
            assert!(message.starts_with(&format!("`{field}`")), "{layers}: {message}");
            assert!(message.contains(says), "{layers}: {message}");
        }
        zone(r#"layers: ["a.zonelayer.ron", "../a.zonelayer.ron", "d/a.zonelayer.ron"]"#)
            .expect("three files");
        assert!(is_layer_file("Town.ZONELAYER.RON"));
        assert!(!is_layer_file("town.zonelayer.ron.meta"));
    }
}
