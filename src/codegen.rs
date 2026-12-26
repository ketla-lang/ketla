//! Native x86-64 code generator.
//!
//! Ketla is lowered to a small stack-based calling convention:
//!
//! * callers push arguments in source order, so the last argument is on top;
//! * callees read argument `i` (0-based, of `n`) from `[rbp + 16 + 8*(n-1-i)]`;
//! * every value is a 64-bit word; integers are sign-extended to their type and
//!   floats/doubles live in the low 32/64 bits of the word;
//! * the result is returned in `rax`.
//!
//! Objects are arena-allocated, with a vtable pointer at offset 0 and every
//! field occupying one 8-byte slot. The runtime is emitted by
//! [`crate::native_runtime`].

use std::collections::HashMap;
use std::fmt::Write as _;

use crate::ast::*;
use crate::checker::{ConstructorInfo, MethodInfo, ParamInfo, ProgramInfo, TypeKind};
use crate::native::{self, NativeImpl};
use crate::native_runtime as rt;
use crate::program::Program;
use crate::source::Span;
use crate::types::Type;
use crate::x86::{Assembler, Cond, Reg, Xmm};

pub fn generate(program: &Program, info: &ProgramInfo) -> Vec<u8> {
    NativeCodegen::new(program, info).generate()
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct GenericInstantiation {
    owner: usize,
    name: String,
    type_args: Vec<Type>,
}

struct FunctionCtx {
    return_ty: Type,
    receiver_offset: Option<i32>,
    init_param: Option<(String, i32)>,
    current_class: Option<usize>,
    source_index: usize,
    type_subst: HashMap<String, Type>,
    scopes: Vec<HashMap<String, i32>>,
    frame_size: i32,
    frame_patch: usize,
    with_frame: bool,
    fill_returns: Vec<FillReturnContext>,
}

#[derive(Clone)]
struct FillReturnContext {
    array_offset: i32,
    index_offset: i32,
    element_ty: Type,
    next_label: String,
}

impl FunctionCtx {
    fn empty() -> Self {
        Self {
            return_ty: Type::Void,
            receiver_offset: None,
            init_param: None,
            current_class: None,
            source_index: 0,
            type_subst: HashMap::new(),
            scopes: Vec::new(),
            frame_size: 0,
            frame_patch: 0,
            with_frame: false,
            fill_returns: Vec::new(),
        }
    }
}

struct NativeCodegen<'a> {
    program: &'a Program,
    info: &'a ProgramInfo,
    asm: Assembler,
    strings: HashMap<String, String>,
    next_string: usize,
    generic_instantiations: Vec<GenericInstantiation>,
    field_offsets: Vec<HashMap<String, i32>>,
    object_sizes: Vec<i32>,
    ctx: FunctionCtx,
}

impl<'a> NativeCodegen<'a> {
    fn new(program: &'a Program, info: &'a ProgramInfo) -> Self {
        Self {
            program,
            info,
            asm: Assembler::new(),
            strings: HashMap::new(),
            next_string: 0,
            generic_instantiations: Vec::new(),
            field_offsets: Vec::new(),
            object_sizes: Vec::new(),
            ctx: FunctionCtx::empty(),
        }
    }

    fn generate(mut self) -> Vec<u8> {
        rt::emit(&mut self.asm);
        self.compute_layouts();
        self.plan_generic_instantiations();
        self.emit_start();
        self.emit_main();
        self.emit_class_functions();
        self.emit_generic_definitions();
        self.emit_vtables();
        self.emit_class_infos();
        self.emit_static_fields();
        self.emit_stream_instances();
        self.asm.finish()
    }

    // ----- program layout ----------------------------------------------

    fn compute_layouts(&mut self) {
        let count = self.info.types.len();
        self.field_offsets = vec![HashMap::new(); count];
        self.object_sizes = vec![0; count];
        let mut state = vec![0u8; count];
        for index in 0..count {
            if self.info.types[index].kind == TypeKind::Class {
                self.compute_layout(index, &mut state);
            }
        }
    }

    fn compute_layout(&mut self, index: usize, state: &mut [u8]) {
        if state[index] == 2 {
            return;
        }
        assert!(state[index] == 0, "inheritance cycle in native codegen");
        state[index] = 1;
        let info = self.info.types[index].clone();
        let (mut offsets, mut next) = if let Some(parent) = info.parent {
            self.compute_layout(parent, state);
            (
                self.field_offsets[parent].clone(),
                self.object_sizes[parent],
            )
        } else {
            (HashMap::new(), 8)
        };
        for field in &info.own_fields {
            offsets.insert(field.name.clone(), next);
            next += 8;
        }
        self.field_offsets[index] = offsets;
        self.object_sizes[index] = next;
        state[index] = 2;
    }

    // ----- generic planning --------------------------------------------

    fn plan_generic_instantiations(&mut self) {
        let empty = HashMap::new();
        let main = self.program.main.file.main.clone();
        self.plan_block(&main, &empty);
        for type_index in 0..self.program.types.len() {
            if self.info.types[type_index].kind != TypeKind::Class {
                continue;
            }
            let class = match &self.program.types[type_index].file.decl {
                TypeDecl::Class(class) => class.clone(),
                TypeDecl::Interface(_) => continue,
            };
            for member in &class.members {
                if let Member::Method(method) = member
                    && method.generic_params.is_empty()
                    && let Some(body) = &method.body
                {
                    self.plan_block(body, &empty);
                }
            }
        }
    }

    fn plan_block(&mut self, block: &Block, bindings: &HashMap<String, Type>) {
        for stmt in &block.stmts {
            self.plan_stmt(stmt, bindings);
        }
    }

    fn plan_stmt(&mut self, stmt: &Stmt, bindings: &HashMap<String, Type>) {
        match &stmt.kind {
            StmtKind::Var(decl) => self.plan_expr(&decl.init, bindings),
            StmtKind::Assign { target, value, .. } => {
                self.plan_expr(target, bindings);
                self.plan_expr(value, bindings);
            }
            StmtKind::Expr(expr) => self.plan_expr(expr, bindings),
            StmtKind::Return(Some(expr)) => self.plan_expr(expr, bindings),
            StmtKind::Return(None) => {}
            StmtKind::If {
                cond,
                then_block,
                else_block,
            } => {
                self.plan_expr(cond, bindings);
                self.plan_block(then_block, bindings);
                if let Some(else_block) = else_block {
                    self.plan_block(else_block, bindings);
                }
            }
            StmtKind::While { cond, body } => {
                self.plan_expr(cond, bindings);
                self.plan_block(body, bindings);
            }
            StmtKind::For { cond, step, body } => {
                self.plan_expr(cond, bindings);
                self.plan_block(body, bindings);
                self.plan_stmt(step, bindings);
            }
            StmtKind::Block(block) => self.plan_block(block, bindings),
        }
    }

    fn plan_expr(&mut self, expr: &Expr, bindings: &HashMap<String, Type>) {
        match &expr.kind {
            ExprKind::Call {
                callee,
                args,
                type_args,
                resolved: _,
            } => {
                if let ExprKind::Member { object, name, .. } = &callee.kind {
                    if !matches!(object.kind, ExprKind::Super)
                        && !type_args.is_empty()
                        && let Some(receiver_ty) = object.ty.as_ref()
                        && let Some(template) = self.generic_call_template(receiver_ty, name)
                    {
                        let concrete_type_args = type_args
                            .iter()
                            .map(|ty| ty.substitute(bindings))
                            .collect::<Vec<_>>();
                        if self.info.types[template.owner].kind == TypeKind::Interface {
                            self.plan_interface_generic_instantiations(
                                template.owner,
                                &template.name,
                                &concrete_type_args,
                            );
                        } else if !template.is_native {
                            self.ensure_generic_instantiation(
                                template.owner,
                                &template.name,
                                concrete_type_args,
                            );
                        }
                    }
                    if !matches!(object.kind, ExprKind::Super) {
                        self.plan_expr(object, bindings);
                    }
                }
                for arg in args {
                    self.plan_expr(arg, bindings);
                }
            }
            ExprKind::Member { object, .. } => self.plan_expr(object, bindings),
            ExprKind::Unary { expr: inner, .. } => self.plan_expr(inner, bindings),
            ExprKind::Binary { lhs, rhs, .. } => {
                self.plan_expr(lhs, bindings);
                self.plan_expr(rhs, bindings);
            }
            ExprKind::ArrayNew { length, init, .. } => {
                self.plan_expr(length, bindings);
                match init {
                    ArrayInit::List(elements) => {
                        for element in elements {
                            self.plan_expr(element, bindings);
                        }
                    }
                    ArrayInit::Fill { body, .. } => self.plan_block(body, bindings),
                }
            }
            ExprKind::Index { object, index } => {
                self.plan_expr(object, bindings);
                self.plan_expr(index, bindings);
            }
            _ => {}
        }
    }

    fn ensure_generic_instantiation(&mut self, owner: usize, name: &str, type_args: Vec<Type>) {
        let instantiation = GenericInstantiation {
            owner,
            name: name.to_string(),
            type_args,
        };
        if self.generic_instantiations.contains(&instantiation) {
            return;
        }
        self.generic_instantiations.push(instantiation.clone());
        let template = self.generic_template(owner, &instantiation.name);
        let bindings = self.bindings_for(&template, &instantiation.type_args);
        let body = self.generic_method_body(owner, &instantiation.name);
        self.plan_block(&body, &bindings);
    }

    fn plan_interface_generic_instantiations(
        &mut self,
        interface_index: usize,
        name: &str,
        type_args: &[Type],
    ) {
        let mut implementations = Vec::new();
        for class_info in &self.info.types {
            if class_info.kind != TypeKind::Class
                || class_info.is_abstract
                || !class_info.interfaces.contains(&interface_index)
            {
                continue;
            }
            if let Some(implementation) = class_info.generic_instance_methods.get(name)
                && !implementation.is_native
            {
                implementations.push((implementation.owner, implementation.name.clone()));
            }
        }
        for (owner, method_name) in implementations {
            self.ensure_generic_instantiation(owner, &method_name, type_args.to_vec());
        }
    }

    fn generic_template(&self, owner: usize, name: &str) -> MethodInfo {
        let info = &self.info.types[owner];
        info.generic_static_methods
            .get(name)
            .or_else(|| info.generic_instance_methods.get(name))
            .cloned()
            .unwrap_or_else(|| panic!("unknown generic method `{name}`"))
    }

    fn generic_method_body(&self, owner: usize, name: &str) -> Block {
        let class = match &self.program.types[owner].file.decl {
            TypeDecl::Class(class) => class,
            TypeDecl::Interface(_) => panic!("generic method owner is not a class"),
        };
        for member in &class.members {
            if let Member::Method(method) = member
                && method.name == name
                && !method.generic_params.is_empty()
            {
                return method
                    .body
                    .clone()
                    .expect("a generic method must have a body");
            }
        }
        panic!("generic method `{name}` has no body");
    }

    fn generic_call_template(&self, receiver_ty: &Type, name: &str) -> Option<MethodInfo> {
        match receiver_ty {
            Type::ClassMeta(full) => {
                let index = self.type_index(full);
                self.info.types[index]
                    .generic_static_methods
                    .get(name)
                    .cloned()
            }
            Type::Class(full) => {
                let index = self.type_index(full);
                self.info.types[index]
                    .generic_instance_methods
                    .get(name)
                    .cloned()
            }
            _ => None,
        }
    }

    fn bindings_for(&self, template: &MethodInfo, type_args: &[Type]) -> HashMap<String, Type> {
        template
            .generic_params
            .iter()
            .cloned()
            .zip(type_args.iter().cloned())
            .collect()
    }

    fn concrete_method_info(
        &self,
        template: &MethodInfo,
        bindings: &HashMap<String, Type>,
    ) -> MethodInfo {
        let mut method = template.clone();
        method.generic_params.clear();
        method.return_ty = method.return_ty.substitute(bindings);
        for param in &mut method.params {
            param.ty = param.ty.substitute(bindings);
        }
        method
    }

    // ----- function assembly helpers -----------------------------------

    fn intern_c_string(&mut self, text: &str) -> String {
        if let Some(label) = self.strings.get(text) {
            return label.clone();
        }
        let label = format!("str_{}", self.next_string);
        self.next_string += 1;
        self.strings.insert(text.to_string(), label.clone());
        self.asm.bind_data(&label);
        self.asm.data_bytes(text.as_bytes());
        self.asm.data_u8(0);
        label
    }

    fn alloc_local(&mut self) -> i32 {
        self.ctx.frame_size += 8;
        -self.ctx.frame_size
    }

    fn push_scope(&mut self) {
        self.ctx.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.ctx.scopes.pop();
    }

    fn declare_var(&mut self, name: &str, offset: i32) {
        self.ctx
            .scopes
            .last_mut()
            .expect("a scope must be active")
            .insert(name.to_string(), offset);
    }

    fn lookup_var(&self, name: &str) -> Option<i32> {
        for scope in self.ctx.scopes.iter().rev() {
            if let Some(offset) = scope.get(name) {
                return Some(*offset);
            }
        }
        None
    }

    fn resolve_type(&self, ty: &Type) -> Type {
        match ty {
            Type::Param(name) => match self.ctx.type_subst.get(name) {
                Some(actual) => self.resolve_type(actual),
                None => ty.clone(),
            },
            Type::Array(element) => Type::Array(Box::new(self.resolve_type(element))),
            other => other.clone(),
        }
    }

    fn expr_type(&self, expr: &Expr) -> Type {
        self.resolve_type(
            expr.ty
                .as_ref()
                .expect("expression type must be resolved before code generation"),
        )
    }

    fn type_index(&self, full_name: &str) -> usize {
        *self
            .info
            .type_by_full
            .get(full_name)
            .unwrap_or_else(|| panic!("unknown type `{full_name}` in native codegen"))
    }

    fn object_to_string_slot(&self) -> usize {
        let object_index = *self
            .info
            .type_by_full
            .get(native::OBJECT_FULL)
            .expect("the KDK must define `ketla.lang.Object`");
        self.info.types[object_index]
            .instance_methods
            .get("toString")
            .and_then(|methods| methods.first())
            .and_then(|method| method.slot)
            .expect("`Object.toString` must have a vtable slot")
    }

    fn emit_object_print(&mut self, fd: u32, arg: &Expr) {
        self.emit_expr(arg);
        let slot = self.object_to_string_slot();
        self.asm.mov_r64_mem(Reg::Rcx, Reg::Rax, 0);
        self.asm.mov_r64_mem(Reg::Rcx, Reg::Rcx, (slot * 8) as i32);
        self.asm.push(Reg::Rax);
        self.asm.call_reg(Reg::Rcx);
        self.asm.add_rsp_imm32(8);

        // The PrintStream receiver slot is no longer needed; reuse it for
        // the destination descriptor the runtime helper expects.
        self.asm.mov_r32_imm32(Reg::Rcx, fd);
        self.asm.mov_mem_r64(Reg::Rsp, 0, Reg::Rcx);
        self.asm.push(Reg::Rax);
        self.asm.call_label(&println_label(&Type::Str));
    }

    fn emit_epilogue(&mut self) {
        self.asm.mov_rsp_rbp();
        self.asm.pop_rbp();
        self.asm.ret();
    }

    fn patch_frame(&mut self) {
        let size = ((self.ctx.frame_size + 15) / 16 * 16) as u32;
        self.asm.patch_code_u32(self.ctx.frame_patch, size);
    }

    fn emit_return_value_from_rax(&mut self) {
        self.asm.push(Reg::Rax);
        if self.ctx.with_frame {
            self.asm.call_label(rt::POP_FRAME);
        }
        self.asm.pop(Reg::Rax);
        self.emit_epilogue();
    }

    fn emit_void_return(&mut self) {
        if self.ctx.with_frame {
            self.asm.call_label(rt::POP_FRAME);
        }
        self.emit_epilogue();
    }

    fn finish_function(&mut self) {
        if self.ctx.with_frame {
            self.asm.call_label(rt::POP_FRAME);
        }
        if self.ctx.return_ty != Type::Void {
            self.asm.xor_rr(Reg::Rax, Reg::Rax);
        }
        self.emit_epilogue();
        self.patch_frame();
    }

    #[allow(clippy::too_many_arguments)]
    fn begin_function(
        &mut self,
        label: &str,
        return_ty: Type,
        named_params: &[ParamInfo],
        has_receiver: bool,
        init_name: Option<&str>,
        with_frame: bool,
        frame_label: &str,
        frame_file: &str,
        source_index: usize,
        current_class: Option<usize>,
        type_subst: HashMap<String, Type>,
    ) {
        assert!(
            !(has_receiver && init_name.is_some()),
            "a function cannot have both a receiver and an init parameter"
        );
        let total_args =
            named_params.len() + usize::from(has_receiver) + usize::from(init_name.is_some());

        self.asm.bind_code(label);
        self.asm.push_rbp();
        self.asm.mov_rbp_rsp();
        let frame_patch = self.asm.sub_rsp_placeholder();
        self.ctx = FunctionCtx {
            return_ty,
            receiver_offset: None,
            init_param: None,
            current_class,
            source_index,
            type_subst,
            scopes: vec![HashMap::new()],
            frame_size: 0,
            frame_patch,
            with_frame,
            fill_returns: Vec::new(),
        };

        let mut named_start = 0;
        if has_receiver {
            self.ctx.receiver_offset = Some(arg_off(total_args, 0));
            named_start = 1;
        }
        if let Some(name) = init_name {
            let offset = arg_off(total_args, 0);
            self.ctx.init_param = Some((name.to_string(), offset));
            self.ctx.scopes[0].insert(name.to_string(), offset);
            named_start = 1;
        }
        for (index, param) in named_params.iter().enumerate() {
            let offset = arg_off(total_args, named_start + index);
            self.ctx.scopes[0].insert(param.name.clone(), offset);
        }

        if with_frame {
            let label_string = self.intern_c_string(frame_label);
            let file_string = self.intern_c_string(frame_file);
            self.asm.mov_label_addr(Reg::Rax, &label_string);
            self.asm.push(Reg::Rax);
            self.asm.mov_label_addr(Reg::Rax, &file_string);
            self.asm.push(Reg::Rax);
            self.asm.call_label(rt::PUSH_FRAME);
            self.asm.add_rsp_imm32(16);
        }
    }

    // ----- entry and functions -----------------------------------------

    fn emit_start(&mut self) {
        self.asm.bind_code(rt::START);
        self.asm.call_label(rt::MAIN);
        self.asm.mov_r32_r32(Reg::Rdi, Reg::Rax);
        self.asm.mov_r32_imm32(Reg::Rax, 60);
        self.asm.syscall();
        let halt = self.asm.fresh_label("halt");
        self.asm.jmp_label(&halt);
        self.asm.bind_code(&halt);
        self.asm.jmp_label(&halt);
    }

    fn emit_main(&mut self) {
        let source_index = self.program.main.source_index;
        let file = self.program.sources[source_index].name.clone();
        self.begin_function(
            rt::MAIN,
            Type::Byte,
            &[],
            false,
            None,
            true,
            "Class Main",
            &file,
            source_index,
            None,
            HashMap::new(),
        );
        let block = self.program.main.file.main.clone();
        self.emit_block(&block);
        self.finish_function();
    }

    fn emit_class_functions(&mut self) {
        for type_index in 0..self.info.types.len() {
            let info = self.info.types[type_index].clone();
            if info.kind != TypeKind::Class {
                continue;
            }
            let class = match &self.program.types[type_index].file.decl {
                TypeDecl::Class(class) => class.clone(),
                TypeDecl::Interface(_) => continue,
            };
            for member in &class.members {
                let Member::Method(method) = member else {
                    continue;
                };
                if method.is_native {
                    if method.generic_params.is_empty() {
                        self.emit_native_thunk(type_index, method);
                    }
                    continue;
                }
                if method.body.is_none() || !method.generic_params.is_empty() {
                    continue;
                }
                if method.is_constructor {
                    let constructor = info
                        .constructor
                        .as_ref()
                        .expect("constructor information is missing")
                        .clone();
                    self.emit_constructor_body(type_index, method, &constructor);
                } else {
                    let method_info = self.method_info_for_ast(type_index, method);
                    if method.scope == Scope::Instance {
                        self.emit_instance_method(type_index, method, &method_info);
                    } else {
                        self.emit_static_method(type_index, method, &method_info);
                    }
                }
            }
            let constructor = info
                .constructor
                .as_ref()
                .expect("class must have constructor information")
                .clone();
            if !constructor.explicit {
                self.emit_implicit_constructor_body(type_index, &constructor);
            }
            if !info.is_abstract {
                self.emit_constructor_wrapper(type_index, &constructor);
            }
        }
    }

    fn method_info_for_ast(&self, type_index: usize, method: &MethodDecl) -> MethodInfo {
        let info = &self.info.types[type_index];
        if method.is_constructor {
            info.constructor
                .as_ref()
                .expect("constructor information is missing")
                .method
                .clone()
        } else {
            let param_types: Vec<Type> = method
                .params
                .iter()
                .map(|param| {
                    param
                        .resolved_ty
                        .clone()
                        .expect("method parameter type must be resolved")
                })
                .collect();
            let methods = if method.scope == Scope::Static {
                info.static_methods.get(&method.name)
            } else {
                info.instance_methods.get(&method.name)
            };
            let Some(methods) = methods else {
                panic!("method `{}` is missing", method.name);
            };
            methods
                .iter()
                .find(|candidate| {
                    candidate.name == method.name
                        && candidate
                            .params
                            .iter()
                            .zip(param_types.iter())
                            .all(|(left, right)| left.ty == *right)
                        && candidate.params.len() == param_types.len()
                })
                .cloned()
                .unwrap_or_else(|| panic!("method `{}` is missing", method.name))
        }
    }

    fn emit_native_thunk(&mut self, type_index: usize, method: &MethodDecl) {
        let info = self.info.types[type_index].clone();
        let method_info = self.method_info_for_ast(type_index, method);
        let param_types: Vec<Type> = method_info
            .params
            .iter()
            .map(|param| param.ty.clone())
            .collect();
        let label = label_method(&info.full_name, &method.name, &param_types);
        let Some(implementation) = native::lookup(&info.full_name, &method.name) else {
            panic!(
                "native method `{}.{}` has no compiler implementation",
                info.full_name, method.name
            );
        };
        self.asm.bind_code(&label);
        match implementation {
            NativeImpl::Runtime(runtime_label) => self.asm.jmp_label(runtime_label),
            NativeImpl::DataLabel(data_label) => {
                self.asm.mov_label_addr(Reg::Rax, data_label);
                self.asm.ret();
            }
            NativeImpl::Println(_) => panic!(
                "native generic method `{}.{}` must not generate a thunk",
                info.full_name, method.name
            ),
        }
    }

    fn emit_instance_method(
        &mut self,
        type_index: usize,
        method: &MethodDecl,
        method_info: &MethodInfo,
    ) {
        let info = self.info.types[type_index].clone();
        let file = self.program.sources[info.source_index].name.clone();
        let body = method
            .body
            .as_ref()
            .expect("method body is missing")
            .clone();
        let param_types: Vec<Type> = method_info
            .params
            .iter()
            .map(|param| param.ty.clone())
            .collect();
        let label = label_method(&info.full_name, &method.name, &param_types);
        let frame_label = format!("Class {}.{}", info.simple_name, method.name);
        self.begin_function(
            &label,
            method_info.return_ty.clone(),
            &method_info.params,
            true,
            None,
            true,
            &frame_label,
            &file,
            info.source_index,
            Some(type_index),
            HashMap::new(),
        );
        self.emit_block(&body);
        self.finish_function();
    }

    fn emit_static_method(
        &mut self,
        type_index: usize,
        method: &MethodDecl,
        method_info: &MethodInfo,
    ) {
        let info = self.info.types[type_index].clone();
        let file = self.program.sources[info.source_index].name.clone();
        let body = method
            .body
            .as_ref()
            .expect("method body is missing")
            .clone();
        let param_types: Vec<Type> = method_info
            .params
            .iter()
            .map(|param| param.ty.clone())
            .collect();
        let label = label_method(&info.full_name, &method.name, &param_types);
        let frame_label = format!("Class {}.{}", info.simple_name, method.name);
        self.begin_function(
            &label,
            method_info.return_ty.clone(),
            &method_info.params,
            false,
            None,
            true,
            &frame_label,
            &file,
            info.source_index,
            Some(type_index),
            HashMap::new(),
        );
        self.emit_block(&body);
        self.finish_function();
    }

    fn emit_constructor_body(
        &mut self,
        type_index: usize,
        method: &MethodDecl,
        constructor: &ConstructorInfo,
    ) {
        let info = self.info.types[type_index].clone();
        let file = self.program.sources[info.source_index].name.clone();
        let body = method
            .body
            .as_ref()
            .expect("constructor body is missing")
            .clone();
        let label = label_constructor_body(&info.full_name);
        let frame_label = format!("Class {}.new", info.simple_name);
        let init_name = constructor
            .method
            .init_param
            .as_ref()
            .expect("constructor init parameter is missing")
            .name
            .clone();
        self.begin_function(
            &label,
            constructor.method.return_ty.clone(),
            &constructor.method.params,
            false,
            Some(&init_name),
            true,
            &frame_label,
            &file,
            info.source_index,
            Some(type_index),
            HashMap::new(),
        );
        self.emit_block(&body);
        self.finish_function();
    }

    fn emit_implicit_constructor_body(&mut self, type_index: usize, constructor: &ConstructorInfo) {
        let info = self.info.types[type_index].clone();
        let file = self.program.sources[info.source_index].name.clone();
        let label = label_constructor_body(&info.full_name);
        let frame_label = format!("Class {}.new", info.simple_name);
        let init_name = constructor
            .method
            .init_param
            .as_ref()
            .expect("implicit constructor init parameter is missing")
            .name
            .clone();
        self.begin_function(
            &label,
            constructor.method.return_ty.clone(),
            &[],
            false,
            Some(&init_name),
            true,
            &frame_label,
            &file,
            info.source_index,
            Some(type_index),
            HashMap::new(),
        );
        let init_offset = self
            .ctx
            .init_param
            .as_ref()
            .expect("init parameter must be in scope")
            .1;
        if let Some(parent) = info.parent {
            let parent_info = self.info.types[parent].clone();
            self.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, init_offset);
            self.asm.push(Reg::Rax);
            self.asm
                .call_label(&label_constructor_body(&parent_info.full_name));
            self.asm.add_rsp_imm32(8);
        }
        self.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, init_offset);
        self.emit_return_value_from_rax();
        self.patch_frame();
    }

    fn emit_constructor_wrapper(&mut self, type_index: usize, constructor: &ConstructorInfo) {
        let info = self.info.types[type_index].clone();
        let label = label_constructor_wrapper(&info.full_name);
        let body_label = label_constructor_body(&info.full_name);
        let vtable_label = label_vtable(&info.full_name);
        let size = self.object_sizes[type_index];
        let param_count = constructor.method.params.len();

        self.asm.bind_code(&label);
        self.asm.push_rbp();
        self.asm.mov_rbp_rsp();
        self.asm.sub_rsp_imm32(8);

        self.asm.mov_r64_imm64(Reg::Rax, size as u64);
        self.asm.push(Reg::Rax);
        self.asm.call_label(rt::ALLOC);
        self.asm.add_rsp_imm32(8);
        self.asm.mov_mem_r64(Reg::Rbp, -8, Reg::Rax);

        self.asm.mov_r64_mem(Reg::Rcx, Reg::Rbp, -8);
        self.asm.mov_label_addr(Reg::Rdx, &vtable_label);
        self.asm.mov_mem_r64(Reg::Rcx, 0, Reg::Rdx);

        self.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, -8);
        self.asm.push(Reg::Rax);
        for index in 0..param_count {
            let offset = arg_off(param_count, index);
            self.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, offset);
            self.asm.push(Reg::Rax);
        }
        self.asm.call_label(&body_label);
        self.asm.add_rsp_imm32(((param_count + 1) * 8) as u32);

        self.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, -8);
        self.asm.mov_rsp_rbp();
        self.asm.pop_rbp();
        self.asm.ret();
    }

    fn emit_generic_definitions(&mut self) {
        let instantiations = self.generic_instantiations.clone();
        for instantiation in instantiations {
            let template = self.generic_template(instantiation.owner, &instantiation.name);
            let bindings = self.bindings_for(&template, &instantiation.type_args);
            let concrete = self.concrete_method_info(&template, &bindings);
            let info = self.info.types[instantiation.owner].clone();
            let file = self.program.sources[info.source_index].name.clone();
            let body = self.generic_method_body(instantiation.owner, &instantiation.name);
            let label = label_generic_method(
                &info.full_name,
                &instantiation.name,
                &instantiation.type_args,
            );
            let frame_label = format!("Class {}.{}", info.simple_name, instantiation.name);
            let has_receiver = concrete.scope == Scope::Instance;
            self.begin_function(
                &label,
                concrete.return_ty.clone(),
                &concrete.params,
                has_receiver,
                None,
                true,
                &frame_label,
                &file,
                info.source_index,
                Some(instantiation.owner),
                bindings,
            );
            self.emit_block(&body);
            self.finish_function();
        }
    }

    fn emit_vtables(&mut self) {
        let slots = self.info.slots.clone();
        for type_index in 0..self.info.types.len() {
            let info = self.info.types[type_index].clone();
            if info.kind != TypeKind::Class {
                continue;
            }
            self.asm.data_label_ref(&label_class_info(&info.full_name));
            let label = label_vtable(&info.full_name);
            self.asm.bind_data(&label);
            if slots.is_empty() {
                self.asm.data_u64(0);
                continue;
            }
            for slot_index in 0..slots.len() {
                match info.vtable.get(slot_index).copied().flatten() {
                    Some(owner) => {
                        let owner_full = self.info.types[owner].full_name.clone();
                        let param_types: Vec<Type> = slots[slot_index]
                            .params
                            .iter()
                            .map(|param| param.ty.clone())
                            .collect();
                        let target =
                            label_method(&owner_full, &slots[slot_index].name, &param_types);
                        self.asm.data_label_ref(&target);
                    }
                    None => self.asm.data_u64(0),
                }
            }
        }
    }

    fn emit_class_infos(&mut self) {
        let Some(class_index) = self.info.type_by_full.get(native::CLASS_FULL).copied() else {
            return;
        };
        let class_size = self.object_sizes[class_index] as usize;
        let name_offset = self.field_offsets[class_index]
            .get("name")
            .copied()
            .expect("the KDK `Class` type must have a `name` field")
            as usize;

        let class_names: Vec<String> = self
            .info
            .types
            .iter()
            .filter(|info| info.kind == TypeKind::Class)
            .map(|info| info.full_name.clone())
            .collect();
        let mut classes = Vec::with_capacity(class_names.len());
        for full_name in class_names {
            let name_label = self.intern_c_string(&full_name);
            classes.push((full_name, name_label));
        }

        for (full_name, name_label) in classes {
            self.asm.bind_data(&label_class_info(&full_name));
            self.asm.data_label_ref(&label_vtable(native::CLASS_FULL));
            if name_offset > 8 {
                self.asm.data_zeros(name_offset - 8);
            }
            self.asm.data_label_ref(&name_label);
            let end = name_offset + 8;
            if class_size > end {
                self.asm.data_zeros(class_size - end);
            }
        }
    }

    fn emit_static_fields(&mut self) {
        for info in &self.info.types {
            if info.kind != TypeKind::Class {
                continue;
            }
            let mut names: Vec<&String> = info.static_fields.keys().collect();
            names.sort();
            for name in names {
                self.asm
                    .bind_data(&label_static_field(&info.full_name, name));
                self.asm.data_u64(0);
            }
        }
    }

    fn emit_stream_instances(&mut self) {
        for (full_name, label) in [
            (native::OUTPUT_PRINT_STREAM_FULL, rt::OUT_STREAM_INSTANCE),
            (native::ERRPUT_PRINT_STREAM_FULL, rt::ERR_STREAM_INSTANCE),
        ] {
            let Some(type_index) = self.info.type_by_full.get(full_name).copied() else {
                continue;
            };
            let size = self.object_sizes[type_index].max(8) as usize;
            self.asm.bind_data(label);
            self.asm.data_label_ref(&label_vtable(full_name));
            if size > 8 {
                self.asm.data_zeros(size - 8);
            }
        }
    }

    // ----- statements ---------------------------------------------------

    fn emit_block(&mut self, block: &Block) {
        self.push_scope();
        for stmt in &block.stmts {
            self.emit_stmt(stmt);
        }
        self.pop_scope();
    }

    fn emit_stmt(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            StmtKind::Var(decl) => {
                let ty = self.resolve_type(
                    decl.resolved_ty
                        .as_ref()
                        .expect("variable type must be resolved"),
                );
                let offset = self.alloc_local();
                self.emit_expr(&decl.init);
                let from = self.expr_type(&decl.init);
                self.convert(&from, &ty);
                self.asm.mov_mem_r64(Reg::Rbp, offset, Reg::Rax);
                self.declare_var(&decl.name, offset);
            }
            StmtKind::Assign { target, op, value } => {
                self.emit_assign(target, *op, value, stmt.span);
            }
            StmtKind::Expr(expr) => self.emit_expr(expr),
            StmtKind::Return(value) => {
                if let Some(fill) = self.ctx.fill_returns.last().cloned() {
                    let Some(expr) = value else {
                        panic!("an array fill return must produce a value");
                    };
                    self.emit_expr(expr);
                    let from = self.expr_type(expr);
                    self.convert(&from, &fill.element_ty);
                    self.asm.mov_r64_mem(Reg::Rcx, Reg::Rbp, fill.array_offset);
                    self.asm.mov_r64_mem(Reg::Rdx, Reg::Rbp, fill.index_offset);
                    self.asm.shl_r_imm8(Reg::Rdx, 3);
                    self.asm.add_rr(Reg::Rcx, Reg::Rdx);
                    self.asm.add_imm32(Reg::Rcx, 8);
                    self.asm.mov_mem_r64(Reg::Rcx, 0, Reg::Rax);
                    self.asm.jmp_label(&fill.next_label);
                } else {
                    match value {
                        Some(expr) => {
                            self.emit_expr(expr);
                            let from = self.expr_type(expr);
                            let to = self.ctx.return_ty.clone();
                            self.convert(&from, &to);
                            self.emit_return_value_from_rax();
                        }
                        None => self.emit_void_return(),
                    }
                }
            }
            StmtKind::If {
                cond,
                then_block,
                else_block,
            } => {
                let else_label = self.asm.fresh_label("if_else");
                let end_label = self.asm.fresh_label("if_end");
                self.emit_expr(cond);
                self.asm.test_rr(Reg::Rax, Reg::Rax);
                self.asm.jcc_label(Cond::E, &else_label);
                self.emit_block(then_block);
                if let Some(else_block) = else_block {
                    self.asm.jmp_label(&end_label);
                    self.asm.bind_code(&else_label);
                    self.emit_block(else_block);
                    self.asm.bind_code(&end_label);
                } else {
                    self.asm.bind_code(&else_label);
                }
            }
            StmtKind::While { cond, body } => {
                let loop_label = self.asm.fresh_label("while_loop");
                let end_label = self.asm.fresh_label("while_end");
                self.asm.bind_code(&loop_label);
                self.emit_expr(cond);
                self.asm.test_rr(Reg::Rax, Reg::Rax);
                self.asm.jcc_label(Cond::E, &end_label);
                self.emit_block(body);
                self.asm.jmp_label(&loop_label);
                self.asm.bind_code(&end_label);
            }
            StmtKind::For { cond, step, body } => {
                let loop_label = self.asm.fresh_label("for_loop");
                let end_label = self.asm.fresh_label("for_end");
                self.asm.bind_code(&loop_label);
                self.emit_expr(cond);
                self.asm.test_rr(Reg::Rax, Reg::Rax);
                self.asm.jcc_label(Cond::E, &end_label);
                self.emit_block(body);
                self.emit_stmt(step);
                self.asm.jmp_label(&loop_label);
                self.asm.bind_code(&end_label);
            }
            StmtKind::Block(block) => self.emit_block(block),
        }
    }

    fn emit_assign(&mut self, target: &Expr, op: AssignOp, value: &Expr, span: Span) {
        let target_ty = self.expr_type(target);
        if op == AssignOp::Assign {
            self.emit_lvalue_addr(target);
            self.asm.push(Reg::Rax);
            self.emit_expr(value);
            let from = self.expr_type(value);
            self.convert(&from, &target_ty);
            self.asm.pop(Reg::Rcx);
            self.asm.mov_mem_r64(Reg::Rcx, 0, Reg::Rax);
            return;
        }

        let rhs_ty = self.expr_type(value);
        let common = self.common_numeric_type(&target_ty, &rhs_ty);
        let bin_op = match op {
            AssignOp::Add => BinOp::Add,
            AssignOp::Sub => BinOp::Sub,
            AssignOp::Mul => BinOp::Mul,
            AssignOp::Div => BinOp::Div,
            AssignOp::Mod => BinOp::Mod,
            AssignOp::Assign => unreachable!(),
        };

        self.emit_lvalue_addr(target);
        self.asm.push(Reg::Rax);
        self.emit_expr(value);
        self.convert(&rhs_ty, &common);
        self.asm.push(Reg::Rax);
        self.asm.pop(Reg::R8);
        self.asm.pop(Reg::R9);
        self.asm.mov_r64_mem(Reg::Rax, Reg::R9, 0);
        self.convert(&target_ty, &common);
        self.asm.mov_r64_r64(Reg::Rcx, Reg::Rax);
        self.asm.mov_r64_r64(Reg::Rax, Reg::R8);
        self.asm.push(Reg::R9);
        self.emit_binary_core(bin_op, &common, span);
        self.asm.pop(Reg::R9);
        self.convert(&common, &target_ty);
        self.asm.mov_mem_r64(Reg::R9, 0, Reg::Rax);
    }

    fn emit_lvalue_addr(&mut self, target: &Expr) {
        match &target.kind {
            ExprKind::Ident(name) => {
                let offset = self
                    .lookup_var(name)
                    .unwrap_or_else(|| panic!("unknown variable `{name}` in assignment"));
                self.asm.lea(Reg::Rax, Reg::Rbp, offset);
            }
            ExprKind::Member { object, name, .. } => self.emit_field_addr(object, name),
            ExprKind::Index { object, index } => {
                self.emit_array_index_addr(object, index, target.span)
            }
            _ => panic!("invalid assignment target survived type checking"),
        }
    }

    fn emit_field_addr(&mut self, object: &Expr, name: &str) {
        let object_ty = self.expr_type(object);
        match object_ty {
            Type::Class(full_name) => {
                self.emit_expr(object);
                let type_index = self.type_index(&full_name);
                let offset = self
                    .field_offsets
                    .get(type_index)
                    .and_then(|offsets| offsets.get(name))
                    .copied()
                    .unwrap_or_else(|| panic!("unknown field `{name}` on `{full_name}`"));
                self.asm.add_imm32(Reg::Rax, offset);
            }
            Type::ClassMeta(full_name) => {
                self.asm
                    .mov_label_addr(Reg::Rax, &label_static_field(&full_name, name));
            }
            Type::Array(_) => {
                if name != "length" {
                    panic!("arrays have no field `{name}`");
                }
                self.emit_expr(object);
            }
            other => panic!("field receiver is not a class type: `{other:?}`"),
        }
    }

    // ----- expressions --------------------------------------------------

    fn emit_expr(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::IntLit { value, .. } => {
                let ty = self.expr_type(expr);
                self.emit_int_literal(*value, &ty);
            }
            ExprKind::FloatLit { value, .. } => {
                let ty = self.expr_type(expr);
                let bits = if ty == Type::Float {
                    (*value as f32).to_bits() as u64
                } else {
                    value.to_bits()
                };
                self.asm.mov_r64_imm64(Reg::Rax, bits);
            }
            ExprKind::BoolLit(value) => {
                self.asm.mov_r32_imm32(Reg::Rax, u32::from(*value));
            }
            ExprKind::StrLit(value) => {
                let label = self.intern_c_string(value);
                self.asm.mov_label_addr(Reg::Rax, &label);
            }
            ExprKind::Ident(name) => {
                if matches!(expr.ty.as_ref(), Some(Type::ClassMeta(_))) {
                    panic!("a class name was emitted as a value");
                }
                let offset = self
                    .lookup_var(name)
                    .unwrap_or_else(|| panic!("unknown variable `{name}`"));
                self.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, offset);
            }
            ExprKind::Cuin => {
                let offset = self
                    .ctx
                    .receiver_offset
                    .expect("`cuin` requires an instance method context");
                self.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, offset);
            }
            ExprKind::Super => panic!("`super` was emitted as a value"),
            ExprKind::Unary { op, expr: inner } => self.emit_unary(*op, inner, expr),
            ExprKind::Binary {
                op,
                lhs,
                rhs,
                op_span,
            } => self.emit_binary(*op, lhs, rhs, *op_span),
            ExprKind::Call {
                callee,
                args,
                type_args,
                resolved,
            } => self.emit_call(callee, args, type_args, resolved.as_ref()),
            ExprKind::ArrayNew { length, init, .. } => self.emit_array_new(expr, length, init),
            ExprKind::Index { object, index } => {
                self.emit_array_index_addr(object, index, expr.span);
                self.asm.mov_r64_mem(Reg::Rax, Reg::Rax, 0);
            }
            ExprKind::Member { object, name, .. } => {
                self.emit_field_addr(object, name);
                self.asm.mov_r64_mem(Reg::Rax, Reg::Rax, 0);
            }
        }
    }

    fn emit_int_literal(&mut self, value: i128, ty: &Type) {
        let word = match ty {
            Type::Byte => (value as i8) as i64 as u64,
            Type::Short => (value as i16) as i64 as u64,
            Type::Int | Type::UntypedInt => (value as i32) as i64 as u64,
            Type::Long => value as i64 as u64,
            Type::Float => (value as f64 as f32).to_bits() as u64,
            Type::Double => (value as f64).to_bits(),
            Type::Param(_) => value as i64 as u64,
            other => panic!("integer literal has unexpected type `{other:?}`"),
        };
        self.asm.mov_r64_imm64(Reg::Rax, word);
    }

    fn emit_unary(&mut self, op: UnaryOp, inner: &Expr, expr: &Expr) {
        self.emit_expr(inner);
        match op {
            UnaryOp::Not => {
                self.asm.test_rr(Reg::Rax, Reg::Rax);
                self.asm.setcc_al(Cond::E);
                self.asm.movzx_r32_r8(Reg::Rax, Reg::Rax);
            }
            UnaryOp::Neg => {
                let inner_ty = self.expr_type(inner);
                let result_ty = self.expr_type(expr);
                match inner_ty {
                    Type::Float => {
                        self.asm.mov_r64_imm64(Reg::Rcx, 0x8000_0000);
                        self.asm.xor_rr(Reg::Rax, Reg::Rcx);
                    }
                    Type::Double => {
                        self.asm.mov_r64_imm64(Reg::Rcx, 0x8000_0000_0000_0000);
                        self.asm.xor_rr(Reg::Rax, Reg::Rcx);
                    }
                    _ => {
                        self.asm.neg_r(Reg::Rax);
                        self.normalize_integer(&result_ty);
                    }
                }
            }
        }
    }

    fn emit_binary(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr, op_span: Span) {
        let lhs_ty = self.expr_type(lhs);
        let rhs_ty = self.expr_type(rhs);
        match op {
            BinOp::And | BinOp::Or => {
                let end_label = self.asm.fresh_label("logic_end");
                if op == BinOp::And {
                    let false_label = self.asm.fresh_label("and_false");
                    self.emit_expr(lhs);
                    self.asm.test_rr(Reg::Rax, Reg::Rax);
                    self.asm.jcc_label(Cond::E, &false_label);
                    self.emit_expr(rhs);
                    self.asm.jmp_label(&end_label);
                    self.asm.bind_code(&false_label);
                    self.asm.xor_rr(Reg::Rax, Reg::Rax);
                    self.asm.bind_code(&end_label);
                } else {
                    let true_label = self.asm.fresh_label("or_true");
                    self.emit_expr(lhs);
                    self.asm.test_rr(Reg::Rax, Reg::Rax);
                    self.asm.jcc_label(Cond::Ne, &true_label);
                    self.emit_expr(rhs);
                    self.asm.jmp_label(&end_label);
                    self.asm.bind_code(&true_label);
                    self.asm.mov_r32_imm32(Reg::Rax, 1);
                    self.asm.bind_code(&end_label);
                }
            }
            BinOp::Eq | BinOp::Ne => {
                if lhs_ty == Type::Str && rhs_ty == Type::Str {
                    self.emit_expr(lhs);
                    self.asm.push(Reg::Rax);
                    self.emit_expr(rhs);
                    self.asm.push(Reg::Rax);
                    self.asm.call_label(rt::STR_EQ);
                    self.asm.add_rsp_imm32(16);
                    if op == BinOp::Ne {
                        self.asm.mov_r32_imm32(Reg::Rcx, 1);
                        self.asm.xor_rr(Reg::Rax, Reg::Rcx);
                    }
                } else {
                    let common = if lhs_ty == Type::Bool && rhs_ty == Type::Bool {
                        Type::Bool
                    } else {
                        self.common_numeric_type(&lhs_ty, &rhs_ty)
                    };
                    self.emit_numeric_compare(op, lhs, rhs, &common);
                }
            }
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                let common = self.common_numeric_type(&lhs_ty, &rhs_ty);
                self.emit_numeric_compare(op, lhs, rhs, &common);
            }
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                let common = self.common_numeric_type(&lhs_ty, &rhs_ty);
                self.emit_expr(lhs);
                self.convert(&lhs_ty, &common);
                self.asm.push(Reg::Rax);
                self.emit_expr(rhs);
                self.convert(&rhs_ty, &common);
                self.asm.pop(Reg::Rcx);
                self.emit_binary_core(op, &common, op_span);
            }
        }
    }

    fn common_numeric_type(&self, lhs: &Type, rhs: &Type) -> Type {
        let lhs = if *lhs == Type::UntypedInt {
            Type::Int
        } else {
            lhs.clone()
        };
        let rhs = if *rhs == Type::UntypedInt {
            Type::Int
        } else {
            rhs.clone()
        };
        if lhs == Type::Bool || rhs == Type::Bool {
            return Type::Bool;
        }
        Type::promote_numeric(&lhs, &rhs)
    }

    fn emit_numeric_compare(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr, common: &Type) {
        let lhs_ty = self.expr_type(lhs);
        let rhs_ty = self.expr_type(rhs);
        self.emit_expr(lhs);
        self.convert(&lhs_ty, common);
        self.asm.push(Reg::Rax);
        self.emit_expr(rhs);
        self.convert(&rhs_ty, common);
        self.asm.pop(Reg::Rcx);

        if is_float_type(common) {
            if *common == Type::Float {
                self.asm.movd_xmm_r32(Xmm::Xmm0, Reg::Rcx);
                self.asm.movd_xmm_r32(Xmm::Xmm1, Reg::Rax);
                self.asm.ucomiss(Xmm::Xmm0, Xmm::Xmm1);
            } else {
                self.asm.movq_xmm_r64(Xmm::Xmm0, Reg::Rcx);
                self.asm.movq_xmm_r64(Xmm::Xmm1, Reg::Rax);
                self.asm.ucomisd(Xmm::Xmm0, Xmm::Xmm1);
            }
            self.emit_float_compare_result(op);
        } else {
            self.asm.cmp_rr(Reg::Rcx, Reg::Rax);
            let cond = match op {
                BinOp::Eq => Cond::E,
                BinOp::Ne => Cond::Ne,
                BinOp::Lt => Cond::L,
                BinOp::Le => Cond::Le,
                BinOp::Gt => Cond::G,
                BinOp::Ge => Cond::Ge,
                _ => unreachable!(),
            };
            self.asm.setcc_al(cond);
            self.asm.movzx_r32_r8(Reg::Rax, Reg::Rax);
        }
    }

    fn emit_float_compare_result(&mut self, op: BinOp) {
        match op {
            BinOp::Eq => {
                self.asm.setcc_al(Cond::E);
                self.asm.movzx_r32_r8(Reg::Rax, Reg::Rax);
                self.asm.setcc(Cond::Np, Reg::Rcx);
                self.asm.movzx_r32_r8(Reg::Rcx, Reg::Rcx);
                self.asm.and_rr(Reg::Rax, Reg::Rcx);
            }
            BinOp::Ne => {
                self.asm.setcc_al(Cond::Ne);
                self.asm.movzx_r32_r8(Reg::Rax, Reg::Rax);
                self.asm.setcc(Cond::P, Reg::Rcx);
                self.asm.movzx_r32_r8(Reg::Rcx, Reg::Rcx);
                self.asm.or_rr(Reg::Rax, Reg::Rcx);
            }
            BinOp::Lt => {
                self.asm.setcc_al(Cond::B);
                self.asm.movzx_r32_r8(Reg::Rax, Reg::Rax);
                self.asm.setcc(Cond::Np, Reg::Rcx);
                self.asm.movzx_r32_r8(Reg::Rcx, Reg::Rcx);
                self.asm.and_rr(Reg::Rax, Reg::Rcx);
            }
            BinOp::Le => {
                self.asm.setcc_al(Cond::Be);
                self.asm.movzx_r32_r8(Reg::Rax, Reg::Rax);
                self.asm.setcc(Cond::Np, Reg::Rcx);
                self.asm.movzx_r32_r8(Reg::Rcx, Reg::Rcx);
                self.asm.and_rr(Reg::Rax, Reg::Rcx);
            }
            BinOp::Gt => {
                self.asm.setcc_al(Cond::A);
                self.asm.movzx_r32_r8(Reg::Rax, Reg::Rax);
            }
            BinOp::Ge => {
                self.asm.setcc_al(Cond::Ae);
                self.asm.movzx_r32_r8(Reg::Rax, Reg::Rax);
            }
            _ => unreachable!(),
        }
    }

    /// Emit an arithmetic operation assuming lhs is in `rcx`, rhs in `rax`,
    /// and the result should be in `rax`.
    fn emit_binary_core(&mut self, op: BinOp, common: &Type, op_span: Span) {
        let common = self.resolve_type(common);
        if is_float_type(&common) {
            if common == Type::Float {
                self.asm.movd_xmm_r32(Xmm::Xmm0, Reg::Rcx);
                self.asm.movd_xmm_r32(Xmm::Xmm1, Reg::Rax);
                match op {
                    BinOp::Add => self.asm.addss(Xmm::Xmm0, Xmm::Xmm1),
                    BinOp::Sub => self.asm.subss(Xmm::Xmm0, Xmm::Xmm1),
                    BinOp::Mul => self.asm.mulss(Xmm::Xmm0, Xmm::Xmm1),
                    BinOp::Div => self.asm.divss(Xmm::Xmm0, Xmm::Xmm1),
                    _ => panic!("only arithmetic is valid on floating point values"),
                }
                self.asm.movd_r32_xmm(Reg::Rax, Xmm::Xmm0);
            } else {
                self.asm.movq_xmm_r64(Xmm::Xmm0, Reg::Rcx);
                self.asm.movq_xmm_r64(Xmm::Xmm1, Reg::Rax);
                match op {
                    BinOp::Add => self.asm.addsd(Xmm::Xmm0, Xmm::Xmm1),
                    BinOp::Sub => self.asm.subsd(Xmm::Xmm0, Xmm::Xmm1),
                    BinOp::Mul => self.asm.mulsd(Xmm::Xmm0, Xmm::Xmm1),
                    BinOp::Div => self.asm.divsd(Xmm::Xmm0, Xmm::Xmm1),
                    _ => panic!("only arithmetic is valid on floating point values"),
                }
                self.asm.movq_r64_xmm(Reg::Rax, Xmm::Xmm0);
            }
            return;
        }

        match op {
            BinOp::Add => self.asm.add_rr(Reg::Rax, Reg::Rcx),
            BinOp::Sub => {
                self.asm.sub_rr(Reg::Rcx, Reg::Rax);
                self.asm.mov_r64_r64(Reg::Rax, Reg::Rcx);
            }
            BinOp::Mul => self.asm.imul_rr(Reg::Rax, Reg::Rcx),
            BinOp::Div | BinOp::Mod => {
                let helper = match (&common, op) {
                    (Type::Int, BinOp::Div) => rt::DIV_I32,
                    (Type::Int, BinOp::Mod) => rt::MOD_I32,
                    (Type::Long, BinOp::Div) => rt::DIV_I64,
                    (Type::Long, BinOp::Mod) => rt::MOD_I64,
                    _ => panic!("division with unexpected type `{common:?}`"),
                };
                self.emit_checked_div(helper, op_span);
            }
            _ => unreachable!(),
        }
        self.normalize_integer(&common);
    }

    fn emit_checked_div(&mut self, helper: &str, op_span: Span) {
        let (line, column, file) = {
            let source = &self.program.sources[self.ctx.source_index];
            let (line, column) = source.line_col(op_span.start);
            (line, column, source.name.clone())
        };
        let file_label = self.intern_c_string(&file);
        self.asm.push(Reg::Rcx);
        self.asm.push(Reg::Rax);
        self.asm.mov_label_addr(Reg::Rax, &file_label);
        self.asm.push(Reg::Rax);
        self.asm.mov_r64_imm64(Reg::Rax, line as u64);
        self.asm.push(Reg::Rax);
        self.asm.mov_r64_imm64(Reg::Rax, column as u64);
        self.asm.push(Reg::Rax);
        self.asm.call_label(helper);
        self.asm.add_rsp_imm32(40);
    }

    fn push_source_location(&mut self, span: Span) {
        let (line, column, file) = {
            let source = &self.program.sources[self.ctx.source_index];
            let (line, column) = source.line_col(span.start);
            (line, column, source.name.clone())
        };
        let file_label = self.intern_c_string(&file);
        self.asm.mov_label_addr(Reg::Rax, &file_label);
        self.asm.push(Reg::Rax);
        self.asm.mov_r64_imm64(Reg::Rax, line as u64);
        self.asm.push(Reg::Rax);
        self.asm.mov_r64_imm64(Reg::Rax, column as u64);
        self.asm.push(Reg::Rax);
    }

    fn emit_array_new(&mut self, expr: &Expr, length: &Expr, init: &ArrayInit) {
        let Type::Array(element_ty) = self.expr_type(expr) else {
            panic!("array creation expression is not an array type");
        };
        let element_ty = *element_ty;
        let array_offset = self.alloc_local();

        match init {
            ArrayInit::List(elements) => {
                self.asm.mov_r64_imm64(Reg::Rax, elements.len() as u64);
                self.asm.push(Reg::Rax);
                self.push_source_location(expr.span);
                self.asm.call_label(rt::ARRAY_NEW);
                self.asm.add_rsp_imm32(32);
                self.asm.mov_mem_r64(Reg::Rbp, array_offset, Reg::Rax);

                for (index, element) in elements.iter().enumerate() {
                    self.emit_expr(element);
                    let from = self.expr_type(element);
                    self.convert(&from, &element_ty);
                    self.asm.mov_r64_mem(Reg::Rcx, Reg::Rbp, array_offset);
                    self.asm
                        .mov_mem_r64(Reg::Rcx, 8 + (index * 8) as i32, Reg::Rax);
                }
            }
            ArrayInit::Fill { param, body, .. } => {
                let length_ty = self.expr_type(length);
                self.emit_expr(length);
                self.convert(&length_ty, &Type::Long);
                let length_offset = self.alloc_local();
                let index_offset = self.alloc_local();
                self.asm.mov_mem_r64(Reg::Rbp, length_offset, Reg::Rax);

                self.asm.push(Reg::Rax);
                self.push_source_location(expr.span);
                self.asm.call_label(rt::ARRAY_NEW);
                self.asm.add_rsp_imm32(32);
                self.asm.mov_mem_r64(Reg::Rbp, array_offset, Reg::Rax);
                self.asm.xor_rr(Reg::Rax, Reg::Rax);
                self.asm.mov_mem_r64(Reg::Rbp, index_offset, Reg::Rax);

                let loop_label = self.asm.fresh_label("array_fill_loop");
                let increment_label = self.asm.fresh_label("array_fill_increment");
                let end_label = self.asm.fresh_label("array_fill_end");
                self.asm.bind_code(&loop_label);
                self.asm.mov_r64_mem(Reg::Rcx, Reg::Rbp, index_offset);
                self.asm.mov_r64_mem(Reg::Rdx, Reg::Rbp, length_offset);
                self.asm.cmp_rr(Reg::Rcx, Reg::Rdx);
                self.asm.jcc_label(Cond::Ge, &end_label);

                self.ctx.fill_returns.push(FillReturnContext {
                    array_offset,
                    index_offset,
                    element_ty: element_ty.clone(),
                    next_label: increment_label.clone(),
                });
                self.push_scope();
                self.declare_var(param, index_offset);
                self.emit_block(body);
                self.pop_scope();
                self.ctx.fill_returns.pop();

                self.asm.bind_code(&increment_label);
                self.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, index_offset);
                self.asm.add_imm32(Reg::Rax, 1);
                self.asm.mov_mem_r64(Reg::Rbp, index_offset, Reg::Rax);
                self.asm.jmp_label(&loop_label);
                self.asm.bind_code(&end_label);
            }
        }

        self.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, array_offset);
    }

    fn emit_array_index_addr(&mut self, array: &Expr, index: &Expr, span: Span) {
        self.emit_expr(array);
        self.asm.push(Reg::Rax);
        let index_ty = self.expr_type(index);
        self.emit_expr(index);
        self.convert(&index_ty, &Type::Long);
        self.asm.push(Reg::Rax);
        self.push_source_location(span);
        self.asm.call_label(rt::ARRAY_AT);
        self.asm.add_rsp_imm32(40);
    }

    fn emit_args(&mut self, args: &[Expr], param_types: &[Type]) {
        assert_eq!(
            args.len(),
            param_types.len(),
            "argument count must match parameter count"
        );
        for (arg, target) in args.iter().zip(param_types.iter()) {
            self.emit_expr(arg);
            let from = self.expr_type(arg);
            self.convert(&from, target);
            self.asm.push(Reg::Rax);
        }
    }

    // ----- calls --------------------------------------------------------

    fn emit_call(
        &mut self,
        callee: &Expr,
        args: &[Expr],
        type_args: &[Type],
        resolved: Option<&ResolvedCall>,
    ) {
        let ExprKind::Member { object, name, .. } = &callee.kind else {
            panic!("a non-method call survived type checking");
        };
        if matches!(object.kind, ExprKind::Super) {
            if name == "new" {
                self.emit_super_new(args);
            } else {
                self.emit_super_method_call(
                    resolved.expect("`super.method` call was not resolved"),
                    args,
                );
            }
            return;
        }

        let receiver_ty = self.expr_type(object);
        match receiver_ty.clone() {
            Type::ClassMeta(full_name) => {
                if name == "new" {
                    self.emit_constructor_call(&full_name, args);
                    return;
                }
                if !type_args.is_empty() {
                    self.emit_generic_call(object, &receiver_ty, name, args, type_args);
                    return;
                }
                let resolved = resolved.expect("static method call was not resolved");
                self.emit_args(args, &resolved.params);
                self.asm.call_label(&label_method(
                    &resolved.owner,
                    &resolved.name,
                    &resolved.params,
                ));
                self.asm.add_rsp_imm32((args.len() * 8) as u32);
            }
            Type::Class(_) => {
                if !type_args.is_empty() {
                    self.emit_generic_call(object, &receiver_ty, name, args, type_args);
                    return;
                }
                let resolved = resolved.expect("instance method call was not resolved");
                let slot = resolved
                    .slot
                    .expect("an instance method must have a vtable slot");
                self.emit_expr(object);
                self.asm.push(Reg::Rax);
                self.emit_args(args, &resolved.params);
                let nargs = args.len();
                self.asm.mov_r64_mem(Reg::Rcx, Reg::Rsp, (nargs * 8) as i32);
                self.asm.mov_r64_mem(Reg::Rcx, Reg::Rcx, 0);
                self.asm.mov_r64_mem(Reg::Rcx, Reg::Rcx, (slot * 8) as i32);
                self.asm.call_reg(Reg::Rcx);
                self.asm.add_rsp_imm32(((nargs + 1) * 8) as u32);
            }
            other => panic!("unsupported method receiver type `{other:?}`"),
        }
    }

    fn emit_constructor_call(&mut self, full_name: &str, args: &[Expr]) {
        let type_index = self.type_index(full_name);
        let info = self.info.types[type_index].clone();
        let constructor = info
            .constructor
            .as_ref()
            .expect("constructor information is missing")
            .clone();
        let param_types: Vec<Type> = constructor
            .method
            .params
            .iter()
            .map(|param| self.resolve_type(&param.ty))
            .collect();
        self.emit_args(args, &param_types);
        self.asm
            .call_label(&label_constructor_wrapper(&info.full_name));
        self.asm.add_rsp_imm32((args.len() * 8) as u32);
    }

    fn emit_generic_call(
        &mut self,
        object: &Expr,
        receiver_ty: &Type,
        name: &str,
        args: &[Expr],
        type_args: &[Type],
    ) {
        let template = self
            .generic_call_template(receiver_ty, name)
            .unwrap_or_else(|| panic!("unknown generic method `{name}`"));
        let concrete_type_args: Vec<Type> =
            type_args.iter().map(|ty| self.resolve_type(ty)).collect();
        if self.info.types[template.owner].kind == TypeKind::Interface {
            self.emit_interface_generic_call(
                object,
                template.owner,
                &template.name,
                args,
                &concrete_type_args,
            );
            return;
        }
        if template.scope == Scope::Static {
            self.emit_static_generic_call(&template, &concrete_type_args, args);
            return;
        }
        self.emit_expr(object);
        self.asm.push(Reg::Rax);
        self.emit_generic_instance_call(&template, &concrete_type_args, args);
    }

    fn emit_static_generic_call(
        &mut self,
        template: &MethodInfo,
        concrete_type_args: &[Type],
        args: &[Expr],
    ) {
        let bindings = self.bindings_for(template, concrete_type_args);
        let owner_full = self.info.types[template.owner].full_name.clone();
        let label = label_generic_method(&owner_full, &template.name, concrete_type_args);
        let param_types: Vec<Type> = template
            .params
            .iter()
            .map(|param| self.resolve_type(&param.ty.substitute(&bindings)))
            .collect();
        if template.is_native {
            let implementation = native::lookup(&owner_full, &template.name).unwrap_or_else(|| {
                panic!(
                    "native method `{}.{}` has no compiler implementation",
                    owner_full, template.name
                )
            });
            match implementation {
                NativeImpl::Println(_) => {
                    panic!("native generic `println` cannot be static");
                }
                NativeImpl::Runtime(runtime_label) => {
                    self.emit_args(args, &param_types);
                    self.asm.call_label(runtime_label);
                    self.asm.add_rsp_imm32((args.len() * 8) as u32);
                }
                NativeImpl::DataLabel(data_label) => {
                    assert!(
                        args.is_empty(),
                        "a data-label native method must take no arguments"
                    );
                    self.asm.mov_label_addr(Reg::Rax, data_label);
                }
            }
            return;
        }
        self.emit_args(args, &param_types);
        self.asm.call_label(&label);
        self.asm.add_rsp_imm32((args.len() * 8) as u32);
    }

    fn emit_generic_instance_call(
        &mut self,
        template: &MethodInfo,
        concrete_type_args: &[Type],
        args: &[Expr],
    ) {
        assert_eq!(
            template.scope,
            Scope::Instance,
            "generic instance call must target an instance method"
        );
        let bindings = self.bindings_for(template, concrete_type_args);
        let owner_full = self.info.types[template.owner].full_name.clone();
        let label = label_generic_method(&owner_full, &template.name, concrete_type_args);
        let param_types: Vec<Type> = template
            .params
            .iter()
            .map(|param| self.resolve_type(&param.ty.substitute(&bindings)))
            .collect();
        if template.is_native {
            let implementation = native::lookup(&owner_full, &template.name).unwrap_or_else(|| {
                panic!(
                    "native method `{}.{}` has no compiler implementation",
                    owner_full, template.name
                )
            });
            match implementation {
                NativeImpl::Println(fd) => {
                    assert_eq!(
                        args.len(),
                        1,
                        "native `println` must take exactly one argument"
                    );
                    assert_eq!(
                        concrete_type_args.len(),
                        1,
                        "native `println` must have one concrete type argument"
                    );
                    let arg_type = &concrete_type_args[0];
                    if arg_type.is_scalar() {
                        // The receiver slot is no longer needed; reuse it for
                        // the destination descriptor the runtime helper expects.
                        self.asm.mov_r32_imm32(Reg::Rax, fd);
                        self.asm.mov_mem_r64(Reg::Rsp, 0, Reg::Rax);
                        self.emit_args(args, &param_types);
                        let helper = println_label(arg_type);
                        self.asm.call_label(helper);
                    } else if matches!(arg_type, Type::Class(_)) {
                        self.emit_object_print(fd, &args[0]);
                    } else {
                        panic!("`println` cannot print values of type `{arg_type:?}`");
                    }
                    self.asm.add_rsp_imm32(((args.len() + 1) * 8) as u32);
                }
                NativeImpl::Runtime(runtime_label) => {
                    self.emit_args(args, &param_types);
                    self.asm.call_label(runtime_label);
                    self.asm.add_rsp_imm32(((args.len() + 1) * 8) as u32);
                }
                NativeImpl::DataLabel(_) => {
                    panic!("a data-label native method cannot be a generic instance method");
                }
            }
            return;
        }
        self.emit_args(args, &param_types);
        self.asm.call_label(&label);
        self.asm.add_rsp_imm32(((args.len() + 1) * 8) as u32);
    }

    fn emit_interface_generic_call(
        &mut self,
        object: &Expr,
        interface_index: usize,
        name: &str,
        args: &[Expr],
        concrete_type_args: &[Type],
    ) {
        self.emit_expr(object);
        self.asm.push(Reg::Rax);

        let mut branches = Vec::new();
        for class_index in 0..self.info.types.len() {
            let class_info = &self.info.types[class_index];
            if class_info.kind != TypeKind::Class
                || class_info.is_abstract
                || !class_info.interfaces.contains(&interface_index)
            {
                continue;
            }
            let Some(implementation) = class_info.generic_instance_methods.get(name).cloned()
            else {
                continue;
            };
            let branch = self.asm.fresh_label("iface_generic_branch");
            self.asm.mov_r64_mem(Reg::Rax, Reg::Rsp, 0);
            self.asm.mov_r64_mem(Reg::Rax, Reg::Rax, 0);
            self.asm
                .mov_label_addr(Reg::Rcx, &label_vtable(&class_info.full_name));
            self.asm.cmp_rr(Reg::Rax, Reg::Rcx);
            self.asm.jcc_label(Cond::E, &branch);
            branches.push((branch, implementation));
        }

        self.asm.call_label(rt::BAD_DISPATCH);
        let end = self.asm.fresh_label("iface_generic_end");
        for (branch, implementation) in branches {
            self.asm.bind_code(&branch);
            self.emit_generic_instance_call(&implementation, concrete_type_args, args);
            self.asm.jmp_label(&end);
        }
        self.asm.bind_code(&end);
    }

    fn emit_super_new(&mut self, args: &[Expr]) {
        let class_index = self
            .ctx
            .current_class
            .expect("`super.new` requires a class context");
        let parent_index = self.info.types[class_index]
            .parent
            .expect("`super.new` requires a parent class");
        let parent_info = self.info.types[parent_index].clone();
        let constructor = parent_info
            .constructor
            .as_ref()
            .expect("parent constructor information is missing")
            .clone();
        let init_offset = self
            .ctx
            .init_param
            .as_ref()
            .expect("`super.new` requires a constructor context")
            .1;
        self.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, init_offset);
        self.asm.push(Reg::Rax);
        let param_types: Vec<Type> = constructor
            .method
            .params
            .iter()
            .map(|param| self.resolve_type(&param.ty))
            .collect();
        self.emit_args(args, &param_types);
        self.asm
            .call_label(&label_constructor_body(&parent_info.full_name));
        self.asm.add_rsp_imm32(((args.len() + 1) * 8) as u32);
    }

    fn emit_super_method_call(&mut self, resolved: &ResolvedCall, args: &[Expr]) {
        let receiver_offset = self
            .ctx
            .receiver_offset
            .expect("`super.method` requires an instance method");
        self.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, receiver_offset);
        self.asm.push(Reg::Rax);
        self.emit_args(args, &resolved.params);
        self.asm.call_label(&label_method(
            &resolved.owner,
            &resolved.name,
            &resolved.params,
        ));
        self.asm.add_rsp_imm32(((args.len() + 1) * 8) as u32);
    }

    // ----- conversions and helpers -------------------------------------

    fn normalize_integer(&mut self, ty: &Type) {
        match ty {
            Type::Byte => self.asm.movsx_r64_r8(Reg::Rax, Reg::Rax),
            Type::Short => self.asm.movsx_r64_r16(Reg::Rax, Reg::Rax),
            Type::Int | Type::UntypedInt => self.asm.movsxd(Reg::Rax, Reg::Rax),
            _ => {}
        }
    }

    fn convert(&mut self, from: &Type, to: &Type) {
        let from = self.resolve_type(from);
        let to = self.resolve_type(to);
        if to == Type::Void {
            return;
        }
        if from == to {
            self.normalize_integer(&to);
            return;
        }

        match (&from, &to) {
            (
                Type::Byte | Type::Short | Type::Int | Type::Long | Type::UntypedInt,
                Type::Byte | Type::Short | Type::Int,
            ) => {
                self.normalize_integer(&to);
            }
            (Type::Byte | Type::Short | Type::Int | Type::Long | Type::UntypedInt, Type::Long) => {
                self.normalize_integer(&from);
            }
            (Type::Byte | Type::Short | Type::Int | Type::Long | Type::UntypedInt, Type::Float) => {
                self.normalize_integer(&from);
                self.asm.cvtsi2ss(Xmm::Xmm0, Reg::Rax);
                self.asm.movd_r32_xmm(Reg::Rax, Xmm::Xmm0);
            }
            (
                Type::Byte | Type::Short | Type::Int | Type::Long | Type::UntypedInt,
                Type::Double,
            ) => {
                self.normalize_integer(&from);
                self.asm.cvtsi2sd(Xmm::Xmm0, Reg::Rax);
                self.asm.movq_r64_xmm(Reg::Rax, Xmm::Xmm0);
            }
            (Type::Float, Type::Double) => {
                self.asm.movd_xmm_r32(Xmm::Xmm0, Reg::Rax);
                self.asm.cvtss2sd(Xmm::Xmm0, Xmm::Xmm0);
                self.asm.movq_r64_xmm(Reg::Rax, Xmm::Xmm0);
            }
            (Type::Double, Type::Float) => {
                self.asm.movq_xmm_r64(Xmm::Xmm0, Reg::Rax);
                self.asm.cvtsd2ss(Xmm::Xmm0, Xmm::Xmm0);
                self.asm.movd_r32_xmm(Reg::Rax, Xmm::Xmm0);
            }
            (Type::Float, Type::Byte | Type::Short | Type::Int | Type::Long) => {
                self.asm.movd_xmm_r32(Xmm::Xmm0, Reg::Rax);
                self.asm.cvttss2si(Reg::Rax, Xmm::Xmm0);
                self.normalize_integer(&to);
            }
            (Type::Double, Type::Byte | Type::Short | Type::Int | Type::Long) => {
                self.asm.movq_xmm_r64(Xmm::Xmm0, Reg::Rax);
                self.asm.cvttsd2si(Reg::Rax, Xmm::Xmm0);
                self.normalize_integer(&to);
            }
            _ => {
                // Reference types, bool, str, and unresolved generic parameters
                // are all represented as 64-bit words and need no conversion.
            }
        }
    }
}

fn arg_off(n: usize, index: usize) -> i32 {
    16 + 8 * (n - 1 - index) as i32
}

fn is_float_type(ty: &Type) -> bool {
    matches!(ty, Type::Float | Type::Double)
}

fn println_label(ty: &Type) -> &'static str {
    match ty {
        Type::Byte | Type::Short | Type::Int | Type::Long => rt::PRINTLN_INT,
        Type::Float => rt::PRINTLN_F32,
        Type::Double => rt::PRINTLN_F64,
        Type::Bool => rt::PRINTLN_BOOL,
        Type::Str => rt::PRINTLN_STR,
        other => panic!("`println` cannot print values of type `{other:?}`"),
    }
}

// ----- label encoding ---------------------------------------------------

fn encode_class_name(full_name: &str) -> String {
    let mut encoded = String::new();
    for part in full_name.split('.') {
        let _ = write!(encoded, "{}_", part.chars().count());
        for ch in part.chars() {
            let _ = write!(encoded, "{:x}_", ch as u32);
        }
    }
    encoded
}

fn encode_type_for_fn(ty: &Type) -> String {
    match ty {
        Type::Byte => "B".to_string(),
        Type::Short => "S".to_string(),
        Type::Int => "I".to_string(),
        Type::Long => "L".to_string(),
        Type::Float => "F".to_string(),
        Type::Double => "D".to_string(),
        Type::Bool => "Z".to_string(),
        Type::Str => "T".to_string(),
        Type::Void => "V".to_string(),
        Type::Param(name) => format!("P{}_{}_", name.len(), name),
        Type::Class(full_name) => format!("C{}", encode_class_name(full_name)),
        Type::Array(element) => format!("A{}", encode_type_for_fn(element)),
        Type::ClassMeta(full_name) => format!("M{}", encode_class_name(full_name)),
        Type::UntypedInt => "U".to_string(),
    }
}

fn label_method(full_name: &str, method_name: &str, param_types: &[Type]) -> String {
    let mut label = format!("KetlaM_{}{}", encode_class_name(full_name), method_name);
    for ty in param_types {
        label.push_str("__");
        label.push_str(&encode_type_for_fn(ty));
    }
    label
}

fn label_generic_method(full_name: &str, method_name: &str, type_args: &[Type]) -> String {
    let mut label = format!("KetlaG_{}{}", encode_class_name(full_name), method_name);
    for ty in type_args {
        label.push_str("__");
        label.push_str(&encode_type_for_fn(ty));
    }
    label
}

fn label_constructor_body(full_name: &str) -> String {
    format!("KetlaM_{}new", encode_class_name(full_name))
}

fn label_constructor_wrapper(full_name: &str) -> String {
    format!("KetlaN_{}", encode_class_name(full_name))
}

fn label_vtable(full_name: &str) -> String {
    format!("KetlaV_{}", encode_class_name(full_name))
}

fn label_class_info(full_name: &str) -> String {
    format!("KetlaC_{}", encode_class_name(full_name))
}

fn label_static_field(full_name: &str, field_name: &str) -> String {
    format!("KetlaF_{}{}", encode_class_name(full_name), field_name)
}
