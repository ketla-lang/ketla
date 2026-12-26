use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use ketla::{compile_project, compile_project_with_kdk};

const KDK_OBJECT: &str = include_str!("../kdk/ketla/lang/Object.ketla");
const KDK_CLASS: &str = include_str!("../kdk/ketla/lang/Class.ketla");

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct TestProject {
    root: PathBuf,
}

impl TestProject {
    fn new(label: &str, files: &[(&str, &str)]) -> Self {
        let base = std::env::temp_dir();
        fs::create_dir_all(&base).expect("create temp base");
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let root = base.join(format!("ketla-e2e-{label}-{}-{id}", std::process::id()));
        fs::create_dir_all(&root).expect("create test project");
        for (relative, contents) in files {
            let path = root.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("create parent directory");
            }
            fs::write(path, contents).expect("write test source");
        }
        Self { root }
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn compile(&self) -> Result<PathBuf, ketla::Error> {
        let output = self.root.join("program");
        compile_project(&self.root, &output)?;
        Ok(output)
    }

    fn run(&self) -> std::process::Output {
        let executable = self.compile().expect("compile test project");
        run_executable(&executable)
    }
}

impl Drop for TestProject {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn compile_error(label: &str, source: &str) -> String {
    let project = TestProject::new(label, &[("Main.ketla", source)]);
    project
        .compile()
        .expect_err("expected compilation to fail")
        .to_string()
}

fn project_error(label: &str, files: &[(&str, &str)]) -> String {
    let project = TestProject::new(label, files);
    project
        .compile()
        .expect_err("expected project discovery to fail")
        .to_string()
}

/// The native backend writes executables in-process. When several tests compile
/// and spawn programs in parallel, a child forked by another test can briefly
/// inherit the write descriptor used to build a different executable, making
/// `execve` return `ETXTBSY` even though no compiler logic is racy. Retry that
/// transient condition; all other spawn errors are real failures.
fn run_executable(executable: &Path) -> std::process::Output {
    for attempt in 0..100 {
        match Command::new(executable).output() {
            Ok(output) => return output,
            Err(error) if error.raw_os_error() == Some(26) && attempt + 1 < 100 => {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Err(error) => panic!(
                "run compiled test program `{}`: {error}",
                executable.display()
            ),
        }
    }
    unreachable!("the retry loop always returns or panics")
}

#[test]
fn hello_example_runs() {
    let scratch = TestProject::new("hello", &[]);
    let output = scratch.root().join("program");
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/hello");

    compile_project(&example, &output).expect("compile hello example");
    let result = run_executable(&output);

    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "Hello World\n");
}

#[test]
fn classes_example_runs() {
    let scratch = TestProject::new("classes-example", &[]);
    let output = scratch.root().join("program");
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/classes");

    compile_project(&example, &output).expect("compile classes example");
    let result = run_executable(&output);

    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "5\n10000\n6\n7\n");
}

#[test]
fn control_flow_and_strings_work() {
    let project = TestProject::new(
        "control-flow",
        &[(
            "Main.ketla",
            r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var i = 0
    while (i < 3) {
        OutputPrintStream.instance().println(i)
        i += 1
    }
    if (i == 3) {
        OutputPrintStream.instance().println("ok")
    }
    else {
        OutputPrintStream.instance().println("bad")
    }
    return 0
}
"#,
        )],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "0\n1\n2\nok\n");
}

#[test]
fn scalar_suffixes_arithmetic_and_printing_work() {
    let project = TestProject::new(
        "scalars",
        &[(
            "Main.ketla",
            r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var b = 10B
    var s = 300S
    var i = 1000I
    var l = 1000000L
    var f = 20F
    var d = 10D
    var t = true
    var text = "hi"
    OutputPrintStream.instance().println(b)
    OutputPrintStream.instance().println(s)
    OutputPrintStream.instance().println(i)
    OutputPrintStream.instance().println(l)
    OutputPrintStream.instance().println(f)
    OutputPrintStream.instance().println(d)
    OutputPrintStream.instance().println(t)
    OutputPrintStream.instance().println(text)
    OutputPrintStream.instance().println(text == "hi")
    OutputPrintStream.instance().println(-128B)
    OutputPrintStream.instance().println(7 % 3)
    OutputPrintStream.instance().println(10000000000L / 3L)
    OutputPrintStream.instance().println(10D / 4D)
    return 0
}
"#,
        )],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(
        String::from_utf8_lossy(&result.stdout),
        "10\n300\n1000\n1000000\n20\n10\ntrue\nhi\ntrue\n-128\n1\n3333333333\n2.5\n"
    );
}

#[test]
fn byte_literal_out_of_range_is_rejected() {
    let error = compile_error(
        "byte-range",
        r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    OutputPrintStream.instance().println(255B)
    return 0
}
"#,
    );
    assert!(error.contains("out of range for `byte`"), "{error}");
    assert!(error.contains("255"), "{error}");
}

#[test]
fn main_must_return_on_all_paths() {
    let error = compile_error(
        "missing-return",
        r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    OutputPrintStream.instance().println(1)
}
"#,
    );
    assert!(
        error.contains("main must return a `byte` on all paths"),
        "{error}"
    );
}

#[test]
fn conditions_must_be_bool() {
    let error = compile_error(
        "bool-condition",
        r#"byte main {
    var x = 0
    if (x) {
        return 0
    }
    return 1
}
"#,
    );
    assert!(error.contains("condition must have type `bool`"), "{error}");
}

#[test]
fn static_and_instance_members_are_strictly_separated() {
    let static_error = compile_error(
        "static-instance",
        r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    OutputPrintStream.println(1)
    return 0
}
"#,
    );
    assert!(
        static_error.contains("`println` is an instance method"),
        "{static_error}"
    );

    let instance_error = compile_error(
        "instance-static",
        r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var x = OutputPrintStream.instance()
    x.instance()
    return 0
}
"#,
    );
    assert!(
        instance_error.contains("`instance` is a static method"),
        "{instance_error}"
    );
}

#[test]
fn division_by_zero_reports_class_main_stack() {
    let project = TestProject::new(
        "division-by-zero",
        &[(
            "Main.ketla",
            r#"byte main {
    var x = 1
    x = x / 0
    return 0
}
"#,
        )],
    );

    let result = project.run();
    assert_eq!(result.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        stderr.contains("runtime error: division by zero"),
        "{stderr}"
    );
    assert!(stderr.contains("at Class Main (Main.ketla:"), "{stderr}");
}

#[test]
fn multiple_main_classes_are_listed() {
    let error = project_error(
        "multiple-main",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            ("app/Main.ketla", "byte main {\n    return 0\n}\n"),
        ],
    );
    assert!(error.contains("multiple Main classes found"), "{error}");
    assert!(error.contains("- Main"), "{error}");
    assert!(error.contains("- app.Main"), "{error}");
}

#[test]
fn project_without_main_is_rejected() {
    let error = project_error("no-main", &[("Other.ketla", "class {\n}\n")]);
    assert!(error.contains("no Main class found"), "{error}");
}

#[test]
fn m1_sample_class_supports_fields_methods_constructors_and_static_calls() {
    let project = TestProject::new(
        "m1-sample-class",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var s = Sample.new(5)
    OutputPrintStream.instance().println(s.get())
    OutputPrintStream.instance().println(s.function(0))
    OutputPrintStream.instance().println(s.function(5))
    OutputPrintStream.instance().println(Sample.make(7).get())
    return 0
}
"#,
            ),
            (
                "Sample.ketla",
                r#"class {
    prt fd inst int field

    pub stic me fn new(int i) init (me result) {
        result.field = i
        return result
    }

    pub inst int fn get() {
        return cuin.field
    }

    pub inst int fn function(int i) {
        if (i == 0) {
            return 10000I
        }
        while (i == 1000) {
            i += 1
        }
        return i + 1I;
    }

    pub stic Sample fn make(int i) {
        return Sample.new(i)
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "5\n10000\n6\n7\n");
}

#[test]
fn m1_cross_package_imports_class_fields_me_and_void_methods_work() {
    let project = TestProject::new(
        "m1-cross-package",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream
import lib.Point
import lib.Counter

byte main {
    var p = Point.new(3, 4)
    var c = Counter.new(p)
    c.bump()
    OutputPrintStream.instance().println(c.get())
    OutputPrintStream.instance().println(p.sum())
    OutputPrintStream.instance().println(c.same().get())
    c.noop()
    return 0
}
"#,
            ),
            (
                "lib/Point.ketla",
                r#"class {
    prt fd inst int x
    prt fd inst int y

    pub stic me fn new(int x, int y) init (me result) {
        result.x = x
        result.y = y
        return result
    }

    pub inst int fn sum() {
        return cuin.x + cuin.y
    }
}
"#,
            ),
            (
                "lib/Counter.ketla",
                r#"class {
    prt fd inst Point p
    prt fd inst int n

    pub stic me fn new(Point p) init (me result) {
        result.p = p
        result.n = 0
        return result
    }

    pub inst void fn bump() {
        cuin.n += 1
    }

    pub inst void fn noop() {
    }

    pub inst int fn get() {
        return cuin.n
    }

    pub inst me fn same() {
        return cuin
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "1\n7\n1\n");
}

#[test]
fn m1_constructor_initializes_fields_on_all_branches() {
    let project = TestProject::new(
        "m1-branch-init",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var a = A.new(0)
    OutputPrintStream.instance().println(a.get())
    return 0
}
"#,
            ),
            (
                "A.ketla",
                r#"class {
    prt fd inst int a
    prt fd inst int b

    pub stic me fn new(int v) init (me result) {
        if (v == 0) {
            result.a = 1
        } else {
            result.a = 2
        }
        result.b = 3
        return result
    }

    pub inst int fn get() {
        return cuin.a + cuin.b
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "4\n");
}

#[test]
fn m1_constructor_missing_field_is_rejected() {
    let error = project_error(
        "m1-missing-field",
        &[
            (
                "Main.ketla",
                r#"byte main {
    var a = A.new()
    return 0
}
"#,
            ),
            (
                "A.ketla",
                r#"class {
    prt fd inst int a
    prt fd inst int b

    pub stic me fn new() init (me result) {
        result.a = 1
        return result
    }
}
"#,
            ),
        ],
    );
    assert!(
        error.contains("constructor must initialize every field before returning; missing: b"),
        "{error}"
    );
}

#[test]
fn m1_constructor_must_return_its_result_parameter() {
    let error = project_error(
        "m1-constructor-return",
        &[
            (
                "Main.ketla",
                r#"byte main {
    var a = A.new()
    return 0
}
"#,
            ),
            (
                "A.ketla",
                r#"class {
    prt fd inst int x

    pub stic me fn new() init (me result) {
        result.x = 1
        return B.new()
    }
}
"#,
            ),
            (
                "B.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }
}
"#,
            ),
        ],
    );
    assert!(
        error.contains("a constructor must return the compiler-provided result parameter"),
        "{error}"
    );
}

#[test]
fn m1_public_field_can_be_assigned_from_main() {
    let project = TestProject::new(
        "m1-public-field",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var b = Box.new(1, 2)
    b.x = 9
    OutputPrintStream.instance().println(b.x)
    OutputPrintStream.instance().println(b.get_y())
    return 0
}
"#,
            ),
            (
                "Box.ketla",
                r#"class {
    pub fd inst int x
    prt fd inst int y

    pub stic me fn new(int x, int y) init (me result) {
        result.x = x
        result.y = y
        return result
    }

    pub inst int fn get_y() {
        return cuin.y
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "9\n2\n");
}

#[test]
fn m1_private_field_and_method_are_not_accessible_from_main() {
    let field_error = project_error(
        "m1-private-field",
        &[
            (
                "Main.ketla",
                r#"byte main {
    var a = A.new()
    return a.x
}
"#,
            ),
            (
                "A.ketla",
                r#"class {
    prt fd inst int x

    pub stic me fn new() init (me result) {
        result.x = 1
        return result
    }
}
"#,
            ),
        ],
    );
    assert!(
        field_error.contains("field `x` is private in class `A`"),
        "{field_error}"
    );

    let method_error = project_error(
        "m1-private-method",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var a = A.new()
    OutputPrintStream.instance().println(a.hidden())
    return 0
}
"#,
            ),
            (
                "A.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }

    prt inst int fn hidden() {
        return 1
    }
}
"#,
            ),
        ],
    );
    assert!(
        method_error.contains("method `hidden` is private in class `A`"),
        "{method_error}"
    );
}

#[test]
fn m1_private_constructor_and_factory_method() {
    let class_source = r#"class {
    prt fd inst int n

    prt stic me fn new(int n) init (me result) {
        result.n = n
        return result
    }

    pub stic me fn make(int n) {
        return Counter.new(n)
    }

    pub inst int fn get() {
        return cuin.n
    }
}
"#;

    let project = TestProject::new(
        "m1-private-ctor-ok",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var c = Counter.make(3)
    OutputPrintStream.instance().println(c.get())
    return 0
}
"#,
            ),
            ("Counter.ketla", class_source),
        ],
    );
    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "3\n");

    let error = project_error(
        "m1-private-ctor-bad",
        &[
            (
                "Main.ketla",
                r#"byte main {
    var c = Counter.new(3)
    return 0
}
"#,
            ),
            ("Counter.ketla", class_source),
        ],
    );
    assert!(
        error.contains("constructor of `Counter` is private"),
        "{error}"
    );
}

#[test]
fn m1_user_class_static_and_instance_members_are_strictly_separated() {
    let class_source = r#"class {
    prt fd inst int x

    pub stic me fn new() init (me result) {
        result.x = 1
        return result
    }

    pub inst int fn get() {
        return cuin.x
    }

    pub stic int fn static_value() {
        return 2
    }
}
"#;

    let instance_via_class = project_error(
        "m1-instance-via-class",
        &[
            (
                "Main.ketla",
                r#"byte main {
    var x = A.get()
    return 0
}
"#,
            ),
            ("A.ketla", class_source),
        ],
    );
    assert!(
        instance_via_class.contains("method `get` is an instance method; call it on an instance"),
        "{instance_via_class}"
    );

    let static_via_instance = project_error(
        "m1-static-via-instance",
        &[
            (
                "Main.ketla",
                r#"byte main {
    var a = A.new()
    var x = a.static_value()
    return 0
}
"#,
            ),
            ("A.ketla", class_source),
        ],
    );
    assert!(
        static_via_instance
            .contains("method `static_value` is a static method; call it on the class name"),
        "{static_via_instance}"
    );

    let constructor_via_instance = project_error(
        "m1-ctor-via-instance",
        &[
            (
                "Main.ketla",
                r#"byte main {
    var a = A.new()
    var b = a.new()
    return 0
}
"#,
            ),
            ("A.ketla", class_source),
        ],
    );
    assert!(
        constructor_via_instance
            .contains("`new` is a static constructor; call it on the class name"),
        "{constructor_via_instance}"
    );
}

#[test]
fn m1_cuin_is_only_allowed_in_instance_methods() {
    let static_error = project_error(
        "m1-cuin-static",
        &[
            (
                "Main.ketla",
                r#"byte main {
    var x = A.bad()
    return 0
}
"#,
            ),
            (
                "A.ketla",
                r#"class {
    pub stic int fn bad() {
        return cuin
    }
}
"#,
            ),
        ],
    );
    assert!(
        static_error.contains("`cuin` is only valid in an instance method"),
        "{static_error}"
    );

    let constructor_error = project_error(
        "m1-cuin-constructor",
        &[
            (
                "Main.ketla",
                r#"byte main {
    var a = A.new()
    return 0
}
"#,
            ),
            (
                "A.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        var x = cuin
        return result
    }
}
"#,
            ),
        ],
    );
    assert!(
        constructor_error.contains("`cuin` is only valid in an instance method"),
        "{constructor_error}"
    );
}

#[test]
fn m1_method_return_rules_are_enforced() {
    let missing = project_error(
        "m1-missing-method-return",
        &[
            (
                "Main.ketla",
                r#"byte main {
    return 0
}
"#,
            ),
            (
                "A.ketla",
                r#"class {
    pub inst int fn f() {
        var x = 1
    }
}
"#,
            ),
        ],
    );
    assert!(
        missing.contains("method `f` must return a value on all paths"),
        "{missing}"
    );

    let void = project_error(
        "m1-void-return-value",
        &[
            (
                "Main.ketla",
                r#"byte main {
    return 0
}
"#,
            ),
            (
                "A.ketla",
                r#"class {
    pub inst void fn f() {
        return 1
    }
}
"#,
            ),
        ],
    );
    assert!(
        void.contains("a `void` method cannot return a value"),
        "{void}"
    );

    let constructor = project_error(
        "m1-wrong-constructor-type",
        &[
            (
                "Main.ketla",
                r#"byte main {
    var a = A.new()
    return 0
}
"#,
            ),
            (
                "A.ketla",
                r#"class {
    pub stic int fn new() init (me result) {
        return 0
    }
}
"#,
            ),
        ],
    );
    assert!(
        constructor.contains("a constructor must return its own class"),
        "{constructor}"
    );
}

#[test]
fn m1_me_is_only_valid_inside_classes() {
    let error = compile_error(
        "m1-me-main",
        r#"byte main {
    me x = 1
    return 0
}
"#,
    );
    assert!(
        error.contains("`me` is only valid inside a class"),
        "{error}"
    );
}

#[test]
fn m1_recursive_instance_methods_work() {
    let project = TestProject::new(
        "m1-recursion",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var r = Rec.new()
    OutputPrintStream.instance().println(r.fact(5))
    return 0
}
"#,
            ),
            (
                "Rec.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }

    pub inst int fn fact(int n) {
        if (n <= 1) {
            return 1
        }
        return n * cuin.fact(n - 1)
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "120\n");
}

#[test]
fn m1_implicit_constructor_for_fieldless_class() {
    let project = TestProject::new(
        "m1-implicit-ctor",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var e = Empty.new()
    e.noop()
    OutputPrintStream.instance().println(Empty.answer())
    return 0
}
"#,
            ),
            (
                "Empty.ketla",
                r#"class {
    pub stic int fn answer() {
        return 42
    }

    pub inst void fn noop() {
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "42\n");
}

#[test]
fn m1_class_files_require_classes_and_main_files_require_main() {
    let helper_error = project_error(
        "m1-helper-main",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            ("Helper.ketla", "byte main {\n    return 0\n}\n"),
        ],
    );
    assert!(
        helper_error.contains(
            "only the Main file may contain a byte main block; a class file must contain a class block"
        ),
        "{helper_error}"
    );

    let main_error = project_error("m1-main-class", &[("Main.ketla", "class {\n}\n")]);
    assert!(
        main_error.contains("the Main file must contain a byte main block"),
        "{main_error}"
    );
}

#[test]
fn m1_missing_instance_constructors_are_rejected() {
    let missing_constructor = project_error(
        "m1-missing-ctor",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "A.ketla",
                r#"class {
    prt fd inst int x
}
"#,
            ),
        ],
    );
    assert!(
        missing_constructor
            .contains("a class with instance fields must declare a constructor `new`"),
        "{missing_constructor}"
    );
}

#[test]
fn m1_invalid_class_names_and_reserved_packages_are_rejected() {
    let invalid_name = project_error(
        "m1-invalid-class-name",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            ("foo-bar.ketla", "class {\n}\n"),
        ],
    );
    assert!(
        invalid_name.contains("invalid class name `foo-bar`"),
        "{invalid_name}"
    );

    let reserved_package = project_error(
        "m1-reserved-package",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            ("ketla/Foo.ketla", "class {\n}\n"),
        ],
    );
    assert!(
        reserved_package.contains("package `ketla` is reserved for the standard library"),
        "{reserved_package}"
    );

    let keyword_package = project_error(
        "m1-keyword-package",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            ("for/Foo.ketla", "class {\n}\n"),
        ],
    );
    assert!(
        keyword_package.contains("invalid package name `for`"),
        "{keyword_package}"
    );
}

#[test]
fn m1_imports_must_resolve_and_must_not_confuse_or_duplicate_names() {
    let unresolved = compile_error(
        "m1-unresolved-import",
        r#"import nope.Missing

byte main {
    return 0
}
"#,
    );
    assert!(
        unresolved.contains("unresolved import `nope.Missing`"),
        "{unresolved}"
    );

    let conflict = project_error(
        "m1-import-conflict",
        &[
            (
                "Main.ketla",
                r#"import a.Util

byte main {
    var u = Util.new(1)
    return 0
}
"#,
            ),
            ("Util.ketla", "class {\n}\n"),
            (
                "a/Util.ketla",
                r#"class {
    pub stic me fn new(int n) init (me result) {
        return result
    }
}
"#,
            ),
        ],
    );
    assert!(
        conflict.contains("import `Util` conflicts with class `Util` in this package"),
        "{conflict}"
    );

    let duplicate = compile_error(
        "m1-duplicate-import",
        r#"import ketla.std.sys.io.OutputPrintStream
import ketla.std.sys.io.OutputPrintStream

byte main {
    return 0
}
"#,
    );
    assert!(
        duplicate.contains("duplicate import of `OutputPrintStream`"),
        "{duplicate}"
    );
}

#[test]
fn m1_same_simple_class_name_in_different_packages() {
    let project = TestProject::new(
        "m1-same-simple-name",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream
import a.Util

byte main {
    var u = Util.new(7)
    OutputPrintStream.instance().println(u.get())
    return 0
}
"#,
            ),
            (
                "a/Util.ketla",
                r#"class {
    prt fd inst int n

    pub stic me fn new(int n) init (me result) {
        result.n = n
        return result
    }

    pub inst int fn get() {
        return cuin.n
    }
}
"#,
            ),
            (
                "b/Util.ketla",
                r#"class {
    pub stic me fn new(int n) init (me result) {
        return result
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "7\n");
}

#[test]
fn m1_duplicate_or_conflicting_members_are_rejected() {
    let field_method = project_error(
        "m1-member-conflict",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "A.ketla",
                r#"class {
    prt fd inst int x

    pub inst int fn x() {
        return 1
    }
}
"#,
            ),
        ],
    );
    assert!(
        field_method.contains("member `x` is declared more than once"),
        "{field_method}"
    );

    let duplicate_constructor = project_error(
        "m1-duplicate-ctor",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "A.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }

    pub stic me fn new() init (me result) {
        return result
    }
}
"#,
            ),
        ],
    );
    assert!(
        duplicate_constructor.contains("member `new` is declared more than once"),
        "{duplicate_constructor}"
    );
}

#[test]
fn m1_builtin_class_can_be_a_field_and_parameter() {
    let project = TestProject::new(
        "m1-builtin-field",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var logger = Logger.new(OutputPrintStream.instance())
    logger.say(123)
    return 0
}
"#,
            ),
            (
                "Logger.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

class {
    prt fd inst OutputPrintStream out

    pub stic me fn new(OutputPrintStream out) init (me result) {
        result.out = out
        return result
    }

    pub inst void fn say(int value) {
        cuin.out.println(value)
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "123\n");
}

#[test]
fn m1_method_runtime_errors_include_class_and_method_frames() {
    let project = TestProject::new(
        "m1-method-stack",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var s = Sample.new()
    OutputPrintStream.instance().println(s.fail())
    return 0
}
"#,
            ),
            (
                "Sample.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }

    pub inst int fn fail() {
        var x = 1
        return x / 0
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert_eq!(result.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        stderr.contains("runtime error: division by zero"),
        "{stderr}"
    );
    assert!(
        stderr.contains("at Class Sample.fail (Sample.ketla:"),
        "{stderr}"
    );
    assert!(stderr.contains("at Class Main (Main.ketla)"), "{stderr}");
}

#[test]
fn m1_constructor_runtime_errors_include_constructor_frame() {
    let project = TestProject::new(
        "m1-constructor-stack",
        &[
            (
                "Main.ketla",
                r#"byte main {
    var s = Sample.new()
    return 0
}
"#,
            ),
            (
                "Sample.ketla",
                r#"class {
    prt fd inst int x

    pub stic me fn new() init (me result) {
        result.x = 1 / 0
        return result
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert_eq!(result.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        stderr.contains("runtime error: division by zero"),
        "{stderr}"
    );
    assert!(
        stderr.contains("at Class Sample.new (Sample.ketla:"),
        "{stderr}"
    );
    assert!(stderr.contains("at Class Main (Main.ketla)"), "{stderr}");
}

#[test]
fn m1_scalar_class_fields_and_custom_init_parameter_name_work() {
    let project = TestProject::new(
        "m1-scalar-fields",
        &[
            (
                "Main.ketla",
                r#"byte main {
    var m = Mixed.new(7, 2.5D, true, "ok")
    m.show()
    return 0
}
"#,
            ),
            (
                "Mixed.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

class {
    prt fd inst int i
    prt fd inst double d
    prt fd inst bool b
    prt fd inst str s

    pub stic me fn new(int i, double d, bool b, str s) init (me self) {
        self.i = i
        self.d = d
        self.b = b
        self.s = s
        return self
    }

    pub inst void fn show() {
        OutputPrintStream.instance().println(cuin.i)
        OutputPrintStream.instance().println(cuin.d)
        OutputPrintStream.instance().println(cuin.b)
        OutputPrintStream.instance().println(cuin.s)
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(
        String::from_utf8_lossy(&result.stdout),
        "7\n2.5\ntrue\nok\n"
    );
}

#[test]
fn m1_constructor_early_return_paths_are_checked() {
    let project = TestProject::new(
        "m1-early-return",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var a = A.new(0)
    OutputPrintStream.instance().println(a.get())
    var b = A.new(1)
    OutputPrintStream.instance().println(b.get())
    return 0
}
"#,
            ),
            (
                "A.ketla",
                r#"class {
    prt fd inst int a
    prt fd inst int b

    pub stic me fn new(int v) init (me result) {
        if (v == 0) {
            result.a = 1
            result.b = 2
            return result
        }
        result.a = 3
        result.b = 4
        return result
    }

    pub inst int fn get() {
        return cuin.a + cuin.b
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "3\n7\n");
}

#[test]
fn m1_main_in_package_uses_same_package_classes() {
    let project = TestProject::new(
        "m1-main-package",
        &[
            (
                "app/Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var u = Util.new(11)
    OutputPrintStream.instance().println(u.get())
    return 0
}
"#,
            ),
            (
                "app/Util.ketla",
                r#"class {
    prt fd inst int n

    pub stic me fn new(int n) init (me result) {
        result.n = n
        return result
    }

    pub inst int fn get() {
        return cuin.n
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "11\n");
}

#[test]
fn m2_inheritance_virtual_dispatch_and_super_methods_work() {
    let project = TestProject::new(
        "m2-inheritance",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var c = Child.new(5)
    OutputPrintStream.instance().println(c.get())
    OutputPrintStream.instance().println(c.twice())
    Base b = Base.new(7)
    OutputPrintStream.instance().println(b.value())
    Base pc = Child2.new(9)
    OutputPrintStream.instance().println(pc.value())
    OutputPrintStream.instance().println(Child.new(9).value())
    return 0
}
"#,
            ),
            (
                "Base.ketla",
                r#"class {
    prt fd inst int x

    pub stic me fn new(int x) init (me result) {
        result.x = x
        return result
    }

    pub inst int fn get() {
        return cuin.x
    }

    pub inst int fn value() {
        return 1
    }

    pub inst int fn twice() {
        return cuin.get() * 2
    }
}
"#,
            ),
            (
                "Child.ketla",
                r#"class inherit Base {
    pub stic me fn new(int x) init (me result) {
        super.new(x)
        return result
    }

    pub inst int fn value() {
        return 2
    }
}
"#,
            ),
            (
                "Child2.ketla",
                r#"class inherit Base {
    pub stic me fn new(int x) init (me result) {
        super.new(x)
        return result
    }

    pub inst int fn value() {
        return super.value() + 10
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "5\n10\n1\n11\n2\n");
}

#[test]
fn m2_abstract_classes_and_abstract_methods() {
    let project = TestProject::new(
        "m2-abstract",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    Shape s = Rect.new(3)
    OutputPrintStream.instance().println(s.area())
    return 0
}
"#,
            ),
            (
                "Shape.ketla",
                r#"abs class {
    pub inst int fn area();
}
"#,
            ),
            (
                "Rect.ketla",
                r#"class inherit Shape {
    prt fd inst int w

    pub stic me fn new(int w) init (me result) {
        super.new()
        result.w = w
        return result
    }

    pub inst int fn area() {
        return cuin.w * cuin.w
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "9\n");

    let instantiate = project_error(
        "m2-abstract-new",
        &[
            (
                "Main.ketla",
                r#"byte main {
    var s = Shape.new()
    return 0
}
"#,
            ),
            (
                "Shape.ketla",
                r#"abs class {
    pub inst int fn area();
}
"#,
            ),
        ],
    );
    assert!(
        instantiate.contains("abstract class `Shape` cannot be instantiated"),
        "{instantiate}"
    );

    let missing = project_error(
        "m2-abstract-missing",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "Abs.ketla",
                r#"abs class {
    pub inst int fn value();
}
"#,
            ),
            (
                "Bad.ketla",
                r#"class inherit Abs {
}
"#,
            ),
        ],
    );
    assert!(
        missing.contains("must implement abstract method `value`"),
        "{missing}"
    );

    let interface_new = project_error(
        "m2-interface-new",
        &[
            (
                "Main.ketla",
                r#"byte main {
    var i = I.new()
    return 0
}
"#,
            ),
            (
                "I.ketla",
                r#"interface {
    int fn value()
}
"#,
            ),
        ],
    );
    assert!(
        interface_new.contains("interface `I` cannot be instantiated"),
        "{interface_new}"
    );
}

#[test]
fn m2_protected_members_are_available_only_to_subclasses() {
    let success = TestProject::new(
        "m2-protected-ok",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var c = Child.new(4)
    OutputPrintStream.instance().println(c.more())
    return 0
}
"#,
            ),
            (
                "Base.ketla",
                r#"class {
    svi fd inst int x

    pub stic me fn new(int x) init (me result) {
        result.x = x
        return result
    }

    svi inst int fn helper() {
        return cuin.x + 1
    }
}
"#,
            ),
            (
                "Child.ketla",
                r#"class inherit Base {
    pub stic me fn new(int x) init (me result) {
        super.new(x)
        return result
    }

    pub inst int fn more() {
        return cuin.x + cuin.helper()
    }
}
"#,
            ),
        ],
    );
    let result = success.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "9\n");

    let protected_from_main = project_error(
        "m2-protected-main",
        &[
            (
                "Main.ketla",
                r#"byte main {
    var a = A.new()
    return a.x
}
"#,
            ),
            (
                "A.ketla",
                r#"class {
    svi fd inst int x

    pub stic me fn new() init (me result) {
        result.x = 1
        return result
    }
}
"#,
            ),
        ],
    );
    assert!(
        protected_from_main.contains("field `x` is protected in class `A`"),
        "{protected_from_main}"
    );

    let private_from_child = project_error(
        "m2-private-child",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "Base.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }

    prt inst int fn secret() {
        return 9
    }
}
"#,
            ),
            (
                "Child.ketla",
                r#"class inherit Base {
    pub inst int fn bad() {
        return cuin.secret()
    }
}
"#,
            ),
        ],
    );
    assert!(
        private_from_child.contains("method `secret` is private in class `Base`"),
        "{private_from_child}"
    );
}

#[test]
fn m2_interfaces_dispatch_and_abstract_base_implementations_work() {
    let project = TestProject::new(
        "m2-interfaces",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    A a = Impl.new(2)
    B b = Impl.new(3)
    OutputPrintStream.instance().println(a.a())
    OutputPrintStream.instance().println(b.b())
    Abs a2 = Impl.new(4)
    OutputPrintStream.instance().println(a2.a())
    return 0
}
"#,
            ),
            (
                "A.ketla",
                r#"interface {
    int fn a()
}
"#,
            ),
            (
                "B.ketla",
                r#"interface {
    int fn b()
}
"#,
            ),
            (
                "Abs.ketla",
                r#"abs class impl A {
    pub inst int fn a();
}
"#,
            ),
            (
                "Impl.ketla",
                r#"class inherit Abs impl B {
    prt fd inst int x

    pub stic me fn new(int x) init (me result) {
        super.new()
        result.x = x
        return result
    }

    pub inst int fn a() {
        return cuin.x
    }

    pub inst int fn b() {
        return cuin.x * 2
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "2\n6\n4\n");

    let missing = project_error(
        "m2-interface-missing",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "I.ketla",
                r#"interface {
    int fn value()
}
"#,
            ),
            ("Bad.ketla", "class impl I {\n}\n"),
        ],
    );
    assert!(
        missing.contains("does not implement interface method `value`"),
        "{missing}"
    );

    let non_public = project_error(
        "m2-interface-nonpublic",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "I.ketla",
                r#"interface {
    int fn value()
}
"#,
            ),
            (
                "Bad.ketla",
                r#"class impl I {
    prt inst int fn value() {
        return 1
    }
}
"#,
            ),
        ],
    );
    assert!(
        non_public.contains("interface method `value` must be public"),
        "{non_public}"
    );
}

#[test]
fn m2_interface_typed_fields_parameters_and_returns_work() {
    let project = TestProject::new(
        "m2-interface-types",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    I i = Item.new(7)
    Holder h = Holder.new(i)
    OutputPrintStream.instance().println(h.run())
    OutputPrintStream.instance().println(h.get().value())
    return 0
}
"#,
            ),
            (
                "I.ketla",
                r#"interface {
    int fn value()
}
"#,
            ),
            (
                "Item.ketla",
                r#"class impl I {
    prt fd inst int n

    pub stic me fn new(int n) init (me result) {
        result.n = n
        return result
    }

    pub inst int fn value() {
        return cuin.n
    }
}
"#,
            ),
            (
                "Holder.ketla",
                r#"class {
    prt fd inst I item

    pub stic me fn new(I item) init (me result) {
        result.item = item
        return result
    }

    pub inst int fn run() {
        return cuin.item.value()
    }

    pub inst I fn get() {
        return cuin.item
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "7\n7\n");
}

#[test]
fn m2_constructor_chaining_and_implicit_subclass_constructors() {
    let project = TestProject::new(
        "m2-subclass-constructors",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var c = NoArgChild.new()
    OutputPrintStream.instance().println(c.value())
    return 0
}
"#,
            ),
            (
                "NoArg.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }

    pub inst int fn value() {
        return 5
    }
}
"#,
            ),
            (
                "NoArgChild.ketla",
                r#"class inherit NoArg {
}
"#,
            ),
        ],
    );
    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "5\n");

    let super_not_first = project_error(
        "m2-super-not-first",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "Base.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }
}
"#,
            ),
            (
                "Child.ketla",
                r#"class inherit Base {
    prt fd inst int x

    pub stic me fn new() init (me result) {
        var y = 1
        super.new()
        result.x = y
        return result
    }
}
"#,
            ),
        ],
    );
    assert!(
        super_not_first.contains("subclass constructor must begin with `super.new(...)`"),
        "{super_not_first}"
    );

    let parent_arguments = project_error(
        "m2-parent-args",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "Base.ketla",
                r#"class {
    pub stic me fn new(int x) init (me result) {
        return result
    }
}
"#,
            ),
            ("Child.ketla", "class inherit Base {\n}\n"),
        ],
    );
    assert!(
        parent_arguments.contains("parent constructor requires arguments"),
        "{parent_arguments}"
    );

    let parent_private = project_error(
        "m2-parent-private",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "Base.ketla",
                r#"class {
    prt stic me fn new() init (me result) {
        return result
    }
}
"#,
            ),
            (
                "Child.ketla",
                r#"class inherit Base {
    pub stic me fn new() init (me result) {
        super.new()
        return result
    }
}
"#,
            ),
        ],
    );
    assert!(
        parent_private.contains("parent constructor is not accessible"),
        "{parent_private}"
    );
}

#[test]
fn m2_inheritance_validation_errors() {
    let field_conflict = project_error(
        "m2-field-conflict",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "Base.ketla",
                r#"class {
    prt fd inst int x

    pub stic me fn new(int x) init (me result) {
        result.x = x
        return result
    }
}
"#,
            ),
            (
                "Child.ketla",
                r#"class inherit Base {
    prt fd inst int x

    pub stic me fn new(int x) init (me result) {
        super.new(x)
        result.x = x
        return result
    }
}
"#,
            ),
        ],
    );
    assert!(
        field_conflict.contains("field `x` conflicts with an inherited member"),
        "{field_conflict}"
    );

    let cycle = project_error(
        "m2-cycle",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            ("A.ketla", "class inherit B {\n}\n"),
            ("B.ketla", "class inherit A {\n}\n"),
        ],
    );
    assert!(cycle.contains("inheritance cycle detected"), "{cycle}");

    let inherit_interface = project_error(
        "m2-inherit-interface",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "I.ketla",
                r#"interface {
    int fn f()
}
"#,
            ),
            ("Child.ketla", "class inherit I {\n}\n"),
        ],
    );
    assert!(
        inherit_interface.contains("`I` is not a class"),
        "{inherit_interface}"
    );

    let implement_class = project_error(
        "m2-implement-class",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            ("A.ketla", "class {\n}\n"),
            ("Child.ketla", "class impl A {\n}\n"),
        ],
    );
    assert!(
        implement_class.contains("`A` is not an interface"),
        "{implement_class}"
    );
}

#[test]
fn m2_override_and_abstract_method_errors() {
    let signature = project_error(
        "m2-override-signature",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "Base.ketla",
                r#"class {
    pub inst int fn value() {
        return 1
    }
}
"#,
            ),
            (
                "Child.ketla",
                r#"class inherit Base {
    pub inst byte fn value() {
        return 1B
    }
}
"#,
            ),
        ],
    );
    assert!(
        signature.contains("conflicts with the inherited method signature"),
        "{signature}"
    );

    let static_conflict = project_error(
        "m2-static-conflict",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "Base.ketla",
                r#"class {
    pub stic int fn f() {
        return 1
    }
}
"#,
            ),
            (
                "Child.ketla",
                r#"class inherit Base {
    pub stic int fn f() {
        return 2
    }
}
"#,
            ),
        ],
    );
    assert!(
        static_conflict.contains("static method `f` conflicts"),
        "{static_conflict}"
    );

    let make_abstract = project_error(
        "m2-concrete-to-abstract",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "Base.ketla",
                r#"class {
    pub inst int fn value() {
        return 1
    }
}
"#,
            ),
            (
                "Child.ketla",
                r#"abs class inherit Base {
    pub inst int fn value();
}
"#,
            ),
        ],
    );
    assert!(
        make_abstract.contains("cannot make a concrete inherited method abstract"),
        "{make_abstract}"
    );

    let private_override = project_error(
        "m2-private-override",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "Base.ketla",
                r#"class {
    prt inst int fn secret() {
        return 1
    }
}
"#,
            ),
            (
                "Child.ketla",
                r#"class inherit Base {
    pub inst int fn secret() {
        return 2
    }
}
"#,
            ),
        ],
    );
    assert!(
        private_override.contains("cannot override a private method"),
        "{private_override}"
    );
}

#[test]
fn m2_super_misuse_and_interface_static_calls_are_rejected() {
    let interface_static = project_error(
        "m2-interface-static",
        &[
            (
                "Main.ketla",
                r#"byte main {
    var x = I.f()
    return 0
}
"#,
            ),
            (
                "I.ketla",
                r#"interface {
    int fn f()
}
"#,
            ),
        ],
    );
    assert!(
        interface_static.contains("method `f` is an instance method; call it on an instance"),
        "{interface_static}"
    );

    let super_method_in_constructor = project_error(
        "m2-super-method-constructor",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "Base.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }

    pub inst int fn value() {
        return 1
    }
}
"#,
            ),
            (
                "Child.ketla",
                r#"class inherit Base {
    pub stic me fn new() init (me result) {
        super.new()
        var x = super.value()
        return result
    }
}
"#,
            ),
        ],
    );
    assert!(
        super_method_in_constructor.contains("only `super.new` may be used in a constructor"),
        "{super_method_in_constructor}"
    );

    let super_in_static = project_error(
        "m2-super-static",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "Base.ketla",
                r#"class {
    pub inst int fn value() {
        return 1
    }
}
"#,
            ),
            (
                "Child.ketla",
                r#"class inherit Base {
    pub stic int fn bad() {
        return super.value()
    }
}
"#,
            ),
        ],
    );
    assert!(
        super_in_static.contains("`super` method calls are only valid in instance methods"),
        "{super_in_static}"
    );
}

#[test]
fn m2_interfaces_can_use_inherited_and_abstract_implementations() {
    let project = TestProject::new(
        "m2-interface-inherited",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    I1 a = Child.new()
    I2 b = Child.new()
    OutputPrintStream.instance().println(a.value())
    OutputPrintStream.instance().println(b.value())
    I1 c = Impl.new()
    OutputPrintStream.instance().println(c.value())
    return 0
}
"#,
            ),
            (
                "I1.ketla",
                r#"interface {
    int fn value()
}
"#,
            ),
            (
                "I2.ketla",
                r#"interface {
    int fn value()
}
"#,
            ),
            (
                "Base.ketla",
                r#"class {
    pub inst int fn value() {
        return 6
    }
}
"#,
            ),
            (
                "Child.ketla",
                r#"class inherit Base impl I1, I2 {
}
"#,
            ),
            (
                "Abs.ketla",
                r#"abs class impl I1 {
}
"#,
            ),
            (
                "Impl.ketla",
                r#"class inherit Abs impl I2 {
    pub inst int fn value() {
        return 7
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "6\n6\n7\n");
}

#[test]
fn m2_generic_methods_monomorphize_and_infer() {
    let project = TestProject::new(
        "m2-generic-methods",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    OutputPrintStream.instance().println(C.forward(7))
    OutputPrintStream.instance().println(C.id(8L))
    OutputPrintStream.instance().println(C.second(1, true))
    OutputPrintStream.instance().println(C.choose(0B, 0B))
    D d = C.id(D.new(21))
    OutputPrintStream.instance().println(d.get())
    I i = C.id(Impl.new(33))
    OutputPrintStream.instance().println(i.value())
    Child ch = Child.new(5)
    OutputPrintStream.instance().println(ch.baseId(44))
    OutputPrintStream.instance().println(C.echo(3, 55))
    OutputPrintStream.instance().println(C.shadow(D.new(66)).get())
    var c = C.new()
    OutputPrintStream.instance().println(c.instId(77))
    I ii = Impl.new(88)
    OutputPrintStream.instance().println(C.id(ii).value())
    return 0
}
"#,
            ),
            (
                "C.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }

    pub stic gen<T> T fn id(T x) {
        return x
    }

    pub stic gen<T> T fn forward(T x) {
        return C.id(x)
    }

    pub stic gen<A, B> B fn second(A a, B b) {
        return b
    }

    pub stic gen<T> T fn choose(T a, T b) {
        return a
    }

    pub inst gen<T> T fn instId(T x) {
        T y = x
        return y
    }

    pub stic gen<T> T fn echo(int n, T x) {
        if (n == 0) {
            return x
        }
        return C.echo(n - 1, x)
    }

    pub stic gen<D> D fn shadow(D x) {
        return x
    }
}
"#,
            ),
            (
                "D.ketla",
                r#"class {
    prt fd inst int n

    pub stic me fn new(int n) init (me result) {
        result.n = n
        return result
    }

    pub inst int fn get() {
        return cuin.n
    }
}
"#,
            ),
            (
                "I.ketla",
                r#"interface {
    int fn value()
}
"#,
            ),
            (
                "Impl.ketla",
                r#"class impl I {
    prt fd inst int n

    pub stic me fn new(int n) init (me result) {
        result.n = n
        return result
    }

    pub inst int fn value() {
        return cuin.n
    }
}
"#,
            ),
            (
                "Base.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }

    pub inst gen<T> T fn baseId(T x) {
        return x
    }
}
"#,
            ),
            (
                "Child.ketla",
                r#"class inherit Base {
    prt fd inst int n

    pub stic me fn new(int n) init (me result) {
        super.new()
        result.n = n
        return result
    }

    pub inst int fn get() {
        return cuin.n
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(
        String::from_utf8_lossy(&result.stdout),
        "7\n8\ntrue\n0\n21\n33\n44\n55\n66\n77\n88\n"
    );
}

#[test]
fn m2_generic_method_diagnostics() {
    let unbound = project_error(
        "m2-generic-unbound",
        &[
            (
                "Main.ketla",
                r#"byte main {
    C.nothing()
    return 0
}
"#,
            ),
            (
                "C.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }

    pub stic gen<T> void fn nothing() {
    }
}
"#,
            ),
        ],
    );
    assert!(
        unbound.contains("cannot infer generic parameter `T` from the arguments"),
        "{unbound}"
    );

    let conflicting = project_error(
        "m2-generic-conflict",
        &[
            (
                "Main.ketla",
                r#"byte main {
    byte b = 0B
    int i = 1
    var x = C.choose(b, i)
    return 0
}
"#,
            ),
            (
                "C.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }

    pub stic gen<T> T fn choose(T a, T b) {
        return a
    }
}
"#,
            ),
        ],
    );
    assert!(
        conflicting
            .contains("conflicting type arguments for generic parameter `T`: `byte` and `int`"),
        "{conflicting}"
    );

    let operations = project_error(
        "m2-generic-operations",
        &[
            (
                "Main.ketla",
                r#"byte main {
    var x = C.inc(1)
    return 0
}
"#,
            ),
            (
                "C.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }

    pub stic gen<T> T fn inc(T x) {
        return x + 1
    }
}
"#,
            ),
        ],
    );
    assert!(
        operations.contains("numeric operands are required"),
        "{operations}"
    );

    let constructor = project_error(
        "m2-generic-constructor",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "C.ketla",
                r#"class {
    pub stic gen<T> me fn new() init (me result) {
        return result
    }
}
"#,
            ),
        ],
    );
    assert!(
        constructor.contains("a constructor cannot declare generic parameters"),
        "{constructor}"
    );

    let no_body = project_error(
        "m2-generic-no-body",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "C.ketla",
                r#"abs class {
    pub inst gen<T> T fn value(T x);
}
"#,
            ),
        ],
    );
    assert!(
        no_body.contains("a generic method must have a body"),
        "{no_body}"
    );

    let override_error = project_error(
        "m2-generic-override",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "Base.ketla",
                r#"class {
    pub inst gen<T> T fn value(T x) {
        return x
    }
}
"#,
            ),
            (
                "Child.ketla",
                r#"class inherit Base {
    pub inst gen<T> T fn value(T x) {
        return x
    }
}
"#,
            ),
        ],
    );
    assert!(
        override_error
            .contains("generic method `value` conflicts with an inherited or declared member"),
        "{override_error}"
    );
}

#[test]
fn m2_generic_interface_methods_dispatch_work() {
    let project = TestProject::new(
        "m2-generic-interface-methods",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    I c = C.new()
    I d = D.new()
    OutputPrintStream.instance().println(c.value(5))
    OutputPrintStream.instance().println(c.value(true))
    OutputPrintStream.instance().println(c.value("ok"))
    OutputPrintStream.instance().println(d.value(8))
    return 0
}
"#,
            ),
            (
                "I.ketla",
                r#"interface {
    gen<T> T fn value(T x)
}
"#,
            ),
            (
                "C.ketla",
                r#"class impl I {
    pub stic me fn new() init (me result) {
        return result
    }

    pub inst gen<T> T fn value(T x) {
        return x
    }
}
"#,
            ),
            (
                "D.ketla",
                r#"class impl I {
    pub stic me fn new() init (me result) {
        return result
    }

    pub inst gen<U> U fn value(U x) {
        return x
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "5\ntrue\nok\n8\n");
}

#[test]
fn method_overloading_resolves_static_instance_and_interface_calls() {
    let project = TestProject::new(
        "method-overloading-dispatch",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var out = OutputPrintStream.instance()
    C c = C.new()
    out.println(c.f(1))
    out.println(c.f("x"))
    out.println(C.g(2))
    out.println(C.g("y"))
    out.println(c.h(1))
    out.println(c.h(1L))
    out.println(c.pick(1))
    out.println(c.pick(300))
    I i = c
    out.println(i.f(3))
    out.println(i.f("z"))
    return 0
}
"#,
            ),
            (
                "C.ketla",
                r#"class impl I {
    pub stic me fn new() init (me result) {
        return result
    }

    pub inst int fn f(int x) {
        return x + 1
    }

    pub inst str fn f(str x) {
        return x
    }

    pub stic int fn g(int x) {
        return x * 2
    }

    pub stic str fn g(str x) {
        return x
    }

    pub inst str fn h(int x) {
        return "int"
    }

    pub inst str fn h(long x) {
        return "long"
    }

    pub inst str fn pick(byte x) {
        return "byte"
    }

    pub inst str fn pick(long x) {
        return "long"
    }
}
"#,
            ),
            (
                "I.ketla",
                r#"interface {
    int fn f(int x)
    str fn f(str x)
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(
        String::from_utf8_lossy(&result.stdout),
        "2\nx\n4\ny\nint\nlong\nbyte\nlong\n4\nz\n"
    );
}

#[test]
fn method_overloading_supports_override_and_super() {
    let project = TestProject::new(
        "method-overloading-super",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var out = OutputPrintStream.instance()
    Base b = Child.new()
    out.println(b.tag(1))
    out.println(b.tag("x"))
    Child c = Child.new()
    out.println(c.tag(true))
    return 0
}
"#,
            ),
            (
                "Base.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }

    pub inst str fn tag(int x) {
        return "base-int"
    }

    pub inst str fn tag(str x) {
        return "base-str"
    }
}
"#,
            ),
            (
                "Child.ketla",
                r#"class inherit Base {
    pub stic me fn new() init (me result) {
        super.new()
        return result
    }

    pub inst str fn tag(int x) {
        return "child-int"
    }

    pub inst str fn tag(str x) {
        return super.tag(x)
    }

    pub inst str fn tag(bool x) {
        return "child-bool"
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(
        String::from_utf8_lossy(&result.stdout),
        "child-int\nbase-str\nchild-bool\n"
    );
}

#[test]
fn method_overloading_diagnostics() {
    let duplicate = project_error(
        "method-overload-duplicate",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "C.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }

    pub inst int fn f(int x) {
        return x
    }

    pub inst int fn f(int y) {
        return y
    }
}
"#,
            ),
        ],
    );
    assert!(
        duplicate.contains("method `f` is declared more than once"),
        "{duplicate}"
    );

    let ambiguous = project_error(
        "method-overload-ambiguous",
        &[
            (
                "Main.ketla",
                r#"byte main {
    C c = C.new()
    c.f(Both.new())
    return 0
}
"#,
            ),
            (
                "C.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }

    pub inst int fn f(I1 x) {
        return 1
    }

    pub inst int fn f(I2 x) {
        return 2
    }
}
"#,
            ),
            ("I1.ketla", "interface {\n    int fn a()\n}\n"),
            ("I2.ketla", "interface {\n    int fn b()\n}\n"),
            (
                "Both.ketla",
                r#"class impl I1, I2 {
    pub stic me fn new() init (me result) {
        return result
    }

    pub inst int fn a() {
        return 1
    }

    pub inst int fn b() {
        return 2
    }
}
"#,
            ),
        ],
    );
    assert!(
        ambiguous.contains("call to `f` is ambiguous between overloads"),
        "{ambiguous}"
    );

    let no_match = project_error(
        "method-overload-no-match",
        &[
            (
                "Main.ketla",
                r#"byte main {
    C c = C.new()
    c.f("x")
    return 0
}
"#,
            ),
            (
                "C.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }

    pub inst int fn f(int x) {
        return x
    }

    pub inst int fn f(bool x) {
        return 1
    }
}
"#,
            ),
        ],
    );
    assert!(
        no_match.contains("no overload of `f` accepts argument types (str)"),
        "{no_match}"
    );
}

#[test]
fn static_fields_are_shared_and_zero_initialized() {
    let project = TestProject::new(
        "static-fields",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var out = OutputPrintStream.instance()
    out.println(Counter.count)
    Counter.count = 5
    out.println(Counter.count)
    out.println(Counter.inc())
    out.println(Counter.count)
    Counter.name = "hello"
    out.println(Counter.name)
    return 0
}
"#,
            ),
            (
                "Counter.ketla",
                r#"class {
    pub fd stic int count
    pub fd stic str name

    pub stic int fn inc() {
        Counter.count = Counter.count + 1
        return Counter.count
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(
        String::from_utf8_lossy(&result.stdout),
        "0\n5\n6\n6\nhello\n"
    );
}

#[test]
fn static_fields_must_be_accessed_through_the_class() {
    let error = project_error(
        "static-field-instance-access",
        &[
            (
                "Main.ketla",
                r#"byte main {
    Counter c = Counter.new()
    return c.count
}
"#,
            ),
            (
                "Counter.ketla",
                r#"class {
    pub fd stic int count
}
"#,
            ),
        ],
    );
    assert!(
        error.contains("static field `count` must be accessed through the class name"),
        "{error}"
    );
}

#[test]
fn arrays_support_literals_fill_length_and_indexing() {
    let project = TestProject::new(
        "array-basics",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var out = OutputPrintStream.instance()
    [int] a = [int, 5]:[1, 2, 3, 4, 5]
    out.println(a.length)
    out.println(a[0])
    out.println(a[4])
    a[2] = 9
    out.println(a[2])

    int base = 10
    int count = 3
    [int] b = [int, count]:(index -> {
        return base + index
    })
    out.println(b.length)
    out.println(b[0])
    out.println(b[2])

    [[int]] nested = [[int], 2]:[a, b]
    out.println(nested[1][2])

    [str] s = [str, 2]:["hello", "world"]
    out.println(s[1])

    [int] empty = [int, 0]:[]
    out.println(empty.length)

    Basket basket = Basket.new(a)
    out.println(basket.first())
    out.println(basket.values()[4])
    return 0
}
"#,
            ),
            (
                "Basket.ketla",
                r#"class {
    prt fd inst [int] items

    pub stic me fn new([int] items) init (me result) {
        result.items = items
        return result
    }

    pub inst int fn first() {
        return cuin.items[0]
    }

    pub inst [int] fn values() {
        return cuin.items
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(
        String::from_utf8_lossy(&result.stdout),
        "5\n1\n5\n9\n3\n10\n12\n12\nworld\n0\n1\n5\n"
    );
}

#[test]
fn array_diagnostics() {
    let length_mismatch = project_error(
        "array-length-mismatch",
        &[(
            "Main.ketla",
            r#"byte main {
    [int] a = [int, 3]:[1, 2]
    return 0
}
"#,
        )],
    );
    assert!(
        length_mismatch.contains("array length 3 does not match the 2 elements in the literal"),
        "{length_mismatch}"
    );

    let missing_fill_return = project_error(
        "array-fill-no-return",
        &[(
            "Main.ketla",
            r#"byte main {
    [int] a = [int, 2]:(index -> {
    })
    return 0
}
"#,
        )],
    );
    assert!(
        missing_fill_return.contains("array fill body must return `int` on all paths"),
        "{missing_fill_return}"
    );

    let non_array_index = project_error(
        "array-index-non-array",
        &[(
            "Main.ketla",
            r#"byte main {
    int x = 1
    var y = x[0]
    return 0
}
"#,
        )],
    );
    assert!(
        non_array_index.contains("only arrays can be indexed, found `int`"),
        "{non_array_index}"
    );

    let non_integer_index = project_error(
        "array-index-non-integer",
        &[(
            "Main.ketla",
            r#"byte main {
    [int] a = [int, 1]:[1]
    var y = a["x"]
    return 0
}
"#,
        )],
    );
    assert!(
        non_integer_index.contains("array index must be an integer, found `str`"),
        "{non_integer_index}"
    );
}

#[test]
fn array_index_out_of_bounds_reports_runtime_error() {
    let project = TestProject::new(
        "array-bounds",
        &[(
            "Main.ketla",
            r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var out = OutputPrintStream.instance()
    [int] a = [int, 2]:[1, 2]
    out.println(a[2])
    return 0
}
"#,
        )],
    );

    let result = project.run();
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("array index out of bounds"),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn array_negative_length_reports_runtime_error() {
    let project = TestProject::new(
        "array-negative-length",
        &[(
            "Main.ketla",
            r#"byte main {
    [int] a = [int, -1]:(index -> {
        return index
    })
    return 0
}
"#,
        )],
    );

    let result = project.run();
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("negative array length"),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn arrays_can_be_used_as_generic_type_arguments() {
    let project = TestProject::new(
        "array-generic-argument",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var out = OutputPrintStream.instance()
    [int] a = [int, 2]:[7, 8]
    Box<[int]> box = Box.new(a)
    out.println(box.get()[1])
    out.println(Helper.first(a))
    return 0
}
"#,
            ),
            (
                "Box.ketla",
                r#"class gen<T> {
    prt fd inst T value

    pub stic me fn new(T value) init (me result) {
        result.value = value
        return result
    }

    pub inst T fn get() {
        return cuin.value
    }
}
"#,
            ),
            (
                "Helper.ketla",
                r#"class {
    pub stic gen<T> T fn first([T] values) {
        return values[0]
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "8\n7\n");
}

#[test]
fn m2_generic_classes_monomorphize_and_reference_generic_types() {
    let project = TestProject::new(
        "m2-generic-classes",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    Box<int> bi = Box.new(5)
    Box<byte> bb = Box.new(0B)
    OutputPrintStream.instance().println(bi.get())
    OutputPrintStream.instance().println(bb.get())
    bi = Box.new(9)
    OutputPrintStream.instance().println(bi.get())
    Holder<int> h = Holder.new(bi)
    OutputPrintStream.instance().println(h.get().get())
    Box<Item> itemBox = Box.new(Item.new(13))
    OutputPrintStream.instance().println(itemBox.get().value())
    I<int> ii = bi
    OutputPrintStream.instance().println(ii.get())
    Child<int> ci = Child.new(21)
    OutputPrintStream.instance().println(ci.get())
    IntChild ic = IntChild.new(22)
    OutputPrintStream.instance().println(ic.get())
    var f = Factory.new()
    OutputPrintStream.instance().println(f.make().get())
    Box<Box<int>> nested = Box.new(bi)
    OutputPrintStream.instance().println(nested.get().get())
    OutputPrintStream.instance().println(bi.keep("x"))
    OutputPrintStream.instance().println(bi.meBox().get())
    Box<I<int>> ifaceBox = Box.new(ii)
    OutputPrintStream.instance().println(ifaceBox.get().get())
    return 0
}
"#,
            ),
            (
                "Box.ketla",
                r#"class gen<T> impl I<T> {
    prt fd inst T value

    pub stic me fn new(T value) init (me result) {
        result.value = value
        return result
    }

    pub inst T fn get() {
        return cuin.value
    }

    pub inst gen<U> T fn keep(U unused) {
        return cuin.value
    }

    pub inst Box<T> fn meBox() {
        Box<T> made = Box.new(cuin.value)
        return Box.new(cuin.value)
    }
}
"#,
            ),
            (
                "I.ketla",
                r#"interface gen<T> {
    T fn get()
}
"#,
            ),
            (
                "Base.ketla",
                r#"class gen<T> {
    prt fd inst T value

    pub stic me fn new(T value) init (me result) {
        result.value = value
        return result
    }

    pub inst T fn get() {
        return cuin.value
    }
}
"#,
            ),
            (
                "Child.ketla",
                r#"class gen<T> inherit Base<T> {
    pub stic me fn new(T value) init (me result) {
        super.new(value)
        return result
    }
}
"#,
            ),
            (
                "IntChild.ketla",
                r#"class inherit Base<int> {
    pub stic me fn new(int value) init (me result) {
        super.new(value)
        return result
    }
}
"#,
            ),
            (
                "Holder.ketla",
                r#"class gen<T> {
    prt fd inst Box<T> box

    pub stic me fn new(Box<T> box) init (me result) {
        result.box = box
        return result
    }

    pub inst Box<T> fn get() {
        return cuin.box
    }
}
"#,
            ),
            (
                "Item.ketla",
                r#"class {
    prt fd inst int n

    pub stic me fn new(int n) init (me result) {
        result.n = n
        return result
    }

    pub inst int fn value() {
        return cuin.n
    }
}
"#,
            ),
            (
                "Factory.ketla",
                r#"class {
    pub inst Box<int> fn make() {
        return Box.new(17)
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(
        String::from_utf8_lossy(&result.stdout),
        "5\n0\n9\n9\n13\n9\n21\n22\n17\n9\n9\n9\n9\n"
    );
}

#[test]
fn m2_generic_abstract_classes_and_interfaces_work() {
    let project = TestProject::new(
        "m2-generic-abstract-interfaces",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    Impl<int> tmp = Impl.new(7)
    Abs<int> a = tmp
    OutputPrintStream.instance().println(a.value())
    I<int> i = Concrete.new(8)
    OutputPrintStream.instance().println(i.get())
    Impl<int> tmp2 = Impl.new(9)
    I<int> i2 = tmp2
    OutputPrintStream.instance().println(i2.get())
    return 0
}
"#,
            ),
            (
                "Abs.ketla",
                r#"abs class gen<T> {
    svi fd inst T stored

    pub stic me fn new(T value) init (me result) {
        result.stored = value
        return result
    }

    pub inst T fn value();
}
"#,
            ),
            (
                "Impl.ketla",
                r#"class gen<T> inherit Abs<T> impl I<T> {
    pub stic me fn new(T value) init (me result) {
        super.new(value)
        return result
    }

    pub inst T fn value() {
        return cuin.stored
    }

    pub inst T fn get() {
        return cuin.stored
    }
}
"#,
            ),
            (
                "I.ketla",
                r#"interface gen<T> {
    T fn get()
}
"#,
            ),
            (
                "Concrete.ketla",
                r#"class impl I<int> {
    prt fd inst int value

    pub stic me fn new(int value) init (me result) {
        result.value = value
        return result
    }

    pub inst int fn get() {
        return cuin.value
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "7\n8\n9\n");
}

#[test]
fn m2_generic_classes_work_across_packages() {
    let project = TestProject::new(
        "m2-generic-packages",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream
import lib.Box
import lib.I
import other.Item

byte main {
    Box<Item> b = Box.new(Item.new(4))
    OutputPrintStream.instance().println(b.get().value())
    I<Item> i = b
    OutputPrintStream.instance().println(i.get().value())
    Box<int> n = Box.new(9)
    OutputPrintStream.instance().println(n.get())
    return 0
}
"#,
            ),
            (
                "lib/Box.ketla",
                r#"class gen<T> impl I<T> {
    prt fd inst T value

    pub stic me fn new(T value) init (me result) {
        result.value = value
        return result
    }

    pub inst T fn get() {
        return cuin.value
    }
}
"#,
            ),
            (
                "lib/I.ketla",
                r#"interface gen<T> {
    T fn get()
}
"#,
            ),
            (
                "other/Item.ketla",
                r#"class {
    prt fd inst int n

    pub stic me fn new(int n) init (me result) {
        result.n = n
        return result
    }

    pub inst int fn value() {
        return cuin.n
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "4\n4\n9\n");
}

#[test]
fn m2_generic_class_diagnostics() {
    let box_source = r#"class gen<T> {
    pub stic me fn new(T value) init (me result) {
        return result
    }
}
"#;

    let raw = project_error(
        "m2-generic-class-raw",
        &[
            (
                "Main.ketla",
                r#"byte main {
    Box b = Box.new(0)
    return 0
}
"#,
            ),
            ("Box.ketla", box_source),
        ],
    );
    assert!(
        raw.contains("generic type `Box` requires 1 type argument"),
        "{raw}"
    );

    let arity = project_error(
        "m2-generic-class-arity",
        &[
            (
                "Main.ketla",
                r#"byte main {
    Box<int, byte> b = Box.new(0)
    return 0
}
"#,
            ),
            ("Box.ketla", box_source),
        ],
    );
    assert!(
        arity.contains("generic type `Box` expects 1 type argument, found 2"),
        "{arity}"
    );

    let not_generic = project_error(
        "m2-generic-class-not-generic",
        &[
            (
                "Main.ketla",
                r#"byte main {
    Plain<int> p = Plain.new()
    return 0
}
"#,
            ),
            (
                "Plain.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }
}
"#,
            ),
        ],
    );
    assert!(
        not_generic.contains("`Plain` is not a generic type"),
        "{not_generic}"
    );

    let void_argument = project_error(
        "m2-generic-class-void",
        &[
            (
                "Main.ketla",
                r#"byte main {
    Box<void> b = Box.new(0)
    return 0
}
"#,
            ),
            ("Box.ketla", box_source),
        ],
    );
    assert!(
        void_argument.contains("`void` cannot be used as a generic type argument"),
        "{void_argument}"
    );

    let static_call = project_error(
        "m2-generic-class-static",
        &[
            (
                "Main.ketla",
                r#"byte main {
    var x = Box.count()
    return 0
}
"#,
            ),
            (
                "Box.ketla",
                r#"class gen<T> {
    pub stic int fn count() {
        return 1
    }
}
"#,
            ),
        ],
    );
    assert!(
        static_call
            .contains("cannot call static method `count` on generic class `Box` without explicit type arguments"),
        "{static_call}"
    );

    let untyped_constructor = project_error(
        "m2-generic-class-untyped",
        &[
            (
                "Main.ketla",
                r#"byte main {
    var b = Box.new(0)
    return 0
}
"#,
            ),
            ("Box.ketla", box_source),
        ],
    );
    assert!(
        untyped_constructor.contains("cannot infer generic class arguments for `Box.new(...)`"),
        "{untyped_constructor}"
    );

    let duplicate_parameter = project_error(
        "m2-generic-class-duplicate",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            ("Box.ketla", "class gen<T, T> {\n}\n"),
        ],
    );
    assert!(
        duplicate_parameter.contains("generic parameter `T` is declared more than once"),
        "{duplicate_parameter}"
    );
}

#[test]
fn object_root_methods_and_class_singletons_work() {
    let project = TestProject::new(
        "object-root-methods",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.PrintStream
import ketla.std.sys.io.OutputPrintStream

byte main {
    var out = OutputPrintStream.instance()

    Plain p = Plain.new()
    Plain same = p
    Plain other = Plain.new()
    Aliased a = Aliased.new()

    out.println(p.toString())
    out.println(p)
    out.println(a.toString())
    out.println(a)

    out.println(p.equals(same))
    out.println(p.equals(other))
    out.println(a.equals(a))

    out.println(p.hashCode() == same.hashCode())
    out.println(p.hashCode() == p.hashCode())

    Class pc = p.getClass()
    out.println(pc.getName())
    out.println(pc.equals(other.getClass()))
    out.println(pc.equals(a.getClass()))
    out.println(pc.getClass().getName())

    Object o = p
    out.println(o.getClass().getName())

    PrintStream stream = OutputPrintStream.instance()
    Object so = stream
    out.println(so.getClass().getName())
    out.println(stream.toString())
    out.println(stream.getClass().getName())
    stream.println(p)

    out.println(p)
    return 0
}
"#,
            ),
            (
                "Plain.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }
}
"#,
            ),
            (
                "Aliased.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }

    pub inst str fn toString() {
        return "aliased"
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(
        String::from_utf8_lossy(&result.stdout),
        concat!(
            "Plain\nPlain\naliased\naliased\n",
            "true\nfalse\ntrue\n",
            "true\ntrue\n",
            "Plain\ntrue\nfalse\nketla.lang.Class\n",
            "Plain\n",
            "ketla.std.sys.io.OutputPrintStream\n",
            "ketla.std.sys.io.OutputPrintStream\n",
            "ketla.std.sys.io.OutputPrintStream\n",
            "Plain\n",
            "Plain\n"
        )
    );
}

#[test]
fn object_get_class_cannot_be_overridden() {
    let error = project_error(
        "object-get-class-final",
        &[
            ("Main.ketla", "byte main {\n    return 0\n}\n"),
            (
                "Bad.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }

    pub inst Class fn getClass() {
        return cuin.getClass()
    }
}
"#,
            ),
        ],
    );
    assert!(
        error.contains("`getClass` is final and cannot be overridden"),
        "{error}"
    );
}

#[test]
fn object_to_string_equals_and_hash_code_can_be_overridden() {
    let project = TestProject::new(
        "object-overrides",
        &[
            (
                "Main.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

byte main {
    var out = OutputPrintStream.instance()
    Overridden a = Overridden.new()
    Overridden b = Overridden.new()
    out.println(a.equals(b))
    out.println(a.hashCode())
    out.println(a.toString())
    return 0
}
"#,
            ),
            (
                "Overridden.ketla",
                r#"class {
    pub stic me fn new() init (me result) {
        return result
    }

    pub inst bool fn equals(Object other) {
        return true
    }

    pub inst int fn hashCode() {
        return 7
    }

    pub inst str fn toString() {
        return "custom"
    }
}
"#,
            ),
        ],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "true\n7\ncustom\n");
}

#[test]
fn class_objects_cannot_be_constructed_by_users() {
    let error = project_error(
        "class-objects-not-constructible",
        &[(
            "Main.ketla",
            r#"byte main {
    Class c = Class.new("x")
    return 0
}
"#,
        )],
    );
    assert!(
        error.contains("constructor of `ketla.lang.Class` is private"),
        "{error}"
    );
}

#[test]
fn kdk_stdlib_class_can_be_imported() {
    let project = TestProject::new(
        "kdk-math",
        &[(
            "Main.ketla",
            r#"import ketla.std.sys.io.OutputPrintStream
import ketla.std.lang.Math

byte main {
    OutputPrintStream.instance().println(Math.absolute(-5))
    OutputPrintStream.instance().println(Math.min(3, 9))
    OutputPrintStream.instance().println(Math.max(3, 9))
    return 0
}
"#,
        )],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout), "5\n3\n9\n");
}

#[test]
fn kdk_root_can_be_overridden() {
    let kdk = TestProject::new(
        "kdk-override-fixture",
        &[
            ("ketla/lang/Object.ketla", KDK_OBJECT),
            ("ketla/lang/Class.ketla", KDK_CLASS),
            (
                "ketla/std/test/Helper.ketla",
                r#"class {
    pub stic int fn twice(int value) {
        return value * 2
    }
}
"#,
            ),
        ],
    );
    let user = TestProject::new(
        "kdk-override",
        &[(
            "Main.ketla",
            r#"import ketla.std.test.Helper

byte main {
    if (Helper.twice(21) == 42) {
        return 42
    }
    return 1
}
"#,
        )],
    );

    let output = user.root().join("program");
    compile_project_with_kdk(user.root(), &output, Some(kdk.root()))
        .expect("compile with custom KDK");
    let result = run_executable(&output);
    assert_eq!(result.status.code(), Some(42));
}

#[test]
fn kdk_files_must_live_under_the_ketla_package() {
    let kdk = TestProject::new(
        "kdk-invalid-layout-fixture",
        &[("other/Bad.ketla", "class {\n}\n")],
    );
    let user = TestProject::new(
        "kdk-invalid-layout",
        &[("Main.ketla", "byte main {\n    return 0\n}\n")],
    );

    let output = user.root().join("program");
    let error = compile_project_with_kdk(user.root(), &output, Some(kdk.root()))
        .expect_err("KDK file outside the ketla package must be rejected")
        .to_string();
    assert!(error.contains("must be inside package `ketla`"), "{error}");
}

#[test]
fn kdk_print_streams_write_stdout_and_stderr() {
    let project = TestProject::new(
        "kdk-native-io",
        &[(
            "Main.ketla",
            r#"import ketla.std.sys.io.PrintStream
import ketla.std.sys.io.OutputPrintStream
import ketla.std.sys.io.ErrputPrintStream

byte main {
    PrintStream out = OutputPrintStream.instance()
    out.println("stdout")
    out.println(42)
    out.println(1.5)

    PrintStream err = ErrputPrintStream.instance()
    err.println("stderr")
    err.println(true)
    ErrputPrintStream.instance().println(7L)
    OutputPrintStream.instance().println("direct")
    return 0
}
"#,
        )],
    );

    let result = project.run();
    assert!(result.status.success());
    assert_eq!(
        String::from_utf8_lossy(&result.stdout),
        "stdout\n42\n1.5\ndirect\n"
    );
    assert_eq!(String::from_utf8_lossy(&result.stderr), "stderr\ntrue\n7\n");
}

#[test]
fn kdk_native_println_rejects_unresolved_type_parameters() {
    let error = project_error(
        "native-println-type-parameter",
        &[
            (
                "Main.ketla",
                r#"byte main {
    C.show(1)
    return 0
}
"#,
            ),
            (
                "C.ketla",
                r#"import ketla.std.sys.io.OutputPrintStream

class {
    pub stic me fn new() init (me result) {
        return result
    }

    pub stic gen<T> void fn show(T value) {
        OutputPrintStream.instance().println(value)
    }
}
"#,
            ),
        ],
    );
    assert!(
        error.contains("`println` does not accept values of type `T`"),
        "{error}"
    );
}

#[test]
fn kdk_unknown_native_method_is_rejected() {
    let kdk = TestProject::new(
        "kdk-unknown-native-fixture",
        &[
            ("ketla/lang/Object.ketla", KDK_OBJECT),
            ("ketla/lang/Class.ketla", KDK_CLASS),
            (
                "ketla/std/test/Bad.ketla",
                "class {\n    pub stic native int fn missing()\n}\n",
            ),
        ],
    );
    let user = TestProject::new(
        "kdk-unknown-native",
        &[("Main.ketla", "byte main {\n    return 0\n}\n")],
    );

    let output = user.root().join("program");
    let error = compile_project_with_kdk(user.root(), &output, Some(kdk.root()))
        .expect_err("unknown native method must be rejected")
        .to_string();
    assert!(
        error.contains("native method `missing` has no compiler implementation"),
        "{error}"
    );
}
