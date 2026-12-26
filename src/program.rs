use crate::ast::{MainFile, TypeFile};
use crate::source::SourceFile;

#[derive(Clone, Debug)]
pub struct Program {
    pub sources: Vec<SourceFile>,
    pub main: MainUnit,
    pub types: Vec<TypeUnit>,
}

#[derive(Clone, Debug)]
pub struct MainUnit {
    pub source_index: usize,
    pub package: Vec<String>,
    pub file: MainFile,
}

#[derive(Clone, Debug)]
pub struct TypeUnit {
    pub source_index: usize,
    pub package: Vec<String>,
    pub simple_name: String,
    pub full_name: String,
    pub file: TypeFile,
    pub origin: UnitOrigin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnitOrigin {
    User,
    Stdlib,
}

impl Program {
    pub fn source(&self, source_index: usize) -> &SourceFile {
        &self.sources[source_index]
    }
}

pub fn package_key(package: &[String]) -> String {
    package.join(".")
}

pub fn full_class_name(package: &[String], simple_name: &str) -> String {
    if package.is_empty() {
        simple_name.to_string()
    } else {
        format!("{}.{}", package.join("."), simple_name)
    }
}
