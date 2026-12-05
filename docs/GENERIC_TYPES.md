# Generic Types

A data declaration can take type parameters, so one definition works for many
element types. You never write type arguments when you use a generic type:
the type checker infers them from how each value is used.

## Type Parameters

Parameters are lowercase names written after the type name:

```parlang
data Pair a b = Pair a b;
match Pair 1 true with
| Pair n b -> if b then n else 0
-- prints: 1
```

A parameter does not have to appear in any constructor. A parameter that is
never used like this is called a phantom parameter.

## Instantiation by Inference

`Some 42` has type `Option Int`. `None` on its own has type `Option t0` until
something fixes the variable. Types are displayed in applied form, such as
`Option Int` and `List (Option Int)`. Unknown types show as variables `t0`,
`t1`, and so on; the numbers may differ.

There are two ways to see a type:

- In the REPL (prompt `> `), each expression whose value can be shown prints
  a `Type:` line before the value.
- From the command line, `parlang FILE --dump --stage typed` prints the typed
  program.

## Nested Generic Types

```parlang
let firstOr = fun d -> fun o ->
  match o with
  | Some (Cons x _) -> x
  | _ -> d;
firstOr 0 (Some (Cons 7 Nil))
-- prints: 7
```

Here `o` has type `Option (List Int)`.

## Generic Functions

A function bound with `let` is generalised, so you can use it at different
types within the same program:

```parlang
let mapOption = fun f -> fun o ->
  match o with
  | Some x -> Some (f x)
  | None -> None;
let flip = fun b -> if b then false else true;
(mapOption (fun x -> x + 1) (Some 1), mapOption flip (Some true))
-- prints: (Some 2, Some false)
```

## Generic Types and Classes

Class constraints are inferred too. A function that compares elements with
`==` needs `Eq` for the element type:

```parlang
let elem = rec elem -> fun x -> fun xs ->
  match xs with
  | Nil -> false
  | Cons y ys -> if x == y then true else elem x ys;
elem 2 (Cons 1 (Cons 2 Nil))
-- prints: true
```

An instance derived for a parameterised type works only when the type
arguments have instances too. For example, `Option a` has `Show` only when
`a` has `Show`. The prelude provides `Functor` (`map`), `Applicative`
(`pure`, `ap`) and `Monad` (`bind`) for both `Option` and `List`:

```parlang
map (fun x -> x * 2) (Cons 1 (Cons 2 Nil))
-- prints: [2, 4]
```

## Higher-Kinded Parameters

A parameter can stand for a type constructor rather than a plain type:

```parlang
data Wrap f a = MkWrap (f a);
match MkWrap (Cons 1 Nil) with
| MkWrap (Cons x _) -> x
| MkWrap Nil -> 0
-- prints: 1
```

The value `MkWrap (Cons 1 Nil)` has type `Wrap List Int`. You never write
kinds; they are inferred. Errors look like this:

- `Kind mismatch for T: expected kind k, found k` (with real kinds filled
  in)
- `Type constructor 'X' expects n type arguments, but got m`

There is a complete example in `crates/parlang/examples/hkt.par`.

## Testing

These features are covered by `crates/parlang/tests/generic_types_tests.rs`
and `crates/parlang/tests/sum_type_tests.rs`. To run one file, use the Nix
dev shell:

```text
nix develop . --command cargo test --test generic_types_tests
```

## See Also

- [SUM_TYPES.md](SUM_TYPES.md)
- [TYPE_SYSTEM.md](TYPE_SYSTEM.md)
- [TYPE_INFERENCE.md](TYPE_INFERENCE.md)
- [LANGUAGE_SPEC.md](LANGUAGE_SPEC.md)
