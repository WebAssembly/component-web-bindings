use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Type<'src> {
    Any,
    Undefined,
    Boolean,
    Byte,
    Octet,
    Short,
    UnsignedShort,
    Long,
    UnsignedLong,
    LongLong,
    UnsignedLongLong,
    Float,
    Double,
    BigInt,
    DOMString,
    USVString,
    ByteString,
    Object,
    Symbol,
    /// An interface, dictionary, enum, typedef or callback, or a buffer type
    /// like `ArrayBuffer` and `Uint8Array`.
    Named(&'src str),
    Sequence(Box<Type<'src>>),
    FrozenArray(Box<Type<'src>>),
    ObservableArray(Box<Type<'src>>),
    AsyncSequence(Box<Type<'src>>),
    Record(Box<Type<'src>>, Box<Type<'src>>),
    Promise(Box<Type<'src>>),
    Union(Vec<Type<'src>>),
    Nullable(Box<Type<'src>>),
}

#[derive(Clone, Debug)]
pub struct ExtAttr<'src> {
    pub name: &'src str,
    pub value: ExtAttrValue<'src>,
}

#[derive(Clone, Debug)]
pub enum ExtAttrValue<'src> {
    /// No value, as distinct from "attribute not present"
    None,
    /// e.g. `[Exposed=*]`
    Wildcard,
    /// e.g. `[PutForwards=value]`
    Value(&'src str),
    /// e.g. `[Global=(Window,Worker)]`
    List(Vec<&'src str>),
}

#[derive(Clone, Debug, Default)]
pub struct ExtAttrs<'src>(pub Vec<ExtAttr<'src>>);

impl<'src> ExtAttrs<'src> {
    pub fn get(&self, name: &str) -> Option<&ExtAttrValue<'src>> {
        self.0.iter().find(|a| a.name == name).map(|a| &a.value)
    }

    pub fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    /// The value of `[name=x]` or `[name=(x, y)]` as a list.
    pub fn list(&self, name: &str) -> Option<Vec<&'src str>> {
        match self.get(name)? {
            ExtAttrValue::Value(v) => Some(vec![v]),
            ExtAttrValue::List(l) => Some(l.clone()),
            _ => None,
        }
    }

    /// Gets an [Exposure] from the `[Exposed]` extended attribute, if any.
    pub fn exposure(&self) -> Exposure<'src> {
        match self.get("Exposed") {
            Some(ExtAttrValue::Wildcard) => Exposure::All,
            Some(_) => Exposure::Globals(self.list("Exposed").unwrap()),
            None => Exposure::None,
        }
    }
}

/// Records the value of the [Exposed] extended attribute on a per-interface or
/// per-member basis. (Members that came from partial interfaces etc. can have
/// a different [Exposed] from their interface, which means it can't really be
/// tracked by the extended attributes alone.)
#[derive(Clone, Debug, PartialEq)]
pub enum Exposure<'src> {
    All,
    Globals(Vec<&'src str>),
    None,
}

impl<'src> Exposure<'src> {
    pub fn exposed(&self, global_names: &[&str]) -> bool {
        match self {
            Self::All => true,
            Self::Globals(names) => names.iter().any(|n| global_names.contains(n)),
            Self::None => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Default {
    Null,
    Other, // We don't need the actual default value...yet? (Maybe later for docs.)
}

#[derive(Clone, Debug)]
pub struct Argument<'src> {
    pub name: &'src str,
    pub ty: Type<'src>,
    pub optional: bool,
    pub variadic: bool,
    pub default: Option<Default>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Special {
    Getter,
    Setter,
    Deleter,
    LegacyCaller,
}

#[derive(Clone, Debug)]
pub enum MemberKind<'src> {
    Const {
        name: &'src str,
        ty: Type<'src>,
        value: &'src str,
    },
    Attribute {
        name: &'src str,
        ty: Type<'src>,
        readonly: bool,
        is_static: bool,
        stringifier: bool,
    },
    Operation {
        name: Option<&'src str>,
        args: Vec<Argument<'src>>,
        ret: Type<'src>,
        is_static: bool,
        special: Option<Special>,
        stringifier: bool,
    },
    Constructor {
        args: Vec<Argument<'src>>,
    },
    Stringifier,
    Iterable {
        key: Option<Type<'src>>,
        value: Type<'src>,
        is_async: bool,
    },
    Maplike {
        key: Type<'src>,
        value: Type<'src>,
        readonly: bool,
    },
    Setlike {
        value: Type<'src>,
        readonly: bool,
    },
}

#[derive(Clone, Debug)]
pub struct Member<'src> {
    pub kind: MemberKind<'src>,
    pub ext: ExtAttrs<'src>,
    /// The member's own exposure, which can be narrower than that of its
    /// interface.
    pub exposure: Exposure<'src>,
}

impl<'src> Member<'src> {
    pub fn name(&self) -> Option<&'src str> {
        match &self.kind {
            MemberKind::Const { name, .. } => Some(name),
            MemberKind::Attribute { name, .. } => Some(name),
            MemberKind::Operation { name, .. } => *name,
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Interface<'src> {
    pub name: &'src str,
    pub parent: Option<&'src str>,
    pub ext: ExtAttrs<'src>,
    pub members: Vec<Member<'src>>,
}

impl<'src> Interface<'src> {
    pub fn exposed(&self, global_names: &[&str]) -> bool {
        self.ext.exposure().exposed(&global_names)
    }
}

#[derive(Clone, Debug)]
pub struct Namespace<'src> {
    pub name: &'src str,
    pub ext: ExtAttrs<'src>,
    pub members: Vec<Member<'src>>,
}

#[derive(Clone, Debug)]
pub struct DictionaryMember<'src> {
    pub name: &'src str,
    pub ty: Type<'src>,
    pub required: bool,
    pub default: Option<Default>,
}

#[derive(Clone, Debug)]
pub struct Dictionary<'src> {
    pub name: &'src str,
    pub parent: Option<&'src str>,
    pub members: Vec<DictionaryMember<'src>>,
}

#[derive(Clone, Debug)]
pub struct Enum<'src> {
    pub name: &'src str,
    pub values: Vec<&'src str>,
}

#[derive(Clone, Debug)]
pub struct Callback<'src> {
    pub name: &'src str,
    pub ret: Type<'src>,
    pub args: Vec<Argument<'src>>,
    pub constructor: bool,
}

#[derive(Debug, Default)]
pub struct Defs<'src> {
    pub interfaces: BTreeMap<&'src str, Interface<'src>>,
    pub namespaces: BTreeMap<&'src str, Namespace<'src>>,
    pub dictionaries: BTreeMap<&'src str, Dictionary<'src>>,
    pub enums: BTreeMap<&'src str, Enum<'src>>,
    pub typedefs: BTreeMap<&'src str, Type<'src>>,
    pub callbacks: BTreeMap<&'src str, Callback<'src>>,
    pub callback_interfaces: BTreeMap<&'src str, Interface<'src>>,
}
