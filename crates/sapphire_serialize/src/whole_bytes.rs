//! Serde adapter for a `Vec<u8>` carried as a byte string. With postcard this preserves the
//! length and bytes of a sequence while avoiding one serializer call per byte. Other formats
//! can distinguish these representations. Use the one required by the file or wire format.

use std::fmt;

use serde::de::Visitor;
use serde::{Deserializer, Serializer};

/// Writes the bytes as a single string of bytes.
pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_bytes(bytes)
}

/// Reads the byte string into an owned buffer.
pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
    struct Bytes;

    impl Visitor<'_> for Bytes {
        type Value = Vec<u8>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("bytes")
        }

        fn visit_bytes<E>(self, bytes: &[u8]) -> Result<Vec<u8>, E> {
            Ok(bytes.to_vec())
        }
    }

    deserializer.deserialize_bytes(Bytes)
}
