# Type Annotations

ParLang infers every type with Hindley-Milner inference, so annotations
are optional. When you write one, the checker unifies it with the type
it infers. Annotations document intent, and they make a type error show
up at the binding you annotated instead of at a distant use.

## Where Annotations Go

You can annotate a `let` binding, both local and top-level:

```parlang
let x : Int = 42;
let name : List Char = "parlang" in x
-- prints: 42
```

You can annotate a lambda parameter. The parentheses are required:
`fun x : Int -> x` is a parse error.

```parlang
(fun (n : Int) -> n * 2) 21
-- prints: 42
```

You can annotate a `let` inside a `do` block, and you write each method
signature in a type class declaration as an annotation:

```parlang
class Describe a where { describe : a -> List Char };
0
```

## Annotation Types

An annotation type is built from these forms:

- Base types: `Int`, `Bool`, `Char`, `Float` and the unit type `()`.
- Function types: `Int -> Bool`. The arrow associates to the right, so
  `Int -> Int -> Int` means `Int -> (Int -> Int)`.
- Applied types: `List Int`, `Option (List Char)`.
- Type variables, written in lower case: `a`, `b`.
- A type variable applied to arguments, such as `f a`. You need this
  for higher-kinded class signatures like
  `map : (a -> b) -> f a -> f b`.
- Type alias names.

An unknown type name in an annotation is a type error.

## How Annotations Are Checked

The checker unifies an annotation with the inferred type of the
expression. Type variables in an annotation are flexible. They are
unification variables, not universally quantified variables. Every
occurrence of a name inside one annotation is the same variable, and
the same name in two different annotations is two separate variables.

As a result, an annotation can make a binding more specific, but it
cannot make it more general. This program is accepted:

```parlang
let id : a -> a = fun x -> x + 1 in id 2
-- prints: 3
```

The body `x + 1` forces `x` to `Int`, so `a` unifies with `Int`. The
annotation does not claim that `id` works for every type. It only
requires that the argument and result types are the same.

## What Cannot Be Annotated

- Annotations have no tuple or record form: `(Int, Bool)` does not
  parse as an annotation type. Leave those bindings unannotated and
  let inference find the type. The unit type () can be written.
- Annotations cannot contain class constraints (`=>`).
- Arithmetic defaults to `Int` when neither operand's type is known,
  and a `let` annotation is checked only after the value is inferred.
  So this program does not give you a `Float` adder; it is rejected:

```parlang
let add : Float -> Float -> Float = fun a -> fun b -> a + b in add 1.5 2.5
```

The body is typed first, and `a + b` with two unknown operands is
`Int -> Int -> Int`. That type then fails to unify with the
annotation. Annotate a parameter instead, because a parameter type is
known before the body is checked:
`fun (a : Float) -> fun b -> a + b`. A known `Float` operand, as in
`fun a -> a + 1.5`, or a section such as `(+ 1.5)` also works.

## Examples

A top-level annotated binding:

```parlang
let x : Int = 42;
x + 1
-- prints: 43
```

An annotated parameter:

```parlang
let double = fun (n : Int) -> n * 2;
double 21
-- prints: 42
```

A mismatch is rejected before the program runs:

```parlang
let x : Int = true;
x
```

Output: `type error: Cannot unify types: ...`, which names `Int` and
`Bool`. The order of the two types in the message is not fixed.

## Implementation

- `crates/parlang/src/parser.rs`: `type_annotation` parses arrow types
  and `type_annotation_atom` parses base, applied and parenthesised
  types. `fun_param` parses an annotated lambda parameter.
- `crates/parlang/src/ast.rs`: the `TypeAnnotation` enum has the
  variants `Concrete`, `Var`, `Fun`, `App` and `VarApp`.
- `crates/parlang/src/typechecker.rs`: `type_annotation_to_type`
  converts an annotation into a type, which the checker then unifies
  with the inferred type.

## Testing

The tests are in `crates/parlang/tests/type_annotation_tests.rs`. To
run only that file, use this command inside the Nix dev shell:

```bash
cargo test --test type_annotation_tests
```

For a runnable example, see
`crates/parlang/examples/type_annotations.par`.

## See Also

- [Type System](TYPE_SYSTEM.md)
- [Type Inference](TYPE_INFERENCE.md)
- [Language Specification](LANGUAGE_SPEC.md)
