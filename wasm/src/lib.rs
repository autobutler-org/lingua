//! The playground compiler as a `wasm32-unknown-unknown` dynamic library.
//!
//! The page copies UTF-8 source into [`lingua_alloc`], calls [`lingua_compile`]
//! or [`lingua_compile_in`], and reads a little-endian `u32` length plus JSON
//! bytes. [`lingua_free`] releases that pointer. [`lingua_compile`] uses the
//! module `factorial`. [`lingua_compile_in`] takes the module key as well, so a
//! sample other than factorial keeps its name in the dumps. [`lingua_compile_wasm`]
//! returns a module the page can run instead of JSON. The native CLI, the
//! ELF linker, and provider effects are not part of this entry.

use std::alloc::{Layout, alloc, dealloc, handle_alloc_error};

const MODULE: &str = "factorial";

/// Allocates `size` bytes. A zero size returns a dangling non-null pointer.
///
/// # Safety
///
/// Free the pointer once with [`lingua_dealloc`] and the same `size`.
#[must_use]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lingua_alloc(size: usize) -> *mut u8 {
    if size == 0 {
        return std::ptr::without_provenance_mut(1);
    }
    let layout = layout_of(size);
    let ptr = unsafe { alloc(layout) };
    if ptr.is_null() {
        handle_alloc_error(layout);
    }
    ptr
}

/// Releases a pointer from [`lingua_alloc`].
///
/// # Safety
///
/// `ptr` came from [`lingua_alloc`] with this `size`, and this is the one free.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lingua_dealloc(ptr: *mut u8, size: usize) {
    if size == 0 || ptr.is_null() {
        return;
    }
    unsafe { dealloc(ptr, layout_of(size)) }
}

/// Compiles the UTF-8 source at `ptr`.
///
/// The returned pointer's first four bytes are the JSON length, little-endian,
/// and the following bytes are the JSON object. Pass the pointer to [`lingua_free`].
///
/// # Safety
///
/// `ptr` is readable for `len` bytes. A `len` of 0 does not read `ptr`.
#[must_use]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lingua_compile(ptr: *const u8, len: usize) -> *mut u8 {
    leak_prefixed(compile_bytes(MODULE.as_bytes(), slice(ptr, len)).as_bytes())
}

/// Compiles the UTF-8 source at `src` as module `key`.
///
/// The return value has the same layout as [`lingua_compile`].
///
/// # Safety
///
/// `key` is readable for `key_len` bytes and `src` for `src_len` bytes. A
/// length of 0 does not read that pointer.
#[must_use]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lingua_compile_in(
    key: *const u8,
    key_len: usize,
    src: *const u8,
    src_len: usize,
) -> *mut u8 {
    leak_prefixed(compile_bytes(slice(key, key_len), slice(src, src_len)).as_bytes())
}

/// Compiles the UTF-8 source at `src` as module `key` to a standalone wasm32 module.
///
/// The return value has the same layout as [`lingua_compile`], with the module's
/// bytes in place of the JSON. When the source does not compile, the bytes are the
/// diagnostic text instead. Only a module starts with `\0asm`.
///
/// # Safety
///
/// As [`lingua_compile_in`].
#[must_use]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lingua_compile_wasm(
    key: *const u8,
    key_len: usize,
    src: *const u8,
    src_len: usize,
) -> *mut u8 {
    leak_prefixed(&wasm_bytes(slice(key, key_len), slice(src, src_len)))
}

fn wasm_bytes(key: &[u8], source: &[u8]) -> Vec<u8> {
    let (Ok(key), Ok(source)) = (std::str::from_utf8(key), std::str::from_utf8(source)) else {
        return b"source is not UTF-8\n".to_vec();
    };
    lingua::playground::compile_wasm(key, source).unwrap_or_else(String::into_bytes)
}

fn slice<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if len == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(ptr, len) }
    }
}

fn compile_bytes(key: &[u8], source: &[u8]) -> String {
    let (Ok(key), Ok(source)) = (std::str::from_utf8(key), std::str::from_utf8(source)) else {
        let message = "source is not UTF-8\n".to_owned();
        return lingua::playground::encode(&lingua::playground::Views {
            tokens: message.clone(),
            ast: message.clone(),
            tir: message.clone(),
            lir: message.clone(),
            assembly: message.clone(),
            run: message,
        });
    };
    lingua::playground::compile_json(key, source)
}

/// Releases a pointer from [`lingua_compile`], [`lingua_compile_in`], or
/// [`lingua_compile_wasm`].
///
/// # Safety
///
/// `ptr` came from one of those, and this is the one free.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lingua_free(ptr: *mut u8) {
    if ptr.is_null() {
        return;
    }
    unsafe {
        let len = u32::from_le_bytes(ptr.cast::<[u8; 4]>().read()) as usize;
        dealloc(ptr, layout_of(4 + len));
    }
}

fn layout_of(size: usize) -> Layout {
    Layout::from_size_align(size, 1).unwrap_or_else(|_| handle_alloc_error(Layout::new::<u8>()))
}

fn leak_prefixed(payload: &[u8]) -> *mut u8 {
    let Ok(len) = u32::try_from(payload.len()) else {
        return leak_prefixed(b"{\"tokens\":\"output too large\\n\"}");
    };
    let total = 4 + len as usize;
    let layout = layout_of(total);
    let ptr = unsafe { alloc(layout) };
    if ptr.is_null() {
        handle_alloc_error(layout);
    }
    unsafe {
        ptr.cast::<[u8; 4]>().write(len.to_le_bytes());
        std::ptr::copy_nonoverlapping(payload.as_ptr(), ptr.add(4), len as usize);
    }
    ptr
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(ptr: *mut u8) -> String {
        let len = unsafe { u32::from_le_bytes(ptr.cast::<[u8; 4]>().read()) } as usize;
        let bytes = unsafe { std::slice::from_raw_parts(ptr.add(4), len) };
        std::str::from_utf8(bytes)
            .expect("json is utf-8")
            .to_owned()
    }

    #[test]
    fn factorial_json_round_trips_through_the_c_abi() {
        let source = include_str!("../../tests/e2e/factorial.lf");
        let bytes = source.as_bytes();
        let ptr = unsafe { lingua_alloc(bytes.len()) };
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len()) };
        let out = unsafe { lingua_compile(ptr, bytes.len()) };
        unsafe { lingua_dealloc(ptr, bytes.len()) };
        let json = text_of(out);
        unsafe { lingua_free(out) };
        assert!(
            json.starts_with("{\"tokens\":\"1:1 Keyword(Fn)\\n"),
            "{json}"
        );
        assert!(json.contains("2432902008176640000\\n"));
        assert!(json.contains("TEXT factorial.factorial(SB)\\n"));
    }

    #[test]
    fn bytes_that_are_not_utf8_are_an_error_on_every_panel() {
        let ptr = unsafe { lingua_alloc(1) };
        unsafe { ptr.write(0xff) };
        let out = unsafe { lingua_compile(ptr, 1) };
        unsafe { lingua_dealloc(ptr, 1) };
        let json = text_of(out);
        unsafe { lingua_free(out) };
        assert!(json.contains("source is not UTF-8"), "{json}");
        assert_eq!(json.matches("source is not UTF-8").count(), 6);
    }

    #[test]
    fn compile_in_uses_the_module_key() {
        let json = compile_in(b"hello", include_str!("../../tests/e2e/hello.lf"));
        assert!(json.contains("(module \\\"hello\\\""));
        assert!(json.contains("hello, world\\n"));
        assert!(json.contains("TEXT hello.main(SB)\\n"));
    }

    #[test]
    fn compile_wasm_returns_a_module_or_a_diagnostic() {
        let compile = |key: &[u8], src: &[u8]| {
            let out =
                unsafe { lingua_compile_wasm(key.as_ptr(), key.len(), src.as_ptr(), src.len()) };
            let len = unsafe { u32::from_le_bytes(out.cast::<[u8; 4]>().read()) } as usize;
            let bytes = unsafe { std::slice::from_raw_parts(out.add(4), len) }.to_vec();
            unsafe { lingua_free(out) };
            bytes
        };
        let module = compile(b"hello", include_bytes!("../../tests/e2e/hello.lf"));
        assert!(module.starts_with(b"\0asm\x01\0\0\0"));
        assert!(compile(b"hello", b"!").starts_with(b"L004"));
        assert_eq!(compile(b"hello", &[0xff]), b"source is not UTF-8\n");
    }

    #[test]
    fn tail_calls_a_million_deep_run() {
        let source = include_str!("../../tests/e2e/tail_recursion.lf");
        let json = compile_in(b"tail_recursion", &source.replace("100000000", "1000000"));
        assert!(
            json.ends_with("\"run\":\"deep 1000000\\ncount 1000000\\n\"}"),
            "{json}"
        );
    }

    fn compile_in(key: &[u8], source: &str) -> String {
        let src = source.as_bytes();
        let key_ptr = unsafe { lingua_alloc(key.len()) };
        let src_ptr = unsafe { lingua_alloc(src.len()) };
        unsafe {
            std::ptr::copy_nonoverlapping(key.as_ptr(), key_ptr, key.len());
            std::ptr::copy_nonoverlapping(src.as_ptr(), src_ptr, src.len());
        }
        let out = unsafe { lingua_compile_in(key_ptr, key.len(), src_ptr, src.len()) };
        unsafe {
            lingua_dealloc(key_ptr, key.len());
            lingua_dealloc(src_ptr, src.len());
        }
        let json = text_of(out);
        unsafe { lingua_free(out) };
        json
    }
}
