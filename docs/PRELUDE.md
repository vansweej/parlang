# The Implicit Prelude

Every ParLang program can use a small standard prelude without
importing it. The prelude is the file `prelude.par`, which is embedded
in the interpreter.

## Contents

Data types:

```parlang
data List a = Nil | Cons a (List a) deriving (Eq, Ord);
data Option a = None | Some a deriving (Eq, Ord, Show);
```

A string is a `List Char`: a string literal is a chain of `Cons` cells
holding characters. The `Show` instance for lists is built in, so
`List` derives only `Eq` and `Ord`.

Classes:

```parlang
class Functor f where { map : (a -> b) -> f a -> f b };
class Functor f => Applicative f where {
  pure : a -> f a; ap : f (a -> b) -> f a -> f b };
class Applicative m => Monad m where {
  bind : m a -> (a -> m b) -> m b };
```

`Option` and `List` are instances of all three classes. For lists,
`ap` applies every function to every value in order, and `bind`
concatenates the results.

Operators (with `infixl 1 >>=;` and `infixl 4 <$>, <*>;`):

```
(>>=) : Monad m => m a -> (a -> m b) -> m b        -- bind
(<$>) : Functor f => (a -> b) -> f a -> f b        -- map
(<*>) : Applicative f => f (a -> b) -> f a -> f b  -- ap
```

Functions:

```
append     : List a -> List a -> List a
foldr      : (a -> b -> b) -> b -> List a -> b
foldl      : (b -> a -> b) -> b -> List a -> b
length     : List a -> Int
reverse    : List a -> List a
filter     : (a -> Bool) -> List a -> List a
concat     : List (List a) -> List a
head       : List a -> Option a
tail       : List a -> Option (List a)
fromOption : a -> Option a -> a
```

`fromOption` takes the default value first.

## Design rules

- Minimal: the prelude holds what the language needs plus a small
  core. More belongs in standard library modules that programs import
  explicitly.
- One name per concept: `map`, not `fmap`; `pure`, not `return`.
  Do-notation desugars to `bind`.
- No partial functions: `head` and `tail` return an `Option`.
- No deprecated aliases.

## The fallback tier

The prelude is not an ordinary import. It sits in a fallback tier that
is searched after a module's own declarations and its explicit
imports, but before the built-ins. An own declaration or an imported
name with the same name wins silently and is never ambiguous with the
prelude. A program may therefore declare its own `List` or `Option`.

Every module imports the prelude implicitly, except the modules of the
standard library itself. In file mode only the declarations that the
program reaches are linked. The REPL links the whole prelude on its
first input.

## Replacing or hiding the prelude

An explicit import of `prelude.par` replaces the implicit one, and its
selection, hiding or alias then applies. This lets a program rebuild
part of the prelude itself. `examples/monad_from_scratch.par` begins
with:

```parlang
import "prelude.par" hiding (Functor, Applicative, Monad, (>>=), (<$>), (<*>));
```

Hiding a bare class also hides its methods, so the example can declare
its own `Functor`, `Applicative` and `Monad` with the same names.

Take care with qualified or selective imports of the prelude. String
literals need the prelude's `List` constructors, so an import that
leaves out `List(..)` breaks them. A local `prelude.par` (in the
importer's directory or on `PARLANG_PATH`) wins over the embedded one
for an explicit `import "prelude.par"`.

## See also

- `docs/adr/0018-typed-modules-and-prelude.md`
- `docs/MODULE_MODULES.md`
- `crates/parlang/std/prelude.par`
