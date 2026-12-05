# Records

A record is a value that groups named fields. Records are structural: the
type of a record is the set of its field names together with the field types.
You do not declare record types before you use them. This guide covers
creating records, their types, reading fields, patterns, using records with
functions, comparing and printing records, and the errors you may see.

## Creating Records

Write a record as a comma-separated list of `label: expression` pairs inside
braces:

```parlang
{x: 1, y: false}
```

Records can contain other records:

```parlang
{name: "ada", pos: {x: 3, y: 4}}
```

The empty record `{}` is allowed. It has no `Eq`, `Ord` or `Show` instance,
so you cannot compare it or print it.

A field label must be an identifier. A keyword such as `type`, `data` or `in`
cannot be used as a label.

## Record Types

The checker prints a record type the way you write a record value, with the
types in place of the values. For example, `{x: 1, y: false}` has the type
`{x: Int, y: Bool}`.

Record types are closed and exact. A record type lists every field and
nothing else. Two records with different sets of fields have different types,
and they never unify. For example, an `if` whose branches return `{x: 1}` and
`{x: 1, y: 2}` is rejected with `Record types have different fields`.

## Field Access

Read a field with a dot: `e.x`. Access chains, so `d.a.b` reads field `b` of
the record stored in field `a` of `d`.

Field access binds tighter than function application. `o.f o.v` means
`(o.f) (o.v)`.

```parlang
let p = {x: 3, y: 4};
p.x + p.y
-- prints: 7
```

## Record Patterns

You can match on a record in `match`. A full pattern names every field. A
partial pattern names only some fields. Sub-patterns can be variables,
wildcards `_` or literals.

```parlang
let p = {x: 1, y: 2} in
match p with
| {x: 0} -> 0
| {x: n} -> n
-- prints: 1
```

A partial pattern needs a known record type. The checker must already know
the full type of the value that you match on, as it does above because `p`
is bound to a record literal.

Record patterns are included in exhaustiveness checking. If a match on a
`{x: Int, y: Int}` value is missing cases, the checker reports a witness such
as `{x: _, y: _}`. See [EXHAUSTIVENESS_CHECKING.md](EXHAUSTIVENESS_CHECKING.md).

## Records and Functions

The most important rule is this: **the checker must already know a record
type at the place where a field is read.** It does not infer a record type
from the use of a field.

As a result, a bare lambda parameter cannot be used as a record. The
following program fails with a type error of the form
`Expected record type, got t0` (the variable name may differ). It
fails even though the lambda is applied directly to a record:

```parlang
(fun p -> p.x) {x: 1}
```

Type annotations have no record form, so you cannot annotate `p` as a record
either.

Functions that *return* records cause no problem, because the record literal
fixes the type:

```parlang
let mk = fun n -> {x: n, y: n + 1};
(mk 1).y
-- prints: 2
```

### The Anchor Idiom

To take a record as a parameter, pass the parameter through a function whose
type is a known record type. Then read fields from the result. The example
program `crates/parlang/examples/records.par` uses this pattern:

```parlang
let origin = {x: 0, y: 0} in
let asPoint = fun p -> if true then p else origin in
let manhattan = fun p -> (asPoint p).x + (asPoint p).y in
manhattan {x: 3, y: 4}
-- prints: 7
```

Both branches of the `if` must have the same type, and the type of `origin`
is known, so `asPoint` has the type `{x: Int, y: Int} -> {x: Int, y: Int}`.
Because of this, the checker knows the type of `asPoint p`, and the field
reads type-check. A `match` on `asPoint p` works in the same way.

### Records Inside Constructors

A record can be the argument of a constructor:

```parlang
data Box a = Box a;
let b = Box {x: 1, y: 2};
match b with
| Box ({x: bx, y: by}) -> bx + by
-- prints: 3
```

The record pattern inside `Box (...)` works when the type of the box is
known, as it is here.

### Function Fields

A field can hold a function:

```parlang
let o = {f: fun n -> n + 1, v: 41} in o.f o.v
-- prints: 42
```

## Comparing and Showing Records

A non-empty record has structural `Eq`, `Ord` and `Show` instances when every
field type has them. `Ord` compares records one field at a time, in the
order of the field names.

A record is printed with its fields sorted by name:

```parlang
let r = {b: true, a: 1} in r
-- prints: {a: 1, b: true}
```

## Updating Records

There is no record update syntax. To change a field, build a new record from
the old one:

```parlang
let p = {x: 1, y: 2} in {x: p.x + 10, y: p.y}
-- prints: {x: 11, y: 2}
```

## Errors

- **Field not found.** Reading a missing field gives
  `Field 'z' not found. Available fields: [...]`. The order of the listed
  fields is not guaranteed.
- **Record expected.** Reading a field of a value whose type is not a known
  record gives `Expected record type, got T`, where `T` is the type that was
  found, for example `t0` for an unconstrained lambda parameter.
- **Different fields.** Unifying two record types with different field sets
  gives `Record types have different fields`.

When you run a file, each of these messages is shown after the
`type error:` prefix.

## Example Program

The file `crates/parlang/examples/records.par` brings the ideas in this guide
together. It builds records, uses the anchor idiom to write functions that
take record parameters, matches on records with full and partial patterns
and inside a constructor, stores a string in a record, and combines the
results into one final record. The result is:

```text
{dist: 7, first: 4, label: "ada", packed: 43, size: 39}
```

A test checks this output on the Core evaluator.

## See Also

- [TYPE_SYSTEM.md](TYPE_SYSTEM.md)
- [LANGUAGE_SPEC.md](LANGUAGE_SPEC.md)
- [EXHAUSTIVENESS_CHECKING.md](EXHAUSTIVENESS_CHECKING.md)
