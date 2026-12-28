//! Byte-aligned elements shared by clip keys and vertex streams.

/// Declares a packed element: `$len` little-endian bytes with the derives every element shares.
/// Callers need `bytemuck` and `rkyv` with their derive features.
#[macro_export]
macro_rules! packed {
    ($(#[$meta:meta])* $name:ident, $len:literal) => {
        $(#[$meta])*
        #[derive(
            Clone,
            Copy,
            Debug,
            Default,
            PartialEq,
            Eq,
            Hash,
            bytemuck::Pod,
            bytemuck::Zeroable,
            rkyv::Archive,
            rkyv::Serialize,
            rkyv::Deserialize,
            rkyv::Portable,
            rkyv::bytecheck::CheckBytes,
        )]
        #[rkyv(as = $name)]
        #[bytecheck(crate = rkyv::bytecheck)]
        #[repr(transparent)]
        pub struct $name([u8; $len]);

        impl $name {
            /// The element as cooked data and the GPU hold it.
            pub const fn from_bytes(bytes: [u8; $len]) -> Self {
                Self(bytes)
            }

            pub const fn to_bytes(self) -> [u8; $len] {
                self.0
            }
        }
    };
}
