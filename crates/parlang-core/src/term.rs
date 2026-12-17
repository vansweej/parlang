//! Core term representation for the `ParLang` compiler core (Arc B).
//!
//! This module defines the small-Core term language: [`Term`] and [`Lit`].
//! It is a *desugared* intermediate representation, not the surface AST —
//! `let` and `letrec` are kept as distinct constructors (per SPJ 1987 ch.3-6,
//! which motivates an explicit `let`/`letrec` split in a small functional
//! core).
//!
//! # ADR: named binders vs. De Bruijn indices
//!
//! Arc B represents binders with symbolic names ([`Term::Var`], and the
//! binder-name fields of [`Term::Lam`]/[`Term::Let`]/[`Term::LetRec`]). This is
//! TAPL Section 6 ("Nameless Representation of Terms", p.97) *option (1)*:
//! symbolic names with explicit, capture-avoiding renaming performed on the
//! fly. We deliberately do NOT adopt option (2) — names under the Barendregt
//! convention — because TAPL notes that convention is not stable under
//! substitution: every substitution step must be followed by a renaming step
//! to restore the invariant.
//!
//! Why option (1) for Arc B: the only consumers of the Core AST in this arc
//! are the B4 builder (which constructs terms) and the B3 dumps (DOT and
//! text, which only read structure). Neither performs substitution, so named
//! binders carry no correctness cost here and keep the AST and its dumps
//! directly legible.
//!
//! ## Exit criteria
//!
//! This choice is revisitable and is inherited by Arc C. Arc B performs no
//! substitution, so the renaming cost is latent. Arc C settled the question
//! by shipping an environment-based evaluator: `Term::Lam` builds a closure
//! capturing its environment and `Term::App` extends that captured
//! environment rather than substituting into the term body, so no term-level
//! substitution occurs and the on-the-fly capture-avoiding renaming cost TAPL
//! describes for option (1) is therefore not incurred, as recorded in
//! `docs/adr/0001-arc-c-eval-model.md`.
//! The canonical exit is TAPL Section 6 *option (3)*, a nameless (De Bruijn)
//! representation requiring no renaming, using the shifting and substitution
//! operations of TAPL Section 6.2 (p.80) and the beta-reduction-with-shift
//! rule of TAPL Section 6.3 (p.81). The `let`/`letrec` split follows SPJ 1987
//! ch.3-6 and is orthogonal to this binder decision.

use crate::base_type::BaseType;
use std::rc::Rc;

/// A literal value in a Core term.
#[derive(Debug, Clone, PartialEq)]
pub enum Lit {
    /// A 64-bit signed integer literal.
    Int(i64),
    /// A boolean literal.
    Bool(bool),
    /// A 64-bit floating-point literal.
    Float(f64),
    /// The unit literal.
    Unit,
    /// A Unicode scalar value literal (a code point), like Haskell's `Char`.
    Char(char),
}

impl Lit {
    /// Returns the base type of this literal.
    #[must_use]
    pub fn base_type(&self) -> BaseType {
        match self {
            Lit::Int(_) => BaseType::Int,
            Lit::Bool(_) => BaseType::Bool,
            Lit::Float(_) => BaseType::Float,
            Lit::Unit => BaseType::Unit,
            Lit::Char(_) => BaseType::Char,
        }
    }
}

/// A single alternative in a [`Term::Case`] tag-switch.
///
/// Binders are positional and unannotated (like [`Term::Let`], unlike
/// [`Term::Lam`]): patterns are pre-flattened by elaboration, so an alt is
/// just a constructor name, the names to bind its fields to, and a body.
#[derive(Debug, Clone, PartialEq)]
pub struct Alt {
    /// The constructor name this alternative matches.
    pub con: String,
    /// Positional binder names, one per constructor field.
    pub binders: Vec<String>,
    /// The body evaluated when this alternative is selected, shared so the
    /// machine enters it without copying it.
    pub body: Rc<Term>,
}

/// A Core term.
///
/// Binders are named (`String`); see the module documentation for the ADR
/// covering that choice. The child terms of `Lam`, `App`, `Let`, `LetRec`,
/// `TyLam`, `TyApp` and the `Case` scrutinee are `Rc`-shared, so cloning one
/// of those nodes does not copy its children.
#[derive(Debug, Clone, PartialEq)]
pub enum Term {
    /// A variable reference by name.
    Var(String),
    /// A lambda abstraction: binder name, binder type, and body.
    Lam(String, crate::ty::Type, Rc<Term>),
    /// An application of a function term to an argument term.
    App(Rc<Term>, Rc<Term>),
    /// A non-recursive `let`: binder name, bound value, and body.
    Let(String, Rc<Term>, Rc<Term>),
    /// A recursive `letrec`: binder name, the recursive binder's declared type,
    /// bound value, and body (explicitly typed Core; see
    /// `docs/adr/0007-core-explicit-typing-and-lint.md`).
    LetRec(String, crate::ty::Type, Rc<Term>, Rc<Term>),
    /// A literal.
    Lit(Lit),
    /// A constructor application: constructor name, explicit type arguments
    /// (empty for reserved primitives and untyped construction), and ordered
    /// value arguments.
    Con(String, Vec<crate::ty::Type>, Vec<Term>),

    /// A type abstraction (System-F big lambda): a type binder, the binder's
    /// kind (`Kind::Star` for an ordinary type variable; see
    /// `docs/adr/0011-core-kinds.md`), and a body. Erased at runtime (see
    /// `docs/adr/0006-core-system-f-term-erasure.md`).
    TyLam(String, crate::kind::Kind, Rc<Term>),
    /// A type application: a term and the type it is applied to. Erased at
    /// runtime (see `docs/adr/0006-core-system-f-term-erasure.md`).
    TyApp(Rc<Term>, crate::ty::Type),

    /// A low-level tag-switch eliminator: a scrutinee and one alternative
    /// per constructor of its type (positional, unannotated binders). Rich
    /// patterns and exhaustiveness live in the surface/elaborator; see
    /// `docs/adr/0003-core-case-eliminator.md`.
    Case(Rc<Term>, Rc<[Alt]>),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_base_type_maps_correctly() {
        assert_eq!(Lit::Int(0).base_type(), BaseType::Int);
        assert_eq!(Lit::Bool(true).base_type(), BaseType::Bool);
        assert_eq!(Lit::Float(1.5).base_type(), BaseType::Float);
        assert_eq!(Lit::Unit.base_type(), BaseType::Unit);
        assert_eq!(Lit::Char('a').base_type(), BaseType::Char);
    }

    #[test]
    fn terms_are_structurally_comparable() {
        let a = Term::Lam(
            "x".to_string(),
            crate::ty::Type::Base(BaseType::Int),
            Rc::new(Term::Var("x".to_string())),
        );
        let b = Term::Lam(
            "x".to_string(),
            crate::ty::Type::Base(BaseType::Int),
            Rc::new(Term::Var("x".to_string())),
        );
        let c = Term::Var("y".to_string());
        assert_eq!(a, b);
        assert_ne!(a, c);
    }
}
