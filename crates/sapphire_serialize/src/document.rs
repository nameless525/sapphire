//! Authored data: RON documents (editor documents, configs, `.meta` sidecars).
//!
//! A document wraps its data in an envelope naming the type's [stable
//! name](sapphire_reflect::stable_name) and the schema version it was written with:
//!
//! ```ron
//! (
//!     type: "sapphire::render::AnimeCharacterMaterial",
//!     version: 1,
//!     data: (
//!         base_color: (1.0, 0.9, 0.8, 1.0),
//!     ),
//! )
//! ```
//!
//! Data from an older version upgrades on load ([`Versioned`]). `Option` fields may leave
//! out `Some(..)` (RON's `implicit_some`). Errors point at the line and column in the
//! document, including errors inside `data`.
//!
//! A decimal becomes a float by sums that round, so a thread whose floating-point state a library changed would
//! read other numbers out of the same text. Reading a document holds the default state ([`DefaultFloats`]): some
//! are read once a process and kept, and nothing later would put them right.
//!
//! [`from_ron_dynamic`] loads a document whose type is known only by name, through a type
//! registry: hot reload, live link and the editor. Types opt in with `#[reflect(Document)]`.

use ron::error::{Position, SpannedError};
use ron::extensions::Extensions;
use ron::ser::PrettyConfig;
use ron::value::RawValue;
use sapphire_math::float_state::DefaultFloats;
use sapphire_reflect::{
    CreateTypeData, Decoder, Reflect, TypePath, TypeRegistry, VersionError, Versioned, decode_versioned,
    stable_name,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// A document that can't be read or written.
#[derive(Debug, thiserror::Error)]
pub enum DocumentError {
    /// Malformed RON, or data that doesn't fit the type. The position is in the document.
    #[error("{0}")]
    Parse(SpannedError),
    #[error("the document holds `{found}`, not `{expected}`")]
    WrongType { expected: &'static str, found: String },
    #[error("the value shares the reflected name `{0}` but differs from the registered Rust type")]
    TypeMismatch(&'static str),
    #[error("schema version {found} is newer than this build's {current}")]
    TooNew { found: u32, current: u32 },
    #[error("schema version {found} is older than the oldest supported, {oldest}")]
    TooOld { found: u32, oldest: u32 },
    #[error("no registered type is named `{0}`")]
    UnknownType(String),
    #[error("`{0}` isn't registered as a document; add #[reflect(Document)]")]
    NotADocument(String),
    #[error("writing RON: {0}")]
    Write(#[from] ron::Error),
}

impl DocumentError {
    /// The field that the type hasn't, if that's what is wrong: for a reader that knows where an old field went.
    #[must_use]
    pub fn unknown_field(&self) -> Option<&str> {
        match self {
            Self::Parse(SpannedError { code: ron::Error::NoSuchStructField { found, .. }, .. }) => {
                Some(found)
            }
            _ => None,
        }
    }
}

/// The one-based line and column and the trimmed source line for a document parse error.
pub fn parse_location<'a>(text: &'a str, error: &SpannedError) -> (usize, usize, &'a str) {
    let start = error.span.start;
    let quoted = text.lines().nth(start.line.saturating_sub(1)).unwrap_or_default().trim();
    (start.line, start.col, quoted)
}

impl From<VersionError<SpannedError>> for DocumentError {
    fn from(error: VersionError<SpannedError>) -> Self {
        match error {
            VersionError::TooNew { found, current } => Self::TooNew { found, current },
            VersionError::TooOld { found, oldest } => Self::TooOld { found, oldest },
            VersionError::Decode(error) => Self::Parse(error),
        }
    }
}

/// Writes `value` as a document.
pub fn to_ron<T: Versioned + Serialize + TypePath>(value: &T) -> Result<String, DocumentError> {
    #[derive(Serialize)]
    struct Envelope<'a, T> {
        #[serde(rename = "type")]
        type_name: &'static str,
        version: u32,
        data: &'a T,
    }
    let envelope = Envelope { type_name: stable_name::<T>(), version: T::VERSION, data: value };
    // RON defaults to CRLF on Windows; documents are the same bytes on every platform.
    let config = PrettyConfig::new().new_line("\n").indentor("    ");
    let mut text = ron::ser::to_string_pretty(&envelope, config)?;
    text.push('\n');
    Ok(text)
}

/// Reads a document holding a `T`, upgrading data from older schema versions.
pub fn from_ron<T: Versioned + DeserializeOwned + TypePath>(text: &str) -> Result<T, DocumentError> {
    let _floats = DefaultFloats::hold();
    let envelope = Envelope::parse(text)?;
    let expected = stable_name::<T>();
    if envelope.type_name != expected {
        return Err(DocumentError::WrongType { expected, found: envelope.type_name });
    }
    envelope.decode(text)
}

/// Reads a document of any type registered with `#[reflect(Document)]`.
pub fn from_ron_dynamic(registry: &TypeRegistry, text: &str) -> Result<Box<dyn Reflect>, DocumentError> {
    let _floats = DefaultFloats::hold();
    let envelope = Envelope::parse(text)?;
    let document = registered(registry, &envelope.type_name)?;
    (document.load)(text, envelope)
}

/// The stable name a document's envelope gives its type, without decoding its data: for
/// readers that pick the type to decode as from a closed set (material families).
pub fn type_name(text: &str) -> Result<String, DocumentError> {
    Ok(Envelope::parse(text)?.type_name)
}

/// Writes a value of any type registered with `#[reflect(Document)]` as a document.
pub fn to_ron_dynamic(registry: &TypeRegistry, value: &dyn Reflect) -> Result<String, DocumentError> {
    let document = registered(registry, value.reflect_type_path())?;
    (document.save)(value)
}

fn registered<'r>(registry: &'r TypeRegistry, type_name: &str) -> Result<&'r ReflectDocument, DocumentError> {
    let registration = registry
        .get_with_type_path(type_name)
        .ok_or_else(|| DocumentError::UnknownType(type_name.to_owned()))?;
    registration.data::<ReflectDocument>().ok_or_else(|| DocumentError::NotADocument(type_name.to_owned()))
}

/// Registry type data that loads and saves a type's documents by name. Added by
/// `#[reflect(Document)]` on a type with `Versioned`, serde and a stable `#[type_path]`.
#[derive(Clone)]
pub struct ReflectDocument {
    load: LoadFn,
    save: fn(&dyn Reflect) -> Result<String, DocumentError>,
}

/// Decodes a parsed document's data as the registered type.
type LoadFn = fn(&str, Envelope<'_>) -> Result<Box<dyn Reflect>, DocumentError>;

impl<T> CreateTypeData<T> for ReflectDocument
where
    T: Versioned + Serialize + DeserializeOwned + Reflect + TypePath,
{
    fn create_type_data((): ()) -> Self {
        Self {
            load: |text, envelope| {
                envelope.decode::<T>(text).map(|value| Box::new(value) as Box<dyn Reflect>)
            },
            save: |value| {
                // A migration type may share the stable path with its current version.
                let value = value
                    .downcast_ref::<T>()
                    .ok_or_else(|| DocumentError::TypeMismatch(stable_name::<T>()))?;
                to_ron(value)
            },
        }
    }
}

/// A parsed envelope; `data` is still raw text inside the document.
struct Envelope<'a> {
    type_name: String,
    version: u32,
    data: &'a str,
}

impl<'a> Envelope<'a> {
    fn parse(text: &'a str) -> Result<Self, DocumentError> {
        Self::plain(text).unwrap_or_else(|| Self::raw(text))
    }

    /// RON reads a borrowed `RawValue` twice as `IgnoredAny`, once in its envelope and
    /// again standalone. For the layout written by [`to_ron`], one RON read checks both.
    /// Validate with RON's standalone defaults at the original depth. Other layouts
    /// and extensions still use the general reader.
    fn plain(text: &'a str) -> Option<Result<Self, DocumentError>> {
        use ron::error::Error::{ExpectedComma, ExpectedIdentifier, ExpectedMapColon, UnexpectedChar};

        #[derive(Deserialize)]
        #[serde(rename = "Raw", deny_unknown_fields)]
        struct Header {
            #[serde(rename = "type")]
            type_name: String,
            version: u32,
            #[serde(rename = "data")]
            _data: serde::de::IgnoredAny,
        }

        let mut parser = ron::Deserializer::from_str(text).ok()?;
        if !parser.extensions().is_empty() {
            return None;
        }
        // Only a literal name and decimal version can precede this opening parenthesis.
        // No sibling can follow the data (no unknown or duplicate fields). The closing
        // parenthesis on its own line cannot be part of a trailing line comment.
        let fields = parser.remainder().strip_prefix("(\n    type: \"")?;
        let (name, fields) = fields.split_once('"')?;
        let (version, tail) = fields.strip_prefix(",\n    version: ")?.split_once(',')?;
        let tail = tail.strip_prefix("\n    data: ")?;
        let data = tail.strip_suffix(",\n)\n")?;
        if name.contains('\\')
            || !version.bytes().all(|b| b.is_ascii_digit())
            || !data.starts_with('(')
            || !data.ends_with("\n    )")
        {
            return None;
        }
        let Header { type_name, version, .. } = match Header::deserialize(&mut parser) {
            Ok(header) => header,
            // Within or just after the value, these errors come from the same `IgnoredAny`
            // traversal at the same cursor. Let `RawValue` settle option syntax (implicit
            // `Some` in the envelope), unknown fields and any other uncertain diagnostic.
            Err(code @ (ExpectedComma | ExpectedIdentifier | ExpectedMapColon | UnexpectedChar(_)))
                if parser.remainder().len() < tail.len() =>
            {
                return Some(Err(DocumentError::Parse(parser.span_error(code))));
            }
            Err(_) => return None,
        };
        parser.end().ok()?;
        Some(Ok(Self { type_name, version, data }))
    }

    fn raw(text: &'a str) -> Result<Self, DocumentError> {
        #[derive(Deserialize)]
        struct Raw<'a> {
            #[serde(rename = "type")]
            type_name: String,
            version: u32,
            #[serde(borrow)]
            data: &'a RawValue,
        }
        let Raw { type_name, version, data } = options().from_str(text).map_err(DocumentError::Parse)?;
        Ok(Self { type_name, version, data: data.get_ron() })
    }

    /// Decodes `data` as a `T` at the envelope's version. `text` is the whole document, which
    /// `data` points into.
    fn decode<T: Versioned + DeserializeOwned>(self, text: &str) -> Result<T, DocumentError> {
        Ok(decode_versioned::<T, _>(self.version, Data { text, raw: self.data })?)
    }
}

/// An envelope's `data`, decoded with errors positioned in the whole document.
struct Data<'a> {
    text: &'a str,
    raw: &'a str,
}

impl Decoder for Data<'_> {
    type Error = SpannedError;

    fn decode<T: DeserializeOwned>(self) -> Result<T, SpannedError> {
        let raw = self.raw;
        options().from_str(raw).map_err(|error| {
            // `raw` is a slice of `text`: errors count from its start, so shift them by
            // where it starts in the document.
            let offset = (raw.as_ptr() as usize).saturating_sub(self.text.as_ptr() as usize);
            let origin = position_at(&self.text[..offset.min(self.text.len())]);
            let shift = |at: Position| match at.line {
                1 => Position { line: origin.line, col: origin.col + at.col - 1 },
                line => Position { line: origin.line + line - 1, col: at.col },
            };
            SpannedError {
                code: error.code,
                span: ron::error::Span { start: shift(error.span.start), end: shift(error.span.end) },
            }
        })
    }
}

/// The one-based position just past `prefix`.
fn position_at(prefix: &str) -> Position {
    let line = 1 + prefix.matches('\n').count();
    let col = 1 + prefix.rsplit('\n').next().map_or(0, |last| last.chars().count());
    Position { line, col }
}

fn options() -> ron::Options {
    ron::Options::default().with_default_extension(Extensions::IMPLICIT_SOME)
}

#[cfg(test)]
mod tests {
    use bevy_reflect::Reflect;

    use super::*;

    #[derive(Debug, PartialEq, Reflect, Serialize, Deserialize)]
    #[type_path = "sapphire::test"]
    #[reflect(Document)]
    struct Fog {
        density: f32,
        #[serde(default)]
        color: Option<[f32; 3]>,
    }

    impl Versioned for Fog {
        const VERSION: u32 = 2;

        fn upgrade<D: Decoder>(version: u32, data: D) -> Result<Self, VersionError<D::Error>> {
            decode_versioned::<v1::Fog, D>(version, data)
                .map(|old| Fog { density: old.thickness, color: None })
        }
    }

    mod v1 {
        #[derive(serde::Deserialize, bevy_reflect::Reflect)]
        #[type_path = "sapphire::test"]
        pub struct Fog {
            pub thickness: f32,
        }

        impl sapphire_reflect::Versioned for Fog {
            const VERSION: u32 = 1;
        }
    }

    #[derive(Debug, Reflect, Serialize, Deserialize)]
    #[type_path = "sapphire::test"]
    struct Undocumented;

    #[test]
    fn documents_round_trip_with_an_envelope() {
        let fog = Fog { density: 0.25, color: Some([0.5, 0.6, 0.7]) };
        let text = to_ron(&fog).expect("write");
        assert!(text.starts_with("(\n    type: \"sapphire::test::Fog\",\n    version: 2,\n"), "{text}");
        assert!(!text.contains('\r'), "documents use LF everywhere");
        assert_eq!(from_ron::<Fog>(&text).expect("read"), fog);
    }

    #[test]
    fn the_plain_envelope_borrows_the_same_data_as_ron() {
        let fog = Fog { density: 0.25, color: Some([0.5, 0.6, 0.7]) };
        let text = format!("// comments may precede the envelope\n{}", to_ron(&fog).expect("write"));
        for source in [
            text.clone(),
            text.replace("0.25", "/* ), */ -0.0 /* comment */"),
            text.replace("0.25", r#""wrong type""#),
            text.replace("0.25", "Some(Some([1, 2]))"),
        ] {
            let plain = Envelope::plain(&source).expect("ordinary layout").expect("valid envelope");
            let raw = Envelope::raw(&source).expect("valid raw RON");
            assert_eq!(plain.type_name, raw.type_name);
            assert_eq!(plain.version, raw.version);
            assert_eq!(plain.data, raw.data);
            assert_eq!(plain.data.as_ptr(), raw.data.as_ptr());
            assert_eq!(
                format!("{:?}", plain.decode::<Fog>(&source)),
                format!("{:?}", raw.decode::<Fog>(&source))
            );
        }
        // The enclosing document counts against RON's recursion limit too.
        let nested = |n| text.replace("0.25", &format!("{}1{}", "[".repeat(n), "]".repeat(n)));
        for (n, ok) in [(62, true), (63, false)] {
            assert_eq!(Envelope::raw(&nested(n)).is_ok(), ok);
            assert_eq!(Envelope::plain(&nested(n)).is_some(), ok);
        }
        for source in [
            format!("#![enable(unwrap_newtypes)]\n{text}"),
            text.replace("0.25", "Some"),
            text.replace("0.25", "Some 1"),
            text.replace("\n    ),\n)", "\n    ),\n    extra: (\n    ),\n)"),
            text.replace("\n    ),\n)", "\n    ),\n    data: (\n    ),\n)"),
            text.replace("\n    ),\n)", "\n    ) // ),\n)"),
        ] {
            assert!(Envelope::plain(&source).is_none(), "{source}");
        }
    }

    #[test]
    fn syntax_errors_keep_the_original_ron_code_and_span() {
        let text = to_ron(&Fog { density: 0.25, color: None }).expect("write");
        for value in
            ["~", "0.25 ~", "0.25, ~", "0.25, next ~", "/* 🍧 */ [1, ~]", "1..2..3", "0.25) /* ☁ */ ~ ("]
        {
            let source = text.replace("0.25", value);
            let Some(Err(DocumentError::Parse(error))) = Envelope::plain(&source) else {
                panic!("expected a syntax error in {source}");
            };
            assert!(matches!(Envelope::raw(&source), Err(DocumentError::Parse(raw)) if raw == error));
        }
    }

    #[test]
    fn authored_documents_may_skip_some_and_defaulted_fields() {
        let text =
            r#"(type: "sapphire::test::Fog", version: 2, data: (density: 1.0, color: (1.0, 0.0, 0.0)))"#;
        assert_eq!(from_ron::<Fog>(text).expect("read").color, Some([1.0, 0.0, 0.0]));
        let text = r#"(type: "sapphire::test::Fog", version: 2, data: (density: 1.0))"#;
        assert_eq!(from_ron::<Fog>(text).expect("read").color, None);
    }

    #[test]
    fn old_versions_upgrade_and_new_ones_are_rejected() {
        let text = r#"(type: "sapphire::test::Fog", version: 1, data: (thickness: 0.5))"#;
        assert_eq!(from_ron::<Fog>(text).expect("upgrade"), Fog { density: 0.5, color: None });
        let text = r#"(type: "sapphire::test::Fog", version: 3, data: ())"#;
        assert!(matches!(from_ron::<Fog>(text), Err(DocumentError::TooNew { found: 3, current: 2 })));
        let text = r#"(type: "sapphire::test::Light", version: 2, data: ())"#;
        assert!(matches!(from_ron::<Fog>(text), Err(DocumentError::WrongType { .. })));
    }

    /// None of these is a float exactly, so each says which way its reading rounded.
    #[test]
    fn a_thread_rounding_another_way_reads_the_same_numbers() {
        use sapphire_math::float_state::FloatState;

        let text =
            r#"(type: "sapphire::test::Fog", version: 2, data: (density: 0.1, color: (0.3, 0.7, 1e-40)))"#;
        let fog = Fog { density: 0.1, color: Some([0.3, 0.7, 1e-40]) };
        let mut registry = TypeRegistry::default();
        registry.register::<Fog>();
        for &(name, state) in FloatState::SPOILED {
            // SAFETY: what reads the numbers holds the default state while it does.
            let (read, named) =
                unsafe { state.spoil_while(|| (from_ron::<Fog>(text), from_ron_dynamic(&registry, text))) };
            assert_eq!(read.expect("reads"), fog, "{name}");
            assert_eq!(named.expect("reads").take::<Fog>().expect("a fog"), fog, "{name}, by its name");
        }
    }

    #[test]
    fn errors_inside_data_point_into_the_document() {
        let text = "(\n    type: \"sapphire::test::Fog\",\n    version: 2,\n    data: (\n        density: \"thick\",\n    ),\n)\n";
        let Err(DocumentError::Parse(error)) = from_ron::<Fog>(text) else {
            panic!("expected a parse error")
        };
        let (line, column, quoted) = parse_location(text, &error);
        assert_eq!(line, 5, "{error}");
        assert!(column > 9, "{error}");
        assert_eq!(quoted, r#"density: "thick","#);
    }

    #[test]
    fn registered_documents_load_and_save_by_name() {
        let mut registry = TypeRegistry::new();
        registry.register::<Fog>();
        registry.register::<Undocumented>();
        let text = r#"(type: "sapphire::test::Fog", version: 1, data: (thickness: 0.5))"#;
        let value = from_ron_dynamic(&registry, text).expect("load");
        assert_eq!(value.downcast_ref::<Fog>(), Some(&Fog { density: 0.5, color: None }));
        assert_eq!(
            to_ron_dynamic(&registry, value.as_ref()).expect("save"),
            to_ron(&Fog { density: 0.5, color: None }).expect("write")
        );

        let old = v1::Fog { thickness: 0.5 };
        assert!(matches!(
            to_ron_dynamic(&registry, &old),
            Err(DocumentError::TypeMismatch("sapphire::test::Fog"))
        ));
        let unknown = r#"(type: "sapphire::test::Missing", version: 1, data: ())"#;
        assert!(matches!(from_ron_dynamic(&registry, unknown), Err(DocumentError::UnknownType(_))));
        assert!(matches!(to_ron_dynamic(&registry, &Undocumented), Err(DocumentError::NotADocument(_))));
    }
}
