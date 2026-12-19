//! Values as RON: what a splice writes, what a change record keeps, and back.
//!
//! Every type in a document says `#[reflect(Serialize, Deserialize)]`, so a value here goes through its own
//! serde: a field left out, renamed or written as a tuple comes out as the file's parser reads it.

use bevy_reflect::serde::{TypedReflectDeserializer, TypedReflectSerializer};
use bevy_reflect::{PartialReflect, TypeRegistration, TypeRegistry};
use ron::extensions::Extensions;
use ron::ser::PrettyConfig;

use crate::layout;
use crate::text::{Node, scan};

/// How long a new value may be and stay on one line: as long as the lines people wrote in these files.
const ONE_LINE: usize = 96;

/// A value that can't be written or read. A type that isn't registered, most likely: a bug here.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ValueTextError(pub String);

fn options(implicit_some: bool) -> ron::Options {
    let options = ron::Options::default();
    if implicit_some { options.with_default_extension(Extensions::IMPLICIT_SOME) } else { options }
}

fn one_line() -> PrettyConfig {
    PrettyConfig::new().depth_limit(0).separator(" ")
}

/// The one way a value is written, whatever a file says: how a guard keeps it, and how two values
/// are told apart. Unlike `==`, it tells 0.0 from -0.0 and calls `NaN` itself.
pub fn canonical(value: &dyn PartialReflect, registry: &TypeRegistry) -> Result<String, ValueTextError> {
    let serializer = TypedReflectSerializer::new(value, registry);
    options(false)
        .to_string_pretty(&serializer, one_line())
        .map_err(|error| ValueTextError(error.to_string()))
}

/// How a value goes into a file.
#[derive(Clone, Copy, Debug)]
pub struct Style<'a> {
    /// Whether this file leaves `Some(..)` out.
    pub implicit_some: bool,
    /// The file's newline.
    pub newline: &'a str,
    /// The indent of the line the value starts on.
    pub indent: &'a str,
}

/// A new value as a person would write it there: on one line if it's short, and if it isn't, a line for
/// each field, under `style.indent`. It leaves out what a person leaves out: every field its type reads back
/// the same without.
pub fn styled(
    value: &dyn PartialReflect,
    registry: &TypeRegistry,
    style: Style<'_>,
) -> Result<String, ValueTextError> {
    let registration = value.get_represented_type_info().and_then(|info| registry.get(info.type_id()));
    let written = |config: PrettyConfig| -> Result<String, ValueTextError> {
        let serializer = TypedReflectSerializer::new(value, registry);
        options(style.implicit_some)
            .to_string_pretty(&serializer, config)
            .map_err(|error| ValueTextError(error.to_string()))
    };
    let mut one = written(one_line())?;
    let mut omitted = Vec::new();
    // No written field without a colon. Scalars and many tuples need no default trials.
    if one.contains(':')
        && let Some(registration) = registration
    {
        one = without_defaults(one, registration, registry, &mut omitted);
    }
    if one.len() <= ONE_LINE {
        return Ok(one);
    }
    let mut lines = written(PrettyConfig::new().new_line(style.newline.to_owned()).indentor("    "))?;
    if let Some(registration) = registration
        && !omitted.is_empty()
        && let Some(candidate) = omit_fields(&lines, &omitted)
        && let Ok(checked) = read(&candidate, registration, registry)
        && canonical(checked.as_ref(), registry)? == canonical(value, registry)?
    {
        lines = candidate;
    }
    // RON writes a string's newlines as escapes, so a newline here is always the layout's.
    Ok(lines.replace(style.newline, &format!("{}{}", style.newline, style.indent)))
}

/// `text` without the fields it can go without: tried one at a time, last first, and kept out only if the
/// type's own parser reads the same value. What's a default is the parser's to say, and reflection can't
/// see `#[serde(default)]`.
fn without_defaults(
    mut text: String,
    registration: &TypeRegistration,
    registry: &TypeRegistry,
    omitted: &mut Vec<usize>,
) -> String {
    let same_as = |candidate: &str, whole: &str| {
        read(candidate, registration, registry)
            .and_then(|value| canonical(value.as_ref(), registry))
            .is_ok_and(|value| value == whole)
    };
    let Ok(whole) = read(&text, registration, registry).and_then(|value| canonical(value.as_ref(), registry))
    else {
        return text;
    };
    let mut before = usize::MAX;
    loop {
        let Ok(tree) = scan(&text) else { return text };
        let mut fields = Vec::new();
        written_fields(&tree, &mut fields);
        let mut changed = false;
        for (index, next) in fields.into_iter().enumerate().rev() {
            if next.start >= before {
                continue;
            }
            before = next.start;
            let removal = layout::removal(&text, next.start, next.end, next.previous_end);
            if let Some(candidate) = layout::apply(&text, &[removal])
                && same_as(&candidate, &whole)
            {
                omitted.push(index);
                text = candidate;
                changed = true;
                // A successful removal invalidates byte spans. Rejected trials leave every remaining
                // span intact, so they can reuse this scan in the same last-field-first order.
                break;
            }
        }
        if !changed {
            return text;
        }
    }
}

/// The compact and multiline forms write the same fields in the same order.
/// Removing them last first keeps every earlier index valid. A parent removed
/// after its children already includes their lines, so omit just the parent.
fn omit_fields(text: &str, omitted: &[usize]) -> Option<String> {
    let mut fields = Vec::new();
    written_fields(&scan(text).ok()?, &mut fields);
    let mut splices = Vec::new();
    let mut past = 0;
    for &index in omitted.iter().rev() {
        let next = fields.get(index)?;
        if next.start >= past {
            let removal = layout::removal(text, next.start, next.end, next.previous_end);
            past = removal.range.end;
            splices.push(removal);
        }
    }
    layout::apply(text, &splices)
}

struct WrittenField {
    start: usize,
    end: usize,
    previous_end: Option<usize>,
}

/// Fields in source order: each parent precedes its children, and siblings keep their written order.
fn written_fields(node: &Node, out: &mut Vec<WrittenField>) {
    let mut previous_end = None;
    for field in node.fields() {
        out.push(WrittenField { start: field.start, end: field.value.span.end, previous_end });
        previous_end = Some(field.value.span.end);
        written_fields(&field.value, out);
    }
    for item in node.items() {
        written_fields(item, out);
    }
}

/// Reads `text` as a value of the registered type.
pub fn read(
    text: &str,
    registration: &TypeRegistration,
    registry: &TypeRegistry,
) -> Result<Box<dyn PartialReflect>, ValueTextError> {
    let seed = TypedReflectDeserializer::new(registration, registry);
    options(true).from_str_seed(text, seed).map_err(|error| ValueTextError(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_reflect::{Reflect, ReflectDeserialize, ReflectSerialize};
    use serde::{Deserialize, Serialize};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TRIALS: AtomicUsize = AtomicUsize::new(0);

    fn counted<'de, D: serde::Deserializer<'de>>(de: D) -> Result<String, D::Error> {
        TRIALS.fetch_add(1, Ordering::Relaxed);
        String::deserialize(de)
    }

    #[derive(Debug, PartialEq, Reflect, Serialize, Deserialize)]
    #[reflect(Serialize, Deserialize)]
    struct Example {
        #[serde(deserialize_with = "counted")]
        text: String,
        #[serde(default)]
        width: u32,
        #[serde(default)]
        height: u32,
    }

    #[test]
    fn multiline_reuses_the_compact_omissions_with_one_final_check() {
        let registry = crate::registry_of::<Example>();
        let check = |n| {
            let value = Example { text: "x".repeat(n), width: 0, height: 0 };
            let style = Style { implicit_some: true, newline: "\n", indent: " " };
            TRIALS.store(0, Ordering::Relaxed);
            let text = styled(&value, &registry, style).expect("write");
            let trials = TRIALS.load(Ordering::Relaxed);
            assert!(!text.contains("width") && !text.contains("height"), "{text}");
            assert_eq!(ron::from_str::<Example>(&text).expect("read"), value);
            trials
        };
        assert_eq!(check(120), check(10) + 1);
    }
}
