# Map Library

Maps in ParLang are library code written in ParLang itself. They are not a
language primitive. Two implementations ship as example programs:

- `crates/parlang/examples/stdlib/map.par` stores entries in an association
  list.
- `crates/parlang/examples/stdlib/treemap.par` stores entries in a binary
  search tree.

Both provide the same core API, so a program can switch from one to the other
with few changes.

The embedded standard library also ships `map.par`, an importable balanced
map. Most programs should use it; see the next section.

## The Standard Map Module

`map.par` lives in the embedded standard library. It is a finite map built on
a weight-balanced binary search tree, the scheme of Adams and of Haskell's
`Data.Map`. The type `Map k v` is abstract: its constructors are not exported,
so maps are built and inspected only with the functions below. Keys need
`Ord`; `Int`, `Char`, strings and derived `Ord` types all work.

Import it qualified. An unqualified import would shadow the prelude's
`filter` without an error. A local file named `map.par` next to the importing
program (or on `PARLANG_PATH`) shadows the embedded module, because the
importer's directory and the search path are tried before the standard
library.

```parlang
import qualified "map.par" as Map;
let m = Map.fromList (Cons (2, "b") (Cons (1, "a") (Cons (2, "c") Nil)));
Map.toList m
-- prints: [(1, "a"), (2, "c")]
```

`insertWith f` calls `f new old` when the key is already present:

```parlang
import qualified "map.par" as Map;
let m = Map.insertWith (fun x -> fun y -> x + y) 1 5 (Map.insert 1 10 (Map.singleton 2 20));
Map.lookup 1 m
-- prints: Some 15
```

| Function | Type | Notes |
|----------|------|-------|
| `empty` | `Map k v` | no entries |
| `singleton` | `k -> v -> Map k v` | one entry |
| `insert` | `k -> v -> Map k v -> Map k v` | replaces an existing value |
| `insertWith` | `(v -> v -> v) -> k -> v -> Map k v -> Map k v` | combines as `f new old` |
| `lookup` | `k -> Map k v -> Option v` | `Some v` or `None` |
| `findWithDefault` | `v -> k -> Map k v -> v` | the default comes first |
| `member` | `k -> Map k v -> Bool` | |
| `delete` | `k -> Map k v -> Map k v` | no change when absent |
| `size` | `Map k v -> Int` | cached |
| `null` | `Map k v -> Bool` | `true` for the empty map |
| `toList` | `Map k v -> List (k, v)` | ascending keys |
| `fromList` | `List (k, v) -> Map k v` | a later duplicate key wins |
| `keys` | `Map k v -> List k` | ascending |
| `elems` | `Map k v -> List v` | in key order |
| `foldrWithKey` | `(k -> v -> b -> b) -> b -> Map k v -> b` | in key order |
| `mapValues` | `(v -> w) -> Map k v -> Map k w` | keeps the keys |
| `filter` | `(k -> v -> Bool) -> Map k v -> Map k v` | keeps matching entries |
| `union` | `Map k v -> Map k v -> Map k v` | left-biased |
| `valid` | `Map k v -> Bool` | checks the tree invariants |

Complexity, with n entries:

- `insert`, `insertWith`, `lookup`, `findWithDefault`, `member` and `delete`
  take O(log n) in the worst case, because the tree is kept balanced.
- `size` and `null` are O(1).
- `toList`, `keys`, `elems`, `foldrWithKey`, `mapValues` and `valid` are O(n).
- `fromList` and `filter` are O(n log n). `union l r` is O(m log(n + m)),
  where m is the size of `r`.

## Using the Libraries

Each file is a single program. Only its `data` declarations are at the top
level. Every function is defined inside a `let ... in` chain that ends in a
`demo` value. An `import` therefore cannot bring these demo functions into
another program; import the standard `map.par` module instead.

To see a library in action, run the file. Its demo prints the final value:
`stdlib/map.par` prints `146` and `stdlib/treemap.par` prints `400`. Tests pin
both values.

```bash
parlang crates/parlang/examples/stdlib/map.par
parlang crates/parlang/examples/stdlib/treemap.par
```

To use one of these demo maps in your own code, copy the functions you need,
together with the `data` declarations they rely on, into your program. Most
programs should import the standard `map.par` module instead.

## Representations

The demo `stdlib/map.par` declares `data Tuple k v = Tuple k v;` and stores a
map as a prelude
`List` of `Tuple k v` pairs. `insert` first removes any existing entry with
the same key and then puts the new pair at the head of the list. Each key
therefore appears at most once.

One detail can be misleading. The line `data Map k v = List (Tuple k v);` is
not a type alias. It declares a new type `Map` with a single constructor
that happens to be named `List`. The functions never use the `Map` type; they
work directly on prelude lists.

`treemap.par` declares:

```parlang
data TreeMap k v = Empty | Node k v (TreeMap k v) (TreeMap k v);
```

This is an unbalanced binary search tree. Smaller keys go to the left subtree
and larger keys go to the right. An in-order traversal visits keys in
ascending order, so `keys`, `values` and `to_list` return their results in
key order.

## API

Both files define these functions:

- `empty` - the map with no entries.
- `insert key value map` - add or replace the entry for `key`.
- `lookup key map` - return `Some value` if the key is present, otherwise
  `None`. The result type is `Option v`.
- `delete key map` - remove the entry for `key`, if there is one.
- `member key map` - return `true` if `key` is present (`Bool`).
- `size map` - return the number of entries (`Int`).
- `keys map` - return the list of keys.
- `values map` - return the list of values.
- `to_list map` - return a list of `Tuple` key/value pairs.
- `from_list list` - build a map from a list of `Tuple` pairs.
- `map_values f map` - apply `f` to every value and keep the keys.
- `filter pred map` - keep the entries for which `pred key value` is true.
- `fold f acc map` - combine all entries by calling `f acc key value`.

Only `treemap.par` defines these two:

- `find_min map` - return the entry with the smallest key as
  `Option (Tuple k v)`.
- `delete_min map` - remove the entry with the smallest key.

## Key Requirements

- `stdlib/map.par` compares keys only with `==`, so the key type needs `Eq`.
- `treemap.par` compares keys with `==` and `<`, so the key type needs `Ord`.
- `Int`, `Char`, strings, tuples, records and derived types can all be used
  as keys. Strings are `List Char` values and are ordered lexicographically.
- `Bool` has `Eq` but not `Ord`. Bool keys therefore work with `map.par` only.

## Complexity

The association list in `stdlib/map.par`:

- `insert` is O(n), because it first removes any existing entry for the key.
  The prepend itself is O(1).
- `lookup`, `delete` and `member` are O(n).
- `size`, `keys`, `values` and `fold` walk the whole list, so they are O(n).

The tree in `treemap.par`:

- `insert`, `lookup`, `delete` and `member` take O(log n) on average.
- In the worst case they take O(n). The tree is never rebalanced, so
  inserting keys in sorted order produces a tree shaped like a list.
- Traversals such as `keys` and `to_list` visit every node.

## Choosing a Map

- Use the standard `map.par` module whenever the keys have `Ord`.
- Use the demo `stdlib/map.par` for small maps or when the key type has only
  `Eq`.
- Use `treemap.par` when the keys have `Ord`, when you need results in key
  order, or when the map is larger.

## A Small Example

This complete program defines a minimal association-list map with prelude
lists and tuples. It does not import anything.

```parlang
let insert = fun k -> fun v -> fun m -> Cons (k, v) m;
let lookup = rec look -> fun k -> fun m ->
  match m with
  | Nil -> None
  | Cons (k2, v) rest -> if k == k2 then Some v else look k rest;
lookup "b" (insert "a" 1 (insert "b" 2 Nil))
-- prints: Some 2
```

This `insert` does not remove an existing entry for the same key. A later
insert hides the earlier entry, because `lookup` returns the first match it
finds.

## Testing

- `crates/parlang/tests/examples_execution_tests.rs` runs both demos in
  `executes_map_example` and `executes_treemap_example`.
- The same file's `every_example_typechecks_and_runs` test type checks and
  runs every example file, including both map programs.
- The `crates/parlang/tests/map_*_test.par` files are standalone fixtures.
  No Rust test runs them.
- The standard `map.par` module is tested by `executes_use_map_example`,
  `use_map_example_runs_on_core` and
  `std_map_stays_valid_after_many_inserts_and_deletes`.

## Possible Extensions

- Rebalancing in `treemap.par`, as the standard `map.par` module does, so that
  its worst case is O(log n).
- `deriving (Show)` on the map types, so a whole map can be printed.

## See Also

- [PRELUDE.md](PRELUDE.md) - the prelude types `List` and `Option`
- [STRINGS.md](STRINGS.md) - strings as `List Char` and how they compare
- [MODULE_MODULES.md](MODULE_MODULES.md) - imports and export lists
- [LANGUAGE_SPEC.md](LANGUAGE_SPEC.md) - the language reference
