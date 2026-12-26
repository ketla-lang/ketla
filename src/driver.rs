use std::env;
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::checker::{self, CheckError};
use crate::codegen;
use crate::generics;
use crate::lexer;
use crate::parser;
use crate::program::{MainUnit, Program, TypeUnit, UnitOrigin, full_class_name};
use crate::source::SourceFile;

#[derive(Debug)]
pub struct Error {
    message: String,
}

impl Error {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

pub fn compile_project(project_dir: &Path, output: &Path) -> Result<(), Error> {
    let kdk = default_kdk_root();
    compile_project_with_kdk(project_dir, output, kdk.as_deref())
}

pub fn compile_project_with_kdk(
    project_dir: &Path,
    output: &Path,
    kdk_dir: Option<&Path>,
) -> Result<(), Error> {
    let mut program = load_program(project_dir, kdk_dir)?;
    generics::specialize(&mut program).map_err(|error| render_check_error(&program, error))?;
    let info = checker::check(&mut program).map_err(|error| render_check_error(&program, error))?;

    let executable = codegen::generate(&program, &info);

    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|error| {
            Error::new(format!(
                "error: cannot create output directory `{}`: {error}",
                parent.display()
            ))
        })?;
    }

    write_executable(output, &executable)?;

    Ok(())
}

fn default_kdk_root() -> Option<PathBuf> {
    if let Some(path) = env::var_os("KETLA_KDK")
        && !path.is_empty()
    {
        return Some(PathBuf::from(path));
    }

    if let Ok(executable) = env::current_exe()
        && let Some(directory) = executable.parent()
    {
        let candidates = [
            directory.join("kdk"),
            directory
                .parent()
                .map(|parent| parent.join("kdk"))
                .unwrap_or_default(),
            directory
                .parent()
                .map(|parent| parent.join("share").join("ketla").join("kdk"))
                .unwrap_or_default(),
        ];
        if let Some(candidate) = candidates.into_iter().find(|path| path.is_dir()) {
            return Some(candidate);
        }
    }

    if let Some(manifest_dir) = option_env!("CARGO_MANIFEST_DIR") {
        let candidate = Path::new(manifest_dir).join("kdk");
        if candidate.is_dir() {
            return Some(candidate);
        }
    }

    None
}

fn write_executable(output: &Path, bytes: &[u8]) -> Result<(), Error> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let file_name = output
        .file_name()
        .ok_or_else(|| Error::new(format!("error: invalid output path `{}`", output.display())))?;
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp_path = output.with_file_name(format!(
        "{}.ketla-tmp-{}-{counter}",
        file_name.to_string_lossy(),
        std::process::id()
    ));

    fs::write(&temp_path, bytes).map_err(|error| {
        Error::new(format!(
            "error: cannot write executable `{}`: {error}",
            temp_path.display()
        ))
    })?;

    let result = (|| -> Result<(), Error> {
        let mut permissions = fs::metadata(&temp_path)
            .map_err(|error| {
                Error::new(format!(
                    "error: cannot inspect executable `{}`: {error}",
                    temp_path.display()
                ))
            })?
            .permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&temp_path, permissions).map_err(|error| {
            Error::new(format!(
                "error: cannot make `{}` executable: {error}",
                temp_path.display()
            ))
        })?;
        fs::rename(&temp_path, output).map_err(|error| {
            Error::new(format!(
                "error: cannot install executable `{}`: {error}",
                output.display()
            ))
        })
    })();

    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}

fn render_check_error(program: &Program, error: CheckError) -> Error {
    let source = program
        .sources
        .get(error.source_index)
        .expect("checker source index must be valid");
    Error::new(source.render_error(&error.message, error.span))
}

struct Entry {
    path: PathBuf,
    relative: String,
    package: Vec<String>,
    simple_name: String,
    full_name: String,
    is_main: bool,
}

fn load_program(project_dir: &Path, kdk_dir: Option<&Path>) -> Result<Program, Error> {
    if !project_dir.is_dir() {
        return Err(Error::new(format!(
            "error: project directory `{}` does not exist or is not a directory",
            project_dir.display()
        )));
    }

    let mut files = Vec::new();
    collect_ketla_files(project_dir, &mut files)?;
    files.sort();

    let mut entries = Vec::with_capacity(files.len());
    for path in files {
        let relative = relative_display(project_dir, &path);
        let Some(stem) = path
            .file_stem()
            .and_then(OsStr::to_str)
            .map(ToString::to_string)
        else {
            return Err(Error::new(format!(
                "error: source file `{relative}` has no valid class name"
            )));
        };
        if !lexer::is_valid_identifier(&stem) {
            return Err(Error::new(format!(
                "error: source file `{relative}` has an invalid class name `{stem}`"
            )));
        }

        let package = package_from_path(project_dir, &path)?;
        if package
            .first()
            .is_some_and(|component| component == "ketla")
        {
            return Err(Error::new(format!(
                "error: package `ketla` is reserved for the standard library (file `{relative}`)"
            )));
        }

        let full_name = full_class_name(&package, &stem);
        entries.push(Entry {
            path,
            relative,
            package,
            simple_name: stem.clone(),
            full_name,
            is_main: stem == "Main",
        });
    }

    let main_count = entries.iter().filter(|entry| entry.is_main).count();
    if main_count == 0 {
        return Err(Error::new(
            "error: no Main class found in the project (expected exactly one Main.ketla)",
        ));
    }
    if main_count > 1 {
        let mut candidates: Vec<&Entry> = entries.iter().filter(|entry| entry.is_main).collect();
        candidates.sort_by(|left, right| left.full_name.cmp(&right.full_name));
        let mut message = String::from("error: multiple Main classes found:");
        for candidate in candidates {
            message.push_str("\n  - ");
            message.push_str(&candidate.full_name);
        }
        return Err(Error::new(message));
    }

    let main_entry_index = entries
        .iter()
        .position(|entry| entry.is_main)
        .expect("exactly one Main is present");
    let main_entry = entries.remove(main_entry_index);

    let mut type_entries = entries;
    type_entries.sort_by(|left, right| left.full_name.cmp(&right.full_name));

    let mut ordered = Vec::with_capacity(type_entries.len() + 1);
    ordered.push(main_entry);
    ordered.extend(type_entries);

    let mut sources = Vec::with_capacity(ordered.len());
    let mut main_unit: Option<MainUnit> = None;
    let mut type_units: Vec<TypeUnit> = Vec::new();

    for entry in ordered {
        let text = fs::read_to_string(&entry.path).map_err(|error| {
            Error::new(format!("error: cannot read `{}`: {error}", entry.relative))
        })?;
        let source = SourceFile::new(entry.relative.clone(), text);
        let tokens = lexer::lex(&source.text)
            .map_err(|error| Error::new(source.render_error(&error.message, error.span)))?;

        if entry.is_main {
            let file = parser::parse(tokens)
                .map_err(|error| Error::new(source.render_error(&error.message, error.span)))?;
            let source_index = sources.len();
            sources.push(source);
            main_unit = Some(MainUnit {
                source_index,
                package: entry.package.clone(),
                file,
            });
        } else {
            let file = parser::parse_type_file(tokens)
                .map_err(|error| Error::new(source.render_error(&error.message, error.span)))?;
            let source_index = sources.len();
            sources.push(source);
            type_units.push(TypeUnit {
                source_index,
                package: entry.package.clone(),
                simple_name: entry.simple_name.clone(),
                full_name: entry.full_name.clone(),
                file,
                origin: UnitOrigin::User,
            });
        }
    }

    let Some(main) = main_unit else {
        return Err(Error::new("error: no Main class found in the project"));
    };

    if let Some(kdk_dir) = kdk_dir {
        load_kdk_types(kdk_dir, &mut sources, &mut type_units)?;
    }

    Ok(Program {
        sources,
        main,
        types: type_units,
    })
}

fn load_kdk_types(
    kdk_dir: &Path,
    sources: &mut Vec<SourceFile>,
    type_units: &mut Vec<TypeUnit>,
) -> Result<(), Error> {
    if !kdk_dir.is_dir() {
        return Err(Error::new(format!(
            "error: KDK directory `{}` does not exist or is not a directory",
            kdk_dir.display()
        )));
    }

    let mut files = Vec::new();
    collect_ketla_files(kdk_dir, &mut files)?;
    files.sort();

    let mut entries = Vec::new();
    for path in files {
        let relative = relative_display(kdk_dir, &path);
        let Some(stem) = path
            .file_stem()
            .and_then(OsStr::to_str)
            .map(ToString::to_string)
        else {
            return Err(Error::new(format!(
                "error: KDK file `{relative}` has no valid class name"
            )));
        };
        if !lexer::is_valid_identifier(&stem) {
            return Err(Error::new(format!(
                "error: KDK file `{relative}` has an invalid class name `{stem}`"
            )));
        }
        if stem == "Main" {
            return Err(Error::new(format!(
                "error: KDK file `{relative}` must not define a Main class"
            )));
        }

        let package = package_from_path(kdk_dir, &path)?;
        if package.first().map(String::as_str) != Some("ketla") {
            return Err(Error::new(format!(
                "error: KDK file `{relative}` must be inside package `ketla`"
            )));
        }
        let full_name = full_class_name(&package, &stem);
        entries.push(Entry {
            path,
            relative,
            package,
            simple_name: stem,
            full_name,
            is_main: false,
        });
    }
    entries.sort_by(|left, right| left.full_name.cmp(&right.full_name));

    for entry in entries {
        let text = fs::read_to_string(&entry.path).map_err(|error| {
            Error::new(format!(
                "error: cannot read KDK file `{}`: {error}",
                entry.relative
            ))
        })?;
        let source = SourceFile::new(entry.relative.clone(), text);
        let tokens = lexer::lex(&source.text)
            .map_err(|error| Error::new(source.render_error(&error.message, error.span)))?;
        let file = parser::parse_type_file(tokens)
            .map_err(|error| Error::new(source.render_error(&error.message, error.span)))?;
        let source_index = sources.len();
        sources.push(source);
        type_units.push(TypeUnit {
            source_index,
            package: entry.package,
            simple_name: entry.simple_name,
            full_name: entry.full_name,
            file,
            origin: UnitOrigin::Stdlib,
        });
    }

    Ok(())
}

fn collect_ketla_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), Error> {
    let entries = fs::read_dir(dir).map_err(|error| {
        Error::new(format!(
            "error: cannot read directory `{}`: {error}",
            dir.display()
        ))
    })?;

    for entry in entries {
        let entry = entry.map_err(|error| {
            Error::new(format!(
                "error: cannot read directory entry in `{}`: {error}",
                dir.display()
            ))
        })?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|error| {
            Error::new(format!(
                "error: cannot inspect `{}`: {error}",
                path.display()
            ))
        })?;

        if file_type.is_dir() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with('.') {
                collect_ketla_files(&path, out)?;
            }
        } else if file_type.is_file() && path.extension() == Some(OsStr::new("ketla")) {
            out.push(path);
        }
    }

    Ok(())
}

fn package_from_path(project_dir: &Path, path: &Path) -> Result<Vec<String>, Error> {
    let relative = path.strip_prefix(project_dir).unwrap_or(path);
    let parent = relative.parent().unwrap_or_else(|| Path::new(""));
    let mut package = Vec::new();

    for component in parent.components() {
        match component {
            Component::Normal(part) => {
                let Some(part) = part.to_str() else {
                    return Err(Error::new(format!(
                        "error: package path for `{}` is not valid UTF-8",
                        path.display()
                    )));
                };
                if !lexer::is_valid_identifier(part) {
                    return Err(Error::new(format!(
                        "error: invalid package name `{part}` in `{}`",
                        relative.display()
                    )));
                }
                package.push(part.to_string());
            }
            Component::CurDir => {}
            _ => {
                return Err(Error::new(format!(
                    "error: invalid package path `{}`",
                    relative.display()
                )));
            }
        }
    }

    Ok(package)
}

fn relative_display(project_dir: &Path, path: &Path) -> String {
    path.strip_prefix(project_dir)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}
