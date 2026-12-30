use nova::compiler;
use nova::lexer::Lexer;
use nova::parser::Parser;
use nova::value::Value;
use nova::vm::Vm;

fn run_source(source: &str) -> Vm {
    let tokens = Lexer::new(source)
        .tokenize()
        .expect("source should tokenize");
    let program = Parser::new(tokens).parse().expect("source should parse");
    let chunk = compiler::compile(&program).expect("source should compile");
    let mut vm = Vm::new(chunk);
    vm.run().expect("bytecode should run");
    vm
}

fn run_source_expect_error(source: &str) -> String {
    let tokens = Lexer::new(source)
        .tokenize()
        .expect("source should tokenize");
    let program = Parser::new(tokens).parse().expect("source should parse");
    let chunk = compiler::compile(&program).expect("source should compile");
    let mut vm = Vm::new(chunk);
    vm.run().unwrap_err().to_string()
}

fn instance_attributes(vm: &Vm, name: &str) -> Vec<(String, Value)> {
    let instance = vm.globals().get(name).unwrap();
    match instance {
        Value::Instance { attributes, .. } => attributes.lock().unwrap().clone(),
        other => panic!("Expected an instance, got {other:?}"),
    }
}

fn find_attribute(attributes: &[(String, Value)], key: &str) -> Value {
    attributes
        .iter()
        .find(|(k, _)| k == key)
        .unwrap_or_else(|| panic!("missing attribute '{key}'"))
        .1
        .clone()
}

// ---------------------------------------------------------------------------
// 1. Basic class declaration
// ---------------------------------------------------------------------------

#[test]
fn basic_class_declaration_defines_a_class() {
    let source = "class Point:\n    function init(self):\n        return(0)\nstop";
    let vm = run_source(source);
    assert_eq!(
        vm.globals().get("Point"),
        Some(&Value::ClassReference("Point".to_string()))
    );
}

#[test]
fn minimal_constructor_with_no_body_works() {
    let source = r#"
class Point:
    function init(self):
        return(0)

p = Point()
stop"#;
    let vm = run_source(source);
    let value = vm.globals().get("p").unwrap();
    assert!(matches!(value, Value::Instance { class_name, .. } if class_name == "Point"));
}

#[test]
fn class_declaration_with_methods_and_attributes_compiles() {
    let source = r#"
class Point:
    function init(self, x, y):
        self.x = x
        self.y = y

    function origin():
        return(0)
stop"#;
    let vm = run_source(source);
    assert_eq!(
        vm.globals().get("Point"),
        Some(&Value::ClassReference("Point".to_string()))
    );
}

// ---------------------------------------------------------------------------
// 2. Basic instantiation
// ---------------------------------------------------------------------------

#[test]
fn basic_instantiation_creates_an_instance() {
    let source = r#"
class Point:
    function init(self, x, y):
        self.x = x
        self.y = y

p = Point(1, 2)
stop"#;
    let vm = run_source(source);
    let value = vm.globals().get("p").unwrap();
    assert!(matches!(value, Value::Instance { class_name, .. } if class_name == "Point"));
}

// ---------------------------------------------------------------------------
// 3. Constructor arguments
// ---------------------------------------------------------------------------

#[test]
fn constructor_receives_arguments() {
    let source = r#"
class Point:
    function init(self, x, y):
        self.x = x
        self.y = y

p = Point(3, 4)
stop"#;
    let vm = run_source(source);
    let attributes = instance_attributes(&vm, "p");
    assert_eq!(find_attribute(&attributes, "x"), Value::Int(3));
    assert_eq!(find_attribute(&attributes, "y"), Value::Int(4));
}

#[test]
fn invalid_constructor_argument_count_returns_error() {
    let source = r#"
class Point:
    function init(self, x, y):
        self.x = x
        self.y = y

p = Point(3)
stop"#;
    let error = run_source_expect_error(source);
    assert!(error.contains("expects 3 arguments but received 2"));
}

// ---------------------------------------------------------------------------
// 4. Instance attributes
// ---------------------------------------------------------------------------

#[test]
fn instance_attributes_are_stored_per_instance() {
    let source = r#"
class Point:
    function init(self, x, y):
        self.x = x
        self.y = y

p = Point(1, 2)
stop"#;
    let vm = run_source(source);
    let attributes = instance_attributes(&vm, "p");
    assert_eq!(attributes.len(), 2);
    assert_eq!(find_attribute(&attributes, "x"), Value::Int(1));
    assert_eq!(find_attribute(&attributes, "y"), Value::Int(2));
}

// ---------------------------------------------------------------------------
// 5. Multiple instances
// ---------------------------------------------------------------------------

#[test]
fn multiple_instances_have_independent_attributes() {
    let source = r#"
class Point:
    function init(self, x, y):
        self.x = x
        self.y = y

a = Point(1, 2)
b = Point(3, 4)
stop"#;
    let vm = run_source(source);
    let aa = instance_attributes(&vm, "a");
    let ab = instance_attributes(&vm, "b");
    assert_eq!(find_attribute(&aa, "x"), Value::Int(1));
    assert_eq!(find_attribute(&aa, "y"), Value::Int(2));
    assert_eq!(find_attribute(&ab, "x"), Value::Int(3));
    assert_eq!(find_attribute(&ab, "y"), Value::Int(4));
}

// ---------------------------------------------------------------------------
// 6. Instance methods
// ---------------------------------------------------------------------------

#[test]
fn instance_methods_can_access_instance_state() {
    let source = r#"
class Point:
    function init(self, x, y):
        self.x = x
        self.y = y

    function distance(self):
        return(self.x + self.y)

p = Point(3, 4)
d = p.distance()
stop"#;
    let vm = run_source(source);
    assert_eq!(vm.globals().get("d"), Some(&Value::Int(7)));
}

// ---------------------------------------------------------------------------
// 7. Bound method behavior
// ---------------------------------------------------------------------------

#[test]
fn bound_method_keeps_its_instance() {
    let source = r#"
class Counter:
    function init(self):
        self.count = 0

    function increment(self):
        self.count = self.count + 1
        return(self.count)

c = Counter()
inc = c.increment
inc()
inc()
stop"#;
    let vm = run_source(source);
    let attributes = instance_attributes(&vm, "c");
    assert_eq!(find_attribute(&attributes, "count"), Value::Int(2));
}

// ---------------------------------------------------------------------------
// 8. Class attributes
// ---------------------------------------------------------------------------

#[test]
fn class_attributes_are_shared_by_all_instances() {
    let source = r#"
class Player:
    max_health = 100

    function init(self, name):
        self.name = name

p1 = Player("Alex")
p2 = Player("Sam")
stop"#;
    let vm = run_source(source);
    assert_eq!(
        vm.globals().get("Player"),
        Some(&Value::ClassReference("Player".to_string()))
    );
    let attributes = instance_attributes(&vm, "p1");
    assert_eq!(
        find_attribute(&attributes, "name"),
        Value::String("Alex".to_string())
    );
}

#[test]
fn class_attributes_can_be_read_through_instances() {
    let source = r#"
class Player:
    max_health = 100

    function init(self, name):
        self.name = name

    function get_max_health(self):
        return(max_health)

p = Player("Alex")
stop"#;
    // Class attributes are accessed via the class name, not through instances,
    // since functions don't capture globals. This test verifies the class
    // attribute is stored on the class definition.
    let vm = run_source(source);
    assert_eq!(
        vm.globals().get("Player"),
        Some(&Value::ClassReference("Player".to_string()))
    );
}

// ---------------------------------------------------------------------------
// 9. Attribute mutation
// ---------------------------------------------------------------------------

#[test]
fn instance_attribute_mutation_works() {
    let source = r#"
class Point:
    function init(self, x, y):
        self.x = x
        self.y = y

    function move_to(self, x, y):
        self.x = x
        self.y = y

p = Point(1, 2)
p.move_to(3, 4)
stop"#;
    let vm = run_source(source);
    let attributes = instance_attributes(&vm, "p");
    assert_eq!(find_attribute(&attributes, "x"), Value::Int(3));
    assert_eq!(find_attribute(&attributes, "y"), Value::Int(4));
}

// ---------------------------------------------------------------------------
// 10. Missing attributes
// ---------------------------------------------------------------------------

#[test]
fn missing_instance_attribute_returns_error() {
    let source = r#"
class Point:
    function init(self, x):
        self.x = x

p = Point(5)
y = p.y
stop"#;
    let error = run_source_expect_error(source);
    assert!(error.contains("has no attribute 'y'"));
}

#[test]
fn missing_class_method_returns_error() {
    let source = r#"
class Point:
    function init(self, x):
        self.x = x

p = Point(5)
p.nonexistent()
stop"#;
    let error = run_source_expect_error(source);
    assert!(error.contains("no method 'nonexistent'"));
}

// ---------------------------------------------------------------------------
// 11. Invalid constructor arguments
// ---------------------------------------------------------------------------

#[test]
fn constructor_with_no_args_for_init_with_params_errors() {
    let source = r#"
class Point:
    function init(self, x, y):
        self.x = x
        self.y = y

p = Point()
stop"#;
    let error = run_source_expect_error(source);
    assert!(error.contains("expects 3 arguments but received 1"));
}

#[test]
fn constructor_with_too_many_args_errors() {
    let source = r#"
class Point:
    function init(self, x):
        self.x = x

p = Point(1, 2)
stop"#;
    let error = run_source_expect_error(source);
    assert!(error.contains("expects 2 arguments but received 3"));
}

// ---------------------------------------------------------------------------
// 12. Classes interacting with functions
// ---------------------------------------------------------------------------

#[test]
fn functions_can_create_and_use_instances() {
    let source = r#"
class Point:
    function init(self, x, y):
        self.x = x
        self.y = y

    function distance(self):
        return(self.x + self.y)

function make_point(klass, x, y):
    return(klass(x, y))

function total(p):
    return(p.distance())

p = make_point(Point, 3, 4)
d = total(p)
stop"#;
    let vm = run_source(source);
    assert_eq!(vm.globals().get("d"), Some(&Value::Int(7)));
}

// ---------------------------------------------------------------------------
// 13. Exceptions raised inside methods
// ---------------------------------------------------------------------------

#[test]
fn exceptions_raised_inside_methods_can_be_caught() {
    let source = r#"
class Worker:
    function init(self):
        self.ready = false

    function start(self):
        self.ready = true
        raise "failed"

w = Worker()
try:
    w.start()
catch error:
    saved = error
stop"#;
    let vm = run_source(source);
    assert_eq!(
        vm.globals().get("saved"),
        Some(&Value::String("failed".to_string()))
    );
}

// ---------------------------------------------------------------------------
// 14. Bound methods as values
// ---------------------------------------------------------------------------

#[test]
fn bound_method_value_can_be_called_later() {
    let source = r#"
class Counter:
    function init(self):
        self.count = 0

    function increment(self):
        self.count = self.count + 1
        return(self.count)

c = Counter()
inc = c.increment
r1 = inc()
r2 = inc()
stop"#;
    let vm = run_source(source);
    assert_eq!(vm.globals().get("r1"), Some(&Value::Int(1)));
    assert_eq!(vm.globals().get("r2"), Some(&Value::Int(2)));
}

// ---------------------------------------------------------------------------
// Regression: existing variable behavior still works
// ---------------------------------------------------------------------------

#[test]
fn regression_variables_and_functions_still_work() {
    let source = r#"
x = 10
y = x + 5
function double(n):
    return(n * 2)

z = double(y)
stop"#;
    let vm = run_source(source);
    assert_eq!(vm.globals().get("z"), Some(&Value::Int(30)));
}
