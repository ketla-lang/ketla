//! Compiler-side registry for methods declared `native` in the KDK.
//!
//! A KDK class declares a native method with a normal signature and the
//! `native` modifier. The compiler maps that declaration to a runtime
//! function, a data label, or a small code-generation pattern.

use crate::native_runtime as rt;
use crate::types::Type;

pub const OUTPUT_PRINT_STREAM_FULL: &str = "ketla.std.sys.io.OutputPrintStream";
pub const ERRPUT_PRINT_STREAM_FULL: &str = "ketla.std.sys.io.ErrputPrintStream";
pub const PRINT_STREAM_FULL: &str = "ketla.std.sys.io.PrintStream";
pub const OBJECT_FULL: &str = "ketla.lang.Object";
pub const CLASS_FULL: &str = "ketla.lang.Class";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeImpl {
    /// Tail-call a runtime function with the method's existing arguments.
    Runtime(&'static str),
    /// Return the address of a runtime data label (no arguments).
    DataLabel(&'static str),
    /// `println<T>` on a print stream: pick the printer by the concrete type
    /// argument during generic call generation and write to `fd`.
    Println(u32),
}

pub fn lookup(owner_full: &str, method_name: &str) -> Option<NativeImpl> {
    match (owner_full, method_name) {
        (OUTPUT_PRINT_STREAM_FULL, "instance") => {
            Some(NativeImpl::DataLabel(rt::OUT_STREAM_INSTANCE))
        }
        (OUTPUT_PRINT_STREAM_FULL, "println") => Some(NativeImpl::Println(rt::STDOUT_FD)),
        (ERRPUT_PRINT_STREAM_FULL, "instance") => {
            Some(NativeImpl::DataLabel(rt::ERR_STREAM_INSTANCE))
        }
        (ERRPUT_PRINT_STREAM_FULL, "println") => Some(NativeImpl::Println(rt::STDERR_FD)),
        (OBJECT_FULL, "getClass") => Some(NativeImpl::Runtime(rt::OBJECT_GET_CLASS)),
        (OBJECT_FULL, "hashCode") => Some(NativeImpl::Runtime(rt::OBJECT_HASH_CODE)),
        (OBJECT_FULL, "equals") => Some(NativeImpl::Runtime(rt::OBJECT_EQUALS)),
        _ => None,
    }
}

pub fn validate_generic_type_args(
    owner_full: &str,
    method_name: &str,
    type_args: &[Type],
) -> Result<(), String> {
    if matches!(
        owner_full,
        OUTPUT_PRINT_STREAM_FULL | ERRPUT_PRINT_STREAM_FULL | PRINT_STREAM_FULL
    ) && method_name == "println"
    {
        let Some(arg) = type_args.first() else {
            return Err("method `println` requires one type argument".to_string());
        };
        if type_args.len() != 1 {
            return Err("method `println` requires exactly one type argument".to_string());
        }
        if !arg.is_scalar() && !matches!(arg, Type::Class(_)) {
            return Err(format!(
                "`println` does not accept values of type `{}`",
                arg.name()
            ));
        }
    }
    Ok(())
}
