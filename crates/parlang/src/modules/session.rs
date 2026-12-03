//! The module state of a REPL session.
//!
//! Every module a REPL input imports is loaded once per session, the first
//! time an input imports it directly or transitively, and every entity it
//! defines gets the stable linked name `#<prefix>.<name>`. The session maps
//! the plain and alias-qualified names the next input sees to linked names;
//! a later import or definition of a name wins; a name two imports of one
//! input both provide stays ambiguous until a later import (or, for a value,
//! a later definition) replaces it. The session caches the text of every
//! loaded module, so editing its file later in the session has no effect;
//! import paths are still resolved on every input. An input may not define a type, constructor
//! or class that an import provides. The implicitly imported prelude is only
//! a fallback below the names earlier inputs define, never counts as such an
//! import, and is linked in whole by the first input that succeeds.

use std::cell::RefCell;
use std::collections::BTreeMap;

use crate::ast::Program;
use crate::fixity::FixityTable;

use super::graph::{load_graph_with, ModuleGraph};
use super::link::{LinkTable, Ns};
use super::rename::{origins_in, rename_line, rename_module, NameMap, Outer};
use super::{ModuleError, ModuleSource, Names, Origin, PRELUDE_KEY};

/// The module state of one REPL session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Session {
    /// Session prefix of every module loaded so far, by module key.
    prefixes: BTreeMap<String, String>,
    /// Linked name of each unqualified name the next input sees.
    plain: NameMap,
    /// Linked names visible as `alias.name`, per alias.
    qualified: BTreeMap<String, NameMap>,
    /// Linked method names of each imported class, by linked class name.
    methods: BTreeMap<String, BTreeMap<String, String>>,
    /// Source name of every linked name, for output.
    sources: BTreeMap<String, String>,
    /// Text of every loaded module, by module key.
    texts: BTreeMap<String, String>,
}

/// A module source that serves the modules a session already loaded from
/// their cached text and records the text of the ones it reads.
struct Cached<'s> {
    /// Where new modules come from.
    source: &'s dyn ModuleSource,
    /// Text of the modules loaded so far.
    texts: &'s BTreeMap<String, String>,
    /// Text of the modules read through this source.
    read: RefCell<BTreeMap<String, String>>,
}

impl ModuleSource for Cached<'_> {
    fn resolve(&self, importer: Option<&str>, path: &str) -> Option<String> {
        self.source.resolve(importer, path)
    }

    fn read(&self, key: &str) -> Result<String, String> {
        if let Some(text) = self.texts.get(key) {
            return Ok(text.clone());
        }
        let text = self.source.read(key)?;
        self.read.borrow_mut().insert(key.to_string(), text.clone());
        Ok(text)
    }
}

/// A REPL input renamed against a session.
#[derive(Debug, Clone, PartialEq)]
pub struct Pending {
    /// The declarations of the modules the input loads, then the input's own
    /// declarations and body.
    pub program: Program,
    /// The session to keep once the input type checks and evaluates.
    pub session: Session,
    /// The fixity table the input was parsed to: the earlier inputs', the
    /// imported and the input's own fixities.
    pub fixities: FixityTable,
}

impl Session {
    /// Whether no input has loaded a module yet.
    pub fn is_empty(&self) -> bool {
        self.prefixes.is_empty()
    }

    /// Whether an input has loaded a module other than the prelude.
    pub fn has_imports(&self) -> bool {
        self.prefixes.keys().any(|key| key != PRELUDE_KEY)
    }

    /// Loads the modules REPL input `text` imports and renames it against
    /// this session; `fixities` are the operator fixities of earlier inputs.
    /// Relative import paths resolve against `source`'s base directory.
    ///
    /// # Errors
    ///
    /// Returns a [`ModuleError`] when an import cannot be loaded, a reference
    /// is ambiguous or names an unknown qualifier, or the input defines a
    /// type, constructor or class that an import provides
    /// ([`ModuleError::ImportedRedefinition`]).
    pub fn process(
        &self,
        source: &dyn ModuleSource,
        text: &str,
        fixities: &FixityTable,
    ) -> Result<Pending, ModuleError> {
        let cached = Cached {
            source,
            texts: &self.texts,
            read: RefCell::default(),
        };
        let graph = load_graph_with(&cached, None, text, fixities)?;
        let mut next = self.clone();
        next.texts.extend(cached.read.into_inner());
        let root = graph.modules.len().saturating_sub(1);
        let prefixes: Vec<String> = graph
            .modules
            .iter()
            .enumerate()
            .map(|(index, module)| {
                if index == root {
                    module.name.clone()
                } else {
                    next.prefix(&module.key, &module.name)
                }
            })
            .collect();
        let table = LinkTable::with_session(&graph, prefixes);
        let mut decls = Vec::new();
        for (index, module) in graph.modules.iter().enumerate().take(root) {
            if !self.prefixes.contains_key(&module.key) {
                decls.append(&mut rename_module(&graph, &table, index)?.0);
                next.record_module(&graph, &table, index);
            }
        }
        self.check_redefinitions(&graph, &table)?;
        let outer = Outer {
            plain: &self.plain,
            qualified: &self.qualified,
            methods: &self.methods,
        };
        let (mut own, body) = rename_line(&graph, &table, &outer)?;
        decls.append(&mut own);
        next.commit_scope(&graph, &table);
        Ok(Pending {
            program: Program {
                decls,
                body,
                strings: super::rename::root_string_names(&graph, &table, Some(&outer)),
            },
            session: next,
            fixities: graph.fixities,
        })
    }

    /// `text` with every linked name of an imported entity shown as its
    /// source name. Longer names are replaced first, so `#lib.Tree` never
    /// loses its tail to `#lib.T`.
    pub fn demangle(&self, text: &str) -> String {
        let mut names: Vec<(&String, &String)> = self.sources.iter().collect();
        names.sort_by_key(|(linked, _)| std::cmp::Reverse(linked.len()));
        names
            .into_iter()
            .fold(text.to_string(), |out, (linked, source)| {
                out.replace(linked.as_str(), source)
            })
    }

    /// The session prefix of the module with `key`; a module seen for the
    /// first time claims `name`, or `name_2`, `name_3`, ... when taken.
    fn prefix(&mut self, key: &str, name: &str) -> String {
        if let Some(prefix) = self.prefixes.get(key) {
            return prefix.clone();
        }
        let mut prefix = name.to_string();
        let mut suffix = 2_usize;
        while self.prefixes.values().any(|taken| *taken == prefix) {
            prefix = format!("{name}_{suffix}");
            suffix += 1;
        }
        self.prefixes.insert(key.to_string(), prefix.clone());
        prefix
    }

    /// Records the linked names of module `index`, which this input loads.
    fn record_module(&mut self, graph: &ModuleGraph, table: &LinkTable, index: usize) {
        for ns in Ns::ALL {
            for name in table.module_names(index, ns) {
                let linked = table.linked(ns, &Origin::new(index, name));
                self.sources.insert(linked, name.clone());
            }
        }
        for (class, entry) in &graph.modules[index].own.classes {
            let methods = entry
                .methods
                .iter()
                .map(|method| {
                    let linked = table.linked(Ns::Value, &Origin::new(index, method));
                    (method.clone(), linked)
                })
                .collect();
            let linked = table.linked(Ns::Class, &Origin::new(index, class));
            self.methods.insert(linked, methods);
        }
    }

    /// Rejects an input type, constructor or class whose name an import of
    /// this or an earlier input provides.
    fn check_redefinitions(
        &self,
        graph: &ModuleGraph,
        table: &LinkTable,
    ) -> Result<(), ModuleError> {
        let root = &graph.modules[table.root];
        for ns in [Ns::Ctor, Ns::Type, Ns::Class] {
            for name in table.module_names(table.root, ns) {
                let earlier = self.plain[ns as usize]
                    .get(name)
                    .is_some_and(|linked| linked.is_empty() || linked.starts_with('#'));
                if earlier || !origins_in(&root.scope.unqualified, ns, name).is_empty() {
                    return Err(ModuleError::ImportedRedefinition {
                        name: name.clone(),
                        module: root.key.clone(),
                    });
                }
            }
        }
        Ok(())
    }

    /// Makes the names this input imports, then the ones it defines, visible
    /// to later inputs.
    fn commit_scope(&mut self, graph: &ModuleGraph, table: &LinkTable) {
        let scope = &graph.modules[table.root].scope;
        merge_names(&mut self.plain, &scope.unqualified, table);
        for (alias, names) in &scope.qualified {
            let mut linked = NameMap::default();
            merge_names(&mut linked, names, table);
            self.qualified.insert(alias.clone(), linked);
        }
        for ns in Ns::ALL {
            for name in table.module_names(table.root, ns) {
                self.plain[ns as usize].insert(name.clone(), name.clone());
            }
        }
    }
}

/// Points every name of `names` with one origin at its linked name in `map`
/// and marks the ambiguous ones with an empty linked name.
fn merge_names(map: &mut NameMap, names: &Names, table: &LinkTable) {
    for ns in Ns::ALL {
        for name in names_in(names, ns) {
            if let [origin] = origins_in(names, ns, name).as_slice() {
                map[ns as usize].insert(name.clone(), table.linked(ns, origin));
            } else {
                map[ns as usize].insert(name.clone(), String::new());
            }
        }
    }
}

/// The names `names` makes visible in namespace `ns`.
fn names_in(names: &Names, ns: Ns) -> Vec<&String> {
    match ns {
        Ns::Value => names.values.keys().collect(),
        Ns::Ctor => names.constructors.keys().collect(),
        Ns::Type => names.types.keys().collect(),
        Ns::Class => names.classes.keys().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixity::{Assoc, Fixity, InfixOp};
    use crate::modules::{MemorySource, PRELUDE_KEY, PRELUDE_SOURCE, ROOT_KEY};

    /// `lib.par`: a data type, a value, a class and an `infixr 5` operator.
    const LIB: &str = "data Shape = Dot | Box Int;\nlet double = fun x -> x * 2;\nclass Size a where { size : a -> Int };\nlet (<+>) = fun x -> fun y -> x - y;\ninfixr 5 <+>;";

    /// `lib.par`, and `uses.par`, which imports it.
    fn source() -> MemorySource {
        MemorySource::new().with_file("lib.par", LIB).with_file(
            "uses.par",
            "import \"lib.par\";\nlet quad = fun x -> double (double x);",
        )
    }

    /// Processes `text` against `session`, commits it and returns the
    /// renamed program's `Debug` text.
    fn step(session: &mut Session, text: &str) -> String {
        let pending = session
            .process(&source(), text, &FixityTable::default())
            .unwrap();
        *session = pending.session;
        format!("{:?}", pending.program)
    }

    #[test]
    fn imports_are_loaded_once_with_stable_names() {
        let mut session = Session::default();
        let first = step(&mut session, "import \"lib.par\";");
        assert!(first.contains("Data { name: \"#lib.Shape\""), "{first}");
        assert!(first.contains("\"#lib.double\""), "{first}");
        let second = step(&mut session, "double 2");
        assert!(second.contains("Var(\"#lib.double\")"), "{second}");
        let third = step(&mut session, "import \"uses.par\";");
        assert!(!third.contains("Data {"), "{third}");
        assert!(third.contains("\"#uses.quad\""), "{third}");
        assert!(third.contains("Var(\"#lib.double\")"), "{third}");
    }

    #[test]
    fn later_definitions_shadow_imports_and_qualified_names_still_reach_them() {
        let mut session = Session::default();
        step(&mut session, "import \"lib.par\" as L;");
        step(&mut session, "let double = fun x -> x;");
        let used = step(&mut session, "double (L.double 1)");
        assert!(used.contains("Var(\"double\")"), "{used}");
        assert!(used.contains("Var(\"#lib.double\")"), "{used}");
    }

    #[test]
    fn qualified_only_imports_stay_invisible_unqualified() {
        let mut session = Session::default();
        step(&mut session, "import qualified \"lib.par\" as L;");
        let used = step(&mut session, "(double, L.double)");
        assert!(used.contains("Var(\"double\")"), "{used}");
        assert!(used.contains("Var(\"#lib.double\")"), "{used}");
    }

    #[test]
    fn redefining_an_imported_type_is_an_error() {
        let fixities = FixityTable::default();
        let mut session = Session::default();
        step(&mut session, "import \"lib.par\";");
        let later = session.process(&source(), "data Shape = Circle;", &fixities);
        let shape = ModuleError::ImportedRedefinition {
            name: "Shape".to_string(),
            module: ROOT_KEY.to_string(),
        };
        assert_eq!(later.unwrap_err(), shape);
        let input = "import \"lib.par\";\ndata Other = Dot;";
        let same = Session::default().process(&source(), input, &fixities);
        let dot = ModuleError::ImportedRedefinition {
            name: "Dot".to_string(),
            module: ROOT_KEY.to_string(),
        };
        assert_eq!(same.unwrap_err(), dot);
    }

    #[test]
    fn instances_on_later_lines_use_the_imported_method_names() {
        let mut session = Session::default();
        step(&mut session, "import \"lib.par\";");
        let instance = step(
            &mut session,
            "instance Size Bool where { size = fun b -> 1 };",
        );
        assert!(instance.contains("class: \"#lib.Size\""), "{instance}");
        assert!(instance.contains("\"#lib.size\""), "{instance}");
    }

    #[test]
    fn demangle_shows_source_names() {
        let mut session = Session::default();
        step(&mut session, "import \"lib.par\";");
        assert_eq!(
            session.demangle("#lib.Box(2) : #lib.Shape"),
            "Box(2) : Shape"
        );
    }

    #[test]
    fn modules_keep_their_first_text() {
        let mut session = Session::default();
        step(&mut session, "import \"lib.par\";");
        let edited = MemorySource::new().with_file("lib.par", "let extra = 1;");
        let input = "import \"lib.par\";\nextra";
        let pending = session
            .process(&edited, input, &FixityTable::default())
            .unwrap();
        let used = format!("{:?}", pending.program);
        assert!(used.contains("Var(\"extra\")"), "{used}");
        assert!(!used.contains("#lib.extra"), "{used}");
    }

    #[test]
    fn names_two_imports_provide_stay_ambiguous() {
        let fixities = FixityTable::default();
        let source = source().with_file("other.par", "let double = fun x -> x;");
        let both = "import \"lib.par\";\nimport \"other.par\";";
        let session = Session::default()
            .process(&source, both, &fixities)
            .unwrap()
            .session;
        let later = session.process(&source, "double 1", &fixities);
        assert!(
            matches!(later, Err(ModuleError::AmbiguousName { .. })),
            "{later:?}"
        );
    }

    #[test]
    fn prelude_names_are_a_fallback_that_inputs_may_redefine() {
        let fixities = FixityTable::default();
        let source = source().with_file(PRELUDE_KEY, PRELUDE_SOURCE);
        let first = Session::default()
            .process(&source, "Some 1", &fixities)
            .unwrap();
        let text = format!("{:?}", first.program);
        assert!(text.contains("Constructor(\"#prelude.Some\""), "{text}");
        assert!(!first.session.has_imports());
        let list = "data List a = Nil | Cons a (List a);";
        let mine = first.session.process(&source, list, &fixities).unwrap();
        let used = mine
            .session
            .process(&source, "Cons 1 Nil", &fixities)
            .unwrap();
        let text = format!("{:?}", used.program);
        assert!(text.contains("Constructor(\"Cons\""), "{text}");
        assert!(!text.contains("#prelude"), "{text}");
        let imported = used
            .session
            .process(&source, "import \"lib.par\";", &fixities)
            .unwrap();
        assert!(imported.session.has_imports());
    }

    #[test]
    fn string_literals_record_the_session_list_names() {
        let fixities = FixityTable::default();
        let source = source().with_file(PRELUDE_KEY, PRELUDE_SOURCE);
        let first = Session::default()
            .process(&source, "\"ab\"", &fixities)
            .unwrap();
        let prelude = crate::ast::StringNames {
            cons: "#prelude.Cons".to_string(),
            nil: "#prelude.Nil".to_string(),
        };
        assert_eq!(first.program.strings, prelude);
        let list = "data List a = Nil | Cons a (List a);";
        let mine = first.session.process(&source, list, &fixities).unwrap();
        let used = mine.session.process(&source, "\"ab\"", &fixities).unwrap();
        assert_eq!(used.program.strings, crate::ast::StringNames::default());
    }

    #[test]
    fn imported_fixities_reach_the_input() {
        let pending = Session::default()
            .process(&source(), "import \"lib.par\";\n1", &FixityTable::default())
            .unwrap();
        let op = InfixOp::User("<+>".to_string());
        let infixr5 = Fixity {
            assoc: Assoc::Right,
            prec: 5,
        };
        assert_eq!(pending.fixities.lookup(&op), infixr5);
    }
}
