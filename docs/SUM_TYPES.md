# Sum Types

A sum type (also called an algebraic data type) lists the forms a value can
take. Each form is a constructor, and a constructor can carry payload values.
You build values with constructors and take them apart with `match`. The type
checker makes sure every match covers all the cases.

## Declaring Data Types

A top-level declaration ends with `;` and is visible to the rest of the
program:

```parlang
data Shape = Dot | Circle Int | Rect Int Int;
match Rect 2 3 with
| Rect w h -> w * h
| _ -> 0
-- prints: 6
```

A local declaration uses `in` and is visible only inside the expression that
follows:

```parlang
data Coin = Heads | Tails in
match Heads with
| Heads -> 1
| Tails -> 0
-- prints: 1
```

Constructor names start with an uppercase letter. Type parameters are
lowercase. If a payload type is itself applied to arguments, wrap it in
parentheses, as in `Cons a (List a)`. If a payload names a type that does not
exist, the declaration is rejected with
`Unknown type constructor in data declaration: Foo`.

## Constructors

You must always give a constructor all of its arguments: write `Some 3`, and
`Nil` for a constructor with no payload. A constructor cannot be used on its
own or with only some of its arguments. `Some` alone, `map Some xs` and
`Cons 1` are all rejected with an error such as:

```text
Constructor 'Some' expects 1 arguments, but got 0
```

To pass a constructor as a function, wrap it in a lambda:

```parlang
map (fun x -> Some x) (Cons 1 (Cons 2 Nil))
-- prints: [Some 1, Some 2]
```

## Pattern Matching

A `match` lists arms of the form `| pattern -> expression`. Patterns can be
nested, `_` matches anything, and Int, Bool and Char literals match exact
values.

```parlang
let classify = fun o ->
  match o with
  | Some 0 -> 0
  | Some n -> n * 10
  | None -> 0 - 1;
classify (Some 4)
-- prints: 40
```

## Polymorphic and Recursive Types

A data type can take type parameters and can refer to itself:

```parlang
data Tree a = Leaf | Node (Tree a) a (Tree a);
let size = rec size -> fun t ->
  match t with
  | Leaf -> 0
  | Node l _ r -> size l + 1 + size r;
size (Node (Node Leaf 1 Leaf) 2 Leaf)
-- prints: 2
```

Recursive functions use `rec name -> fun ...`. Inside its own body, a
recursive function has a single (monomorphic) type.

## Types from the Prelude

The prelude defines `List a` with constructors `Nil` and `Cons`, and
`Option a` with constructors `None` and `Some`:

```parlang
Cons 1 (Cons 2 (Cons 3 Nil))
-- prints: [1, 2, 3]
```

```parlang
Some 3
-- prints: Some 3
```

Do not declare these types again in your program. A new declaration shadows
the prelude version, so only do it on purpose. See [PRELUDE.md](PRELUDE.md).

## Showing and Comparing Values

When a program finishes, its result is printed with `show`. A top-level data
type can derive the built-in classes:

```parlang
data Shape = Dot | Circle Int deriving (Eq, Ord, Show);
Circle 3
-- prints: Circle 3
```

- `deriving` is allowed only on top-level declarations. If a class cannot be
  derived, the error has the form `cannot derive C for T: reason`.
- `Ord` requires `Eq`. Derived ordering compares constructors by the order
  they are declared in, then compares their fields from left to right.
- Derived `show` wraps nested constructor arguments in parentheses, as in
  `Some (Some 1)`, and does the same for negative numbers, as in `So (-1)`.
- If the result's type has no `Show` instance, the program fails with
  `type error: no instance for Show T`. Local data types cannot derive, so
  turn their values into an Int or Bool before they become the result.

A user-defined `Either`. The prelude does not provide one.

```parlang
data Either a b = Left a | Right b deriving (Show);
let check = fun n -> if n > 0 then Right n else Left false;
check 5
-- prints: Right 5
```

## Exhaustiveness

Matches are checked before the program runs. A match that misses a case is a
type error, and the message names an example of the missing case:

```text
type error: Non-exhaustive match: missing None
```

See [EXHAUSTIVENESS_CHECKING.md](EXHAUSTIVENESS_CHECKING.md).

## Limitations

- `deriving` works only on top-level `data` declarations.
- You cannot apply a constructor to only some of its arguments, or use it
  without arguments as a value.

## See Also

- [GENERIC_TYPES.md](GENERIC_TYPES.md)
- [EXHAUSTIVENESS_CHECKING.md](EXHAUSTIVENESS_CHECKING.md)
- [PRELUDE.md](PRELUDE.md)
- [TYPE_SYSTEM.md](TYPE_SYSTEM.md)
- [ADR 0019](adr/0019-built-in-ord-show-and-deriving.md)
