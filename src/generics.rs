use std::collections::{HashMap, HashSet, VecDeque};

use crate::ast::*;
use crate::checker::CheckError;
use crate::program::{MainUnit, Program, TypeUnit, full_class_name, package_key};
use crate::source::Span;

const MAX_GENERIC_INSTANTIATIONS: usize = 1024;

fn error_at(source_index: usize, span: Span, message: impl Into<String>) -> CheckError {
    CheckError {
        source_index,
        span,
        message: message.into(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum TypeKey {
    Byte,
    Short,
    Int,
    Long,
    Float,
    Double,
    Bool,
    Str,
    Void,
    Class(String),
    Array(Box<TypeKey>),
}

impl TypeKey {
    fn from_primitive(primitive: PrimTy) -> Self {
        match primitive {
            PrimTy::Byte => TypeKey::Byte,
            PrimTy::Short => TypeKey::Short,
            PrimTy::Int => TypeKey::Int,
            PrimTy::Long => TypeKey::Long,
            PrimTy::Float => TypeKey::Float,
            PrimTy::Double => TypeKey::Double,
            PrimTy::Bool => TypeKey::Bool,
            PrimTy::Str => TypeKey::Str,
            PrimTy::Void => TypeKey::Void,
        }
    }

    fn is_void(&self) -> bool {
        matches!(self, TypeKey::Void)
    }

    fn synthetic_repr(&self) -> String {
        match self {
            TypeKey::Class(full_name) => full_name.replace('.', "$"),
            TypeKey::Array(element) => format!("A{}", element.synthetic_repr()),
            TypeKey::Byte => "byte".to_string(),
            TypeKey::Short => "short".to_string(),
            TypeKey::Int => "int".to_string(),
            TypeKey::Long => "long".to_string(),
            TypeKey::Float => "float".to_string(),
            TypeKey::Double => "double".to_string(),
            TypeKey::Bool => "bool".to_string(),
            TypeKey::Str => "str".to_string(),
            TypeKey::Void => "void".to_string(),
        }
    }
}

#[derive(Clone)]
struct Entry {
    simple_name: String,
    package: Vec<String>,
    package_key: String,
    generic_params: Vec<String>,
    is_interface: bool,
    source_index: usize,
    span: Span,
}

#[derive(Clone)]
struct SyntheticInfo {
    template_full: String,
    template_unit_index: usize,
    type_args: Vec<TypeKey>,
    simple_name: String,
    full_name: String,
}

#[derive(Clone)]
struct TypeScope {
    source_index: usize,
    package_key: String,
    imports: HashMap<String, String>,
    current_class_full: Option<String>,
    class_generics: HashMap<String, TypeKey>,
    method_generics: HashSet<String>,
}

impl TypeScope {
    fn with_method_generics(&self, method_generics: &[String]) -> Self {
        let mut scope = self.clone();
        scope.method_generics = method_generics.iter().cloned().collect();
        scope
    }
}

#[derive(Clone, Default)]
struct LocalScope {
    scopes: Vec<HashMap<String, Option<TypeKey>>>,
}

impl LocalScope {
    fn new() -> Self {
        Self {
            scopes: vec![HashMap::new()],
        }
    }

    fn push(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop(&mut self) {
        self.scopes.pop();
    }

    fn declare(&mut self, name: &str, ty: Option<TypeKey>) {
        self.scopes
            .last_mut()
            .expect("a local scope must be active")
            .insert(name.to_string(), ty);
    }

    fn contains(&self, name: &str) -> bool {
        self.scopes
            .iter()
            .rev()
            .any(|scope| scope.contains_key(name))
    }

    fn lookup_type(&self, name: &str) -> Option<TypeKey> {
        for scope in self.scopes.iter().rev() {
            if let Some(ty) = scope.get(name) {
                return ty.clone();
            }
        }
        None
    }
}

struct ImportTracker {
    source_index: usize,
    package_key: String,
    original_imports: Vec<Import>,
    original_import_map: HashMap<String, String>,
    kept_import_map: HashMap<String, String>,
    removed_templates: HashSet<String>,
    added_imports: Vec<Import>,
    added_import_map: HashMap<String, String>,
}

impl ImportTracker {
    fn new(
        source_index: usize,
        package_key: &str,
        imports: &[Import],
        entries: &HashMap<String, Entry>,
        removed_templates: &HashSet<String>,
    ) -> Self {
        let mut original_import_map = HashMap::new();
        let mut kept_import_map = HashMap::new();
        for import in imports {
            if let Some((full, simple)) = resolve_import(import, entries) {
                original_import_map.insert(simple.clone(), full.clone());
                if !removed_templates.contains(&full) {
                    kept_import_map.insert(simple, full);
                }
            }
        }
        Self {
            source_index,
            package_key: package_key.to_string(),
            original_imports: imports.to_vec(),
            original_import_map,
            kept_import_map,
            removed_templates: removed_templates.clone(),
            added_imports: Vec::new(),
            added_import_map: HashMap::new(),
        }
    }

    fn add_class(&mut self, full_name: &str, entry: &Entry, span: Span) -> Result<(), CheckError> {
        if self.package_key == entry.package_key {
            return Ok(());
        }
        let simple = &entry.simple_name;
        if self
            .kept_import_map
            .get(simple)
            .is_some_and(|full| full == full_name)
            || self
                .added_import_map
                .get(simple)
                .is_some_and(|full| full == full_name)
        {
            return Ok(());
        }
        if self.kept_import_map.contains_key(simple) || self.added_import_map.contains_key(simple) {
            return Err(error_at(
                self.source_index,
                span,
                format!(
                    "import `{simple}` is required for generic type `{full_name}` but conflicts with another imported type"
                ),
            ));
        }
        self.added_imports.push(Import {
            segments: full_name.split('.').map(ToString::to_string).collect(),
            span,
        });
        self.added_import_map
            .insert(simple.clone(), full_name.to_string());
        Ok(())
    }

    fn finish(self, entries: &HashMap<String, Entry>) -> Vec<Import> {
        let mut imports =
            Vec::with_capacity(self.original_imports.len() + self.added_imports.len());
        for import in self.original_imports {
            if let Some((full, _)) = resolve_import(&import, entries)
                && self.removed_templates.contains(&full)
            {
                continue;
            }
            imports.push(import);
        }
        imports.extend(self.added_imports);
        imports
    }
}

fn resolve_import(import: &Import, entries: &HashMap<String, Entry>) -> Option<(String, String)> {
    let full = import.segments.join(".");
    if entries.contains_key(&full) {
        let simple = import
            .segments
            .last()
            .cloned()
            .unwrap_or_else(|| full.clone());
        Some((full, simple))
    } else {
        None
    }
}

struct Specializer {
    entries: HashMap<String, Entry>,
    package_types: HashMap<String, HashMap<String, String>>,
    original_units: Vec<TypeUnit>,
    template_indices: HashMap<String, usize>,
    removed_templates: HashSet<String>,
    main: MainUnit,
    units: Vec<TypeUnit>,
    synthetic_units: Vec<TypeUnit>,
    synthetic_infos: HashMap<String, SyntheticInfo>,
    instances: HashMap<(String, Vec<TypeKey>), String>,
    instance_info: HashMap<String, (String, Vec<TypeKey>)>,
    pending: VecDeque<String>,
}

pub fn specialize(program: &mut Program) -> Result<(), CheckError> {
    let mut specializer = Specializer::new(program.types.clone(), program.main.clone())?;
    specializer.run()?;
    let (main, types) = specializer.into_program_parts();
    program.main = main;
    program.types = types;
    Ok(())
}

impl Specializer {
    fn new(original_units: Vec<TypeUnit>, main: MainUnit) -> Result<Self, CheckError> {
        let mut entries = HashMap::new();
        let mut package_types: HashMap<String, HashMap<String, String>> = HashMap::new();
        let mut template_indices = HashMap::new();
        let mut removed_templates = HashSet::new();

        for (index, unit) in original_units.iter().enumerate() {
            let (generic_params, is_interface, span) = match &unit.file.decl {
                TypeDecl::Class(class) => (class.generic_params.clone(), false, class.span),
                TypeDecl::Interface(interface) => {
                    (interface.generic_params.clone(), true, interface.span)
                }
            };
            let mut seen = HashSet::new();
            for parameter in &generic_params {
                if !seen.insert(parameter.clone()) {
                    return Err(error_at(
                        unit.source_index,
                        span,
                        format!("generic parameter `{parameter}` is declared more than once"),
                    ));
                }
            }
            if !generic_params.is_empty() {
                removed_templates.insert(unit.full_name.clone());
                template_indices.insert(unit.full_name.clone(), index);
            }
            entries.insert(
                unit.full_name.clone(),
                Entry {
                    simple_name: unit.simple_name.clone(),
                    package: unit.package.clone(),
                    package_key: package_key(&unit.package),
                    generic_params,
                    is_interface,
                    source_index: unit.source_index,
                    span,
                },
            );
            package_types
                .entry(package_key(&unit.package))
                .or_default()
                .insert(unit.simple_name.clone(), unit.full_name.clone());
        }

        let units = original_units.clone();
        Ok(Self {
            entries,
            package_types,
            original_units,
            template_indices,
            removed_templates,
            main,
            units,
            synthetic_units: Vec::new(),
            synthetic_infos: HashMap::new(),
            instances: HashMap::new(),
            instance_info: HashMap::new(),
            pending: VecDeque::new(),
        })
    }

    fn run(&mut self) -> Result<(), CheckError> {
        self.process_main()?;
        self.process_retained_units()?;
        self.drain_pending()?;
        Ok(())
    }

    fn into_program_parts(mut self) -> (MainUnit, Vec<TypeUnit>) {
        let mut types: Vec<TypeUnit> = self
            .units
            .into_iter()
            .filter(|unit| !self.removed_templates.contains(&unit.full_name))
            .collect();
        types.append(&mut self.synthetic_units);
        (self.main, types)
    }

    fn process_main(&mut self) -> Result<(), CheckError> {
        let package_key = package_key(&self.main.package);
        let imports = self.main.file.imports.clone();
        let mut tracker = ImportTracker::new(
            self.main.source_index,
            &package_key,
            &imports,
            &self.entries,
            &self.removed_templates,
        );
        let imports = tracker.original_import_map.clone();
        let scope = TypeScope {
            source_index: self.main.source_index,
            package_key,
            imports,
            current_class_full: None,
            class_generics: HashMap::new(),
            method_generics: HashSet::new(),
        };
        let mut locals = LocalScope::new();
        let mut main_block = self.main.file.main.clone();
        self.rewrite_block(&mut main_block, &scope, None, &mut locals, &mut tracker)?;
        self.main.file.main = main_block;
        self.main.file.imports = tracker.finish(&self.entries);
        Ok(())
    }

    fn process_retained_units(&mut self) -> Result<(), CheckError> {
        for index in 0..self.units.len() {
            if self
                .removed_templates
                .contains(&self.units[index].full_name)
            {
                continue;
            }
            let mut unit = self.units[index].clone();
            let package_key = package_key(&unit.package);
            let mut tracker = ImportTracker::new(
                unit.source_index,
                &package_key,
                &unit.file.imports,
                &self.entries,
                &self.removed_templates,
            );
            let imports = tracker.original_import_map.clone();
            let scope = TypeScope {
                source_index: unit.source_index,
                package_key,
                imports,
                current_class_full: Some(unit.full_name.clone()),
                class_generics: HashMap::new(),
                method_generics: HashSet::new(),
            };
            match &mut unit.file.decl {
                TypeDecl::Class(class) => {
                    self.rewrite_class(class, &scope, &mut tracker)?;
                }
                TypeDecl::Interface(interface) => {
                    self.rewrite_interface(interface, &scope, &mut tracker)?;
                }
            }
            unit.file.imports = tracker.finish(&self.entries);
            self.units[index] = unit;
        }
        Ok(())
    }

    fn drain_pending(&mut self) -> Result<(), CheckError> {
        while let Some(full_name) = self.pending.pop_front() {
            let synthetic = self
                .synthetic_infos
                .get(&full_name)
                .cloned()
                .expect("pending generic instantiation must be recorded");
            let template_unit = self.original_units[synthetic.template_unit_index].clone();
            let template_entry = self
                .entries
                .get(&synthetic.template_full)
                .cloned()
                .expect("generic template entry must exist");
            let package_key = package_key(&template_unit.package);
            let mut tracker = ImportTracker::new(
                template_unit.source_index,
                &package_key,
                &template_unit.file.imports,
                &self.entries,
                &self.removed_templates,
            );
            let imports = tracker.original_import_map.clone();
            let class_generics: HashMap<String, TypeKey> = template_entry
                .generic_params
                .iter()
                .cloned()
                .zip(synthetic.type_args.iter().cloned())
                .collect();
            let scope = TypeScope {
                source_index: template_unit.source_index,
                package_key,
                imports,
                current_class_full: Some(full_name.clone()),
                class_generics,
                method_generics: HashSet::new(),
            };
            let mut file = template_unit.file.clone();
            match &mut file.decl {
                TypeDecl::Class(class) => {
                    class.generic_params.clear();
                    self.rewrite_class(class, &scope, &mut tracker)?;
                }
                TypeDecl::Interface(interface) => {
                    interface.generic_params.clear();
                    self.rewrite_interface(interface, &scope, &mut tracker)?;
                }
            }
            file.imports = tracker.finish(&self.entries);
            self.synthetic_units.push(TypeUnit {
                source_index: template_unit.source_index,
                package: template_unit.package.clone(),
                simple_name: synthetic.simple_name,
                full_name: synthetic.full_name,
                file,
                origin: template_unit.origin,
            });
        }
        Ok(())
    }

    fn instantiate(
        &mut self,
        template_full: &str,
        type_args: Vec<TypeKey>,
        span: Span,
    ) -> Result<TypeKey, CheckError> {
        let key = (template_full.to_string(), type_args.clone());
        if let Some(full_name) = self.instances.get(&key) {
            return Ok(TypeKey::Class(full_name.clone()));
        }
        let template =
            self.entries.get(template_full).cloned().ok_or_else(|| {
                error_at(0, span, format!("unknown generic class `{template_full}`"))
            })?;
        if template.generic_params.is_empty() {
            return Err(error_at(
                template.source_index,
                span,
                format!("`{template_full}` is not a generic type"),
            ));
        }
        if type_args.len() != template.generic_params.len() {
            return Err(error_at(
                template.source_index,
                span,
                format!(
                    "generic type `{}` expects {} type argument{}, found {}",
                    template.simple_name,
                    template.generic_params.len(),
                    if template.generic_params.len() == 1 {
                        ""
                    } else {
                        "s"
                    },
                    type_args.len()
                ),
            ));
        }
        if self.instances.len() >= MAX_GENERIC_INSTANTIATIONS {
            return Err(error_at(
                template.source_index,
                span,
                "generic instantiation limit exceeded; a generic type may be recursively expanding without a finite base case",
            ));
        }

        let type_arg_repr = type_args
            .iter()
            .map(TypeKey::synthetic_repr)
            .collect::<Vec<_>>()
            .join(",");
        let simple_name = format!("{}<{}>", template.simple_name, type_arg_repr);
        let full_name = full_class_name(&template.package, &simple_name);
        if self.entries.contains_key(&full_name) {
            return Err(error_at(
                template.source_index,
                span,
                format!("generic instantiation name collision `{full_name}`"),
            ));
        }
        let template_unit_index = *self
            .template_indices
            .get(template_full)
            .expect("generic template must have a unit index");
        let entry = Entry {
            simple_name: simple_name.clone(),
            package: template.package.clone(),
            package_key: template.package_key.clone(),
            generic_params: Vec::new(),
            is_interface: template.is_interface,
            source_index: template.source_index,
            span: template.span,
        };
        self.entries.insert(full_name.clone(), entry);
        self.package_types
            .entry(template.package_key.clone())
            .or_default()
            .insert(simple_name.clone(), full_name.clone());
        self.instances.insert(key, full_name.clone());
        self.instance_info.insert(
            full_name.clone(),
            (template_full.to_string(), type_args.clone()),
        );
        self.synthetic_infos.insert(
            full_name.clone(),
            SyntheticInfo {
                template_full: template_full.to_string(),
                template_unit_index,
                type_args,
                simple_name,
                full_name: full_name.clone(),
            },
        );
        self.pending.push_back(full_name.clone());
        Ok(TypeKey::Class(full_name))
    }

    fn resolve_class_full(&self, scope: &TypeScope, simple: &str) -> Option<String> {
        if let Some(full_name) = scope.imports.get(simple) {
            return Some(full_name.clone());
        }
        self.package_types
            .get(&scope.package_key)
            .and_then(|types| types.get(simple))
            .cloned()
    }

    fn resolve_generic_key(
        &mut self,
        name: &str,
        args: &[TypeName],
        span: Span,
        scope: &TypeScope,
    ) -> Result<TypeKey, CheckError> {
        if scope.method_generics.contains(name) {
            return Err(error_at(
                scope.source_index,
                span,
                format!("method type parameter `{name}` cannot take type arguments"),
            ));
        }
        if scope.class_generics.contains_key(name) {
            return Err(error_at(
                scope.source_index,
                span,
                format!("type parameter `{name}` cannot take type arguments"),
            ));
        }
        let full_name = self
            .resolve_class_full(scope, name)
            .ok_or_else(|| error_at(scope.source_index, span, format!("unknown class `{name}`")))?;
        let entry =
            self.entries.get(&full_name).cloned().ok_or_else(|| {
                error_at(scope.source_index, span, format!("unknown class `{name}`"))
            })?;
        if entry.generic_params.is_empty() {
            return Err(error_at(
                scope.source_index,
                span,
                format!("`{name}` is not a generic type"),
            ));
        }
        if args.len() != entry.generic_params.len() {
            return Err(error_at(
                scope.source_index,
                span,
                format!(
                    "generic type `{name}` expects {} type argument{}, found {}",
                    entry.generic_params.len(),
                    if entry.generic_params.len() == 1 {
                        ""
                    } else {
                        "s"
                    },
                    args.len()
                ),
            ));
        }
        let mut type_args = Vec::with_capacity(args.len());
        for arg in args {
            let key = self.resolve_type_key(arg, scope)?;
            if key.is_void() {
                return Err(error_at(
                    scope.source_index,
                    arg.span,
                    "`void` cannot be used as a generic type argument",
                ));
            }
            type_args.push(key);
        }
        self.instantiate(&full_name, type_args, span)
    }

    fn resolve_type_key(
        &mut self,
        ty: &TypeName,
        scope: &TypeScope,
    ) -> Result<TypeKey, CheckError> {
        match &ty.kind {
            TypeNameKind::Primitive(primitive) => Ok(TypeKey::from_primitive(*primitive)),
            TypeNameKind::Me => scope
                .current_class_full
                .clone()
                .map(TypeKey::Class)
                .ok_or_else(|| {
                    error_at(
                        scope.source_index,
                        ty.span,
                        "`me` is only valid inside a class",
                    )
                }),
            TypeNameKind::Named(name) => {
                if scope.method_generics.contains(name) {
                    return Err(error_at(
                        scope.source_index,
                        ty.span,
                        format!(
                            "method type parameter `{name}` cannot be used as a generic type argument"
                        ),
                    ));
                }
                if let Some(key) = scope.class_generics.get(name) {
                    return Ok(key.clone());
                }
                let full_name = self.resolve_class_full(scope, name).ok_or_else(|| {
                    error_at(
                        scope.source_index,
                        ty.span,
                        format!("unknown class `{name}`"),
                    )
                })?;
                let entry = self.entries.get(&full_name).cloned().ok_or_else(|| {
                    error_at(
                        scope.source_index,
                        ty.span,
                        format!("unknown class `{name}`"),
                    )
                })?;
                if !entry.generic_params.is_empty() {
                    return Err(error_at(
                        scope.source_index,
                        ty.span,
                        format!(
                            "generic type `{name}` requires {} type argument{}",
                            entry.generic_params.len(),
                            if entry.generic_params.len() == 1 {
                                ""
                            } else {
                                "s"
                            }
                        ),
                    ));
                }
                Ok(TypeKey::Class(full_name))
            }
            TypeNameKind::Generic { name, args } => {
                self.resolve_generic_key(name, args, ty.span, scope)
            }
            TypeNameKind::Array(element) => {
                let element = self.resolve_type_key(element, scope)?;
                Ok(TypeKey::Array(Box::new(element)))
            }
        }
    }

    fn make_type_name(
        &self,
        key: &TypeKey,
        span: Span,
        scope: &TypeScope,
        tracker: &mut ImportTracker,
    ) -> Result<TypeName, CheckError> {
        let kind = match key {
            TypeKey::Byte => TypeNameKind::Primitive(PrimTy::Byte),
            TypeKey::Short => TypeNameKind::Primitive(PrimTy::Short),
            TypeKey::Int => TypeNameKind::Primitive(PrimTy::Int),
            TypeKey::Long => TypeNameKind::Primitive(PrimTy::Long),
            TypeKey::Float => TypeNameKind::Primitive(PrimTy::Float),
            TypeKey::Double => TypeNameKind::Primitive(PrimTy::Double),
            TypeKey::Bool => TypeNameKind::Primitive(PrimTy::Bool),
            TypeKey::Str => TypeNameKind::Primitive(PrimTy::Str),
            TypeKey::Void => TypeNameKind::Primitive(PrimTy::Void),
            TypeKey::Class(full_name) => {
                let entry = self.entries.get(full_name).ok_or_else(|| {
                    error_at(
                        scope.source_index,
                        span,
                        format!("unknown class `{full_name}`"),
                    )
                })?;
                tracker.add_class(full_name, entry, span)?;
                TypeNameKind::Named(entry.simple_name.clone())
            }
            TypeKey::Array(element) => TypeNameKind::Array(Box::new(
                self.make_type_name(element, span, scope, tracker)?,
            )),
        };
        Ok(TypeName { kind, span })
    }

    fn rewrite_type_name(
        &mut self,
        ty: &TypeName,
        scope: &TypeScope,
        tracker: &mut ImportTracker,
    ) -> Result<(TypeName, Option<TypeKey>), CheckError> {
        match &ty.kind {
            TypeNameKind::Primitive(primitive) => {
                Ok((ty.clone(), Some(TypeKey::from_primitive(*primitive))))
            }
            TypeNameKind::Me => Ok((
                ty.clone(),
                scope.current_class_full.clone().map(TypeKey::Class),
            )),
            TypeNameKind::Named(name) => {
                if scope.method_generics.contains(name) {
                    return Ok((ty.clone(), None));
                }
                if let Some(key) = scope.class_generics.get(name).cloned() {
                    let new_ty = self.make_type_name(&key, ty.span, scope, tracker)?;
                    return Ok((new_ty, Some(key)));
                }
                let Some(full_name) = self.resolve_class_full(scope, name) else {
                    return Ok((ty.clone(), None));
                };
                let entry = self.entries.get(&full_name).cloned().ok_or_else(|| {
                    error_at(
                        scope.source_index,
                        ty.span,
                        format!("unknown class `{name}`"),
                    )
                })?;
                if !entry.generic_params.is_empty() {
                    return Err(error_at(
                        scope.source_index,
                        ty.span,
                        format!(
                            "generic type `{name}` requires {} type argument{}",
                            entry.generic_params.len(),
                            if entry.generic_params.len() == 1 {
                                ""
                            } else {
                                "s"
                            }
                        ),
                    ));
                }
                Ok((ty.clone(), Some(TypeKey::Class(full_name))))
            }
            TypeNameKind::Generic { name, args } => {
                let key = self.resolve_generic_key(name, args, ty.span, scope)?;
                let new_ty = self.make_type_name(&key, ty.span, scope, tracker)?;
                Ok((new_ty, Some(key)))
            }
            TypeNameKind::Array(element) => {
                let (new_element, key) = self.rewrite_type_name(element, scope, tracker)?;
                Ok((
                    TypeName {
                        kind: TypeNameKind::Array(Box::new(new_element)),
                        span: ty.span,
                    },
                    key.map(|key| TypeKey::Array(Box::new(key))),
                ))
            }
        }
    }

    fn rewrite_class(
        &mut self,
        class: &mut ClassDecl,
        scope: &TypeScope,
        tracker: &mut ImportTracker,
    ) -> Result<(), CheckError> {
        if let Some(parent) = &mut class.parent {
            let (new_ty, _) = self.rewrite_type_name(parent, scope, tracker)?;
            *parent = new_ty;
        }
        for interface in &mut class.interfaces {
            let (new_ty, _) = self.rewrite_type_name(interface, scope, tracker)?;
            *interface = new_ty;
        }
        for member in &mut class.members {
            match member {
                Member::Field(field) => {
                    let (new_ty, _) = self.rewrite_type_name(&field.ty, scope, tracker)?;
                    field.ty = new_ty;
                    field.resolved_ty = None;
                }
                Member::Method(method) => {
                    self.rewrite_method(method, scope, tracker)?;
                }
            }
        }
        Ok(())
    }

    fn rewrite_interface(
        &mut self,
        interface: &mut InterfaceDecl,
        scope: &TypeScope,
        tracker: &mut ImportTracker,
    ) -> Result<(), CheckError> {
        for method in &mut interface.methods {
            self.rewrite_method(method, scope, tracker)?;
        }
        Ok(())
    }

    fn rewrite_method(
        &mut self,
        method: &mut MethodDecl,
        scope: &TypeScope,
        tracker: &mut ImportTracker,
    ) -> Result<(), CheckError> {
        let method_scope = scope.with_method_generics(&method.generic_params);
        let (return_ty, return_key) =
            self.rewrite_type_name(&method.return_ty, &method_scope, tracker)?;
        method.return_ty = return_ty;
        method.resolved_return_ty = None;

        let mut params = Vec::with_capacity(method.params.len());
        for param in &mut method.params {
            let (ty, key) = self.rewrite_type_name(&param.ty, &method_scope, tracker)?;
            param.ty = ty;
            param.resolved_ty = None;
            params.push((param.name.clone(), key));
        }
        let mut init_params = Vec::with_capacity(method.init_params.len());
        for param in &mut method.init_params {
            let (ty, key) = self.rewrite_type_name(&param.ty, &method_scope, tracker)?;
            param.ty = ty;
            param.resolved_ty = None;
            init_params.push((param.name.clone(), key));
        }

        let Some(body) = &mut method.body else {
            return Ok(());
        };
        let mut locals = LocalScope::new();
        for (name, key) in params {
            locals.declare(&name, key);
        }
        for (name, key) in init_params {
            locals.declare(&name, key);
        }
        let expected_return = if method.is_constructor {
            None
        } else {
            return_key.filter(|key| !key.is_void())
        };
        self.rewrite_block(
            body,
            &method_scope,
            expected_return.as_ref(),
            &mut locals,
            tracker,
        )
    }

    fn rewrite_block(
        &mut self,
        block: &mut Block,
        scope: &TypeScope,
        expected_return: Option<&TypeKey>,
        locals: &mut LocalScope,
        tracker: &mut ImportTracker,
    ) -> Result<(), CheckError> {
        locals.push();
        for stmt in &mut block.stmts {
            self.rewrite_stmt(stmt, scope, expected_return, locals, tracker)?;
        }
        locals.pop();
        Ok(())
    }

    fn rewrite_stmt(
        &mut self,
        stmt: &mut Stmt,
        scope: &TypeScope,
        expected_return: Option<&TypeKey>,
        locals: &mut LocalScope,
        tracker: &mut ImportTracker,
    ) -> Result<(), CheckError> {
        match &mut stmt.kind {
            StmtKind::Var(decl) => {
                let key = if let Some(ty) = &mut decl.ty {
                    let (new_ty, key) = self.rewrite_type_name(ty, scope, tracker)?;
                    *ty = new_ty;
                    decl.resolved_ty = None;
                    key
                } else {
                    None
                };
                let expected = key.as_ref().filter(|key| !key.is_void());
                self.rewrite_expr(&mut decl.init, expected, scope, locals, tracker)?;
                locals.declare(&decl.name, key);
            }
            StmtKind::Assign {
                target,
                op: _,
                value,
            } => {
                self.rewrite_expr(target, None, scope, locals, tracker)?;
                let expected = match &target.kind {
                    ExprKind::Ident(name) => locals.lookup_type(name).filter(|key| !key.is_void()),
                    _ => None,
                };
                self.rewrite_expr(value, expected.as_ref(), scope, locals, tracker)?;
            }
            StmtKind::Expr(expr) => {
                self.rewrite_expr(expr, None, scope, locals, tracker)?;
            }
            StmtKind::Return(Some(expr)) => {
                self.rewrite_expr(expr, expected_return, scope, locals, tracker)?;
            }
            StmtKind::Return(None) => {}
            StmtKind::If {
                cond,
                then_block,
                else_block,
            } => {
                self.rewrite_expr(cond, None, scope, locals, tracker)?;
                self.rewrite_block(then_block, scope, expected_return, locals, tracker)?;
                if let Some(else_block) = else_block {
                    self.rewrite_block(else_block, scope, expected_return, locals, tracker)?;
                }
            }
            StmtKind::While { cond, body } => {
                self.rewrite_expr(cond, None, scope, locals, tracker)?;
                self.rewrite_block(body, scope, expected_return, locals, tracker)?;
            }
            StmtKind::For { cond, step, body } => {
                self.rewrite_expr(cond, None, scope, locals, tracker)?;
                self.rewrite_block(body, scope, expected_return, locals, tracker)?;
                self.rewrite_stmt(step, scope, expected_return, locals, tracker)?;
            }
            StmtKind::Block(block) => {
                self.rewrite_block(block, scope, expected_return, locals, tracker)?;
            }
        }
        Ok(())
    }

    fn rewrite_expr(
        &mut self,
        expr: &mut Expr,
        expected: Option<&TypeKey>,
        scope: &TypeScope,
        locals: &LocalScope,
        tracker: &mut ImportTracker,
    ) -> Result<(), CheckError> {
        match &mut expr.kind {
            ExprKind::Call {
                callee,
                args,
                type_args: _,
                resolved: _,
            } => {
                if let ExprKind::Member { object, name, .. } = &mut callee.kind {
                    if name == "new"
                        && let ExprKind::Ident(class_name) = &mut object.kind
                        && !locals.contains(class_name)
                        && let Some(full_name) = self.resolve_class_full(scope, class_name)
                    {
                        let entry = self
                            .entries
                            .get(&full_name)
                            .cloned()
                            .expect("resolved class must have an entry");
                        if !entry.generic_params.is_empty() {
                            let Some(TypeKey::Class(expected_full)) = expected else {
                                return Err(error_at(
                                    scope.source_index,
                                    object.span,
                                    format!(
                                        "cannot infer generic class arguments for `{class_name}.new(...)`; use a typed declaration, return, or assignment with the concrete generic class type"
                                    ),
                                ));
                            };
                            let matches = self
                                .instance_info
                                .get(expected_full)
                                .is_some_and(|(template, _)| template == &full_name);
                            if !matches {
                                return Err(error_at(
                                    scope.source_index,
                                    object.span,
                                    format!(
                                        "cannot infer generic class arguments for `{class_name}.new(...)` from the expected type"
                                    ),
                                ));
                            }
                            let expected_entry = self
                                .entries
                                .get(expected_full)
                                .cloned()
                                .expect("expected generic instance must have an entry");
                            tracker.add_class(expected_full, &expected_entry, object.span)?;
                            *class_name = expected_entry.simple_name;
                            for arg in args {
                                self.rewrite_expr(arg, None, scope, locals, tracker)?;
                            }
                            return Ok(());
                        }
                    } else if let ExprKind::Ident(class_name) = &object.kind
                        && !locals.contains(class_name)
                        && let Some(full_name) = self.resolve_class_full(scope, class_name)
                    {
                        let entry = self
                            .entries
                            .get(&full_name)
                            .cloned()
                            .expect("resolved class must have an entry");
                        if !entry.generic_params.is_empty() {
                            return Err(error_at(
                                scope.source_index,
                                object.span,
                                format!(
                                    "cannot call static method `{name}` on generic class `{class_name}` without explicit type arguments"
                                ),
                            ));
                        }
                    }
                    self.rewrite_expr(object, None, scope, locals, tracker)?;
                } else {
                    self.rewrite_expr(callee, None, scope, locals, tracker)?;
                }
                for arg in args {
                    self.rewrite_expr(arg, None, scope, locals, tracker)?;
                }
            }
            ExprKind::Member { object, .. } => {
                self.rewrite_expr(object, None, scope, locals, tracker)?;
            }
            ExprKind::Unary { expr: inner, .. } => {
                self.rewrite_expr(inner, None, scope, locals, tracker)?;
            }
            ExprKind::Binary { lhs, rhs, .. } => {
                self.rewrite_expr(lhs, None, scope, locals, tracker)?;
                self.rewrite_expr(rhs, None, scope, locals, tracker)?;
            }
            ExprKind::ArrayNew {
                element,
                length,
                init,
            } => {
                let (new_element, element_key) = self.rewrite_type_name(element, scope, tracker)?;
                *element = new_element;
                self.rewrite_expr(length, None, scope, locals, tracker)?;
                match init {
                    ArrayInit::List(elements) => {
                        for element_expr in elements {
                            self.rewrite_expr(
                                element_expr,
                                element_key.as_ref(),
                                scope,
                                locals,
                                tracker,
                            )?;
                        }
                    }
                    ArrayInit::Fill { param, body, .. } => {
                        let mut fill_locals = locals.clone();
                        fill_locals.push();
                        fill_locals.declare(param, Some(TypeKey::Int));
                        self.rewrite_block(
                            body,
                            scope,
                            element_key.as_ref(),
                            &mut fill_locals,
                            tracker,
                        )?;
                    }
                }
            }
            ExprKind::Index { object, index } => {
                self.rewrite_expr(object, None, scope, locals, tracker)?;
                self.rewrite_expr(index, None, scope, locals, tracker)?;
            }
            _ => {}
        }
        Ok(())
    }
}
