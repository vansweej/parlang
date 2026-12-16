//! Scope-aware renaming of one module's AST to linked names.
//!
//! Value references resolve to local binders first, then to the module's own
//! values defined earlier, then to imports, then to the implicitly imported
//! prelude (`Scope::fallback`), then to built-ins. Constructor, type and
//! class references resolve to the whole module's own entities, then to
//! imports, then to the prelude, then to built-ins. Type variables are never
//! renamed.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use crate::ast::{Decl, Expr, Pattern, TypeAnnotation, TypeExpr};

use super::link::{LinkTable, Ns};
use super::{split_qualifier, ModuleError, ModuleGraph, Names, Origin};

/// Result of a renaming step.
type Res<T> = Result<T, ModuleError>;

/// Constructors of a `data` declaration with their argument types.
type Ctors = Vec<(String, Vec<TypeAnnotation>)>;

/// The built-in `show` method, whose use keeps the string type alive.
const BUILTIN_SHOW: &str = "show";

/// Renames module `module` of `graph` to linked names. Returns its
/// declarations without `module`, `import` and fixity declarations, and its
/// renamed body when it is the root (`None` otherwise). Expression-level
/// `data` / `type ... in` names count as module-wide entities.
///
/// # Errors
///
/// Returns [`ModuleError::UnknownQualifier`] for a qualifier that names no
/// import alias, [`ModuleError::NotInScope`] or [`ModuleError::AmbiguousName`].
pub(super) fn rename_module(
    graph: &ModuleGraph,
    table: &LinkTable,
    module: usize,
) -> Res<(Vec<Decl>, Option<Expr>)> {
    Renamer {
        graph,
        table,
        module,
        defined: BTreeSet::new(),
        locals: Vec::new(),
        outer: None,
        used: None,
    }
    .run()
}

/// Renames the root of `graph`, a REPL input, against the names earlier
/// inputs linked (`outer`). A name the input neither defines nor imports
/// refers to `outer` before the built-ins, and stays as written when `outer`
/// has no entry for it, so the type checker reports it as before.
///
/// # Errors
///
/// As [`rename_module`], except that an unknown unqualified name is not an
/// error.
pub(super) fn rename_line(
    graph: &ModuleGraph,
    table: &LinkTable,
    outer: &Outer<'_>,
) -> Res<(Vec<Decl>, Option<Expr>)> {
    Renamer {
        graph,
        table,
        module: table.root,
        defined: BTreeSet::new(),
        locals: Vec::new(),
        outer: Some(outer),
        used: None,
    }
    .run()
}

/// The graph entities each declaration of module `module` refers to, in
/// declaration order, followed by the ones its body refers to (empty unless
/// it is the root). An unresolved or ambiguous name refers to nothing here;
/// the real renaming reports it.
///
/// # Errors
///
/// None in practice; the `Result` mirrors [`rename_module`].
pub(super) fn references(
    graph: &ModuleGraph,
    table: &LinkTable,
    module: usize,
) -> Res<Vec<BTreeSet<Origin>>> {
    let used = RefCell::new(BTreeSet::new());
    let mut renamer = Renamer {
        graph,
        table,
        module,
        defined: BTreeSet::new(),
        locals: Vec::new(),
        outer: None,
        used: Some(&used),
    };
    let program = &graph.modules[module].program;
    let mut out = Vec::new();
    for decl in &program.decls {
        renamer.decl(decl.clone())?;
        out.push(used.take());
    }
    if let (Some(body), true) = (&program.body, module == table.root) {
        renamer.expr(body.clone())?;
        let shows = output_may_show(program, module, &out, &used.borrow());
        if shows {
            renamer.use_string_constructors(&used);
        }
    }
    out.push(used.take());
    Ok(out)
}

/// Whether the root `program` (module `module`) may print its result with
/// `show` (TM-8d program output): it declares a data type, or its
/// declarations (`decl_uses`) or body (`body_uses`) refer to an entity of
/// another module. Such a root keeps the string type alive when the prelude
/// is shaken, like a use of the built-in `show`.
fn output_may_show(
    program: &crate::ast::Program,
    module: usize,
    decl_uses: &[BTreeSet<Origin>],
    body_uses: &BTreeSet<Origin>,
) -> bool {
    let declares_data = program
        .decls
        .iter()
        .any(|decl| matches!(decl, Decl::Data { .. }));
    declares_data
        || decl_uses
            .iter()
            .chain(std::iter::once(body_uses))
            .flatten()
            .any(|origin| origin.module != module)
}

/// Renaming state for one module.
struct Renamer<'g> {
    /// The module graph.
    graph: &'g ModuleGraph,
    /// Linked names of the graph.
    table: &'g LinkTable,
    /// Index of the module being renamed.
    module: usize,
    /// Source names of the module's own values defined so far.
    defined: BTreeSet<String>,
    /// Local value binders in scope, innermost last.
    locals: Vec<String>,
    /// Names linked by earlier REPL inputs; `None` outside a REPL session.
    outer: Option<&'g Outer<'g>>,
    /// Collects every graph entity a reference resolves to (see
    /// [`references`]); `None` when renaming for real.
    used: Option<&'g RefCell<BTreeSet<Origin>>>,
}

/// Per-namespace linked name of each source name, indexed by `Ns`; an empty
/// linked name marks a name that is ambiguous between imports.
pub(super) type NameMap = [BTreeMap<String, String>; 4];

/// The names earlier inputs of a REPL session link references to.
pub(super) struct Outer<'s> {
    /// Linked name of each unqualified name.
    pub(super) plain: &'s NameMap,
    /// Linked names visible as `alias.name`, per alias.
    pub(super) qualified: &'s BTreeMap<String, NameMap>,
    /// Linked method names of each imported class, by linked class name.
    pub(super) methods: &'s BTreeMap<String, BTreeMap<String, String>>,
}

/// What a reference names.
enum Target {
    /// An entity of the module graph.
    Graph(Origin),
    /// An entity an earlier REPL input linked.
    Linked(String),
    /// A built-in, or in a REPL input a name nothing defines, kept as written.
    Plain,
}

impl Renamer<'_> {
    /// Key of the module being renamed.
    fn key(&self) -> String {
        self.graph.modules[self.module].key.clone()
    }

    /// Renames the whole module: its declarations and, for the root, its body.
    fn run(mut self) -> Res<(Vec<Decl>, Option<Expr>)> {
        let graph = self.graph;
        let program = &graph.modules[self.module].program;
        let mut decls = Vec::new();
        for decl in &program.decls {
            decls.extend(self.decl(decl.clone())?);
        }
        let body = match &program.body {
            Some(body) if self.module == self.table.root => Some(self.expr(body.clone())?),
            _ => None,
        };
        Ok((decls, body))
    }

    /// What `name` refers to in namespace `ns`. While collecting references
    /// (`used` is set) the entity is recorded and a name that does not
    /// resolve refers to nothing instead of failing.
    fn origin(&self, ns: Ns, name: &str) -> Res<Target> {
        let Some(used) = self.used else {
            return self.lookup(ns, name);
        };
        let target = self.lookup(ns, name).unwrap_or(Target::Plain);
        if let Target::Graph(origin) = &target {
            used.borrow_mut().insert(origin.clone());
        }
        if matches!(target, Target::Plain) && ns == Ns::Value && name == BUILTIN_SHOW {
            self.use_string_constructors(used);
        }
        Ok(target)
    }

    /// Records the constructors this module's string literals desugar to
    /// as used: the built-in `show` returns a string, so a use of it keeps
    /// the string type (the prelude `List`, say) alive when the prelude is
    /// shaken.
    fn use_string_constructors(&self, used: &RefCell<BTreeSet<Origin>>) {
        let names = crate::ast::StringNames::default();
        for ctor in [names.cons, names.nil] {
            if let Ok(Target::Graph(origin)) = self.lookup(Ns::Ctor, &ctor) {
                used.borrow_mut().insert(origin);
            }
        }
    }

    /// What `name` refers to in namespace `ns`: own entities, explicit
    /// imports, earlier REPL inputs, the prelude fallback, then built-ins.
    fn lookup(&self, ns: Ns, name: &str) -> Res<Target> {
        if let Some((alias, local)) = split_qualifier(name) {
            return match self.qualified_origin(ns, alias, local, name) {
                Ok(origin) => Ok(Target::Graph(origin)),
                Err(error @ ModuleError::UnknownQualifier { .. }) => self
                    .outer_qualified(ns, alias, local, name)
                    .unwrap_or(Err(error)),
                Err(error) => Err(error),
            };
        }
        let owned = if ns == Ns::Value {
            self.defined.contains(name)
        } else {
            self.table.defines(self.module, ns, name)
        };
        if owned {
            return Ok(Target::Graph(Origin::new(self.module, name)));
        }
        let names = &self.graph.modules[self.module].scope.unqualified;
        let origins = origins_in(names, ns, name);
        let (name, module) = (name.to_string(), self.key());
        match (origins.as_slice(), self.outer) {
            ([origin], _) => Ok(Target::Graph((*origin).clone())),
            ([], Some(outer)) => match outer.plain[ns as usize].get(&name) {
                Some(linked) if linked.is_empty() => {
                    Err(ModuleError::AmbiguousName { name, module })
                }
                Some(linked) => Ok(Target::Linked(linked.clone())),
                None => Ok(self.fallback(ns, &name).unwrap_or(Target::Plain)),
            },
            ([], None) => match self.fallback(ns, &name) {
                Some(target) => Ok(target),
                None if ns.is_builtin(&name) => Ok(Target::Plain),
                None => Err(ModuleError::NotInScope { name, module }),
            },
            _ => Err(ModuleError::AmbiguousName { name, module }),
        }
    }

    /// The entity the implicitly imported prelude gives `name` in namespace
    /// `ns`; the last tier before the built-ins.
    fn fallback(&self, ns: Ns, name: &str) -> Option<Target> {
        let names = &self.graph.modules[self.module].scope.fallback;
        origins_in(names, ns, name)
            .first()
            .map(|origin| Target::Graph((*origin).clone()))
    }

    /// The linked name an earlier REPL input gave `alias.local` (written
    /// `name`); `None` when no earlier input imported anything as `alias`.
    fn outer_qualified(&self, ns: Ns, alias: &str, local: &str, name: &str) -> Option<Res<Target>> {
        let names = self.outer?.qualified.get(alias)?;
        let (name, module) = (name.to_string(), self.key());
        Some(match names[ns as usize].get(local) {
            Some(linked) if linked.is_empty() => Err(ModuleError::AmbiguousName { name, module }),
            Some(linked) => Ok(Target::Linked(linked.clone())),
            None => Err(ModuleError::NotInScope { name, module }),
        })
    }

    /// The origin of the qualified reference `name` (`alias.local`) in
    /// namespace `ns`, looked up only among the names imported under `alias`.
    fn qualified_origin(&self, ns: Ns, alias: &str, local: &str, name: &str) -> Res<Origin> {
        let module = self.key();
        let Some(names) = self.graph.modules[self.module].scope.qualified.get(alias) else {
            let alias = alias.to_string();
            return Err(ModuleError::UnknownQualifier { alias, module });
        };
        let name = name.to_string();
        match origins_in(names, ns, local).as_slice() {
            [origin] => Ok((*origin).clone()),
            [] => Err(ModuleError::NotInScope { name, module }),
            _ => Err(ModuleError::AmbiguousName { name, module }),
        }
    }

    /// The linked name of reference `name` in namespace `ns`.
    fn resolve(&self, ns: Ns, name: &str) -> Res<String> {
        let target = self.origin(ns, name)?;
        Ok(self.target_name(ns, target, name.to_string()))
    }

    /// The linked name of `target`, which the source name `name` refers to.
    fn target_name(&self, ns: Ns, target: Target, name: String) -> String {
        match target {
            Target::Graph(origin) => self.table.linked(ns, &origin),
            Target::Linked(linked) => linked,
            Target::Plain => name,
        }
    }

    /// The linked name of this module's own entity `name`.
    fn own(&self, ns: Ns, name: &str) -> String {
        self.table.linked(ns, &Origin::new(self.module, name))
    }

    /// The linked name of instance method `name` of the class `class`.
    fn method(&self, class: &Target, name: String) -> String {
        match class {
            Target::Graph(o)
                if self.graph.modules[o.module]
                    .own
                    .classes
                    .get(&o.name)
                    .is_some_and(|entry| entry.methods.contains(&name)) =>
            {
                self.table.linked(Ns::Value, &Origin::new(o.module, &name))
            }
            Target::Linked(linked) => self
                .outer
                .and_then(|outer| outer.methods.get(linked))
                .and_then(|methods| methods.get(&name))
                .cloned()
                .unwrap_or(name),
            _ => name,
        }
    }

    /// Renames the class names of superclass or context constraints.
    fn class_refs(&self, refs: Vec<(String, String)>) -> Res<Vec<(String, String)>> {
        refs.into_iter()
            .map(|(class, var)| Ok((self.resolve(Ns::Class, &class)?, var)))
            .collect()
    }

    /// Renames constructor definitions (binding sites) and their argument types.
    fn ctors(&self, ctors: Ctors) -> Res<Ctors> {
        ctors
            .into_iter()
            .map(|(name, args)| Ok((self.own(Ns::Ctor, &name), self.anns(args)?)))
            .collect()
    }

    /// Renames type references in a type annotation.
    fn ann(&self, ann: TypeAnnotation) -> Res<TypeAnnotation> {
        Ok(match ann {
            TypeAnnotation::Concrete(name) => {
                TypeAnnotation::Concrete(self.resolve(Ns::Type, &name)?)
            }
            TypeAnnotation::Fun(a, b) => {
                TypeAnnotation::Fun(Box::new(self.ann(*a)?), Box::new(self.ann(*b)?))
            }
            TypeAnnotation::App(name, args) => {
                TypeAnnotation::App(self.resolve(Ns::Type, &name)?, self.anns(args)?)
            }
            TypeAnnotation::VarApp(head, args) => TypeAnnotation::VarApp(head, self.anns(args)?),
            var @ TypeAnnotation::Var(_) => var,
        })
    }

    /// Renames a list of type annotations.
    fn anns(&self, anns: Vec<TypeAnnotation>) -> Res<Vec<TypeAnnotation>> {
        anns.into_iter().map(|a| self.ann(a)).collect()
    }

    /// Renames an optional type annotation.
    fn opt_ann(&self, ann: Option<TypeAnnotation>) -> Res<Option<TypeAnnotation>> {
        ann.map(|a| self.ann(a)).transpose()
    }

    /// Renames alias references in a type expression.
    fn type_expr(&self, ty: TypeExpr) -> Res<TypeExpr> {
        Ok(match ty {
            TypeExpr::Alias(name) => TypeExpr::Alias(self.resolve(Ns::Type, &name)?),
            TypeExpr::Fun(a, b) => {
                TypeExpr::Fun(Box::new(self.type_expr(*a)?), Box::new(self.type_expr(*b)?))
            }
            other => other,
        })
    }

    /// Renames constructors in `pattern`, collecting its variables into `vars`.
    fn pattern(&self, pattern: Pattern, vars: &mut Vec<String>) -> Res<Pattern> {
        Ok(match pattern {
            Pattern::Var(name) => {
                vars.push(name.clone());
                Pattern::Var(name)
            }
            Pattern::Tuple(items) => Pattern::Tuple(self.patterns(items, vars)?),
            Pattern::Record(fields) => Pattern::Record(
                fields
                    .into_iter()
                    .map(|(label, p)| Ok((label, self.pattern(p, vars)?)))
                    .collect::<Res<_>>()?,
            ),
            Pattern::Constructor(name, args) => {
                Pattern::Constructor(self.resolve(Ns::Ctor, &name)?, self.patterns(args, vars)?)
            }
            other => other,
        })
    }

    /// Renames a list of patterns, collecting their variables into `vars`.
    fn patterns(&self, patterns: Vec<Pattern>, vars: &mut Vec<String>) -> Res<Vec<Pattern>> {
        patterns
            .into_iter()
            .map(|p| self.pattern(p, vars))
            .collect()
    }

    /// Renames `body` with `binders` in scope as locals.
    fn scoped(&mut self, binders: Vec<String>, body: Expr) -> Res<Expr> {
        let depth = self.locals.len();
        self.locals.extend(binders);
        let result = self.expr(body);
        self.locals.truncate(depth);
        result
    }

    /// Renames one match arm.
    fn arm(&mut self, pattern: Pattern, body: Expr) -> Res<(Pattern, Expr)> {
        let mut vars = Vec::new();
        let pattern = self.pattern(pattern, &mut vars)?;
        Ok((pattern, self.scoped(vars, body)?))
    }

    /// Renames `expr` and boxes the result.
    fn boxed(&mut self, expr: Expr) -> Res<Box<Expr>> {
        Ok(Box::new(self.expr(expr)?))
    }

    /// Renames a list of expressions.
    fn exprs(&mut self, exprs: Vec<Expr>) -> Res<Vec<Expr>> {
        exprs.into_iter().map(|e| self.expr(e)).collect()
    }

    /// Renames an expression.
    fn expr(&mut self, expr: Expr) -> Res<Expr> {
        Ok(match expr {
            Expr::Var(name) if self.locals.contains(&name) => Expr::Var(name),
            Expr::Var(name) => Expr::Var(self.resolve(Ns::Value, &name)?),
            Expr::BinOp(op, a, b) => Expr::BinOp(op, self.boxed(*a)?, self.boxed(*b)?),
            Expr::If(c, t, e) => Expr::If(self.boxed(*c)?, self.boxed(*t)?, self.boxed(*e)?),
            Expr::Let(name, ann, value, body) => {
                let (ann, value) = (self.opt_ann(ann)?, self.boxed(*value)?);
                let body = self.scoped(vec![name.clone()], *body)?;
                Expr::Let(name, ann, value, Box::new(body))
            }
            Expr::Fun(param, ann, body) => {
                let ann = self.opt_ann(ann)?;
                let body = self.scoped(vec![param.clone()], *body)?;
                Expr::Fun(param, ann, Box::new(body))
            }
            Expr::App(f, a) => Expr::App(self.boxed(*f)?, self.boxed(*a)?),
            Expr::Rec(name, body) => {
                let body = self.scoped(vec![name.clone()], *body)?;
                Expr::Rec(name, Box::new(body))
            }
            Expr::Match(scrutinee, arms) => Expr::Match(
                self.boxed(*scrutinee)?,
                arms.into_iter()
                    .map(|(p, body)| self.arm(p, body))
                    .collect::<Res<_>>()?,
            ),
            Expr::Tuple(items) => Expr::Tuple(self.exprs(items)?),
            Expr::TupleProj(tuple, index) => Expr::TupleProj(self.boxed(*tuple)?, index),
            Expr::Neg(inner) => Expr::Neg(self.boxed(*inner)?),
            Expr::TypeAlias(name, ty, body) => Expr::TypeAlias(
                self.own(Ns::Type, &name),
                self.type_expr(ty)?,
                self.boxed(*body)?,
            ),
            Expr::Record(fields) => Expr::Record(
                fields
                    .into_iter()
                    .map(|(label, value)| Ok((label, self.expr(value)?)))
                    .collect::<Res<_>>()?,
            ),
            Expr::FieldAccess(record, label) => Expr::FieldAccess(self.boxed(*record)?, label),
            Expr::TypeDef {
                name,
                type_params,
                constructors,
                body,
            } => Expr::TypeDef {
                name: self.own(Ns::Type, &name),
                type_params,
                constructors: self.ctors(constructors)?,
                body: self.boxed(*body)?,
            },
            Expr::Constructor(name, args) => {
                Expr::Constructor(self.resolve(Ns::Ctor, &name)?, self.exprs(args)?)
            }
            lit @ (Expr::Int(_) | Expr::Bool(_) | Expr::Char(_) | Expr::Float(_)) => lit,
        })
    }

    /// Renames a declaration; `None` for `module`, `import` and fixity declarations.
    fn decl(&mut self, decl: Decl) -> Res<Option<Decl>> {
        Ok(Some(match decl {
            Decl::Let {
                name,
                ty_ann,
                value,
                doc,
            } => {
                let (ty_ann, value) = (self.opt_ann(ty_ann)?, self.expr(value)?);
                self.defined.insert(name.clone());
                let name = self.own(Ns::Value, &name);
                Decl::Let {
                    name,
                    ty_ann,
                    value,
                    doc,
                }
            }
            Decl::Data {
                name,
                type_params,
                constructors,
                deriving,
                doc,
            } => Decl::Data {
                name: self.own(Ns::Type, &name),
                type_params,
                constructors: self.ctors(constructors)?,
                deriving: deriving
                    .iter()
                    .map(|class| self.resolve(Ns::Class, class))
                    .collect::<Res<_>>()?,
                doc,
            },
            Decl::TypeAlias { name, ty_expr, doc } => Decl::TypeAlias {
                name: self.own(Ns::Type, &name),
                ty_expr: self.type_expr(ty_expr)?,
                doc,
            },
            Decl::Class {
                name,
                param,
                superclasses,
                methods,
                doc,
            } => {
                self.defined.extend(methods.iter().map(|(m, _)| m.clone()));
                let methods = methods
                    .into_iter()
                    .map(|(m, ann)| Ok((self.own(Ns::Value, &m), self.ann(ann)?)))
                    .collect::<Res<_>>()?;
                Decl::Class {
                    name: self.own(Ns::Class, &name),
                    param,
                    superclasses: self.class_refs(superclasses)?,
                    methods,
                    doc,
                }
            }
            Decl::Instance {
                class,
                context,
                head,
                methods,
                doc,
            } => {
                let target = self.origin(Ns::Class, &class)?;
                let methods = methods
                    .into_iter()
                    .map(|(m, e)| Ok((self.method(&target, m), self.expr(e)?)))
                    .collect::<Res<_>>()?;
                Decl::Instance {
                    class: self.target_name(Ns::Class, target, class),
                    context: self.class_refs(context)?,
                    head: self.ann(head)?,
                    methods,
                    doc,
                }
            }
            Decl::Fixity { .. } | Decl::Module { .. } | Decl::Import(_) => return Ok(None),
        }))
    }
}

/// The linked names plain `Cons` and `Nil` have in the root module of
/// `graph`: the constructors its string literals desugar to. `outer` holds
/// the names earlier REPL inputs linked, if any. A name that does not
/// resolve keeps its source name, as the type checker then reports it.
pub(super) fn root_string_names<'g>(
    graph: &'g ModuleGraph,
    table: &'g LinkTable,
    outer: Option<&'g Outer<'g>>,
) -> crate::ast::StringNames {
    let renamer = Renamer {
        graph,
        table,
        module: table.root,
        defined: BTreeSet::new(),
        locals: Vec::new(),
        outer,
        used: None,
    };
    let linked = |name: &str| {
        renamer.lookup(Ns::Ctor, name).map_or_else(
            |_| name.to_string(),
            |target| renamer.target_name(Ns::Ctor, target, name.to_string()),
        )
    };
    crate::ast::StringNames {
        cons: linked("Cons"),
        nil: linked("Nil"),
    }
}

/// The origins `names` gives `name` in namespace `ns`.
pub(super) fn origins_in<'n>(names: &'n Names, ns: Ns, name: &str) -> Vec<&'n Origin> {
    match ns {
        Ns::Value => names.values.get(name).into_iter().flatten().collect(),
        Ns::Ctor => names.constructors.get(name).into_iter().flatten().collect(),
        Ns::Type => names
            .types
            .get(name)
            .into_iter()
            .flat_map(BTreeMap::keys)
            .collect(),
        Ns::Class => names
            .classes
            .get(name)
            .into_iter()
            .flat_map(BTreeMap::keys)
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::{load_graph, MemorySource};

    /// Renames every module of `root`'s graph (`lib.par` is `lib`, `other.par`
    /// defines `helper`) and returns the `Debug` text of the results.
    fn renamed(lib: &str, root: &str) -> Res<String> {
        let source = MemorySource::new()
            .with_file("lib.par", lib)
            .with_file("other.par", "let helper = 7;");
        let graph = load_graph(&source, None, root)?;
        let table = LinkTable::new(&graph);
        let modules = (0..graph.modules.len())
            .map(|m| rename_module(&graph, &table, m))
            .collect::<Res<Vec<_>>>()?;
        Ok(format!("{modules:?}"))
    }

    /// Like `renamed`, but panics on error.
    fn ok(lib: &str, root: &str) -> String {
        renamed(lib, root).unwrap()
    }

    #[test]
    fn uncontested_import_keeps_its_name() {
        let text = ok(
            "let double = fun x -> x + x;",
            "import \"lib.par\";\ndouble 2",
        );
        assert!(text.contains("Var(\"double\")") && !text.contains('#'));
    }

    #[test]
    fn colliding_private_helper_is_mangled_and_locals_shadow() {
        let lib = "let helper = 1;\nlet get = helper;\nlet f = fun helper -> helper;";
        let text = ok(lib, "import \"lib.par\";\nlet helper = 2;\nget");
        assert!(text.contains("name: \"#lib.helper\"") && text.contains("Var(\"#lib.helper\")"));
        assert!(text.contains("name: \"helper\"") && text.contains("Var(\"helper\")"));
    }

    #[test]
    fn use_before_own_definition_resolves_to_the_import() {
        let root = "import \"lib.par\";\nlet a = helper;\nlet helper = 2;\na";
        let text = ok("let helper = 1;", root);
        assert!(text.contains("Var(\"#lib.helper\")"));
    }

    #[test]
    fn unknown_and_ambiguous_names_are_errors() {
        let module = "<input>".to_string();
        let unknown = ModuleError::NotInScope {
            name: "b".to_string(),
            module: module.clone(),
        };
        assert_eq!(
            renamed("let a = 1;", "import \"lib.par\";\nb"),
            Err(unknown)
        );
        let root = "import \"lib.par\";\nimport \"other.par\";\nhelper";
        let ambiguous = ModuleError::AmbiguousName {
            name: "helper".to_string(),
            module,
        };
        assert_eq!(renamed("let helper = 1;", root), Err(ambiguous));
    }

    #[test]
    fn constructors_resolve_in_patterns_and_expressions() {
        let lib = "data Opt = None | Some Int;\nlet wrap = fun x -> Some x;";
        let root = "import \"lib.par\";\ndata Mine = Some Bool;\n\
                    match wrap 1 with | None -> Some true | _ -> Some false";
        let text = ok(lib, root);
        assert!(text.contains("(\"#lib.Some\", [Concrete(\"Int\")])"));
        assert!(text.contains("Constructor(\"#lib.Some\", [Var(\"x\")])"));
        assert!(text.contains("Constructor(\"None\", [])"));
        assert!(text.contains("Constructor(\"Some\", [Bool(true)])"));
    }

    #[test]
    fn annotations_resolve_types_but_not_type_variables() {
        let lib = "data T = MkT Int;\nlet k : T -> a -> T = fun t -> fun x -> t;";
        let text = ok(lib, "import \"lib.par\";\ndata T = Other;\n1");
        assert!(text.contains("Concrete(\"#lib.T\")") && text.contains("Var(\"a\")"));
    }

    #[test]
    fn instance_methods_follow_their_class() {
        let lib = "class Describe a where { describe : a -> Int };";
        let root = "import \"lib.par\";\nlet describe = 5;\n\
                    instance Describe Int where { describe = fun x -> x };\ndescribe";
        let text = ok(lib, root);
        assert_eq!(text.matches("\"#lib.describe\"").count(), 2);
        assert!(text.contains("name: \"describe\""));
    }

    #[test]
    fn expression_level_data_is_a_module_entity() {
        let root = "import \"lib.par\";\ndata T = MkU;\nv";
        let text = ok("let v = data T = MkT Int in MkT 1;", root);
        assert!(text.contains("name: \"#lib.T\"") && text.contains("Constructor(\"MkT\""));
    }

    #[test]
    fn qualified_references_resolve_through_the_alias() {
        let lib = "data T = A | B;\nclass C a where { m : a -> Int };\n\
                   let double = fun x -> x + x;\ninfixr 5 ++;\nlet (++) = fun a -> fun b -> a;";
        let root = "import qualified \"lib.par\" as L;\n\
                    instance L.C L.T where { m = fun t -> match t with | L.A -> 1 | L.B -> 2 };\n\
                    let f : L.T -> Int = fun t -> L.m t;\n\
                    L.double (f L.B) L.++ (L.++) 1 2";
        let text = ok(lib, root);
        assert!(!text.contains("L."), "{text}");
        assert!(text.contains("class: \"C\"") && text.contains("Concrete(\"T\")"));
        assert!(text.contains("Var(\"++\")") && text.contains("Constructor(\"B\""));
    }

    #[test]
    fn qualified_reference_errors() {
        let lib = "let double = fun x -> x + x;";
        let module = "<input>".to_string();
        let not_in_scope = |name: &str| -> Res<String> {
            Err(ModuleError::NotInScope {
                name: name.to_string(),
                module: module.clone(),
            })
        };
        let only = "import qualified \"lib.par\" as L;\ndouble 2";
        assert_eq!(renamed(lib, only), not_in_scope("double"));
        let hidden = "import qualified \"lib.par\" as L hiding (double);\nL.double 2";
        assert_eq!(renamed(lib, hidden), not_in_scope("L.double"));
        let both = "import qualified \"lib.par\" as L;\n\
                    import qualified \"other.par\" as L;\nL.helper";
        let ambiguous = ModuleError::AmbiguousName {
            name: "L.helper".to_string(),
            module: module.clone(),
        };
        assert_eq!(renamed("let helper = 1;", both), Err(ambiguous));
        let unknown = ModuleError::UnknownQualifier {
            alias: "X".to_string(),
            module,
        };
        assert_eq!(
            renamed(lib, "import \"lib.par\" as L;\nX.double 2"),
            Err(unknown)
        );
    }
}
