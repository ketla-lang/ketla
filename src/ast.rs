use crate::source::Span;
use crate::types::{FloatSuffix, IntSuffix, Type};

#[derive(Clone, Debug)]
pub struct MainFile {
    pub imports: Vec<Import>,
    pub main: Block,
    pub main_span: Span,
}

#[derive(Clone, Debug)]
pub struct Import {
    pub segments: Vec<String>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct TypeFile {
    pub imports: Vec<Import>,
    pub decl: TypeDecl,
}

#[derive(Clone, Debug)]
pub enum TypeDecl {
    Class(ClassDecl),
    Interface(InterfaceDecl),
}

#[derive(Clone, Debug)]
pub struct ClassDecl {
    pub is_abstract: bool,
    pub generic_params: Vec<String>,
    pub parent: Option<TypeName>,
    pub interfaces: Vec<TypeName>,
    pub members: Vec<Member>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct InterfaceDecl {
    pub generic_params: Vec<String>,
    pub methods: Vec<MethodDecl>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum Member {
    Field(FieldDecl),
    Method(MethodDecl),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Public,
    Protected,
    Private,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Instance,
    Static,
}

#[derive(Clone, Debug)]
pub struct FieldDecl {
    pub visibility: Visibility,
    pub scope: Scope,
    pub ty: TypeName,
    pub name: String,
    pub name_span: Span,
    pub resolved_ty: Option<Type>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct MethodDecl {
    pub visibility: Visibility,
    pub scope: Scope,
    pub generic_params: Vec<String>,
    pub is_constructor: bool,
    pub is_native: bool,
    pub name: String,
    pub name_span: Span,
    pub return_ty: TypeName,
    pub resolved_return_ty: Option<Type>,
    pub params: Vec<Param>,
    pub init_params: Vec<Param>,
    pub body: Option<Block>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub ty: TypeName,
    pub name: String,
    pub name_span: Span,
    pub resolved_ty: Option<Type>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum StmtKind {
    Var(VarDecl),
    Assign {
        target: Expr,
        op: AssignOp,
        value: Expr,
    },
    Expr(Expr),
    Return(Option<Expr>),
    If {
        cond: Expr,
        then_block: Block,
        else_block: Option<Block>,
    },
    While {
        cond: Expr,
        body: Block,
    },
    For {
        cond: Expr,
        step: Box<Stmt>,
        body: Block,
    },
    Block(Block),
}

#[derive(Clone, Debug)]
pub struct VarDecl {
    pub name: String,
    pub name_span: Span,
    pub ty: Option<TypeName>,
    pub init: Expr,
    pub resolved_ty: Option<Type>,
}

#[derive(Clone, Debug)]
pub struct TypeName {
    pub kind: TypeNameKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum TypeNameKind {
    Primitive(PrimTy),
    Named(String),
    Generic { name: String, args: Vec<TypeName> },
    Array(Box<TypeName>),
    Me,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrimTy {
    Byte,
    Short,
    Int,
    Long,
    Float,
    Double,
    Bool,
    Str,
    Void,
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
    pub ty: Option<Type>,
}

#[derive(Clone, Debug)]
pub enum ExprKind {
    IntLit {
        value: i128,
        suffix: Option<IntSuffix>,
    },
    FloatLit {
        value: f64,
        suffix: FloatSuffix,
    },
    BoolLit(bool),
    StrLit(String),
    Ident(String),
    Cuin,
    Super,
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
        op_span: Span,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
        type_args: Vec<Type>,
        resolved: Option<ResolvedCall>,
    },
    Member {
        object: Box<Expr>,
        name: String,
        name_span: Span,
    },
    ArrayNew {
        element: TypeName,
        length: Box<Expr>,
        init: ArrayInit,
    },
    Index {
        object: Box<Expr>,
        index: Box<Expr>,
    },
}

#[derive(Clone, Debug)]
pub enum ArrayInit {
    List(Vec<Expr>),
    Fill {
        param: String,
        param_span: Span,
        body: Block,
    },
}

#[derive(Clone, Debug)]
pub struct ResolvedCall {
    pub owner: String,
    pub name: String,
    pub params: Vec<Type>,
    pub scope: Scope,
    pub slot: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssignOp {
    Assign,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
}
