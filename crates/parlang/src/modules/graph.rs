//! Loading the import graph of a root program.
//!
//! [`load_graph`] walks imports depth-first from the root, loads every file
//! once (by its canonical key), rejects import cycles, and parses each module
//! with the fixities of the operators its imports bring into unqualified
//! scope. A module's own top-level definition shadows an imported entity of
//! the same name, so an imported fixity never applies to the module's own
//! operator.
//!
//! Each module gets a unique mangle prefix ([`LoadedModule::name`]): the file
//! stem with every character outside `[A-Za-z0-9_]` replaced by `_`, prefixed
//! with `m_` when empty or starting with a digit, and suffixed `_2`, `_3`, ...
//! when already taken (in load order). The root without a key is `main`.

use std::collections::{BTreeSet, HashMap};

use crate::ast::{Decl, ImportDecl, Program};
use crate::fixity::FixityTable;
use crate::parser::{parse_outline, parse_program_with_fixities};

use super::interface::{
    export_interface, import_scope, own_interface, Interface, ResolvedImport, Scope,
};
use super::source::{ModuleSource, STD_PREFIX};
use super::ModuleError;

/// Key reported for a root program that has no key of its own.
pub const ROOT_KEY: &str = "<input>";

/// Mangle prefix of a root program without a key.
const ROOT_NAME: &str = "main";

/// One loaded module.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedModule {
    /// Canonical key ([`ROOT_KEY`] for a root without a key).
    pub key: String,
    /// Unique mangle prefix for the linker.
    pub name: String,
    /// The parsed program, including its header and imports.
    pub program: Program,
    /// Index of the target of each `import` declaration, in order.
    pub imports: Vec<usize>,
    /// What the module sees through its imports.
    pub scope: Scope,
    /// Everything the module defines itself (its `own_interface`).
    pub own: Interface,
    /// The module's export interface.
    pub interface: Interface,
}

/// Every module reachable from a root, in dependency order: each module comes
/// after every module it imports, and the root is last.
#[derive(Debug, Clone, PartialEq)]
pub struct ModuleGraph {
    /// The loaded modules.
    pub modules: Vec<LoadedModule>,
    /// The fixity table the root's parse ended with: its base fixities, the
    /// ones it imports and its own declarations.
    pub fixities: FixityTable,
}

impl ModuleGraph {
    /// The root module (the last one).
    pub fn root(&self) -> Option<&LoadedModule> {
        self.modules.last()
    }
}

/// Load `root_source` and everything it imports, transitively.
///
/// `root_key` is the root's own key, if it has one; its imports resolve
/// relative to it (or to the source's base directory when `None`). It must
/// be a canonical key as returned by [`ModuleSource::resolve`], so that an
/// import leading back to the root is recognised as a cycle.
///
/// # Errors
///
/// Returns [`ModuleError::NotFound`], [`ModuleError::Read`] or
/// [`ModuleError::Parse`] when a module cannot be resolved, read or parsed,
/// [`ModuleError::Cycle`] for an import cycle, and any error of
/// [`import_scope`] or [`export_interface`].
pub fn load_graph(
    source: &dyn ModuleSource,
    root_key: Option<&str>,
    root_source: &str,
) -> Result<ModuleGraph, ModuleError> {
    load_graph_with(source, root_key, root_source, &FixityTable::default())
}

/// [`load_graph`] where the root is parsed with `root_fixities` (a REPL's
/// fixities of earlier inputs) beneath the fixities it imports.
///
/// # Errors
///
/// As [`load_graph`].
pub fn load_graph_with(
    source: &dyn ModuleSource,
    root_key: Option<&str>,
    root_source: &str,
    root_fixities: &FixityTable,
) -> Result<ModuleGraph, ModuleError> {
    let mut loader = Loader {
        source,
        modules: Vec::new(),
        index: HashMap::new(),
        stack: Vec::new(),
        used_names: BTreeSet::new(),
        fixities: root_fixities.clone(),
    };
    loader.load(root_key, root_source)?;
    Ok(ModuleGraph {
        modules: loader.modules,
        fixities: loader.fixities,
    })
}

/// Depth-first loader state.
struct Loader<'s> {
    /// Where module text comes from.
    source: &'s dyn ModuleSource,
    /// Finished modules in dependency order.
    modules: Vec<LoadedModule>,
    /// Index of each finished module by key.
    index: HashMap<String, usize>,
    /// Keys of the modules being loaded, outermost first.
    stack: Vec<String>,
    /// Mangle prefixes already taken.
    used_names: BTreeSet<String>,
    /// The root's base fixities until the root is parsed, then the table its
    /// parse ended with.
    fixities: FixityTable,
}

impl Loader<'_> {
    /// Load the module with `key` and text `text` after its imports; returns
    /// its index.
    fn load(&mut self, key: Option<&str>, text: &str) -> Result<usize, ModuleError> {
        let label = key.unwrap_or(ROOT_KEY).to_string();
        let outline = parse_outline(text).map_err(|message| ModuleError::Parse {
            module: label.clone(),
            message,
        })?;
        let imports = imports_of(&outline);
        self.stack.push(label.clone());
        let targets: Result<Vec<usize>, ModuleError> = imports
            .iter()
            .map(|import| self.load_import(key, &label, import))
            .collect();
        self.stack.pop();
        self.finish(key, &label, text, &outline, targets?)
    }

    /// Resolve and load the target of `import`; returns its index.
    fn load_import(
        &mut self,
        importer: Option<&str>,
        label: &str,
        import: &ImportDecl,
    ) -> Result<usize, ModuleError> {
        let target =
            self.source
                .resolve(importer, &import.path)
                .ok_or_else(|| ModuleError::NotFound {
                    path: import.path.clone(),
                    importer: label.to_string(),
                })?;
        if let Some(start) = self.stack.iter().position(|open| *open == target) {
            let mut cycle = self.stack[start..].to_vec();
            cycle.push(target);
            return Err(ModuleError::Cycle(cycle));
        }
        if let Some(&index) = self.index.get(&target) {
            return Ok(index);
        }
        let text = self
            .source
            .read(&target)
            .map_err(|message| ModuleError::Read {
                module: target.clone(),
                message,
            })?;
        self.load(Some(&target), &text)
    }

    /// Parse the module with its imported fixities, compute its scope and
    /// interfaces, and append it. Imported fixities of names the module
    /// defines itself (found in its `outline`) are left out of the parse.
    fn finish(
        &mut self,
        key: Option<&str>,
        label: &str,
        text: &str,
        outline: &Program,
        targets: Vec<usize>,
    ) -> Result<usize, ModuleError> {
        let imports = imports_of(outline);
        let resolved: Vec<ResolvedImport<'_>> = imports
            .iter()
            .zip(&targets)
            .map(|(decl, &target)| {
                let module = &self.modules[target];
                ResolvedImport {
                    decl,
                    key: &module.key,
                    interface: &module.interface,
                }
            })
            .collect();
        let scope = import_scope(label, &resolved)?;
        // The outline parse is kept on purpose: it is the only way to know the
        // module's own names before the imported fixities are installed.
        let shadowed = own_interface(0, outline).values;
        let mut base = if self.stack.is_empty() {
            self.fixities.clone()
        } else {
            FixityTable::default()
        };
        for (op, fixity) in &scope.unqualified.fixities {
            if !shadowed.contains_key(op) {
                base.insert(op.clone(), *fixity);
            }
        }
        for (alias, names) in &scope.qualified {
            for (op, fixity) in &names.fixities {
                base.insert(format!("{alias}.{op}"), *fixity);
            }
        }
        let (program, table) =
            parse_program_with_fixities(text, &base).map_err(|message| ModuleError::Parse {
                module: label.to_string(),
                message,
            })?;
        if self.stack.is_empty() {
            self.fixities = table;
        }
        let index = self.modules.len();
        let own = own_interface(index, &program);
        let interface = export_interface(label, &program, &own, &scope)?;
        let name = self.unique_name(key);
        self.modules.push(LoadedModule {
            key: label.to_string(),
            name,
            program,
            imports: targets,
            scope,
            own,
            interface,
        });
        if key.is_some() {
            self.index.insert(label.to_string(), index);
        }
        Ok(index)
    }

    /// A mangle prefix for `key` not used by any loaded module.
    fn unique_name(&mut self, key: Option<&str>) -> String {
        let base = mangle_base(key);
        let mut name = base.clone();
        let mut suffix = 2_usize;
        while self.used_names.contains(&name) {
            name = format!("{base}_{suffix}");
            suffix += 1;
        }
        self.used_names.insert(name.clone());
        name
    }
}

/// The `import` declarations of `program`, in source order.
fn imports_of(program: &Program) -> Vec<ImportDecl> {
    program
        .decls
        .iter()
        .filter_map(|decl| match decl {
            Decl::Import(import) => Some(import.clone()),
            _ => None,
        })
        .collect()
}

/// The sanitised file stem of `key` (see the module documentation).
fn mangle_base(key: Option<&str>) -> String {
    let Some(key) = key else {
        return ROOT_NAME.to_string();
    };
    let key = key.strip_prefix(STD_PREFIX).unwrap_or(key);
    let file = key.rsplit(['/', '\\']).next().unwrap_or(key);
    let stem = file.strip_suffix(".par").unwrap_or(file);
    let mut name: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
        name.insert_str(0, "m_");
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Expr;
    use crate::modules::MemorySource;

    const OPS: &str = "infixr 5 ++;\nlet (++) = fun a -> fun b -> a;\n";
    const OTHER_OPS: &str = "infixl 6 ++;\nlet (++) = fun a -> fun b -> b;\n";

    fn keys(graph: &ModuleGraph) -> Vec<&str> {
        graph
            .modules
            .iter()
            .map(|module| module.key.as_str())
            .collect()
    }

    fn op(left: Expr, right: Expr) -> Expr {
        let var = Expr::Var("++".to_string());
        Expr::App(
            Box::new(Expr::App(Box::new(var), Box::new(left))),
            Box::new(right),
        )
    }

    fn root_body(source: &MemorySource, root: &str) -> Option<Expr> {
        let graph = load_graph(source, None, root).unwrap();
        graph.root().unwrap().program.body.clone()
    }

    #[test]
    fn root_without_imports_is_a_single_module() {
        let graph = load_graph(&MemorySource::new(), None, "1").unwrap();
        assert_eq!(keys(&graph), [ROOT_KEY]);
        assert_eq!(graph.modules[0].name, "main");
        assert!(graph.modules[0].imports.is_empty());
    }

    #[test]
    fn chain_loads_in_dependency_order() {
        let source = MemorySource::new()
            .with_file("a.par", "import \"b.par\";\nlet a = 1;")
            .with_file("b.par", "let b = 2;");
        let graph = load_graph(&source, None, "import \"a.par\";\n1").unwrap();
        assert_eq!(keys(&graph), ["b.par", "a.par", ROOT_KEY]);
        assert_eq!(graph.modules[1].imports, [0]);
        assert_eq!(graph.modules[2].imports, [1]);
    }

    #[test]
    fn diamond_loads_the_shared_module_once() {
        let source = MemorySource::new()
            .with_file("a.par", "import \"c.par\";\nlet a = 1;")
            .with_file("b.par", "import \"c.par\";\nlet b = 1;")
            .with_file("c.par", "let c = 1;");
        let graph = load_graph(&source, None, "import \"a.par\";\nimport \"b.par\";\n1").unwrap();
        assert_eq!(keys(&graph), ["c.par", "a.par", "b.par", ROOT_KEY]);
        assert_eq!(graph.modules[2].imports, [0]);
    }

    #[test]
    fn root_key_resolves_imports_from_its_directory() {
        let source = MemorySource::new().with_file("app/helper.par", "let h = 1;");
        let graph = load_graph(&source, Some("app/main.par"), "import \"helper.par\";\n1").unwrap();
        assert_eq!(keys(&graph), ["app/helper.par", "app/main.par"]);
    }

    #[test]
    fn import_cycle_is_an_error() {
        let source = MemorySource::new()
            .with_file("a.par", "import \"b.par\";\nlet a = 1;")
            .with_file("b.par", "import \"a.par\";\nlet b = 1;");
        let result = load_graph(&source, None, "import \"a.par\";\n1");
        let cycle = vec![
            "a.par".to_string(),
            "b.par".to_string(),
            "a.par".to_string(),
        ];
        assert_eq!(result, Err(ModuleError::Cycle(cycle)));
    }

    #[test]
    fn missing_import_names_the_importer() {
        let source = MemorySource::new().with_file("a.par", "import \"nope.par\";\nlet a = 1;");
        assert_eq!(
            load_graph(&source, None, "import \"a.par\";\n1"),
            Err(ModuleError::NotFound {
                path: "nope.par".to_string(),
                importer: "a.par".to_string(),
            })
        );
    }

    #[test]
    fn parse_error_names_the_module() {
        let source = MemorySource::new().with_file("lib/bad.par", "let = ;");
        let result = load_graph(&source, None, "import \"lib/bad.par\";\n1");
        assert!(
            matches!(result, Err(ModuleError::Parse { module, .. }) if module == "lib/bad.par")
        );
    }

    #[test]
    fn imported_fixity_applies_to_the_importer() {
        let source = MemorySource::new().with_file("lib.par", OPS);
        let body = root_body(&source, "import \"lib.par\";\n1 ++ 2 ++ 3");
        assert_eq!(body, Some(op(Expr::Int(1), op(Expr::Int(2), Expr::Int(3)))));
    }

    #[test]
    fn hidden_or_qualified_operators_keep_the_default_fixity() {
        let source = MemorySource::new().with_file("lib.par", OPS);
        let left = Some(op(op(Expr::Int(1), Expr::Int(2)), Expr::Int(3)));
        assert_eq!(
            root_body(&source, "import \"lib.par\" hiding ((++));\n1 ++ 2 ++ 3"),
            left
        );
        assert_eq!(
            root_body(&source, "import qualified \"lib.par\" as L;\n1 ++ 2 ++ 3"),
            left
        );
    }

    #[test]
    fn qualified_operators_get_the_imported_fixity() {
        let source = MemorySource::new().with_file("lib.par", OPS);
        let qop = |left: Expr, right: Expr| {
            let var = Expr::Var("L.++".to_string());
            Expr::App(
                Box::new(Expr::App(Box::new(var), Box::new(left))),
                Box::new(right),
            )
        };
        let right = Some(qop(Expr::Int(1), qop(Expr::Int(2), Expr::Int(3))));
        let root = "import qualified \"lib.par\" as L;\n1 L.++ 2 L.++ 3";
        assert_eq!(root_body(&source, root), right);
    }

    #[test]
    fn own_operator_definition_shadows_the_imported_fixity() {
        let source = MemorySource::new().with_file("lib.par", OPS);
        let root = "import \"lib.par\";\nlet (++) = fun a -> fun b -> b;\n1 ++ 2 ++ 3";
        let left = Some(op(op(Expr::Int(1), Expr::Int(2)), Expr::Int(3)));
        assert_eq!(root_body(&source, root), left);
        let graph = load_graph(&source, None, root).unwrap();
        let module = graph.root().unwrap();
        assert!(module.own.values.contains_key("++"));
        assert!(!module.interface.fixities.contains_key("++"));
    }

    #[test]
    fn conflicting_imported_fixities_are_an_error() {
        let source = MemorySource::new()
            .with_file("a.par", OPS)
            .with_file("b.par", OTHER_OPS);
        assert_eq!(
            load_graph(&source, None, "import \"a.par\";\nimport \"b.par\";\n1"),
            Err(ModuleError::FixityConflict {
                operator: "++".to_string(),
                module: ROOT_KEY.to_string(),
            })
        );
    }

    #[test]
    fn mangle_names_are_unique_and_sanitised() {
        let source = MemorySource::new()
            .with_file("x/util.par", "let u = 1;")
            .with_file("y/util.par", "let v = 1;")
            .with_file("lib/my-mod.par", "let w = 1;")
            .with_file("1st.par", "let z = 1;");
        let root = "import \"x/util.par\";\nimport \"y/util.par\";\nimport \"lib/my-mod.par\";\nimport \"1st.par\";\n1";
        let graph = load_graph(&source, None, root).unwrap();
        let names: Vec<&str> = graph
            .modules
            .iter()
            .map(|module| module.name.as_str())
            .collect();
        assert_eq!(names, ["util", "util_2", "my_mod", "m_1st", "main"]);
    }
}
