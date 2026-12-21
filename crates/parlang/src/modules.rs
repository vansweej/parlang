//! Typed modules: every `.par` file is a module.
//!
//! A file may start with a `module (...)` export header followed by `import`
//! declarations. Without a header a module exports all of its own top-level
//! declarations: values, data types with their constructors, type aliases,
//! classes with their methods, and the fixities of exported operators. With a
//! header it exports exactly the listed items. Imports are never re-exported
//! unless named (or covered by `module M`). Instances always travel and are
//! not part of any interface.
//!
//! The module system is built in two steps:
//!
//! - TM-2a (this module) resolves and loads the import graph (`load_graph`),
//!   computes each module's export `Interface` and the `Scope` its imports
//!   bring into view, and parses each file with the fixities of the
//!   operators it imports.
//! - TM-2b links the loaded graph into one program (renaming top-level values
//!   with each module's mangle prefix) before type checking.
//!
//! Module paths are resolved by a `ModuleSource`: the importing file's
//! directory first, then the `PARLANG_PATH` entries, then the embedded
//! standard library (`STD_MODULES`).

mod graph;
mod interface;
mod link;
mod rename;
mod session;
mod source;

use std::fmt;

pub use graph::{load_graph, LoadedModule, ModuleGraph, MAX_IMPORT_DEPTH, ROOT_KEY};

pub use link::{link, Linked};

pub(crate) use link::{program_exprs, subexprs};

pub use session::{Pending, Session};

pub use interface::{
    export_interface, import_scope, own_interface, ClassEntry, Interface, Names, Origin,
    ResolvedImport, Scope, TypeEntry,
};

pub use source::{
    search_path_from, FsSource, MemorySource, ModuleSource, PRELUDE_KEY, PRELUDE_SOURCE,
    STD_MODULES,
};

pub use source::{read_source_file, MAX_MODULE_BYTES};

/// Error produced while loading modules or computing their interfaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModuleError {
    /// An import path did not resolve. Displays as
    /// `module "<path>" imported by <importer> was not found (searched: ...)`.
    NotFound {
        /// The path exactly as written in the import.
        path: String,
        /// Key of the importing module.
        importer: String,
    },
    /// A resolved module could not be read. Displays as
    /// `cannot read module <module>: <message>`.
    Read {
        /// Key of the module.
        module: String,
        /// The underlying error text.
        message: String,
    },
    /// A module failed to parse. Displays as `in module <module>: <message>`.
    Parse {
        /// Key of the module.
        module: String,
        /// The parser error text.
        message: String,
    },
    /// An import cycle; the keys are in import order and the first equals
    /// the last. Displays as `import cycle: a.par -> b.par -> a.par`.
    Cycle(Vec<String>),
    /// Loading `module` would put more than `limit` ([`MAX_IMPORT_DEPTH`])
    /// modules, the root included, on one import chain. Displays as
    /// `import chain deeper than <limit> modules at <module>`.
    ImportTooDeep {
        /// Key of the module whose load would pass the limit.
        module: String,
        /// The limit that was reached.
        limit: usize,
    },
    /// The same operator arrives unqualified from two different defining
    /// modules with different fixities. Displays as
    /// `conflicting fixities for operator <operator> imported into <module>`.
    FixityConflict {
        /// The operator name without parentheses.
        operator: String,
        /// Key of the importing module.
        module: String,
    },
    /// An import item list names something the imported module does not
    /// export. Displays as
    /// `<importer> imports <name> from <module>, which does not export it`.
    NotExported {
        /// The missing value, type, class, constructor or method.
        name: String,
        /// Key of the imported module.
        module: String,
        /// Key of the importing module.
        importer: String,
    },
    /// An export header names something that is not in scope. Displays as
    /// `module <module> exports <name>, which is not in scope`.
    UnknownExport {
        /// The missing name.
        name: String,
        /// Key of the exporting module.
        module: String,
    },
    /// A `module M` export without any import aliased `M`. Displays as
    /// `module <module> exports module <alias>, but no import is aliased <alias>`.
    UnknownAlias {
        /// The alias named by the export.
        alias: String,
        /// Key of the exporting module.
        module: String,
    },
    /// An export names entities defined in more than one module. Displays as
    /// `module <module> exports <name>, which names entities from more than one module`.
    AmbiguousExport {
        /// The ambiguous name.
        name: String,
        /// Key of the exporting module.
        module: String,
    },
    /// A reference to a name that is neither local, defined earlier in the
    /// module, imported nor built in. Displays as
    /// `<module> uses <name>, which is not in scope`.
    NotInScope {
        /// The unresolved name.
        name: String,
        /// Key of the module containing the reference.
        module: String,
    },
    /// A reference to a name imported from more than one defining module.
    /// Displays as `<module> uses <name>, which is ambiguous between imports`.
    AmbiguousName {
        /// The ambiguous name.
        name: String,
        /// Key of the module containing the reference.
        module: String,
    },
    /// A qualified reference `M.x` whose alias `M` names no import. Displays
    /// as `<module> uses qualifier <alias>, but no import is aliased <alias>`.
    UnknownQualifier {
        /// The alias before the dot.
        alias: String,
        /// Key of the module containing the reference.
        module: String,
    },
    /// A REPL input defines a type, constructor or class that an import
    /// provides. Displays as `<module> redefines <name>, which an import provides`.
    ImportedRedefinition {
        /// The redefined name.
        name: String,
        /// Key of the module (the REPL input) defining it.
        module: String,
    },
}

impl fmt::Display for ModuleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModuleError::NotFound { path, importer } => write!(
                f,
                "module \"{path}\" imported by {importer} was not found (searched: the importer's directory, PARLANG_PATH, the standard library)"
            ),
            ModuleError::Read { module, message } => {
                write!(f, "cannot read module {module}: {message}")
            }
            ModuleError::Parse { module, message } => write!(f, "in module {module}: {message}"),
            ModuleError::Cycle(keys) => write!(f, "import cycle: {}", keys.join(" -> ")),
            ModuleError::ImportTooDeep { module, limit } => {
                write!(f, "import chain deeper than {limit} modules at {module}")
            }
            ModuleError::FixityConflict { operator, module } => write!(
                f,
                "conflicting fixities for operator {operator} imported into {module}"
            ),
            ModuleError::NotExported {
                name,
                module,
                importer,
            } => write!(
                f,
                "{importer} imports {name} from {module}, which does not export it"
            ),
            ModuleError::UnknownExport { name, module } => {
                write!(f, "module {module} exports {name}, which is not in scope")
            }
            ModuleError::UnknownAlias { alias, module } => write!(
                f,
                "module {module} exports module {alias}, but no import is aliased {alias}"
            ),
            ModuleError::AmbiguousExport { name, module } => write!(
                f,
                "module {module} exports {name}, which names entities from more than one module"
            ),
            ModuleError::NotInScope { name, module } => {
                write!(f, "{module} uses {name}, which is not in scope")
            }
            ModuleError::AmbiguousName { name, module } => {
                write!(f, "{module} uses {name}, which is ambiguous between imports")
            }
            ModuleError::UnknownQualifier { alias, module } => write!(
                f,
                "{module} uses qualifier {alias}, but no import is aliased {alias}"
            ),
            ModuleError::ImportedRedefinition { name, module } => {
                write!(f, "{module} redefines {name}, which an import provides")
            }
        }
    }
}

impl std::error::Error for ModuleError {}

/// Splits a qualified reference `M.x` into the alias `M` and the name `x`;
/// `None` for an unqualified name. Linked names such as `#lib.f` start with
/// `#` and are never split.
fn split_qualifier(name: &str) -> Option<(&str, &str)> {
    let (alias, local) = name.split_once('.')?;
    (alias.starts_with(char::is_uppercase) && !local.is_empty()).then_some((alias, local))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycle_displays_the_import_path() {
        let err = ModuleError::Cycle(vec![
            "a.par".to_string(),
            "b.par".to_string(),
            "a.par".to_string(),
        ]);
        assert_eq!(err.to_string(), "import cycle: a.par -> b.par -> a.par");
    }

    #[test]
    fn import_too_deep_names_the_module_and_limit() {
        let err = ModuleError::ImportTooDeep {
            module: "m255.par".to_string(),
            limit: 256,
        };
        assert_eq!(
            err.to_string(),
            "import chain deeper than 256 modules at m255.par"
        );
    }

    #[test]
    fn not_found_names_the_importer_and_search_order() {
        let err = ModuleError::NotFound {
            path: "x.par".to_string(),
            importer: "<input>".to_string(),
        };
        assert_eq!(
            err.to_string(),
            "module \"x.par\" imported by <input> was not found (searched: the importer's directory, PARLANG_PATH, the standard library)"
        );
    }

    #[test]
    fn fixity_conflict_and_export_errors_display() {
        let conflict = ModuleError::FixityConflict {
            operator: "++".to_string(),
            module: "m.par".to_string(),
        };
        assert_eq!(
            conflict.to_string(),
            "conflicting fixities for operator ++ imported into m.par"
        );
        let unknown = ModuleError::UnknownAlias {
            alias: "L".to_string(),
            module: "m.par".to_string(),
        };
        assert_eq!(
            unknown.to_string(),
            "module m.par exports module L, but no import is aliased L"
        );
    }

    #[test]
    fn unknown_qualifier_displays_the_alias() {
        let err = ModuleError::UnknownQualifier {
            alias: "X".to_string(),
            module: "main.par".to_string(),
        };
        let expected = "main.par uses qualifier X, but no import is aliased X";
        assert_eq!(err.to_string(), expected);
    }

    #[test]
    fn read_parse_export_and_scope_errors_display() {
        let read = ModuleError::Read {
            module: "m.par".to_string(),
            message: "denied".to_string(),
        };
        assert_eq!(read.to_string(), "cannot read module m.par: denied");
        let parse = ModuleError::Parse {
            module: "m.par".to_string(),
            message: "bad".to_string(),
        };
        assert_eq!(parse.to_string(), "in module m.par: bad");
        let hidden = ModuleError::NotExported {
            name: "f".to_string(),
            module: "a.par".to_string(),
            importer: "m.par".to_string(),
        };
        assert_eq!(
            hidden.to_string(),
            "m.par imports f from a.par, which does not export it"
        );
        let unexported = ModuleError::UnknownExport {
            name: "g".to_string(),
            module: "m.par".to_string(),
        };
        assert_eq!(
            unexported.to_string(),
            "module m.par exports g, which is not in scope"
        );
        let twice = ModuleError::AmbiguousExport {
            name: "g".to_string(),
            module: "m.par".to_string(),
        };
        assert_eq!(
            twice.to_string(),
            "module m.par exports g, which names entities from more than one module"
        );
        let clash = ModuleError::AmbiguousName {
            name: "h".to_string(),
            module: "m.par".to_string(),
        };
        assert_eq!(
            clash.to_string(),
            "m.par uses h, which is ambiguous between imports"
        );
    }
}
