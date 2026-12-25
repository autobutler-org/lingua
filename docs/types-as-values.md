# Types as Comptime Values

| | |
|---|---|
| **Document** | Design of first-class types at compile time for `lingua1` (issue #47) |
| **Author** | placeholder |
| **Date** | 2026-11-28 |
| **Status** | Accepted. The [amendments](#amendments-to-lingua1md) are applied to [lingua1.md](lingua1.md), which is normative. Where this page and it disagree, lingua1.md wins. The compiler implements it in part; see the [Implementation Plan](#implementation-plan) |
| **Audience** | Engineers changing `src/parse`, `src/check`, `src/eval`, and `src/provider.rs` |

Before this design, [Type providers](lingua1.md#type-providers) spelled a payload or a field type as `Text`: `SumVariant(name: "AmountOff", payload: "Cents")`. The text was resolved at expansion, so a misspelled type was `L011` at the generated name, not at the line that misspelled it, and type text was a string language inside the language. This design makes a type a comptime value of a new prelude type `TypeExpr`, so the builder takes `payload: Cents` and the checker resolves `Cents` where it is written.

---

## Overview

```lingua
import Cents from "money"

type Promo
  pure
  comptime
    return sum_from_variants([
      SumVariant(name: "NoPromo", payload: Nothing),
      SumVariant(name: "PercentOff", payload: type(Int in 1 through 100)),
      SumVariant(name: "AmountOff", payload: Cents),
    ])
  end
end type Promo
```

- A type name in expression position is a `TypeExpr` value. A compound type is written `type(...)`.
- `TypeExpr` is one `type-expr`. `Type` stays one record, sum, or module of those. They do not convert.
- A name in a `TypeExpr` resolves where it is written, and its errors are reported there.
- Naming a type does not expand it, so generated types may refer to each other.
- `TypeExpr`, and the builder products that hold one, are comptime only (`L063`).
- `provided/`, `lingua expand`, and `lingua pack` still print source text. A generated declaration that names a type its module cannot see is `L079`.
- `SumVariant` and `RecordField` take `TypeExpr`. Text from external data goes through `type_from_text`.

`type Promo` expands to exactly the `Promo` fixture in [Type providers](lingua1.md#type-providers). The cache file does not change.

---

## Goals & Non-Goals

### Goals

- A misspelled or ill-formed type in a builder argument is a diagnostic at that argument, during the check of the generative body.
- Every compound `type-expr` (`List<Line>`, `Int in 1 through 100`, `Result<Cents, ParseError>`) has an expression spelling, with no new ambiguity in [Normative Grammar](lingua1.md#normative-grammar).
- Generated types that refer to each other, or to themselves, expand as the same declarations written by hand would.
- The runtime residue, the `provided/` cache, and `lingua expand` output stay ordinary Lingua source that re-parses and re-checks.

### Non-Goals

- Reflection. No operation reads a type's fields, variants, or bounds. `TypeExpr` has no `==` and no `Text` conversion.
- Types at runtime. There is no runtime type descriptor.
- Consts as type names. `const Money = type(Int at least 0)` does not make `Money` usable in an annotation. Write `type Money = Int at least 0`.
- Bounds computed from a parameter. A bound inside `type(...)` must fold where it is checked, as every bound does (`L060`). Text from `type_from_text` covers a bound that arrives as data.
- Generated aliases. A generative body still returns a record or a sum.
- User records or sums with a comptime-only field.
- A `TypeExpr` in a type position inside `quote`. A quoted binder is a fresh symbol, so a typed `let` or `const` in a splice is invisible to the caller, and no lingua1 expression contains a type a macro could usefully vary.

---

## Key Decisions

**Syntax: bare type names, and `type(...)` for compounds.** A bare `ident` that binds a type, in expression position, is a `TypeExpr`: `payload: Cents`, `field_type: Int`. No new grammar: `primary` already has `ident`, and lingua1 rejects a type name there today (`L020`, "`Cents` is a type, not a value"), so no legal program changes meaning. A compound type is `type(` `type-expr` `)`: `type(List<Line>)`, `type(Int in 1 through 100)`, `type(Result<Cents, ParseError>)`. `type` is a keyword that never starts an expression or a statement today, so the new primary is chosen on one token. Inside the parentheses the parser runs the existing `type-expr` production, so `<` `>` are type brackets and `in` / `through` are a bound, not a comparison or a `for`. `type(Cents)` is legal and means `Cents`. The formatter keeps either spelling as written. Rejected: bare compounds in expression position. `f(a < b, c > d)` versus `f(List<Line>)` needs unbounded lookahead or a turbofish, and [Alternatives Considered](lingua1.md#alternatives-considered) keeps `<` `>` free of that ambiguity on purpose. Rejected: parsing an argument as a type when its parameter is `TypeExpr`. The parser has no types, and `lingua fmt` stops after parse. Rejected: `quote(List<Line>)`. `quote(Cents)` would then be either an `Expr` or a `TypeExpr`. Rejected: `type(...)` even for a bare name. It is noise on the common case. Touches: `primary`, `cmp_first` in `src/parse/mod.rs`, unparse, `.ast`.

**`TypeExpr` is a separate prelude type; `Type` is unchanged.** `TypeExpr` is one resolved `type-expr`. `Type` is one record, one sum, or a module of those: a declaration body, with no name until a generative `type` or a `provide` gives it one. Neither converts to the other. `SumVariant(name: "Bundle", payload: sum_from_variants(...))` is `L020` (expected `TypeExpr`, found `Type`) at the argument, because lingua1 has no anonymous sums to put in a payload. To use a generated record or sum as a payload, declare it and name it. The name of a generated type, `Promo`, is a `TypeExpr` that denotes the nominal type, not its body. Rejected: widening `Type` to any type, as in Zig's single `type`. Lingua is nominal and has no anonymous records or sums, so a widened `Type` would need a check at evaluation that a payload is not a bare body, which is exactly the late error this design removes. It would also need a meaning for `return Cents` from a generative body. The name `TypeExpr` mirrors `Expr`: each is a comptime value of one node of the grammar. Touches: Prelude table, [Sorts of types](lingua1.md#sorts-of-types), `L020`.

**Resolution is lexical, at the use site.** A name in a `TypeExpr` resolves in the module where it is written, with the scope a written `type-expr` in that module has: its declarations, its imports, the prelude. A `TypeExpr` built in a helper module resolves in the helper's module, the same rule as an unquoted name in a [macro](lingua1.md#macros). The resolved value carries symbols, not spellings, so passing it to another module does not re-resolve it. Every code a written `type-expr` gets is reported at the name or the `type(...)` that caused it: unknown type `L011` (help lists the visible types), not a type `L020`, wrong type-argument count `L028`, a bound that does not fold `L060`, `L > U` `L024`, a bound on a base other than `Int` `L020`, `Expr`, `Type`, `TypeExpr`, `SumVariant`, or `RecordField` inside a type `L063`. A string literal where a `TypeExpr` is expected is `L020`, and the summary says to write the type itself. A literal does not adopt `TypeExpr`. Rejected: resolution at expansion, which is #46 and the reason for this issue. Rejected: resolution in the module that declares the generative type. That is dynamic scope, and a helper's names would change meaning with its caller. Touches: [Name resolution](lingua1.md#name-resolution), [Type text](lingua1.md#type-providers).

**Naming a type does not expand it; mutual references are legal.** Every generative `type Name` and every `provide Name` is a type symbol from the first pass, before any body runs (`generated_name` in `src/check/generative.rs`). A `TypeExpr` that names it takes that symbol and does not wait for or force its expansion. `Promo` may name `Offer` and `Offer` may name `Promo`, and a type may name itself; each is a recursive type, as written declarations are, not `L061`. No `TypeExpr` operation reads a type's structure, so naming a type never adds a comptime dependency. `L061` still applies to the dependencies that exist: a bound inside `type(...)` that reads a const, and the const and splice cycles lingua1 already has. The generated declaration is resolved and its names ensured when it is adopted, as a written one is, after its body has run. Rejected: resolving a type name through `resolve_type`, which ensures the generated type and so reports `L061` on any mutual pair. Touches: [Compilation pipeline](lingua1.md#compilation-pipeline) work items, `L061`.

**A generated declaration must name only types its module can see (`L079`).** A resolved `TypeExpr` may denote a type the declaring module does not import, when a helper module built it. lingua1 has no qualified paths, and `provided/<module>.lf` and `lingua expand` print a type by its name. Each name in a generated declaration must therefore resolve, in the declaring module, to the same symbol. Otherwise the declaration is `L079` at the generated name, one diagnostic per missing name, and its help is the import to add: `import Cents from "money"`. The prelude is always visible. Rejected: qualified names in expansion text (a lingua1 non-goal). Rejected: imports written into `provided/` (it is not a module, and the residue would differ from source). Rejected: printing the name and letting the cache re-resolve it (a different type or a late `L011`, at the wrong site). Touches: Diagnostics catalog, the `help:` list in [Goals](lingua1.md#goals), [Type providers](lingua1.md#type-providers).

**Comptime only, under `L063`.** `TypeExpr` is not a runtime type. Neither are `SumVariant` and `RecordField`, which now hold one. The comptime-only types are `Expr`, `Type`, `TypeExpr`, `SumVariant`, `RecordField`, and any `List` or `Result` of them. A bare type name or a `type(...)` in a runtime body is `L063` at that expression, and the enclosing expression reports nothing more. The rule for a function that returns `Expr` or `Type` extends to every comptime-only result type: its body is a comptime context, so `type(...)` and bare type names are legal there and `let` / `var` are `L062`, and calling it at runtime is `L063`. `Column` stays a runtime product. Rejected: runtime type values. The native runtime has no descriptors, and nothing in lingua1 would read one. Touches: `L063` wording, [Compile-time execution](lingua1.md#compile-time-execution), Prelude.

**`quote` and `unquote`: `type(...)` is the type quote.** `type(...)` builds a `TypeExpr` from `type-expr` syntax as `quote` builds an `Expr` from statement or expression syntax. Inside `type(...)`, `unquote(e)` with `e: TypeExpr` is a `type-atom`, so a helper can build `type(List<unquote(t)>)`. `unquote` of anything else there is `L020`. A bound on an `unquote` atom is `L020`, because the base is not known to be `Int`. An `unquote` atom outside `type(...)` parses and is `L066`, whose meaning widens to "`unquote` outside `quote` or `type(...)`". `quote(Cents)` is an `Expr` whose tree is the name `Cents`. Spliced into a runtime body it is `L063` at the splice, with no new rule. There is no `unquote` of a `TypeExpr` in a type position inside `quote`; see Non-Goals. Rejected: a prelude `list_of(t: TypeExpr) -> TypeExpr` and `result_of(...)`. Two functions where one existing keyword covers every constructor. Touches: `type-atom`, `L066`, `L020`.

**`provided/`, `lingua expand`, and `lingua pack` still print source.** A generated declaration prints each `TypeExpr` in the formatter's layout under the declaring module's spellings, which `L079` guarantees resolve to the same symbols. A bound prints as its folded integers: `type(Int in 1 through comptime next_pow2(100))` expands to `Int in 1 through 128`. The cache file is ordinary `type` declarations and holds no `TypeExpr`. A folded `const` whose value is a `TypeExpr` prints as written, as a `Type` or an `Expr` value does. `lingua pack` is unchanged. A generative body is typechecked even when the cache has its declaration, so a use-site error is reported on a cache hit; the cache skips only the effect and the evaluation. Touches: [Type providers](lingua1.md#type-providers), the `expand` paragraph in [API](lingua1.md#api--interface).

**Migration: the builders take `TypeExpr`, and text enters through `type_from_text`.** `SumVariant` becomes `name: Text`, `payload: TypeExpr`. `RecordField` becomes `name: Text`, `field_type: TypeExpr`; the field `type_text` is renamed, because `type_text: Cents` misreads and `type` is a keyword. `payload: Nothing` is a zero-payload variant, replacing `payload: ""`; a variant with a `Nothing` payload carries no information, so the builder does not produce one. Text from external data (a JSON document, a file, a catalog comment) becomes a type with `type_from_text(text: Text) -> TypeExpr`. It parses `text` as exactly one `type-expr`, as type text does today, or fails with `"bad type text"` (`L058`). Its names are not known until evaluation, so they resolve when the declaration is generated, in the declaring module, with today's codes at the generated name. The rule is one sentence: a name written in source resolves where it is written; a name that arrives as text resolves where the type is generated. `record_from_columns` is unchanged. `"bad payload type"` and `"bad field type"` leave the builders, since a `TypeExpr` is always one `type-expr`. Rejected: keeping text-taking builders beside new value-taking ones. It doubles the prelude surface and keeps two spellings for one thing. Rejected: string literals adopting `TypeExpr`. Two spellings again, and a model would keep writing the string. Rejected: dropping text entirely. A user converter for an external schema, or a bound that arrives as data, has no other way to make a type. Touches: Prelude table, [Type text](lingua1.md#type-providers), the `SumVariant` and field mappings, the `Promo` and `Offer` fixtures, [Alternatives Considered](lingua1.md#alternatives-considered).

---

## Proposed Design

### Grammar

Two productions change in [Normative Grammar](lingua1.md#normative-grammar). Nothing else does.

```text
primary =
    string
  | ...
  | quote-expr
  | unquote-expr
  | type-quote-expr
  | ident
  | "(" expr ")" .
type-quote-expr = "type" "(" type-expr ")" .
(* "type" never starts an expression or a statement elsewhere, so this
   alternative is chosen on that one token. The ordinary parenthesis rule
   skips newlines inside ( ); a newline inside < > is still L001. *)

type-atom = ident [ "<" type-expr { "," type-expr } [ "," ] ">" ]
          | unquote-expr .
(* An unquote-expr atom parses anywhere a type-atom does. Outside
   type-quote-expr it is L066. Its operand must be TypeExpr (L020). A
   type-bound on it is L020. *)
```

A bare type name stays the `ident` alternative of `primary`. The checker, not the parser, decides it is a `TypeExpr`, the way it already decides that a bare `ident` is a variant or a local.

A line that starts with `type` inside a block was `L001` before this change and stays `L001`: as a statement it is now an `expr-stmt` whose primary needs `(` and then a type, and `type X` fails at `X`. A well-formed `type(...)` statement is `L029`, because its type is not `Nothing`.

### Checking

`check(e, TypeExpr)` and `synth(e)` agree for these forms; neither depends on an expected type.

| Expression | In a comptime context | Elsewhere |
|---|---|---|
| `ident` bound to a type or a builtin type | `TypeExpr`, resolved as a written `type-atom` of that name, without expanding it | `L063` |
| `type(` `type-expr` `)` | `TypeExpr`, resolved as a written `type-expr`; bounds fold here | `L063` |
| `unquote(e)` as a `type-atom` | `e` checks against `TypeExpr` | `L066` outside `type(...)` |
| a string literal against `TypeExpr` | `L020` | `L020` |
| a `Type` against `TypeExpr` | `L020` | `L063` first |

Resolution reuses `resolve_type` in `src/check/decl.rs` with one difference: `Binding::Type(id)` yields `Type::Nominal(id)` and does not call `ensure`.

### Values

The interpreter's `TypeExpr` value is one of:

- **Resolved**: a `tir::Type`, with nominal types as symbol ids and bounds as integers. Every `TypeExpr` written in source is resolved.
- **Pending**: the formatted text of one `type-expr`. Only `type_from_text` makes one. A resolved value spliced with `unquote` into a `type(...)` stays resolved; a pending one makes the compound pending, as its text.

Example comparison of `TypeExpr` is structural, as for `Expr`: two resolved values are equal when they are the same type (same symbol, same bounds), two pending values when their text is equal, and a resolved value never equals a pending one. `SumVariant` and `RecordField` compare field by field under the same rule.

When a builder's `Type` is adopted as the declaration `Name` in module `m`, each resolved `TypeExpr` is printed with `m`'s spellings. A name `m` does not bind to the same symbol is `L079`. The printed text and each pending text then take the existing path: `provider::decl`, `resolve_decl`, and the cache, so a fresh expansion and a cached one are the same declaration by construction.

### Prelude

| Name | Signature | Effect | Notes |
|---|---|---|---|
| `TypeExpr` | comptime value of one `type-expr` | | not a runtime type (`L063`). A bare type name or `type(...)` |
| `SumVariant` | `name: Text`, `payload: TypeExpr` | | prelude product, comptime only. `payload: Nothing` is a zero-payload variant |
| `RecordField` | `name: Text`, `field_type: TypeExpr` | | prelude product, comptime only |
| `type_from_text` | `(text: Text) -> TypeExpr` | `pure` | one `type-expr` as text, or `fail "bad type text"`. Names resolve at expansion in the declaring module |

`sum_from_variants`, `record_from_fields`, and `record_from_columns` keep their signatures. Because each product's two fields now have distinct types, a positional `SumVariant("AmountOff", Cents)` is legal; the fixtures keep the names.

### Diagnostics

One new code, the next free one after `L078`. `L077` is reserved by [build.md](build.md#proposed-amendments-to-lingua1md).

| Code | Meaning |
|---|---|
| `L079` | A generated declaration names a type that its module cannot see under that name: not declared there, not imported, and not in the prelude, or bound there to a different type. One diagnostic per name. The span is the generated name. `help:` is the import that would make it visible |

Two catalog rows widen. `L063`: "`Expr`, `Type`, `TypeExpr`, `SumVariant`, or `RecordField` used as a runtime type, or in a type". `L066`: "`unquote` outside `quote` or `type(...)`".

### Stage dumps

`.ast`: `type(Cents)` is `(type-quote (named "Cents"))`. An `unquote` atom is `(unquote e)` in type position. A bare type name stays `(name "Cents")`.

`.tir`: a `TypeExpr` literal is `(type-expr <type>)`, and its type prints `type-expr-ast`, beside `type-ast` and `expr-ast`. A `List` or `Result` around an `unquote` atom is `(type-list e)` or `(type-result t e)`, whose operands are `TypeExpr` expressions.

### Worked examples

**The fixture, migrated.** `tests/providers/promo.lf` with values. `type(...)` is needed only for the bound.

```lingua
import Cents from "money"

type Promo
  pure
  comptime
    return sum_from_variants([
      SumVariant(name: "NoPromo", payload: Nothing),
      SumVariant(name: "PercentOff", payload: type(Int in 1 through 100)),
      SumVariant(name: "AmountOff", payload: Cents),
    ])
  end
end type Promo

type Offer
  pure
  comptime
    return record_from_fields([
      RecordField(name: "id", field_type: Int),
      RecordField(name: "price", field_type: Cents),
      RecordField(name: "quantity", field_type: type(Int in 1 through 100)),
      RecordField(name: "promo", field_type: Promo),
    ])
  end
end type Offer
```

`lingua expand` prints exactly the `Promo` and `Offer` fixtures in [Type providers](lingua1.md#type-providers), and the cache file is unchanged: `Promo`, a blank line, then `Offer`. `Offer` names `Promo` before `Promo`'s constructors exist; that is legal because naming does not expand.

**A typo is reported where it is written.** The same file with `payload: Cnets` on line 9:

```text
L011: unknown type `Cnets`
  --> shop.lf:9:46
   |
 9 |       SumVariant(name: "AmountOff", payload: Cnets),
   |                                              ^^^^^
   |
   = help: legal alternatives: ...
```

The help lists the module's visible types, as for a written field type. The body does not run. Before this design the same typo in `payload: "Cnets"` was `L011` at `shop.lf:3:6`, the name `Promo`, after the body has run.

**Mutual reference.** Each type names the other. Neither check waits on the other's expansion.

```lingua
import Cents from "money"

type Promo
  pure
  comptime
    return sum_from_variants([
      SumVariant(name: "NoPromo", payload: Nothing),
      SumVariant(name: "AmountOff", payload: Cents),
      SumVariant(name: "Bundle", payload: type(List<Offer>)),
    ])
  end
end type Promo

type Offer
  pure
  comptime
    return record_from_fields([
      RecordField(name: "price", field_type: Cents),
      RecordField(name: "promo", field_type: Promo),
    ])
  end
end type Offer
```

It expands to exactly:

```lingua
type Promo
  NoPromo
  AmountOff(Cents)
  Bundle(List<Offer>)
end type Promo

type Offer
  price: Cents
  promo: Promo
end type Offer
```

If the bare name `Offer` in `Promo`'s body resolved through `resolve_type` as written annotations do, it would ensure `Offer`, whose body would ensure `Promo`, which is on the stack: `L061`. The non-expanding resolution is what makes this legal.

**A helper module, and `L079`.** `promos.lf` builds variants for other modules. Its function returns a comptime-only type, so its body is a comptime context and a runtime call is `L063`.

```lingua
import Cents from "money"

fn amount_off(name: Text) -> SumVariant
  pure
  example "pays in cents"
    name: "AmountOff"
    -> SumVariant(name: "AmountOff", payload: Cents)
  end

  return SumVariant(name: name, payload: Cents)
end fn amount_off

fn list_field(name: Text, element: TypeExpr) -> RecordField
  pure
  example "a list of ints"
    name: "lines"
    element: Int
    -> RecordField(name: "lines", field_type: type(List<Int>))
  end

  return RecordField(name: name, field_type: type(List<unquote(element)>))
end fn list_field
```

`shop.lf` uses `amount_off` and does not import `Cents`:

```lingua
import amount_off from "promos"

type Promo
  pure
  comptime
    return sum_from_variants([
      SumVariant(name: "NoPromo", payload: Nothing),
      amount_off("AmountOff"),
    ])
  end
end type Promo
```

`Cents` resolved in `promos.lf`. `shop.lf` cannot print it:

```text
L079: `type Promo` names `Cents`, which shop.lf cannot see
  --> shop.lf:3:6
   |
 3 | type Promo
   |      ^^^^^
   |
   = help: import Cents from "money"
```

With `import Cents from "money"` added, `Promo` expands to `NoPromo` and `AmountOff(Cents)`.

**Text from external data.** A bound that arrives as data, which a `type(...)` cannot express because a bound must fold where it is checked:

```lingua
import Cents from "money"

type Offer
  reads fs
  comptime
    const cap = fs.read("max_quantity.txt") or fail "limits unavailable"
    return record_from_fields([
      RecordField(name: "price", field_type: Cents),
      RecordField(name: "quantity", field_type: type_from_text("Int in 1 through {trim(cap)}")),
    ])
  end
end type Offer
```

With `max_quantity.txt` holding `100`, `Offer` expands to the `price: Cents` and `quantity: Int in 1 through 100` fields. A file holding `100 crates` makes `type_from_text` fail with `"bad type text"`: `L058` at the call. A file holding `lots` parses, as a bound naming `lots`, and is `L011` at `Offer`. Text naming an unknown type, such as `"Cnets"`, is `L011` at `Offer`, as type text is today.

**Comptime only.** In a runtime function:

```lingua
fn main() -> Nothing
  pure
  let t = Cents
  return nothing
end fn main
```

`Cents` is `L063`: "`Cents` here is a `TypeExpr`, which only exists at compile time". `let v = amount_off("AmountOff")` in the same body is `L063` at the call.

---

## Alternatives Considered

Each decision above names what it rejected. Three cut across them.

**Keep type text as the only spelling (#46).** It needs no new construct and it is what `lingua expand` prints. It also reports every type error after the body runs, at the generated name, and a model writing `"Cents"` gets no help from the checker while it writes. #46 rejected a type-as-value spelling because no expression position named a type and `Type` was the wrong type for a payload. This design answers both: the expression position is a bare name or `type(...)`, and the payload type is the new `TypeExpr`.

**One `Type` for everything.** Zig's design. It fits a structural language with anonymous structs. In Lingua it would make "is this a nameable type?" a question for evaluation instead of `L020`.

**Generated types visible through their builder.** Resolving a helper's names in the caller, or importing them implicitly into the declaring module, would make the expansion text depend on hidden scope. `L079` keeps the printed declaration exactly what a person would have written.

---

## Amendments to lingua1.md

These are applied (#96).

1. **Prelude.** Add `TypeExpr` and `type_from_text`. Change `SumVariant` to `payload: TypeExpr` and `RecordField` to `field_type: TypeExpr`, both comptime only.
2. **Sorts of types.** Add `TypeExpr` beside `Expr` and `Type`, comptime only.
3. **Compile-time execution and Macros.** A function whose result type is comptime only has a comptime-context body, and a runtime call is `L063`. `type(...)` and bare type names are legal only in a comptime context. `unquote` is legal inside `type(...)`.
4. **Type providers.** Replace the Type text paragraph with the resolution rule above. Update the `SumVariant` and field mappings: `payload: Nothing` for no payload, drop `"bad payload type"` and `"bad field type"`. Migrate the `Promo` and `Offer` fixtures. A generative body is typechecked on a cache hit. Add `L079`.
5. **Normative Grammar.** `type-quote-expr` in `primary`, and the `unquote-expr` alternative of `type-atom`.
6. **Diagnostics.** Add `L079`, with `help:`, to the catalog and to the `help:` lists in Goals, Key Decisions, and Diagnostics. Widen `L063` and `L066`.
7. **Stage dumps.** The `type-quote` `.ast` head and the `.tir` `type-expr` form.
8. **Alternatives Considered.** Replace "Builders that name types some other way" with a pointer to this design.

---

## Open Questions

**Zero payload as `Nothing`.** A written `X(Nothing)` is legal and a builder cannot produce it. The alternative is a separate product or a sum of builder items, which costs a second constructor for the commonest variant.

**The `field_type` rename.** It breaks every `RecordField` call. Keeping `type_text` breaks nothing and misreads on every new call.

**Pending `type_from_text`.** One `TypeExpr` type with two resolution times is simpler to learn than two types, and it lets a value carry an error that surfaces only at expansion. A separate `TypeText` type would make the late resolution visible in signatures.

**Spliced types in `lingua expand`.** A macro's splice is printed in the caller, where its hygienic names may not be imported. `lingua expand` adds the import, or prints the call as written when the caller uses the spelling for something else (#145). `TypeExpr` does not enter a quote in this design, so it adds no case.

---

## Implementation Plan

Each step is one child issue and one PR, test first.

1. **Spec.** Done in #96. Apply [Amendments to lingua1.md](#amendments-to-lingua1md), with the fixtures above as the normative inputs and outputs.
2. **`TypeExpr` from bare names.** Done in #98. Prelude binding, `Type::TypeExprAst` in TIR, the interpreter value and its example equality, the `.tir` form. A bare type name in a comptime context resolves without `ensure`; elsewhere `L063`. Accepting and rejecting tests for each row of [Checking](#checking) that uses a bare name.
3. **`type(...)` and the `unquote` atom.** Done in #100. Parser, AST, `.ast` head, unparse and `lingua fmt` round trip, `L066` for a misplaced atom, `L020` for a bound on one. Checker folds bounds at the use site.
4. **Comptime-only results.** Done in #105. Extend `runtime_type` and the comptime-context rule to `TypeExpr`, `SumVariant`, `RecordField`, and functions that return them. Widen `L063` text.
5. **Builders take values.** Done in #106. `SumVariant.payload` and `RecordField.field_type` become `TypeExpr`, `Nothing` is no payload, the adopted declaration prints in the declaring module's spellings, `L079` with help. Typecheck generative bodies on a cache hit. Migrate `tests/providers/promo.lf` and add the mutual-reference and helper-module fixtures. `promo.expanded` must not change.
6. **`type_from_text`.** Done in #107. Pending values, `"bad type text"`, resolution at expansion with the #46 codes at the generated name.
