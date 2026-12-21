//! Graphviz DOT dumper for Core terms (Arc B, B3).
//!
//! This mirrors the surface-language DOT style so Core and surface graphs are
//! visually comparable. Node ids are generated in a stable pre-order. The
//! header is `digraph Core` (not `digraph AST`) so this dumper's output never
//! collides with the surface golden tests.

use std::fmt::Write as _;

use crate::term::{Alt, Lit, Term};

/// Renders a Core term as a Graphviz DOT document.
#[must_use]
pub fn core_to_dot(term: &Term) -> String {
    let mut out = String::from("digraph Core {\n");
    let mut ids = NodeIdGenerator { counter: 0 };
    emit(term, &mut ids, &mut out);
    out.push_str("}\n");
    out
}

/// Generates unique, stable node identifiers for the DOT output.
struct NodeIdGenerator {
    counter: usize,
}

impl NodeIdGenerator {
    fn next(&mut self) -> String {
        let n = self.counter;
        self.counter += 1;
        format!("node{n}")
    }
}

/// Escapes a raw label string for inclusion inside a DOT quoted label.
fn escape_label(raw: &str) -> String {
    let mut escaped = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// Emits a node for `term` and edges to its children, returning the node's id.
fn emit(term: &Term, ids: &mut NodeIdGenerator, out: &mut String) -> String {
    let id = ids.next();
    let label = escape_label(&node_label(term));
    let _ = writeln!(out, "  {id} [label=\"{label}\"];");
    for child in children(term) {
        let child_id = emit(child, ids, out);
        let _ = writeln!(out, "  {id} -> {child_id};");
    }
    if let Term::Case(_, alts) = term {
        for alt in alts.iter() {
            emit_alt(alt, id.as_str(), ids, out);
        }
    }
    id
}

/// Emits an intermediate alt node (labelled `Con binders`) under a `Case`
/// node, then the alt body as the alt node's child.
fn emit_alt(alt: &Alt, case_id: &str, ids: &mut NodeIdGenerator, out: &mut String) {
    let alt_id = ids.next();
    let mut label = alt.con.clone();
    if !alt.binders.is_empty() {
        label.push(' ');
        label.push_str(&alt.binders.join(" "));
    }
    let escaped = escape_label(&label);
    let _ = writeln!(out, "  {alt_id} [label=\"{escaped}\"];");
    let _ = writeln!(out, "  {case_id} -> {alt_id};");
    let body_id = emit(&alt.body, ids, out);
    let _ = writeln!(out, "  {alt_id} -> {body_id};");
}

/// Returns the DOT node label for a term.
fn node_label(term: &Term) -> String {
    match term {
        Term::Var(name) => format!("Var {name}"),
        Term::Lam(name, ty, _) => format!("Lam {name}: {ty}"),
        Term::App(_, _) => "App".to_string(),
        Term::Let(name, _, _) => format!("Let {name}"),
        Term::LetRec(name, ann, _, _) => format!("LetRec {name}: {ann}"),
        Term::Lit(lit) => lit_label(lit),
        Term::Con(name, _, _) => format!("Con {name}"),
        Term::TyLam(binder, kind, _) => {
            if kind.is_star() {
                format!("TyLam {binder}")
            } else {
                format!("TyLam {binder} : {kind}")
            }
        }
        Term::TyApp(_, ty) => format!("TyApp @{ty}"),
        Term::Case(_, _) => "Case".to_string(),
    }
}

/// Returns the DOT node label for a literal.
fn lit_label(lit: &Lit) -> String {
    match lit {
        Lit::Int(v) => format!("Lit {v}"),
        Lit::Bool(v) => format!("Lit {v}"),
        Lit::Float(v) => format!("Lit {v}"),
        Lit::Unit => "Lit ()".to_string(),
        Lit::Char(c) => format!("Lit {c:?}"),
    }
}

/// Returns the ordered child term references of a term.
fn children(term: &Term) -> Vec<&Term> {
    match term {
        Term::Var(_) | Term::Lit(_) => Vec::new(),
        Term::Lam(_, _, body) | Term::TyLam(_, _, body) | Term::TyApp(body, _) => {
            vec![body.as_ref()]
        }
        Term::App(func, arg) => vec![func.as_ref(), arg.as_ref()],
        Term::Let(_, value, body) | Term::LetRec(_, _, value, body) => {
            vec![value.as_ref(), body.as_ref()]
        }
        Term::Con(_, _, args) => args.iter().collect(),
        Term::Case(scrutinee, _) => vec![scrutinee.as_ref()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base_type::BaseType;
    use std::rc::Rc;

    #[test]
    fn identity_lambda_dumps_expected_nodes() {
        let term = Term::Lam(
            "x".to_string(),
            crate::ty::Type::Base(BaseType::Int),
            Rc::new(Term::Var("x".to_string())),
        );
        let dot = core_to_dot(&term);
        assert!(dot.starts_with("digraph Core {\n"), "header missing: {dot}");
        assert!(
            dot.contains("node0 [label=\"Lam x: Int\"];"),
            "lam node missing: {dot}"
        );
        assert!(
            dot.contains("node1 [label=\"Var x\"];"),
            "var node missing: {dot}"
        );
        assert!(dot.contains("node0 -> node1;"), "edge missing: {dot}");
    }

    #[test]
    fn escaping_quotes_in_char_literal() {
        let term = Term::Lit(Lit::Char('"'));
        let dot = core_to_dot(&term);
        assert!(dot.contains("\\\""), "quote not escaped: {dot}");
    }

    #[test]
    fn case_dumps_alt_nodes() {
        let term = Term::Case(
            Rc::new(Term::Var("s".to_string())),
            Rc::from([Alt {
                con: "Nil".to_string(),
                binders: vec![],
                body: Rc::new(Term::Lit(Lit::Int(0))),
            }]),
        );
        let dot = core_to_dot(&term);
        assert!(
            dot.contains("[label=\"Case\"];"),
            "case node missing: {dot}"
        );
        assert!(dot.contains("[label=\"Nil\"];"), "alt node missing: {dot}");
    }

    #[test]
    fn let_con_and_literal_labels() {
        let fields = [Term::Lit(Lit::Bool(true)), Term::Lit(Lit::Float(1.5))];
        let pair = Term::Con("Pair".to_string(), Vec::new(), Rc::from(fields));
        let unit_body = Rc::new(Term::Lit(Lit::Unit));
        let term = Term::Let("p".to_string(), Rc::new(pair), unit_body);
        let dot = core_to_dot(&term);
        let expected = [
            "node0 [label=\"Let p\"];",
            "node1 [label=\"Con Pair\"];",
            "node2 [label=\"Lit true\"];",
            "node3 [label=\"Lit 1.5\"];",
            "node4 [label=\"Lit ()\"];",
            "node1 -> node3;",
        ];
        for needle in expected {
            assert!(dot.contains(needle), "missing {needle}: {dot}");
        }
    }

    #[test]
    fn backslash_newline_and_alt_binders() {
        let cons = Alt {
            con: "Cons".to_string(),
            binders: vec!["h".to_string(), "t".to_string()],
            body: Rc::new(Term::Lit(Lit::Char('\\'))),
        };
        let scrutinee = Rc::new(Term::Var("a\nb".to_string()));
        let term = Term::Case(scrutinee, Rc::from([cons]));
        let dot = core_to_dot(&term);
        let expected = [
            "[label=\"Var a\\nb\"];",
            "[label=\"Cons h t\"];",
            "[label=\"Lit '\\\\\\\\'\"];",
        ];
        for needle in expected {
            assert!(dot.contains(needle), "missing {needle}: {dot}");
        }
    }

    #[test]
    fn tylam_tyapp_dot_labels() {
        let tl = Term::TyLam(
            "a".to_string(),
            crate::kind::Kind::Star,
            Rc::new(Term::Var("x".to_string())),
        );
        let dot = core_to_dot(&tl);
        assert!(dot.contains("[label=\"TyLam a\"];"), "tylam label: {dot}");
        let hk = Term::TyLam(
            "f".to_string(),
            crate::kind::Kind::arrow(crate::kind::Kind::Star, crate::kind::Kind::Star),
            Rc::new(Term::Var("x".to_string())),
        );
        let hk_dot = core_to_dot(&hk);
        assert!(
            hk_dot.contains("[label=\"TyLam f : * -> *\"];"),
            "hk label: {hk_dot}"
        );
        let ta = Term::TyApp(
            Rc::new(Term::Var("f".to_string())),
            crate::ty::Type::Base(BaseType::Int),
        );
        let dot2 = core_to_dot(&ta);
        assert!(
            dot2.contains("[label=\"TyApp @Int\"];"),
            "tyapp label: {dot2}"
        );
    }
}
