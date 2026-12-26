use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntSuffix {
    Byte,
    Short,
    Int,
    Long,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatSuffix {
    Float,
    Double,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Type {
    Byte,
    Short,
    Int,
    Long,
    Float,
    Double,
    Bool,
    Str,
    Void,
    Param(String),
    Class(String),
    Array(Box<Type>),
    ClassMeta(String),
    UntypedInt,
}

impl Type {
    pub fn substitute(&self, bindings: &HashMap<String, Type>) -> Type {
        match self {
            Type::Param(name) => bindings.get(name).cloned().unwrap_or_else(|| self.clone()),
            Type::Array(element) => Type::Array(Box::new(element.substitute(bindings))),
            other => other.clone(),
        }
    }

    pub fn is_integer(&self) -> bool {
        matches!(self, Type::Byte | Type::Short | Type::Int | Type::Long)
    }

    pub fn is_float(&self) -> bool {
        matches!(self, Type::Float | Type::Double)
    }

    pub fn is_numeric(&self) -> bool {
        self.is_integer() || self.is_float()
    }

    pub fn is_scalar(&self) -> bool {
        self.is_numeric() || matches!(self, Type::Bool | Type::Str)
    }

    pub fn name(&self) -> String {
        match self {
            Type::Byte => "byte".to_string(),
            Type::Short => "short".to_string(),
            Type::Int => "int".to_string(),
            Type::Long => "long".to_string(),
            Type::Float => "float".to_string(),
            Type::Double => "double".to_string(),
            Type::Bool => "bool".to_string(),
            Type::Str => "str".to_string(),
            Type::Void => "void".to_string(),
            Type::Param(name) => name.clone(),
            Type::Class(name) => name.clone(),
            Type::Array(element) => format!("[{}]", element.name()),
            Type::ClassMeta(name) => format!("class {name}"),
            Type::UntypedInt => "integer literal".to_string(),
        }
    }

    /// Whether a value of `self` may be used where `target` is expected
    /// without an explicit conversion.
    pub fn widens_to(&self, target: &Type) -> bool {
        if self == target {
            return true;
        }
        matches!(
            (self, target),
            (
                Type::Byte,
                Type::Short | Type::Int | Type::Long | Type::Float | Type::Double
            ) | (
                Type::Short,
                Type::Int | Type::Long | Type::Float | Type::Double
            ) | (Type::Int, Type::Long | Type::Float | Type::Double)
                | (Type::Long, Type::Float | Type::Double)
                | (Type::Float, Type::Double)
        )
    }

    /// Java-style binary numeric promotion. Both operands must be numeric.
    pub fn promote_numeric(left: &Type, right: &Type) -> Type {
        if matches!(left, Type::Double) || matches!(right, Type::Double) {
            Type::Double
        } else if matches!(left, Type::Float) || matches!(right, Type::Float) {
            Type::Float
        } else if matches!(left, Type::Long) || matches!(right, Type::Long) {
            Type::Long
        } else {
            Type::Int
        }
    }
}

pub fn type_from_int_suffix(suffix: IntSuffix) -> Type {
    match suffix {
        IntSuffix::Byte => Type::Byte,
        IntSuffix::Short => Type::Short,
        IntSuffix::Int => Type::Int,
        IntSuffix::Long => Type::Long,
    }
}

pub fn type_from_float_suffix(suffix: FloatSuffix) -> Type {
    match suffix {
        FloatSuffix::Float => Type::Float,
        FloatSuffix::Double => Type::Double,
    }
}
