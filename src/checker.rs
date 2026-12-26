use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::native::{self, NativeImpl};
use crate::program::{MainUnit, Program, TypeUnit, UnitOrigin, package_key};
use crate::source::Span;
use crate::types::{Type, type_from_float_suffix, type_from_int_suffix};

#[derive(Clone, Debug)]
pub struct CheckError {
    pub source_index: usize,
    pub span: Span,
    pub message: String,
}

impl CheckError {
    fn new(source_index: usize, span: Span, message: impl Into<String>) -> Self {
        Self {
            source_index,
            span,
            message: message.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeKind {
    Class,
    Interface,
}

#[derive(Clone, Debug)]
pub struct FieldInfo {
    pub name: String,
    pub ty: Type,
    pub visibility: Visibility,
    pub owner: usize,
}

#[derive(Clone, Debug)]
pub struct ParamInfo {
    pub name: String,
    pub ty: Type,
}

#[derive(Clone, Debug)]
pub struct MethodInfo {
    pub name: String,
    pub owner: usize,
    pub scope: Scope,
    pub visibility: Visibility,
    pub generic_params: Vec<String>,
    pub return_ty: Type,
    pub params: Vec<ParamInfo>,
    pub init_param: Option<ParamInfo>,
    pub is_abstract: bool,
    pub is_native: bool,
    pub is_constructor: bool,
    pub slot: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct ConstructorInfo {
    pub method: MethodInfo,
    pub explicit: bool,
}

#[derive(Clone, Debug)]
pub struct SlotInfo {
    pub name: String,
    pub return_ty: Type,
    pub params: Vec<ParamInfo>,
}

#[derive(Clone, Debug)]
pub struct TypeInfo {
    pub full_name: String,
    pub simple_name: String,
    pub kind: TypeKind,
    pub is_abstract: bool,
    pub parent: Option<usize>,
    pub interfaces: Vec<usize>,
    pub own_fields: Vec<FieldInfo>,
    pub field_map: HashMap<String, FieldInfo>,
    pub static_fields: HashMap<String, FieldInfo>,
    pub own_instance_methods: Vec<MethodInfo>,
    pub instance_methods: HashMap<String, Vec<MethodInfo>>,
    pub own_generic_instance_methods: Vec<MethodInfo>,
    pub generic_instance_methods: HashMap<String, MethodInfo>,
    pub generic_static_methods: HashMap<String, MethodInfo>,
    pub static_methods: HashMap<String, Vec<MethodInfo>>,
    pub constructor: Option<ConstructorInfo>,
    pub vtable: Vec<Option<usize>>,
    pub span: Span,
    pub source_index: usize,
    pub member_names: HashSet<String>,
}

#[derive(Clone, Debug)]
pub struct ProgramInfo {
    pub types: Vec<TypeInfo>,
    pub slots: Vec<SlotInfo>,
    pub type_by_full: HashMap<String, usize>,
}

pub fn check(program: &mut Program) -> Result<ProgramInfo, CheckError> {
    let Program { main, types, .. } = program;

    let index = build_index(main, types)?;
    let info = build_type_info(types, &index)?;
    check_type_bodies(types, &index, &info.types)?;
    check_main_body(main, &index, &info.types)?;
    Ok(info)
}

#[derive(Clone, Debug)]
struct UnitCtx {
    source_index: usize,
    package_key: String,
    current_class_full: Option<String>,
    imports: HashMap<String, String>,
}

struct Index {
    main_ctx: UnitCtx,
    type_ctxs: Vec<UnitCtx>,
    type_by_full: HashMap<String, usize>,
    package_types: HashMap<String, HashMap<String, usize>>,
    type_full_names: Vec<String>,
}

impl Index {
    fn resolve_class_simple(&self, ctx: &UnitCtx, simple: &str) -> Option<String> {
        if let Some(full) = ctx.imports.get(simple) {
            return Some(full.clone());
        }
        if let Some(full) = self
            .package_types
            .get(&ctx.package_key)
            .and_then(|classes| classes.get(simple))
            .map(|index| self.type_full_names[*index].clone())
        {
            return Some(full);
        }
        let root = match simple {
            "Object" => native::OBJECT_FULL,
            "Class" => native::CLASS_FULL,
            _ => return None,
        };
        self.type_by_full
            .contains_key(root)
            .then(|| root.to_string())
    }

    fn resolve_type(&self, ctx: &UnitCtx, name: &TypeName) -> Result<Type, CheckError> {
        self.resolve_type_in_scope(ctx, name, &HashSet::new())
    }

    fn resolve_type_in_scope(
        &self,
        ctx: &UnitCtx,
        name: &TypeName,
        type_params: &HashSet<String>,
    ) -> Result<Type, CheckError> {
        match &name.kind {
            TypeNameKind::Primitive(primitive) => Ok(match primitive {
                PrimTy::Byte => Type::Byte,
                PrimTy::Short => Type::Short,
                PrimTy::Int => Type::Int,
                PrimTy::Long => Type::Long,
                PrimTy::Float => Type::Float,
                PrimTy::Double => Type::Double,
                PrimTy::Bool => Type::Bool,
                PrimTy::Str => Type::Str,
                PrimTy::Void => Type::Void,
            }),
            TypeNameKind::Me => match &ctx.current_class_full {
                Some(full) if !full.is_empty() => Ok(Type::Class(full.clone())),
                _ => Err(CheckError::new(
                    ctx.source_index,
                    name.span,
                    "`me` is only valid inside a class",
                )),
            },
            TypeNameKind::Named(simple) => {
                if type_params.contains(simple) {
                    return Ok(Type::Param(simple.clone()));
                }
                match self.resolve_class_simple(ctx, simple) {
                    Some(full) => Ok(Type::Class(full)),
                    None => Err(CheckError::new(
                        ctx.source_index,
                        name.span,
                        format!("unknown class `{simple}`"),
                    )),
                }
            }
            TypeNameKind::Generic { .. } => Err(CheckError::new(
                ctx.source_index,
                name.span,
                "generic class types must be specialized before checking",
            )),
            TypeNameKind::Array(element) => {
                let element_ty = self.resolve_type_in_scope(ctx, element, type_params)?;
                if element_ty == Type::Void {
                    return Err(CheckError::new(
                        ctx.source_index,
                        element.span,
                        "`void` cannot be an array element type",
                    ));
                }
                Ok(Type::Array(Box::new(element_ty)))
            }
        }
    }
}

fn decl_span(file: &TypeFile) -> Span {
    match &file.decl {
        TypeDecl::Class(class) => class.span,
        TypeDecl::Interface(interface) => interface.span,
    }
}

fn decl_kind(file: &TypeFile) -> TypeKind {
    match &file.decl {
        TypeDecl::Class(_) => TypeKind::Class,
        TypeDecl::Interface(_) => TypeKind::Interface,
    }
}

fn build_index(main: &MainUnit, types: &[TypeUnit]) -> Result<Index, CheckError> {
    let mut type_by_full = HashMap::new();
    let mut package_types: HashMap<String, HashMap<String, usize>> = HashMap::new();
    let mut type_full_names = Vec::with_capacity(types.len());

    for (index, unit) in types.iter().enumerate() {
        let span = decl_span(&unit.file);
        if unit.full_name.starts_with("ketla.") && unit.origin != UnitOrigin::Stdlib {
            return Err(CheckError::new(
                unit.source_index,
                span,
                "package `ketla` is reserved for the standard library",
            ));
        }
        if type_by_full.insert(unit.full_name.clone(), index).is_some() {
            return Err(CheckError::new(
                unit.source_index,
                span,
                format!("class `{}` is declared more than once", unit.full_name),
            ));
        }
        let package_map = package_types.entry(package_key(&unit.package)).or_default();
        if package_map
            .insert(unit.simple_name.clone(), index)
            .is_some()
        {
            return Err(CheckError::new(
                unit.source_index,
                span,
                format!(
                    "class `{}` is declared more than once in its package",
                    unit.simple_name
                ),
            ));
        }
        type_full_names.push(unit.full_name.clone());
    }

    let main_ctx = build_unit_ctx(
        main.source_index,
        &main.package,
        None,
        &main.file.imports,
        &type_by_full,
        &package_types,
        &type_full_names,
    )?;
    let mut type_ctxs = Vec::with_capacity(types.len());
    for unit in types.iter() {
        type_ctxs.push(build_unit_ctx(
            unit.source_index,
            &unit.package,
            Some(unit.full_name.clone()),
            &unit.file.imports,
            &type_by_full,
            &package_types,
            &type_full_names,
        )?);
    }

    Ok(Index {
        main_ctx,
        type_ctxs,
        type_by_full,
        package_types,
        type_full_names,
    })
}

#[allow(clippy::too_many_arguments)]
fn build_unit_ctx(
    source_index: usize,
    package: &[String],
    current_class_full: Option<String>,
    imports: &[Import],
    type_by_full: &HashMap<String, usize>,
    package_types: &HashMap<String, HashMap<String, usize>>,
    type_full_names: &[String],
) -> Result<UnitCtx, CheckError> {
    let package_key_value = package_key(package);
    let mut resolved = HashMap::new();

    for import in imports {
        let full = import.segments.join(".");
        if !type_by_full.contains_key(&full) {
            return Err(CheckError::new(
                source_index,
                import.span,
                format!("unresolved import `{full}`"),
            ));
        }
        let simple = import
            .segments
            .last()
            .cloned()
            .unwrap_or_else(|| full.clone());

        if resolved.insert(simple.clone(), full.clone()).is_some() {
            return Err(CheckError::new(
                source_index,
                import.span,
                format!("duplicate import of `{simple}`"),
            ));
        }

        if let Some(same_package) = package_types
            .get(&package_key_value)
            .and_then(|classes| classes.get(&simple))
        {
            let same_full = &type_full_names[*same_package];
            if same_full != &full {
                return Err(CheckError::new(
                    source_index,
                    import.span,
                    format!("import `{simple}` conflicts with class `{same_full}` in this package"),
                ));
            }
        }
    }

    Ok(UnitCtx {
        source_index,
        package_key: package_key_value,
        current_class_full,
        imports: resolved,
    })
}

fn build_type_info(types: &mut [TypeUnit], index: &Index) -> Result<ProgramInfo, CheckError> {
    let kinds: Vec<TypeKind> = types.iter().map(|unit| decl_kind(&unit.file)).collect();
    let mut infos = Vec::with_capacity(types.len());

    for (type_index, unit) in types.iter_mut().enumerate() {
        match &unit.file.decl {
            TypeDecl::Class(class) if !class.generic_params.is_empty() => {
                return Err(CheckError::new(
                    unit.source_index,
                    class.span,
                    "generic classes must be specialized before checking",
                ));
            }
            TypeDecl::Interface(interface) if !interface.generic_params.is_empty() => {
                return Err(CheckError::new(
                    unit.source_index,
                    interface.span,
                    "generic interfaces must be specialized before checking",
                ));
            }
            _ => {}
        }
        let ctx = &index.type_ctxs[type_index];
        let full_name = unit.full_name.clone();
        let simple_name = unit.simple_name.clone();
        let info = match &mut unit.file.decl {
            TypeDecl::Class(class) => build_raw_class(
                type_index,
                &full_name,
                &simple_name,
                ctx,
                class,
                index,
                &kinds,
            )?,
            TypeDecl::Interface(interface) => {
                build_raw_interface(type_index, &full_name, &simple_name, ctx, interface, index)?
            }
        };
        infos.push(info);
    }

    let order = class_order(&infos)?;
    let mut slots = Vec::new();
    assign_interface_slots(&mut infos, &mut slots);
    for class_index in order {
        process_class(&mut infos, class_index, &mut slots)?;
    }
    compute_vtables(&mut infos, slots.len());

    Ok(ProgramInfo {
        types: infos,
        slots,
        type_by_full: index.type_by_full.clone(),
    })
}

fn resolve_named_type_index(
    index: &Index,
    ctx: &UnitCtx,
    ty: &TypeName,
    kinds: &[TypeKind],
    expected: TypeKind,
    expected_word: &str,
) -> Result<usize, CheckError> {
    let TypeNameKind::Named(simple) = &ty.kind else {
        return Err(CheckError::new(
            ctx.source_index,
            ty.span,
            format!("expected a{} {expected_word} name", article(expected_word)),
        ));
    };
    let Some(full) = index.resolve_class_simple(ctx, simple) else {
        return Err(CheckError::new(
            ctx.source_index,
            ty.span,
            format!("unknown type `{simple}`"),
        ));
    };
    let Some(&type_index) = index.type_by_full.get(&full) else {
        return Err(CheckError::new(
            ctx.source_index,
            ty.span,
            format!("built-in class `{full}` cannot be used here"),
        ));
    };
    if kinds[type_index] != expected {
        return Err(CheckError::new(
            ctx.source_index,
            ty.span,
            format!(
                "`{simple}` is not a{} {expected_word}",
                article(expected_word)
            ),
        ));
    }
    Ok(type_index)
}

fn article(word: &str) -> &'static str {
    if word
        .chars()
        .next()
        .is_some_and(|ch| matches!(ch, 'a' | 'e' | 'i' | 'o' | 'u'))
    {
        "n"
    } else {
        ""
    }
}

fn visibility_word(visibility: Visibility) -> &'static str {
    match visibility {
        Visibility::Public => "public",
        Visibility::Protected => "protected",
        Visibility::Private => "private",
    }
}

fn resolve_param_list(
    index: &Index,
    ctx: &UnitCtx,
    params: &mut [Param],
    seen: &mut HashSet<String>,
    type_params: &HashSet<String>,
) -> Result<Vec<ParamInfo>, CheckError> {
    let mut resolved = Vec::with_capacity(params.len());
    for param in params {
        let ty = index.resolve_type_in_scope(ctx, &param.ty, type_params)?;
        if ty == Type::Void {
            return Err(CheckError::new(
                ctx.source_index,
                param.ty.span,
                "`void` cannot be used as a parameter type",
            ));
        }
        if !seen.insert(param.name.clone()) {
            return Err(CheckError::new(
                ctx.source_index,
                param.name_span,
                format!("parameter `{}` is declared more than once", param.name),
            ));
        }
        param.resolved_ty = Some(ty.clone());
        resolved.push(ParamInfo {
            name: param.name.clone(),
            ty,
        });
    }
    Ok(resolved)
}

fn build_raw_class(
    type_index: usize,
    full_name: &str,
    simple_name: &str,
    ctx: &UnitCtx,
    class: &mut ClassDecl,
    index: &Index,
    kinds: &[TypeKind],
) -> Result<TypeInfo, CheckError> {
    let current_full = full_name.to_string();
    let parent = match &class.parent {
        Some(parent) => Some(resolve_named_type_index(
            index,
            ctx,
            parent,
            kinds,
            TypeKind::Class,
            "class",
        )?),
        None if current_full == native::OBJECT_FULL => None,
        None => {
            let Some(root) = index.type_by_full.get(native::OBJECT_FULL).copied() else {
                return Err(CheckError::new(
                    ctx.source_index,
                    class.span,
                    "the KDK must define the root class `ketla.lang.Object`",
                ));
            };
            Some(root)
        }
    };

    let mut interfaces = Vec::new();
    let mut interface_set = HashSet::new();
    for interface in &class.interfaces {
        let interface_index = resolve_named_type_index(
            index,
            ctx,
            interface,
            kinds,
            TypeKind::Interface,
            "interface",
        )?;
        if !interface_set.insert(interface_index) {
            return Err(CheckError::new(
                ctx.source_index,
                interface.span,
                format!(
                    "interface `{}` is listed more than once",
                    index.type_full_names[interface_index]
                ),
            ));
        }
        interfaces.push(interface_index);
    }

    let mut own_fields = Vec::new();
    let mut static_fields: HashMap<String, FieldInfo> = HashMap::new();
    let mut own_instance_methods: Vec<MethodInfo> = Vec::new();
    let mut own_generic_instance_methods: Vec<MethodInfo> = Vec::new();
    let mut generic_static_methods: HashMap<String, MethodInfo> = HashMap::new();
    let mut static_methods: HashMap<String, Vec<MethodInfo>> = HashMap::new();
    let mut constructor = None;
    let mut declared = HashSet::new();

    for member in &mut class.members {
        match member {
            Member::Field(field) => {
                let ty = index.resolve_type(ctx, &field.ty)?;
                if ty == Type::Void {
                    return Err(CheckError::new(
                        ctx.source_index,
                        field.ty.span,
                        "`void` cannot be used as a field type",
                    ));
                }
                if !declared.insert(field.name.clone()) {
                    return Err(CheckError::new(
                        ctx.source_index,
                        field.span,
                        format!("member `{}` is declared more than once", field.name),
                    ));
                }
                field.resolved_ty = Some(ty.clone());
                let info = FieldInfo {
                    name: field.name.clone(),
                    ty,
                    visibility: field.visibility,
                    owner: type_index,
                };
                if field.scope == Scope::Static {
                    static_fields.insert(field.name.clone(), info);
                } else {
                    own_fields.push(info);
                }
            }
            Member::Method(method) => {
                let is_constructor = method.is_constructor;
                let mut type_params = HashSet::new();
                for generic_param in &method.generic_params {
                    if !type_params.insert(generic_param.clone()) {
                        return Err(CheckError::new(
                            ctx.source_index,
                            method.span,
                            format!(
                                "generic parameter `{generic_param}` is declared more than once"
                            ),
                        ));
                    }
                }
                let is_generic = !type_params.is_empty();
                if is_constructor && method.name != "new" {
                    return Err(CheckError::new(
                        ctx.source_index,
                        method.name_span,
                        "a constructor must be named `new`",
                    ));
                }
                if !is_constructor && method.name == "new" {
                    return Err(CheckError::new(
                        ctx.source_index,
                        method.name_span,
                        "`new` is reserved for the constructor",
                    ));
                }
                if is_constructor && is_generic {
                    return Err(CheckError::new(
                        ctx.source_index,
                        method.span,
                        "a constructor cannot declare generic parameters",
                    ));
                }

                let return_ty =
                    index.resolve_type_in_scope(ctx, &method.return_ty, &type_params)?;
                method.resolved_return_ty = Some(return_ty.clone());

                if is_constructor {
                    if method.scope != Scope::Static {
                        return Err(CheckError::new(
                            ctx.source_index,
                            method.span,
                            "a constructor must be declared `stic`",
                        ));
                    }
                    if return_ty != Type::Class(current_full.clone()) {
                        return Err(CheckError::new(
                            ctx.source_index,
                            method.return_ty.span,
                            "a constructor must return its own class",
                        ));
                    }
                    if method.body.is_none() {
                        return Err(CheckError::new(
                            ctx.source_index,
                            method.span,
                            "a constructor must have a body",
                        ));
                    }
                }

                let mut param_names = HashSet::new();
                let params = resolve_param_list(
                    index,
                    ctx,
                    &mut method.params,
                    &mut param_names,
                    &type_params,
                )?;
                let init_params = resolve_param_list(
                    index,
                    ctx,
                    &mut method.init_params,
                    &mut param_names,
                    &type_params,
                )?;

                let init_param = if is_constructor {
                    if init_params.len() != 1 {
                        return Err(CheckError::new(
                            ctx.source_index,
                            method.name_span,
                            "a constructor must declare exactly one `init` parameter",
                        ));
                    }
                    let param = init_params[0].clone();
                    if param.ty != Type::Class(current_full.clone()) {
                        return Err(CheckError::new(
                            ctx.source_index,
                            method.init_params[0].ty.span,
                            "the `init` parameter must have the constructor's class type",
                        ));
                    }
                    Some(param)
                } else {
                    if !init_params.is_empty() {
                        return Err(CheckError::new(
                            ctx.source_index,
                            method.name_span,
                            "only the constructor `new` may have an `init` clause",
                        ));
                    }
                    None
                };

                if is_constructor && constructor.is_some() {
                    return Err(CheckError::new(
                        ctx.source_index,
                        method.span,
                        format!("member `{}` is declared more than once", method.name),
                    ));
                }

                if method.is_native {
                    if method.body.is_some() {
                        return Err(CheckError::new(
                            ctx.source_index,
                            method.span,
                            "a native method must not have a body",
                        ));
                    }
                    if method.is_constructor {
                        return Err(CheckError::new(
                            ctx.source_index,
                            method.span,
                            "a native method cannot be a constructor",
                        ));
                    }
                    if !method.init_params.is_empty() {
                        return Err(CheckError::new(
                            ctx.source_index,
                            method.name_span,
                            "only a constructor may have an `init` clause",
                        ));
                    }
                    let Some(implementation) = native::lookup(&current_full, &method.name) else {
                        return Err(CheckError::new(
                            ctx.source_index,
                            method.span,
                            format!(
                                "native method `{}` has no compiler implementation",
                                method.name
                            ),
                        ));
                    };
                    match implementation {
                        NativeImpl::Println(_) => {
                            if method.generic_params.len() != 1 {
                                return Err(CheckError::new(
                                    ctx.source_index,
                                    method.span,
                                    "the native `println` method must declare one generic parameter",
                                ));
                            }
                        }
                        NativeImpl::DataLabel(_) => {
                            if method.scope != Scope::Static || !method.params.is_empty() {
                                return Err(CheckError::new(
                                    ctx.source_index,
                                    method.span,
                                    "this native method must be static and take no arguments",
                                ));
                            }
                        }
                        NativeImpl::Runtime(_) => {
                            if !method.generic_params.is_empty() {
                                return Err(CheckError::new(
                                    ctx.source_index,
                                    method.span,
                                    "a native method backed by a runtime function cannot be generic",
                                ));
                            }
                        }
                    }
                }

                if is_generic && method.body.is_none() && !method.is_native {
                    return Err(CheckError::new(
                        ctx.source_index,
                        method.span,
                        "a generic method must have a body",
                    ));
                }
                let is_abstract = method.body.is_none() && !method.is_native;
                if is_abstract {
                    if !class.is_abstract {
                        return Err(CheckError::new(
                            ctx.source_index,
                            method.span,
                            "only an abstract class may declare abstract methods",
                        ));
                    }
                    if is_constructor {
                        return Err(CheckError::new(
                            ctx.source_index,
                            method.span,
                            "a constructor cannot be abstract",
                        ));
                    }
                    if method.scope == Scope::Static {
                        return Err(CheckError::new(
                            ctx.source_index,
                            method.span,
                            "an abstract method cannot be static",
                        ));
                    }
                    if method.visibility == Visibility::Private {
                        return Err(CheckError::new(
                            ctx.source_index,
                            method.span,
                            "an abstract method cannot be private",
                        ));
                    }
                }

                let info = MethodInfo {
                    name: method.name.clone(),
                    owner: type_index,
                    scope: method.scope,
                    visibility: method.visibility,
                    generic_params: method.generic_params.clone(),
                    return_ty,
                    params,
                    init_param,
                    is_abstract,
                    is_native: method.is_native,
                    is_constructor,
                    slot: None,
                };
                if is_constructor {
                    constructor = Some(ConstructorInfo {
                        method: info,
                        explicit: true,
                    });
                } else if is_generic {
                    if method.scope == Scope::Static {
                        if generic_static_methods.contains_key(&method.name) {
                            return Err(CheckError::new(
                                ctx.source_index,
                                method.span,
                                format!("member `{}` is declared more than once", method.name),
                            ));
                        }
                        generic_static_methods.insert(method.name.clone(), info);
                    } else {
                        if own_generic_instance_methods
                            .iter()
                            .any(|method| method.name == info.name)
                        {
                            return Err(CheckError::new(
                                ctx.source_index,
                                method.span,
                                format!("member `{}` is declared more than once", method.name),
                            ));
                        }
                        own_generic_instance_methods.push(info);
                    }
                } else if method.scope == Scope::Static {
                    let overloads = static_methods.entry(method.name.clone()).or_default();
                    if overloads
                        .iter()
                        .any(|existing| same_params(existing, &info))
                    {
                        return Err(CheckError::new(
                            ctx.source_index,
                            method.span,
                            format!("method `{}` is declared more than once", method.name),
                        ));
                    }
                    overloads.push(info);
                } else {
                    own_instance_methods.push(info);
                }
            }
        }
    }

    for field in own_fields.iter().chain(static_fields.values()) {
        if own_instance_methods
            .iter()
            .any(|method| method.name == field.name)
            || own_generic_instance_methods
                .iter()
                .any(|method| method.name == field.name)
            || static_methods.contains_key(&field.name)
            || generic_static_methods.contains_key(&field.name)
        {
            return Err(CheckError::new(
                ctx.source_index,
                class.span,
                format!("member `{}` is declared more than once", field.name),
            ));
        }
    }

    Ok(TypeInfo {
        full_name: current_full,
        simple_name: simple_name.to_string(),
        kind: TypeKind::Class,
        is_abstract: class.is_abstract,
        parent,
        interfaces,
        own_fields,
        field_map: HashMap::new(),
        static_fields,
        own_instance_methods,
        instance_methods: HashMap::new(),
        own_generic_instance_methods,
        generic_instance_methods: HashMap::new(),
        generic_static_methods,
        static_methods,
        constructor,
        vtable: Vec::new(),
        span: class.span,
        source_index: ctx.source_index,
        member_names: HashSet::new(),
    })
}

fn build_raw_interface(
    type_index: usize,
    full_name: &str,
    simple_name: &str,
    ctx: &UnitCtx,
    interface: &mut InterfaceDecl,
    index: &Index,
) -> Result<TypeInfo, CheckError> {
    let mut own_instance_methods = Vec::new();
    let mut own_generic_instance_methods = Vec::new();
    let mut generic_instance_methods = HashMap::new();
    let mut declared = HashSet::new();

    for method in &mut interface.methods {
        let mut type_params = HashSet::new();
        for generic_param in &method.generic_params {
            if !type_params.insert(generic_param.clone()) {
                return Err(CheckError::new(
                    ctx.source_index,
                    method.span,
                    format!("generic parameter `{generic_param}` is declared more than once"),
                ));
            }
        }
        if method.is_native {
            return Err(CheckError::new(
                ctx.source_index,
                method.span,
                "interface methods cannot be marked `native`",
            ));
        }
        if method.is_constructor || method.name == "new" {
            return Err(CheckError::new(
                ctx.source_index,
                method.name_span,
                "an interface cannot declare a constructor",
            ));
        }
        if method.body.is_some() {
            return Err(CheckError::new(
                ctx.source_index,
                method.span,
                "an interface method cannot have a body",
            ));
        }
        if method.scope != Scope::Instance || method.visibility != Visibility::Public {
            return Err(CheckError::new(
                ctx.source_index,
                method.span,
                "interface methods are implicitly public instance methods",
            ));
        }
        if !method.init_params.is_empty() {
            return Err(CheckError::new(
                ctx.source_index,
                method.name_span,
                "only a constructor may have an `init` clause",
            ));
        }
        let return_ty = index.resolve_type_in_scope(ctx, &method.return_ty, &type_params)?;
        method.resolved_return_ty = Some(return_ty.clone());
        let mut param_names = HashSet::new();
        let params = resolve_param_list(
            index,
            ctx,
            &mut method.params,
            &mut param_names,
            &type_params,
        )?;
        let info = MethodInfo {
            name: method.name.clone(),
            owner: type_index,
            scope: Scope::Instance,
            visibility: Visibility::Public,
            generic_params: method.generic_params.clone(),
            return_ty,
            params,
            init_param: None,
            is_abstract: true,
            is_native: false,
            is_constructor: false,
            slot: None,
        };
        if method.generic_params.is_empty() {
            if generic_instance_methods.contains_key(&method.name)
                || own_instance_methods
                    .iter()
                    .any(|existing| same_params(existing, &info))
            {
                return Err(CheckError::new(
                    ctx.source_index,
                    method.span,
                    format!(
                        "interface method `{}` is declared more than once",
                        method.name
                    ),
                ));
            }
            own_instance_methods.push(info);
        } else {
            if generic_instance_methods.contains_key(&method.name)
                || own_instance_methods
                    .iter()
                    .any(|existing| existing.name == method.name)
            {
                return Err(CheckError::new(
                    ctx.source_index,
                    method.span,
                    format!(
                        "interface method `{}` is declared more than once",
                        method.name
                    ),
                ));
            }
            generic_instance_methods.insert(method.name.clone(), info.clone());
            own_generic_instance_methods.push(info);
        }
        declared.insert(method.name.clone());
    }

    Ok(TypeInfo {
        full_name: full_name.to_string(),
        simple_name: simple_name.to_string(),
        kind: TypeKind::Interface,
        is_abstract: true,
        parent: None,
        interfaces: Vec::new(),
        own_fields: Vec::new(),
        field_map: HashMap::new(),
        static_fields: HashMap::new(),
        own_instance_methods,
        instance_methods: HashMap::new(),
        own_generic_instance_methods,
        generic_instance_methods,
        generic_static_methods: HashMap::new(),
        static_methods: HashMap::new(),
        constructor: None,
        vtable: Vec::new(),
        span: interface.span,
        source_index: ctx.source_index,
        member_names: declared,
    })
}

fn class_order(infos: &[TypeInfo]) -> Result<Vec<usize>, CheckError> {
    fn visit(
        index: usize,
        infos: &[TypeInfo],
        state: &mut [u8],
        order: &mut Vec<usize>,
    ) -> Result<(), CheckError> {
        if state[index] == 2 {
            return Ok(());
        }
        if state[index] == 1 {
            return Err(CheckError::new(
                infos[index].source_index,
                infos[index].span,
                "inheritance cycle detected",
            ));
        }
        state[index] = 1;
        if let Some(parent) = infos[index].parent {
            visit(parent, infos, state, order)?;
        }
        state[index] = 2;
        order.push(index);
        Ok(())
    }

    let mut state = vec![0u8; infos.len()];
    let mut order = Vec::new();
    for (index, info) in infos.iter().enumerate() {
        if info.kind == TypeKind::Class {
            visit(index, infos, &mut state, &mut order)?;
        }
    }
    Ok(order)
}

fn assign_interface_slots(infos: &mut [TypeInfo], slots: &mut Vec<SlotInfo>) {
    for info in infos.iter_mut() {
        if info.kind != TypeKind::Interface {
            continue;
        }
        let mut methods = HashMap::new();
        for method in &mut info.own_instance_methods {
            let slot = slots.len();
            slots.push(SlotInfo {
                name: method.name.clone(),
                return_ty: method.return_ty.clone(),
                params: method.params.clone(),
            });
            method.slot = Some(slot);
            methods
                .entry(method.name.clone())
                .or_insert_with(Vec::new)
                .push(method.clone());
        }
        info.instance_methods = methods;
    }
}

fn same_signature(left: &MethodInfo, right: &MethodInfo) -> bool {
    if left.generic_params.len() != right.generic_params.len() {
        return false;
    }
    let bindings: HashMap<String, Type> = right
        .generic_params
        .iter()
        .cloned()
        .zip(
            left.generic_params
                .iter()
                .map(|name| Type::Param(name.clone())),
        )
        .collect();
    left.return_ty == right.return_ty.substitute(&bindings)
        && left.params.len() == right.params.len()
        && left
            .params
            .iter()
            .zip(right.params.iter())
            .all(|(l, r)| l.ty == r.ty.substitute(&bindings))
}

fn same_params(left: &MethodInfo, right: &MethodInfo) -> bool {
    left.params.len() == right.params.len()
        && left
            .params
            .iter()
            .zip(right.params.iter())
            .all(|(l, r)| l.ty == r.ty)
}

fn find_method_by_params(
    methods: &[MethodInfo],
    name: &str,
    params: &[ParamInfo],
) -> Option<usize> {
    methods.iter().position(|method| {
        method.name == name
            && method.params.len() == params.len()
            && method
                .params
                .iter()
                .zip(params.iter())
                .all(|(left, right)| left.ty == right.ty)
    })
}

fn visibility_rank(visibility: Visibility) -> u8 {
    match visibility {
        Visibility::Private => 0,
        Visibility::Protected => 1,
        Visibility::Public => 2,
    }
}

fn process_class(
    infos: &mut [TypeInfo],
    type_index: usize,
    slots: &mut Vec<SlotInfo>,
) -> Result<(), CheckError> {
    let snapshot = infos[type_index].clone();
    let parent_info = snapshot.parent.map(|parent| infos[parent].clone());
    let parent_instance_methods = parent_info
        .as_ref()
        .map(|parent| parent.instance_methods.clone())
        .unwrap_or_default();
    let mut field_map = parent_info
        .as_ref()
        .map(|parent| parent.field_map.clone())
        .unwrap_or_default();
    let mut instance_methods = parent_instance_methods.clone();
    let mut generic_instance_methods = parent_info
        .as_ref()
        .map(|parent| parent.generic_instance_methods.clone())
        .unwrap_or_default();
    let mut member_names = parent_info
        .as_ref()
        .map(|parent| parent.member_names.clone())
        .unwrap_or_default();

    let own_fields = std::mem::take(&mut infos[type_index].own_fields);
    let mut own_instance_methods = std::mem::take(&mut infos[type_index].own_instance_methods);
    let own_generic_instance_methods =
        std::mem::take(&mut infos[type_index].own_generic_instance_methods);
    let own_interfaces = std::mem::take(&mut infos[type_index].interfaces);
    let static_names: Vec<String> = infos[type_index].static_methods.keys().cloned().collect();
    let static_generic_names: Vec<String> = infos[type_index]
        .generic_static_methods
        .keys()
        .cloned()
        .collect();
    let explicit_constructor = infos[type_index].constructor.clone();

    for field in &own_fields {
        if member_names.contains(&field.name) {
            return Err(CheckError::new(
                snapshot.source_index,
                snapshot.span,
                format!("field `{}` conflicts with an inherited member", field.name),
            ));
        }
        field_map.insert(field.name.clone(), field.clone());
        member_names.insert(field.name.clone());
    }

    for name in snapshot.static_fields.keys() {
        if member_names.contains(name) {
            return Err(CheckError::new(
                snapshot.source_index,
                snapshot.span,
                format!("static field `{name}` conflicts with an inherited member"),
            ));
        }
        member_names.insert(name.clone());
    }

    for method in &mut own_instance_methods {
        let matching = instance_methods
            .get(&method.name)
            .and_then(|methods| find_method_by_params(methods, &method.name, &method.params));
        if let Some(index) = matching {
            let parent_method = instance_methods[&method.name][index].clone();
            if parent_method.owner == type_index {
                return Err(CheckError::new(
                    snapshot.source_index,
                    snapshot.span,
                    format!("method `{}` is declared more than once", method.name),
                ));
            }
            if parent_method.visibility == Visibility::Private {
                return Err(CheckError::new(
                    snapshot.source_index,
                    snapshot.span,
                    format!("method `{}` cannot override a private method", method.name),
                ));
            }
            if method.name == "getClass"
                && infos[parent_method.owner].full_name == native::OBJECT_FULL
            {
                return Err(CheckError::new(
                    snapshot.source_index,
                    snapshot.span,
                    "`getClass` is final and cannot be overridden",
                ));
            }
            if method.is_abstract && !parent_method.is_abstract {
                return Err(CheckError::new(
                    snapshot.source_index,
                    snapshot.span,
                    format!(
                        "method `{}` cannot make a concrete inherited method abstract",
                        method.name
                    ),
                ));
            }
            if !same_signature(method, &parent_method) {
                return Err(CheckError::new(
                    snapshot.source_index,
                    snapshot.span,
                    format!(
                        "method `{}` conflicts with the inherited method signature",
                        method.name
                    ),
                ));
            }
            if visibility_rank(method.visibility) < visibility_rank(parent_method.visibility) {
                return Err(CheckError::new(
                    snapshot.source_index,
                    snapshot.span,
                    format!(
                        "overriding method `{}` cannot reduce visibility",
                        method.name
                    ),
                ));
            }
            let slot = parent_method
                .slot
                .expect("instance method must have a slot");
            method.slot = Some(slot);
            instance_methods.get_mut(&method.name).unwrap()[index] = method.clone();
        } else if instance_methods.contains_key(&method.name) {
            let slot = slots.len();
            slots.push(SlotInfo {
                name: method.name.clone(),
                return_ty: method.return_ty.clone(),
                params: method.params.clone(),
            });
            method.slot = Some(slot);
            instance_methods
                .get_mut(&method.name)
                .unwrap()
                .push(method.clone());
        } else if member_names.contains(&method.name) {
            return Err(CheckError::new(
                snapshot.source_index,
                snapshot.span,
                format!(
                    "method `{}` conflicts with an inherited member",
                    method.name
                ),
            ));
        } else {
            let slot = slots.len();
            slots.push(SlotInfo {
                name: method.name.clone(),
                return_ty: method.return_ty.clone(),
                params: method.params.clone(),
            });
            method.slot = Some(slot);
            instance_methods
                .entry(method.name.clone())
                .or_default()
                .push(method.clone());
        }
        member_names.insert(method.name.clone());
    }

    for method in &own_generic_instance_methods {
        if member_names.contains(&method.name) {
            return Err(CheckError::new(
                snapshot.source_index,
                snapshot.span,
                format!(
                    "generic method `{}` conflicts with an inherited or declared member",
                    method.name
                ),
            ));
        }
        generic_instance_methods.insert(method.name.clone(), method.clone());
        member_names.insert(method.name.clone());
    }

    for name in &static_names {
        if member_names.contains(name) {
            return Err(CheckError::new(
                snapshot.source_index,
                snapshot.span,
                format!("static method `{name}` conflicts with an inherited or declared member"),
            ));
        }
        member_names.insert(name.clone());
    }

    for name in &static_generic_names {
        if member_names.contains(name) {
            return Err(CheckError::new(
                snapshot.source_index,
                snapshot.span,
                format!(
                    "static generic method `{name}` conflicts with an inherited or declared member"
                ),
            ));
        }
        member_names.insert(name.clone());
    }

    let mut interfaces = parent_info
        .as_ref()
        .map(|parent| parent.interfaces.clone())
        .unwrap_or_default();
    for interface in own_interfaces {
        if !interfaces.contains(&interface) {
            interfaces.push(interface);
        }
    }

    for &interface in &interfaces {
        let interface_methods = infos[interface].instance_methods.clone();
        for interface_method in interface_methods.values().flatten() {
            let class_method = instance_methods
                .get(&interface_method.name)
                .and_then(|methods| {
                    find_method_by_params(methods, &interface_method.name, &interface_method.params)
                        .map(|index| methods[index].clone())
                });
            if let Some(class_method) = class_method {
                if !same_signature(&class_method, interface_method) {
                    return Err(CheckError::new(
                        snapshot.source_index,
                        snapshot.span,
                        format!(
                            "method `{}` does not match the interface `{}`",
                            class_method.name, infos[interface].full_name
                        ),
                    ));
                }
                if class_method.visibility != Visibility::Public {
                    return Err(CheckError::new(
                        snapshot.source_index,
                        snapshot.span,
                        format!("interface method `{}` must be public", class_method.name),
                    ));
                }
            } else if instance_methods.contains_key(&interface_method.name) {
                if !snapshot.is_abstract {
                    return Err(CheckError::new(
                        snapshot.source_index,
                        snapshot.span,
                        format!(
                            "class `{}` does not implement interface method `{}` with the matching overload",
                            snapshot.full_name, interface_method.name
                        ),
                    ));
                }
            } else if member_names.contains(&interface_method.name) {
                return Err(CheckError::new(
                    snapshot.source_index,
                    snapshot.span,
                    format!(
                        "interface method `{}` conflicts with a field or static member",
                        interface_method.name
                    ),
                ));
            } else if !snapshot.is_abstract {
                return Err(CheckError::new(
                    snapshot.source_index,
                    snapshot.span,
                    format!(
                        "class `{}` does not implement interface method `{}`",
                        snapshot.full_name, interface_method.name
                    ),
                ));
            }
        }

        let generic_interface_methods = infos[interface].generic_instance_methods.clone();
        for interface_method in generic_interface_methods.values() {
            if let Some(class_method) = generic_instance_methods.get(&interface_method.name) {
                if !same_signature(class_method, interface_method) {
                    return Err(CheckError::new(
                        snapshot.source_index,
                        snapshot.span,
                        format!(
                            "method `{}` does not match the interface `{}`",
                            class_method.name, infos[interface].full_name
                        ),
                    ));
                }
                if class_method.visibility != Visibility::Public {
                    return Err(CheckError::new(
                        snapshot.source_index,
                        snapshot.span,
                        format!("interface method `{}` must be public", class_method.name),
                    ));
                }
            } else if member_names.contains(&interface_method.name) {
                return Err(CheckError::new(
                    snapshot.source_index,
                    snapshot.span,
                    format!(
                        "interface method `{}` conflicts with a field or static member",
                        interface_method.name
                    ),
                ));
            } else if !snapshot.is_abstract {
                return Err(CheckError::new(
                    snapshot.source_index,
                    snapshot.span,
                    format!(
                        "class `{}` does not implement interface method `{}`",
                        snapshot.full_name, interface_method.name
                    ),
                ));
            }
        }
    }

    if !snapshot.is_abstract {
        for method in instance_methods.values().flatten() {
            if method.is_abstract {
                return Err(CheckError::new(
                    snapshot.source_index,
                    snapshot.span,
                    format!(
                        "class `{}` must implement abstract method `{}`",
                        snapshot.full_name, method.name
                    ),
                ));
            }
        }
    }

    let constructor = if let Some(constructor) = explicit_constructor {
        constructor
    } else {
        if !own_fields.is_empty() {
            return Err(CheckError::new(
                snapshot.source_index,
                snapshot.span,
                "a class with instance fields must declare a constructor `new`",
            ));
        }
        if let Some(parent) = &parent_info {
            let Some(parent_constructor) = &parent.constructor else {
                return Err(CheckError::new(
                    snapshot.source_index,
                    snapshot.span,
                    "parent class has no accessible constructor",
                ));
            };
            if !parent_constructor.method.params.is_empty() {
                return Err(CheckError::new(
                    snapshot.source_index,
                    snapshot.span,
                    "class must declare a constructor because its parent constructor requires arguments",
                ));
            }
            if parent_constructor.method.visibility == Visibility::Private {
                return Err(CheckError::new(
                    snapshot.source_index,
                    snapshot.span,
                    "parent constructor is private",
                ));
            }
        }
        let method = MethodInfo {
            name: "new".to_string(),
            owner: type_index,
            scope: Scope::Static,
            visibility: Visibility::Public,
            generic_params: Vec::new(),
            return_ty: Type::Class(snapshot.full_name.clone()),
            params: Vec::new(),
            init_param: Some(ParamInfo {
                name: "result".to_string(),
                ty: Type::Class(snapshot.full_name.clone()),
            }),
            is_abstract: false,
            is_native: false,
            is_constructor: true,
            slot: None,
        };
        ConstructorInfo {
            method,
            explicit: false,
        }
    };

    infos[type_index].own_fields = own_fields;
    infos[type_index].own_instance_methods = own_instance_methods;
    infos[type_index].own_generic_instance_methods = own_generic_instance_methods;
    infos[type_index].field_map = field_map;
    infos[type_index].instance_methods = instance_methods;
    infos[type_index].generic_instance_methods = generic_instance_methods;
    infos[type_index].member_names = member_names;
    infos[type_index].interfaces = interfaces;
    infos[type_index].constructor = Some(constructor);
    Ok(())
}

fn compute_vtables(infos: &mut [TypeInfo], slot_count: usize) {
    let interface_methods: Vec<HashMap<String, Vec<MethodInfo>>> = infos
        .iter()
        .map(|info| {
            if info.kind == TypeKind::Interface {
                info.instance_methods.clone()
            } else {
                HashMap::new()
            }
        })
        .collect();

    for (type_index, info) in infos.iter_mut().enumerate() {
        if info.kind != TypeKind::Class {
            info.vtable = Vec::new();
            continue;
        }
        let mut vtable = vec![None; slot_count];
        for method in info.instance_methods.values().flatten() {
            if let Some(slot) = method.slot
                && !method.is_abstract
            {
                vtable[slot] = Some(method.owner);
            }
        }
        for &interface in &info.interfaces {
            for interface_method in interface_methods[interface].values().flatten() {
                let class_method =
                    info.instance_methods
                        .get(&interface_method.name)
                        .and_then(|methods| {
                            find_method_by_params(
                                methods,
                                &interface_method.name,
                                &interface_method.params,
                            )
                            .map(|index| &methods[index])
                        });
                let Some(class_method) = class_method else {
                    continue;
                };
                if !class_method.is_abstract
                    && class_method.visibility == Visibility::Public
                    && same_signature(class_method, interface_method)
                    && let Some(slot) = interface_method.slot
                {
                    vtable[slot] = Some(class_method.owner);
                }
            }
        }
        let _ = type_index;
        info.vtable = vtable;
    }
}

fn check_type_bodies(
    types: &mut [TypeUnit],
    index: &Index,
    infos: &[TypeInfo],
) -> Result<(), CheckError> {
    for (type_index, unit) in types.iter_mut().enumerate() {
        let TypeDecl::Class(class) = &mut unit.file.decl else {
            continue;
        };
        let ctx = index.type_ctxs[type_index].clone();
        let type_info = &infos[type_index];

        for member in &mut class.members {
            let Member::Method(method) = member else {
                continue;
            };
            if method.body.is_none() {
                continue;
            }
            let method_info = if method.is_constructor {
                type_info.constructor.as_ref().map(|c| c.method.clone())
            } else if !method.generic_params.is_empty() {
                if method.scope == Scope::Static {
                    type_info.generic_static_methods.get(&method.name).cloned()
                } else {
                    type_info
                        .generic_instance_methods
                        .get(&method.name)
                        .cloned()
                }
            } else if method.scope == Scope::Static {
                let params: Vec<ParamInfo> = method
                    .params
                    .iter()
                    .map(|param| ParamInfo {
                        name: param.name.clone(),
                        ty: param
                            .resolved_ty
                            .clone()
                            .expect("parameter type must be resolved"),
                    })
                    .collect();
                type_info
                    .static_methods
                    .get(&method.name)
                    .and_then(|methods| {
                        find_method_by_params(methods, &method.name, &params)
                            .map(|index| methods[index].clone())
                    })
            } else {
                let params: Vec<ParamInfo> = method
                    .params
                    .iter()
                    .map(|param| ParamInfo {
                        name: param.name.clone(),
                        ty: param
                            .resolved_ty
                            .clone()
                            .expect("parameter type must be resolved"),
                    })
                    .collect();
                type_info
                    .instance_methods
                    .get(&method.name)
                    .and_then(|methods| {
                        find_method_by_params(methods, &method.name, &params)
                            .map(|index| methods[index].clone())
                    })
            };
            let Some(method_info) = method_info else {
                return Err(CheckError::new(
                    ctx.source_index,
                    method.span,
                    "internal error: method signature was not recorded",
                ));
            };

            let mut checker =
                BodyChecker::for_method(index, infos, ctx.clone(), type_index, &method_info);
            checker.check_method(method)?;
        }
    }
    Ok(())
}

fn check_main_body(
    main: &mut MainUnit,
    index: &Index,
    infos: &[TypeInfo],
) -> Result<(), CheckError> {
    let mut checker = BodyChecker::for_main(index, infos, index.main_ctx.clone());
    checker.check_main(&mut main.file)
}

fn is_super_new_stmt(stmt: &Stmt) -> bool {
    let StmtKind::Expr(expr) = &stmt.kind else {
        return false;
    };
    let ExprKind::Call { callee, .. } = &expr.kind else {
        return false;
    };
    let ExprKind::Member { object, name, .. } = &callee.kind else {
        return false;
    };
    matches!(object.kind, ExprKind::Super) && name == "new"
}

struct BodyChecker<'a> {
    index: &'a Index,
    types: &'a [TypeInfo],
    ctx: UnitCtx,
    current_class: Option<usize>,
    current_scope: Option<Scope>,
    return_type: Type,
    init_param: Option<String>,
    type_params: HashSet<String>,
    scopes: Vec<HashMap<String, Type>>,
    super_new_used: bool,
}

impl<'a> BodyChecker<'a> {
    fn for_method(
        index: &'a Index,
        types: &'a [TypeInfo],
        ctx: UnitCtx,
        current_class: usize,
        method_info: &MethodInfo,
    ) -> Self {
        let mut params = HashMap::new();
        for param in &method_info.params {
            params.insert(param.name.clone(), param.ty.clone());
        }
        if let Some(param) = &method_info.init_param {
            params.insert(param.name.clone(), param.ty.clone());
        }

        Self {
            index,
            types,
            ctx,
            current_class: Some(current_class),
            current_scope: Some(method_info.scope),
            return_type: method_info.return_ty.clone(),
            init_param: method_info
                .init_param
                .as_ref()
                .map(|param| param.name.clone()),
            type_params: method_info.generic_params.iter().cloned().collect(),
            scopes: vec![params],
            super_new_used: false,
        }
    }

    fn for_main(index: &'a Index, types: &'a [TypeInfo], ctx: UnitCtx) -> Self {
        Self {
            index,
            types,
            ctx,
            current_class: None,
            current_scope: None,
            return_type: Type::Byte,
            init_param: None,
            type_params: HashSet::new(),
            scopes: Vec::new(),
            super_new_used: false,
        }
    }

    fn error<T>(&self, span: Span, message: impl Into<String>) -> Result<T, CheckError> {
        Err(CheckError::new(self.ctx.source_index, span, message))
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn lookup(&self, name: &str) -> Option<Type> {
        for scope in self.scopes.iter().rev() {
            if let Some(ty) = scope.get(name) {
                return Some(ty.clone());
            }
        }
        None
    }

    fn declare(&mut self, name: &str, ty: Type, span: Span) -> Result<(), CheckError> {
        if self.init_param.as_deref() == Some(name) {
            return self.error(
                span,
                format!("cannot shadow the constructor result parameter `{name}`"),
            );
        }
        let scope = self
            .scopes
            .last_mut()
            .expect("a block scope must be active");
        if scope.contains_key(name) {
            return self.error(
                span,
                format!("variable `{name}` is already declared in this scope"),
            );
        }
        scope.insert(name.to_string(), ty);
        Ok(())
    }

    fn is_subclass_or_same(&self, class: usize, ancestor: usize) -> bool {
        let mut current = Some(class);
        while let Some(index) = current {
            if index == ancestor {
                return true;
            }
            current = self.types[index].parent;
        }
        false
    }

    fn can_access(&self, visibility: Visibility, declaring_class: usize) -> bool {
        match visibility {
            Visibility::Public => true,
            Visibility::Private => self.current_class == Some(declaring_class),
            Visibility::Protected => self
                .current_class
                .is_some_and(|current| self.is_subclass_or_same(current, declaring_class)),
        }
    }

    fn object_instance_methods(&self, name: &str) -> Vec<MethodInfo> {
        let Some(object_index) = self.index.type_by_full.get(native::OBJECT_FULL).copied() else {
            return Vec::new();
        };
        self.types[object_index]
            .instance_methods
            .get(name)
            .cloned()
            .unwrap_or_default()
    }

    fn object_has_instance_method(&self, name: &str) -> bool {
        let Some(object_index) = self.index.type_by_full.get(native::OBJECT_FULL).copied() else {
            return false;
        };
        self.types[object_index].instance_methods.contains_key(name)
    }

    fn argument_assignable(&self, arg: &Expr, actual: &Type, target: &Type) -> bool {
        if *actual == Type::UntypedInt {
            if !target.is_numeric() {
                return false;
            }
            if target.is_integer() {
                let ExprKind::IntLit { value, .. } = &arg.kind else {
                    return false;
                };
                return self.check_int_range(*value, target, arg.span).is_ok();
            }
            return true;
        }
        self.is_assignable(actual, target)
    }

    fn more_specific_overload(&self, left: &MethodInfo, right: &MethodInfo) -> bool {
        if left.params.len() != right.params.len() {
            return false;
        }
        let mut strict = false;
        for (left_param, right_param) in left.params.iter().zip(right.params.iter()) {
            if left_param.ty == right_param.ty {
                continue;
            }
            if !self.is_assignable(&left_param.ty, &right_param.ty) {
                return false;
            }
            strict = true;
        }
        strict
    }

    fn check_overloaded_args(
        &mut self,
        name: &str,
        candidates: &[MethodInfo],
        args: &mut [Expr],
        call_span: Span,
    ) -> Result<MethodInfo, CheckError> {
        if candidates.len() == 1 {
            self.check_args(args, &candidates[0].params, call_span)?;
            return Ok(candidates[0].clone());
        }

        let arity_candidates: Vec<&MethodInfo> = candidates
            .iter()
            .filter(|candidate| candidate.params.len() == args.len())
            .collect();
        if arity_candidates.is_empty() {
            return self.error(
                call_span,
                format!(
                    "no overload of `{name}` accepts {} argument{}",
                    args.len(),
                    if args.len() == 1 { "" } else { "s" }
                ),
            );
        }

        let mut actual_types = Vec::with_capacity(args.len());
        for arg in args.iter_mut() {
            actual_types.push(self.check_expr(arg)?);
        }
        let applicable: Vec<&MethodInfo> = arity_candidates
            .into_iter()
            .filter(|candidate| {
                args.iter()
                    .zip(actual_types.iter())
                    .zip(candidate.params.iter())
                    .all(|((arg, actual), param)| self.argument_assignable(arg, actual, &param.ty))
            })
            .collect();
        if applicable.is_empty() {
            let names: Vec<String> = actual_types.iter().map(Type::name).collect();
            return self.error(
                call_span,
                format!(
                    "no overload of `{name}` accepts argument types ({})",
                    names.join(", ")
                ),
            );
        }

        let mut selected = None;
        for (index, candidate) in applicable.iter().enumerate() {
            if applicable.iter().enumerate().all(|(other_index, other)| {
                index == other_index || self.more_specific_overload(candidate, other)
            }) {
                if selected.is_some() {
                    return self.error(
                        call_span,
                        format!("call to `{name}` is ambiguous between overloads"),
                    );
                }
                selected = Some(*candidate);
            }
        }
        let Some(selected) = selected else {
            return self.error(
                call_span,
                format!("call to `{name}` is ambiguous between overloads"),
            );
        };
        for (index, (arg, actual)) in args.iter_mut().zip(actual_types.iter()).enumerate() {
            self.ensure_assignable(arg, actual, &selected.params[index].ty, arg.span)?;
        }
        Ok(selected.clone())
    }

    fn check_method(&mut self, method: &mut MethodDecl) -> Result<(), CheckError> {
        let Some(body) = method.body.as_mut() else {
            return Ok(());
        };
        if self.init_param.is_some()
            && let Some(class_index) = self.current_class
            && self.types[class_index]
                .parent
                .is_some_and(|parent| self.types[parent].full_name != native::OBJECT_FULL)
            && !body.stmts.first().is_some_and(is_super_new_stmt)
        {
            return self.error(
                body.span,
                "a subclass constructor must begin with `super.new(...)`",
            );
        }

        let always_returns = self.check_block(body)?;
        if self.return_type != Type::Void && !always_returns {
            return self.error(
                method.span,
                format!("method `{}` must return a value on all paths", method.name),
            );
        }
        if self.init_param.is_some() {
            self.check_constructor_flow(body)?;
        }
        Ok(())
    }

    fn check_main(&mut self, main: &mut MainFile) -> Result<(), CheckError> {
        let always_returns = self.check_block(&mut main.main)?;
        if !always_returns {
            return self.error(main.main_span, "main must return a `byte` on all paths");
        }
        Ok(())
    }

    fn check_block(&mut self, block: &mut Block) -> Result<bool, CheckError> {
        self.push_scope();
        let mut always_returns = false;
        let mut result = Ok(());

        for stmt in &mut block.stmts {
            match self.check_stmt(stmt) {
                Ok(returns) => {
                    if returns {
                        always_returns = true;
                    }
                }
                Err(error) => {
                    result = Err(error);
                    break;
                }
            }
        }

        self.pop_scope();
        result.map(|_| always_returns)
    }

    fn check_stmt(&mut self, stmt: &mut Stmt) -> Result<bool, CheckError> {
        match &mut stmt.kind {
            StmtKind::Var(decl) => {
                self.check_var_decl(decl)?;
                Ok(false)
            }
            StmtKind::Assign { target, op, value } => {
                self.check_assign(target, *op, value)?;
                Ok(false)
            }
            StmtKind::Expr(expr) => {
                let mut ty = self.check_expr(expr)?;
                if ty == Type::UntypedInt {
                    self.coerce_untyped_expr(expr, &Type::Int)?;
                    ty = Type::Int;
                }
                if matches!(ty, Type::ClassMeta(_)) {
                    return self.error(expr.span, "a class name is not a value");
                }
                Ok(false)
            }
            StmtKind::Return(value) => {
                if let Some(init_param) = self.init_param.clone() {
                    match value {
                        Some(expr) => match &expr.kind {
                            ExprKind::Ident(name) if name == &init_param => {
                                let class_full = self
                                    .ctx
                                    .current_class_full
                                    .clone()
                                    .expect("constructor must be inside a class");
                                expr.ty = Some(Type::Class(class_full));
                            }
                            _ => {
                                return self.error(
                                    expr.span,
                                    "a constructor must return the compiler-provided result parameter",
                                );
                            }
                        },
                        None => {
                            return self.error(
                                stmt.span,
                                "a constructor must return the compiler-provided result parameter",
                            );
                        }
                    }
                } else {
                    match value {
                        Some(expr) => {
                            let source = self.check_expr(expr)?;
                            let target = self.return_type.clone();
                            if target == Type::Void {
                                return self
                                    .error(expr.span, "a `void` method cannot return a value");
                            }
                            let span = expr.span;
                            self.ensure_assignable(expr, &source, &target, span)?;
                        }
                        None => {
                            if self.return_type != Type::Void {
                                return self.error(
                                    stmt.span,
                                    format!(
                                        "expected a return value of type `{}`",
                                        self.return_type.name()
                                    ),
                                );
                            }
                        }
                    }
                }
                Ok(true)
            }
            StmtKind::If {
                cond,
                then_block,
                else_block,
            } => {
                self.check_condition(cond)?;
                let then_returns = self.check_block(then_block)?;
                let has_else = else_block.is_some();
                let else_returns = match else_block {
                    Some(block) => self.check_block(block)?,
                    None => false,
                };
                Ok(has_else && then_returns && else_returns)
            }
            StmtKind::While { cond, body } => {
                self.check_condition(cond)?;
                self.check_block(body)?;
                Ok(false)
            }
            StmtKind::For { cond, step, body } => {
                self.check_condition(cond)?;
                self.check_stmt(step)?;
                self.check_block(body)?;
                Ok(false)
            }
            StmtKind::Block(block) => self.check_block(block),
        }
    }

    fn check_var_decl(&mut self, decl: &mut VarDecl) -> Result<(), CheckError> {
        match &decl.ty {
            Some(type_name) => {
                let target =
                    self.index
                        .resolve_type_in_scope(&self.ctx, type_name, &self.type_params)?;
                if target == Type::Void {
                    return self.error(type_name.span, "`void` cannot be used as a variable type");
                }
                let source = self.check_expr(&mut decl.init)?;
                let span = decl.init.span;
                self.ensure_assignable(&mut decl.init, &source, &target, span)?;
                decl.resolved_ty = Some(target.clone());
                self.declare(&decl.name, target, decl.name_span)?;
            }
            None => {
                let mut ty = self.check_expr(&mut decl.init)?;
                if ty == Type::UntypedInt {
                    self.coerce_untyped_expr(&mut decl.init, &Type::Int)?;
                    ty = Type::Int;
                }
                if matches!(ty, Type::ClassMeta(_)) {
                    return self.error(decl.init.span, "a class name is not a value");
                }
                if ty == Type::Void {
                    return self.error(
                        decl.init.span,
                        "cannot infer a variable type from a `void` expression",
                    );
                }
                decl.resolved_ty = Some(ty.clone());
                self.declare(&decl.name, ty, decl.name_span)?;
            }
        }
        Ok(())
    }

    fn check_assign(
        &mut self,
        target: &mut Expr,
        op: AssignOp,
        value: &mut Expr,
    ) -> Result<(), CheckError> {
        let target_ty = self.check_lvalue(target)?;

        if self.init_param.is_some()
            && self.direct_init_field_target(target).is_some()
            && op != AssignOp::Assign
        {
            return self.error(
                target.span,
                "constructor fields must be initialized with `=`",
            );
        }

        let source = self.check_expr(value)?;
        match op {
            AssignOp::Assign => {
                let span = value.span;
                self.ensure_assignable(value, &source, &target_ty, span)?;
            }
            _ => {
                let binary_op = match op {
                    AssignOp::Assign => unreachable!(),
                    AssignOp::Add => BinOp::Add,
                    AssignOp::Sub => BinOp::Sub,
                    AssignOp::Mul => BinOp::Mul,
                    AssignOp::Div => BinOp::Div,
                    AssignOp::Mod => BinOp::Mod,
                };
                let span = value.span;
                let result_ty = self.compound_result(binary_op, &target_ty, value, source, span)?;
                if !result_ty.widens_to(&target_ty) {
                    return self.error(
                        target.span,
                        format!(
                            "cannot store the result type `{}` into `{}`",
                            result_ty.name(),
                            target_ty.name()
                        ),
                    );
                }
            }
        }
        Ok(())
    }

    fn check_array_access(
        &mut self,
        array: &mut Expr,
        index: &mut Expr,
    ) -> Result<Type, CheckError> {
        let array_ty = self.check_expr(array)?;
        let Type::Array(element_ty) = array_ty else {
            return self.error(
                array.span,
                format!("only arrays can be indexed, found `{}`", array_ty.name()),
            );
        };
        let index_ty = self.check_expr(index)?;
        let index_ty = if index_ty == Type::UntypedInt {
            self.coerce_untyped_expr(index, &Type::Int)?;
            Type::Int
        } else {
            index_ty
        };
        if !index_ty.is_integer() {
            return self.error(
                index.span,
                format!(
                    "array index must be an integer, found `{}`",
                    index_ty.name()
                ),
            );
        }
        Ok(*element_ty)
    }

    fn check_array_fill_body(
        &mut self,
        element_ty: &Type,
        param: &str,
        param_span: Span,
        body: &mut Block,
    ) -> Result<(), CheckError> {
        self.push_scope();
        let declare_result = self.declare(param, Type::Int, param_span);
        if let Err(error) = declare_result {
            self.pop_scope();
            return Err(error);
        }
        let saved_return = self.return_type.clone();
        let saved_init = self.init_param.take();
        self.return_type = element_ty.clone();
        let result = self.check_block(body);
        self.return_type = saved_return;
        self.init_param = saved_init;
        self.pop_scope();
        let always_returns = result?;
        if !always_returns {
            return self.error(
                body.span,
                format!(
                    "array fill body must return `{}` on all paths",
                    element_ty.name()
                ),
            );
        }
        Ok(())
    }

    fn direct_init_field_target<'e>(&self, target: &'e Expr) -> Option<&'e str> {
        let init = self.init_param.as_deref()?;
        let ExprKind::Member {
            object: boxed_object,
            name,
            ..
        } = &target.kind
        else {
            return None;
        };
        let ExprKind::Ident(object_name) = &boxed_object.kind else {
            return None;
        };
        if object_name == init {
            Some(name.as_str())
        } else {
            None
        }
    }

    fn check_lvalue(&mut self, target: &mut Expr) -> Result<Type, CheckError> {
        match &mut target.kind {
            ExprKind::Ident(name) => {
                if self.init_param.as_deref() == Some(name.as_str()) {
                    return self.error(
                        target.span,
                        "the constructor result parameter cannot be reassigned",
                    );
                }
                let Some(ty) = self.lookup(name) else {
                    return self.error(target.span, format!("unknown variable `{name}`"));
                };
                target.ty = Some(ty.clone());
                Ok(ty)
            }
            ExprKind::Member {
                object,
                name,
                name_span,
            } => {
                let is_init_param = self.init_param.is_some()
                    && matches!(
                        &object.kind,
                        ExprKind::Ident(object_name)
                            if self.init_param.as_deref() == Some(object_name.as_str())
                    );

                if is_init_param {
                    let class_index = self
                        .current_class
                        .expect("constructor must be inside a class");
                    let field = self.types[class_index].field_map.get(name).cloned();
                    let Some(field) = field else {
                        return self.field_error(class_index, name, *name_span, target.span);
                    };
                    if !self.can_access(field.visibility, field.owner) {
                        let owner = &self.types[field.owner].full_name;
                        return self.error(
                            *name_span,
                            format!(
                                "field `{name}` is {} in class `{owner}`",
                                visibility_word(field.visibility)
                            ),
                        );
                    }
                    let class_full = self
                        .ctx
                        .current_class_full
                        .clone()
                        .expect("constructor must be inside a class");
                    object.ty = Some(Type::Class(class_full));
                    target.ty = Some(field.ty.clone());
                    return Ok(field.ty);
                }

                let object_ty = self.check_expr(object)?;
                match object_ty {
                    Type::Class(class_full) => {
                        let Some(type_index) = self.index.type_by_full.get(&class_full).copied()
                        else {
                            return self
                                .error(target.span, format!("unknown class `{class_full}`"));
                        };
                        if self.types[type_index].static_fields.contains_key(name) {
                            return self.error(
                                *name_span,
                                format!(
                                    "static field `{name}` must be accessed through the class name"
                                ),
                            );
                        }
                        let field = self.types[type_index].field_map.get(name).cloned();
                        let Some(field) = field else {
                            return self.field_error(type_index, name, *name_span, target.span);
                        };
                        if !self.can_access(field.visibility, field.owner) {
                            let owner = &self.types[field.owner].full_name;
                            return self.error(
                                *name_span,
                                format!(
                                    "field `{name}` is {} in class `{owner}`",
                                    visibility_word(field.visibility)
                                ),
                            );
                        }
                        target.ty = Some(field.ty.clone());
                        Ok(field.ty)
                    }
                    Type::ClassMeta(class_full) => {
                        let Some(type_index) = self.index.type_by_full.get(&class_full).copied()
                        else {
                            return self
                                .error(target.span, format!("unknown class `{class_full}`"));
                        };
                        let field = self.types[type_index].static_fields.get(name).cloned();
                        let Some(field) = field else {
                            if self.types[type_index].field_map.contains_key(name) {
                                return self.error(
                                    *name_span,
                                    format!("field `{name}` must be accessed through an instance"),
                                );
                            }
                            return self.field_error(type_index, name, *name_span, target.span);
                        };
                        if !self.can_access(field.visibility, field.owner) {
                            let owner = &self.types[field.owner].full_name;
                            return self.error(
                                *name_span,
                                format!(
                                    "field `{name}` is {} in class `{owner}`",
                                    visibility_word(field.visibility)
                                ),
                            );
                        }
                        target.ty = Some(field.ty.clone());
                        Ok(field.ty)
                    }
                    Type::Array(_) => self.error(
                        target.span,
                        "array elements are assignable, but array length is read-only",
                    ),
                    _ => self.error(
                        target.span,
                        "assignment target must be a variable or a field",
                    ),
                }
            }
            ExprKind::Index { object, index } => {
                let ty = self.check_array_access(object, index)?;
                target.ty = Some(ty.clone());
                Ok(ty)
            }
            _ => self.error(
                target.span,
                "assignment target must be a variable or a field",
            ),
        }
    }

    fn field_error<T>(
        &self,
        type_index: usize,
        name: &str,
        name_span: Span,
        fallback_span: Span,
    ) -> Result<T, CheckError> {
        let info = &self.types[type_index];
        if info.instance_methods.contains_key(name)
            || info.static_methods.contains_key(name)
            || info.generic_instance_methods.contains_key(name)
            || (info.kind == TypeKind::Interface && self.object_has_instance_method(name))
            || (info.constructor.is_some() && name == "new")
        {
            self.error(
                name_span,
                format!("method `{name}` must be called, not used as a field"),
            )
        } else if info.kind == TypeKind::Interface {
            self.error(
                fallback_span,
                format!("interface `{}` has no field `{name}`", info.full_name),
            )
        } else {
            self.error(
                fallback_span,
                format!("class `{}` has no field `{name}`", info.full_name),
            )
        }
    }

    fn check_condition(&mut self, expr: &mut Expr) -> Result<(), CheckError> {
        let ty = self.check_expr(expr)?;
        if ty != Type::Bool {
            return self.error(
                expr.span,
                format!("condition must have type `bool`, found `{}`", ty.name()),
            );
        }
        Ok(())
    }

    fn check_expr(&mut self, expr: &mut Expr) -> Result<Type, CheckError> {
        let ty = match &mut expr.kind {
            ExprKind::IntLit { value, suffix } => {
                if let Some(suffix) = suffix {
                    let ty = type_from_int_suffix(*suffix);
                    self.check_int_range(*value, &ty, expr.span)?;
                    ty
                } else {
                    Type::UntypedInt
                }
            }
            ExprKind::FloatLit { suffix, .. } => type_from_float_suffix(*suffix),
            ExprKind::BoolLit(_) => Type::Bool,
            ExprKind::StrLit(_) => Type::Str,
            ExprKind::Ident(name) => {
                if self.init_param.as_deref() == Some(name.as_str()) {
                    return self.error(
                        expr.span,
                        "the constructor result parameter can only be used for field initialization and returning",
                    );
                }
                if let Some(ty) = self.lookup(name) {
                    ty
                } else if let Some(full) = self.index.resolve_class_simple(&self.ctx, name) {
                    Type::ClassMeta(full)
                } else {
                    return self.error(expr.span, format!("unknown identifier `{name}`"));
                }
            }
            ExprKind::Cuin => {
                if self.current_scope == Some(Scope::Instance) {
                    match &self.ctx.current_class_full {
                        Some(full) => Type::Class(full.clone()),
                        None => {
                            return self
                                .error(expr.span, "`cuin` is only valid in an instance method");
                        }
                    }
                } else {
                    return self.error(expr.span, "`cuin` is only valid in an instance method");
                }
            }
            ExprKind::Super => {
                return self.error(
                    expr.span,
                    "`super` can only be used in a call or constructor invocation",
                );
            }
            ExprKind::Unary { op, expr: operand } => {
                let operand_ty = self.check_expr(operand)?;
                match op {
                    UnaryOp::Not => {
                        if operand_ty != Type::Bool {
                            return self.error(
                                operand.span,
                                format!("`!` requires a `bool`, found `{}`", operand_ty.name()),
                            );
                        }
                        Type::Bool
                    }
                    UnaryOp::Neg => {
                        let operand_ty = if operand_ty == Type::UntypedInt {
                            self.coerce_untyped_expr(operand, &Type::Int)?;
                            Type::Int
                        } else {
                            operand_ty
                        };
                        match operand_ty {
                            Type::Byte | Type::Short | Type::Int => Type::Int,
                            Type::Long => Type::Long,
                            Type::Float => Type::Float,
                            Type::Double => Type::Double,
                            other => {
                                return self.error(
                                    operand.span,
                                    format!(
                                        "unary `-` requires a numeric operand, found `{}`",
                                        other.name()
                                    ),
                                );
                            }
                        }
                    }
                }
            }
            ExprKind::Binary {
                op,
                lhs,
                rhs,
                op_span,
            } => {
                let lhs_ty = self.check_expr(lhs)?;
                let rhs_ty = self.check_expr(rhs)?;
                self.check_binary_op(*op, lhs, lhs_ty, rhs, rhs_ty, *op_span)?
            }
            ExprKind::ArrayNew {
                element,
                length,
                init,
            } => {
                let element_ty =
                    self.index
                        .resolve_type_in_scope(&self.ctx, element, &self.type_params)?;
                if element_ty == Type::Void {
                    return self.error(element.span, "`void` cannot be an array element type");
                }
                let length_ty = self.check_expr(length)?;
                let length_ty = if length_ty == Type::UntypedInt {
                    self.coerce_untyped_expr(length, &Type::Int)?;
                    Type::Int
                } else {
                    length_ty
                };
                if !length_ty.is_integer() {
                    return self.error(
                        length.span,
                        format!(
                            "array length must be an integer, found `{}`",
                            length_ty.name()
                        ),
                    );
                }
                match init {
                    ArrayInit::List(elements) => {
                        let ExprKind::IntLit { value, .. } = &length.kind else {
                            return self.error(
                                length.span,
                                "an array list literal requires a constant length",
                            );
                        };
                        if *value < 0 || *value as usize != elements.len() {
                            return self.error(
                                length.span,
                                format!(
                                    "array length {} does not match the {} element{} in the literal",
                                    value,
                                    elements.len(),
                                    if elements.len() == 1 { "" } else { "s" }
                                ),
                            );
                        }
                        for element_expr in elements {
                            let source = self.check_expr(element_expr)?;
                            self.ensure_assignable(
                                element_expr,
                                &source,
                                &element_ty,
                                element_expr.span,
                            )?;
                        }
                    }
                    ArrayInit::Fill {
                        param,
                        param_span,
                        body,
                    } => {
                        self.check_array_fill_body(&element_ty, param, *param_span, body)?;
                    }
                }
                Type::Array(Box::new(element_ty))
            }
            ExprKind::Index { object, index } => self.check_array_access(object, index)?,
            ExprKind::Call {
                callee,
                args,
                type_args,
                resolved,
            } => {
                let call_span = expr.span;
                self.check_call(callee, args, type_args, resolved, call_span)?
            }
            ExprKind::Member {
                object,
                name,
                name_span,
            } => self.check_member(object, name, *name_span, expr.span)?,
        };

        expr.ty = Some(ty.clone());
        Ok(ty)
    }

    fn check_member(
        &mut self,
        object: &mut Expr,
        name: &str,
        name_span: Span,
        span: Span,
    ) -> Result<Type, CheckError> {
        let object_ty = self.check_expr(object)?;
        match object_ty {
            Type::ClassMeta(full) => {
                if let Some(type_index) = self.index.type_by_full.get(&full).copied() {
                    let info = self.types[type_index].clone();
                    if let Some(field) = info.static_fields.get(name).cloned() {
                        if !self.can_access(field.visibility, field.owner) {
                            let owner = &self.types[field.owner].full_name;
                            return self.error(
                                name_span,
                                format!(
                                    "field `{name}` is {} in class `{owner}`",
                                    visibility_word(field.visibility)
                                ),
                            );
                        }
                        return Ok(field.ty);
                    }
                }
                let msg = if let Some(type_index) = self.index.type_by_full.get(&full).copied() {
                    let info = &self.types[type_index];
                    if info.instance_methods.contains_key(name)
                        || info.static_methods.contains_key(name)
                        || info.generic_instance_methods.contains_key(name)
                        || info.generic_static_methods.contains_key(name)
                    {
                        format!("method `{name}` must be called")
                    } else if info.field_map.contains_key(name) {
                        format!("field `{name}` must be accessed through an instance")
                    } else {
                        format!("class `{full}` has no static field `{name}`")
                    }
                } else {
                    format!("class `{full}` has no static field `{name}`")
                };
                self.error(span, msg)
            }
            Type::Class(full) => {
                let Some(type_index) = self.index.type_by_full.get(&full).copied() else {
                    return self.error(span, format!("unknown class `{full}`"));
                };
                let info = &self.types[type_index];
                if let Some(field) = info.field_map.get(name).cloned() {
                    if !self.can_access(field.visibility, field.owner) {
                        let owner = &self.types[field.owner].full_name;
                        return self.error(
                            name_span,
                            format!(
                                "field `{name}` is {} in class `{owner}`",
                                visibility_word(field.visibility)
                            ),
                        );
                    }
                    Ok(field.ty)
                } else if info.static_fields.contains_key(name) {
                    self.error(
                        name_span,
                        format!("static field `{name}` must be accessed through the class name"),
                    )
                } else if info.instance_methods.contains_key(name)
                    || info.static_methods.contains_key(name)
                    || info.generic_instance_methods.contains_key(name)
                    || info.generic_static_methods.contains_key(name)
                    || (info.kind == TypeKind::Interface && self.object_has_instance_method(name))
                {
                    self.error(name_span, format!("method `{name}` must be called"))
                } else if info.kind == TypeKind::Interface {
                    self.error(span, format!("interface `{full}` has no field `{name}`"))
                } else {
                    self.error(span, format!("class `{full}` has no field `{name}`"))
                }
            }
            Type::Array(_) => {
                if name == "length" {
                    Ok(Type::Int)
                } else {
                    self.error(span, format!("arrays have no field `{name}`"))
                }
            }
            other => self.error(
                span,
                format!("only class instances have fields, found `{}`", other.name()),
            ),
        }
    }

    fn resolved_call(&self, method: &MethodInfo) -> ResolvedCall {
        ResolvedCall {
            owner: self.types[method.owner].full_name.clone(),
            name: method.name.clone(),
            params: method.params.iter().map(|param| param.ty.clone()).collect(),
            scope: method.scope,
            slot: method.slot,
        }
    }

    fn check_call(
        &mut self,
        callee: &mut Expr,
        args: &mut [Expr],
        type_args: &mut Vec<Type>,
        resolved: &mut Option<ResolvedCall>,
        call_span: Span,
    ) -> Result<Type, CheckError> {
        type_args.clear();
        *resolved = None;
        let (object, method_name, name_span) = match &mut callee.kind {
            ExprKind::Member {
                object,
                name,
                name_span,
            } => (object, name.clone(), *name_span),
            _ => {
                return self.error(call_span, "only method calls are supported");
            }
        };

        if matches!(object.kind, ExprKind::Super) {
            return self.check_super_call(&method_name, args, resolved, call_span, name_span);
        }

        let object_ty = self.check_expr(object)?;
        match object_ty {
            Type::ClassMeta(full) => self.check_static_call(
                &full,
                &method_name,
                args,
                type_args,
                resolved,
                call_span,
                name_span,
            ),
            Type::Class(full) => self.check_instance_call(
                &full,
                &method_name,
                args,
                type_args,
                resolved,
                call_span,
                name_span,
            ),
            other => self.error(
                call_span,
                format!("cannot call a method on a value of type `{}`", other.name()),
            ),
        }
    }

    fn check_super_call(
        &mut self,
        method_name: &str,
        args: &mut [Expr],
        resolved: &mut Option<ResolvedCall>,
        call_span: Span,
        name_span: Span,
    ) -> Result<Type, CheckError> {
        let Some(class_index) = self.current_class else {
            return self.error(call_span, "`super` can only be used inside a class");
        };
        let Some(parent_index) = self.types[class_index].parent else {
            return self.error(call_span, "class has no superclass");
        };

        if method_name == "new" {
            if self.init_param.is_none() {
                return self.error(call_span, "`super.new` can only be used in a constructor");
            }
            if self.super_new_used {
                return self.error(call_span, "`super.new` may only be called once");
            }
            let Some(constructor) = self.types[parent_index].constructor.clone() else {
                return self.error(call_span, "parent class has no constructor");
            };
            if !self.can_access(constructor.method.visibility, parent_index) {
                return self.error(name_span, "parent constructor is not accessible");
            }
            self.check_args(args, &constructor.method.params, call_span)?;
            self.super_new_used = true;
            return Ok(Type::Void);
        }

        if self.init_param.is_some() {
            return self.error(call_span, "only `super.new` may be used in a constructor");
        }
        if self.current_scope != Some(Scope::Instance) {
            return self.error(
                call_span,
                "`super` method calls are only valid in instance methods",
            );
        }

        let candidates = self.types[parent_index]
            .instance_methods
            .get(method_name)
            .cloned()
            .unwrap_or_default();
        if candidates.is_empty() {
            return self.error(
                name_span,
                format!("superclass has no instance method `{method_name}`"),
            );
        }
        let accessible: Vec<MethodInfo> = candidates
            .into_iter()
            .filter(|method| self.can_access(method.visibility, method.owner))
            .collect();
        if accessible.is_empty() {
            return self.error(
                name_span,
                format!("method `{method_name}` is not accessible from this class"),
            );
        }
        let method = self.check_overloaded_args(method_name, &accessible, args, call_span)?;
        if method.is_abstract {
            return self.error(
                name_span,
                format!("cannot call abstract method `{method_name}` through `super`"),
            );
        }
        *resolved = Some(self.resolved_call(&method));
        Ok(method.return_ty)
    }

    fn check_args(
        &mut self,
        args: &mut [Expr],
        params: &[ParamInfo],
        call_span: Span,
    ) -> Result<(), CheckError> {
        if args.len() != params.len() {
            return self.error(
                call_span,
                format!(
                    "expected {} argument{}, found {}",
                    params.len(),
                    if params.len() == 1 { "" } else { "s" },
                    args.len()
                ),
            );
        }

        for (arg, param) in args.iter_mut().zip(params.iter()) {
            let source = self.check_expr(arg)?;
            let span = arg.span;
            self.ensure_assignable(arg, &source, &param.ty, span)?;
        }
        Ok(())
    }

    fn bind_generic_param(
        &self,
        formal: &Type,
        actual: &Type,
        bindings: &mut HashMap<String, Type>,
        span: Span,
    ) -> Result<(), CheckError> {
        if let Type::Array(formal_element) = formal {
            if let Type::Array(actual_element) = actual {
                return self.bind_generic_param(formal_element, actual_element, bindings, span);
            }
            return Ok(());
        }
        let Type::Param(name) = formal else {
            return Ok(());
        };
        if *actual == Type::UntypedInt {
            if let Some(bound) = bindings.get(name) {
                if !bound.is_numeric() {
                    return self.error(
                        span,
                        format!(
                            "cannot use an integer literal for generic parameter `{name}` bound to `{}`",
                            bound.name()
                        ),
                    );
                }
            } else {
                bindings.insert(name.clone(), Type::Int);
            }
            return Ok(());
        }
        if matches!(actual, Type::ClassMeta(_) | Type::Void) {
            return self.error(
                span,
                format!(
                    "cannot infer generic parameter `{name}` from a value of type `{}`",
                    actual.name()
                ),
            );
        }
        if let Some(bound) = bindings.get(name) {
            if actual == bound || self.is_assignable(actual, bound) {
                return Ok(());
            }
            return self.error(
                span,
                format!(
                    "conflicting type arguments for generic parameter `{name}`: `{}` and `{}`",
                    bound.name(),
                    actual.name()
                ),
            );
        }
        bindings.insert(name.clone(), actual.clone());
        Ok(())
    }

    fn infer_generic_call(
        &mut self,
        method: &MethodInfo,
        args: &mut [Expr],
        type_args: &mut Vec<Type>,
        call_span: Span,
    ) -> Result<Type, CheckError> {
        if args.len() != method.params.len() {
            return self.error(
                call_span,
                format!(
                    "expected {} argument{}, found {}",
                    method.params.len(),
                    if method.params.len() == 1 { "" } else { "s" },
                    args.len()
                ),
            );
        }

        let mut bindings = HashMap::new();
        let mut actual_types = Vec::with_capacity(args.len());
        for (arg, param) in args.iter_mut().zip(method.params.iter()) {
            let actual = self.check_expr(arg)?;
            self.bind_generic_param(&param.ty, &actual, &mut bindings, arg.span)?;
            actual_types.push(actual);
        }

        let mut inferred = Vec::with_capacity(method.generic_params.len());
        for name in &method.generic_params {
            let Some(ty) = bindings.get(name) else {
                return self.error(
                    call_span,
                    format!("cannot infer generic parameter `{name}` from the arguments"),
                );
            };
            inferred.push(ty.clone());
        }

        for ((arg, param), actual) in args.iter_mut().zip(method.params.iter()).zip(actual_types) {
            let formal = param.ty.substitute(&bindings);
            if actual == Type::UntypedInt {
                self.coerce_untyped_expr(arg, &formal)?;
            } else {
                self.ensure_assignable(arg, &actual, &formal, arg.span)?;
            }
        }

        *type_args = inferred;
        let owner_full = self.types[method.owner].full_name.clone();
        if let Err(message) =
            native::validate_generic_type_args(&owner_full, &method.name, type_args)
        {
            return self.error(call_span, message);
        }
        Ok(method.return_ty.substitute(&bindings))
    }

    fn check_static_call(
        &mut self,
        full: &str,
        method_name: &str,
        args: &mut [Expr],
        type_args: &mut Vec<Type>,
        resolved: &mut Option<ResolvedCall>,
        call_span: Span,
        name_span: Span,
    ) -> Result<Type, CheckError> {
        let Some(type_index) = self.index.type_by_full.get(full).copied() else {
            return self.error(call_span, format!("unknown class `{full}`"));
        };
        let info = &self.types[type_index];

        if info.kind == TypeKind::Interface {
            if method_name == "new" {
                return self.error(
                    call_span,
                    format!("interface `{full}` cannot be instantiated"),
                );
            }
            if info.instance_methods.contains_key(method_name)
                || info.generic_instance_methods.contains_key(method_name)
                || (info.kind == TypeKind::Interface
                    && self.object_has_instance_method(method_name))
            {
                return self.error(
                    name_span,
                    format!("method `{method_name}` is an instance method; call it on an instance"),
                );
            }
            return self.error(
                name_span,
                format!("interface `{full}` has no static method `{method_name}`"),
            );
        }

        if method_name == "new" {
            if info.is_abstract {
                return self.error(
                    call_span,
                    format!("abstract class `{full}` cannot be instantiated"),
                );
            }
            let Some(constructor) = info.constructor.clone() else {
                return self.error(call_span, format!("class `{full}` has no constructor"));
            };
            if !self.can_access(constructor.method.visibility, type_index) {
                return self.error(
                    name_span,
                    format!(
                        "constructor of `{full}` is {}",
                        visibility_word(constructor.method.visibility)
                    ),
                );
            }
            self.check_args(args, &constructor.method.params, call_span)?;
            return Ok(Type::Class(full.to_string()));
        }

        if let Some(method) = info.generic_static_methods.get(method_name).cloned() {
            if !self.can_access(method.visibility, type_index) {
                return self.error(
                    name_span,
                    format!(
                        "method `{method_name}` is {} in class `{full}`",
                        visibility_word(method.visibility)
                    ),
                );
            }
            return self.infer_generic_call(&method, args, type_args, call_span);
        }

        let candidates = info
            .static_methods
            .get(method_name)
            .cloned()
            .unwrap_or_default();
        if !candidates.is_empty() {
            let accessible: Vec<MethodInfo> = candidates
                .iter()
                .filter(|method| self.can_access(method.visibility, method.owner))
                .cloned()
                .collect();
            if accessible.is_empty() {
                let method = candidates.first().expect("static candidates are non-empty");
                return self.error(
                    name_span,
                    format!(
                        "method `{method_name}` is {} in class `{full}`",
                        visibility_word(method.visibility)
                    ),
                );
            }
            let method = self.check_overloaded_args(method_name, &accessible, args, call_span)?;
            *resolved = Some(self.resolved_call(&method));
            Ok(method.return_ty)
        } else if info.instance_methods.contains_key(method_name)
            || info.generic_instance_methods.contains_key(method_name)
        {
            self.error(
                name_span,
                format!("method `{method_name}` is an instance method; call it on an instance"),
            )
        } else if info.field_map.contains_key(method_name) {
            self.error(name_span, format!("field `{method_name}` is not callable"))
        } else {
            self.error(
                name_span,
                format!("unknown static method `{method_name}` on class `{full}`"),
            )
        }
    }

    fn check_instance_call(
        &mut self,
        full: &str,
        method_name: &str,
        args: &mut [Expr],
        type_args: &mut Vec<Type>,
        resolved: &mut Option<ResolvedCall>,
        call_span: Span,
        name_span: Span,
    ) -> Result<Type, CheckError> {
        let Some(type_index) = self.index.type_by_full.get(full).copied() else {
            return self.error(call_span, format!("unknown class `{full}`"));
        };

        if method_name == "new" {
            return self.error(
                name_span,
                "`new` is a static constructor; call it on the class name",
            );
        }

        let info = &self.types[type_index];
        if let Some(method) = info.generic_instance_methods.get(method_name).cloned() {
            if !self.can_access(method.visibility, method.owner) {
                let owner = &self.types[method.owner].full_name;
                return self.error(
                    name_span,
                    format!(
                        "method `{method_name}` is {} in class `{owner}`",
                        visibility_word(method.visibility)
                    ),
                );
            }
            return self.infer_generic_call(&method, args, type_args, call_span);
        }

        let mut candidates = info
            .instance_methods
            .get(method_name)
            .cloned()
            .unwrap_or_default();
        if candidates.is_empty() && info.kind == TypeKind::Interface {
            candidates = self.object_instance_methods(method_name);
        }
        if !candidates.is_empty() {
            let accessible: Vec<MethodInfo> = candidates
                .iter()
                .filter(|method| self.can_access(method.visibility, method.owner))
                .cloned()
                .collect();
            if accessible.is_empty() {
                let method = candidates
                    .first()
                    .expect("instance candidates are non-empty");
                let owner = &self.types[method.owner].full_name;
                return self.error(
                    name_span,
                    format!(
                        "method `{method_name}` is {} in class `{owner}`",
                        visibility_word(method.visibility)
                    ),
                );
            }
            let method = self.check_overloaded_args(method_name, &accessible, args, call_span)?;
            *resolved = Some(self.resolved_call(&method));
            Ok(method.return_ty)
        } else if info.static_methods.contains_key(method_name)
            || info.generic_static_methods.contains_key(method_name)
        {
            self.error(
                name_span,
                format!("method `{method_name}` is a static method; call it on the class name"),
            )
        } else if info.field_map.contains_key(method_name) {
            self.error(name_span, format!("field `{method_name}` is not callable"))
        } else if info.kind == TypeKind::Interface {
            self.error(
                name_span,
                format!("interface `{full}` has no method `{method_name}`"),
            )
        } else {
            self.error(
                name_span,
                format!("unknown instance method `{method_name}` on class `{full}`"),
            )
        }
    }

    fn check_binary_op(
        &mut self,
        op: BinOp,
        lhs: &mut Expr,
        lhs_ty: Type,
        rhs: &mut Expr,
        rhs_ty: Type,
        op_span: Span,
    ) -> Result<Type, CheckError> {
        match op {
            BinOp::And | BinOp::Or => {
                if lhs_ty != Type::Bool || rhs_ty != Type::Bool {
                    return self.error(op_span, "logical operators require `bool` operands");
                }
                Ok(Type::Bool)
            }
            BinOp::Eq | BinOp::Ne => {
                if (lhs_ty == Type::Bool && rhs_ty == Type::Bool)
                    || (lhs_ty == Type::Str && rhs_ty == Type::Str)
                {
                    Ok(Type::Bool)
                } else if is_numeric_ish(&lhs_ty) && is_numeric_ish(&rhs_ty) {
                    self.numeric_binary(op, lhs, lhs_ty, rhs, rhs_ty, op_span)?;
                    Ok(Type::Bool)
                } else {
                    self.error(
                        op_span,
                        "equality requires two numeric values, two `bool` values, or two `str` values",
                    )
                }
            }
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                if !is_numeric_ish(&lhs_ty) || !is_numeric_ish(&rhs_ty) {
                    return self.error(op_span, "relational operators require numeric operands");
                }
                self.numeric_binary(op, lhs, lhs_ty, rhs, rhs_ty, op_span)?;
                Ok(Type::Bool)
            }
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                self.numeric_binary(op, lhs, lhs_ty, rhs, rhs_ty, op_span)
            }
        }
    }

    fn numeric_binary(
        &mut self,
        op: BinOp,
        lhs: &mut Expr,
        lhs_ty: Type,
        rhs: &mut Expr,
        rhs_ty: Type,
        op_span: Span,
    ) -> Result<Type, CheckError> {
        if !is_numeric_ish(&lhs_ty) || !is_numeric_ish(&rhs_ty) {
            return self.error(op_span, "numeric operands are required");
        }

        let (lhs_ty, rhs_ty) = self.coerce_binary_operands(lhs, lhs_ty, rhs, rhs_ty, op_span)?;
        let result_ty = Type::promote_numeric(&lhs_ty, &rhs_ty);
        if op == BinOp::Mod && !result_ty.is_integer() {
            return self.error(op_span, "modulo requires integer operands");
        }
        Ok(result_ty)
    }

    fn compound_result(
        &mut self,
        op: BinOp,
        target_ty: &Type,
        rhs: &mut Expr,
        rhs_ty: Type,
        op_span: Span,
    ) -> Result<Type, CheckError> {
        if !target_ty.is_numeric() {
            return self.error(op_span, "compound assignment requires a numeric target");
        }
        let rhs_ty = if rhs_ty == Type::UntypedInt {
            let target = numeric_operand_target(target_ty);
            self.coerce_untyped_expr(rhs, &target)?;
            target
        } else {
            rhs_ty
        };
        if !rhs_ty.is_numeric() {
            return self.error(op_span, "numeric operands are required");
        }
        let result_ty = Type::promote_numeric(target_ty, &rhs_ty);
        if op == BinOp::Mod && !result_ty.is_integer() {
            return self.error(op_span, "modulo requires integer operands");
        }
        Ok(result_ty)
    }

    fn coerce_binary_operands(
        &mut self,
        lhs: &mut Expr,
        lhs_ty: Type,
        rhs: &mut Expr,
        rhs_ty: Type,
        op_span: Span,
    ) -> Result<(Type, Type), CheckError> {
        if lhs_ty == Type::UntypedInt && rhs_ty == Type::UntypedInt {
            self.coerce_untyped_expr(lhs, &Type::Int)?;
            self.coerce_untyped_expr(rhs, &Type::Int)?;
            Ok((Type::Int, Type::Int))
        } else if lhs_ty == Type::UntypedInt {
            if !rhs_ty.is_numeric() {
                return self.error(op_span, "numeric operands are required");
            }
            let target = numeric_operand_target(&rhs_ty);
            self.coerce_untyped_expr(lhs, &target)?;
            Ok((target, rhs_ty))
        } else if rhs_ty == Type::UntypedInt {
            if !lhs_ty.is_numeric() {
                return self.error(op_span, "numeric operands are required");
            }
            let target = numeric_operand_target(&lhs_ty);
            self.coerce_untyped_expr(rhs, &target)?;
            Ok((lhs_ty, target))
        } else {
            Ok((lhs_ty, rhs_ty))
        }
    }

    fn ensure_assignable(
        &mut self,
        expr: &mut Expr,
        source: &Type,
        target: &Type,
        span: Span,
    ) -> Result<(), CheckError> {
        if matches!(target, Type::Void | Type::ClassMeta(_))
            || matches!(source, Type::Void | Type::ClassMeta(_))
        {
            return self.error(
                span,
                format!(
                    "cannot use a value of type `{}` as `{}`",
                    source.name(),
                    target.name()
                ),
            );
        }

        if *source == Type::UntypedInt {
            return self.coerce_untyped_expr(expr, target);
        }

        if self.is_assignable(source, target) {
            Ok(())
        } else {
            self.error(
                span,
                format!(
                    "cannot use a value of type `{}` where `{}` is expected",
                    source.name(),
                    target.name()
                ),
            )
        }
    }

    fn is_assignable(&self, source: &Type, target: &Type) -> bool {
        if source == target {
            return true;
        }
        if let (Type::Class(source_name), Type::Class(target_name)) = (source, target) {
            let Some(source_index) = self.index.type_by_full.get(source_name).copied() else {
                return false;
            };
            let Some(target_index) = self.index.type_by_full.get(target_name).copied() else {
                return false;
            };
            let source_info = &self.types[source_index];
            let target_info = &self.types[target_index];
            return match (source_info.kind, target_info.kind) {
                (TypeKind::Class, TypeKind::Class) => {
                    self.is_subclass_or_same(source_index, target_index)
                }
                (TypeKind::Class, TypeKind::Interface) => {
                    source_info.interfaces.contains(&target_index)
                }
                (TypeKind::Interface, TypeKind::Interface) => source_index == target_index,
                (TypeKind::Interface, TypeKind::Class) => {
                    target_info.full_name == native::OBJECT_FULL
                }
            };
        }
        source.widens_to(target)
    }

    fn coerce_untyped_expr(&self, expr: &mut Expr, target: &Type) -> Result<(), CheckError> {
        let value = match &expr.kind {
            ExprKind::IntLit {
                value,
                suffix: None,
            } => *value,
            _ => {
                return self.error(
                    expr.span,
                    "internal error: expected an untyped integer literal",
                );
            }
        };

        if target.is_integer() {
            self.check_int_range(value, target, expr.span)?;
        } else if !target.is_float() {
            return self.error(
                expr.span,
                format!("integer literal cannot be used as `{}`", target.name()),
            );
        }

        expr.ty = Some(target.clone());
        Ok(())
    }

    fn check_int_range(&self, value: i128, ty: &Type, span: Span) -> Result<(), CheckError> {
        let (min, max) = match ty {
            Type::Byte => (i8::MIN as i128, i8::MAX as i128),
            Type::Short => (i16::MIN as i128, i16::MAX as i128),
            Type::Int => (i32::MIN as i128, i32::MAX as i128),
            Type::Long => (i64::MIN as i128, i64::MAX as i128),
            _ => return Ok(()),
        };
        if value < min || value > max {
            return self.error(
                span,
                format!(
                    "integer literal {value} is out of range for `{}`",
                    ty.name()
                ),
            );
        }
        Ok(())
    }

    fn check_constructor_flow(&self, body: &Block) -> Result<(), CheckError> {
        let init_param = self
            .init_param
            .as_deref()
            .expect("constructor flow requires an init parameter");
        let class_index = self
            .current_class
            .expect("constructor flow requires a class");
        let fields: Vec<String> = self.types[class_index]
            .own_fields
            .iter()
            .map(|field| field.name.clone())
            .collect();
        let mut assigned = HashSet::new();
        let always_returns = self.flow_block(body, &mut assigned, init_param, &fields)?;
        if !always_returns {
            return self.error(
                body.span,
                "a constructor must return the compiler-provided result parameter on all paths",
            );
        }
        Ok(())
    }

    fn flow_block(
        &self,
        block: &Block,
        assigned: &mut HashSet<String>,
        init_param: &str,
        fields: &[String],
    ) -> Result<bool, CheckError> {
        for stmt in &block.stmts {
            if self.flow_stmt(stmt, assigned, init_param, fields)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn flow_stmt(
        &self,
        stmt: &Stmt,
        assigned: &mut HashSet<String>,
        init_param: &str,
        fields: &[String],
    ) -> Result<bool, CheckError> {
        match &stmt.kind {
            StmtKind::Return(_) => {
                let missing: Vec<String> = fields
                    .iter()
                    .filter(|field| !assigned.contains(*field))
                    .cloned()
                    .collect();
                if !missing.is_empty() {
                    return self.error(
                        stmt.span,
                        format!(
                            "constructor must initialize every field before returning; missing: {}",
                            missing.join(", ")
                        ),
                    );
                }
                Ok(true)
            }
            StmtKind::Assign { target, op, .. } => {
                if *op == AssignOp::Assign
                    && let ExprKind::Member {
                        object: boxed_object,
                        name,
                        ..
                    } = &target.kind
                    && let ExprKind::Ident(object_name) = &boxed_object.kind
                    && object_name == init_param
                    && fields.contains(name)
                {
                    assigned.insert(name.clone());
                }
                Ok(false)
            }
            StmtKind::If {
                then_block,
                else_block,
                ..
            } => {
                let before = assigned.clone();

                let mut then_assigned = before.clone();
                let then_returns =
                    self.flow_block(then_block, &mut then_assigned, init_param, fields)?;

                let mut fallthrough_sets = Vec::new();
                if !then_returns {
                    fallthrough_sets.push(then_assigned);
                }

                if let Some(else_block) = else_block {
                    let mut else_assigned = before.clone();
                    let else_returns =
                        self.flow_block(else_block, &mut else_assigned, init_param, fields)?;
                    if !else_returns {
                        fallthrough_sets.push(else_assigned);
                    }
                } else {
                    fallthrough_sets.push(before.clone());
                }

                if fallthrough_sets.is_empty() {
                    Ok(true)
                } else {
                    let mut iter = fallthrough_sets.into_iter();
                    let mut merged = iter.next().expect("at least one fallthrough");
                    for set in iter {
                        merged.retain(|field| set.contains(field));
                    }
                    *assigned = merged;
                    Ok(false)
                }
            }
            StmtKind::While { body, .. } => {
                let mut body_assigned = assigned.clone();
                self.flow_block(body, &mut body_assigned, init_param, fields)?;
                Ok(false)
            }
            StmtKind::For { body, .. } => {
                let mut body_assigned = assigned.clone();
                self.flow_block(body, &mut body_assigned, init_param, fields)?;
                Ok(false)
            }
            StmtKind::Block(block) => self.flow_block(block, assigned, init_param, fields),
            StmtKind::Var(_) | StmtKind::Expr(_) => Ok(false),
        }
    }
}

fn is_numeric_ish(ty: &Type) -> bool {
    ty.is_numeric() || matches!(ty, Type::UntypedInt)
}

fn numeric_operand_target(ty: &Type) -> Type {
    match ty {
        Type::Byte | Type::Short | Type::Int => Type::Int,
        Type::Long => Type::Long,
        Type::Float => Type::Float,
        Type::Double => Type::Double,
        other => other.clone(),
    }
}
