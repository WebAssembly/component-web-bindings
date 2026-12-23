use std::collections::BTreeMap;

use weedle::argument::Argument as WArgument;
use weedle::attribute::{ExtendedAttributeList, ExtendedAttributeValue};
use weedle::interface::{
    AsyncIterableInterfaceMember, InterfaceMember, IterableInterfaceMember, Special as WSpecial,
    StringifierOrInheritOrStatic, StringifierOrStatic,
};
use weedle::literal::{BooleanLit, ConstValue, DefaultValue, FloatLit, IntegerLit};
use weedle::mixin::MixinMember;
use weedle::namespace::NamespaceMember;
use weedle::types::{
    AttributedType, ConstType, FloatingPointType, IntegerType, MayBeNull, NonAnyType,
    RecordKeyType, ReturnType, SingleType, Type as WType, UnionMemberType, UnionType,
};
use weedle::{Definition, term};

use crate::diagnostics::DiagnosticsBuilder;
use crate::ir::*;

pub struct Source {
    pub name: String,
    pub text: String,
}

/// Parses WebIDL source and converts it to our IR. This gives us a simplified
/// structure that avoids a lot of WebIDL weirdness, e.g. partial interfaces,
/// and should make it easier in the future to switch to a new WebIDL parser if
/// necessary.
pub fn parse<'src>(sources: &'src [Source], diagnostics: &mut DiagnosticsBuilder) -> Defs<'src> {
    let mut b = Builder::default();
    for source in sources {
        match weedle::parse(&source.text) {
            Ok(defs) => {
                for def in &defs {
                    b.definition(def, diagnostics);
                }
            }
            Err(weedle::Err::Error(e) | weedle::Err::Failure(e)) => {
                // Can someone please explain to me why `e.input` is a &str yet
                // is still the "position" of the error?
                let offset = source.text.len() - e.input.len();
                let line = source.text[..offset].lines().count();
                diagnostics.error(
                    "parse",
                    format!("{}::{line}", source.name),
                    "failed to parse definition",
                )
            }
            Err(weedle::Err::Incomplete(_)) => {
                diagnostics.error("parse", &source.name, "unexpected end of input")
            }
        }
    }
    b.finish(diagnostics)
}

#[derive(Default)]
struct Builder<'src> {
    defs: Defs<'src>,
    partial_interfaces: Vec<(&'src str, Vec<Member<'src>>)>,
    partial_namespaces: Vec<(&'src str, Vec<Member<'src>>)>,
    partial_dictionaries: Vec<(&'src str, Vec<DictionaryMember<'src>>)>,
    mixins: BTreeMap<&'src str, Vec<Member<'src>>>,
    partial_mixins: Vec<(&'src str, Vec<Member<'src>>)>,
    includes: Vec<(&'src str, &'src str)>,
}

impl<'src> Builder<'src> {
    fn definition(&mut self, def: &Definition<'src>, diagnostics: &mut DiagnosticsBuilder) {
        match def {
            Definition::Callback(d) => {
                if d.constructor.is_some() {
                    // Gecko-only, e.g. `callback constructor Foo = ...`.
                    diagnostics.error(
                        "nonstandard",
                        d.identifier.0,
                        "callback constructors are not standard WebIDL",
                    );
                    return;
                }
                insert(
                    &mut self.defs.callbacks,
                    d.identifier.0,
                    Callback {
                        name: &d.identifier.0,
                        ret: return_type(&d.return_type),
                        args: arguments(&d.arguments.body.list),
                    },
                    diagnostics,
                );
            }
            Definition::CallbackInterface(d) => {
                insert(
                    &mut self.defs.callback_interfaces,
                    d.identifier.0,
                    Interface {
                        name: d.identifier.0,
                        parent: d.inheritance.map(|i| i.identifier.0),
                        ext: ext_attrs(&d.attributes),
                        members: interface_members(
                            d.identifier.0,
                            &d.members.body,
                            Exposure::None,
                            diagnostics,
                        ),
                    },
                    diagnostics,
                );
            }
            Definition::Interface(d) => {
                insert(
                    &mut self.defs.interfaces,
                    d.identifier.0,
                    Interface {
                        name: d.identifier.0,
                        parent: d.inheritance.map(|i| i.identifier.0),
                        ext: ext_attrs(&d.attributes),
                        members: interface_members(
                            d.identifier.0,
                            &d.members.body,
                            Exposure::None,
                            diagnostics,
                        ),
                    },
                    diagnostics,
                );
            }
            Definition::PartialInterface(d) => {
                let exposure = ext_attrs(&d.attributes).exposure();
                let members =
                    interface_members(d.identifier.0, &d.members.body, exposure, diagnostics);
                self.partial_interfaces.push((d.identifier.0, members));
            }
            Definition::InterfaceMixin(d) => {
                let exposure = ext_attrs(&d.attributes).exposure();
                insert(
                    &mut self.mixins,
                    d.identifier.0,
                    mixin_members(&d.members.body, exposure),
                    diagnostics,
                );
            }
            Definition::PartialInterfaceMixin(d) => {
                let exposure = ext_attrs(&d.attributes).exposure();
                self.partial_mixins
                    .push((d.identifier.0, mixin_members(&d.members.body, exposure)));
            }
            Definition::Namespace(d) => {
                insert(
                    &mut self.defs.namespaces,
                    d.identifier.0,
                    Namespace {
                        name: d.identifier.0,
                        ext: ext_attrs(&d.attributes),
                        members: namespace_members(&d.members.body, Exposure::None),
                    },
                    diagnostics,
                );
            }
            Definition::PartialNamespace(d) => {
                let exposure = ext_attrs(&d.attributes).exposure();
                self.partial_namespaces
                    .push((d.identifier.0, namespace_members(&d.members.body, exposure)));
            }
            Definition::Dictionary(d) => {
                insert(
                    &mut self.defs.dictionaries,
                    d.identifier.0,
                    Dictionary {
                        name: d.identifier.0,
                        parent: d.inheritance.map(|i| i.identifier.0),
                        members: dictionary_members(&d.members.body),
                    },
                    diagnostics,
                );
            }
            Definition::PartialDictionary(d) => {
                self.partial_dictionaries
                    .push((d.identifier.0, dictionary_members(&d.members.body)));
            }
            Definition::Enum(d) => {
                insert(
                    &mut self.defs.enums,
                    d.identifier.0,
                    Enum {
                        name: d.identifier.0,
                        values: d.values.body.list.iter().map(|v| v.value.0).collect(),
                    },
                    diagnostics,
                );
            }
            Definition::Typedef(d) => {
                insert(
                    &mut self.defs.typedefs,
                    d.identifier.0,
                    ty(&d.type_.type_),
                    diagnostics,
                );
            }
            Definition::IncludesStatement(d) => {
                self.includes.push((d.lhs_identifier.0, d.rhs_identifier.0));
            }
            Definition::Implements(d) => {
                diagnostics.error(
                    "implements",
                    d.lhs_identifier.0,
                    "obsolete `implements` statement",
                );
            }
        }
    }

    fn finish(mut self, diagnostics: &mut DiagnosticsBuilder) -> Defs<'src> {
        for (name, members) in self.partial_mixins {
            match self.mixins.get_mut(&name) {
                Some(mixin) => mixin.extend(members),
                None => diagnostics.error(
                    "missing-definition",
                    name.to_string(),
                    "partial interface mixin without a definition",
                ),
            }
        }
        for (name, members) in self.partial_interfaces {
            match self.defs.interfaces.get_mut(name) {
                Some(interface) => interface.members.extend(members),
                None => diagnostics.error(
                    "missing-definition",
                    name,
                    "partial interface without a definition",
                ),
            }
        }
        // Mixins must be applied after partial mixins have been merged.
        for (interface_name, mixin_name) in self.includes {
            match (
                self.defs.interfaces.get_mut(interface_name),
                self.mixins.get(mixin_name),
            ) {
                (Some(interface), Some(mixin)) => interface.members.extend(mixin.iter().cloned()),
                (None, _) => diagnostics.error(
                    "missing-definition",
                    interface_name,
                    format!("interface {interface_name} includes mixin {mixin_name}, but {interface_name} is not defined"),
                ),
                (_, None) => diagnostics.error(
                    "missing-definition",
                    mixin_name,
                    format!("interface {interface_name} includes mixin {mixin_name}, but {mixin_name} is not defined"),
                ),
            }
        }
        for (name, members) in self.partial_namespaces {
            match self.defs.namespaces.get_mut(name) {
                Some(namespace) => namespace.members.extend(members),
                None => diagnostics.error(
                    "missing-definition",
                    name,
                    "partial namespace without a definition",
                ),
            }
        }
        for (name, members) in self.partial_dictionaries {
            match self.defs.dictionaries.get_mut(name) {
                Some(dictionary) => dictionary.members.extend(members),
                None => diagnostics.error(
                    "missing-definition",
                    name,
                    "partial dictionary without a definition",
                ),
            }
        }
        // Specs still refer to some interfaces by their legacy alias, e.g.
        // `SVGPoint` for `DOMPoint`, so make those resolve like typedefs.
        for interface in self.defs.interfaces.values() {
            for alias in interface.ext.list("LegacyWindowAlias").unwrap_or_default() {
                self.defs
                    .typedefs
                    .entry(alias)
                    .or_insert(Type::Named(interface.name));
            }
        }
        self.defs
    }
}

fn insert<'src, T>(
    map: &mut BTreeMap<&'src str, T>,
    name: &'src str,
    value: T,
    diagnostics: &mut DiagnosticsBuilder,
) {
    if map.contains_key(name) {
        diagnostics.error("duplicate-definition", name, "defined more than once");
    } else {
        map.insert(name, value);
    }
}

fn member<'src>(
    kind: MemberKind<'src>,
    attributes: &Option<ExtendedAttributeList<'src>>,
    container: &Exposure<'src>,
) -> Member<'src> {
    // If the member has its own `[Exposed]` attribute, use that, otherwise
    // inherit the exposure from the container.
    let ext = ext_attrs(attributes);
    let exposure: Exposure<'_> = match ext.exposure() {
        Exposure::None => container.clone(),
        e => e,
    };
    Member {
        kind,
        ext,
        exposure,
    }
}

fn interface_members<'src>(
    owner: &str,
    members: &[InterfaceMember<'src>],
    exposure: Exposure<'src>,
    diagnostics: &mut DiagnosticsBuilder,
) -> Vec<Member<'src>> {
    members
        .iter()
        .filter(|m| {
            // Gecko still uses legacycaller.
            if let InterfaceMember::Operation(o) = m
                && matches!(o.special, Some(WSpecial::LegacyCaller(_)))
            {
                diagnostics.error(
                    "nonstandard",
                    format!("{owner}.<legacycaller>"),
                    "legacycaller was removed from WebIDL",
                );
                return false;
            }
            true
        })
        .map(|m| match m {
            InterfaceMember::Const(c) => member(const_member(c), &c.attributes, &exposure),
            InterfaceMember::Attribute(a) => {
                let kind = MemberKind::Attribute {
                    name: a.identifier.0,
                    ty: ty(&a.type_.type_),
                    readonly: a.readonly.is_some(),
                    is_static: matches!(a.modifier, Some(StringifierOrInheritOrStatic::Static(_))),
                    stringifier: matches!(
                        a.modifier,
                        Some(StringifierOrInheritOrStatic::Stringifier(_))
                    ),
                };
                member(kind, &a.attributes, &exposure)
            }
            InterfaceMember::Constructor(c) => member(
                MemberKind::Constructor {
                    args: arguments(&c.args.body.list),
                },
                &c.attributes,
                &exposure,
            ),
            InterfaceMember::Operation(o) => {
                let kind = MemberKind::Operation {
                    name: o.identifier.map(|i| i.0),
                    args: arguments(&o.args.body.list),
                    ret: return_type(&o.return_type),
                    is_static: matches!(o.modifier, Some(StringifierOrStatic::Static(_))),
                    special: o.special.map(|s| match s {
                        WSpecial::Getter(_) => Special::Getter,
                        WSpecial::Setter(_) => Special::Setter,
                        WSpecial::Deleter(_) => Special::Deleter,
                        WSpecial::LegacyCaller(_) => {
                            unreachable!("legacycaller was removed from WebIDL")
                        }
                    }),
                    stringifier: matches!(o.modifier, Some(StringifierOrStatic::Stringifier(_))),
                };
                member(kind, &o.attributes, &exposure)
            }
            InterfaceMember::Iterable(IterableInterfaceMember::Single(i)) => {
                let kind = MemberKind::Iterable {
                    key: None,
                    value: ty(&i.generics.body.type_),
                    is_async: false,
                };
                member(kind, &i.attributes, &exposure)
            }
            InterfaceMember::Iterable(IterableInterfaceMember::Double(i)) => {
                let (k, _, v) = &i.generics.body;
                let kind = MemberKind::Iterable {
                    key: Some(ty(&k.type_)),
                    value: ty(&v.type_),
                    is_async: false,
                };
                member(kind, &i.attributes, &exposure)
            }
            InterfaceMember::AsyncIterable(AsyncIterableInterfaceMember::Single(i)) => {
                let kind = MemberKind::Iterable {
                    key: None,
                    value: ty(&i.generics.body.type_),
                    is_async: true,
                };
                member(kind, &i.attributes, &exposure)
            }
            InterfaceMember::AsyncIterable(AsyncIterableInterfaceMember::Double(i)) => {
                let (k, _, v) = &i.generics.body;
                let kind = MemberKind::Iterable {
                    key: Some(ty(&k.type_)),
                    value: ty(&v.type_),
                    is_async: true,
                };
                member(kind, &i.attributes, &exposure)
            }
            InterfaceMember::Maplike(m) => {
                let (k, _, v) = &m.generics.body;
                let kind = MemberKind::Maplike {
                    key: ty(&k.type_),
                    value: ty(&v.type_),
                    readonly: m.readonly.is_some(),
                };
                member(kind, &m.attributes, &exposure)
            }
            InterfaceMember::Setlike(s) => {
                let kind = MemberKind::Setlike {
                    value: ty(&s.generics.body.type_),
                    readonly: s.readonly.is_some(),
                };
                member(kind, &s.attributes, &exposure)
            }
            InterfaceMember::Stringifier(s) => {
                member(MemberKind::Stringifier, &s.attributes, &exposure)
            }
        })
        .collect()
}

fn mixin_members<'src>(
    members: &[MixinMember<'src>],
    exposure: Exposure<'src>,
) -> Vec<Member<'src>> {
    members
        .iter()
        .map(|m| match m {
            MixinMember::Const(c) => member(const_member(c), &c.attributes, &exposure),
            MixinMember::Operation(o) => {
                let kind = MemberKind::Operation {
                    name: o.identifier.map(|i| i.0),
                    args: arguments(&o.args.body.list),
                    ret: return_type(&o.return_type),
                    is_static: false,
                    special: None,
                    stringifier: o.stringifier.is_some(),
                };
                member(kind, &o.attributes, &exposure)
            }
            MixinMember::Attribute(a) => {
                let kind = MemberKind::Attribute {
                    name: a.identifier.0,
                    ty: ty(&a.type_.type_),
                    readonly: a.readonly.is_some(),
                    is_static: false,
                    stringifier: a.stringifier.is_some(),
                };
                member(kind, &a.attributes, &exposure)
            }
            MixinMember::Stringifier(s) => {
                member(MemberKind::Stringifier, &s.attributes, &exposure)
            }
        })
        .collect()
}

fn namespace_members<'src>(
    members: &[NamespaceMember<'src>],
    exposure: Exposure<'src>,
) -> Vec<Member<'src>> {
    members
        .iter()
        .map(|m| match m {
            NamespaceMember::Operation(o) => {
                let kind = MemberKind::Operation {
                    name: o.identifier.map(|i| i.0),
                    args: arguments(&o.args.body.list),
                    ret: return_type(&o.return_type),
                    is_static: false,
                    special: None,
                    stringifier: false,
                };
                member(kind, &o.attributes, &exposure)
            }
            NamespaceMember::Attribute(a) => {
                let kind = MemberKind::Attribute {
                    name: a.identifier.0,
                    ty: ty(&a.type_.type_),
                    readonly: true,
                    is_static: false,
                    stringifier: false,
                };
                member(kind, &a.attributes, &exposure)
            }
            NamespaceMember::Const(c) => member(const_member(c), &c.attributes, &exposure),
        })
        .collect()
}

fn dictionary_members<'src>(
    members: &[weedle::dictionary::DictionaryMember<'src>],
) -> Vec<DictionaryMember<'src>> {
    members
        .iter()
        .map(|m| DictionaryMember {
            name: m.identifier.0,
            ty: ty(&m.type_.type_),
            required: m.required.is_some(),
            default: m.default.as_ref().map(|d| default(&d.value)),
        })
        .collect()
}

fn const_member<'src>(c: &weedle::interface::ConstMember<'src>) -> MemberKind<'src> {
    let ty = match &c.const_type {
        ConstType::Integer(i) => nullable(integer(&i.type_), &i.q_mark),
        ConstType::FloatingPoint(f) => nullable(float(&f.type_), &f.q_mark),
        ConstType::Boolean(b) => nullable(Type::Boolean, &b.q_mark),
        ConstType::Byte(b) => nullable(Type::Byte, &b.q_mark),
        ConstType::Octet(o) => nullable(Type::Octet, &o.q_mark),
        ConstType::Identifier(i) => nullable(Type::Named(i.type_.0), &i.q_mark),
    };
    let value = match &c.const_value {
        ConstValue::Boolean(BooleanLit(true)) => "true",
        ConstValue::Boolean(BooleanLit(false)) => "false",
        ConstValue::Float(f) => float_lit(f),
        ConstValue::Integer(i) => integer_lit(i),
        ConstValue::Null(_) => "null",
    };
    MemberKind::Const {
        name: c.identifier.0,
        ty,
        value,
    }
}

fn arguments<'src>(args: &[WArgument<'src>]) -> Vec<Argument<'src>> {
    args.iter()
        .map(|a| match a {
            WArgument::Single(a) => Argument {
                name: a.identifier.0,
                ty: ty(&a.type_.type_),
                optional: a.optional.is_some(),
                variadic: false,
                default: a.default.as_ref().map(|d| default(&d.value)),
            },
            WArgument::Variadic(a) => Argument {
                name: a.identifier.0,
                ty: ty(&a.type_),
                optional: false,
                variadic: true,
                default: None,
            },
        })
        .collect()
}

fn default(value: &DefaultValue) -> Default {
    match value {
        DefaultValue::Null(_) => Default::Null,
        _ => Default::Other,
    }
}

fn ext_attrs<'src>(list: &Option<ExtendedAttributeList<'src>>) -> ExtAttrs<'src> {
    let Some(list) = list else {
        return ExtAttrs::default();
    };
    ExtAttrs(
        list.body
            .list
            .iter()
            .map(|a| match a {
                weedle::attribute::ExtendedAttribute::ArgList(_) => {
                    unreachable!("modern WebIDL does not use arg lists in extended attributes")
                }
                weedle::attribute::ExtendedAttribute::NamedArgList(a) => ExtAttr {
                    name: a.lhs_identifier.0,
                    value: ExtAttrValue::Value(a.rhs_identifier.0),
                },
                weedle::attribute::ExtendedAttribute::IdentList(a) => ExtAttr {
                    name: a.identifier.0,
                    value: ExtAttrValue::List(
                        a.list.body.list.iter().map(ext_attr_value).collect(),
                    ),
                },
                weedle::attribute::ExtendedAttribute::Wildcard(a) => ExtAttr {
                    name: a.identifier.0,
                    value: ExtAttrValue::Wildcard,
                },
                weedle::attribute::ExtendedAttribute::Ident(a) => ExtAttr {
                    name: a.lhs_identifier.0,
                    value: ExtAttrValue::Value(ext_attr_value(&a.rhs)),
                },
                weedle::attribute::ExtendedAttribute::NoArgs(a) => ExtAttr {
                    name: a.0.0,
                    value: ExtAttrValue::None,
                },
            })
            .collect(),
    )
}

fn ext_attr_value<'src>(v: &ExtendedAttributeValue<'src>) -> &'src str {
    match v {
        ExtendedAttributeValue::Float(f) => float_lit(f),
        ExtendedAttributeValue::Integer(i) => integer_lit(i),
        ExtendedAttributeValue::String(s) => s.0,
        ExtendedAttributeValue::Identifier(i) => i.0,
    }
}

fn integer_lit<'src>(i: &IntegerLit<'src>) -> &'src str {
    match i {
        IntegerLit::Dec(d) => d.0,
        IntegerLit::Hex(h) => h.0,
        IntegerLit::Oct(o) => o.0,
    }
}

fn float_lit<'src>(f: &FloatLit<'src>) -> &'src str {
    match f {
        FloatLit::Value(v) => v.0,
        FloatLit::NegInfinity(_) => "-Infinity",
        FloatLit::Infinity(_) => "Infinity",
        FloatLit::NaN(_) => "NaN",
    }
}

fn nullable<'src>(ty: Type<'src>, q_mark: &Option<term::QMark>) -> Type<'src> {
    match q_mark {
        Some(_) => Type::Nullable(Box::new(ty)),
        None => ty,
    }
}

fn may_be_null<'src, T>(t: &MayBeNull<T>, f: impl FnOnce(&T) -> Type<'src>) -> Type<'src> {
    nullable(f(&t.type_), &t.q_mark)
}

fn return_type<'src>(r: &ReturnType<'src>) -> Type<'src> {
    match r {
        ReturnType::Undefined(_) => Type::Undefined,
        ReturnType::Type(t) => ty(t),
    }
}

fn ty<'src>(t: &WType<'src>) -> Type<'src> {
    match t {
        WType::Single(SingleType::Any(_)) => Type::Any,
        WType::Single(SingleType::NonAny(n)) => non_any(n),
        WType::Union(u) => may_be_null(u, union),
    }
}

fn union<'src>(u: &UnionType<'src>) -> Type<'src> {
    Type::Union(
        u.body
            .list
            .iter()
            .map(|m| match m {
                UnionMemberType::Single(s) => non_any(&s.type_),
                UnionMemberType::Union(u) => may_be_null(u, union),
            })
            .collect(),
    )
}

fn attributed<'src>(t: &AttributedType<'src>) -> Box<Type<'src>> {
    Box::new(ty(&t.type_))
}

fn integer<'src>(i: &IntegerType) -> Type<'src> {
    match i {
        IntegerType::LongLong(l) if l.unsigned.is_some() => Type::UnsignedLongLong,
        IntegerType::LongLong(_) => Type::LongLong,
        IntegerType::Long(l) if l.unsigned.is_some() => Type::UnsignedLong,
        IntegerType::Long(_) => Type::Long,
        IntegerType::Short(s) if s.unsigned.is_some() => Type::UnsignedShort,
        IntegerType::Short(_) => Type::Short,
    }
}

fn float<'src>(f: &FloatingPointType) -> Type<'src> {
    match f {
        FloatingPointType::Float(_) => Type::Float,
        FloatingPointType::Double(_) => Type::Double,
    }
}

fn named<'src>(name: &'src str, q_mark: &Option<term::QMark>) -> Type<'src> {
    nullable(Type::Named(name), q_mark)
}

fn non_any<'src>(n: &NonAnyType<'src>) -> Type<'src> {
    match n {
        NonAnyType::Promise(p) => Type::Promise(Box::new(return_type(&p.generics.body))),
        NonAnyType::Integer(i) => may_be_null(i, integer),
        NonAnyType::FloatingPoint(f) => may_be_null(f, float),
        NonAnyType::Boolean(b) => nullable(Type::Boolean, &b.q_mark),
        NonAnyType::Byte(b) => nullable(Type::Byte, &b.q_mark),
        NonAnyType::Octet(o) => nullable(Type::Octet, &o.q_mark),
        NonAnyType::ByteString(s) => nullable(Type::ByteString, &s.q_mark),
        NonAnyType::DOMString(s) => nullable(Type::DOMString, &s.q_mark),
        NonAnyType::USVString(s) => nullable(Type::USVString, &s.q_mark),
        NonAnyType::Sequence(s) => may_be_null(s, |s| Type::Sequence(attributed(&s.generics.body))),
        NonAnyType::AsyncSequence(s) => {
            may_be_null(s, |s| Type::AsyncSequence(attributed(&s.generics.body)))
        }
        NonAnyType::Object(o) => nullable(Type::Object, &o.q_mark),
        NonAnyType::Symbol(s) => nullable(Type::Symbol, &s.q_mark),
        NonAnyType::BigInt(b) => nullable(Type::BigInt, &b.q_mark),
        NonAnyType::Error(e) => named("Error", &e.q_mark),
        NonAnyType::ArrayBuffer(b) => named("ArrayBuffer", &b.q_mark),
        NonAnyType::DataView(b) => named("DataView", &b.q_mark),
        NonAnyType::Int8Array(b) => named("Int8Array", &b.q_mark),
        NonAnyType::Int16Array(b) => named("Int16Array", &b.q_mark),
        NonAnyType::Int32Array(b) => named("Int32Array", &b.q_mark),
        NonAnyType::Uint8Array(b) => named("Uint8Array", &b.q_mark),
        NonAnyType::Uint16Array(b) => named("Uint16Array", &b.q_mark),
        NonAnyType::Uint32Array(b) => named("Uint32Array", &b.q_mark),
        NonAnyType::Uint8ClampedArray(b) => named("Uint8ClampedArray", &b.q_mark),
        NonAnyType::Float32Array(b) => named("Float32Array", &b.q_mark),
        NonAnyType::Float64Array(b) => named("Float64Array", &b.q_mark),
        NonAnyType::ArrayBufferView(b) => named("ArrayBufferView", &b.q_mark),
        NonAnyType::BufferSource(b) => named("BufferSource", &b.q_mark),
        NonAnyType::FrozenArrayType(f) => {
            may_be_null(f, |f| Type::FrozenArray(attributed(&f.generics.body)))
        }
        NonAnyType::ObservableArrayType(o) => {
            may_be_null(o, |o| Type::ObservableArray(attributed(&o.generics.body)))
        }
        NonAnyType::RecordType(r) => may_be_null(r, |r| {
            let (key, _, value) = &r.generics.body;
            let key = match key.as_ref() {
                RecordKeyType::Byte(_) => Type::ByteString,
                RecordKeyType::DOM(_) => Type::DOMString,
                RecordKeyType::USV(_) => Type::USVString,
                RecordKeyType::NonAny(n) => non_any(n),
            };
            Type::Record(Box::new(key), attributed(value))
        }),
        NonAnyType::Undefined(u) => nullable(Type::Undefined, &u.q_mark),
        NonAnyType::Identifier(i) => named(i.type_.0, &i.q_mark),
    }
}
