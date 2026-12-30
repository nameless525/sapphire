//! The handle a VM loads, apart from the compiler that makes one, so a build with no compiler can hold it.

/// Immutable bytecode produced by the pinned compiler. Safe execution (`sapphire_script::ScriptVm::load`)
/// accepts this provenance-bearing type rather than arbitrary bytes: Luau's binary loader assumes
/// structurally valid bytecode. Deterministic instruction/library rules are still checked whenever the
/// script is loaded. A cooked file holds the bytes as a [`ScriptChunk`](crate::ScriptChunk).
///
/// Its bytes never change:
///
/// ```compile_fail,E0594
/// fn edit(script: &sapphire_bytecode::CookedScript) {
///     script.as_ref()[0] = 0;
/// }
/// ```
///
/// and nothing safe makes one of bytes:
///
/// ```compile_fail,E0133
/// let script = sapphire_bytecode::CookedScript::from_trusted_bytes(vec![9, 1, 0, 0, 0]);
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CookedScript {
    bytes: Vec<u8>,
}

impl CookedScript {
    /// What this build's compiler just made.
    #[cfg(feature = "compile")]
    pub(crate) const fn compiled(bytes: Vec<u8>) -> Self {
        Self { bytes }
    }

    /// Restores bytecode whose compiler provenance the caller has independently established.
    /// Instruction/library policy is checked by `sapphire_script::ScriptVm::load`, not by this constructor.
    ///
    /// # Safety
    ///
    /// `bytes` must be complete, unmodified, structurally valid output of the exact pinned Luau
    /// compiler whose VM will run them. A version tag or a successful [`check`](crate::check) alone does not
    /// prove this: that scan enforces deterministic operations, not every bytecode reference/register
    /// invariant. Untrusted, corrupted or edited bytes must not be admitted this way.
    #[must_use]
    pub unsafe fn from_trusted_bytes(bytes: Vec<u8>) -> Self {
        Self { bytes }
    }

    /// The bytes, for a cooked file.
    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}

impl AsRef<[u8]> for CookedScript {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}
