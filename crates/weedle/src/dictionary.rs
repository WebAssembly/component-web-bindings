use crate::attribute::ExtendedAttributeList;
use crate::common::{Default, Docstring, Identifier};
use crate::types::AttributedType;

/// Parses dictionary members
pub type DictionaryMembers<'a> = Vec<DictionaryMember<'a>>;

ast_types! {
    /// Parses dictionary member `[attributes]? required? [attributes]? type identifier ( = default )?;`
    struct DictionaryMember<'a> {
        docstring: Option<Docstring>,
        attributes: Option<ExtendedAttributeList<'a>>,
        required: Option<term!(required)>,
        type_: AttributedType<'a>,
        identifier: Identifier<'a>,
        default: Option<Default<'a>>,
        semi_colon: term!(;),
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::Parse;

    test!(should_parse_dictionary_member { "required long num = 5;" =>
        "";
        DictionaryMember;
        attributes.is_none();
        required.is_some();
        identifier.0 == "num";
        default.is_some();
    });

    test!(should_parse_required_attributed_dictionary_member { "required [EnforceRange] unsigned long num;" =>
        "";
        DictionaryMember;
        required.is_some();
        type_.attributes.is_some();
        identifier.0 == "num";
    });
}
