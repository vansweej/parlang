//! Shared metadata for the built-in `Show` text primitives (TM-8b).

/// Returns `(indexed, in_string)` for a known `$show_*` primitive name, or
/// `None` if `name` is not one of them.
///
/// `indexed` is true for the `_at` primitives (which take an extra index
/// argument); `in_string` is true for the `_str_` primitives, which operate
/// on a `Char` subject rather than an `Int`/`Float`/`Char` subject.
pub fn prim_shape(name: &str) -> Option<(bool, bool)> {
    match name {
        "$show_len" => Some((false, false)),
        "$show_at" => Some((true, false)),
        "$show_str_len" => Some((false, true)),
        "$show_str_at" => Some((true, true)),
        _ => None,
    }
}
