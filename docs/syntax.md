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

Supported expression operators are `+`, `-`, `*`, `/`, `%`, `**` (power), the
comparison operators, and the word operators `and`, `or`, and `not`. `and` and
`or` short-circuit. `**` is right-associative and binds tighter than unary
minus (`-2 ** 2` is `-4`); `%` is modulo. `^` is not a power operator.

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

Functions are declared at the top level. Their variables are local. A function
can read the top-level variables and module imports of the module in which it
is defined, but never another module's variables. Assigning a variable inside
a function creates or updates a function-local binding:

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

## Classes

Classes are declared at the top level. A class body contains `function`
declarations (methods) and optional constant attribute assignments:

    class Player:
        max_health = 100

        function init(self, name, health):
            self.name = name
            self.health = health

        function take_damage(self, amount):
            self.health = self.health - amount

        function get_health(self):
            return(self.health)

A class is instantiated by calling it as a function. The `init` method, if
defined, runs automatically with the new instance passed as `self`:

    player = Player("Alex", 100)
    player.take_damage(25)
    print(player.name)        # Alex
    print(player.get_health()) # 75

The first method parameter is conventionally named `self` and receives the
instance. Instance attributes are read and written through `self.attribute`.
Each instance maintains independent attribute storage; class attributes
declared in the class body are shared by all instances.

    class Counter:
        function init(self):
            self.count = 0

        function increment(self):
            self.count = self.count + 1
            return(self.count)

    a = Counter()
    b = Counter()
    a.increment()
    a.increment()
    # a.count == 2, b.count == 0

Missing attributes and methods produce runtime errors:

    print(player.unknown)   # error: no attribute 'unknown'
    player.unknown()        # error: no method 'unknown'

Calling a constructor with the wrong number of arguments produces an arity
error. Methods can raise exceptions that are caught by `try`/`catch`.

Classes work with functions, imports, collections, and exception handling.
See `examples/classes.nova` for a runnable example.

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

## Exceptions

Nova provides exception handling with `try`, `catch`, `finally`, and `raise`.
An exception is a runtime error that interrupts normal flow and transfers
control to the nearest matching handler.

Runtime errors such as division by zero, invalid type operations, invalid
indexing, missing dictionary keys, failed file access, invalid function
arguments, and explicitly raised errors can all be caught. Uncaught exceptions
still produce an error message and a non-successful exit code.

### try/catch

```nova
try:
    result = 10 / 0
catch error:
    print("An error occurred:")
    print(error)
```

The catch block runs only when an exception is raised inside the matching `try`
block. The catch variable (here `error`) is bound to a useful representation of
the error (its message) and is scoped to the catch block.

### Catch without a variable

```nova
try:
    risky_operation()
catch:
    print("Something went wrong.")
```

### Catch with a category

A catch clause may match only errors of a given category:

```nova
try:
    result = 10 / 0
catch "division_by_zero" as e:
    print("division by zero:", e)
catch error:
    print("other error:", error)
```

Only the nearest matching handler handles an exception; an error handled by an
inner catch does not propagate to an outer catch.

### finally

A `finally` block runs exactly once when leaving a `try`/`catch` construct,
whether the try block succeeds, throws a caught exception, throws an uncaught
exception, or returns from a function.

```nova
try:
    print("Starting operation")
catch error:
    print(error)
finally:
    print("Cleanup completed")
```

If the `finally` block itself raises while another exception is propagating,
the `finally` exception takes precedence.

### raise

```nova
raise "Something went wrong"
```

Errors can also carry a category:

```nova
function validate(value):
    if value < 0:
        raise "Value cannot be negative" as "validation_error"

    return value
```

Exceptions raised inside a function propagate through the call stack and can be
caught by an enclosing `try`/`catch`, including outside the function that
raised them.

### Limitations

Typed catches (`catch "category" as e`) rely on error-category strings and are
best-effort; general `catch error:` / `catch:` handlers match any error.
Process termination and unrecoverable internal failures are not converted into
ordinary catchable exceptions.

See `examples/exceptions/` for runnable examples.
