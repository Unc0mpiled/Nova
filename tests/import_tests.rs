use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use nova::{compiler, lexer::Lexer, parser::Parser, vm::Vm};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Project(PathBuf);
impl Project {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "nova-import-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn run(
        &self,
        source: &str,
    ) -> Result<
        (
            Vec<String>,
            std::collections::HashMap<String, nova::value::Value>,
        ),
        String,
    > {
        let main = self.0.join("main.nova");
        fs::write(&main, source).unwrap();
        let tokens = Lexer::new(source).tokenize()?;
        let program = Parser::new(tokens).parse()?;
        let chunk = compiler::compile(&program)?;
        let mut vm = Vm::with_source_path(chunk, &main);
        vm.run().map_err(|error| error.to_string())?;
        Ok((vm.take_output(), vm.globals().clone()))
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn builtin_module_and_multiple_names_keep_existing_dispatch() {
    let p = Project::new();
    let (out, _) = p.run("get Math\nfrom Math get sqrt, pi as circle\nprint(Math.sqrt(25), sqrt(36), circle > 3)\nstop").unwrap();
    assert_eq!(out, ["5 6 true"]);
}

#[test]
fn duplicate_import_bindings_are_rejected() {
    let p = Project::new();
    let error = p
        .run("from Math get sqrt as value, pi as value\nstop")
        .unwrap_err();
    assert!(error.contains("duplicate imported name 'value'"));
}

#[test]
fn nested_source_modules_export_functions_and_variables() {
    let p = Project::new();
    p.write(
        "src/util/math_utils.nova",
        "pi_value = 3\nfunction square(x):\n    return x * x\nstop\n",
    );
    let (out, _) = p.run("get src.util.math_utils\nfrom src.util.math_utils get square, pi_value as p\nprint(math_utils.square(5), square(3), p)\nstop").unwrap();
    assert_eq!(out, ["25 9 3"]);
}

#[test]
fn get_file_and_from_folder_get_file_forms_work() {
    let p = Project::new();
    p.write("calc.nova", "function sqrt(x):\n    return x\nstop\n");
    p.write(
        "src/calc.nova",
        "function sqrt(x):\n    return x * x\nstop\n",
    );
    let (out, _) = p
        .run("get calc.nova\nfrom src get calc\nprint(calc.sqrt(3))\nstop")
        .unwrap();
    assert_eq!(out, ["9"]);
}

#[test]
fn module_namespaces_are_isolated_and_can_update_module_exports() {
    let p = Project::new();
    p.write("src/player.nova", "health = 20\nsecret = 9\nstop\n");
    let (out, globals) = p.run("get src.player\nfrom src.player get health\nplayer.health = 100\nprint(player.health, health)\nstop").unwrap();
    assert_eq!(out, ["100 20"]);
    assert!(!globals.contains_key("secret"));
}

#[test]
fn modules_execute_once_and_same_basenames_do_not_collide() {
    let p = Project::new();
    p.write("one/item.nova", "print(\"one\")\nvalue = 1\nstop\n");
    p.write("two/item.nova", "print(\"two\")\nvalue = 2\nstop\n");
    let (out, _) = p
        .run("get one.item\nget one.item\nget two.item\nprint(item.value)\nstop")
        .unwrap();
    assert_eq!(out, ["one", "two", "2"]);
}

#[test]
fn module_functions_use_module_imports_and_return_multiple_values() {
    let p = Project::new();
    p.write("src/constants.nova", "amount = 49\nstop\n");
    p.write("src/helper.nova", "get Math\nget constants\nbase = 10\nfunction pair(x):\n    return Math.sqrt(x), constants.amount\nfunction get_base():\n    return base\nstop\n");
    let (out, _) = p
        .run("from src.helper get pair, get_base\na, b = pair(49)\nprint(a, b, get_base())\nstop")
        .unwrap();
    assert_eq!(out, ["7 49 10"]);
}

#[test]
fn reports_missing_modules_exports_and_circular_import_chains() {
    let p = Project::new();
    let missing = p.run("get absent.module\nstop").unwrap_err();
    assert!(missing.contains("could not be found") && missing.contains("Searched:"));
    p.write("src/values.nova", "answer = 42\nstop\n");
    let missing_name = p.run("from src.values get nope\nstop").unwrap_err();
    assert!(missing_name.contains("does not export 'nope'"));
    p.write("src/a.nova", "get b\nstop\n");
    p.write("src/b.nova", "get a\nstop\n");
    let cycle = p.run("get src.a\nstop").unwrap_err();
    assert!(
        cycle.contains("circular import") && cycle.contains("a.nova") && cycle.contains("b.nova")
    );
}

#[test]
fn module_resolution_uses_importing_file_not_process_directory() {
    let p = Project::new();
    p.write(
        "pkg/main.nova",
        "from nested.settings get version\nprint(version)\nstop\n",
    );
    p.write("pkg/nested/settings.nova", "version = \"1.0\"\nstop\n");
    let source = fs::read_to_string(p.0.join("pkg/main.nova")).unwrap();
    let chunk = compiler::compile(
        &Parser::new(Lexer::new(&source).tokenize().unwrap())
            .parse()
            .unwrap(),
    )
    .unwrap();
    let mut vm = Vm::with_source_path(chunk, p.0.join("pkg/main.nova"));
    vm.run().unwrap();
    assert_eq!(vm.take_output(), ["1.0"]);
}

#[test]
fn module_functions_read_their_own_module_variables_but_not_other_modules() {
    let p = Project::new();
    p.write("secret.nova", "hidden = 7\nstop\n");
    p.write(
        "state.nova",
        "value = 1\nfunction read():\n    return value\nstop\n",
    );
    p.write("reader.nova", "function peek():\n    return hidden\nstop\n");
    let (out, _) = p
        .run("get state\nstate.value = 8\nprint(state.value, state.read())\nstop")
        .unwrap();
    assert_eq!(out, ["8 8"]);
    let error = p.run("get reader\nprint(reader.peek())\nstop").unwrap_err();
    assert!(
        error.contains("Undefined variable 'hidden'"),
        "unexpected error: {error}"
    );
}
