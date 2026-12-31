// Copyright 2026 the Resvg Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::HashMap;

use simplecss::Declaration;

// simplecss stops at a property starting with "--" or the first ')' of a
// nested function. Give it a same-length copy with those tokens hidden,
// then read declaration names and values from the original source.
pub(super) struct CssText<'a> {
    original: &'a str,
    masked: Option<String>,
}

impl<'a> CssText<'a> {
    pub(super) fn new(text: &'a str) -> Self {
        let mut result = Self {
            original: text,
            masked: None,
        };
        if !text.contains("--") {
            return result;
        }

        let mut bytes = text.as_bytes().to_vec();
        let mut start = true;
        let mut depth = 0usize;
        let mut in_var = false;
        let mut quote = None;
        let mut i = 0;
        while i < bytes.len() {
            let c = bytes[i];
            if c == b'\\' {
                i += 2;
                continue;
            }
            if let Some(q) = quote {
                if c == q {
                    quote = None;
                }
            } else if bytes[i..].starts_with(b"/*") {
                let Some(end) = text[i + 2..].find("*/") else {
                    break;
                };
                i += end + 4;
                continue;
            } else if !c.is_ascii_whitespace() {
                match c {
                    b'\'' | b'"' => quote = Some(c),
                    b'-' if start && bytes[i..].starts_with(b"--") => bytes[i] = b'_',
                    b'(' => {
                        if depth == 0 {
                            in_var = bytes[..i].ends_with(b"var");
                        }
                        depth += 1;
                    }
                    b')' if depth > 0 => {
                        depth -= 1;
                        if in_var && depth > 0 {
                            bytes[i] = b'_';
                        }
                    }
                    _ => {}
                }
                start = depth == 0 && matches!(c, b'{' | b';');
            }
            i += 1;
        }

        // Only ASCII bytes were replaced with ASCII.
        if bytes != text.as_bytes() {
            result.masked = Some(String::from_utf8(bytes).unwrap());
        }
        result
    }

    pub(super) fn parse(&self) -> simplecss::StyleSheet<'_> {
        let Some(masked) = self.masked.as_deref() else {
            return simplecss::StyleSheet::parse(self.original);
        };
        let mut sheet = simplecss::StyleSheet::parse(masked);
        for rule in &mut sheet.rules {
            for declaration in &mut rule.declarations {
                *declaration = self.restore(masked, *declaration);
            }
        }
        sheet
    }

    pub(super) fn for_each_declaration(&self, mut f: impl FnMut(Declaration<'a>)) {
        if let Some(masked) = self.masked.as_deref() {
            for declaration in simplecss::DeclarationTokenizer::from(masked) {
                f(self.restore(masked, declaration));
            }
        } else {
            simplecss::DeclarationTokenizer::from(self.original).for_each(f);
        }
    }

    fn restore(&self, masked: &str, d: Declaration<'_>) -> Declaration<'a> {
        // Both slices are borrowed from this masked string by simplecss.
        let restore = |s: &str| {
            let start = s.as_ptr().addr() - masked.as_ptr().addr();
            &self.original[start..start + s.len()]
        };
        Declaration {
            name: restore(d.name),
            value: restore(d.value),
            important: d.important,
        }
    }
}

#[derive(Default)]
pub(super) struct Variables {
    // Only elements declaring a custom property need a scope.
    scopes: Vec<Scope>,
}

struct Scope {
    depth: usize,
    properties: HashMap<String, (String, bool)>,
}

impl Variables {
    pub(super) fn insert(&mut self, depth: usize, d: &Declaration) {
        if self.scopes.last().is_none_or(|scope| scope.depth != depth) {
            self.scopes.push(Scope {
                depth,
                properties: HashMap::new(),
            });
        }
        let properties = &mut self.scopes.last_mut().unwrap().properties;
        if properties
            .get(d.name)
            .is_none_or(|(_, important)| !important || d.important)
        {
            properties.insert(d.name.to_string(), (d.value.to_string(), d.important));
        }
    }

    pub(super) fn pop(&mut self, depth: usize) {
        if self.scopes.last().is_some_and(|scope| scope.depth == depth) {
            self.scopes.pop();
        }
    }

    fn lookup(&self, name: &str, count: usize) -> Option<(usize, &str)> {
        for (index, scope) in self.scopes[..count].iter().enumerate().rev() {
            if let Some((value, _)) = scope.properties.get(name) {
                match value.as_str() {
                    "inherit" | "unset" => continue,
                    "initial" => return None,
                    // Resolve aliases where they were declared, before a
                    // child can override their dependencies.
                    value => return Some((index + 1, value)),
                }
            }
        }
        None
    }

    pub(super) fn paint<'a>(&'a self, mut value: &'a str) -> Option<&'a str> {
        // Only follow whole-value references. Bound work without expanding
        // strings or recursing on untrusted input.
        let mut count = self.scopes.len();
        let mut chain: Vec<(&str, usize, Option<&str>)> = Vec::new();
        for _ in 0..64 {
            let Some(args) = value.strip_prefix("var(") else {
                return Some(value);
            };
            let args = args.strip_suffix(')')?;
            let (name, fallback) = match args.split_once(',') {
                Some((name, fallback)) => (name.trim(), Some(fallback.trim())),
                None => (args.trim(), None),
            };
            if !name.starts_with("--") || name.len() == 2 {
                return None;
            }

            if let Some((origin, next)) = self.lookup(name, count) {
                if let Some(i) = chain.iter().position(|(v, _, _)| std::ptr::eq(*v, next)) {
                    // The cycle invalidates every property in it. Resume at
                    // the fallback of the reference that entered the cycle.
                    chain.truncate(i + 1);
                } else {
                    chain.push((next, count, fallback));
                    count = origin;
                    value = next;
                    continue;
                }
            } else if let Some(fallback) = fallback {
                value = fallback;
                continue;
            }

            loop {
                let (_, scope, fallback) = chain.pop()?;
                if let Some(fallback) = fallback {
                    count = scope;
                    value = fallback;
                    break;
                }
            }
        }
        None
    }
}
