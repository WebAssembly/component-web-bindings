use crate::argument::ArgumentList;
use crate::common::{Bracketed, Identifier, Parenthesized, Punctuated};
use crate::literal::{FloatLit, IntegerLit, StringLit};

/// Parses a list of attributes. Ex: `[ attribute1, attribute2 ]`
pub type ExtendedAttributeList<'a> = Bracketed<Punctuated<ExtendedAttribute<'a>, term!(,)>>;

/// Matches comma separated value list
pub type ValueList<'a> = Punctuated<ExtendedAttributeValue<'a>, term!(,)>;

ast_types! {
    /// Parses on of the forms of attribute
    enum ExtendedAttribute<'a> {
        /// Parses an argument list. Ex: `Constructor((double x, double y))`
        ///
        /// (( )) means ( ) chars
        ArgList(struct ExtendedAttributeArgList<'a> {
            identifier: Identifier<'a>,
            args: Parenthesized<ArgumentList<'a>>,
        }),
        /// Parses a named argument list. Ex: `NamedConstructor=Image((DOMString src))`
        ///
        /// (( )) means ( ) chars
        NamedArgList(struct ExtendedAttributeNamedArgList<'a> {
            lhs_identifier: Identifier<'a>,
            assign: term!(=),
            rhs_identifier: Identifier<'a>,
            args: Parenthesized<ArgumentList<'a>>,

        }),
        /// Parses a value list. Ex: `Exposed=((Window,Worker))`, `ReflectRange=((0, 8))`
        ///
        /// (( )) means ( ) chars
        IdentList(struct ExtendedAttributeIdentList<'a> {
            identifier: Identifier<'a>,
            assign: term!(=),
            list: Parenthesized<ValueList<'a>>,
        }),
        /// Parses a wildcard attribute. Ex: `Exposed=*`
        #[derive(Copy)]
        Wildcard(struct ExtendedAttributeWildcard<'a> {
            identifier: Identifier<'a>,
            assign: term!(=),
            asterisk: term!(*),
        }),
        /// Parses an attribute with a value. Ex: `PutForwards=name`, `ReflectDefault=1.0`
        #[derive(Copy)]
        Ident(struct ExtendedAttributeIdent<'a> {
            lhs_identifier: Identifier<'a>,
            assign: term!(=),
            rhs: ExtendedAttributeValue<'a>,
        }),
        /// Parses a plain attribute. Ex: `Replaceable`
        #[derive(Copy)]
        NoArgs(struct ExtendedAttributeNoArgs<'a>(
            Identifier<'a>,
        )),
    }

    /// Parses the value of an attribute: an identifier, string, float or integer
    #[derive(Copy)]
    enum ExtendedAttributeValue<'a> {
        Float(FloatLit<'a>),
        Integer(IntegerLit<'a>),
        String(StringLit<'a>),
        Identifier(Identifier<'a>),
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::Parse;

    test!(should_parse_attribute_no_args { "Replaceable" =>
        "";
        ExtendedAttributeNoArgs => ExtendedAttributeNoArgs(Identifier("Replaceable"))
    });

    test!(should_parse_attribute_arg_list { "Constructor(double x, double y)" =>
        "";
        ExtendedAttributeArgList;
        identifier.0 == "Constructor";
        args.body.list.len() == 2;
    });

    test!(should_parse_attribute_ident { "PutForwards=name" =>
        "";
        ExtendedAttributeIdent;
        lhs_identifier.0 == "PutForwards";
        rhs == ExtendedAttributeValue::Identifier(Identifier("name"));
    });

    test!(should_parse_attribute_float { "ReflectDefault=1.0" =>
        "";
        ExtendedAttributeIdent;
        lhs_identifier.0 == "ReflectDefault";
        rhs == ExtendedAttributeValue::Float(FloatLit::Value(crate::literal::FloatValueLit("1.0")));
    });

    test!(should_parse_integer_list { "ReflectRange=(0, 8)" =>
        "";
        ExtendedAttributeIdentList;
        identifier.0 == "ReflectRange";
        list.body.list.len() == 2;
    });

    test!(should_parse_wildcard { "Exposed=*" =>
        "";
        ExtendedAttributeWildcard;
        identifier.0 == "Exposed";
    });

    test!(should_parse_ident_list { "Exposed=(Window,Worker)" =>
        "";
        ExtendedAttributeIdentList;
        identifier.0 == "Exposed";
        list.body.list.len() == 2;
    });

    test!(should_parse_named_arg_list { "NamedConstructor=Image(DOMString src)" =>
        "";
        ExtendedAttributeNamedArgList;
        lhs_identifier.0 == "NamedConstructor";
        rhs_identifier.0 == "Image";
        args.body.list.len() == 1;
    });
}
