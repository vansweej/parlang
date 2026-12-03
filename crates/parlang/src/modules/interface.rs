//! Module interfaces and import scopes. Pure functions, no IO.
//!
//! An [`Interface`] is what a module offers to its importers; a [`Scope`] is
//! what a module can see through its imports. Every entity is identified by
//! its [`Origin`] (defining module plus source name), so the same entity
//! reached through two import paths is never ambiguous.

use std::collections::{BTreeMap, BTreeSet};

use crate::ast::{Decl, ExportItem, ImportDecl, ImportItem, ImportList, Members, Program};
use crate::fixity::Fixity;

use super::{split_qualifier, ModuleError};

/// Identity of a top-level entity: the module that defines it (an index into
/// the module graph) and its source name. Constructors and class methods use
/// the defining module of their type or class and their own name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Origin {
    /// Index of the defining module.
    pub module: usize,
    /// Source name in the defining module.
    pub name: String,
}

impl Origin {
    /// The origin of `name` defined in `module`.
    pub fn new(module: usize, name: &str) -> Self {
        Self {
            module,
            name: name.to_string(),
        }
    }
}

/// An exported type and the constructors exported with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeEntry {
    /// The type's defining module and name.
    pub origin: Origin,
    /// Visible constructors; empty for abstract types and aliases.
    pub constructors: Vec<String>,
}

/// An exported class and the methods exported with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassEntry {
    /// The class's defining module and name.
    pub origin: Origin,
    /// Visible methods (also present in [`Interface::values`]).
    pub methods: Vec<String>,
}

/// What a module offers, by exported name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Interface {
    /// Values, including exported class methods.
    pub values: BTreeMap<String, Origin>,
    /// Types and type aliases.
    pub types: BTreeMap<String, TypeEntry>,
    /// Classes.
    pub classes: BTreeMap<String, ClassEntry>,
    /// Fixities of exported operators.
    pub fixities: BTreeMap<String, Fixity>,
}

/// Names visible in one namespace (unqualified, or under one alias).
///
/// Constructors and methods are kept in sets, so members re-exported from a
/// scope come out in name order rather than declaration order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Names {
    /// Values; more than one origin means an ambiguous name.
    pub values: BTreeMap<String, BTreeSet<Origin>>,
    /// Constructors, with origin `(type's module, constructor name)`.
    pub constructors: BTreeMap<String, BTreeSet<Origin>>,
    /// Types with the constructors visible for each origin.
    pub types: BTreeMap<String, BTreeMap<Origin, BTreeSet<String>>>,
    /// Classes with the methods visible for each origin.
    pub classes: BTreeMap<String, BTreeMap<Origin, BTreeSet<String>>>,
    /// Fixities of visible operators.
    pub fixities: BTreeMap<String, Fixity>,
}

/// Everything a module sees through its imports.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scope {
    /// Names usable without a qualifier.
    pub unqualified: Names,
    /// Names usable as `M.name`, per alias.
    pub qualified: BTreeMap<String, Names>,
    /// Names usable without a qualifier only when neither the module itself
    /// nor any explicit import provides them: the implicitly imported prelude.
    pub fallback: Names,
}

/// One import paired with its resolved target.
#[derive(Debug, Clone, Copy)]
pub struct ResolvedImport<'a> {
    /// The import declaration.
    pub decl: &'a ImportDecl,
    /// Key of the imported module, for error messages.
    pub key: &'a str,
    /// Export interface of the imported module.
    pub interface: &'a Interface,
}

/// Everything module `module` defines at the top level: `let` values, class
/// methods (as values), data types with all constructors, aliases (types
/// without constructors), classes with their methods, and the declared
/// fixities of its own operators.
pub fn own_interface(module: usize, program: &Program) -> Interface {
    let mut interface = Interface::default();
    let mut declared = BTreeMap::new();
    for decl in &program.decls {
        match decl {
            Decl::Let { name, .. } => {
                interface
                    .values
                    .insert(name.clone(), Origin::new(module, name));
            }
            Decl::Data {
                name, constructors, ..
            } => {
                let entry = TypeEntry {
                    origin: Origin::new(module, name),
                    constructors: constructors.iter().map(|(ctor, _)| ctor.clone()).collect(),
                };
                interface.types.insert(name.clone(), entry);
            }
            Decl::TypeAlias { name, .. } => {
                let entry = TypeEntry {
                    origin: Origin::new(module, name),
                    constructors: Vec::new(),
                };
                interface.types.insert(name.clone(), entry);
            }
            Decl::Class { name, methods, .. } => {
                let methods: Vec<String> =
                    methods.iter().map(|(method, _)| method.clone()).collect();
                for method in &methods {
                    interface
                        .values
                        .insert(method.clone(), Origin::new(module, method));
                }
                let entry = ClassEntry {
                    origin: Origin::new(module, name),
                    methods,
                };
                interface.classes.insert(name.clone(), entry);
            }
            Decl::Fixity { assoc, prec, ops } => {
                for op in ops {
                    declared.insert(
                        op.clone(),
                        Fixity {
                            assoc: *assoc,
                            prec: *prec,
                        },
                    );
                }
            }
            Decl::Instance { .. } | Decl::Module { .. } | Decl::Import(_) => {}
        }
    }
    interface.fixities = declared
        .into_iter()
        .filter(|(op, _)| interface.values.contains_key(op))
        .collect();
    interface
}

/// The scope that `imports` bring into the module with key `importer`.
///
/// Unqualified imports add to [`Scope::unqualified`]; an alias adds to
/// [`Scope::qualified`] under that alias as well.
///
/// # Errors
///
/// Returns [`ModuleError::NotExported`] when an import or hiding list names
/// something the target does not export, and [`ModuleError::FixityConflict`]
/// when one operator arrives unqualified from two different origins with
/// different fixities.
pub fn import_scope(importer: &str, imports: &[ResolvedImport<'_>]) -> Result<Scope, ModuleError> {
    let mut scope = Scope::default();
    for import in imports {
        let selected = import.select(importer)?;
        if !import.decl.qualified {
            add_names(&mut scope.unqualified, &selected, Some(importer))?;
        }
        if let Some(alias) = &import.decl.alias {
            add_names(
                scope.qualified.entry(alias.clone()).or_default(),
                &selected,
                None,
            )?;
        }
    }
    Ok(scope)
}

/// The names an implicit import of `interface` brings in: everything it
/// exports, unqualified. They form [`Scope::fallback`], which only fills
/// names nothing else provides, so they never conflict with anything.
pub fn fallback_names(interface: &Interface) -> Names {
    let mut names = Names {
        fixities: interface.fixities.clone(),
        ..Names::default()
    };
    for (name, origin) in &interface.values {
        names
            .values
            .entry(name.clone())
            .or_default()
            .insert(origin.clone());
    }
    add_entities(&mut names, interface);
    names
}

/// The export interface of the module with key `key`: `own` when there is no
/// header, otherwise exactly the header's items. Header items resolve
/// against the module's own entities first, then against the unqualified
/// scope (re-exports keep their original [`Origin`]).
///
/// # Errors
///
/// Returns [`ModuleError::UnknownExport`] for an item (or listed member) that
/// is not in scope, [`ModuleError::UnknownAlias`] for `module M` and
/// [`ModuleError::UnknownQualifier`] for a qualified item `M.x` without an
/// import aliased `M`, and [`ModuleError::AmbiguousExport`] when a name
/// resolves to entities from more than one module.
pub fn export_interface(
    key: &str,
    program: &Program,
    own: &Interface,
    scope: &Scope,
) -> Result<Interface, ModuleError> {
    let header = program.decls.iter().find_map(|decl| match decl {
        Decl::Module { exports } => Some(exports),
        _ => None,
    });
    let Some(exports) = header else {
        return Ok(own.clone());
    };
    let mut exporter = Exporter {
        key,
        own,
        scope,
        out: Interface::default(),
    };
    for export in exports {
        match export {
            ExportItem::Item(ImportItem::Value(name)) => exporter.value(name)?,
            ExportItem::Item(ImportItem::Entity { name, members }) => {
                exporter.entity(name, members)?;
            }
            ExportItem::Module(alias) => exporter.alias(alias)?,
        }
    }
    Ok(exporter.out)
}

impl ResolvedImport<'_> {
    /// The error for an item list naming `name`, which the target lacks.
    fn not_exported(&self, name: &str, importer: &str) -> ModuleError {
        ModuleError::NotExported {
            name: name.to_string(),
            module: self.key.to_string(),
            importer: importer.to_string(),
        }
    }

    /// The part of the target's interface this import brings in.
    fn select(&self, importer: &str) -> Result<Interface, ModuleError> {
        match &self.decl.items {
            ImportList::All => Ok(self.interface.clone()),
            ImportList::Only(items) => {
                let mut out = Interface::default();
                for item in items {
                    self.pick(item, importer, &mut out)?;
                }
                Ok(out)
            }
            ImportList::Hiding(items) => {
                let mut out = self.interface.clone();
                for item in items {
                    self.hide(item, importer, &mut out)?;
                }
                Ok(out)
            }
        }
    }

    /// Copy the entity named by `item` from the target into `out`.
    fn pick(
        &self,
        item: &ImportItem,
        importer: &str,
        out: &mut Interface,
    ) -> Result<(), ModuleError> {
        let source = self.interface;
        match item {
            ImportItem::Value(name) => {
                let origin = source
                    .values
                    .get(name)
                    .ok_or_else(|| self.not_exported(name, importer))?;
                copy_value(&source.fixities, name, origin.clone(), out);
            }
            ImportItem::Entity { name, members } => {
                let ty = source.types.get(name);
                let class = source.classes.get(name);
                if ty.is_none() && class.is_none() {
                    return Err(self.not_exported(name, importer));
                }
                if let Some(entry) = ty {
                    let constructors = choose_members(&entry.constructors, members, true)
                        .map_err(|missing| self.not_exported(&missing, importer))?;
                    let origin = entry.origin.clone();
                    out.types.insert(
                        name.clone(),
                        TypeEntry {
                            origin,
                            constructors,
                        },
                    );
                }
                if let Some(entry) = class {
                    let methods = choose_members(&entry.methods, members, false)
                        .map_err(|missing| self.not_exported(&missing, importer))?;
                    for method in &methods {
                        let origin = Origin::new(entry.origin.module, method);
                        copy_value(&source.fixities, method, origin, out);
                    }
                    let origin = entry.origin.clone();
                    out.classes
                        .insert(name.clone(), ClassEntry { origin, methods });
                }
            }
        }
        Ok(())
    }

    /// Remove what `item` names from `out`. A value is removed (a hidden
    /// class method also leaves its class's method list). `T` / `T(..)`
    /// hide the type with all its constructors and `C` / `C(..)` the class
    /// with all its methods (`T()` parses as a bare `T`); a member list
    /// `T(A)` / `C(m)` hides only the listed constructors or methods and
    /// keeps the type or class visible.
    fn hide(
        &self,
        item: &ImportItem,
        importer: &str,
        out: &mut Interface,
    ) -> Result<(), ModuleError> {
        let source = self.interface;
        match item {
            ImportItem::Value(name) => {
                if !source.values.contains_key(name) {
                    return Err(self.not_exported(name, importer));
                }
                remove_value(out, name);
            }
            ImportItem::Entity { name, members } => {
                let ty = source.types.get(name);
                let class = source.classes.get(name);
                if ty.is_none() && class.is_none() {
                    return Err(self.not_exported(name, importer));
                }
                let Members::Listed(listed) = members else {
                    out.types.remove(name);
                    if let Some(entry) = out.classes.remove(name) {
                        for method in &entry.methods {
                            remove_value(out, method);
                        }
                    }
                    return Ok(());
                };
                for member in listed {
                    let is_ctor = ty.is_some_and(|entry| entry.constructors.contains(member));
                    let is_method = class.is_some_and(|entry| entry.methods.contains(member));
                    if !is_ctor && !is_method {
                        return Err(self.not_exported(member, importer));
                    }
                    if is_method {
                        remove_value(out, member);
                    }
                }
                if let Some(entry) = out.types.get_mut(name) {
                    entry.constructors.retain(|ctor| !listed.contains(ctor));
                }
            }
        }
        Ok(())
    }
}

/// Add value `name` with `origin` to `out`, with its fixity if it has one.
fn copy_value(
    fixities: &BTreeMap<String, Fixity>,
    name: &str,
    origin: Origin,
    out: &mut Interface,
) {
    if let Some(fixity) = fixities.get(name) {
        out.fixities.insert(name.to_string(), *fixity);
    }
    out.values.insert(name.to_string(), origin);
}

/// Remove value `name` (and its fixity) from `out`, including from the
/// method list of any class that declares it.
fn remove_value(out: &mut Interface, name: &str) {
    out.values.remove(name);
    out.fixities.remove(name);
    for entry in out.classes.values_mut() {
        entry.methods.retain(|method| method != name);
    }
}

/// The members selected by `members` out of `available`. For a type
/// (`is_type`), a bare name selects none; for a class it selects all.
/// Returns the first listed name that is not available as the error.
fn choose_members(
    available: &[String],
    members: &Members,
    is_type: bool,
) -> Result<Vec<String>, String> {
    match members {
        Members::NameOnly if is_type => Ok(Vec::new()),
        Members::NameOnly | Members::All => Ok(available.to_vec()),
        Members::Listed(names) => names
            .iter()
            .map(|name| {
                if available.contains(name) {
                    Ok(name.clone())
                } else {
                    Err(name.clone())
                }
            })
            .collect(),
    }
}

/// Merge `selected` into `names`. When a name arrives from a second origin,
/// the two effective fixities (an operator without a declaration is
/// `infixl 9`) must agree: a mismatch is an error when `conflicts` names the
/// importing module (unqualified scope); qualified scopes keep the first.
fn add_names(
    names: &mut Names,
    selected: &Interface,
    conflicts: Option<&str>,
) -> Result<(), ModuleError> {
    for (name, origin) in &selected.values {
        let incoming = selected.fixities.get(name).copied();
        let origins = names.values.entry(name.clone()).or_default();
        let seen_before = !origins.is_empty();
        let fresh = origins.insert(origin.clone());
        if fresh && seen_before {
            let current = names.fixities.get(name).copied().unwrap_or(Fixity::DEFAULT);
            if current != incoming.unwrap_or(Fixity::DEFAULT) {
                if let Some(module) = conflicts {
                    return Err(ModuleError::FixityConflict {
                        operator: name.clone(),
                        module: module.to_string(),
                    });
                }
                continue;
            }
        }
        if let Some(fixity) = incoming {
            names.fixities.entry(name.clone()).or_insert(fixity);
        }
    }
    add_entities(names, selected);
    Ok(())
}

/// Merge the types, constructors and classes of `selected` into `names`.
fn add_entities(names: &mut Names, selected: &Interface) {
    for (name, entry) in &selected.types {
        names
            .types
            .entry(name.clone())
            .or_default()
            .entry(entry.origin.clone())
            .or_default()
            .extend(entry.constructors.iter().cloned());
        for ctor in &entry.constructors {
            names
                .constructors
                .entry(ctor.clone())
                .or_default()
                .insert(Origin::new(entry.origin.module, ctor));
        }
    }
    for (name, entry) in &selected.classes {
        names
            .classes
            .entry(name.clone())
            .or_default()
            .entry(entry.origin.clone())
            .or_default()
            .extend(entry.methods.iter().cloned());
    }
}

/// [`ModuleError::UnknownExport`] for `name` in module `key`.
fn unknown_export(key: &str, name: &str) -> ModuleError {
    ModuleError::UnknownExport {
        name: name.to_string(),
        module: key.to_string(),
    }
}

/// [`ModuleError::AmbiguousExport`] for `name` in module `key`.
fn ambiguous_export(key: &str, name: &str) -> ModuleError {
    ModuleError::AmbiguousExport {
        name: name.to_string(),
        module: key.to_string(),
    }
}

/// The single origin in `origins`.
fn unique_origin(
    key: &str,
    name: &str,
    origins: Option<&BTreeSet<Origin>>,
) -> Result<Origin, ModuleError> {
    let mut iter = origins.into_iter().flatten();
    match (iter.next(), iter.next()) {
        (Some(origin), None) => Ok(origin.clone()),
        (None, _) => Err(unknown_export(key, name)),
        (Some(_), Some(_)) => Err(ambiguous_export(key, name)),
    }
}

/// The single `(origin, members)` entry in `entries`, or `None` when absent.
fn unique_entry(
    key: &str,
    name: &str,
    entries: Option<&BTreeMap<Origin, BTreeSet<String>>>,
) -> Result<Option<(Origin, Vec<String>)>, ModuleError> {
    let mut iter = entries.into_iter().flatten();
    match (iter.next(), iter.next()) {
        (Some((origin, members)), None) => {
            Ok(Some((origin.clone(), members.iter().cloned().collect())))
        }
        (None, _) => Ok(None),
        (Some(_), Some(_)) => Err(ambiguous_export(key, name)),
    }
}

/// For a qualified export name `M.x`: the names imported under alias `M`
/// and the unqualified name `x`; `None` for an unqualified name.
fn qualified_names<'s, 'n>(
    key: &str,
    scope: &'s Scope,
    name: &'n str,
) -> Result<Option<(&'s Names, &'n str)>, ModuleError> {
    let Some((alias, local)) = split_qualifier(name) else {
        return Ok(None);
    };
    match scope.qualified.get(alias) {
        Some(names) => Ok(Some((names, local))),
        None => Err(ModuleError::UnknownQualifier {
            alias: alias.to_string(),
            module: key.to_string(),
        }),
    }
}

/// Append the items of `extra` missing from `into`.
fn merge(into: &mut Vec<String>, extra: Vec<String>) {
    for item in extra {
        if !into.contains(&item) {
            into.push(item);
        }
    }
}

/// Accumulates an export interface from header items.
struct Exporter<'a> {
    /// Key of the exporting module.
    key: &'a str,
    /// The module's own entities.
    own: &'a Interface,
    /// The module's import scope.
    scope: &'a Scope,
    /// The interface built so far.
    out: Interface,
}

impl Exporter<'_> {
    /// Fixity of the value `name` with `origin`: the module's own
    /// declaration for its own entity, otherwise the imported fixity.
    fn fixity(&self, name: &str, origin: &Origin) -> Option<Fixity> {
        if self.own.values.get(name) == Some(origin) {
            self.own.fixities.get(name).copied()
        } else {
            self.scope.unqualified.fixities.get(name).copied()
        }
    }

    /// Export value `name` with `origin`.
    fn put_value(
        &mut self,
        name: &str,
        origin: Origin,
        fixity: Option<Fixity>,
    ) -> Result<(), ModuleError> {
        if self
            .out
            .values
            .get(name)
            .is_some_and(|existing| *existing != origin)
        {
            return Err(ambiguous_export(self.key, name));
        }
        if let Some(fixity) = fixity {
            self.out.fixities.insert(name.to_string(), fixity);
        }
        self.out.values.insert(name.to_string(), origin);
        Ok(())
    }

    /// Export type `name` with `constructors`, merging repeated items.
    fn put_type(
        &mut self,
        name: &str,
        origin: Origin,
        constructors: Vec<String>,
    ) -> Result<(), ModuleError> {
        let key = self.key;
        match self.out.types.get_mut(name) {
            Some(entry) if entry.origin != origin => Err(ambiguous_export(key, name)),
            Some(entry) => {
                merge(&mut entry.constructors, constructors);
                Ok(())
            }
            None => {
                self.out.types.insert(
                    name.to_string(),
                    TypeEntry {
                        origin,
                        constructors,
                    },
                );
                Ok(())
            }
        }
    }

    /// Export class `name` with `methods`, merging repeated items.
    fn put_class(
        &mut self,
        name: &str,
        origin: Origin,
        methods: Vec<String>,
    ) -> Result<(), ModuleError> {
        let key = self.key;
        match self.out.classes.get_mut(name) {
            Some(entry) if entry.origin != origin => Err(ambiguous_export(key, name)),
            Some(entry) => {
                merge(&mut entry.methods, methods);
                Ok(())
            }
            None => {
                self.out
                    .classes
                    .insert(name.to_string(), ClassEntry { origin, methods });
                Ok(())
            }
        }
    }

    /// Export the value `name` (a `let` or a class method).
    fn value(&mut self, name: &str) -> Result<(), ModuleError> {
        if let Some((names, local)) = qualified_names(self.key, self.scope, name)? {
            let origin = unique_origin(self.key, name, names.values.get(local))?;
            return self.put_value(local, origin, names.fixities.get(local).copied());
        }
        let origin = match self.own.values.get(name) {
            Some(origin) => origin.clone(),
            None => unique_origin(self.key, name, self.scope.unqualified.values.get(name))?,
        };
        let fixity = self.fixity(name, &origin);
        self.put_value(name, origin, fixity)
    }

    /// Export the type and/or class `name` with the selected `members`; a
    /// qualified `M.T` is exported as `T`.
    fn entity(&mut self, name: &str, members: &Members) -> Result<(), ModuleError> {
        let key = self.key;
        let scope = self.scope;
        let (local, ty, class, imported) =
            if let Some((names, local)) = qualified_names(key, scope, name)? {
                (
                    local,
                    unique_entry(key, name, names.types.get(local))?,
                    unique_entry(key, name, names.classes.get(local))?,
                    Some(names),
                )
            } else {
                let ty = match self.own.types.get(name) {
                    Some(entry) => Some((entry.origin.clone(), entry.constructors.clone())),
                    None => unique_entry(key, name, scope.unqualified.types.get(name))?,
                };
                let class = match self.own.classes.get(name) {
                    Some(entry) => Some((entry.origin.clone(), entry.methods.clone())),
                    None => unique_entry(key, name, scope.unqualified.classes.get(name))?,
                };
                (name, ty, class, None)
            };
        if ty.is_none() && class.is_none() {
            return Err(unknown_export(key, name));
        }
        if let Some((origin, available)) = ty {
            let chosen = choose_members(&available, members, true)
                .map_err(|missing| unknown_export(key, &missing))?;
            self.put_type(local, origin, chosen)?;
        }
        if let Some((origin, available)) = class {
            let chosen = choose_members(&available, members, false)
                .map_err(|missing| unknown_export(key, &missing))?;
            for method in &chosen {
                let method_origin = Origin::new(origin.module, method);
                let fixity = match imported {
                    Some(names) => names.fixities.get(method).copied(),
                    None => self.fixity(method, &method_origin),
                };
                self.put_value(method, method_origin, fixity)?;
            }
            self.put_class(local, origin, chosen)?;
        }
        Ok(())
    }

    /// Export every entity imported under `alias`.
    fn alias(&mut self, alias: &str) -> Result<(), ModuleError> {
        let key = self.key;
        let scope = self.scope;
        let names = scope
            .qualified
            .get(alias)
            .ok_or_else(|| ModuleError::UnknownAlias {
                alias: alias.to_string(),
                module: key.to_string(),
            })?;
        for (name, origins) in &names.values {
            let origin = unique_origin(key, name, Some(origins))?;
            self.put_value(name, origin, names.fixities.get(name).copied())?;
        }
        for (name, entries) in &names.types {
            if let Some((origin, ctors)) = unique_entry(key, name, Some(entries))? {
                self.put_type(name, origin, ctors)?;
            }
        }
        for (name, entries) in &names.classes {
            if let Some((origin, methods)) = unique_entry(key, name, Some(entries))? {
                self.put_class(name, origin, methods)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixity::Assoc;
    use crate::parser::parse_program;

    const LIB: &str = "infixr 5 ++;\n\
                       let (++) = fun a -> fun b -> a;\n\
                       let f = fun x -> x;\n\
                       data T = A | B;\n\
                       type Alias = Int;\n\
                       class C a where { m : a -> a; (<+>) : a -> a -> a };\n\
                       0";

    const OTHER_OPS: &str = "infixl 6 ++;\nlet (++) = fun a -> fun b -> b;\n0";

    fn program(src: &str) -> Program {
        parse_program(src).unwrap()
    }

    fn keys<V>(map: &BTreeMap<String, V>) -> Vec<&str> {
        map.keys().map(String::as_str).collect()
    }

    fn right5() -> Fixity {
        Fixity {
            assoc: Assoc::Right,
            prec: 5,
        }
    }

    fn lib() -> Interface {
        own_interface(0, &program(LIB))
    }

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

    fn scope_with(src: &str, targets: &[(&str, &Interface)]) -> Result<Scope, ModuleError> {
        let decls = imports_of(&program(src));
        let resolved: Vec<ResolvedImport<'_>> = decls
            .iter()
            .zip(targets)
            .map(|(decl, &(key, interface))| ResolvedImport {
                decl,
                key,
                interface,
            })
            .collect();
        import_scope("m.par", &resolved)
    }

    fn export_own(src: &str) -> Result<Interface, ModuleError> {
        let parsed = program(src);
        let own = own_interface(1, &parsed);
        export_interface("m.par", &parsed, &own, &Scope::default())
    }

    fn export_importing(src: &str, target: &Interface) -> Result<Interface, ModuleError> {
        let parsed = program(src);
        let scope = scope_with(src, &[("lib.par", target)]).unwrap();
        let own = own_interface(1, &parsed);
        export_interface("m.par", &parsed, &own, &scope)
    }

    #[test]
    fn own_interface_collects_every_top_level_entity() {
        let iface = own_interface(3, &program(LIB));
        assert_eq!(keys(&iface.values), ["++", "<+>", "f", "m"]);
        assert_eq!(iface.values["m"], Origin::new(3, "m"));
        assert_eq!(iface.types["T"].constructors, ["A", "B"]);
        assert!(iface.types["Alias"].constructors.is_empty());
        assert_eq!(iface.classes["C"].methods, ["m", "<+>"]);
        assert_eq!(keys(&iface.fixities), ["++"]);
        assert_eq!(iface.fixities["++"], right5());
    }

    #[test]
    fn export_without_header_is_the_own_interface() {
        assert_eq!(export_own(LIB).unwrap(), own_interface(1, &program(LIB)));
    }

    #[test]
    fn export_header_selects_items() {
        let iface = export_own(&format!("module (f, T, C(m), (++));\n{LIB}")).unwrap();
        assert_eq!(keys(&iface.values), ["++", "f", "m"]);
        assert!(iface.types["T"].constructors.is_empty());
        assert!(!iface.types.contains_key("Alias"));
        assert_eq!(iface.classes["C"].methods, ["m"]);
        assert_eq!(keys(&iface.fixities), ["++"]);
    }

    #[test]
    fn export_header_constructor_lists() {
        let all = export_own(&format!("module (T(..));\n{LIB}")).unwrap();
        assert_eq!(all.types["T"].constructors, ["A", "B"]);
        let listed = export_own(&format!("module (T(B));\n{LIB}")).unwrap();
        assert_eq!(listed.types["T"].constructors, ["B"]);
        let class = export_own(&format!("module (C);\n{LIB}")).unwrap();
        assert_eq!(keys(&class.values), ["<+>", "m"]);
    }

    #[test]
    fn export_header_rejects_unknown_names() {
        let unknown = |name: &str| ModuleError::UnknownExport {
            name: name.to_string(),
            module: "m.par".to_string(),
        };
        assert_eq!(
            export_own(&format!("module (g);\n{LIB}")),
            Err(unknown("g"))
        );
        assert_eq!(
            export_own(&format!("module (T(Z));\n{LIB}")),
            Err(unknown("Z"))
        );
        assert_eq!(
            export_own(&format!("module (module M);\n{LIB}")),
            Err(ModuleError::UnknownAlias {
                alias: "M".to_string(),
                module: "m.par".to_string(),
            })
        );
    }

    #[test]
    fn reexport_keeps_the_original_origin() {
        let target = lib();
        let iface =
            export_importing("module (f, T(..), (++));\nimport \"lib.par\";\n1", &target).unwrap();
        assert_eq!(iface.values["f"], Origin::new(0, "f"));
        assert_eq!(iface.types["T"].origin, Origin::new(0, "T"));
        assert_eq!(iface.fixities["++"], right5());
    }

    #[test]
    fn module_alias_reexports_the_aliased_import() {
        let target = lib();
        let iface = export_importing(
            "module (module L);\nimport \"lib.par\" as L (f, T(A));\n1",
            &target,
        )
        .unwrap();
        assert_eq!(keys(&iface.values), ["f"]);
        assert_eq!(iface.types["T"].constructors, ["A"]);
    }

    #[test]
    fn import_all_brings_everything_unqualified() {
        let target = lib();
        let scope = scope_with("import \"lib.par\";\n1", &[("lib.par", &target)]).unwrap();
        assert_eq!(keys(&scope.unqualified.values), ["++", "<+>", "f", "m"]);
        assert_eq!(keys(&scope.unqualified.constructors), ["A", "B"]);
        assert_eq!(scope.unqualified.fixities["++"], right5());
        assert!(scope.qualified.is_empty());
    }

    #[test]
    fn import_only_and_hiding_select_names() {
        let target = lib();
        let only = scope_with(
            "import \"lib.par\" (f, T, C(m));\n1",
            &[("lib.par", &target)],
        )
        .unwrap();
        assert_eq!(keys(&only.unqualified.values), ["f", "m"]);
        assert!(only.unqualified.constructors.is_empty());
        assert_eq!(keys(&only.unqualified.classes), ["C"]);
        let hiding = scope_with(
            "import \"lib.par\" hiding (f, T, C);\n1",
            &[("lib.par", &target)],
        )
        .unwrap();
        assert_eq!(keys(&hiding.unqualified.values), ["++"]);
        assert_eq!(keys(&hiding.unqualified.types), ["Alias"]);
        assert!(hiding.unqualified.constructors.is_empty());
        assert!(hiding.unqualified.classes.is_empty());
    }

    #[test]
    fn qualified_and_aliased_imports() {
        let target = lib();
        let qualified = scope_with(
            "import qualified \"lib.par\" as L;\n1",
            &[("lib.par", &target)],
        )
        .unwrap();
        assert!(qualified.unqualified.values.is_empty());
        assert!(qualified.unqualified.fixities.is_empty());
        assert_eq!(
            keys(&qualified.qualified["L"].values),
            ["++", "<+>", "f", "m"]
        );
        let aliased =
            scope_with("import \"lib.par\" as L (f);\n1", &[("lib.par", &target)]).unwrap();
        assert_eq!(keys(&aliased.unqualified.values), ["f"]);
        assert_eq!(keys(&aliased.qualified["L"].values), ["f"]);
    }

    #[test]
    fn import_of_unexported_name_is_an_error() {
        let target = lib();
        let expected = |name: &str| -> Result<Scope, ModuleError> {
            Err(ModuleError::NotExported {
                name: name.to_string(),
                module: "lib.par".to_string(),
                importer: "m.par".to_string(),
            })
        };
        assert_eq!(
            scope_with("import \"lib.par\" (g);\n1", &[("lib.par", &target)]),
            expected("g")
        );
        assert_eq!(
            scope_with("import \"lib.par\" hiding (g);\n1", &[("lib.par", &target)]),
            expected("g")
        );
        assert_eq!(
            scope_with("import \"lib.par\" (T(Z));\n1", &[("lib.par", &target)]),
            expected("Z")
        );
    }

    #[test]
    fn different_fixities_from_different_origins_conflict() {
        let target = lib();
        let other = own_interface(1, &program(OTHER_OPS));
        let result = scope_with(
            "import \"lib.par\";\nimport \"other.par\";\n1",
            &[("lib.par", &target), ("other.par", &other)],
        );
        assert_eq!(
            result,
            Err(ModuleError::FixityConflict {
                operator: "++".to_string(),
                module: "m.par".to_string(),
            })
        );
    }

    #[test]
    fn same_origin_through_two_paths_is_not_a_conflict() {
        let target = lib();
        let reexported = target.clone();
        let scope = scope_with(
            "import \"lib.par\";\nimport \"again.par\";\n1",
            &[("lib.par", &target), ("again.par", &reexported)],
        )
        .unwrap();
        assert_eq!(scope.unqualified.values["++"].len(), 1);
    }

    #[test]
    fn undeclared_and_declared_fixities_conflict() {
        let target = lib();
        let other = own_interface(1, &program("let (++) = fun a -> fun b -> b;\n0"));
        let result = scope_with(
            "import \"lib.par\";\nimport \"other.par\";\n1",
            &[("lib.par", &target), ("other.par", &other)],
        );
        assert_eq!(
            result,
            Err(ModuleError::FixityConflict {
                operator: "++".to_string(),
                module: "m.par".to_string(),
            })
        );
    }

    #[test]
    fn hiding_member_lists_hide_only_the_listed_members() {
        let target = lib();
        let scope = scope_with(
            "import \"lib.par\" hiding (T(A), C(m));\n1",
            &[("lib.par", &target)],
        )
        .unwrap();
        assert_eq!(keys(&scope.unqualified.constructors), ["B"]);
        assert_eq!(keys(&scope.unqualified.types), ["Alias", "T"]);
        assert_eq!(keys(&scope.unqualified.values), ["++", "<+>", "f"]);
        let methods: Vec<&String> = scope.unqualified.classes["C"][&Origin::new(0, "C")]
            .iter()
            .collect();
        assert_eq!(methods, ["<+>"]);
    }

    #[test]
    fn hiding_a_method_value_updates_its_class() {
        let target = lib();
        let scope =
            scope_with("import \"lib.par\" hiding (m);\n1", &[("lib.par", &target)]).unwrap();
        assert_eq!(keys(&scope.unqualified.values), ["++", "<+>", "f"]);
        let methods: Vec<&String> = scope.unqualified.classes["C"][&Origin::new(0, "C")]
            .iter()
            .collect();
        assert_eq!(methods, ["<+>"]);
    }

    #[test]
    fn own_operator_export_does_not_take_the_imported_fixity() {
        let target = lib();
        let src = "module ((++));\nimport \"lib.par\";\nlet (++) = fun a -> fun b -> b;\n1";
        let iface = export_importing(src, &target).unwrap();
        assert_eq!(iface.values["++"], Origin::new(1, "++"));
        assert!(!iface.fixities.contains_key("++"));
    }

    #[test]
    fn qualified_export_items_are_resolved_through_their_alias() {
        let target = lib();
        let src = "module (L.f, L.T(..), (L.++));\nimport qualified \"lib.par\" as L;\n1";
        let iface = export_importing(src, &target).unwrap();
        assert_eq!(keys(&iface.values), ["++", "f"]);
        assert_eq!(iface.types["T"].constructors, ["A", "B"]);
        assert_eq!(iface.fixities["++"], right5());
        let unknown = ModuleError::UnknownQualifier {
            alias: "X".to_string(),
            module: "m.par".to_string(),
        };
        let src = "module (X.f);\nimport qualified \"lib.par\" as L;\n1";
        assert_eq!(export_importing(src, &target), Err(unknown));
    }
}
