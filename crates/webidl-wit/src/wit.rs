#[derive(Clone, Debug, PartialEq)]
pub struct Type {
    pub kind: TypeKind,
    pub has_resource: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TypeKind {
    Bool,
    S8,
    U8,
    S16,
    U16,
    S32,
    U32,
    S64,
    U64,
    F32,
    F64,
    String,
    List(Box<Type>),
    Option(Box<Type>),
    Result(Option<Box<Type>>, Option<Box<Type>>),
    Map(Box<Type>, Box<Type>),
    /// Used both for named types (records, variants, unions, etc.) and owned resources.
    Defined(String),
    Borrow(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FuncAnnotations {
    pub constructor: bool,
    pub method: bool,
    pub static_: bool,
    pub get: bool,
    pub set: bool,
}

impl FuncAnnotations {
    pub fn constructor() -> FuncAnnotations {
        FuncAnnotations {
            constructor: true,
            ..Default::default()
        }
    }

    pub fn method(static_: bool) -> FuncAnnotations {
        FuncAnnotations {
            method: !static_,
            static_,
            ..Default::default()
        }
    }

    pub fn getter(static_: bool) -> FuncAnnotations {
        FuncAnnotations {
            get: true,
            static_,
            ..Default::default()
        }
    }

    pub fn setter(static_: bool) -> FuncAnnotations {
        FuncAnnotations {
            set: true,
            static_,
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Func {
    pub name: String,
    pub external_id: Option<String>,
    pub annotations: FuncAnnotations,
    pub params: Vec<(String, Type)>,
    pub result: Option<Type>,
    pub docs: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TypeDef {
    Resource(Resource),
    Record {
        name: String,
        fields: Vec<(String, Type)>,
        docs: Vec<String>,
    },
    Enum {
        name: String,
        cases: Vec<String>,
        docs: Vec<String>,
    },
    Alias {
        name: String,
        ty: Type,
        docs: Vec<String>,
    },
    Union {
        name: String,
        cases: Vec<UnionCase>,
        docs: String,
    },
}

impl TypeDef {
    pub fn name(&self) -> &String {
        match self {
            TypeDef::Resource(resource) => &resource.name,
            TypeDef::Record { name, .. }
            | TypeDef::Enum { name, .. }
            | TypeDef::Alias { name, .. }
            | TypeDef::Union { name, .. } => name,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct UnionCase {
    pub name: String,
    pub ty: Type,
    pub docs: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Resource {
    pub name: String,
    pub external_id: Option<String>,
    pub parent: Option<String>,
    pub members: Vec<Func>,
    pub docs: Vec<String>,
}

/// ```wit
/// use types.{errno as my-errno, size}
/// ```
#[derive(Clone, Debug, Default)]
pub struct Use {
    pub interface: String,
    pub names: Vec<(String, Option<String>)>,
}

impl Use {
    pub fn sort(&mut self) {
        self.names
            .sort_by_cached_key(|(n, _)| n.to_ascii_lowercase());
    }
}

/// ```wit
/// // Some doc comment
/// interface types {
///     use wasi:clocks/wall-clock.{datetime};
///
///     record stat {
///       ino: u64,
///       size: u64,
///       // ...
///     }
///
///     stat-file: func(path: string) -> result<stat>;
/// }
/// ```
#[derive(Clone, Debug, Default)]
pub struct Interface {
    pub name: String,
    pub docs: Vec<String>,
    pub uses: Vec<Use>,
    pub types: Vec<TypeDef>,
    pub funcs: Vec<Func>,
}

impl Interface {
    pub fn sort(&mut self) {
        for u in &mut self.uses {
            u.sort();
        }
        self.uses
            .sort_by_cached_key(|u| u.interface.to_ascii_lowercase());
        self.types
            .sort_by_cached_key(|t| t.name().to_ascii_lowercase());
        self.funcs
            .sort_by_cached_key(|f| f.name.to_ascii_lowercase());
    }
}

#[derive(Clone, Debug)]
pub enum WorldItem {
    /// e.g. `import global;`.
    Named {
        name: String,
        external_id: Option<String>,
    },
    /// e.g. `export resource { ... }`. This is not actually supported yet in
    /// WIT, but will be soon enough, if I have my way!!
    TypeDef(TypeDef),
}

impl WorldItem {
    pub fn named(name: impl Into<String>) -> Self {
        Self::Named {
            name: name.into(),
            external_id: None,
        }
    }

    pub fn name(&self) -> &String {
        match self {
            WorldItem::Named { name, .. } => name,
            WorldItem::TypeDef(type_def) => type_def.name(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct World {
    pub name: String,
    pub uses: Vec<Use>,
    pub imports: Vec<WorldItem>,
    pub exports: Vec<WorldItem>,
}

impl World {
    pub fn sort(&mut self) {
        for u in &mut self.uses {
            u.sort();
        }
        self.imports
            .sort_by_cached_key(|i| i.name().to_ascii_lowercase());
        self.exports
            .sort_by_cached_key(|e| e.name().to_ascii_lowercase());
    }
}

#[derive(Clone, Debug)]
pub struct Package {
    pub name: String,
    pub interfaces: Vec<Interface>,
    pub worlds: Vec<World>,
}

impl Package {
    pub fn sort(&mut self) {
        for interface in &mut self.interfaces {
            interface.sort();
        }
        for world in &mut self.worlds {
            world.sort();
        }

        // We don't sort the interfaces / worlds relative to each other because
        // we want to be able to control that in the generator, if only for
        // aesthetic purposes.
    }
}
