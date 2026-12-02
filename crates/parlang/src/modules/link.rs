//! Linking a loaded module graph into one program.
//!
//! An entity keeps its source name unless another entity (in another module,
//! or a built-in) claims the same name in the same namespace. In that case
//! the root's entity and the built-in keep the plain name and every other
//! entity becomes `#<module name>.<source name>`. Values (including class
//! methods), constructors, types and classes are independent namespaces.

use std::collections::{BTreeMap, BTreeSet};

use crate::ast::{Decl, Expr, Program};

use super::rename::rename_module;
use super::{Interface, ModuleError, ModuleGraph, Origin};

/// A namespace of linked names.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Ns {
    /// Top-level values and class methods.
    Value = 0,
    /// Data constructors.
    Ctor = 1,
    /// Data types and type aliases.
    Type = 2,
    /// Type classes.
    Class = 3,
}

impl Ns {
    /// Every namespace, in index order.
    pub(super) const ALL: [Ns; 4] = [Ns::Value, Ns::Ctor, Ns::Type, Ns::Class];

    /// Whether `name` is built into this namespace.
    pub(super) fn is_builtin(self, name: &str) -> bool {
        BUILTINS[self as usize].contains(&name)
    }
}

/// Built-in names per namespace; always in scope and never renamed.
const BUILTINS: [&[&str]; 4] = [&["eq"], &[], &["Int", "Bool", "Char", "Float"], &["Eq"]];

/// Source names per namespace, indexed by `Ns`.
type Entities = [BTreeSet<String>; 4];

/// The linked name of every entity of a module graph.
pub(super) struct LinkTable {
    /// Entities each module defines, by module index.
    entities: Vec<Entities>,
    /// Names claimed more than once, per namespace.
    contested: Entities,
    /// Mangle prefix of each module.
    names: Vec<String>,
    /// Index of the root module.
    pub(super) root: usize,
    /// Whether every non-root entity is mangled (a REPL session), not only
    /// contested ones.
    mangle_all: bool,
}

impl LinkTable {
    /// Builds the table for `graph`.
    pub(super) fn new(graph: &ModuleGraph) -> Self {
        let entities: Vec<Entities> = graph
            .modules
            .iter()
            .map(|module| module_entities(&module.own, &module.program))
            .collect();
        let mut contested = Entities::default();
        for ns in Ns::ALL {
            let mut counts: BTreeMap<&str, usize> = BUILTINS[ns as usize]
                .iter()
                .map(|name| (*name, 1))
                .collect();
            for name in entities.iter().flat_map(|own| &own[ns as usize]) {
                *counts.entry(name.as_str()).or_default() += 1;
            }
            contested[ns as usize].extend(
                counts
                    .into_iter()
                    .filter(|(_, count)| *count > 1)
                    .map(|(name, _)| name.to_string()),
            );
        }
        Self {
            entities,
            contested,
            names: graph.modules.iter().map(|m| m.name.clone()).collect(),
            root: graph.modules.len().saturating_sub(1),
            mangle_all: false,
        }
    }

    /// A REPL session table: every entity of non-root module `i` is
    /// `#<prefixes[i]>.<name>`, with prefixes that stay stable across inputs.
    pub(super) fn with_session(graph: &ModuleGraph, prefixes: Vec<String>) -> Self {
        Self {
            names: prefixes,
            mangle_all: true,
            ..Self::new(graph)
        }
    }

    /// The source names module `module` defines in namespace `ns`.
    pub(super) fn module_names(&self, module: usize, ns: Ns) -> impl Iterator<Item = &String> {
        self.entities
            .get(module)
            .into_iter()
            .flat_map(move |own| own[ns as usize].iter())
    }

    /// Whether module `module` defines `name` in namespace `ns`.
    pub(super) fn defines(&self, module: usize, ns: Ns, name: &str) -> bool {
        self.entities
            .get(module)
            .is_some_and(|own| own[ns as usize].contains(name))
    }

    /// The linked name of the entity `origin` in namespace `ns`.
    pub(super) fn linked(&self, ns: Ns, origin: &Origin) -> String {
        if origin.module != self.root
            && (self.mangle_all || self.contested[ns as usize].contains(&origin.name))
        {
            format!("#{}.{}", self.names[origin.module], origin.name)
        } else {
            origin.name.clone()
        }
    }

    /// Every changed name, mapped to its module key and source name.
    fn renamed(&self, graph: &ModuleGraph) -> BTreeMap<String, (String, String)> {
        let mut map = BTreeMap::new();
        for (module, own) in self.entities.iter().enumerate() {
            for ns in Ns::ALL {
                for name in &own[ns as usize] {
                    let linked = self.linked(ns, &Origin::new(module, name));
                    if linked != *name {
                        map.insert(linked, (graph.modules[module].key.clone(), name.clone()));
                    }
                }
            }
        }
        map
    }
}

/// The result of linking a module graph.
#[derive(Debug, Clone, PartialEq)]
pub struct Linked {
    /// All modules' declarations in dependency order, followed by the root's body.
    pub program: Program,
    /// Each renamed entity's linked name, mapped to its module key and source name.
    pub renamed: BTreeMap<String, (String, String)>,
}

impl Linked {
    /// `text` with every renamed name `#<module>.<name>` shown as
    /// `<module>.<name>`, for messages and output meant for people. Longer
    /// names are replaced first, so `#lib.Tree` never loses its tail to
    /// `#lib.T`.
    pub fn demangle(&self, text: &str) -> String {
        let mut names: Vec<&String> = self.renamed.keys().collect();
        names.sort_by_key(|name| std::cmp::Reverse(name.len()));
        names.into_iter().fold(text.to_string(), |out, name| {
            out.replace(name.as_str(), name.strip_prefix('#').unwrap_or(name))
        })
    }
}

/// Links `graph` into one program. Every module's declarations are renamed
/// to linked names and concatenated in graph order without `module`,
/// `import` and fixity declarations. The body is the root's renamed body.
/// A graph of one module links to its program unchanged.
///
/// # Errors
///
/// Returns [`ModuleError::UnknownQualifier`] for a qualifier that names no
/// import alias, [`ModuleError::NotInScope`] or [`ModuleError::AmbiguousName`] for
/// an unresolved or ambiguous reference, and [`ModuleError::LoadInModule`]
/// when a module of a multi-module graph uses `load`.
pub fn link(graph: &ModuleGraph) -> Result<Linked, ModuleError> {
    if let [only] = graph.modules.as_slice() {
        return Ok(Linked {
            program: only.program.clone(),
            renamed: BTreeMap::new(),
        });
    }
    let table = LinkTable::new(graph);
    let mut decls = Vec::new();
    let mut body = None;
    for (index, module) in graph.modules.iter().enumerate() {
        if index != table.root && module.program.body.as_ref().is_some_and(has_load) {
            return Err(ModuleError::LoadInModule {
                module: module.key.clone(),
            });
        }
        let (mut renamed, renamed_body) = rename_module(graph, &table, index)?;
        decls.append(&mut renamed);
        body = body.or(renamed_body);
    }
    Ok(Linked {
        program: Program { decls, body },
        renamed: table.renamed(graph),
    })
}

/// Everything module `own`/`program` defines: its interface entities plus
/// the expression-level `data` and `type` declarations anywhere in it.
fn module_entities(own: &Interface, program: &Program) -> Entities {
    let mut found = Entities::default();
    found[Ns::Value as usize].extend(own.values.keys().cloned());
    found[Ns::Class as usize].extend(own.classes.keys().cloned());
    for (name, entry) in &own.types {
        found[Ns::Type as usize].insert(name.clone());
        found[Ns::Ctor as usize].extend(entry.constructors.iter().cloned());
    }
    let mut stack = program_exprs(program);
    while let Some(expr) = stack.pop() {
        match expr {
            Expr::TypeDef {
                name, constructors, ..
            } => {
                found[Ns::Type as usize].insert(name.clone());
                found[Ns::Ctor as usize].extend(constructors.iter().map(|(c, _)| c.clone()));
            }
            Expr::TypeAlias(name, ..) => {
                found[Ns::Type as usize].insert(name.clone());
            }
            _ => {}
        }
        stack.extend(subexprs(expr));
    }
    found
}

/// The top-level expressions of `program`: `let` values, instance methods and the body.
fn program_exprs(program: &Program) -> Vec<&Expr> {
    let mut exprs: Vec<&Expr> = program.body.iter().collect();
    for decl in &program.decls {
        match decl {
            Decl::Let { value, .. } => exprs.push(value),
            Decl::Instance { methods, .. } => exprs.extend(methods.iter().map(|(_, e)| e)),
            _ => {}
        }
    }
    exprs
}

/// The direct subexpressions of `expr`.
fn subexprs(expr: &Expr) -> Vec<&Expr> {
    match expr {
        Expr::Int(_) | Expr::Bool(_) | Expr::Char(_) | Expr::Float(_) | Expr::Var(_) => vec![],
        Expr::BinOp(_, a, b) | Expr::App(a, b) | Expr::Let(_, _, a, b) => vec![&**a, &**b],
        Expr::If(a, b, c) => vec![&**a, &**b, &**c],
        Expr::Fun(_, _, e)
        | Expr::Load(_, e)
        | Expr::Rec(_, e)
        | Expr::TupleProj(e, _)
        | Expr::TypeAlias(_, _, e)
        | Expr::FieldAccess(e, _)
        | Expr::TypeDef { body: e, .. } => vec![&**e],
        Expr::Match(scrutinee, arms) => std::iter::once(&**scrutinee)
            .chain(arms.iter().map(|(_, e)| e))
            .collect(),
        Expr::Tuple(es) | Expr::Constructor(_, es) => es.iter().collect(),
        Expr::Record(fields) => fields.iter().map(|(_, e)| e).collect(),
    }
}

/// Whether `expr` contains a `load` expression.
pub(super) fn has_load(expr: &Expr) -> bool {
    let mut stack = vec![expr];
    while let Some(next) = stack.pop() {
        if matches!(next, Expr::Load(..)) {
            return true;
        }
        stack.extend(subexprs(next));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::{eval_program, Environment};
    use crate::modules::{load_graph, MemorySource};
    use crate::pipeline::surface_program;
    use crate::typecheck_program_typed_with_env;
    use crate::typechecker::TypeEnv;

    /// Loads `root` with `lib.par` = `lib`, then links, type checks and evaluates it.
    fn run(lib: &str, root: &str) -> Result<String, String> {
        run_files(&[("lib.par", lib)], root)
    }

    /// Loads `root` with the given `(path, text)` files, then links, type
    /// checks and evaluates it.
    fn run_files(files: &[(&str, &str)], root: &str) -> Result<String, String> {
        let source = files
            .iter()
            .fold(MemorySource::new(), |source, (path, text)| {
                source.with_file(path, text)
            });
        let graph = load_graph(&source, None, root).map_err(|e| e.to_string())?;
        let program = link(&graph).map_err(|e| e.to_string())?.program;
        let mut env = TypeEnv::new();
        let typed =
            typecheck_program_typed_with_env(&program, &mut env).map_err(|e| e.to_string())?;
        let surface = surface_program(&program, &typed, &env)?;
        let value = eval_program(&surface, &Environment::new()).map_err(|e| e.to_string())?;
        Ok(value.to_string())
    }

    #[test]
    fn imported_value_runs() {
        let lib = "let double = fun x -> x + x;";
        assert_eq!(
            run(lib, "import \"lib.par\";\ndouble 21"),
            Ok("42".to_string())
        );
    }

    #[test]
    fn colliding_helpers_stay_distinct() {
        let lib = "let helper = 10;\nlet get = helper + 1;";
        let root = "import \"lib.par\";\nlet helper = 100;\nhelper + get";
        assert_eq!(run(lib, root), Ok("111".to_string()));
    }

    #[test]
    fn colliding_private_data_types_stay_distinct() {
        let lib = "data T = A | B;\nlet lib_b = B;\n\
                   let is_b = fun t -> match t with | B -> 1 | A -> 0;";
        let root = "import \"lib.par\";\ndata T = A | B | C;\n\
                    let mine = fun t -> match t with | A -> 10 | B -> 20 | C -> 30;\n\
                    mine C + is_b lib_b";
        assert_eq!(run(lib, root), Ok("31".to_string()));
    }

    #[test]
    fn selective_import_hides_other_names() {
        let lib = "let double = fun x -> x + x;\nlet triple = fun x -> x + x + x;";
        let expected = "<input> uses triple, which is not in scope".to_string();
        assert_eq!(
            run(lib, "import \"lib.par\" (double);\ntriple 1"),
            Err(expected)
        );
    }

    #[test]
    fn imported_class_and_instance_run() {
        let lib = "class Size a where { size : a -> Int };\n\
                   instance Size Bool where { size = fun b -> if b then 1 else 0 };";
        let root = "import \"lib.par\";\n\
                    instance Size Int where { size = fun n -> n };\nsize true + size 41";
        assert_eq!(run(lib, root), Ok("42".to_string()));
    }

    #[test]
    fn imported_operator_keeps_its_fixity() {
        let lib = "infixr 5 ++;\nlet (++) = fun a -> fun b -> a * 10 + b;";
        assert_eq!(
            run(lib, "import \"lib.par\";\n1 ++ 2 ++ 3"),
            Ok("33".to_string())
        );
    }

    #[test]
    fn single_module_links_unchanged() {
        let graph = load_graph(&MemorySource::new(), None, "let x = 1;\nx + 1").unwrap();
        let linked = link(&graph).unwrap();
        assert_eq!(linked.program, graph.modules[0].program);
        assert!(linked.renamed.is_empty());
    }

    #[test]
    fn load_in_a_module_graph_is_rejected() {
        let source = MemorySource::new().with_file("lib.par", "let f = load \"x.par\" in 1;");
        let graph = load_graph(&source, None, "import \"lib.par\";\n1").unwrap();
        assert!(matches!(
            link(&graph),
            Err(ModuleError::LoadInModule { .. })
        ));
    }

    #[test]
    fn string_literals_use_each_modules_own_list() {
        let list = "data List = Nil | Cons Char List;\n";
        let lib = format!("{list}let n = match \"hi\" with | Nil -> 0 | Cons c t -> 1;");
        let root =
            format!("import \"lib.par\";\n{list}n + match \"abc\" with | Nil -> 0 | Cons c t -> 1");
        assert_eq!(run(&lib, &root), Ok("2".to_string()));
        let source = MemorySource::new().with_file("lib.par", &lib);
        let renamed = link(&load_graph(&source, None, &root).unwrap())
            .unwrap()
            .renamed;
        assert!(renamed.contains_key("#lib.List") && renamed.contains_key("#lib.Cons"));
    }

    #[test]
    fn demangle_shows_renamed_names_without_the_marker() {
        let source = MemorySource::new().with_file("lib.par", "data T = A;\nlet a = A;");
        let graph = load_graph(&source, None, "import \"lib.par\";\ndata T = A;\n1").unwrap();
        let linked = link(&graph).unwrap();
        let text = "expected T, found #lib.T (#lib.A)";
        assert_eq!(linked.demangle(text), "expected T, found lib.T (lib.A)");
    }

    /// A data type imported qualified by the tests below.
    const BOX: &str = "data Box = Empty | Full Int;";

    #[test]
    fn qualified_value_runs() {
        let lib = "let double = fun x -> x + x;";
        let root = "import qualified \"lib.par\" as L;\nL.double 21";
        assert_eq!(run(lib, root), Ok("42".to_string()));
    }

    #[test]
    fn qualified_constructors_and_patterns_run() {
        let root = "import qualified \"lib.par\" as L;\n\
                    let get = fun b -> match b with | L.Full n -> n | L.Empty -> 0;\n\
                    get (L.Full 41) + get L.Empty + 1";
        assert_eq!(run(BOX, root), Ok("42".to_string()));
    }

    #[test]
    fn qualified_type_annotation_runs() {
        let root = "import qualified \"lib.par\" as L;\n\
                    let unbox = fun (b : L.Box) -> match b with | L.Full n -> n | L.Empty -> 0;\n\
                    unbox (L.Full 42)";
        assert_eq!(run(BOX, root), Ok("42".to_string()));
    }

    #[test]
    fn qualified_class_instance_runs() {
        let lib = "class Size a where { size : a -> Int };";
        let root = "import qualified \"lib.par\" as L;\n\
                    instance L.Size Int where { size = fun n -> n };\nL.size 42";
        assert_eq!(run(lib, root), Ok("42".to_string()));
    }

    #[test]
    fn qualified_operators_run_with_their_fixity() {
        let lib = "infixr 5 ++;\nlet (++) = fun a -> fun b -> a * 10 + b;\n\
                   let add10 = fun a -> fun b -> a * 10 + b;";
        let import = "import qualified \"lib.par\" as L;\n";
        assert_eq!(
            run(lib, &format!("{import}1 L.++ 2 L.++ 3")),
            Ok("33".to_string())
        );
        assert_eq!(
            run(lib, &format!("{import}(L.++) 1 2")),
            Ok("12".to_string())
        );
        assert_eq!(
            run(lib, &format!("{import}1 `L.add10` 2")),
            Ok("12".to_string())
        );
    }

    #[test]
    fn qualified_export_reexports_unqualified() {
        let files = [
            ("lib.par", "let f = fun x -> x + 1;"),
            (
                "mid.par",
                "module (L.f);\nimport qualified \"lib.par\" as L;",
            ),
        ];
        assert_eq!(
            run_files(&files, "import \"mid.par\";\nf 41"),
            Ok("42".to_string())
        );
    }
}
