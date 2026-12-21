/// DOT format generator for `ParLang` AST visualization
///
/// This module provides functionality to convert `ParLang` Abstract Syntax Trees
/// into Graphviz DOT format for visualization. The generated DOT files can be
/// rendered using tools like `dot` or `graphviz`.
///
/// # Example
///
/// ```
/// use parlang::{dot::ast_to_dot, parse_expr};
/// use std::fs;
///
/// let source = "let x = 42 in x + 1";
/// let expr = parse_expr(source).unwrap();
/// let dot_output = ast_to_dot(&expr);
/// fs::write("ast.dot", dot_output).unwrap();
/// ```
use crate::ast::{BinOp, Decl, Expr, Literal, Pattern, Program, TypeAnnotation};
use crate::typed_ast::{TypedDecl, TypedExpr, TypedExprKind, TypedMatchArm, TypedProgram};
use std::fmt::Write;
use std::io;

/// Counter for generating unique node IDs in the DOT graph
///
/// This helper struct ensures each AST node gets a unique identifier
/// when converting to DOT format. Node IDs are sequential strings
/// in the format "node0", "node1", "node2", etc.
struct NodeIdGenerator {
    counter: usize,
}

impl NodeIdGenerator {
    /// Create a new generator starting from node0
    fn new() -> Self {
        NodeIdGenerator { counter: 0 }
    }

    /// Generate the next unique node ID
    ///
    /// Returns a string like "node0", "node1", etc. and increments
    /// the internal counter for the next call.
    fn next(&mut self) -> String {
        let id = format!("node{}", self.counter);
        self.counter += 1;
        id
    }
}

/// Convert an expression to DOT format
///
/// # Arguments
///
/// * `expr` - The expression to convert to DOT format
///
/// # Returns
///
/// A String containing the DOT representation of the AST
pub fn ast_to_dot(expr: &Expr) -> String {
    let mut output = String::new();
    output.push_str("digraph AST {\n");
    output.push_str("  node [shape=box, style=rounded];\n");
    output.push_str("  edge [fontsize=10];\n\n");

    let mut gen = NodeIdGenerator::new();
    expr_to_dot(expr, &mut output, &mut gen);

    output.push_str("}\n");
    output
}

/// Convert a program to DOT format.
///
/// # Arguments
///
/// * `program` - The program to convert to DOT format
///
/// # Returns
///
/// A String containing the DOT representation of the program.
pub fn program_to_dot(program: &Program) -> String {
    let mut output = String::new();
    output.push_str("digraph AST {\n");
    output.push_str("  node [shape=box, style=rounded];\n");
    output.push_str("  edge [fontsize=10];\n\n");

    let mut gen = NodeIdGenerator::new();
    let program_id = gen.next();
    let _ = writeln!(output, "  {program_id} [label=\"Program\"];");
    for (index, decl) in program.decls.iter().enumerate() {
        match decl {
            Decl::Let {
                name,
                ty_ann,
                value,
                ..
            } => {
                let decl_id = gen.next();
                let label = if let Some(ty) = ty_ann {
                    format!("Let\\n{} : {}", escape_label(name), ty)
                } else {
                    format!("Let\\n{}", escape_label(name))
                };
                let _ = writeln!(output, "  {decl_id} [label=\"{label}\"];");
                let value_id = expr_to_dot(value, &mut output, &mut gen);
                let _ = writeln!(
                    output,
                    "  {program_id} -> {decl_id} [label=\"decl {index}\"];"
                );
                let _ = writeln!(output, "  {decl_id} -> {value_id} [label=\"value\"];");
            }
            Decl::Data {
                name,
                type_params,
                constructors,
                ..
            } => {
                let decl_id = gen.next();
                let params = type_params.join(" ");
                let label = format!("Data\\n{}\\n{}", escape_label(name), escape_label(&params));
                let _ = writeln!(output, "  {decl_id} [label=\"{label}\"];");
                for (ctor_name, _ctor_types) in constructors {
                    let ctor_id = gen.next();
                    let _ = writeln!(
                        output,
                        "  {} [label=\"Constructor\\n{}\"];",
                        ctor_id,
                        escape_label(ctor_name)
                    );
                    let _ = writeln!(output, "  {decl_id} -> {ctor_id} [label=\"ctor\"];");
                }
                let _ = writeln!(
                    output,
                    "  {program_id} -> {decl_id} [label=\"decl {index}\"];"
                );
            }
            Decl::TypeAlias { name, ty_expr, .. } => {
                let decl_id = gen.next();
                let _ = writeln!(
                    output,
                    "  {} [label=\"TypeAlias\\n{}\"];",
                    decl_id,
                    escape_label(name)
                );
                let type_id = type_expr_to_dot(ty_expr, &mut output, &mut gen);
                let _ = writeln!(
                    output,
                    "  {program_id} -> {decl_id} [label=\"decl {index}\"];"
                );
                let _ = writeln!(output, "  {decl_id} -> {type_id} [label=\"type\"];");
            }
            Decl::Class { .. }
            | Decl::Instance { .. }
            | Decl::Fixity { .. }
            | Decl::Module { .. }
            | Decl::Import(_) => {
                dot_class_like_decl(decl, &program_id, index, &mut output, &mut gen);
            }
        }
    }
    if let Some(body) = &program.body {
        let body_id = expr_to_dot(body, &mut output, &mut gen);
        let _ = writeln!(output, "  {program_id} -> {body_id} [label=\"body\"];");
    }

    output.push_str("}\n");
    output
}

/// Write the DOT nodes of a `class`, `instance`, fixity, `module` header or
/// `import` declaration and link it to the program node; other declaration
/// kinds are handled by `program_to_dot`.
fn dot_class_like_decl(
    decl: &Decl,
    program_id: &str,
    index: usize,
    output: &mut String,
    gen: &mut NodeIdGenerator,
) {
    let decl_id = match decl {
        Decl::Class {
            name,
            param,
            methods,
            ..
        } => dot_class(name, param, methods, output, gen),
        Decl::Instance {
            class,
            head,
            methods,
            ..
        } => dot_instance(class, head, methods, output, gen),
        Decl::Fixity { assoc, prec, ops } => {
            let text = crate::ast::fixity_decl_text(*assoc, *prec, ops);
            let fixity_id = gen.next();
            let label = escape_label(&text);
            let _ = writeln!(output, "  {fixity_id} [label=\"Fixity\\n{label}\"];");
            fixity_id
        }
        Decl::Module { exports } => {
            let text = crate::ast::module_decl_text(exports);
            let module_id = gen.next();
            let label = escape_label(&text);
            let _ = writeln!(output, "  {module_id} [label=\"Module\\n{label}\"];");
            module_id
        }
        Decl::Import(import) => {
            let text = crate::ast::import_decl_text(import);
            let import_id = gen.next();
            let label = escape_label(&text);
            let _ = writeln!(output, "  {import_id} [label=\"Import\\n{label}\"];");
            import_id
        }
        Decl::Let { .. } | Decl::Data { .. } | Decl::TypeAlias { .. } => return,
    };
    let _ = writeln!(
        output,
        "  {program_id} -> {decl_id} [label=\"decl {index}\"];"
    );
}

/// Write the DOT nodes of a `class` declaration (one child per method
/// signature) and return the declaration node id.
fn dot_class(
    name: &str,
    param: &str,
    methods: &[(String, TypeAnnotation)],
    output: &mut String,
    gen: &mut NodeIdGenerator,
) -> String {
    let decl_id = gen.next();
    let label = format!("Class\\n{} {}", escape_label(name), escape_label(param));
    let _ = writeln!(output, "  {decl_id} [label=\"{label}\"];");
    for (method, ty) in methods {
        let method_id = gen.next();
        let method_label = escape_label(&format!("{method} : {ty}"));
        let _ = writeln!(output, "  {method_id} [label=\"Method\\n{method_label}\"];");
        let _ = writeln!(output, "  {decl_id} -> {method_id} [label=\"method\"];");
    }
    decl_id
}

/// Write the DOT nodes of an `instance` declaration (one child per method,
/// each linked to its value expression) and return the declaration node id.
/// An applied head is parenthesised to match the `Program` Display output.
fn dot_instance(
    class: &str,
    head: &TypeAnnotation,
    methods: &[(String, Expr)],
    output: &mut String,
    gen: &mut NodeIdGenerator,
) -> String {
    let decl_id = gen.next();
    let head_text = match head {
        TypeAnnotation::App(..) | TypeAnnotation::VarApp(..) => format!("({head})"),
        _ => head.to_string(),
    };
    let label = escape_label(&format!("{class} {head_text}"));
    let _ = writeln!(output, "  {decl_id} [label=\"Instance\\n{label}\"];");
    for (method, value) in methods {
        let method_id = gen.next();
        let method_label = escape_label(method);
        let _ = writeln!(output, "  {method_id} [label=\"Method\\n{method_label}\"];");
        let _ = writeln!(output, "  {decl_id} -> {method_id} [label=\"method\"];");
        let value_id = expr_to_dot(value, output, gen);
        let _ = writeln!(output, "  {method_id} -> {value_id} [label=\"value\"];");
    }
    decl_id
}

/// Write DOT representation of an expression to a file
///
/// # Arguments
///
/// * `expr` - The expression to convert
/// * `path` - The file path to write to
///
/// # Returns
///
/// # Errors
///
/// Result indicating success or IO error when writing to file fails
pub fn write_ast_to_dot_file(expr: &Expr, path: &str) -> io::Result<()> {
    let dot_content = ast_to_dot(expr);
    std::fs::write(path, dot_content)
}

/// Emit DOT for a `Match` node and its arms (extracted from `expr_to_dot`
/// to keep its line count down).
fn dot_match(
    node_id: &str,
    scrutinee: &Expr,
    arms: &[(Pattern, Expr)],
    output: &mut String,
    gen: &mut NodeIdGenerator,
) {
    let _ = writeln!(output, "  {node_id} [label=\"Match\"];");
    let scrutinee_id = expr_to_dot(scrutinee, output, gen);
    let _ = writeln!(
        output,
        "  {node_id} -> {scrutinee_id} [label=\"scrutinee\"];"
    );

    for (i, (pattern, result)) in arms.iter().enumerate() {
        let arm_id = gen.next();
        let _ = writeln!(output, "  {arm_id} [label=\"Arm {i}\"];");
        let pattern_id = pattern_to_dot(pattern, output, gen);
        let result_id = expr_to_dot(result, output, gen);
        let _ = writeln!(output, "  {node_id} -> {arm_id} [label=\"arm {i}\"];");
        let _ = writeln!(output, "  {arm_id} -> {pattern_id} [label=\"pattern\"];");
        let _ = writeln!(output, "  {arm_id} -> {result_id} [label=\"result\"];");
    }
}

/// Emit DOT for a `Record` literal node (extracted from `expr_to_dot` to
/// keep its line count down).
fn dot_record(
    node_id: &str,
    fields: &[(String, Expr)],
    output: &mut String,
    gen: &mut NodeIdGenerator,
) {
    let _ = writeln!(output, "  {node_id} [label=\"Record\"];");
    for (i, (name, expr)) in fields.iter().enumerate() {
        let field_id = gen.next();
        let _ = writeln!(
            output,
            "  {} [label=\"Field\\n{}\"];",
            field_id,
            escape_label(name)
        );
        let expr_id = expr_to_dot(expr, output, gen);
        let _ = writeln!(output, "  {node_id} -> {field_id} [label=\"field {i}\"];");
        let _ = writeln!(output, "  {field_id} -> {expr_id} [label=\"value\"];");
    }
}

/// Emit DOT for a `TypeDef` (sum-type declaration) node (extracted from
/// `expr_to_dot` to keep its line count down).
fn dot_type_def(
    node_id: &str,
    name: &str,
    type_params: &[String],
    constructors: &[(String, Vec<crate::ast::TypeAnnotation>)],
    body: &Expr,
    output: &mut String,
    gen: &mut NodeIdGenerator,
) {
    let params_str = type_params.join(" ");
    let _ = writeln!(
        output,
        "  {} [label=\"TypeDef\\n{}\\n{}\"];",
        node_id,
        escape_label(name),
        escape_label(&params_str)
    );

    // Add constructor nodes
    for (ctor_name, _ctor_types) in constructors {
        let ctor_id = gen.next();
        let _ = writeln!(
            output,
            "  {} [label=\"Constructor\\n{}\"];",
            ctor_id,
            escape_label(ctor_name)
        );
        let _ = writeln!(output, "  {node_id} -> {ctor_id} [label=\"ctor\"];");
    }

    let body_id = expr_to_dot(body, output, gen);
    let _ = writeln!(output, "  {node_id} -> {body_id} [label=\"body\"];");
}

/// Emit DOT for a `Let` node (extracted from `expr_to_dot` to keep its line
/// count down).
fn dot_let(
    node_id: &str,
    name: &str,
    ty_ann: Option<&crate::ast::TypeAnnotation>,
    value: &Expr,
    body: &Expr,
    output: &mut String,
    gen: &mut NodeIdGenerator,
) {
    let label = if let Some(ty) = ty_ann {
        format!("Let\\n{} : {}", escape_label(name), ty)
    } else {
        format!("Let\\n{}", escape_label(name))
    };
    let _ = writeln!(output, "  {node_id} [label=\"{label}\"];");
    let value_id = expr_to_dot(value, output, gen);
    let body_id = expr_to_dot(body, output, gen);
    let _ = writeln!(output, "  {node_id} -> {value_id} [label=\"value\"];");
    let _ = writeln!(output, "  {node_id} -> {body_id} [label=\"body\"];");
}

/// Emit DOT for a `Fun` node (extracted from `expr_to_dot` to keep its line
/// count down).
fn dot_fun(
    node_id: &str,
    param: &str,
    ty_ann: Option<&crate::ast::TypeAnnotation>,
    body: &Expr,
    output: &mut String,
    gen: &mut NodeIdGenerator,
) {
    let label = if let Some(ty) = ty_ann {
        format!("Fun\\n{} : {}", escape_label(param), ty)
    } else {
        format!("Fun\\n{}", escape_label(param))
    };
    let _ = writeln!(output, "  {node_id} [label=\"{label}\"];");
    let body_id = expr_to_dot(body, output, gen);
    let _ = writeln!(output, "  {node_id} -> {body_id} [label=\"body\"];");
}

/// Emit DOT for a `Rec` node (extracted from `expr_to_dot` to keep its line
/// count down).
fn dot_rec(node_id: &str, name: &str, body: &Expr, output: &mut String, gen: &mut NodeIdGenerator) {
    let _ = writeln!(
        output,
        "  {} [label=\"Rec\\n{}\"];",
        node_id,
        escape_label(name)
    );
    let body_id = expr_to_dot(body, output, gen);
    let _ = writeln!(output, "  {node_id} -> {body_id} [label=\"body\"];");
}

/// Emit DOT for a `TypeAlias` node (extracted from `expr_to_dot` to keep its
/// line count down).
fn dot_type_alias(
    node_id: &str,
    name: &str,
    ty_expr: &crate::ast::TypeExpr,
    body: &Expr,
    output: &mut String,
    gen: &mut NodeIdGenerator,
) {
    let _ = writeln!(
        output,
        "  {} [label=\"TypeAlias\\n{}\"];",
        node_id,
        escape_label(name)
    );
    let type_id = type_expr_to_dot(ty_expr, output, gen);
    let body_id = expr_to_dot(body, output, gen);
    let _ = writeln!(output, "  {node_id} -> {type_id} [label=\"type\"];");
    let _ = writeln!(output, "  {node_id} -> {body_id} [label=\"body\"];");
}

/// Emit DOT for a `FieldAccess` node (extracted from `expr_to_dot` to keep
/// its line count down).
fn dot_field_access(
    node_id: &str,
    record: &Expr,
    field: &str,
    output: &mut String,
    gen: &mut NodeIdGenerator,
) {
    let _ = writeln!(
        output,
        "  {} [label=\"FieldAccess\\n{}\"];",
        node_id,
        escape_label(field)
    );
    let record_id = expr_to_dot(record, output, gen);
    let _ = writeln!(output, "  {node_id} -> {record_id} [label=\"record\"];");
}

/// Emit DOT for a `Constructor` application node (extracted from
/// `expr_to_dot` to keep its line count down).
fn dot_constructor(
    node_id: &str,
    name: &str,
    args: &[Expr],
    output: &mut String,
    gen: &mut NodeIdGenerator,
) {
    let _ = writeln!(
        output,
        "  {} [label=\"Constructor\\n{}\"];",
        node_id,
        escape_label(name)
    );
    for (i, arg) in args.iter().enumerate() {
        let arg_id = expr_to_dot(arg, output, gen);
        let _ = writeln!(output, "  {node_id} -> {arg_id} [label=\"arg{i}\"];");
    }
}

/// Emit DOT for a char literal (extracted from `expr_to_dot` to keep its
/// line count down).
fn dot_char_literal(node_id: &str, c: char, output: &mut String) {
    let label = match c {
        '\n' => "\\\\n".to_string(),
        '\t' => "\\\\t".to_string(),
        '\r' => "\\\\r".to_string(),
        '\\' => "\\\\\\\\".to_string(),
        '\'' => "\\\\'".to_string(),
        _ => c.to_string(),
    };
    let _ = writeln!(output, "  {node_id} [label=\"Char\\n'{label}'\"];");
}

/// Emit DOT for a `Tuple` literal node (extracted from `expr_to_dot` to keep
/// its line count down).
fn dot_tuple(node_id: &str, elements: &[Expr], output: &mut String, gen: &mut NodeIdGenerator) {
    let _ = writeln!(output, "  {node_id} [label=\"Tuple\"];");
    for (i, elem) in elements.iter().enumerate() {
        let elem_id = expr_to_dot(elem, output, gen);
        let _ = writeln!(output, "  {node_id} -> {elem_id} [label=\"elem {i}\"];");
    }
}

/// Emit DOT for an `App` (function application) node (extracted from
/// `expr_to_dot` to keep its line count down).
fn dot_app(node_id: &str, func: &Expr, arg: &Expr, output: &mut String, gen: &mut NodeIdGenerator) {
    let _ = writeln!(output, "  {node_id} [label=\"App\"];");
    let func_id = expr_to_dot(func, output, gen);
    let arg_id = expr_to_dot(arg, output, gen);
    let _ = writeln!(output, "  {node_id} -> {func_id} [label=\"func\"];");
    let _ = writeln!(output, "  {node_id} -> {arg_id} [label=\"arg\"];");
}

fn expr_to_dot(expr: &Expr, output: &mut String, gen: &mut NodeIdGenerator) -> String {
    let node_id = gen.next();

    match expr {
        Expr::Int(n) => {
            let _ = writeln!(output, "  {node_id} [label=\"Int\\n{n}\"];");
        }
        Expr::Bool(b) => {
            let _ = writeln!(output, "  {node_id} [label=\"Bool\\n{b}\"];");
        }
        Expr::Char(c) => dot_char_literal(&node_id, *c, output),
        Expr::Float(fl) => {
            let _ = writeln!(output, "  {node_id} [label=\"Float\\n{fl}\"];");
        }
        Expr::Var(name) => {
            let _ = writeln!(
                output,
                "  {} [label=\"Var\\n{}\"];",
                node_id,
                escape_label(name)
            );
        }
        Expr::BinOp(op, left, right) => {
            let _ = writeln!(
                output,
                "  {} [label=\"BinOp\\n{}\"];",
                node_id,
                binop_label(*op)
            );
            let left_id = expr_to_dot(left, output, gen);
            let right_id = expr_to_dot(right, output, gen);
            let _ = writeln!(output, "  {node_id} -> {left_id} [label=\"left\"];");
            let _ = writeln!(output, "  {node_id} -> {right_id} [label=\"right\"];");
        }
        Expr::Neg(inner) => {
            let _ = writeln!(output, "  {node_id} [label=\"Neg\"];");
            let inner_id = expr_to_dot(inner, output, gen);
            let _ = writeln!(output, "  {node_id} -> {inner_id} [label=\"operand\"];");
        }
        Expr::If(cond, then_branch, else_branch) => {
            let _ = writeln!(output, "  {node_id} [label=\"If\"];");
            let cond_id = expr_to_dot(cond, output, gen);
            let then_id = expr_to_dot(then_branch, output, gen);
            let else_id = expr_to_dot(else_branch, output, gen);
            let _ = writeln!(output, "  {node_id} -> {cond_id} [label=\"cond\"];");
            let _ = writeln!(output, "  {node_id} -> {then_id} [label=\"then\"];");
            let _ = writeln!(output, "  {node_id} -> {else_id} [label=\"else\"];");
        }
        Expr::Let(name, ty_ann, value, body) => {
            dot_let(&node_id, name, ty_ann.as_ref(), value, body, output, gen);
        }
        Expr::Fun(param, ty_ann, body) => {
            dot_fun(&node_id, param, ty_ann.as_ref(), body, output, gen);
        }
        Expr::App(func, arg) => dot_app(&node_id, func, arg, output, gen),
        Expr::Rec(name, body) => dot_rec(&node_id, name, body, output, gen),
        Expr::Match(scrutinee, arms) => dot_match(&node_id, scrutinee, arms, output, gen),
        Expr::Tuple(elements) => dot_tuple(&node_id, elements, output, gen),
        Expr::TupleProj(tuple, index) => {
            let _ = writeln!(output, "  {node_id} [label=\"TupleProj\\n{index}\"];");
            let tuple_id = expr_to_dot(tuple, output, gen);
            let _ = writeln!(output, "  {node_id} -> {tuple_id} [label=\"tuple\"];");
        }
        Expr::TypeAlias(name, ty_expr, body) => {
            dot_type_alias(&node_id, name, ty_expr, body, output, gen);
        }
        Expr::Record(fields) => dot_record(&node_id, fields, output, gen),
        Expr::FieldAccess(record, field) => dot_field_access(&node_id, record, field, output, gen),
        Expr::TypeDef {
            name,
            type_params,
            constructors,
            body,
        } => dot_type_def(&node_id, name, type_params, constructors, body, output, gen),
        Expr::Constructor(name, args) => dot_constructor(&node_id, name, args, output, gen),
    }

    node_id
}

fn type_expr_to_dot(
    ty_expr: &crate::ast::TypeExpr,
    output: &mut String,
    gen: &mut NodeIdGenerator,
) -> String {
    let node_id = gen.next();

    match ty_expr {
        crate::ast::TypeExpr::Int => {
            let _ = writeln!(output, "  {node_id} [label=\"Type\\nInt\"];");
        }
        crate::ast::TypeExpr::Bool => {
            let _ = writeln!(output, "  {node_id} [label=\"Type\\nBool\"];");
        }
        crate::ast::TypeExpr::Fun(arg, ret) => {
            let _ = writeln!(output, "  {node_id} [label=\"Type\\nFun\"];");
            let arg_id = type_expr_to_dot(arg, output, gen);
            let ret_id = type_expr_to_dot(ret, output, gen);
            let _ = writeln!(output, "  {node_id} -> {arg_id} [label=\"arg\"];");
            let _ = writeln!(output, "  {node_id} -> {ret_id} [label=\"ret\"];");
        }
        crate::ast::TypeExpr::Alias(name) => {
            let _ = writeln!(
                output,
                "  {} [label=\"TypeAlias\\n{}\"];",
                node_id,
                escape_label(name)
            );
        }
    }

    node_id
}

fn pattern_to_dot(pattern: &Pattern, output: &mut String, gen: &mut NodeIdGenerator) -> String {
    let node_id = gen.next();

    match pattern {
        Pattern::Literal(lit) => {
            let label = match lit {
                Literal::Int(n) => format!("Literal\\nInt {n}"),
                Literal::Bool(b) => format!("Literal\\nBool {b}"),
                Literal::Char(c) => {
                    let char_label = match c {
                        '\n' => "\\\\n".to_string(),
                        '\t' => "\\\\t".to_string(),
                        '\r' => "\\\\r".to_string(),
                        '\\' => "\\\\\\\\".to_string(),
                        '\'' => "\\\\'".to_string(),
                        _ => c.to_string(),
                    };
                    format!("Literal\\nChar '{char_label}'")
                }
            };
            let _ = writeln!(output, "  {node_id} [label=\"{label}\"];");
        }
        Pattern::Var(name) => {
            let _ = writeln!(
                output,
                "  {} [label=\"Var\\n{}\"];",
                node_id,
                escape_label(name)
            );
        }
        Pattern::Wildcard => {
            let _ = writeln!(output, "  {node_id} [label=\"Wildcard\\n_\"];");
        }
        Pattern::Tuple(patterns) => {
            let _ = writeln!(output, "  {node_id} [label=\"TuplePattern\"];");
            for (i, pat) in patterns.iter().enumerate() {
                let pat_id = pattern_to_dot(pat, output, gen);
                let _ = writeln!(output, "  {node_id} -> {pat_id} [label=\"elem {i}\"];");
            }
        }
        Pattern::Record(fields) => {
            let _ = writeln!(output, "  {node_id} [label=\"RecordPattern\"];");
            for (i, (name, pat)) in fields.iter().enumerate() {
                let field_id = gen.next();
                let _ = writeln!(
                    output,
                    "  {} [label=\"Field\\n{}\"];",
                    field_id,
                    escape_label(name)
                );
                let pat_id = pattern_to_dot(pat, output, gen);
                let _ = writeln!(output, "  {node_id} -> {field_id} [label=\"field {i}\"];");
                let _ = writeln!(output, "  {field_id} -> {pat_id} [label=\"pattern\"];");
            }
        }
        Pattern::Constructor(name, patterns) => {
            let _ = writeln!(
                output,
                "  {} [label=\"ConstructorPattern\\n{}\"];",
                node_id,
                escape_label(name)
            );
            for (i, pat) in patterns.iter().enumerate() {
                let pat_id = pattern_to_dot(pat, output, gen);
                let _ = writeln!(output, "  {node_id} -> {pat_id} [label=\"arg {i}\"];");
            }
        }
    }

    node_id
}

fn binop_label(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Eq => "==",
        BinOp::Neq => "!=",
        BinOp::Lt => "<",
        BinOp::Le => "<=",
        BinOp::Gt => ">",
        BinOp::Ge => ">=",
    }
}

fn escape_label(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// Build a typed node label: the untyped label text with a trailing
/// `\n: <ty>` line, escaped once through `escape_label`.
fn typed_node_label(expr: &TypedExpr) -> String {
    let base = match &expr.kind {
        TypedExprKind::Int(n) => format!("Int\n{n}"),
        TypedExprKind::Bool(b) => format!("Bool\n{b}"),
        TypedExprKind::Char(c) => format!("Char\n{}", Literal::Char(*c)),
        TypedExprKind::Float(fl) => format!("Float\n{fl}"),
        TypedExprKind::Var(name, _) => format!("Var\n{name}"),
        TypedExprKind::BinOp(op, _, _) => format!("BinOp\n{}", binop_label(*op)),
        TypedExprKind::Neg(_) => "Neg".to_string(),
        TypedExprKind::If(_, _, _) => "If".to_string(),
        TypedExprKind::Let(name, ..) => format!("Let\n{name}"),
        TypedExprKind::Fun(name, _, _) => format!("Fun\n{name}"),
        TypedExprKind::App(_, _) => "App".to_string(),
        TypedExprKind::Rec(name, _) => format!("Rec\n{name}"),
        TypedExprKind::Match(_, _) => "Match".to_string(),
        TypedExprKind::Tuple(_) => "Tuple".to_string(),
        TypedExprKind::TupleProj(_, i) => format!("TupleProj\n{i}"),
        TypedExprKind::TypeAlias(name, _, _) => format!("TypeAlias\n{name}"),
        TypedExprKind::Record(_) => "Record".to_string(),
        TypedExprKind::FieldAccess(_, field) => format!("FieldAccess\n{field}"),
        TypedExprKind::TypeDef {
            name, type_params, ..
        } => format!("TypeDef\n{name}\n{}", type_params.join(" ")),
        TypedExprKind::Constructor(name, _) => format!("Constructor\n{name}"),
    };
    let full = format!("{base}\n: {}", expr.ty);
    escape_label(&full)
}

fn typed_record_edges(
    parent: &str,
    fields: &[(String, TypedExpr)],
    output: &mut String,
    gen: &mut NodeIdGenerator,
) {
    for (i, (name, value)) in fields.iter().enumerate() {
        let field_id = gen.next();
        let _ = writeln!(
            output,
            "  {} [label=\"Field\\n{}\"];",
            field_id,
            escape_label(name)
        );
        let value_id = typed_expr_to_dot(value, output, gen);
        let _ = writeln!(output, "  {parent} -> {field_id} [label=\"field {i}\"];");
        let _ = writeln!(output, "  {field_id} -> {value_id} [label=\"value\"];");
    }
}

fn typed_type_def_edges(
    parent: &str,
    constructors: &[(String, Vec<crate::ast::TypeAnnotation>)],
    body: &TypedExpr,
    output: &mut String,
    gen: &mut NodeIdGenerator,
) {
    for (ctor_name, _ctor_types) in constructors {
        let ctor_id = gen.next();
        let _ = writeln!(
            output,
            "  {} [label=\"Constructor\\n{}\"];",
            ctor_id,
            escape_label(ctor_name)
        );
        let _ = writeln!(output, "  {parent} -> {ctor_id} [label=\"ctor\"];");
    }
    let body_id = typed_expr_to_dot(body, output, gen);
    let _ = writeln!(output, "  {parent} -> {body_id} [label=\"body\"];");
}

fn typed_edge(parent: &str, expr: &TypedExpr, output: &mut String, gen: &mut NodeIdGenerator) {
    match &expr.kind {
        TypedExprKind::BinOp(_, l, r) => {
            let l_id = typed_expr_to_dot(l, output, gen);
            let r_id = typed_expr_to_dot(r, output, gen);
            let _ = writeln!(output, "  {parent} -> {l_id} [label=\"left\"];");
            let _ = writeln!(output, "  {parent} -> {r_id} [label=\"right\"];");
        }
        TypedExprKind::Neg(inner) => {
            let inner_id = typed_expr_to_dot(inner, output, gen);
            let _ = writeln!(output, "  {parent} -> {inner_id} [label=\"operand\"];");
        }
        TypedExprKind::If(c, t, e) => {
            let c_id = typed_expr_to_dot(c, output, gen);
            let t_id = typed_expr_to_dot(t, output, gen);
            let e_id = typed_expr_to_dot(e, output, gen);
            let _ = writeln!(output, "  {parent} -> {c_id} [label=\"cond\"];");
            let _ = writeln!(output, "  {parent} -> {t_id} [label=\"then\"];");
            let _ = writeln!(output, "  {parent} -> {e_id} [label=\"else\"];");
        }
        TypedExprKind::Let(_, _, _, v, b) => {
            let v_id = typed_expr_to_dot(v, output, gen);
            let b_id = typed_expr_to_dot(b, output, gen);
            let _ = writeln!(output, "  {parent} -> {v_id} [label=\"value\"];");
            let _ = writeln!(output, "  {parent} -> {b_id} [label=\"body\"];");
        }
        TypedExprKind::Fun(_, _, b) | TypedExprKind::Rec(_, b) => {
            let b_id = typed_expr_to_dot(b, output, gen);
            let _ = writeln!(output, "  {parent} -> {b_id} [label=\"body\"];");
        }
        TypedExprKind::TypeAlias(_, ty_expr, b) => {
            let type_id = type_expr_to_dot(ty_expr, output, gen);
            let b_id = typed_expr_to_dot(b, output, gen);
            let _ = writeln!(output, "  {parent} -> {type_id} [label=\"type\"];");
            let _ = writeln!(output, "  {parent} -> {b_id} [label=\"body\"];");
        }
        TypedExprKind::TypeDef {
            constructors, body, ..
        } => typed_type_def_edges(parent, constructors, body, output, gen),
        TypedExprKind::App(f, a) => {
            let f_id = typed_expr_to_dot(f, output, gen);
            let a_id = typed_expr_to_dot(a, output, gen);
            let _ = writeln!(output, "  {parent} -> {f_id} [label=\"func\"];");
            let _ = writeln!(output, "  {parent} -> {a_id} [label=\"arg\"];");
        }
        TypedExprKind::Match(s, arms) => {
            let s_id = typed_expr_to_dot(s, output, gen);
            let _ = writeln!(output, "  {parent} -> {s_id} [label=\"scrutinee\"];");
            for (i, arm) in arms.iter().enumerate() {
                typed_arm_to_dot(parent, i, arm, output, gen);
            }
        }
        TypedExprKind::Tuple(elems) => {
            for (i, elem) in elems.iter().enumerate() {
                let e_id = typed_expr_to_dot(elem, output, gen);
                let _ = writeln!(output, "  {parent} -> {e_id} [label=\"elem {i}\"];");
            }
        }
        TypedExprKind::TupleProj(t, _) => {
            let t_id = typed_expr_to_dot(t, output, gen);
            let _ = writeln!(output, "  {parent} -> {t_id} [label=\"tuple\"];");
        }
        TypedExprKind::Record(fields) => typed_record_edges(parent, fields, output, gen),
        TypedExprKind::FieldAccess(r, _) => {
            let r_id = typed_expr_to_dot(r, output, gen);
            let _ = writeln!(output, "  {parent} -> {r_id} [label=\"record\"];");
        }
        TypedExprKind::Constructor(_, args) => {
            for (i, arg) in args.iter().enumerate() {
                let a_id = typed_expr_to_dot(arg, output, gen);
                let _ = writeln!(output, "  {parent} -> {a_id} [label=\"arg{i}\"];");
            }
        }
        TypedExprKind::Int(_)
        | TypedExprKind::Bool(_)
        | TypedExprKind::Char(_)
        | TypedExprKind::Float(_)
        | TypedExprKind::Var(..) => {}
    }
}

fn typed_arm_to_dot(
    parent: &str,
    index: usize,
    arm: &TypedMatchArm,
    output: &mut String,
    gen: &mut NodeIdGenerator,
) {
    let arm_id = gen.next();
    let _ = writeln!(output, "  {arm_id} [label=\"Arm {index}\"];");
    let pattern_id = pattern_to_dot(&arm.pattern.to_pattern(), output, gen);
    let result_id = typed_expr_to_dot(&arm.body, output, gen);
    let _ = writeln!(output, "  {parent} -> {arm_id} [label=\"arm {index}\"];");
    let _ = writeln!(output, "  {arm_id} -> {pattern_id} [label=\"pattern\"];");
    let _ = writeln!(output, "  {arm_id} -> {result_id} [label=\"result\"];");
}

fn typed_expr_to_dot(expr: &TypedExpr, output: &mut String, gen: &mut NodeIdGenerator) -> String {
    let node_id = gen.next();
    let label = typed_node_label(expr);
    let _ = writeln!(output, "  {node_id} [label=\"{label}\"];");
    typed_edge(&node_id, expr, output, gen);
    node_id
}

fn typed_decl_to_dot(
    program_id: &str,
    index: usize,
    decl: &TypedDecl,
    output: &mut String,
    gen: &mut NodeIdGenerator,
) {
    match decl {
        TypedDecl::Let {
            name,
            scheme,
            value,
            ..
        } => {
            let decl_id = gen.next();
            let label = escape_label(&format!("Let\n{name}\n: {scheme}"));
            let _ = writeln!(output, "  {decl_id} [label=\"{label}\"];");
            let value_id = typed_expr_to_dot(value, output, gen);
            let _ = writeln!(
                output,
                "  {program_id} -> {decl_id} [label=\"decl {index}\"];"
            );
            let _ = writeln!(output, "  {decl_id} -> {value_id} [label=\"value\"];");
        }
        TypedDecl::Data {
            name,
            type_params,
            constructors,
            ..
        } => {
            let decl_id = gen.next();
            let params = type_params.join(" ");
            let label = format!("Data\\n{}\\n{}", escape_label(name), escape_label(&params));
            let _ = writeln!(output, "  {decl_id} [label=\"{label}\"];");
            for (ctor_name, _ctor_types) in constructors {
                let ctor_id = gen.next();
                let _ = writeln!(
                    output,
                    "  {} [label=\"Constructor\\n{}\"];",
                    ctor_id,
                    escape_label(ctor_name)
                );
                let _ = writeln!(output, "  {decl_id} -> {ctor_id} [label=\"ctor\"];");
            }
            let _ = writeln!(
                output,
                "  {program_id} -> {decl_id} [label=\"decl {index}\"];"
            );
        }
        TypedDecl::TypeAlias { name, ty_expr, .. } => {
            let decl_id = gen.next();
            let _ = writeln!(
                output,
                "  {} [label=\"TypeAlias\\n{}\"];",
                decl_id,
                escape_label(name)
            );
            let type_id = type_expr_to_dot(ty_expr, output, gen);
            let _ = writeln!(
                output,
                "  {program_id} -> {decl_id} [label=\"decl {index}\"];"
            );
            let _ = writeln!(output, "  {decl_id} -> {type_id} [label=\"type\"];");
        }
        TypedDecl::Class {
            name,
            param,
            methods,
            ..
        } => {
            let head = format!("{name} {param}");
            typed_class_to_dot(program_id, index, &head, methods, output, gen);
        }
        TypedDecl::Instance {
            class,
            head,
            methods,
            ..
        } => {
            let title = crate::types::Constraint {
                class: class.clone(),
                args: vec![head.clone()],
            }
            .to_string();
            typed_instance_to_dot(program_id, index, &title, methods, output, gen);
        }
    }
}

/// Emit a typed `instance` declaration node labelled `Instance` plus
/// `title`, with one typed expression child per method body, linked from
/// `program_id` as `decl <index>`.
fn typed_instance_to_dot(
    program_id: &str,
    index: usize,
    title: &str,
    methods: &[(String, TypedExpr)],
    output: &mut String,
    gen: &mut NodeIdGenerator,
) {
    let decl_id = gen.next();
    let label = escape_label(&format!("Instance\n{title}"));
    let _ = writeln!(output, "  {decl_id} [label=\"{label}\"];");
    for (method, body) in methods {
        let body_id = typed_expr_to_dot(body, output, gen);
        let _ = writeln!(
            output,
            "  {decl_id} -> {body_id} [label=\"method {method}\"];"
        );
    }
    let _ = writeln!(
        output,
        "  {program_id} -> {decl_id} [label=\"decl {index}\"];"
    );
}

/// Emit a typed `class` declaration node labelled `Class` plus `head`, with
/// one `Method` child per method scheme, linked from `program_id` as
/// `decl <index>`.
fn typed_class_to_dot(
    program_id: &str,
    index: usize,
    head: &str,
    methods: &[(String, crate::types::TypeScheme)],
    output: &mut String,
    gen: &mut NodeIdGenerator,
) {
    let decl_id = gen.next();
    let label = escape_label(&format!("Class\n{head}"));
    let _ = writeln!(output, "  {decl_id} [label=\"{label}\"];");
    for (method, scheme) in methods {
        let method_id = gen.next();
        let method_label = escape_label(&format!("Method\n{method} : {scheme}"));
        let _ = writeln!(output, "  {method_id} [label=\"{method_label}\"];");
        let _ = writeln!(output, "  {decl_id} -> {method_id} [label=\"method\"];");
    }
    let _ = writeln!(
        output,
        "  {program_id} -> {decl_id} [label=\"decl {index}\"];"
    );
}

/// Convert a [`TypedProgram`] to Graphviz DOT.
///
/// Mirrors [`program_to_dot`] node-for-node, but every expression label gains
/// a `: <type>` line and `Let` declarations show their generalized
/// `TypeScheme`. The header is `digraph TypedAST`.
#[must_use]
pub fn typed_program_to_dot(program: &TypedProgram) -> String {
    let mut output = String::new();
    output.push_str("digraph TypedAST {\n");
    output.push_str("  node [shape=box, style=rounded];\n");
    output.push_str("  edge [fontsize=10];\n\n");

    let mut gen = NodeIdGenerator::new();
    let program_id = gen.next();
    let root_label = escape_label(&format!("Program\n: {}", program.ty));
    let _ = writeln!(output, "  {program_id} [label=\"{root_label}\"];");
    for (index, decl) in program.decls.iter().enumerate() {
        typed_decl_to_dot(&program_id, index, decl, &mut output, &mut gen);
    }
    if let Some(body) = &program.body {
        let body_id = typed_expr_to_dot(body, &mut output, &mut gen);
        let _ = writeln!(output, "  {program_id} -> {body_id} [label=\"body\"];");
    }

    output.push_str("}\n");
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::*;

    #[test]
    fn program_to_dot_renders_fixity_decl() {
        let program = Program {
            decls: vec![Decl::Fixity {
                assoc: crate::fixity::Assoc::Left,
                prec: 6,
                ops: vec!["<+>".to_string()],
            }],
            body: None,
            ..Program::default()
        };
        let dot = program_to_dot(&program);
        assert!(dot.contains("Fixity\\ninfixl 6 <+>"), "{dot}");
        assert!(dot.contains("[label=\"decl 0\"]"), "{dot}");
    }

    #[test]
    fn program_to_dot_renders_module_and_import_decls() {
        let program = Program {
            decls: vec![
                Decl::Module {
                    exports: vec![ExportItem::Item(ImportItem::Value("f".to_string()))],
                },
                Decl::Import(ImportDecl {
                    path: "a.par".to_string(),
                    qualified: false,
                    alias: None,
                    items: ImportList::All,
                }),
            ],
            body: None,
            ..Program::default()
        };
        let dot = program_to_dot(&program);
        assert!(dot.contains("Module\\nmodule (f)"), "{dot}");
        assert!(dot.contains("Import\\nimport \\\"a.par\\\""), "{dot}");
        assert!(dot.contains("[label=\"decl 1\"]"), "{dot}");
    }

    #[test]
    fn typed_dot_identity_header_and_labels() {
        let program = crate::parse_program("(fun x -> x) 100").expect("parse");
        let typed = crate::typecheck_program_typed(&program).expect("typecheck");
        let dot = typed_program_to_dot(&typed);
        assert!(dot.starts_with("digraph TypedAST {\n"));
        assert!(dot.contains("node0 [label=\"Program\\n: Int\"];"));
        assert!(dot.contains("Fun\\nx\\n: Int -> Int"));
        assert!(dot.contains("Int\\n100\\n: Int"));
        assert!(dot.contains("node0 -> node1 [label=\"body\"];"));
        assert!(dot.ends_with("}\n"));
    }

    #[test]
    fn typed_dot_let_decl_shows_scheme() {
        let program = crate::parse_program("let id = fun x -> x;\nid 1").expect("parse");
        let typed = crate::typecheck_program_typed(&program).expect("typecheck");
        let dot = typed_program_to_dot(&typed);
        assert!(dot.contains("[label=\"Let\\nid\\n: forall t"));
        assert!(dot.contains("node0 -> node1 [label=\"decl 0\"];"));
    }

    #[test]
    fn program_to_dot_renders_alias_data_and_instance_decls() {
        let int = TypeAnnotation::Concrete("Int".to_string());
        let var_a = TypeAnnotation::Var("a".to_string());
        let program = Program {
            decls: vec![
                Decl::Let {
                    name: "x".to_string(),
                    ty_ann: Some(int.clone()),
                    value: Expr::Int(1),
                    doc: None,
                },
                Decl::Data {
                    name: "Opt".to_string(),
                    type_params: vec!["a".to_string()],
                    constructors: vec![
                        ("Nothing".to_string(), vec![]),
                        ("Yes".to_string(), vec![var_a]),
                    ],
                    deriving: vec![],
                    doc: None,
                },
                Decl::TypeAlias {
                    name: "N".to_string(),
                    ty_expr: TypeExpr::Alias("M".to_string()),
                    doc: None,
                },
                Decl::Instance {
                    class: "Show".to_string(),
                    context: vec![],
                    head: int,
                    methods: vec![],
                    doc: None,
                },
            ],
            body: None,
            ..Program::default()
        };
        let dot = program_to_dot(&program);
        assert!(dot.contains("Let\\nx : Int"), "{dot}");
        assert!(dot.contains("Data\\nOpt\\na"), "{dot}");
        assert!(dot.contains("Constructor\\nYes"), "{dot}");
        assert!(dot.contains("TypeAlias\\nN"), "{dot}");
        assert!(dot.contains("TypeAlias\\nM"), "{dot}");
        assert!(dot.contains("Instance\\nShow Int"), "{dot}");
        assert!(dot.contains("[label=\"decl 3\"]"), "{dot}");
    }

    #[test]
    fn ast_to_dot_renders_rare_exprs_and_char_escapes() {
        let escapes = "\n\t\r\\'".chars();
        let arms: Vec<(Pattern, Expr)> = escapes
            .clone()
            .map(|c| (Pattern::Literal(Literal::Char(c)), Expr::Int(0)))
            .collect();
        let mut elems: Vec<Expr> = escapes.map(Expr::Char).collect();
        elems.push(Expr::Neg(Box::new(Expr::Float(1.5))));
        elems.push(Expr::Match(Box::new(Expr::Char('a')), arms));
        elems.push(Expr::Constructor("Wrap".to_string(), vec![Expr::Int(7)]));
        let record = Expr::Record(vec![("f".to_string(), Expr::Tuple(elems))]);
        let access = Expr::FieldAccess(Box::new(record), "f".to_string());
        let alias = Expr::TypeAlias("T".to_string(), TypeExpr::Bool, Box::new(access));
        let int = TypeAnnotation::Concrete("Int".to_string());
        let fun = Expr::Fun("y".to_string(), Some(int.clone()), Box::new(alias));
        let body = Expr::Let(
            "z".to_string(),
            Some(int),
            Box::new(Expr::Int(1)),
            Box::new(fun),
        );
        let expr = Expr::TypeDef {
            name: "Box".to_string(),
            type_params: vec!["a".to_string()],
            constructors: vec![("Wrap".to_string(), vec![])],
            body: Box::new(body),
        };
        let dot = ast_to_dot(&expr);
        assert!(dot.contains("TypeDef\\nBox\\na"), "{dot}");
        assert!(dot.contains("Constructor\\nWrap"), "{dot}");
        assert!(dot.contains("[label=\"arg0\"]"), "{dot}");
        assert!(dot.contains("Let\\nz : Int"), "{dot}");
        assert!(dot.contains("Fun\\ny : Int"), "{dot}");
        assert!(dot.contains("TypeAlias\\nT"), "{dot}");
        assert!(dot.contains("Type\\nBool"), "{dot}");
        assert!(dot.contains("FieldAccess\\nf"), "{dot}");
        assert!(dot.contains("[label=\"Record\"]"), "{dot}");
        assert!(dot.contains("Field\\nf"), "{dot}");
        assert!(dot.contains("Float\\n1.5"), "{dot}");
        assert!(dot.contains("[label=\"Neg\"]"), "{dot}");
        assert!(dot.contains("Char\\n'\\\\n'"), "{dot}");
        assert!(dot.contains("Char\\n'\\\\\\\\'"), "{dot}");
        assert!(dot.contains("Literal\\nChar '\\\\t'"), "{dot}");
        assert!(dot.contains("Literal\\nChar '\\\\''"), "{dot}");
    }

    #[test]
    fn typed_dot_renders_alias_decl_float_neg_and_char() {
        let neg = Expr::Neg(Box::new(Expr::Float(1.5)));
        let program = Program {
            decls: vec![Decl::TypeAlias {
                name: "N".to_string(),
                ty_expr: TypeExpr::Int,
                doc: None,
            }],
            body: Some(Expr::Tuple(vec![neg, Expr::Char('a')])),
            ..Program::default()
        };
        let typed = crate::typecheck_program_typed(&program).expect("typecheck");
        let dot = typed_program_to_dot(&typed);
        assert!(dot.contains("TypeAlias\\nN"), "{dot}");
        assert!(dot.contains("Type\\nInt"), "{dot}");
        assert!(dot.contains("Float\\n1.5"), "{dot}");
        assert!(dot.contains("[label=\"Neg\\n"), "{dot}");
        assert!(dot.contains("[label=\"operand\"]"), "{dot}");
        assert!(dot.contains("[label=\"Char\\n"), "{dot}");
    }

    #[test]
    fn test_int_literal() {
        let expr = Expr::Int(42);
        let dot = ast_to_dot(&expr);
        assert!(dot.contains("digraph AST"));
        assert!(dot.contains("[label=\"Int\\n42\"]"));
    }

    #[test]
    fn test_bool_literal() {
        let expr = Expr::Bool(true);
        let dot = ast_to_dot(&expr);
        assert!(dot.contains("[label=\"Bool\\ntrue\"]"));
    }

    #[test]
    fn test_var() {
        let expr = Expr::Var("x".to_string());
        let dot = ast_to_dot(&expr);
        assert!(dot.contains("[label=\"Var\\nx\"]"));
    }

    #[test]
    fn test_binop() {
        let expr = Expr::BinOp(BinOp::Add, Box::new(Expr::Int(1)), Box::new(Expr::Int(2)));
        let dot = ast_to_dot(&expr);
        assert!(dot.contains("[label=\"BinOp\\n+\"]"));
        assert!(dot.contains("[label=\"Int\\n1\"]"));
        assert!(dot.contains("[label=\"Int\\n2\"]"));
        assert!(dot.contains("-> node1 [label=\"left\"]"));
        assert!(dot.contains("-> node2 [label=\"right\"]"));
    }

    #[test]
    fn test_if_expr() {
        let expr = Expr::If(
            Box::new(Expr::Bool(true)),
            Box::new(Expr::Int(1)),
            Box::new(Expr::Int(2)),
        );
        let dot = ast_to_dot(&expr);
        assert!(dot.contains("[label=\"If\"]"));
        assert!(dot.contains("[label=\"Bool\\ntrue\"]"));
        assert!(dot.contains("[label=\"then\"]"));
        assert!(dot.contains("[label=\"else\"]"));
    }

    #[test]
    fn test_let_expr() {
        let expr = Expr::Let(
            "x".to_string(),
            None,
            Box::new(Expr::Int(42)),
            Box::new(Expr::Var("x".to_string())),
        );
        let dot = ast_to_dot(&expr);
        assert!(dot.contains("[label=\"Let\\nx\"]"));
        assert!(dot.contains("[label=\"Int\\n42\"]"));
        assert!(dot.contains("[label=\"value\"]"));
        assert!(dot.contains("[label=\"body\"]"));
    }

    #[test]
    fn test_fun_expr() {
        let expr = Expr::Fun("x".to_string(), None, Box::new(Expr::Var("x".to_string())));
        let dot = ast_to_dot(&expr);
        assert!(dot.contains("[label=\"Fun\\nx\"]"));
        assert!(dot.contains("[label=\"Var\\nx\"]"));
    }

    #[test]
    fn test_app_expr() {
        let expr = Expr::App(
            Box::new(Expr::Var("f".to_string())),
            Box::new(Expr::Int(42)),
        );
        let dot = ast_to_dot(&expr);
        assert!(dot.contains("[label=\"App\"]"));
        assert!(dot.contains("[label=\"Var\\nf\"]"));
        assert!(dot.contains("[label=\"Int\\n42\"]"));
        assert!(dot.contains("[label=\"func\"]"));
        assert!(dot.contains("[label=\"arg\"]"));
    }

    #[test]
    fn test_tuple() {
        let expr = Expr::Tuple(vec![Expr::Int(1), Expr::Int(2)]);
        let dot = ast_to_dot(&expr);
        assert!(dot.contains("[label=\"Tuple\"]"));
        assert!(dot.contains("[label=\"Int\\n1\"]"));
        assert!(dot.contains("[label=\"Int\\n2\"]"));
    }

    #[test]
    fn test_tuple_proj() {
        let expr = Expr::TupleProj(Box::new(Expr::Var("t".to_string())), 0);
        let dot = ast_to_dot(&expr);
        assert!(dot.contains("[label=\"TupleProj\\n0\"]"));
        assert!(dot.contains("[label=\"Var\\nt\"]"));
    }

    #[test]
    fn test_match_expr() {
        let arms = vec![
            (Pattern::Literal(Literal::Int(0)), Expr::Int(1)),
            (Pattern::Var("n".to_string()), Expr::Var("n".to_string())),
        ];
        let expr = Expr::Match(Box::new(Expr::Var("x".to_string())), arms);
        let dot = ast_to_dot(&expr);
        assert!(dot.contains("[label=\"Match\"]"));
        assert!(dot.contains("[label=\"scrutinee\"]"));
        assert!(dot.contains("[label=\"Arm 0\"]"));
        assert!(dot.contains("[label=\"Arm 1\"]"));
    }

    #[test]
    fn test_rec_expr() {
        let expr = Expr::Rec("f".to_string(), Box::new(Expr::Var("f".to_string())));
        let dot = ast_to_dot(&expr);
        assert!(dot.contains("[label=\"Rec\\nf\"]"));
    }

    #[test]
    fn test_program() {
        let program = Program {
            decls: vec![Decl::Let {
                name: "x".to_string(),
                ty_ann: None,
                value: Expr::Int(42),
                doc: None,
            }],
            body: Some(Expr::Var("x".to_string())),
            ..Program::default()
        };
        let dot = program_to_dot(&program);
        assert!(dot.contains("[label=\"Program\"]"));
        assert!(dot.contains("[label=\"Let\\nx\"]"));
    }

    #[test]
    fn test_escape_label() {
        assert_eq!(escape_label("hello"), "hello");
        assert_eq!(escape_label("hello\"world"), "hello\\\"world");
        assert_eq!(escape_label("hello\\world"), "hello\\\\world");
        assert_eq!(escape_label("hello\nworld"), "hello\\nworld");
    }

    #[test]
    fn test_complex_expr() {
        // let f = fun x -> x + 1 in f 41
        let expr = Expr::Let(
            "f".to_string(),
            None,
            Box::new(Expr::Fun(
                "x".to_string(),
                None,
                Box::new(Expr::BinOp(
                    BinOp::Add,
                    Box::new(Expr::Var("x".to_string())),
                    Box::new(Expr::Int(1)),
                )),
            )),
            Box::new(Expr::App(
                Box::new(Expr::Var("f".to_string())),
                Box::new(Expr::Int(41)),
            )),
        );
        let dot = ast_to_dot(&expr);

        // Verify structure
        assert!(dot.contains("digraph AST"));
        assert!(dot.contains("[label=\"Let\\nf\"]"));
        assert!(dot.contains("[label=\"Fun\\nx\"]"));
        assert!(dot.contains("[label=\"BinOp\\n+\"]"));
        assert!(dot.contains("[label=\"App\"]"));
        assert!(dot.contains("[label=\"Int\\n41\"]"));
    }

    #[test]
    fn test_all_binops() {
        let ops = vec![
            BinOp::Add,
            BinOp::Sub,
            BinOp::Mul,
            BinOp::Div,
            BinOp::Eq,
            BinOp::Neq,
            BinOp::Lt,
            BinOp::Le,
            BinOp::Gt,
            BinOp::Ge,
        ];
        let expected = vec!["+", "-", "*", "/", "==", "!=", "<", "<=", ">", ">="];

        for (op, expected_label) in ops.iter().zip(expected.iter()) {
            let label = binop_label(*op);
            assert_eq!(label, *expected_label);
        }
    }

    #[test]
    fn test_pattern_literal() {
        let pattern = Pattern::Literal(Literal::Int(42));
        let mut output = String::new();
        let mut gen = NodeIdGenerator::new();
        let node_id = pattern_to_dot(&pattern, &mut output, &mut gen);
        assert_eq!(node_id, "node0");
        assert!(output.contains("[label=\"Literal\\nInt 42\"]"));
    }

    #[test]
    fn test_pattern_var() {
        let pattern = Pattern::Var("x".to_string());
        let mut output = String::new();
        let mut gen = NodeIdGenerator::new();
        pattern_to_dot(&pattern, &mut output, &mut gen);
        assert!(output.contains("[label=\"Var\\nx\"]"));
    }

    #[test]
    fn test_pattern_wildcard() {
        let pattern = Pattern::Wildcard;
        let mut output = String::new();
        let mut gen = NodeIdGenerator::new();
        pattern_to_dot(&pattern, &mut output, &mut gen);
        assert!(output.contains("[label=\"Wildcard\\n_\"]"));
    }

    #[test]
    fn test_pattern_tuple() {
        let pattern = Pattern::Tuple(vec![
            Pattern::Literal(Literal::Int(1)),
            Pattern::Var("x".to_string()),
        ]);
        let mut output = String::new();
        let mut gen = NodeIdGenerator::new();
        pattern_to_dot(&pattern, &mut output, &mut gen);
        assert!(output.contains("[label=\"TuplePattern\"]"));
        assert!(output.contains("[label=\"Literal\\nInt 1\"]"));
        assert!(output.contains("[label=\"Var\\nx\"]"));
    }
}
