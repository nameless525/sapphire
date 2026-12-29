//! Contains definitions from `luacode.h`.

use std::marker::{PhantomData, PhantomPinned};
use std::os::raw::{c_char, c_int, c_void};
use std::{ptr, slice};

#[repr(C)]
#[non_exhaustive]
pub struct lua_CompileOptions {
    pub optimizationLevel: c_int,
    pub debugLevel: c_int,
    pub typeInfoLevel: c_int,
    pub coverageLevel: c_int,
    pub vectorLib: *const c_char,
    pub vectorCtor: *const c_char,
    pub vectorType: *const c_char,
    pub vectorPrecision: c_int,
    pub mutableGlobals: *const *const c_char,
    pub userdataTypes: *const *const c_char,
    pub librariesWithKnownMembers: *const *const c_char,
    pub libraryMemberTypeCallback: Option<lua_LibraryMemberTypeCallback>,
    pub libraryMemberConstantCallback: Option<lua_LibraryMemberConstantCallback>,
    pub disabledBuiltins: *const *const c_char,
}

impl Default for lua_CompileOptions {
    fn default() -> Self {
        Self {
            optimizationLevel: 1,
            debugLevel: 1,
            typeInfoLevel: 0,
            coverageLevel: 0,
            vectorLib: ptr::null(),
            vectorCtor: ptr::null(),
            vectorType: ptr::null(),
            vectorPrecision: 0,
            mutableGlobals: ptr::null(),
            userdataTypes: ptr::null(),
            librariesWithKnownMembers: ptr::null(),
            libraryMemberTypeCallback: None,
            libraryMemberConstantCallback: None,
            disabledBuiltins: ptr::null(),
        }
    }
}

#[repr(C)]
pub struct lua_CompileConstant {
    _data: [u8; 0],
    _marker: PhantomData<(*mut u8, PhantomPinned)>,
}

/// Type table tags
#[doc(hidden)]
#[repr(i32)]
#[non_exhaustive]
pub enum luau_BytecodeType {
    Nil = 0,
    Boolean,
    Number,
    String,
    Table,
    Function,
    Thread,
    UserData,
    Vector,
    Buffer,

    Any = 15,
}

pub type lua_LibraryMemberTypeCallback =
    unsafe extern "C-unwind" fn(library: *const c_char, member: *const c_char) -> c_int;

pub type lua_LibraryMemberConstantCallback = unsafe extern "C-unwind" fn(
    library: *const c_char,
    member: *const c_char,
    constant: *mut lua_CompileConstant,
);

#[cfg(feature = "luau-compiler")]
unsafe extern "C" {
    pub fn luau_set_compile_constant_nil(cons: *mut lua_CompileConstant);
    pub fn luau_set_compile_constant_boolean(cons: *mut lua_CompileConstant, b: c_int);
    pub fn luau_set_compile_constant_number(cons: *mut lua_CompileConstant, n: f64);
    pub fn luau_set_compile_constant_integer64(cons: *mut lua_CompileConstant, l: i64);
    pub fn luau_set_compile_constant_vector(cons: *mut lua_CompileConstant, x: f32, y: f32, z: f32, w: f32);
    pub fn luau_set_compile_constant_vectord(cons: *mut lua_CompileConstant, x: f64, y: f64, z: f64, w: f64);
    pub fn luau_set_compile_constant_string(cons: *mut lua_CompileConstant, s: *const c_char, l: usize);
}

#[cfg(feature = "luau-compiler")]
unsafe extern "C-unwind" {
    #[link_name = "luau_compile"]
    pub fn luau_compile_(
        source: *const c_char,
        size: usize,
        options: *mut lua_CompileOptions,
        outsize: *mut usize,
    ) -> *mut c_char;
}

unsafe extern "C" {
    fn free(p: *mut c_void);
}

#[cfg(not(feature = "luau-compiler"))]
pub use no_compiler::*;

/// What stands in the compiler's place in a build without it. Nothing here names a symbol of Luau's compiler,
/// so the linker takes none of it from the archives.
#[cfg(not(feature = "luau-compiler"))]
mod no_compiler {
    use super::*;

    /// The one chunk `mlua` 0.12.2 compiles for itself, each time it makes a VM: the function `require` is
    /// (`mlua`'s `src/luau/require.rs`). And what Luau 0.740's compiler makes of it by `mlua`'s default options,
    /// which Sapphire's `scripts_baked` test holds it to. A VM comes out as one made with a compiler does.
    const MLUA_REQUIRE: &[u8] = include_bytes!("mlua_require.luau");
    const MLUA_REQUIRE_COMPILED: &[u8] = include_bytes!("mlua_require.luauc");

    /// As the compiler returns an error: version 0, which `luau_load` refuses, then the message.
    const REFUSAL: &[u8] = b"\0:1: this build has no Luau compiler";

    unsafe extern "C" {
        fn malloc(size: usize) -> *mut c_void;
    }

    /// Refuses any source but `mlua`'s own. The caller frees what this returns, as it does the compiler's.
    pub unsafe fn luau_compile_(
        source: *const c_char,
        size: usize,
        _options: *mut lua_CompileOptions,
        outsize: *mut usize,
    ) -> *mut c_char {
        let mluas_own = size == MLUA_REQUIRE.len()
            && slice::from_raw_parts(source as *const u8, size) == MLUA_REQUIRE;
        let made = if mluas_own { MLUA_REQUIRE_COMPILED } else { REFUSAL };
        let data = malloc(made.len()) as *mut u8;
        if data.is_null() {
            std::process::abort();
        }
        ptr::copy_nonoverlapping(made.as_ptr(), data, made.len());
        *outsize = made.len();
        data as *mut c_char
    }

    // Only the compiler calls back for a constant, so none of these ever runs.
    pub unsafe fn luau_set_compile_constant_nil(_: *mut lua_CompileConstant) {}
    pub unsafe fn luau_set_compile_constant_boolean(_: *mut lua_CompileConstant, _: c_int) {}
    pub unsafe fn luau_set_compile_constant_number(_: *mut lua_CompileConstant, _: f64) {}
    pub unsafe fn luau_set_compile_constant_integer64(_: *mut lua_CompileConstant, _: i64) {}
    pub unsafe fn luau_set_compile_constant_vector(
        _: *mut lua_CompileConstant,
        _: f32,
        _: f32,
        _: f32,
        _: f32,
    ) {
    }
    pub unsafe fn luau_set_compile_constant_vectord(
        _: *mut lua_CompileConstant,
        _: f64,
        _: f64,
        _: f64,
        _: f64,
    ) {
    }
    pub unsafe fn luau_set_compile_constant_string(_: *mut lua_CompileConstant, _: *const c_char, _: usize) {}
}

pub unsafe fn luau_compile(source: &[u8], mut options: lua_CompileOptions) -> Vec<u8> {
    let mut outsize = 0;
    let data_ptr = luau_compile_(
        source.as_ptr() as *const c_char,
        source.len(),
        &mut options,
        &mut outsize,
    );
    assert!(!data_ptr.is_null(), "luau_compile failed");
    let data = slice::from_raw_parts(data_ptr as *mut u8, outsize).to_vec();
    free(data_ptr as *mut c_void);
    data
}
