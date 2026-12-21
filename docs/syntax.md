# Nova Syntax Reference

Every Nova program ends with one top-level stop statement:

    print("Hello from Nova")
    stop

## Variables and expressions

Variables are dynamic and can change type when reassigned:

    score = 10
    score = "ten"
    total = 2 + 3 * 4
    active = score == "ten" and not false

Supported expression operators are `+`, `-`, `*`, `/`, the comparison
operators, and the word operators `and`, `or`, and `not`. `and` and `or`
short-circuit and return `Bool` values. The VM handles modulo and power
instructions supplied in bytecode, but `%` and `^` are not Nova source
operators and the compiler does not emit them.

Strings support `\n`, `\t`, `\r`, `\\`, `\"`, and `\'`. Unsupported
escapes and unescaped newlines produce lexer errors. Escapes decode once.

Integer arithmetic preserves `Int` and errors on overflow. Mixed numeric
operations return `Float`; division always returns `Float` and errors on zero.
Float literals and results must be finite. `int(Float)` truncates toward zero;
`int(String)` parses an integer string, and `float(String)` accepts only finite
numeric text.

The conversion functions each take one value:

    whole = int("12")
    ratio = float(3)
    label = str(true)
    enabled = bool([])

## Conditions

    if score > 90:
        print("A")
    elif score >= 70:
        print("B")
    else:
        print("Keep practicing")

## Loops

    loop:
        print("Runs until break")
        break

    loop.repeat 3, delay(0):
        print("Counted repetition")

    loop.repeat score < 10, 5:
        score += 1

    loop.repeat score < 10; 5, delay(0):
        score += 1

`loop.repeat` treats a Boolean expression as a condition and a numeric
expression as a repeat count. A maximum count and a delay are optional.
`break` exits the innermost active loop.

## Functions

Functions are declared at the top level. Their variables are local, and they
do not implicitly capture global variables:

    function add(a, b):
        return(a + b)

    answer = add(5, 10)

Functions may return multiple values:

    function pair():
        return(10, 20)

    first, second = pair()
    values = pair()

When multiple values are stored in one variable, Nova represents them as a
list.

## Collections

List and dictionary literals support nested indexing and mutation:

    items = [1, "two", true]
    settings = {"volume": 5, "active": true}
    first = items[0]
    items[1] = "changed"
    settings["volume"] += 1

List indexes are zero-based nonnegative integers and must refer to an existing
element. Reading a missing dictionary key is an error; assigning a missing key
adds it. Indexed assignments can target nested lists and dictionaries.
Dictionary keys can be any Nova value. Duplicate keys keep the last assigned
value, and dictionary equality ignores insertion order while comparing key and
value types strictly.

## Imports

`get module.path` loads a built-in library or a `.nova` source module. A source
module is resolved relative to the directory containing the importing file;
dots represent directories and the final name is the filename without its
`.nova` extension. For example, `get src.player` loads `src/player.nova` and
binds the namespace `player`. `get src.tools.math as math` binds `math`.

    get Math
    result = Math.sqrt(25)
    get src.player
    player.create()

`from module.path get name, other as renamed` imports selected exported
functions or top-level variables into the current scope:

    from Math get sqrt, pi
    from src.utilities.math_utils get square as sq
    print(sqrt(25), sq(4), pi)

Module top-level code executes once per canonical file path in a VM. The cache
is shared by nested imports, and same-named files in different directories are
separate modules. An import cycle produces an error with the dependency chain.
Imported variable values are copied into the importing scope; reassignment is
local to that binding. Module namespaces expose current exported values and
functions. Nova collection values use value semantics, so an exported list or
dictionary is copied when imported. Source functions run with the module's
own function table and imported bindings.

Assigning `player.health = 100` updates that exported module variable for later
namespace reads. A `from player get health` binding remains a local copy.

Relative imports may not escape the directory containing the entry-point
program. Absolute import paths are not part of the language syntax. Missing
files, exports, duplicate imported names, and cycles produce import errors.
See [the import example](../examples/imports.nova).

Built-in modules include `Math`, `Time`, `String`, `Collections`, and `UI`;
embedding hosts may register additional modules. `UI` opens native desktop
windows on Windows; see [the UI guide](ui.md) for its event loop and WebView2
requirement.

On Windows, `get Windows` imports nested native namespaces such as
`Windows.Process`, `Windows.Memory`, `Windows.Library`, `Windows.Native`,
`Windows.Registry`, `Windows.Window`, and `Windows.System`; see
[the standard library guide](standard_library.md) for supported calls and
platform limitations.
