//! Linking a loaded module graph into one program.
//!
//! An entity keeps its source name unless another entity (in another module,
//! or a built-in) claims the same name in the same namespace. In that case
//! the root's entity and the built-in keep the plain name and every other
//! entity becomes `#<module name>.<source name>`. Values (including class
//! methods), constructors, types and classes are independent namespaces.

use std::collections::{BTreeMap, BTreeSet};

use crate::ast::{Decl, Expr, Program, TypeAnnotation};

use super::rename::{references, rename_module};
use super::{own_interface, Interface, ModuleError, ModuleGraph, Origin, PRELUDE_KEY};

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
const BUILTINS: [&[&str]; 4] = [
    &["eq", "compare", "show"],
    &["LT", "EQ", "GT"],
    &["Int", "Bool", "Char", "Float", "Ordering", "()"],
    &["Eq", "Ord", "Show"],
];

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

    /// The linked name of the entity `origin` in namespace `ns`. An origin
    /// whose module has no mangle prefix keeps its source name instead of
    /// panicking; the tables built by `new` and `with_session` always have
    /// one prefix per module.
    pub(super) fn linked(&self, ns: Ns, origin: &Origin) -> String {
        let mangle = origin.module != self.root
            && (self.mangle_all || self.contested[ns as usize].contains(&origin.name));
        match self.names.get(origin.module) {
            Some(prefix) if mangle => format!("#{prefix}.{}", origin.name),
            _ => origin.name.clone(),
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
    /// `<module>.<name>`, for messages, dumps and traces meant for people
    /// (not for program result values, which may spell such a name). Longer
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
/// Prelude declarations that no other module reaches are dropped first. A
/// graph of one module links to its program unchanged, and so does a graph
/// whose only other module is a prelude nothing reaches, unless the root
/// imports it explicitly.
///
/// # Errors
///
/// Returns [`ModuleError::UnknownQualifier`] for a qualifier that names no
/// import alias, and [`ModuleError::NotInScope`] or [`ModuleError::AmbiguousName`]
/// for an unresolved or ambiguous reference.
pub fn link(graph: &ModuleGraph) -> Result<Linked, ModuleError> {
    let shaken = shake_prelude(graph)?;
    let (graph, unused_prelude) = match &shaken {
        Some((shaken, kept)) => (shaken, *kept == 0),
        None => (graph, false),
    };
    let live = graph
        .modules
        .len()
        .saturating_sub(usize::from(unused_prelude));
    let imports = graph.root().is_some_and(|root| {
        root.program
            .decls
            .iter()
            .any(|decl| matches!(decl, Decl::Import(_)))
    });
    if let (1, false, Some(root)) = (live, imports, graph.root()) {
        // The root is never renamed, so its parsed (default) string names hold.
        return Ok(Linked {
            program: root.program.clone(),
            renamed: BTreeMap::new(),
        });
    }
    let table = LinkTable::new(graph);
    let mut decls = Vec::new();
    let mut body = None;
    for index in 0..graph.modules.len() {
        let (mut renamed, renamed_body) = rename_module(graph, &table, index)?;
        decls.append(&mut renamed);
        body = body.or(renamed_body);
    }
    Ok(Linked {
        program: Program {
            decls,
            body,
            strings: super::rename::root_string_names(graph, &table, None),
        },
        renamed: table.renamed(graph),
    })
}

/// The graph with the declarations of the prelude (the module keyed
/// [`PRELUDE_KEY`]) cut down to the ones the other modules reach,
/// transitively, plus how many it keeps; `None` without a prelude. A module
/// whose references cannot be collected reaches nothing; linking it for
/// real reports its error.
fn shake_prelude(graph: &ModuleGraph) -> Result<Option<(ModuleGraph, usize)>, ModuleError> {
    let Some(prelude) = graph
        .modules
        .iter()
        .position(|module| module.key == PRELUDE_KEY)
    else {
        return Ok(None);
    };
    let table = LinkTable::new(graph);
    let mut reached = BTreeSet::new();
    for index in 0..graph.modules.len() {
        if index != prelude {
            for uses in references(graph, &table, index).unwrap_or_default() {
                reached.extend(uses.into_iter().filter(|origin| origin.module == prelude));
            }
        }
    }
    let module = &graph.modules[prelude];
    let uses = references(graph, &table, prelude)?;
    let decls = &module.program.decls;
    let mut kept = vec![false; decls.len()];
    let mut changed = true;
    while changed {
        changed = false;
        for (index, decl) in decls.iter().enumerate() {
            if kept[index] || !is_live(decl, prelude, &module.own, &reached) {
                continue;
            }
            kept[index] = true;
            changed = true;
            let names = defined_names(decl).into_iter();
            reached.extend(names.map(|name| Origin::new(prelude, name)));
            for origin in uses.get(index).into_iter().flatten() {
                if origin.module == prelude {
                    reached.insert(origin.clone());
                }
            }
        }
    }
    let program = Program {
        decls: decls
            .iter()
            .zip(&kept)
            .filter(|(_, keep)| **keep)
            .map(|(decl, _)| decl.clone())
            .collect(),
        body: None,
        ..Program::default()
    };
    let count = program.decls.len();
    let mut shaken = graph.clone();
    if let Some(target) = shaken.modules.get_mut(prelude) {
        target.own = own_interface(prelude, &program);
        target.program = program;
    }
    Ok(Some((shaken, count)))
}

/// The names prelude declaration `decl` defines: a value, an alias, a data
/// type with its constructors, or a class with its methods.
fn defined_names(decl: &Decl) -> Vec<&str> {
    match decl {
        Decl::Let { name, .. } | Decl::TypeAlias { name, .. } => vec![name.as_str()],
        Decl::Data {
            name, constructors, ..
        } => std::iter::once(name.as_str())
            .chain(constructors.iter().map(|(ctor, _)| ctor.as_str()))
            .collect(),
        Decl::Class { name, methods, .. } => std::iter::once(name.as_str())
            .chain(methods.iter().map(|(method, _)| method.as_str()))
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether prelude declaration `decl` is reached: an instance when its class
/// and its head type are each reached or not the prelude's own (`own`);
/// anything else through any name it defines.
fn is_live(decl: &Decl, prelude: usize, own: &Interface, reached: &BTreeSet<Origin>) -> bool {
    let hit = |name: &str| reached.contains(&Origin::new(prelude, name));
    match decl {
        Decl::Instance { class, head, .. } => {
            let head_live = match head_type(head) {
                Some(ty) => !own.types.contains_key(ty) || hit(ty),
                None => true,
            };
            (!own.classes.contains_key(class) || hit(class)) && head_live
        }
        _ => defined_names(decl).into_iter().any(hit),
    }
}

/// The type constructor at the head of an instance head, if any.
fn head_type(head: &TypeAnnotation) -> Option<&str> {
    match head {
        TypeAnnotation::Concrete(name) | TypeAnnotation::App(name, _) => Some(name.as_str()),
        _ => None,
    }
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
pub(crate) fn program_exprs(program: &Program) -> Vec<&Expr> {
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
pub(crate) fn subexprs(expr: &Expr) -> Vec<&Expr> {
    match expr {
        Expr::Int(_) | Expr::Bool(_) | Expr::Char(_) | Expr::Float(_) | Expr::Var(_) => vec![],
        Expr::BinOp(_, a, b) | Expr::App(a, b) | Expr::Let(_, _, a, b) => vec![&**a, &**b],
        Expr::If(a, b, c) => vec![&**a, &**b, &**c],
        Expr::Fun(_, _, e)
        | Expr::Rec(_, e)
        | Expr::Neg(e)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::{eval_program, Environment};
    use crate::modules::{load_graph, MemorySource, PRELUDE_KEY, PRELUDE_SOURCE};
    use crate::pipeline::surface_program;
    use crate::typechecker::{typecheck_program_output_with_env, TypeEnv};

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
        let (typed, shown) =
            typecheck_program_output_with_env(&program, &mut env).map_err(|e| e.to_string())?;
        let surface = surface_program(&program, &typed, &env)?;
        let value = eval_program(&surface, &Environment::new()).map_err(|e| e.to_string())?;
        crate::output::surface_output(&value, &shown)
    }

    #[test]
    fn linked_keeps_the_source_name_without_a_prefix() {
        let table = LinkTable {
            entities: Vec::new(),
            contested: Entities::default(),
            names: Vec::new(),
            root: 0,
            mangle_all: true,
        };
        assert_eq!(table.linked(Ns::Value, &Origin::new(3, "f")), "f");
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

    /// The prelude file, for sources that import it implicitly.
    const PRELUDE: (&str, &str) = (PRELUDE_KEY, PRELUDE_SOURCE);

    /// Loads and links `root` with the prelude and the given files.
    fn linked_with_prelude(files: &[(&str, &str)], root: &str) -> Result<Linked, ModuleError> {
        let start = MemorySource::new().with_file(PRELUDE_KEY, PRELUDE_SOURCE);
        let source = files
            .iter()
            .fold(start, |source, (path, text)| source.with_file(path, text));
        link(&load_graph(&source, None, root)?)
    }

    #[test]
    fn an_unused_prelude_leaves_the_program_unchanged() {
        let source = MemorySource::new().with_file(PRELUDE_KEY, PRELUDE_SOURCE);
        let graph = load_graph(&source, None, "let x = 1;\nx + 1").unwrap();
        assert_eq!(graph.modules.len(), 2);
        let linked = link(&graph).unwrap();
        assert_eq!(linked.program, graph.modules[1].program);
        assert!(linked.renamed.is_empty());
    }

    /// The string names `root` links to, with the prelude and `files`.
    fn strings_of(files: &[(&str, &str)], root: &str) -> crate::ast::StringNames {
        linked_with_prelude(files, root).unwrap().program.strings
    }

    #[test]
    fn linked_programs_record_the_roots_string_names() {
        let plain = crate::ast::StringNames::default();
        assert_eq!(strings_of(&[], "length \"ab\""), plain);
        let own = "data Str = Nil | Cons Char Str;\n\
                   match \"ab\" with | Nil -> 0 | Cons c t -> 1";
        assert_eq!(strings_of(&[], own), plain);
        let lib = ("lib.par", "data List = Nil | Cons Char List;");
        let other = ("other.par", "data Other = Nil | Cons Int Other;");
        let root = "import \"lib.par\";\nimport qualified \"other.par\" as O;\n\
                    match \"ab\" with | Nil -> 0 | Cons c t -> 1";
        let contested = crate::ast::StringNames {
            cons: "#lib.Cons".to_string(),
            nil: "#lib.Nil".to_string(),
        };
        assert_eq!(strings_of(&[lib, other], root), contested);
    }

    #[test]
    fn the_prelude_supplies_only_the_declarations_in_use() {
        let root = "match \"hi\" with | Nil -> 0 | Cons c t -> 1";
        assert_eq!(run_files(&[PRELUDE], root), Ok("1".to_string()));
        let linked = linked_with_prelude(&[], root).unwrap();
        let text = format!("{:?}", linked.program.decls);
        assert!(
            text.contains("name: \"List\"") && !text.contains("Option"),
            "{text}"
        );
        assert!(linked.renamed.is_empty());
        let option = linked_with_prelude(&[], "Some 1").unwrap();
        let text = format!("{:?}", option.program.decls);
        let both = text.contains("name: \"Option\"") && text.contains("name: \"List\"");
        assert!(both, "{text}");
        let plain = linked_with_prelude(&[], "let x = 1;\nx + 2").unwrap();
        assert_eq!(plain.program.decls.len(), 1);
    }

    #[test]
    fn a_kept_class_keeps_only_the_instances_for_kept_types() {
        let prelude = "data Box a = MkBox a;\ndata Two a = MkTwo a a;\nclass Get f where { get : f a -> a };\ninstance Get Box where { get = fun b -> (match b with | MkBox x -> x) };\ninstance Get Two where { get = fun t -> (match t with | MkTwo x y -> x) };\n";
        let source = MemorySource::new().with_file(PRELUDE_KEY, prelude);
        let linked = link(&load_graph(&source, None, "get (MkBox 7)").unwrap()).unwrap();
        let text = format!("{:?}", linked.program.decls);
        assert!(
            text.contains("name: \"Box\"") && text.contains("name: \"Get\""),
            "{text}"
        );
        assert!(!text.contains("Two"), "{text}");
        assert_eq!(linked.program.decls.len(), 3);
        let files = [(PRELUDE_KEY, prelude)];
        assert_eq!(run_files(&files, "get (MkBox 7)"), Ok("7".to_string()));
    }

    #[test]
    fn own_and_imported_names_win_over_the_prelude() {
        let own = "data List = Nil | Cons Char List;\nmatch \"ab\" with | Nil -> 0 | Cons c t -> 1";
        assert_eq!(run_files(&[PRELUDE], own), Ok("1".to_string()));
        let linked = linked_with_prelude(&[], own).unwrap();
        assert_eq!(linked.program.decls.len(), 1);
        assert!(linked.renamed.is_empty());
        let lib = ("lib.par", "data Option a = None | Some a;");
        let root = "import \"lib.par\";\nmatch Some 1 with | Some n -> n | None -> 0";
        assert_eq!(run_files(&[PRELUDE, lib], root), Ok("1".to_string()));
        assert!(linked_with_prelude(&[lib], root)
            .unwrap()
            .renamed
            .is_empty());
    }

    #[test]
    fn an_explicit_prelude_import_replaces_the_implicit_one() {
        let only = "import \"std:prelude.par\" (List(..));\n";
        let list = format!("{only}match \"a\" with | Nil -> 0 | Cons c t -> 1");
        assert_eq!(run_files(&[PRELUDE], &list), Ok("1".to_string()));
        let expected = "<input> uses Some, which is not in scope".to_string();
        assert_eq!(
            run_files(&[PRELUDE], &format!("{only}Some 1")),
            Err(expected)
        );
    }

    #[test]
    fn the_prelude_runs_do_notation_map_and_operators() {
        let cases = [
            ("fromOption 0 (do { x <- Some 3; y <- Some 4; pure (x + y) })", "7"),
            ("fromOption 5 (do { x <- None; pure (x + 1) })", "5"),
            ("foldl (fun acc -> fun x -> acc * 10 + x) 0 (map (fun x -> x + 1) (Cons 1 (Cons 2 Nil)))", "23"),
            ("fromOption 0 ((fun x -> x * 10) <$> Some 2 >>= (fun y -> Some (y + 1)))", "21"),
            ("let xs = (fun x -> fun y -> x * 10 + y) <$> Cons 1 (Cons 2 Nil) <*> Cons 3 (Cons 4 Nil);\nfoldl (fun a -> fun b -> a + b) 0 xs * 100 + fromOption 0 (tail xs >>= head)", "7414"),
        ];
        for (root, expected) in cases {
            assert_eq!(
                run_files(&[PRELUDE], root),
                Ok(expected.to_string()),
                "{root}"
            );
        }
    }

    #[test]
    fn the_prelude_operators_bring_their_fixities() {
        let source = MemorySource::new().with_file(PRELUDE_KEY, PRELUDE_SOURCE);
        let graph = load_graph(&source, None, "1").unwrap();
        let fixity = |op: &str| {
            graph
                .fixities
                .lookup(&crate::fixity::InfixOp::User(op.to_string()))
        };
        let left = |prec| crate::fixity::Fixity {
            assoc: crate::fixity::Assoc::Left,
            prec,
        };
        assert_eq!(fixity(">>="), left(1));
        assert_eq!(fixity("<$>"), left(4));
        assert_eq!(fixity("<*>"), left(4));
    }

    #[test]
    fn the_prelude_list_functions_run() {
        let cases = [
            ("length \"abc\"", "3"),
            ("foldr (fun x -> fun acc -> acc * 10 + x) 0 (reverse (Cons 1 (Cons 2 (Cons 3 Nil))))", "123"),
            ("length (filter (fun x -> x > 1) (Cons 1 (Cons 2 (Cons 3 Nil))))", "2"),
            ("foldl (fun acc -> fun x -> acc * 10 + x) 0 (concat (Cons (Cons 1 (Cons 2 Nil)) (Cons Nil (Cons (Cons 3 Nil) Nil))))", "123"),
            ("fromOption 0 (head (Cons 7 Nil)) + fromOption 5 (head Nil) * 10", "57"),
            ("length (fromOption Nil (tail (Cons 1 (Cons 2 Nil)))) + length (fromOption (Cons 0 Nil) (tail Nil)) * 10", "11"),
        ];
        for (root, expected) in cases {
            assert_eq!(
                run_files(&[PRELUDE], root),
                Ok(expected.to_string()),
                "{root}"
            );
        }
    }

    #[test]
    fn the_prelude_keeps_classes_only_when_reached() {
        let kinds = |root: &str| {
            let decls = linked_with_prelude(&[], root).unwrap().program.decls;
            let classes = decls
                .iter()
                .filter(|decl| matches!(decl, Decl::Class { .. }))
                .count();
            let instances = decls
                .iter()
                .filter(|decl| matches!(decl, Decl::Instance { .. }))
                .count();
            (classes, instances, format!("{decls:?}"))
        };
        let (classes, instances, text) = kinds("length \"abc\"");
        assert_eq!((classes, instances), (0, 0), "{text}");
        let (classes, instances, text) = kinds("length (map (fun x -> x) (Cons 1 Nil))");
        assert_eq!((classes, instances), (1, 1), "{text}");
        let (classes, instances, text) =
            kinds("fromOption 0 (bind (Some 1) (fun x -> pure (x + 1)))");
        assert_eq!((classes, instances), (3, 6), "{text}");
        assert!(text.contains("name: \"List\""), "{text}");
    }

    #[test]
    fn hiding_the_prelude_classes_allows_own_ones() {
        let root = "import \"std:prelude.par\" hiding (Functor, Applicative, Monad);\n\
                    class Monad m where { bind : m a -> (a -> m b) -> m b };\n\
                    instance Monad Option where { bind = fun o -> fun k -> (match o with | None -> None | Some v -> k v) };\n\
                    fromOption 0 (bind (Some 2) (fun x -> Some (x * 5))) + fromOption 0 (do { x <- Some 2; Some (x + 1) })";
        assert_eq!(run_files(&[PRELUDE], root), Ok("13".to_string()));
    }

    #[test]
    fn an_instance_of_a_prelude_class_for_a_prelude_type_is_a_duplicate() {
        let root = "instance Monad Option where { bind = fun o -> fun k -> (match o with | None -> None | Some v -> k v) };\n0";
        let err = run_files(&[PRELUDE], root).unwrap_err();
        assert!(
            err.starts_with("Duplicate instance: ")
                && err.contains("Monad")
                && err.contains("Option"),
            "{err}"
        );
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

    #[test]
    fn builtin_ord_names_link_and_an_imported_compare_shadows() {
        let root = "match compare 1 2 with | LT -> 1 | EQ -> 2 | GT -> 3";
        assert_eq!(run("let one = 1;", root), Ok("1".to_string()));
        let lib = "let compare = fun a -> fun b -> a - b;";
        assert_eq!(
            run(lib, "import \"lib.par\";\ncompare 5 2"),
            Ok("3".to_string())
        );
    }

    #[test]
    fn a_builtin_show_keeps_the_prelude_string_type() {
        let linked = linked_with_prelude(&[], "show 42").unwrap();
        let text = format!("{:?}", linked.program.decls);
        assert!(
            text.contains("name: \"List\"") && !text.contains("Option"),
            "{text}"
        );
        assert_eq!(run_files(&[PRELUDE], "show 42"), Ok("\"42\"".to_string()));
        let shadowed = "let show = fun x -> x + 1;\nshow 41";
        assert_eq!(run_files(&[PRELUDE], shadowed), Ok("42".to_string()));
        let unused = linked_with_prelude(&[], shadowed).unwrap();
        assert_eq!(unused.program.decls.len(), 1);
        let user =
            "data Color = Red;\ninstance Show Color where { show = fun c -> \"Red\" };\nshow Red";
        assert_eq!(run_files(&[PRELUDE], user), Ok("\"Red\"".to_string()));
    }

    #[test]
    fn a_derived_show_keeps_the_prelude_string_type() {
        let expected = "\"Some 1\"";
        assert_eq!(
            run_files(&[PRELUDE], "show (Some 1)"),
            Ok(expected.to_string())
        );
    }
}
