# Strings

In ParLang, a string is a list of characters. A string has the type
`List Char`, so it works with every prelude list function. There is no
separate `String` type name. You cannot write `type String = List Char`,
because the right-hand side of a type alias can contain only `Int`, `Bool`,
arrows, parentheses and other alias names.

## String Literals

Write a string between double quotes: `"hello"`. These escapes are
recognized in strings:

- `\n` newline, `\t` tab, `\r` carriage return
- `\\` backslash, `\"` double quote, `\'` single quote
- `\0` the zero character

Character literals use single quotes, such as `'a'`. They accept `\n`,
`\t`, `\r`, `\\`, `\'` and `\"`. They do not accept `\0`.

All other characters, including non-ASCII characters, are used exactly as
written.

## How Strings Are Represented

A string literal is shorthand for a list built from the prelude constructors.
`"ab"` is the same value as `Cons 'a' (Cons 'b' Nil)`, and the empty string
`""` is `Nil`. Both have the type `List Char`.

## Printing Strings

A string result is printed in double quotes. A double quote, a backslash, a
newline, a tab or a carriage return inside the string is printed as an
escape:

```parlang
"hi"
-- prints: "hi"
```

`show` converts a value to its string form. The result is a string, so it is
printed in quotes:

```parlang
show 42
-- prints: "42"
```

A single character is printed in single quotes:

```parlang
'a'
-- prints: 'a'
```

## Prelude Functions on Strings

Because strings are lists, you can use the prelude list functions on them:
`length`, `append`, `reverse`, `filter`, `map`, `foldr`, `foldl` and
`concat`. `head` returns an `Option Char`, and `tail` returns an
`Option (List Char)`.

```parlang
length "hello"
-- prints: 5
```

```parlang
append "ab" "cd"
-- prints: "abcd"
```

```parlang
reverse "abc"
-- prints: "cba"
```

```parlang
head "hi"
-- prints: Some 'h'
```

```parlang
filter (fun c -> c != ' ') "a b c"
-- prints: "abc"
```

`List` derives `Eq` and `Ord`, and `Char` has both instances, so strings can
be compared. Ordering is lexicographic:

```parlang
"abc" == "abc"
-- prints: true
```

```parlang
"apple" < "banana"
-- prints: true
```

Comparison operators are non-associative. Put parentheses around chained
comparisons.

## The string.par Library

The file `crates/parlang/examples/string.par` defines more string functions
as top-level `let` declarations. A file in the same directory can use them
with `import "string.par";`. Files in other directories can use them if you
add the directory of `string.par` to `PARLANG_PATH`.

The functions and their parameter order are:

- `strlen s` -- the length of `s`
- `strcat s1 s2` -- `s1` followed by `s2`
- `streq s1 s2` -- whether the two strings are equal
- `contains s ch` -- whether `s` contains the character `ch` (the string
  comes first)
- `take n s` -- the first `n` characters
- `drop n s` -- `s` without its first `n` characters
- `strrev acc s` -- reverses `s` onto `acc`; call it as `strrev Nil s`
- `char_at idx s` -- the character at index `idx`, as an `Option Char`
- `strmap f s` -- applies `f` to each character
- `strfilter pred s` -- keeps the characters for which `pred` is true
- `strcmp s1 s2` -- returns `-1`, `0` or `1`

The file `crates/parlang/examples/use_strings.par` shows these functions in
use.

## Pattern Matching on Strings

There are no string-literal patterns. To match a string, match the list
constructors `Nil` and `Cons c rest`. You can use character literal patterns
inside them, for example `Cons 'h' rest`. A match on a string is exhaustive
when it covers `Nil` and `Cons _ _`, or when it has a `_` arm.

```parlang
let startsWithH = fun s ->
  match s with
  | Cons 'h' rest -> true
  | _ -> false;
startsWithH "hello"
-- prints: true
```

## Examples

### Counting Words

This program counts the spaces with a recursive function and adds one. It
assumes a non-empty string with single spaces between words.

```parlang
let spaces = rec go -> fun s ->
  match s with
  | Nil -> 0
  | Cons ' ' rest -> 1 + go rest
  | Cons _ rest -> go rest;
spaces "one two three" + 1
-- prints: 3
```

### Trimming Leading Spaces

```parlang
let trimLeft = rec trim -> fun s ->
  match s with
  | Cons ' ' rest -> trim rest
  | _ -> s;
trimLeft "   hi"
-- prints: "hi"
```

## Performance

A string is a linked list. `length`, `append` and access by index take time
proportional to the length of the string. Adding a character at the front
with `Cons` takes constant time.

## Limitations

- There is no `String` type name. Write `List Char`.
- There are no string-literal patterns.
- There is no conversion between characters and character codes (there are
  no `ord` and `chr` functions).
- There are no built-in functions for upper-case or lower-case conversion.

## See Also

- [TYPE_SYSTEM.md](TYPE_SYSTEM.md)
- [PRELUDE.md](PRELUDE.md)
- [LANGUAGE_SPEC.md](LANGUAGE_SPEC.md)
