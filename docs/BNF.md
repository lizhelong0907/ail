# AIL-2 syntax — EBNF

This is the normative grammar of the parser in `src/parser.rs` + `src/lexer.rs` (v0.1.0).
AIL-2 has **no statement blocks**: every line of a plan is either a `use`, a `type`, a node
assignment (`name [: contract] = expr`) or a bare expression (an anonymous node).

```ebnf
plan        = { newline } { item { newline } } [ item ] EOF ;
item        = use_decl | type_decl | node | bare_expr ;
use_decl    = "use" string [ "as" ident ] ;
type_decl   = "type" ident "=" type ;
node        = ident [ ":" type ] "=" expr ;
bare_expr   = expr ;                     (* becomes an anonymous node `_N` *)

(* ---------- types (contracts) ---------- *)
type        = type_atom { "|" type_atom } ;
type_atom   = "any" | "number" | "string" | "bytes" | "buffer" | "bool" | "nil"
            | "list" [ "<" type ">" ]
            | "map"  [ "<" type "," type ">" ]
            | "record" "{" [ record_field { "," record_field } [ "," ] ] "}"
            | "interface" "{" [ interface_member { "," interface_member } [ "," ] ] "}"
            | "fn" "(" [ type { "," type } ] ")" "=>" type
            | ident                        (* named type alias *)
            | type_atom "?" ;              (* optional, may repeat *)
record_field = ident ":" type ;
interface_member = record_field | ident ;   (* field or embedded interface name *)
(* interface fields must resolve to a fn(...) => ... type (E_STATIC otherwise).
   Embedded names must resolve to another interface and are flattened into the field union
   (same-name/same-contract fields merge; conflicts, cycles, non-interface embeds -> E_STATIC).
   There is no behavior/method inheritance. Function contracts match callable values with the
   same fixed arity at runtime; interface/record values are plain maps, extra fields are allowed. *)

(* ---------- expressions (lowest to highest precedence) ---------- *)
expr        = lambda | or ;
lambda      = ident "=>" expr
            | "(" [ ident { "," ident } ] ")" "=>" expr ;        (* sugar, lowest precedence *)
or          = and { "||" and } ;
and         = cmp { "&&" cmp } ;
cmp         = add { ("==" | "!=" | "<" | "<=" | ">" | ">=") add } ;
add         = mul { ("+" | "-") mul } ;
mul         = unary { ("*" | "/" | "%") unary } ;
unary       = ("!" | "-") unary | postfix ;
postfix     = primary { "(" [ expr { "," expr } ] ")"            (* call *)
                      | "[" expr "]" } ;                        (* index *)
primary     = int | float | string | "true" | "false" | "nil"
            | qualified_ident
            | "(" expr ")"
            | "[" [ expr { "," expr } ] "]"                     (* list literal *)
            | "{" [ map_entry { "," map_entry } [ "," ] ] "}"   (* map / record literal *)
            | "fn" "(" [ ident { "," ident } ] ")" "=>" expr     (* lambda *)
            | "let" ident "=" expr "in" expr                    (* local binding *)
            | "when" expr "{" { when_arm } "}"                  (* pattern dispatch, value *)
            | "?" "{" hole_body "}" ;                           (* hole *)
map_entry   = (ident | string) (":" | "=") expr ;
qualified_ident = ident { "::" ident } ;                        (* module alias::name *)

when_arm    = pattern [ "if" expr ] "=>" expr [ "," ] ;         (* commas optional *)
pattern     = "_" | "true" | "false" | "nil" | int | float | string
            | ident [ ":" type ]                               (* bind, optional type *)
            | "[" [ pattern { "," pattern } ] "]"
            | "{" [ pat_field { "," pat_field } ] "}" ;
pat_field   = (ident | string) ":" pattern ;

hole_body   = [ type ] { "," ( "hint" ":" string | "must" ":" expr ) } ;

(* ---------- lexical ---------- *)
ident       = letter { letter | digit | "_" } ;   (* "use"/"as"/"type"/"let"/"in"/"when"/"if"/
                                                     "fn"/"true"/"false"/"nil" are contextual *)
int         = digit { digit } ;
float       = digit { digit } [ "." digit { digit } ] [ ("e"|"E") ["+"|"-"] digit { digit } ] ;
string      = '"' { char | "\\" ( "n" | "t" | "r" | '"' | "\\" | any ) } '"' ;
newline     = "\n" ;
comment     = "#" { any char except newline } ;
```

## Notes

- **Newlines terminate items**; an expression never spans lines unless inside brackets/braces. Commas
  between call arguments, list items, map entries, pattern list items and `when` arms are optional
  (the parser skips stray commas).
- **`when` is an expression**: `when subject { pattern [if guard] => expr, … }`. Arms are tried in
  order; a guard failing continues to the next arm. No match is runtime `E_MATCH` (or `E_STATIC` when
  statically provable for literal/bool/nil subjects without a catch-all).
- **`loop_while(init, fn(state) => cond, fn(state) => body)`** is a builtin (not syntax); body returns
  the next state, `stop(v)` exits with `v`, `continue(v)` is the same as returning `v`, `nil` stops and
  returns the current state.
- **`let x = e in body`** is an expression binding; there are no `let` statements.
- **Operators** have no assignment/bitwise/ternary forms; `%` and `/` follow numeric runtime semantics
  (integer `%` by zero is `E_TYPE`, division produces float/int per runtime rules).
- `q::name` (qualified identifier) refers to a module imported with `use "mod" as q`.
- Contextual keywords (`use`, `as`, `type`, `in`, `let`, `when`, `if`, `fn`, `true`, `false`, `nil`)
  can otherwise be identifiers; `type`/`use` start declarations only when followed by the shapes shown.
- Comments run from `#` to end of line.
