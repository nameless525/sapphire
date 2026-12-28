//! The reflection walker: following a [`PropertyPath`] through a value, and through the text beside it.
//!
//! A value and its text have two shapes, and [`place`] and [`agreement`] are where they meet. Serde decides
//! the text's: a field can go by another name there ([`SerdeName`]), a wrapper may not be written at all
//! ([`Transparent`]), nor an untagged enum's variant ([`Untagged`]), a struct like `Vec3` is written as a tuple,
//! and an `Option` may or may not say `Some`.
//! A rule this gets wrong fails [`agreement`] when a document opens, naming the path, and that document
//! reads only: nothing here guesses at a file.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Range;

use bevy_reflect::enums::{StructVariantInfo, VariantInfo, VariantType};
use bevy_reflect::list::List;
use bevy_reflect::{PartialReflect, ReflectFromReflect, ReflectMut, ReflectRef, TypeInfo, TypeRegistry};
use sapphire_reflect::{SerdeName, Transparent, Untagged};

use crate::path::{PropertyPath, Step};
use crate::text::{Kind, Node};

/// A path that leads nowhere in a value.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("nothing at `{path}`: `{stopped_at}` has no such step")]
pub struct NoSuchPath {
    pub path: String,
    pub stopped_at: String,
}

/// Whether `value` is an `Option`, which a path and a text both treat as more than an enum.
#[must_use]
pub fn is_option(value: &dyn PartialReflect) -> bool {
    value
        .get_represented_type_info()
        .is_some_and(|info| info.type_path().starts_with("core::option::Option<"))
}

/// Whether `value` is an `Option` holding nothing.
#[must_use]
pub fn is_none(value: &dyn PartialReflect) -> bool {
    is_option(value) && variant(value) == Some("None")
}

/// What `value` holds, past wrappers the text doesn't write.
#[must_use]
pub fn through(value: &dyn PartialReflect) -> &dyn PartialReflect {
    if !is_transparent(value) {
        return value;
    }
    let inner = match value.reflect_ref() {
        ReflectRef::TupleStruct(wrapper) => wrapper.field(0),
        ReflectRef::Enum(variant) => variant.field_at(0),
        _ => None,
    };
    inner.map_or(value, through)
}

fn through_mut(value: &mut dyn PartialReflect) -> &mut dyn PartialReflect {
    if !is_transparent(value) {
        return value;
    }
    let inner = match value.reflect_mut() {
        ReflectMut::TupleStruct(wrapper) => wrapper.field_mut(0),
        ReflectMut::Enum(variant) => variant.field_at_mut(0),
        _ => unreachable!("only a tuple struct or an untagged enum is transparent"),
    };
    through_mut(inner.expect("a transparent wrapper holds one field"))
}

/// Whether the text writes `value`'s one field in its place: a [`Transparent`] wrapper, or a variant of an
/// [`Untagged`] enum, whose variants each hold one value.
fn is_transparent(value: &dyn PartialReflect) -> bool {
    match value.get_represented_type_info() {
        Some(TypeInfo::TupleStruct(info)) => info.has_attribute::<Transparent>(),
        Some(TypeInfo::Enum(info)) if info.has_attribute::<Untagged>() => {
            matches!(value.reflect_ref(), ReflectRef::Enum(variant) if variant.field_len() == 1)
        }
        _ => false,
    }
}

/// The name of the variant `value` is in, if it's an enum.
#[must_use]
pub fn variant(value: &dyn PartialReflect) -> Option<&str> {
    match value.reflect_ref() {
        ReflectRef::Enum(value) => Some(value.variant_name()),
        _ => None,
    }
}

/// What a value is made of.
pub enum Shape<'v> {
    /// A struct's fields, or a struct variant's.
    Fields(Vec<FieldOf<'v>>),
    /// A list's, array's or tuple's items, or a tuple variant's.
    Items(Vec<&'v dyn PartialReflect>),
    /// A number, a string, a unit variant: nothing below it a path can step to.
    Leaf,
}

/// A field, under both its names.
pub struct FieldOf<'v> {
    /// As the type calls it, and as a path does.
    pub name: Cow<'v, str>,
    /// As the text does.
    pub written: Cow<'v, str>,
    pub value: &'v dyn PartialReflect,
}

/// What `value` is made of, past wrappers the text doesn't write.
#[must_use]
pub fn shape(value: &dyn PartialReflect) -> Shape<'_> {
    let value = through(value);
    match value.reflect_ref() {
        ReflectRef::Struct(fields) => Shape::Fields(
            (0..fields.field_len())
                .filter_map(|at| {
                    let name = fields.name_at(at)?;
                    let written = written_name(value, name);
                    Some(FieldOf {
                        name: Cow::Borrowed(name),
                        written: Cow::Borrowed(written),
                        value: through(fields.field_at(at)?),
                    })
                })
                .collect(),
        ),
        ReflectRef::TupleStruct(items) => Shape::Items(items.iter_fields().map(through).collect()),
        ReflectRef::Tuple(items) => Shape::Items(items.iter_fields().map(through).collect()),
        ReflectRef::List(items) => Shape::Items(items.iter().map(through).collect()),
        ReflectRef::Array(items) => Shape::Items(items.iter().map(through).collect()),
        ReflectRef::Enum(variant) => match variant.variant_type() {
            VariantType::Struct => Shape::Fields(
                variant
                    .iter_fields()
                    .filter_map(|field| {
                        let name = field.name()?;
                        Some(FieldOf {
                            name: Cow::Borrowed(name),
                            written: Cow::Borrowed(written_name(value, name)),
                            value: through(field.value()),
                        })
                    })
                    .collect(),
            ),
            VariantType::Tuple => {
                Shape::Items(variant.iter_fields().map(|field| through(field.value())).collect())
            }
            VariantType::Unit => Shape::Leaf,
        },
        _ => Shape::Leaf,
    }
}

/// Reflected field metadata for the active struct variant.
fn struct_variant(value: &dyn PartialReflect) -> Option<&'static StructVariantInfo> {
    let TypeInfo::Enum(info) = value.get_represented_type_info()? else { return None };
    let ReflectRef::Enum(variant) = value.reflect_ref() else { return None };
    let VariantInfo::Struct(fields) = info.variant(variant.variant_name())? else { return None };
    Some(fields)
}

/// What the text calls a struct or struct variant's field.
pub fn written_name<'n>(value: &dyn PartialReflect, name: &'n str) -> &'n str {
    let field = match value.get_represented_type_info() {
        Some(TypeInfo::Struct(info)) => info.field(name),
        _ => struct_variant(value).and_then(|info| info.field(name)),
    };
    field.and_then(|field| field.get_attribute::<SerdeName>()).map_or(name, |renamed| renamed.0)
}

/// What a path calls an entry, if it can: a struct's `id` that's a string, or else its `name` (a zone's
/// placements have IDs, M6 T8a, and an atmosphere volume has both, its ID being what stays put when it's renamed).
#[must_use]
pub fn name_of(entry: &dyn PartialReflect) -> Option<&str> {
    let entry = through(entry);
    if let Some(place) = entry.try_downcast_ref::<crate::graph_layout::NodePlace>() {
        return Some(&place.node);
    }
    let ReflectRef::Struct(fields) = entry.reflect_ref() else { return None };
    let text = |field: &str| fields.field(field)?.try_downcast_ref::<String>().map(String::as_str);
    text("id").or_else(|| text("name"))
}

thread_local! {
    /// Entries keyed steps have looked at on this thread: see [`key_steps`].
    static KEY_STEPS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many entries keyed steps have looked at on this thread to find the one each names (M6 T12): a keyed step is
/// linear in its list, so this is what a district's thousands of entries cost a walk. It only grows: a caller
/// reads it before and after the work it counts.
#[must_use]
pub fn key_steps() -> u64 {
    KEY_STEPS.with(std::cell::Cell::get)
}

/// Counts `entries` looked at by a keyed step.
pub(crate) fn count_key_steps(entries: usize) {
    KEY_STEPS.with(|steps| steps.set(steps.get() + entries as u64));
}

/// The place of the one entry called `key`. `None` if none is, or more than one.
fn place_of_key(list: &dyn List, key: &str) -> Option<usize> {
    count_key_steps(list.len());
    let mut found = None;
    for (at, entry) in list.iter().enumerate() {
        if name_of(entry) == Some(key) {
            if found.is_some() {
                return None;
            }
            found = Some(at);
        }
    }
    found
}

/// Where each keyed entry of one value's lists is, made a list at a time as a walk first steps into it (M6 T12):
/// what many walks through the same long lists take, each finding its entry by its key at once where a keyed step
/// alone looks through the whole list. A district's Properties pane walks every one of its tens of thousands of
/// properties, each through a list of thousands. It answers for the value it was first used on: one for another
/// value, or for this one after an edit, is a new index.
#[derive(Debug, Default)]
pub struct KeyIndex {
    /// Each list's entries by their keys, by the list's path: `None` for a key two entries share, which finds none,
    /// as a keyed step does.
    lists: std::collections::HashMap<PropertyPath, std::collections::HashMap<String, Option<usize>>>,
}

impl KeyIndex {
    /// What's at `path` in `root`, as [`get`] finds it.
    pub fn get<'v>(
        &mut self,
        root: &'v dyn PartialReflect,
        path: &PropertyPath,
    ) -> Result<&'v dyn PartialReflect, NoSuchPath> {
        self.walk(root, path).map(|(at, _)| at)
    }

    /// `path` with each keyed step its entry's place, as [`positional`] has it.
    pub fn positional(
        &mut self,
        root: &dyn PartialReflect,
        path: &PropertyPath,
    ) -> Result<PropertyPath, NoSuchPath> {
        self.walk(root, path).map(|(_, plain)| plain)
    }

    fn walk<'v>(
        &mut self,
        root: &'v dyn PartialReflect,
        path: &PropertyPath,
    ) -> Result<(&'v dyn PartialReflect, PropertyPath), NoSuchPath> {
        let mut at = root;
        let mut plain = path.prefix(0);
        for (taken, step) in path.steps().iter().enumerate() {
            let (next, step) = match (through(at).reflect_ref(), step) {
                (ReflectRef::List(items), Step::Key(key)) => {
                    let keys = self.lists.entry(path.prefix(taken)).or_insert_with(|| {
                        count_key_steps(items.len());
                        let mut keys = std::collections::HashMap::new();
                        for (place, entry) in items.iter().enumerate() {
                            if let Some(name) = name_of(entry) {
                                keys.entry(name.to_owned())
                                    .and_modify(|found: &mut Option<usize>| *found = None)
                                    .or_insert(Some(place));
                            }
                        }
                        keys
                    });
                    let place = keys.get(key).copied().flatten();
                    (place.and_then(|place| items.get(place)).map(through), place.map(Step::Index))
                }
                _ => (child(at, step), Some(step.clone())),
            };
            let (Some(next), Some(step)) = (next, step) else { return Err(no_such_path(path, taken)) };
            at = next;
            plain = plain.join(step);
        }
        Ok((at, plain))
    }
}

/// How a path calls the entry at `at`: by its name if no other has it, or else by its place.
#[must_use]
pub fn step_to_entry(list: &dyn List, at: usize) -> Step {
    match list.get(at).and_then(name_of) {
        Some(name) if place_of_key(list, name) == Some(at) => Step::Key(name.to_owned()),
        _ => Step::Index(at),
    }
}

/// One step down from `value`.
#[must_use]
pub fn child<'v>(value: &'v dyn PartialReflect, step: &Step) -> Option<&'v dyn PartialReflect> {
    child_as_held(value, step).map(through)
}

/// [`child`], before any wrapper the text doesn't write around what it finds: what [`number_in_place`] looks at.
fn child_as_held<'v>(value: &'v dyn PartialReflect, step: &Step) -> Option<&'v dyn PartialReflect> {
    let value = through(value);
    match (value.reflect_ref(), step) {
        (ReflectRef::Struct(fields), Step::Field(name)) => fields.field(name),
        (ReflectRef::TupleStruct(items), Step::Index(at)) => items.field(*at),
        (ReflectRef::Tuple(items), Step::Index(at)) => items.field(*at),
        (ReflectRef::List(items), Step::Index(at)) => items.get(*at),
        (ReflectRef::List(items), Step::Key(key)) => items.get(place_of_key(items, key)?),
        (ReflectRef::Array(items), Step::Index(at)) => items.get(*at),
        (ReflectRef::Enum(variant), Step::Some) if is_option(value) => variant.field_at(0),
        (ReflectRef::Enum(variant), Step::Field(name)) => variant.field(name),
        (ReflectRef::Enum(variant), Step::Index(at))
            if !is_option(value) && variant.variant_type() == VariantType::Tuple =>
        {
            variant.field_at(*at)
        }
        _ => None,
    }
}

fn child_mut<'v>(value: &'v mut dyn PartialReflect, step: &Step) -> Option<&'v mut dyn PartialReflect> {
    let value = through_mut(value);
    let option = is_option(value);
    let found = match (value.reflect_mut(), step) {
        (ReflectMut::Struct(fields), Step::Field(name)) => fields.field_mut(name),
        (ReflectMut::TupleStruct(items), Step::Index(at)) => items.field_mut(*at),
        (ReflectMut::Tuple(items), Step::Index(at)) => items.field_mut(*at),
        (ReflectMut::List(items), Step::Index(at)) => items.get_mut(*at),
        (ReflectMut::List(items), Step::Key(key)) => {
            let at = place_of_key(items, key)?;
            items.get_mut(at)
        }
        (ReflectMut::Array(items), Step::Index(at)) => items.get_mut(*at),
        (ReflectMut::Enum(variant), Step::Some) if option => variant.field_at_mut(0),
        (ReflectMut::Enum(variant), Step::Field(name)) => variant.field_mut(name),
        (ReflectMut::Enum(variant), Step::Index(at))
            if !option && variant.variant_type() == VariantType::Tuple =>
        {
            variant.field_at_mut(*at)
        }
        _ => None,
    };
    found.map(through_mut)
}

/// Whether `place` is `path` with keyed steps as places in `root`, each place's entry having that key: what a
/// caller found an entry at by its key, checked at its place alone (M6 T12d). Whether the key is its entry's alone
/// is the caller's to answer for: this looks through no list.
#[must_use]
pub fn placed_as(root: &dyn PartialReflect, path: &PropertyPath, place: &PropertyPath) -> bool {
    if path.steps().len() != place.steps().len() {
        return false;
    }
    let mut at = root;
    for (step, placed) in path.steps().iter().zip(place.steps()) {
        let fits = match (step, placed) {
            (Step::Key(key), Step::Index(index)) => match through(at).reflect_ref() {
                ReflectRef::List(items) => items.get(*index).and_then(name_of) == Some(key.as_str()),
                _ => false,
            },
            _ => step == placed,
        };
        let Some(next) = fits.then(|| child(at, placed)).flatten() else { return false };
        at = next;
    }
    true
}

/// Whether a set of the number at `place` in `root`, spelled in the text as `node`, to `value`, spelled `literal`,
/// can be made in place (M6 T12d): the number a number of the same type, `node` one literal, `literal` one literal
/// alone that reads as `value`, and nothing on the way to it an untagged enum, whose variant a whole read finds by
/// trying each in turn, so a number spelled anew could read as another. What's set in place is then what a whole
/// read of the spliced text makes, if the document's parse is a serde read and its rules
/// ([`crate::Schema::in_place`]).
#[must_use]
pub fn number_in_place(
    root: &dyn PartialReflect,
    place: &PropertyPath,
    node: &Node,
    value: &dyn PartialReflect,
    literal: &str,
) -> bool {
    if node.kind != Kind::Atom
        || !crate::text::scan(literal)
            .is_ok_and(|alone| alone == Node { span: 0..literal.len(), kind: Kind::Atom })
    {
        return false;
    }
    let mut at = root;
    for step in place.steps() {
        if untagged_around(at) {
            return false;
        }
        let Some(next) = child_as_held(at, step) else { return false };
        at = next;
    }
    !untagged_around(at) && same_number(through(at), value, literal)
}

/// Whether `value`, or a wrapper the text doesn't write inside it, is a variant of an [`Untagged`] enum.
fn untagged_around(mut value: &dyn PartialReflect) -> bool {
    loop {
        if let Some(TypeInfo::Enum(info)) = value.get_represented_type_info()
            && info.has_attribute::<Untagged>()
        {
            return true;
        }
        if !is_transparent(value) {
            return false;
        }
        let inner = match value.reflect_ref() {
            ReflectRef::TupleStruct(wrapper) => wrapper.field(0),
            ReflectRef::Enum(variant) => variant.field_at(0),
            _ => None,
        };
        let Some(inner) = inner else { return false };
        value = inner;
    }
}

/// Whether `old` and `new` are numbers of one type and `text` reads as `new`. Never for a NaN: a NaN never
/// agrees, so a document that holds one is never what its whole read makes, and its sets are refused as such.
fn same_number(old: &dyn PartialReflect, new: &dyn PartialReflect, text: &str) -> bool {
    if new.try_downcast_ref::<f32>().is_some_and(|new| new.is_nan())
        || new.try_downcast_ref::<f64>().is_some_and(|new| new.is_nan())
    {
        return false;
    }
    macro_rules! of {
        ($($ty:ty),*) => {
            $(if old.try_downcast_ref::<$ty>().is_some() {
                return new.try_downcast_ref::<$ty>().is_some() && leaf_agrees(new, text);
            })*
        };
    }
    of!(f32, f64, u8, u16, u32, u64, usize, i8, i16, i32, i64);
    false
}

/// What's at `path`.
pub fn get<'v>(
    root: &'v dyn PartialReflect,
    path: &PropertyPath,
) -> Result<&'v dyn PartialReflect, NoSuchPath> {
    let mut at = root;
    for (taken, step) in path.steps().iter().enumerate() {
        at = child(at, step).ok_or_else(|| no_such_path(path, taken))?;
    }
    Ok(at)
}

/// `path` with each entry's name turned into its place, as it is in `root` now. A value's walk uses this
/// form, because an edit can change the very name its path calls the entry by, and the same path then finds
/// nothing in the value it made.
pub fn positional(root: &dyn PartialReflect, path: &PropertyPath) -> Result<PropertyPath, NoSuchPath> {
    let mut at = through(root);
    let mut steps = path.prefix(0);
    for (taken, step) in path.steps().iter().enumerate() {
        let plain = match (step, at.reflect_ref()) {
            (Step::Key(key), ReflectRef::List(items)) => {
                Step::Index(place_of_key(items, key).ok_or_else(|| no_such_path(path, taken))?)
            }
            _ => step.clone(),
        };
        at = child(at, &plain).ok_or_else(|| no_such_path(path, taken))?;
        steps = steps.join(plain);
    }
    Ok(steps)
}

/// `path` with each entry of a list called by its own key where it has one no other entry shares
/// ([`step_to_entry`]), as it is in `root` now: the other way from [`positional`]. What a selection holds, since
/// it goes on meaning the same entry when one goes in or out before it.
pub fn keyed(root: &dyn PartialReflect, path: &PropertyPath) -> Result<PropertyPath, NoSuchPath> {
    let mut at = through(root);
    let mut steps = path.prefix(0);
    for (taken, step) in path.steps().iter().enumerate() {
        let next = child(at, step).ok_or_else(|| no_such_path(path, taken))?;
        let keyed = match (step, at.reflect_ref()) {
            (Step::Index(place), ReflectRef::List(items)) => step_to_entry(items, *place),
            _ => step.clone(),
        };
        steps = steps.join(keyed);
        at = next;
    }
    Ok(steps)
}

/// The path of `root`'s value that `written` names as its RON spells it (M6 T6): a field by the name the text
/// gives it, a list's entry by its place, an `Option`'s content with or without its `?`, and a field of what a
/// one-field tuple variant holds with or without its `[0]` (`surface.softness` for `surface[0].softness`, as a
/// validator names a field of a `Face((..))` surface without its variant). What comes back is
/// this crate's own spelling, each entry with a name called by it and each field by its Rust name, so a
/// problem's field finds the row the Properties pane shows for it.
pub fn named(root: &dyn PartialReflect, written: &PropertyPath) -> Result<PropertyPath, NoSuchPath> {
    let mut at = through(root);
    let mut steps = written.prefix(0);
    for (taken, step) in written.steps().iter().enumerate() {
        loop {
            let inside = if is_option(at) && *step != Step::Some {
                Step::Some
            } else if matches!(step, Step::Field(_)) && child(at, step).is_none() && is_newtype_variant(at) {
                Step::Index(0)
            } else {
                break;
            };
            at = child(at, &inside).ok_or_else(|| no_such_path(written, taken))?;
            steps = steps.join(inside);
        }
        let step = match (step, at.reflect_ref()) {
            (Step::Index(index), ReflectRef::List(items)) if *index < items.len() => {
                step_to_entry(items, *index)
            }
            (Step::Field(name), _) if child(at, step).is_none() => {
                Step::Field(rust_name(at, name).to_owned())
            }
            _ => step.clone(),
        };
        at = child(at, &step).ok_or_else(|| no_such_path(written, taken))?;
        steps = steps.join(step);
    }
    Ok(steps)
}

/// Whether `value` is an enum other than `Option` whose variant is a tuple of one: `Face((..))`.
fn is_newtype_variant(value: &dyn PartialReflect) -> bool {
    let value = through(value);
    match value.reflect_ref() {
        ReflectRef::Enum(variant) => {
            !is_option(value) && variant.variant_type() == VariantType::Tuple && variant.field_len() == 1
        }
        _ => false,
    }
}

/// The Rust name of the field of `value` its text calls `written`, or `written` if none is renamed so.
fn rust_name<'v>(value: &'v dyn PartialReflect, written: &'v str) -> &'v str {
    let fields = match value.get_represented_type_info() {
        Some(TypeInfo::Struct(info)) => Some(info.iter()),
        _ => struct_variant(value).map(StructVariantInfo::iter),
    };
    if let Some(fields) = fields {
        for field in fields {
            if field.get_attribute::<SerdeName>().is_some_and(|renamed| renamed.0 == written) {
                return field.name();
            }
        }
    }
    written
}

/// Puts `value` in `target`'s place, whole. Not `try_apply`: applying a shorter list leaves the old list's
/// tail where it was, at any depth, and the value then isn't the one asked for.
pub fn assign(
    target: &mut dyn PartialReflect,
    value: &dyn PartialReflect,
    registry: &TypeRegistry,
) -> Result<(), String> {
    let info = target.get_represented_type_info().ok_or("it has no type")?;
    let Some(from) = registry.get_type_data::<ReflectFromReflect>(info.type_id()) else {
        return assign_items(target, value, info, registry);
    };
    let built = from.from_reflect(value).ok_or_else(|| format!("that isn't a `{}`", info.type_path()))?;
    let target = target.try_as_reflect_mut().ok_or("it isn't a concrete value")?;
    target.set(built).map_err(|_| "it holds something else".to_owned())
}

/// An array's or a tuple's items from `value`'s, one by one: neither is registered with `FromReflect`, and neither
/// changes its length. A refusal may leave the items before it set, so a caller assigns to a copy.
fn assign_items(
    target: &mut dyn PartialReflect,
    value: &dyn PartialReflect,
    info: &TypeInfo,
    registry: &TypeRegistry,
) -> Result<(), String> {
    match (target.reflect_mut(), value.reflect_ref()) {
        (ReflectMut::Array(items), ReflectRef::Array(from)) if items.len() == from.len() => {
            for (at, from) in from.iter().enumerate() {
                assign(items.get_mut(at).ok_or("it has no such item")?, from, registry)?;
            }
            Ok(())
        }
        (ReflectMut::Tuple(items), ReflectRef::Tuple(from)) if items.field_len() == from.field_len() => {
            for (at, from) in from.iter_fields().enumerate() {
                assign(items.field_mut(at).ok_or("it has no such item")?, from, registry)?;
            }
            Ok(())
        }
        (ReflectMut::Array(_) | ReflectMut::Tuple(_), _) => {
            Err(format!("that isn't a `{}`", info.type_path()))
        }
        _ => Err(format!("`{}` can't be built from a value", info.type_path())),
    }
}

/// What's at `path`, to change.
pub fn get_mut<'v>(
    root: &'v mut dyn PartialReflect,
    path: &PropertyPath,
) -> Result<&'v mut dyn PartialReflect, NoSuchPath> {
    let mut at = root;
    for (taken, step) in path.steps().iter().enumerate() {
        at = child_mut(at, step).ok_or_else(|| no_such_path(path, taken))?;
    }
    Ok(at)
}

fn no_such_path(path: &PropertyPath, taken: usize) -> NoSuchPath {
    NoSuchPath { path: path.to_string(), stopped_at: path.prefix(taken).to_string() }
}

/// The text of what an `Option` holds: inside its `Some(..)`, or the same text if the file left that out.
#[must_use]
pub fn inside_some<'n>(node: &'n Node, source: &str) -> &'n Node {
    match node.items() {
        [only] if is_named(node.text(source), "Some") => only,
        _ => node,
    }
}

pub(crate) fn is_named(text: &str, name: &str) -> bool {
    leading_name(text) == Some(name)
}

/// The name a value's text starts with, if it starts with one.
fn leading_name(text: &str) -> Option<&str> {
    // A raw name, `r#None`, is the name.
    let text = text.strip_prefix("r#").unwrap_or(text);
    let end =
        text.bytes().position(|byte| !(byte.is_ascii_alphanumeric() || byte == b'_')).unwrap_or(text.len());
    (end > 0 && !text.as_bytes()[0].is_ascii_digit()).then(|| &text[..end])
}

/// The text of the field a struct's value calls `written`, positionally if the text is a tuple.
fn field_text<'n>(node: &'n Node, value: &dyn PartialReflect, written: &str) -> Option<&'n Node> {
    match &node.kind {
        Kind::Struct(_) => node.field(written),
        Kind::Seq(items) => {
            let Shape::Fields(fields) = shape(value) else { return None };
            items.get(fields.iter().position(|field| field.written == written)?)
        }
        _ => None,
    }
}

/// How far down `path` the text goes: the deepest node written, and how many steps it took. A short count
/// means the next field is left out of the file, its value being its default.
pub fn place<'n>(
    root: &dyn PartialReflect,
    tree: &'n Node,
    source: &str,
    path: &PropertyPath,
) -> Result<(&'n Node, usize), NoSuchPath> {
    let mut value = through(root);
    let mut node = tree;
    for (taken, step) in path.steps().iter().enumerate() {
        let next = child(value, step).ok_or_else(|| no_such_path(path, taken))?;
        let found = match step {
            Step::Some => Some(inside_some(node, source)),
            Step::Field(name) => field_text(node, value, written_name(value, name)),
            Step::Index(at) => node.items().get(*at),
            Step::Key(key) => {
                let ReflectRef::List(list) = value.reflect_ref() else {
                    return Err(no_such_path(path, taken));
                };
                let at = place_of_key(list, key).ok_or_else(|| no_such_path(path, taken))?;
                node.items().get(at)
            }
        };
        match found {
            Some(found) => {
                node = found;
                value = next;
            }
            None => return Ok((node, taken)),
        }
    }
    Ok((node, path.steps().len()))
}

/// What a property is, for an inspector to draw and for a fuzz to change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropertyKind {
    /// A number, a string, a flag or an opaque value such as an asset ID.
    Leaf,
    /// An enum: its variant is the property, and its fields come after it.
    Enum,
    /// An `Option`: whether it holds anything is the property, and what it holds comes after it.
    Option,
    /// A list: its entries are the property, by insertion and removal.
    List,
}

/// A property of a document, and where the file writes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Property {
    pub path: PropertyPath,
    pub kind: PropertyKind,
    /// Its bytes, or `None` if the file leaves it out and it holds its default.
    pub written: Option<Range<usize>>,
}

/// Every property of a document, in the order it declares them: those the file leaves out too.
#[must_use]
pub fn properties(root: &dyn PartialReflect, tree: &Node, source: &str) -> Vec<Property> {
    let mut found = Vec::new();
    visit(root, Some(tree), source, PropertyPath::root(), &mut found);
    found
}

/// The properties at `path` and under it.
pub fn properties_under(
    root: &dyn PartialReflect,
    tree: &Node,
    source: &str,
    path: &PropertyPath,
) -> Result<Vec<Property>, NoSuchPath> {
    let plain = positional(root, path)?;
    let value = get(root, &plain)?;
    let (node, taken) = place(root, tree, source, &plain)?;
    let mut found = Vec::new();
    visit(value, (taken == path.steps().len()).then_some(node), source, path.clone(), &mut found);
    Ok(found)
}

fn visit(
    value: &dyn PartialReflect,
    node: Option<&Node>,
    source: &str,
    path: PropertyPath,
    out: &mut Vec<Property>,
) {
    let value = through(value);
    let mut property = |kind| {
        out.push(Property { path: path.clone(), kind, written: node.map(|node| node.span.clone()) });
    };
    if is_option(value) {
        property(PropertyKind::Option);
        if let Some(inner) = child(value, &Step::Some) {
            visit(inner, node.map(|node| inside_some(node, source)), source, path.join(Step::Some), out);
        }
        return;
    }
    let is_enum = variant(value).is_some();
    match value.reflect_ref() {
        ReflectRef::List(list) => {
            property(PropertyKind::List);
            // A whole walk asks for every key. Count names once instead of rescanning the list
            // for each entry; single-entry lookups still use step_to_entry without a table.
            let mut names = BTreeMap::<&str, usize>::new();
            if list.len() > 1 {
                for name in list.iter().filter_map(name_of) {
                    *names.entry(name).or_default() += 1;
                }
            }
            for (at, entry) in list.iter().enumerate() {
                let step = match name_of(entry) {
                    Some(name) if list.len() == 1 || names.get(name) == Some(&1) => {
                        Step::Key(name.to_owned())
                    }
                    _ => Step::Index(at),
                };
                let item = node.and_then(|node| node.items().get(at));
                visit(entry, item, source, path.join(step), out);
            }
            return;
        }
        ReflectRef::Enum(_) => property(PropertyKind::Enum),
        _ => {}
    }
    match shape(value) {
        Shape::Fields(fields) => {
            for field in &fields {
                let text = node.and_then(|node| field_text(node, value, &field.written));
                visit(field.value, text, source, path.join(Step::Field(field.name.to_string())), out);
            }
        }
        Shape::Items(items) => {
            for (at, item) in items.into_iter().enumerate() {
                let text = node.and_then(|node| node.items().get(at));
                visit(item, text, source, path.join(Step::Index(at)), out);
            }
        }
        Shape::Leaf if !is_enum => {
            out.push(Property { path, kind: PropertyKind::Leaf, written: node.map(|node| node.span.clone()) })
        }
        Shape::Leaf => {}
    }
}

/// Holds the text to the value: every value written says the same in both, every field written is one the
/// type has under that name, and every list is as long. So a rule of [`place`]'s that's wrong for a type
/// fails here with the path it failed at, before any edit could land in the wrong bytes.
pub fn agreement(root: &dyn PartialReflect, tree: &Node, source: &str) -> Result<(), String> {
    agree(root, tree, source, &PropertyPath::root)
}

// Paths are needed only to explain a disagreement. Borrow each step on the call stack until then.
fn agree(
    value: &dyn PartialReflect,
    node: &Node,
    source: &str,
    path: &dyn Fn() -> PropertyPath,
) -> Result<(), String> {
    let value = through(value);
    let differ = |what: String| Err(format!("at `{}`: {what}", path()));
    if is_option(value) {
        return match child(value, &Step::Some) {
            Some(inner) => agree(inner, inside_some(node, source), source, &|| path().join(Step::Some)),
            None if node.text(source) == "None" => Ok(()),
            None => differ(format!("the value is `None`, and the text `{}`", node.text(source))),
        };
    }
    if let Some(variant) = variant(value)
        && !is_named(node.text(source), variant)
    {
        return differ(format!("the value is `{variant}`, and the text `{}`", brief(node.text(source))));
    }
    match shape(value) {
        Shape::Fields(fields) => match &node.kind {
            Kind::Struct(written) => {
                for field in written {
                    if !fields.iter().any(|of| of.written == field.name) {
                        return differ(format!("the text has `{}`, and the type no such field", field.name));
                    }
                }
                for field in &fields {
                    if let Some(text) = node.field(&field.written) {
                        let next = || path().join(Step::Field(field.name.to_string()));
                        agree(field.value, text, source, &next)?;
                    }
                }
                Ok(())
            }
            // `()`: every field left out.
            Kind::Seq(items) if items.is_empty() => Ok(()),
            // A struct that serde writes as a tuple, such as `Vec3`.
            Kind::Seq(items) if items.len() == fields.len() => {
                for (field, text) in fields.iter().zip(items) {
                    let next = || path().join(Step::Field(field.name.to_string()));
                    agree(field.value, text, source, &next)?;
                }
                Ok(())
            }
            _ => differ(format!("the value has fields, and the text is `{}`", brief(node.text(source)))),
        },
        Shape::Items(items) => {
            if node.items().len() != items.len() {
                return differ(format!(
                    "the value has {} items, and the text {}",
                    items.len(),
                    node.items().len()
                ));
            }
            for (at, (item, text)) in items.into_iter().zip(node.items()).enumerate() {
                agree(item, text, source, &|| path().join(Step::Index(at)))?;
            }
            Ok(())
        }
        Shape::Leaf if variant(value).is_some() => Ok(()),
        Shape::Leaf => match leaf_agrees(value, node.text(source)) {
            true => Ok(()),
            false => differ(format!("the text `{}` doesn't read as the value", brief(node.text(source)))),
        },
    }
}

fn brief(text: &str) -> &str {
    let mut end = text.len().min(60);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// RON passes an unsuffixed decimal float to `FromStr` verbatim. Avoid building a deserializer
/// and copying the digits for these leaves. All other spellings still go through RON, including
/// special values (`FromStr` alone accepts `Infinity`), separators, suffixes and extensions.
fn read_float<T: std::str::FromStr + serde::de::DeserializeOwned>(text: &str) -> Option<T> {
    if text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E')) {
        text.parse().ok()
    } else {
        ron::from_str(text).ok()
    }
}

/// Whether a number, string or flag written as `text` reads as `value`. Anything else goes by its own type,
/// which [`crate::document`]'s parse has read already.
fn leaf_agrees(value: &dyn PartialReflect, text: &str) -> bool {
    macro_rules! read_as {
        ($($ty:ty),*) => {
            $(if let Some(value) = value.try_downcast_ref::<$ty>() {
                return ron::from_str::<$ty>(text).is_ok_and(|read| read == *value);
            })*
        };
    }
    // Debug's float spelling distinguishes signed zero and treats every NaN as the same value.
    // Ordinary equality would change both policies.
    if let Some(value) = value.try_downcast_ref::<f32>() {
        return read_float::<f32>(text)
            .is_some_and(|read| read.to_bits() == value.to_bits() || (read.is_nan() && value.is_nan()));
    }
    if let Some(value) = value.try_downcast_ref::<f64>() {
        return read_float::<f64>(text)
            .is_some_and(|read| read.to_bits() == value.to_bits() || (read.is_nan() && value.is_nan()));
    }
    read_as!(u8, u16, u32, u64, u128, usize, i8, i16, i32, i64, i128, isize, bool, char, String);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_struct_variant_uses_its_serialized_field_name_and_checks_its_character() {
        #[derive(bevy_reflect::Reflect)]
        enum Mark {
            Letter {
                #[reflect(@SerdeName("as_written"))]
                symbol: char,
            },
        }
        let value = Mark::Letter { symbol: 'a' };
        let source = "Letter(as_written: 'a')";
        let tree = crate::text::scan(source).expect("a variant");
        agreement(&value, &tree, source).expect("the field and letter agree");
        let rust: PropertyPath = "symbol".parse().expect("a field");
        assert_eq!(named(&value, &"as_written".parse().expect("written")), Ok(rust.clone()));
        let (field, taken) = place(&value, &tree, source, &rust).expect("a field");
        assert_eq!((field.text(source), taken), ("'a'", 1));
        assert!(agreement(&value, &tree, "Letter(as_written: 'b')").is_err());
    }

    #[test]
    fn a_disagreement_names_the_nested_field() {
        let value = vec![Some(Entry { id: "a".to_owned(), at: 3 })];
        let source = r#"[Some((id: "a", at: 2))]"#;
        let tree = crate::text::scan(source).expect("a list");
        assert_eq!(
            agreement(&value, &tree, source).unwrap_err(),
            "at `[0]?.at`: the text `2` doesn't read as the value"
        );
    }

    #[test]
    fn decimal_float_reads_match_ron_even_at_the_edges_of_its_syntax() {
        for text in [
            "", ".", "..", "1..0", "+.", "-", ".0", "0.", "0.e+0", "-0.0", "+1E-05", "1e", "1ee1", "1e-1000",
            "9e9999", "1_2.3_4", "_1", "inf", "-inf", "Infinity", "nan", "NaN", "NaNf32", "0f32", "-0f64",
            " 4.0 ", "/*x*/3.4",
        ] {
            assert_eq!(
                read_float::<f32>(text).map(f32::to_bits),
                ron::from_str::<f32>(text).ok().map(f32::to_bits),
                "{text}"
            );
            assert_eq!(
                read_float::<f64>(text).map(f64::to_bits),
                ron::from_str::<f64>(text).ok().map(f64::to_bits),
                "{text}"
            );
        }
    }

    #[test]
    fn primitive_agreement_preserves_the_debug_float_oracle() {
        macro_rules! compare {
            ($ty:ty, $bits:ty, $special:expr) => {{
                let special: &[$bits] = &$special;
                for &bits in special {
                    let value = <$ty>::from_bits(bits);
                    for &other in special {
                        let other = <$ty>::from_bits(other);
                        let text = format!("{other:?}");
                        let read = ron::from_str::<$ty>(&text).expect("float text");
                        assert_eq!(
                            leaf_agrees(&value, &text),
                            format!("{read:?}") == format!("{value:?}"),
                            "{bits:x}: {text}"
                        );
                    }
                }
                let mut bits = 1 as $bits;
                for _ in 0..4096 {
                    bits = bits.wrapping_mul(6364136223846793005_u64 as $bits).wrapping_add(1);
                    let value = <$ty>::from_bits(bits);
                    let text = format!("{value:?}");
                    let read = ron::from_str::<$ty>(&text).expect("float text");
                    assert_eq!(leaf_agrees(&value, &text), format!("{read:?}") == format!("{value:?}"));
                }
            }};
        }
        compare!(
            f32,
            u32,
            [0, 0x8000_0000, 1, u32::MAX, 0x7f80_0000, 0xff80_0000, 0x7fc0_0000, 0x7f80_0001, 0xffc0_0001]
        );
        compare!(
            f64,
            u64,
            [
                0,
                0x8000_0000_0000_0000,
                1,
                u64::MAX,
                0x7ff0_0000_0000_0000,
                0xfff0_0000_0000_0000,
                0x7ff8_0000_0000_0000,
                0x7ff0_0000_0000_0001,
                0xfff8_0000_0000_0001
            ]
        );
    }

    #[test]
    fn primitive_agreement_keeps_integer_string_and_invalid_text_boundaries() {
        macro_rules! boundaries {
            ($($ty:ty),*) => { $(for value in [<$ty>::MIN, 0, <$ty>::MAX] {
                assert!(leaf_agrees(&value, &value.to_string()));
                assert!(!leaf_agrees(&value, "not_a_number"));
            })* };
        }
        boundaries!(u8, u16, u32, u64, usize, i8, i16, i32, i64);
        for value in ["", "héllo", "a \"quote\", a \\ and\na newline", "// text"] {
            let value = value.to_owned();
            let text = ron::to_string(&value).expect("string");
            assert!(leaf_agrees(&value, &text));
            assert!(!leaf_agrees(&value, "false"));
        }
        assert!(leaf_agrees(&true, "true"));
        assert!(!leaf_agrees(&true, "false"));
    }

    #[derive(bevy_reflect::Reflect, Debug)]
    struct Entry {
        id: String,
        at: u32,
    }

    #[derive(bevy_reflect::Reflect, Debug)]
    struct Holder {
        entries: Vec<Entry>,
    }

    #[test]
    fn a_key_index_finds_what_a_walk_finds_and_looks_through_a_list_once() {
        let entry = |id: &str, at| Entry { id: id.to_owned(), at };
        let holder =
            Holder { entries: vec![entry("a", 0), entry("b", 1), entry("twice", 2), entry("twice", 3)] };
        let path = |key: &str| {
            PropertyPath::root()
                .join(Step::Field("entries".to_owned()))
                .join(Step::Key(key.to_owned()))
                .join(Step::Field("at".to_owned()))
        };
        let mut index = KeyIndex::default();
        let before = key_steps();
        for key in ["a", "b", "twice", "none", "b"] {
            let walked = get(&holder, &path(key)).ok().map(|found| found.try_downcast_ref::<u32>().copied());
            let indexed =
                index.get(&holder, &path(key)).ok().map(|found| found.try_downcast_ref::<u32>().copied());
            assert_eq!(indexed, walked, "{key}");
        }
        let walked = 5 * holder.entries.len() as u64;
        // The walks looked through the list once each; the index, once in all.
        assert_eq!(key_steps() - before, walked + holder.entries.len() as u64);
        assert_eq!(
            index.get(&holder, &path("b")).ok().and_then(|found| found.try_downcast_ref::<u32>()),
            Some(&1)
        );
        assert_eq!(index.positional(&holder, &path("b")).ok(), positional(&holder, &path("b")).ok());
        assert_eq!(index.positional(&holder, &path("twice")).ok(), None);
    }
}
