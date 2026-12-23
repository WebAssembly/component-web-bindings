use std::ops::Range;

#[derive(Clone, Debug)]
pub struct Name {
    pub label: String,
    pub external_id: Option<String>,
}

impl From<&str> for Name {
    fn from(value: &str) -> Self {
        Name {
            label: value.into(),
            external_id: None,
        }
    }
}

impl From<String> for Name {
    fn from(value: String) -> Self {
        Name {
            label: value,
            external_id: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Case {
    Camel,
    Pascal,
}

/// Converts a WebIDL identifier to a valid component model label, and also
/// returns a suitable external-id if the resulting label does not round-trip
/// for the given case.
pub fn identifier_to_name(ident: &str, case: Case) -> Name {
    let label = identifier_to_label(ident);
    let round_trip = match case {
        Case::Camel => camel_case(&label),
        Case::Pascal => pascal_case(&label),
    };
    let external_id = (round_trip != ident).then_some(ident.to_string());
    Name { label, external_id }
}

/// Converts a WebIDL identifier to a component model kebab-case name.
pub fn identifier_to_label(ident: &str) -> String {
    if ident.len() == 0 {
        return "".into();
    }

    // Split identifier into uppercase, lowercase, and digit fragments,
    // e.g. HTMLFoo2D_yay -> [HTMLF, oo, 2, D, yay]
    let mut fragments: Vec<Range<usize>> = Vec::new();
    let raw = ident.as_bytes();
    let mut f_start: usize = 0;
    for (i, c) in raw.iter().enumerate() {
        assert!(i >= f_start);
        assert!(*c & 0x80 == 0, "WebIDL names are all ASCII");
        let c = char::from(*c);
        // If we see a non-word character, start a new fragment.
        if !c.is_ascii_alphanumeric() {
            if i > f_start {
                fragments.push(f_start..i)
            }
            f_start = i + 1;
            continue;
        }
        // If we see a character of a different kind, start a new fragment.
        if raw[f_start].is_ascii_lowercase() != c.is_ascii_lowercase()
            || raw[f_start].is_ascii_uppercase() != c.is_ascii_uppercase()
            || raw[f_start].is_ascii_digit() != c.is_ascii_digit()
        {
            fragments.push(f_start..i);
            f_start = i;
            continue;
        }
    }
    if f_start < raw.len() {
        fragments.push(f_start..raw.len())
    }

    // Fix up fragment boundaries to reflect naming conventions, e.g:
    // fooBar -> [foo, B, ar] -> [foo, Bar]
    // HTMLFoo -> [HTMLF, oo] -> [HTML, Foo]
    // box2D -> [box, 2, D] -> [box, 2D]
    // GPUOrigin2DDict -> [GPUO, rigin, 2, DD, ict] -> [GPU, Origin, 2D, Dict]
    // p256dh -> [p, 256, dh] -> [p256dh]
    // FLOAT_MAT2x3 -> [FLOAT, MAT, 2, x, 3] -> [FLOAT, MAT, 2x3]
    // uniform1fv -> [uniform, 1, fv] -> [uniform, 1fv]
    //
    // Fragments are only merged or adjusted when they touch, so separators
    // like `_` and `-` always remain boundaries.

    // Certain known tokens are always kept whole, provided they start and end
    // on fragment boundaries.
    const KNOWN_TOKENS: &[&str] = &["s3tc", "p256dh"];
    for token in KNOWN_TOKENS {
        let mut i = 0;
        while i < fragments.len() {
            let start = fragments[i].start;
            if ident[start..].starts_with(token) {
                let end = start + token.len();
                let mut j = i;
                while fragments[j].end < end
                    && j + 1 < fragments.len()
                    && fragments[j].end == fragments[j + 1].start
                {
                    j += 1;
                }
                if fragments[j].end == end {
                    fragments[i].end = end;
                    fragments.drain(i + 1..=j);
                }
            }
            i += 1;
        }
    }

    // Dimensions like "2x3" or "10x10" are kept together (common in WebGL).
    let mut i = 0;
    while i + 2 < fragments.len() {
        let (a, x, b) = (&fragments[i], &fragments[i + 1], &fragments[i + 2]);
        if raw[a.start].is_ascii_digit()
            && &ident[x.clone()] == "x"
            && raw[b.start].is_ascii_digit()
            && a.end == x.start
            && x.end == b.start
        {
            fragments[i].end = fragments[i + 2].end;
            fragments.drain(i + 1..=i + 2);
        }
        i += 1;
    }

    // WebGL type suffixes like "fv" or "ui" are joined to a preceding number,
    // e.g. uniform4fv or uniformMatrix3x4fv.
    const GL_SUFFIXES: &[&str] = &["f", "fv", "i", "iv", "ui", "uiv"];
    let mut i = 0;
    while i + 1 < fragments.len() {
        let (cur, next) = (fragments[i].clone(), fragments[i + 1].clone());
        if raw[cur.end - 1].is_ascii_digit()
            && cur.end == next.start
            && GL_SUFFIXES.contains(&&ident[next.clone()])
        {
            fragments[i].end = next.end;
            fragments.remove(i + 1);
        }
        i += 1;
    }

    // A single digit is joined with any following "D" or "d" due to the number
    // of APIs with "2D" or "3d" etc. This works even for cases like "2DDict".
    let mut i = 0;
    while i + 1 < fragments.len() {
        let (cur, next) = (fragments[i].clone(), fragments[i + 1].clone());
        if cur.len() == 1
            && raw[cur.start].is_ascii_digit()
            && cur.end == next.start
            && matches!(raw[next.start], b'D' | b'd')
        {
            fragments[i].end += 1;
            fragments[i + 1].start += 1;
            if fragments[i + 1].is_empty() {
                fragments.remove(i + 1);
            }
        }
        i += 1;
    }

    // Names starting with HTML always split after "HTML", e.g.
    // HTMLIFrameElement -> [HTML, IF, rame, E, lement].
    //
    // Ditto for other common prefixes.
    const KNOWN_PREFIXES: &[&str] = &["HTML", "CSS", "SVG"];
    for prefix in KNOWN_PREFIXES {
        if ident.starts_with(prefix) && fragments[0].len() > prefix.len() {
            let rest = prefix.len()..fragments[0].end;
            fragments[0].end = prefix.len();
            fragments.insert(1, rest);
        }
    }

    // Uppercase followed by lowercase means camelCase or similar, so we peel
    // one uppercase letter off the end to start the lowercase segment,
    // e.g. [HTML, IF, rame, E, lement] -> [HTML, I, Frame, Element].
    let mut i = 0;
    while i + 1 < fragments.len() {
        let (cur, next) = (&fragments[i], &fragments[i + 1]);
        if raw[cur.start].is_ascii_uppercase()
            && raw[next.start].is_ascii_lowercase()
            && cur.end == next.start
        {
            if cur.len() == 1 {
                fragments[i].end = next.end;
                fragments.remove(i + 1);
            } else {
                fragments[i].end -= 1;
                fragments[i + 1].start -= 1;
            }
        }
        i += 1;
    }

    // Normalize the case of each fragment to fit component model rules.
    let pieces: Vec<String> = fragments
        .iter()
        .map(|f| {
            let s = &ident[f.clone()];
            if s.bytes().any(|b| b.is_ascii_lowercase()) {
                s.to_ascii_lowercase()
            } else {
                s.to_string()
            }
        })
        .collect();

    pieces.join("-")
}

/// Capitalizes the first letter of the string.
fn cap_first(fragment: &str) -> String {
    let mut chars = fragment.chars();
    match chars.next() {
        Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

/// Transforms a WIT label into PascalCase, e.g. foo-bar -> FooBar.
pub fn pascal_case(label: &str) -> String {
    label.split('-').map(cap_first).collect()
}

/// Transforms a WIT label into CamelCase, e.g. foo-bar -> fooBar.
pub fn camel_case(label: &str) -> String {
    let mut parts = label.split('-');
    let first = parts.next().unwrap_or_default().to_ascii_lowercase();
    first + &parts.map(cap_first).collect::<String>()
}

pub fn overload_suffixes(overloads_params: &[Vec<&str>]) -> Vec<String> {
    assert!(!overloads_params.is_empty());

    let first_params = &overloads_params[0];
    let prefix_length = (0..first_params.len())
        .take_while(|&i| {
            overloads_params
                .iter()
                .all(|params| params.get(i) == Some(&first_params[i]))
        })
        .count();
    overloads_params
        .iter()
        .map(|overload| {
            let wittified: Vec<String> = overload[prefix_length..]
                .iter()
                .map(|n| identifier_to_label(n))
                .collect();
            let joined = wittified.join("-");
            match joined.is_empty() {
                true => joined,
                false => "-".to_string() + &joined,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overloads() {
        let cases: &[(&[&[&str]], &[&str])] = &[
            (&[&["options"], &["x", "y"]], &["-options", "-x-y"]),
            (
                &[
                    &["image", "dx", "dy"],
                    &["image", "dx", "dy", "dw", "dh"],
                    &["image", "sx", "sy", "sw", "sh", "dx", "dy", "dw", "dh"],
                ],
                &["-dx-dy", "-dx-dy-dw-dh", "-sx-sy-sw-sh-dx-dy-dw-dh"],
            ),
            (
                &[
                    &[],
                    &["output"],
                    &["destinationNode"],
                    &["destinationNode", "output"],
                ],
                &[
                    "",
                    "-output",
                    "-destination-node",
                    "-destination-node-output",
                ],
            ),
            (
                &[
                    &["x", "y", "width", "height", "format", "type", "dstData"],
                    &["x", "y", "width", "height", "format", "type", "offset"],
                    &[
                        "x",
                        "y",
                        "width",
                        "height",
                        "format",
                        "type",
                        "dstData",
                        "dstOffset",
                    ],
                ],
                &["-dst-data", "-offset", "-dst-data-dst-offset"],
            ),
            (&[&["data", "init"], &[]], &["-data-init", ""]),
            (
                &[&["method", "url"], &["method", "url", "async"]],
                &["", "-async"],
            ),
        ];
        for (input, expected) in cases {
            let input: Vec<Vec<&str>> = input.iter().map(|a| a.to_vec()).collect();
            let expected: Vec<String> = expected.iter().map(|e| e.to_string()).collect();
            assert_eq!(overload_suffixes(&input), expected);
        }
    }

    #[test]
    fn labels() {
        for (before, after) in [
            ("getElementById", "get-element-by-id"),
            ("innerHTML", "inner-HTML"),
            ("XMLHttpRequest", "XML-http-request"),
            ("WebGL2RenderingContext", "web-GL-2-rendering-context"),
            ("texImage2D", "tex-image-2D"),
            ("URL", "URL"),
            ("cp1x", "cp-1-x"),
            ("scale3dSelf", "scale-3d-self"),
            ("margin-top", "margin-top"),
            ("uniform1fv", "uniform-1fv"),
            ("vertexAttrib2fv", "vertex-attrib-2fv"),
            ("vertexAttribI4iv", "vertex-attrib-I-4iv"),
            ("uniformMatrix3x4fv", "uniform-matrix-3x4fv"),
            ("FLOAT_MAT2x3", "FLOAT-MAT-2x3"),
            (
                "WEBGL_compressed_texture_s3tc",
                "WEBGL-compressed-texture-s3tc",
            ),
            ("p256dh", "p256dh"),
            ("EXT_texture_norm16", "EXT-texture-norm-16"),
            ("GPUOrigin2DDict", "GPU-origin-2D-dict"),
            ("make123DeliciousPizzas", "make-123-delicious-pizzas"),
            ("HTMLIFrameElement", "HTML-I-frame-element"),
            ("HTMLBRElement", "HTML-BR-element"),
            ("HTMLElement", "HTML-element"),
            ("HTMLCollection", "HTML-collection"),
            ("HTML", "HTML"),
        ] {
            assert_eq!(identifier_to_label(before), after)
        }
    }
}
