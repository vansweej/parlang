//! Program and REPL result output (TM-8d): a run prints the `show` text of
//! its result, byte-identical on the surface evaluator and on Core.
//!
//! A result whose type prints natively (see [`prints_natively`]) is printed
//! straight from its value with the `parlang_core::show_text` forms, which
//! are exactly the texts of the built-in `Show` instances, so it needs no
//! string type. Any other result was checked as `$show body` (see
//! [`crate::typechecker::typecheck_program_output_with_env`]), so its value
//! is the `show` string, which is decoded here by shape.

use std::collections::HashMap;

use crate::eval::Value;
use crate::types::Type;
use parlang_core::show_text::{char_text, float_text, int_text};
use parlang_core::Value as CoreValue;

/// Name of the built-in `Ordering` type.
const ORDERING: &str = "Ordering";

/// Whether a result of type `ty` prints natively: `Int`, `Bool`, `Char`,
/// `Float`, `Unit` and `Ordering`, and tuples and non-empty records of such
/// types. Their native text equals their `show` text.
pub fn prints_natively(ty: &Type) -> bool {
    match ty {
        Type::Int | Type::Bool | Type::Char | Type::Float | Type::Unit => true,
        Type::SumType(name, args) => name == ORDERING && args.is_empty(),
        Type::Tuple(items) => items.iter().all(prints_natively),
        Type::Record(fields) => !fields.is_empty() && fields.values().all(prints_natively),
        Type::Fun(..) | Type::Var(_) | Type::VarApp(..) => false,
    }
}

/// The output text of the surface result `value` of a program whose body
/// has type `shown`: its native text when `shown` prints natively, else
/// the decoded `show` string `value`.
///
/// # Errors
///
/// `output error: ...` when `value` does not have the shape `shown` implies.
pub fn surface_output(value: &Value, shown: &Type) -> Result<String, String> {
    let text = if prints_natively(shown) {
        surface_native(value, shown)
    } else {
        surface_string(value)
    };
    text.ok_or_else(shape_error)
}

/// The output text of the Core result `value` of a program whose body has
/// type `shown`, exactly as [`surface_output`] prints the surface result.
///
/// # Errors
///
/// `output error: ...` when `value` does not have the shape `shown` implies.
pub fn core_output(value: &CoreValue, shown: &Type) -> Result<String, String> {
    let text = if prints_natively(shown) {
        core_native(value, shown)
    } else {
        core_string(value)
    };
    text.ok_or_else(shape_error)
}

/// The error for a result whose value does not match its type.
fn shape_error() -> String {
    "output error: the result does not have its expected shape".to_string()
}

/// The native text of the surface value `value` of native type `ty`.
fn surface_native(value: &Value, ty: &Type) -> Option<String> {
    match (value, ty) {
        (Value::Int(n), Type::Int) => Some(int_text(*n)),
        (Value::Bool(b), Type::Bool) => Some(b.to_string()),
        (Value::Char(c), Type::Char) => Some(char_text(*c)),
        (Value::Float(x), Type::Float) => Some(float_text(*x)),
        (Value::Tuple(items), Type::Unit) if items.is_empty() => Some("()".to_string()),
        (Value::Variant(ctor, args), Type::SumType(..)) if args.is_empty() => Some(ctor.clone()),
        (Value::Tuple(items), Type::Tuple(types)) if items.len() == types.len() => {
            let parts = items
                .iter()
                .zip(types)
                .map(|(item, part_ty)| surface_native(item, part_ty))
                .collect();
            tuple_text(parts)
        }
        (Value::Record(fields), Type::Record(types)) => {
            let names = sorted_names(types);
            let parts = names
                .iter()
                .map(|name| surface_native(fields.get(*name)?, types.get(*name)?))
                .collect();
            record_text(&names, parts)
        }
        _ => None,
    }
}

/// The native text of the Core value `value` of native type `ty`; tuples
/// and records are constructors, record fields in sorted-name order.
fn core_native(value: &CoreValue, ty: &Type) -> Option<String> {
    match (value, ty) {
        (CoreValue::Int(n), Type::Int) => Some(int_text(*n)),
        (CoreValue::Bool(b), Type::Bool) => Some(b.to_string()),
        (CoreValue::Char(c), Type::Char) => Some(char_text(*c)),
        (CoreValue::Float(x), Type::Float) => Some(float_text(*x)),
        (CoreValue::Unit, Type::Unit) => Some("()".to_string()),
        (CoreValue::Con(ctor, args), Type::SumType(..)) if args.is_empty() => Some(ctor.clone()),
        (CoreValue::Con(_, items), Type::Tuple(types)) if items.len() == types.len() => {
            let parts = items
                .iter()
                .zip(types)
                .map(|(item, part_ty)| core_native(item, part_ty))
                .collect();
            tuple_text(parts)
        }
        (CoreValue::Con(_, items), Type::Record(types)) if items.len() == types.len() => {
            let names = sorted_names(types);
            let parts = names
                .iter()
                .zip(items)
                .map(|(name, item)| core_native(item, types.get(*name)?))
                .collect();
            record_text(&names, parts)
        }
        _ => None,
    }
}

/// The field names of a record type, sorted.
fn sorted_names(fields: &HashMap<String, Type>) -> Vec<&String> {
    let mut names: Vec<&String> = fields.keys().collect();
    names.sort();
    names
}

/// `(p1, p2)` from the native texts of the parts; `None` if any is missing.
fn tuple_text(parts: Option<Vec<String>>) -> Option<String> {
    Some(format!("({})", parts?.join(", ")))
}

/// `{a: p1, b: p2}` from the sorted field `names` and the native texts of
/// their values; `None` if any is missing.
fn record_text(names: &[&String], parts: Option<Vec<String>>) -> Option<String> {
    let parts = parts?;
    let fields: Vec<String> = names
        .iter()
        .zip(&parts)
        .map(|(name, part)| format!("{name}: {part}"))
        .collect();
    Some(format!("{{{}}}", fields.join(", ")))
}

/// The text of a surface `List Char` value: a nullary constructor ends it
/// and a binary constructor with a `Char` head adds that char. Iterative,
/// so long strings need no deep stack.
fn surface_string(value: &Value) -> Option<String> {
    let mut text = String::new();
    let mut rest = value;
    loop {
        match rest {
            Value::Variant(_, fields) if fields.is_empty() => return Some(text),
            Value::Variant(_, fields) => {
                let [Value::Char(c), tail] = fields.as_slice() else {
                    return None;
                };
                text.push(*c);
                rest = tail;
            }
            _ => return None,
        }
    }
}

/// The text of a Core `List Char` value, decoded like [`surface_string`].
fn core_string(value: &CoreValue) -> Option<String> {
    let mut text = String::new();
    let mut rest = value;
    loop {
        match rest {
            CoreValue::Con(_, fields) if fields.is_empty() => return Some(text),
            CoreValue::Con(_, fields) => {
                let [CoreValue::Char(c), tail] = fields.as_slice() else {
                    return None;
                };
                text.push(*c);
                rest = tail;
            }
            _ => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` as a surface `Cons`/`Nil` list of chars.
    fn surface_list(text: &str) -> Value {
        let nil = Value::Variant("Nil".to_string(), Vec::new());
        text.chars().rev().fold(nil, |tail, c| {
            Value::Variant("Cons".to_string(), vec![Value::Char(c), tail])
        })
    }

    /// `text` as a Core `Cons`/`Nil` list of chars; decoding goes by shape,
    /// so linked names such as `#prelude.Cons` decode alike.
    fn core_list(text: &str) -> CoreValue {
        let nil = CoreValue::Con("Nil".to_string(), Vec::new());
        text.chars().rev().fold(nil, |tail, c| {
            CoreValue::Con("Cons".to_string(), vec![CoreValue::Char(c), tail])
        })
    }

    #[test]
    fn native_types() {
        assert!(prints_natively(&Type::Tuple(vec![Type::Int, Type::Float])));
        assert!(!prints_natively(&Type::Record(HashMap::new())));
        let string = Type::SumType("List".to_string(), vec![Type::Char]);
        assert!(!prints_natively(&string));
        let ordering = Type::SumType(ORDERING.to_string(), Vec::new());
        assert!(prints_natively(&ordering));
    }

    #[test]
    fn native_results_print_alike_on_both_evaluators() {
        let ty = Type::Tuple(vec![Type::Int, Type::Float, Type::Char, Type::Unit]);
        let surface = Value::Tuple(vec![
            Value::Int(-1),
            Value::Float(2.0),
            Value::Char('\n'),
            Value::Tuple(Vec::new()),
        ]);
        let core = CoreValue::Con(
            "(,,,)".to_string(),
            vec![
                CoreValue::Int(-1),
                CoreValue::Float(2.0),
                CoreValue::Char('\n'),
                CoreValue::Unit,
            ],
        );
        let expected = "(-1, 2.0, '\\n', ())".to_string();
        assert_eq!(surface_output(&surface, &ty), Ok(expected.clone()));
        assert_eq!(core_output(&core, &ty), Ok(expected));
        let record = Type::Record(HashMap::from([
            ("b".to_string(), Type::Bool),
            ("a".to_string(), Type::Int),
        ]));
        let fields = Value::Record(HashMap::from([
            ("b".to_string(), Value::Bool(true)),
            ("a".to_string(), Value::Int(1)),
        ]));
        let con = CoreValue::Con(
            "{a,b}".to_string(),
            vec![CoreValue::Int(1), CoreValue::Bool(true)],
        );
        let text = "{a: 1, b: true}".to_string();
        assert_eq!(surface_output(&fields, &record), Ok(text.clone()));
        assert_eq!(core_output(&con, &record), Ok(text));
        let ordering = Type::SumType(ORDERING.to_string(), Vec::new());
        let less = Value::Variant("LT".to_string(), Vec::new());
        assert_eq!(surface_output(&less, &ordering), Ok("LT".to_string()));
    }

    #[test]
    fn shown_results_are_decoded_strings() {
        let var = Type::Var(crate::types::TypeVar(0));
        let list = Type::SumType("List".to_string(), vec![var]);
        let shown = surface_output(&surface_list("[1, 2]"), &list);
        assert_eq!(shown, Ok("[1, 2]".to_string()));
        let quoted = core_output(&core_list("\"hi\""), &list);
        assert_eq!(quoted, Ok("\"hi\"".to_string()));
        assert!(surface_output(&Value::Int(1), &list).is_err());
        assert!(core_output(&CoreValue::Int(1), &list).is_err());
    }
}
