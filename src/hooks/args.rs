//! Extraction of arguments and return values from call frames (PDO and I/O functions).

use super::zstr;
use crate::ffi::*;

/// Index of the first argument slot, relative to `zend_execute_data`
/// (`ZEND_CALL_FRAME_SLOT` in the engine).
const CALL_FRAME_SLOT: usize =
    std::mem::size_of::<zend_execute_data>().div_ceil(std::mem::size_of::<zval>());

#[inline]
unsafe fn ztype(z: *const zval) -> u32 {
    (*z).u1.type_info & 0xff
}

/// Returns the first argument if it is a string (the SQL of `query`/`exec`/`prepare`).
///
/// # Safety
/// `ex` must be a valid frame of an internal function call.
pub unsafe fn first_string_arg(ex: *mut zend_execute_data) -> Option<String> {
    if (*ex).This.u2.num_args < 1 {
        return None;
    }
    // SAFETY: arguments are stored right after the frame header; at least one is present.
    let arg = ex.cast::<zval>().add(CALL_FRAME_SLOT);
    if ztype(arg) == IS_STRING {
        zstr((*arg).value.str_)
    } else {
        None
    }
}

/// Pointer to argument `n` (0-based) of an internal call, if it was passed.
///
/// # Safety
/// `ex` must be a valid frame of an internal function call.
unsafe fn nth_arg(ex: *mut zend_execute_data, n: usize) -> Option<*mut zval> {
    if ((*ex).This.u2.num_args as usize) <= n {
        return None;
    }
    // SAFETY: argument `n` is within the `num_args` stored after the frame header.
    Some(ex.cast::<zval>().add(CALL_FRAME_SLOT + n))
}

/// Handle of the object or resource passed as argument `n` (a `CurlHandle` in
/// PHP 8, a `resource` before).
///
/// # Safety
/// `ex` must be a valid frame of an internal function call.
pub unsafe fn handle_arg(ex: *mut zend_execute_data, n: usize) -> Option<u32> {
    let z = nth_arg(ex, n)?;
    match ztype(z) {
        IS_OBJECT if !(*z).value.obj.is_null() => Some((*(*z).value.obj).handle),
        // `handle` is a signed int in `zend_resource`; resource ids are never negative.
        IS_RESOURCE if !(*z).value.res.is_null() => u32::try_from((*(*z).value.res).handle).ok(),
        _ => None,
    }
}

/// Integer argument `n`.
///
/// # Safety
/// `ex` must be a valid frame of an internal function call.
#[allow(clippy::unnecessary_cast)] // zend_long is 32 bits on 32-bit builds
pub unsafe fn long_arg(ex: *mut zend_execute_data, n: usize) -> Option<i64> {
    let z = nth_arg(ex, n)?;
    (ztype(z) == IS_LONG).then(|| (*z).value.lval as i64)
}

/// String argument `n`.
///
/// # Safety
/// `ex` must be a valid frame of an internal function call.
pub unsafe fn string_arg(ex: *mut zend_execute_data, n: usize) -> Option<String> {
    let z = nth_arg(ex, n)?;
    if ztype(z) == IS_STRING {
        zstr((*z).value.str_)
    } else {
        None
    }
}

/// String stored at integer key `key` of the array passed as argument `n`.
///
/// # Safety
/// `ex` must be a valid frame of an internal function call.
pub unsafe fn array_string_at(ex: *mut zend_execute_data, n: usize, key: i64) -> Option<String> {
    let z = nth_arg(ex, n)?;
    if ztype(z) != IS_ARRAY || (*z).value.arr.is_null() {
        return None;
    }
    // SAFETY: the array is alive for the duration of the call; the lookup is read-only.
    #[allow(clippy::unnecessary_cast)]
    let v = zend_hash_index_find((*z).value.arr, key as _);
    if v.is_null() || ztype(v) != IS_STRING {
        return None;
    }
    zstr((*v).value.str_)
}

/// Handle of the object `$this` of a method call frame.
///
/// # Safety
/// `ex` must be a valid frame.
pub unsafe fn this_handle(ex: *mut zend_execute_data) -> Option<u32> {
    let this = std::ptr::addr_of!((*ex).This);
    if ztype(this) == IS_OBJECT && !(*this).value.obj.is_null() {
        Some((*(*this).value.obj).handle)
    } else {
        None
    }
}

/// String value of the property `name` of `$this` in a method frame (`None` if
/// the frame has no object, or the property is missing or not a string).
///
/// # Safety
/// `ex` must be a valid frame. The property must be declared by the class: reading
/// an undeclared one could run the object's `__get`.
pub unsafe fn this_string_prop(
    ex: *mut zend_execute_data,
    name: &std::ffi::CStr,
) -> Option<String> {
    let this = std::ptr::addr_of_mut!((*ex).This);
    if ztype(this) != IS_OBJECT || (*this).value.obj.is_null() {
        return None;
    }
    let obj = (*this).value.obj;
    let mut rv: zval = std::mem::zeroed();
    // SAFETY: `this` is a live object; `rv` is only used by the engine for magic getters.
    #[cfg(php8)]
    let p = zend_read_property(
        (*obj).ce,
        obj,
        name.as_ptr(),
        name.to_bytes().len(),
        Default::default(),
        &mut rv,
    );
    #[cfg(php7)]
    let p = zend_read_property(
        (*obj).ce,
        this,
        name.as_ptr(),
        name.to_bytes().len(),
        Default::default(),
        &mut rv,
    );
    if p.is_null() || ztype(p) != IS_STRING {
        return None;
    }
    zstr((*p).value.str_)
}

/// What a PDO call returned.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Ret {
    /// False if the call failed (exception, `false`, or no value).
    pub ok: bool,
    /// Integer result (rows affected for `exec`).
    pub int: Option<i64>,
    /// Handle of a returned object (the `PDOStatement` of `query`/`prepare`).
    pub object: Option<u32>,
    /// Length of a returned string (bytes read by `file_get_contents`, `fread`, ...).
    pub str_len: Option<u64>,
}

/// # Safety
/// `rv` must be null or point to the call's return value.
#[allow(clippy::unnecessary_cast)] // zend_long is 32 bits on 32-bit builds
pub unsafe fn inspect_return(rv: *const zval) -> Ret {
    if rv.is_null() {
        return Ret::default();
    }
    match ztype(rv) {
        IS_UNDEF | IS_NULL | IS_FALSE => Ret::default(),
        IS_LONG => Ret {
            ok: true,
            int: Some((*rv).value.lval as i64),
            ..Ret::default()
        },
        IS_STRING if !(*rv).value.str_.is_null() => Ret {
            ok: true,
            str_len: Some((*(*rv).value.str_).len as u64),
            ..Ret::default()
        },
        IS_OBJECT if !(*rv).value.obj.is_null() => Ret {
            ok: true,
            object: Some((*(*rv).value.obj).handle),
            ..Ret::default()
        },
        // PHP 7 cURL handles are resources; their id plays the role of an object handle.
        IS_RESOURCE if !(*rv).value.res.is_null() => Ret {
            ok: true,
            object: u32::try_from((*(*rv).value.res).handle).ok(),
            ..Ret::default()
        },
        _ => Ret {
            ok: true,
            ..Ret::default()
        },
    }
}
