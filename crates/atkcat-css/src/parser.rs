//! CSS3/4 stylesheet parser with string/paren-aware scanning, `@media`, and Selectors Level 4.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stylesheet {
    pub rules: Vec<Rule>,
    pub media_rules: Vec<MediaRule>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaRule {
    pub query: String,
    pub rules: Vec<Rule>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declaration {
    pub name: String,
    pub value: String,
    pub important: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Specificity(pub u32, pub u32, pub u32);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Combinator {
    Descendant,
    Child,
    AdjacentSibling,
    GeneralSibling,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttrOp {
    Exists,
    Exact,
    Includes,
    DashMatch,
    Prefix,
    Suffix,
    Substring,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttrSelector {
    pub name: String,
    pub op: AttrOp,
    pub value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimpleSelector {
    pub tag: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub attrs: Vec<AttrSelector>,
    pub pseudos: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selector {
    pub parts: Vec<(Option<Combinator>, SimpleSelector)>,
}

impl Selector {
    pub fn specificity(&self) -> Specificity {
        let mut a = 0u32;
        let mut b = 0u32;
        let mut c = 0u32;
        for (_, simple) in &self.parts {
            if simple.id.is_some() {
                a += 1;
            }
            b += (simple.classes.len() + simple.attrs.len()) as u32;
            for pseudo in &simple.pseudos {
                if let Some(inner) = pseudo
                    .strip_prefix("not(")
                    .or_else(|| pseudo.strip_prefix("has("))
                    .and_then(|s| s.strip_suffix(')'))
                {
                    let best = split_top_level(inner, b',')
                        .into_iter()
                        .filter_map(|s| parse_selector(s.trim()))
                        .map(|s| s.specificity())
                        .max()
                        .unwrap_or(Specificity(0, 0, 0));
                    a += best.0;
                    b += best.1;
                    c += best.2;
                } else {
                    b += 1;
                }
            }
            if let Some(tag) = &simple.tag {
                if tag != "*" {
                    c += 1;
                }
            }
        }
        Specificity(a, b, c)
    }
}

pub fn parse_stylesheet(input: &str) -> Stylesheet {
    let cleaned = strip_comments(input);
    let mut rules = Vec::new();
    let mut media_rules = Vec::new();
    parse_rule_list(&cleaned, &mut rules, &mut media_rules);
    Stylesheet { rules, media_rules }
}

fn parse_rule_list(input: &str, rules: &mut Vec<Rule>, media_rules: &mut Vec<MediaRule>) {
    let bytes = input.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }

        let prelude_start = i;
        let Some(open_brace) = find_top_level_char(input, i, b'{') else {
            break;
        };
        let prelude = input[prelude_start..open_brace].trim();
        let Some(close_brace) = find_matching_brace_aware(input, open_brace + 1) else {
            break;
        };
        let body = &input[open_brace + 1..close_brace];
        i = close_brace + 1;

        if prelude.starts_with("@media") {
            let query = prelude.trim_start_matches("@media").trim().to_string();
            let mut sub_rules = Vec::new();
            let mut sub_media = Vec::new();
            parse_rule_list(body, &mut sub_rules, &mut sub_media);
            if !sub_rules.is_empty() {
                media_rules.push(MediaRule {
                    query,
                    rules: sub_rules,
                });
            }
            continue;
        }

        if prelude.starts_with('@') {
            continue;
        }

        let selectors = split_top_level(prelude, b',')
            .into_iter()
            .filter_map(|s| parse_selector(s.trim()))
            .collect::<Vec<_>>();
        let declarations = parse_declarations(body);

        if !selectors.is_empty() && !declarations.is_empty() {
            rules.push(Rule {
                selectors,
                declarations,
            });
        }
    }
}

pub fn parse_declarations(input: &str) -> Vec<Declaration> {
    let mut out = Vec::new();
    for item in split_top_level(input, b';') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let Some((name, val)) = item.split_once(':') else {
            continue;
        };
        let name = name.trim();
        let prop_name = if name.starts_with("--") {
            name.to_string()
        } else {
            name.to_ascii_lowercase()
        };
        let mut val = val.trim().to_string();
        let mut important = false;
        if let Some(idx) = val.to_ascii_lowercase().rfind("!important") {
            important = true;
            val = val[..idx].trim().to_string();
        }
        if !prop_name.is_empty() && !val.is_empty() {
            out.push(Declaration {
                name: prop_name,
                value: val,
                important,
            });
        }
    }
    out
}

pub fn parse_selector(input: &str) -> Option<Selector> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut bracket_depth = 0usize;
    let mut paren_depth = 0usize;

    for ch in input.chars() {
        match ch {
            '[' => {
                bracket_depth += 1;
                cur.push(ch);
            }
            ']' => {
                bracket_depth = bracket_depth.saturating_sub(1);
                cur.push(ch);
            }
            '(' => {
                paren_depth += 1;
                cur.push(ch);
            }
            ')' => {
                paren_depth = paren_depth.saturating_sub(1);
                cur.push(ch);
            }
            '>' | '+' | '~' if bracket_depth == 0 && paren_depth == 0 => {
                if !cur.trim().is_empty() {
                    tokens.push(cur.trim().to_string());
                    cur.clear();
                }
                tokens.push(ch.to_string());
            }
            c if c.is_whitespace() && bracket_depth == 0 && paren_depth == 0 => {
                if !cur.trim().is_empty() {
                    tokens.push(cur.trim().to_string());
                    cur.clear();
                }
            }
            _ => cur.push(ch),
        }
    }
    if !cur.trim().is_empty() {
        tokens.push(cur.trim().to_string());
    }
    if tokens.is_empty() {
        return None;
    }

    let mut parts = Vec::new();
    let mut pending_comb: Option<Combinator> = None;

    for tok in tokens {
        match tok.as_str() {
            ">" => {
                pending_comb = Some(Combinator::Child);
                continue;
            }
            "+" => {
                pending_comb = Some(Combinator::AdjacentSibling);
                continue;
            }
            "~" => {
                pending_comb = Some(Combinator::GeneralSibling);
                continue;
            }
            _ => {}
        }
        let simple = parse_simple_selector(&tok)?;
        let comb = if parts.is_empty() {
            None
        } else {
            Some(pending_comb.take().unwrap_or(Combinator::Descendant))
        };
        parts.push((comb, simple));
    }

    Some(Selector { parts })
}

fn parse_simple_selector(tok: &str) -> Option<SimpleSelector> {
    if tok.is_empty() {
        return None;
    }
    let mut sel = SimpleSelector {
        tag: None,
        id: None,
        classes: Vec::new(),
        attrs: Vec::new(),
        pseudos: Vec::new(),
    };

    let bytes = tok.as_bytes();
    let mut i = 0;

    if !matches!(bytes[0], b'#' | b'.' | b'[' | b':') {
        while i < bytes.len() && !matches!(bytes[i], b'#' | b'.' | b'[' | b':') {
            i += 1;
        }
        sel.tag = Some(tok[..i].to_ascii_lowercase());
    }

    while i < bytes.len() {
        match bytes[i] {
            b'#' => {
                i += 1;
                let start = i;
                while i < bytes.len() && !matches!(bytes[i], b'#' | b'.' | b'[' | b':') {
                    i += 1;
                }
                sel.id = Some(tok[start..i].to_string());
            }
            b'.' => {
                i += 1;
                let start = i;
                while i < bytes.len() && !matches!(bytes[i], b'#' | b'.' | b'[' | b':') {
                    i += 1;
                }
                sel.classes.push(tok[start..i].to_string());
            }
            b':' => {
                i += 1;
                if i < bytes.len() && bytes[i] == b':' {
                    i += 1;
                }
                let start = i;
                let mut paren = 0usize;
                while i < bytes.len() {
                    if bytes[i] == b'(' {
                        paren += 1;
                    } else if bytes[i] == b')' {
                        paren = paren.saturating_sub(1);
                    } else if paren == 0 && matches!(bytes[i], b'#' | b'.' | b'[' | b':') {
                        break;
                    }
                    i += 1;
                }
                sel.pseudos.push(tok[start..i].to_ascii_lowercase());
            }
            b'[' => {
                i += 1;
                let start = i;
                while i < bytes.len() && bytes[i] != b']' {
                    i += 1;
                }
                let inside = &tok[start..i];
                if i < bytes.len() {
                    i += 1;
                }
                if let Some(attr_sel) = parse_attr_selector(inside) {
                    sel.attrs.push(attr_sel);
                }
            }
            _ => i += 1,
        }
    }

    Some(sel)
}

fn parse_attr_selector(inside: &str) -> Option<AttrSelector> {
    let trimmed = inside.trim();
    if trimmed.is_empty() {
        return None;
    }
    let ops = [
        ("~=", AttrOp::Includes),
        ("|=", AttrOp::DashMatch),
        ("^=", AttrOp::Prefix),
        ("$=", AttrOp::Suffix),
        ("*=", AttrOp::Substring),
        ("=", AttrOp::Exact),
    ];
    for (sym, op) in ops {
        if let Some((k, v)) = trimmed.split_once(sym) {
            let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
            return Some(AttrSelector {
                name: k.trim().to_ascii_lowercase(),
                op,
                value: Some(val),
            });
        }
    }
    Some(AttrSelector {
        name: trimmed.to_ascii_lowercase(),
        op: AttrOp::Exists,
        value: None,
    })
}

fn find_top_level_char(input: &str, start: usize, target: u8) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut i = start;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == target {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn find_matching_brace_aware(input: &str, start: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut i = start;
    let mut depth = 1usize;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'{' {
            depth += 1;
        } else if b == b'}' {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

pub(crate) fn split_top_level(input: &str, sep: u8) -> Vec<&str> {
    let bytes = input.as_bytes();
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut quote: Option<u8> = None;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'(' {
            paren += 1;
        } else if b == b')' {
            paren = paren.saturating_sub(1);
        } else if b == b'[' {
            bracket += 1;
        } else if b == b']' {
            bracket = bracket.saturating_sub(1);
        } else if b == sep && paren == 0 && bracket == 0 {
            out.push(&input[start..i]);
            start = i + 1;
        }
        i += 1;
    }
    if start <= input.len() {
        out.push(&input[start..]);
    }
    out
}

fn strip_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        if let Some(end) = rest[start + 2..].find("*/") {
            rest = &rest[start + 2 + end + 2..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}
