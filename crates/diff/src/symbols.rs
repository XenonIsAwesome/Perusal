//! Tree-sitter symbol extraction, symbol-level diffing and import extraction. UI-free.
use std::collections::{HashMap, HashSet};

use regex::Regex;
use tree_sitter::{Node, Parser};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SymbolKind {
    Function,
    Struct,
    Enum,
    Trait,
    Impl,
    Class,
    Interface,
    Module,
    Type,
    Const,
}

impl SymbolKind {
    pub fn badge(self) -> &'static str {
        match self {
            SymbolKind::Function => "fn",
            SymbolKind::Struct => "struct",
            SymbolKind::Enum => "enum",
            SymbolKind::Trait => "trait",
            SymbolKind::Impl => "impl",
            SymbolKind::Class => "class",
            SymbolKind::Interface => "iface",
            SymbolKind::Module => "mod",
            SymbolKind::Type => "type",
            SymbolKind::Const => "const",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PartStatus {
    Unchanged,
    Added,
    Modified,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub kind: SymbolKind,
    pub start_line: u32,
    pub end_line: u32,
    pub calls: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffSymbol {
    pub name: String,
    pub kind: SymbolKind,
    pub status: PartStatus,
    pub old_lines: Option<(u32, u32)>,
    pub new_lines: Option<(u32, u32)>,
    pub calls: Vec<String>,
}

fn node_text<'a>(node: Node<'_>, src: &'a str) -> &'a str {
    src.get(node.start_byte()..node.end_byte()).unwrap_or("").trim()
}

fn qualify(prefix: Option<&str>, name: &str) -> String {
    match prefix {
        Some(p) if !p.is_empty() => format!("{p}::{name}"),
        _ => name.to_string(),
    }
}

fn last_ident(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('!');
    let s = trimmed
        .rsplit("::")
        .next()
        .unwrap_or(trimmed)
        .rsplit('.')
        .next()
        .unwrap_or(trimmed);
    s.trim().to_string()
}

fn collect_calls(node: Node<'_>, src: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut cur = node.walk();
    'walk: loop {
        let n = cur.node();
        let k = n.kind();
        let callee_raw = match k {
            "call_expression" | "call" => n
                .child_by_field_name("function")
                .map(|c| node_text(c, src)),
            "method_invocation" => n.child_by_field_name("name").map(|c| node_text(c, src)),
            "macro_invocation" => n.child_by_field_name("macro").map(|c| node_text(c, src)),
            _ => None,
        };
        if let Some(raw) = callee_raw {
            let name = last_ident(raw);
            if !name.is_empty()
                && name
                    .chars()
                    .next()
                    .map(|c| c.is_ascii_alphabetic() || c == '_')
                    .unwrap_or(false)
                && seen.insert(name.clone())
            {
                out.push(name);
            }
        }
        if n.child_count() > 0 && cur.goto_first_child() {
            continue;
        }
        loop {
            if cur.goto_next_sibling() {
                continue 'walk;
            }
            if !cur.goto_parent() || cur.node().id() == node.id() {
                break 'walk;
            }
        }
    }
    out
}

fn extract_cpp_func_name(declarator: Node<'_>, src: &str) -> Option<String> {
    let mut cur = declarator;
    loop {
        match cur.kind() {
            "function_declarator" | "pointer_declarator" | "reference_declarator" | "parenthesized_declarator" => {
                if let Some(inner) = cur.child_by_field_name("declarator") {
                    cur = inner;
                } else {
                    break;
                }
            }
            "identifier" | "field_identifier" | "qualified_identifier" | "destructor_name" | "operator_name" => {
                let s = node_text(cur, src);
                return (!s.is_empty()).then(|| s.to_string());
            }
            _ => {
                if let Some(n) = cur.child_by_field_name("name") {
                    let s = node_text(n, src);
                    return (!s.is_empty()).then(|| s.to_string());
                }
                break;
            }
        }
    }
    None
}

fn push_sym(out: &mut Vec<Symbol>, node: Node<'_>, src: &str, name: String, kind: SymbolKind) {
    if name.is_empty() {
        return;
    }
    let start_line = node.start_position().row as u32 + 1;
    let end_line = node.end_position().row as u32 + 1;
    let calls = if matches!(kind, SymbolKind::Function | SymbolKind::Impl | SymbolKind::Class) {
        collect_calls(node, src)
    } else {
        Vec::new()
    };
    out.push(Symbol {
        name,
        kind,
        start_line,
        end_line,
        calls,
    });
}

fn walk_rust_body(body: Node<'_>, src: &str, prefix: Option<&str>, out: &mut Vec<Symbol>) {
    let mut cur = body.walk();
    if !cur.goto_first_child() {
        return;
    }
    loop {
        let n = cur.node();
        match n.kind() {
            "function_item" => {
                if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                    push_sym(out, n, src, qualify(prefix, name), SymbolKind::Function);
                }
            }
            "struct_item" => {
                if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                    push_sym(out, n, src, qualify(prefix, name), SymbolKind::Struct);
                }
            }
            "enum_item" => {
                if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                    push_sym(out, n, src, qualify(prefix, name), SymbolKind::Enum);
                }
            }
            "trait_item" => {
                if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                    let q = qualify(prefix, name);
                    push_sym(out, n, src, q.clone(), SymbolKind::Trait);
                    if let Some(b) = n.child_by_field_name("body") {
                        walk_rust_body(b, src, Some(&q), out);
                    }
                }
            }
            "impl_item" => {
                let ty = n.child_by_field_name("type").map(|c| node_text(c, src)).unwrap_or("");
                let tr = n.child_by_field_name("trait").map(|c| node_text(c, src));
                let impl_label = match tr {
                    Some(t) => format!("{t} for {ty}"),
                    None => ty.to_string(),
                };
                if !ty.is_empty() {
                    let prefix_name = ty.split('<').next().unwrap_or(ty).trim();
                    let has_methods = n
                        .child_by_field_name("body")
                        .map(|b| {
                            let mut c = b.walk();
                            let mut found = false;
                            if c.goto_first_child() {
                                loop {
                                    if c.node().kind() == "function_item" {
                                        found = true;
                                        break;
                                    }
                                    if !c.goto_next_sibling() {
                                        break;
                                    }
                                }
                            }
                            found
                        })
                        .unwrap_or(false);
                    if has_methods {
                        if let Some(b) = n.child_by_field_name("body") {
                            walk_rust_body(b, src, Some(prefix_name), out);
                        }
                    } else {
                        push_sym(out, n, src, impl_label, SymbolKind::Impl);
                    }
                }
            }
            "mod_item" => {
                if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                    let q = qualify(prefix, name);
                    push_sym(out, n, src, q.clone(), SymbolKind::Module);
                    // Only descend into inline mod blocks that aren't test modules? No, include inline mods so edits inside are visible.
                    if let Some(b) = n.child_by_field_name("body") {
                        walk_rust_body(b, src, Some(&q), out);
                    }
                }
            }
            "type_item" => {
                if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                    push_sym(out, n, src, qualify(prefix, name), SymbolKind::Type);
                }
            }
            _ => {}
        }
        if !cur.goto_next_sibling() {
            break;
        }
    }
}

fn walk_python(body: Node<'_>, src: &str, prefix: Option<&str>, out: &mut Vec<Symbol>) {
    let mut cur = body.walk();
    if !cur.goto_first_child() {
        return;
    }
    loop {
        let n = cur.node();
        match n.kind() {
            "function_definition" | "async_function_definition" => {
                if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                    push_sym(out, n, src, qualify(prefix, name), SymbolKind::Function);
                }
            }
            "class_definition" => {
                if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                    let q = qualify(prefix, name);
                    push_sym(out, n, src, q.clone(), SymbolKind::Class);
                    if let Some(b) = n.child_by_field_name("body") {
                        walk_python(b, src, Some(&q), out);
                    }
                }
            }
            "decorated_definition" => {
                if let Some(def) = n.child_by_field_name("definition") {
                    match def.kind() {
                        "function_definition" | "async_function_definition" => {
                            if let Some(name) = def.child_by_field_name("name").map(|c| node_text(c, src)) {
                                push_sym(out, n, src, qualify(prefix, name), SymbolKind::Function);
                            }
                        }
                        "class_definition" => {
                            if let Some(name) = def.child_by_field_name("name").map(|c| node_text(c, src)) {
                                let q = qualify(prefix, name);
                                push_sym(out, n, src, q.clone(), SymbolKind::Class);
                                if let Some(b) = def.child_by_field_name("body") {
                                    walk_python(b, src, Some(&q), out);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        if !cur.goto_next_sibling() {
            break;
        }
    }
}

fn walk_js_ts(body: Node<'_>, src: &str, prefix: Option<&str>, out: &mut Vec<Symbol>) {
    let mut cur = body.walk();
    if !cur.goto_first_child() {
        return;
    }
    loop {
        let n = cur.node();
        handle_js_ts_node(n, src, prefix, out);
        if !cur.goto_next_sibling() {
            break;
        }
    }
}

fn handle_js_ts_node(n: Node<'_>, src: &str, prefix: Option<&str>, out: &mut Vec<Symbol>) {
    match n.kind() {
        "export_statement" => {
            if let Some(decl) = n.child_by_field_name("declaration") {
                handle_js_ts_node(decl, src, prefix, out);
            }
        }
        "function_declaration" | "generator_function_declaration" => {
            if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                push_sym(out, n, src, qualify(prefix, name), SymbolKind::Function);
            }
        }
        "method_definition" => {
            if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                push_sym(out, n, src, qualify(prefix, name), SymbolKind::Function);
            }
        }
        "class_declaration" => {
            if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                let q = qualify(prefix, name);
                push_sym(out, n, src, q.clone(), SymbolKind::Class);
                if let Some(b) = n.child_by_field_name("body") {
                    walk_js_ts(b, src, Some(&q), out);
                }
            }
        }
        "interface_declaration" => {
            if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                let q = qualify(prefix, name);
                push_sym(out, n, src, q, SymbolKind::Interface);
            }
        }
        "type_alias_declaration" => {
            if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                push_sym(out, n, src, qualify(prefix, name), SymbolKind::Type);
            }
        }
        "lexical_declaration" | "variable_declaration" if prefix.is_none() => {
            let mut cur = n.walk();
            if cur.goto_first_child() {
                loop {
                    let c = cur.node();
                    if c.kind() == "variable_declarator" {
                        if let (Some(name_n), Some(val_n)) =
                            (c.child_by_field_name("name"), c.child_by_field_name("value"))
                        {
                            if matches!(val_n.kind(), "arrow_function" | "function_expression" | "function") {
                                let name = node_text(name_n, src);
                                push_sym(out, n, src, name.to_string(), SymbolKind::Function);
                            }
                        }
                    }
                    if !cur.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
        _ => {}
    }
}

fn walk_go(root: Node<'_>, src: &str, out: &mut Vec<Symbol>) {
    let mut cur = root.walk();
    if !cur.goto_first_child() {
        return;
    }
    loop {
        let n = cur.node();
        match n.kind() {
            "function_declaration" => {
                if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                    push_sym(out, n, src, name.to_string(), SymbolKind::Function);
                }
            }
            "method_declaration" => {
                let recv = n
                    .child_by_field_name("receiver")
                    .map(|r| {
                        let raw = node_text(r, src);
                        raw.trim_matches(|c| c == '(' || c == ')')
                            .split_whitespace()
                            .last()
                            .unwrap_or("")
                            .trim_start_matches('*')
                    })
                    .unwrap_or("");
                if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                    let q = if recv.is_empty() {
                        name.to_string()
                    } else {
                        format!("{recv}::{name}")
                    };
                    push_sym(out, n, src, q, SymbolKind::Function);
                }
            }
            "type_declaration" => {
                let mut tc = n.walk();
                if tc.goto_first_child() {
                    loop {
                        let spec = tc.node();
                        if spec.kind() == "type_spec" {
                            if let Some(name) = spec.child_by_field_name("name").map(|c| node_text(c, src)) {
                                let kind = spec
                                    .child_by_field_name("type")
                                    .map(|t| match t.kind() {
                                        "struct_type" => SymbolKind::Struct,
                                        "interface_type" => SymbolKind::Interface,
                                        _ => SymbolKind::Type,
                                    })
                                    .unwrap_or(SymbolKind::Type);
                                push_sym(out, spec, src, name.to_string(), kind);
                            }
                        }
                        if !tc.goto_next_sibling() {
                            break;
                        }
                    }
                }
            }
            _ => {}
        }
        if !cur.goto_next_sibling() {
            break;
        }
    }
}

fn walk_c_cpp(body: Node<'_>, src: &str, prefix: Option<&str>, out: &mut Vec<Symbol>) {
    let mut cur = body.walk();
    if !cur.goto_first_child() {
        return;
    }
    loop {
        let n = cur.node();
        match n.kind() {
            "function_definition" => {
                if let Some(decl) = n.child_by_field_name("declarator") {
                    if let Some(name) = extract_cpp_func_name(decl, src) {
                        push_sym(out, n, src, qualify(prefix, &name), SymbolKind::Function);
                    }
                }
            }
            "struct_specifier" => {
                if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                    let q = qualify(prefix, name);
                    push_sym(out, n, src, q.clone(), SymbolKind::Struct);
                    if let Some(b) = n.child_by_field_name("body") {
                        walk_c_cpp(b, src, Some(&q), out);
                    }
                }
            }
            "class_specifier" => {
                if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                    let q = qualify(prefix, name);
                    push_sym(out, n, src, q.clone(), SymbolKind::Class);
                    if let Some(b) = n.child_by_field_name("body") {
                        walk_c_cpp(b, src, Some(&q), out);
                    }
                }
            }
            "enum_specifier" => {
                if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                    push_sym(out, n, src, qualify(prefix, name), SymbolKind::Enum);
                }
            }
            "namespace_definition" => {
                let name = n.child_by_field_name("name").map(|c| node_text(c, src)).unwrap_or("");
                let q = if name.is_empty() {
                    prefix.map(String::from)
                } else {
                    Some(qualify(prefix, name))
                };
                if let Some(b) = n.child_by_field_name("body") {
                    walk_c_cpp(b, src, q.as_deref(), out);
                }
            }
            _ => {}
        }
        if !cur.goto_next_sibling() {
            break;
        }
    }
}

fn walk_java(body: Node<'_>, src: &str, prefix: Option<&str>, out: &mut Vec<Symbol>) {
    let mut cur = body.walk();
    if !cur.goto_first_child() {
        return;
    }
    loop {
        let n = cur.node();
        match n.kind() {
            "class_declaration" => {
                if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                    let q = qualify(prefix, name);
                    push_sym(out, n, src, q.clone(), SymbolKind::Class);
                    if let Some(b) = n.child_by_field_name("body") {
                        walk_java(b, src, Some(&q), out);
                    }
                }
            }
            "interface_declaration" => {
                if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                    let q = qualify(prefix, name);
                    push_sym(out, n, src, q.clone(), SymbolKind::Interface);
                    if let Some(b) = n.child_by_field_name("body") {
                        walk_java(b, src, Some(&q), out);
                    }
                }
            }
            "enum_declaration" => {
                if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                    push_sym(out, n, src, qualify(prefix, name), SymbolKind::Enum);
                }
            }
            "method_declaration" | "constructor_declaration" => {
                if let Some(name) = n.child_by_field_name("name").map(|c| node_text(c, src)) {
                    push_sym(out, n, src, qualify(prefix, name), SymbolKind::Function);
                }
            }
            _ => {}
        }
        if !cur.goto_next_sibling() {
            break;
        }
    }
}

fn extract_generic(src: &str) -> Vec<Symbol> {
    let re = Regex::new(
        r"^\s*(?:pub(?:\([^)]*\))?\s+|export\s+|async\s+|static\s+|private\s+|public\s+|protected\s+)*(fn|def|function|func|class|struct|interface|trait|enum)\s+([A-Za-z_][A-Za-z0-9_]*)",
    )
    .expect("valid symbol regex");
    let lines: Vec<&str> = src.lines().collect();
    let mut hits: Vec<(usize, String, SymbolKind)> = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        if let Some(caps) = re.captures(line) {
            let kw = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let name = caps.get(2).map(|m| m.as_str()).unwrap_or("").to_string();
            let kind = match kw {
                "fn" | "def" | "function" | "func" => SymbolKind::Function,
                "class" => SymbolKind::Class,
                "struct" => SymbolKind::Struct,
                "interface" => SymbolKind::Interface,
                "trait" => SymbolKind::Trait,
                "enum" => SymbolKind::Enum,
                _ => SymbolKind::Function,
            };
            hits.push((idx + 1, name, kind));
        }
    }
    let total_lines = lines.len().max(1) as u32;
    hits.iter()
        .enumerate()
        .map(|(i, (start, name, kind))| {
            let end = hits
                .get(i + 1)
                .map(|(next_start, _, _)| (*next_start as u32).saturating_sub(1).max(*start as u32))
                .unwrap_or(total_lines);
            Symbol {
                name: name.clone(),
                kind: *kind,
                start_line: *start as u32,
                end_line: end,
                calls: Vec::new(),
            }
        })
        .collect()
}

/// Extracts top-level declarations (and methods inside impls/classes/interfaces) with 1-based inclusive line ranges.
pub fn extract_symbols(lang: &str, src: &str) -> Vec<Symbol> {
    if lang.is_empty() || src.is_empty() {
        return Vec::new();
    }
    let Some(ts_lang) = crate::text::ts_language(lang) else {
        return extract_generic(src);
    };
    let mut parser = Parser::new();
    if parser.set_language(&ts_lang).is_err() {
        return Vec::new();
    }
    let Some(tree) = parser.parse(src, None) else {
        return Vec::new();
    };
    let root = tree.root_node();
    let mut out = Vec::new();
    match lang {
        "rust" => walk_rust_body(root, src, None, &mut out),
        "python" => walk_python(root, src, None, &mut out),
        "javascript" | "typescript" | "tsx" => walk_js_ts(root, src, None, &mut out),
        "go" => walk_go(root, src, &mut out),
        "c" | "cpp" => walk_c_cpp(root, src, None, &mut out),
        "java" => walk_java(root, src, None, &mut out),
        _ => return Vec::new(),
    }
    out
}

fn line_slice(lines: &[&str], start_line: u32, end_line: u32) -> String {
    let lo = start_line.saturating_sub(1) as usize;
    let hi = (end_line as usize).min(lines.len());
    if lo >= hi {
        String::new()
    } else {
        lines[lo..hi].join("\n")
    }
}

/// Compares symbols between `old` and `new` source text of a file.
pub fn diff_symbols(lang: &str, old: &str, new: &str) -> Vec<DiffSymbol> {
    let old_syms = extract_symbols(lang, old);
    let new_syms = extract_symbols(lang, new);
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();

    let mut old_counts: HashMap<(SymbolKind, String), usize> = HashMap::new();
    let mut old_map: HashMap<(SymbolKind, String, usize), &Symbol> = HashMap::new();
    for s in &old_syms {
        let idx = old_counts.entry((s.kind, s.name.clone())).or_insert(0);
        old_map.insert((s.kind, s.name.clone(), *idx), s);
        *idx += 1;
    }

    let mut new_counts: HashMap<(SymbolKind, String), usize> = HashMap::new();
    let mut matched_old: HashSet<(SymbolKind, String, usize)> = HashSet::new();
    let mut out: Vec<(u32, usize, DiffSymbol)> = Vec::new();

    for (order, ns) in new_syms.iter().enumerate() {
        let idx = new_counts.entry((ns.kind, ns.name.clone())).or_insert(0);
        let key = (ns.kind, ns.name.clone(), *idx);
        *idx += 1;

        if let Some(os) = old_map.get(&key) {
            matched_old.insert(key);
            let old_text = line_slice(&old_lines, os.start_line, os.end_line);
            let new_text = line_slice(&new_lines, ns.start_line, ns.end_line);
            let status = if old_text == new_text {
                PartStatus::Unchanged
            } else {
                PartStatus::Modified
            };
            out.push((
                ns.start_line,
                order,
                DiffSymbol {
                    name: ns.name.clone(),
                    kind: ns.kind,
                    status,
                    old_lines: Some((os.start_line, os.end_line)),
                    new_lines: Some((ns.start_line, ns.end_line)),
                    calls: ns.calls.clone(),
                },
            ));
        } else {
            out.push((
                ns.start_line,
                order,
                DiffSymbol {
                    name: ns.name.clone(),
                    kind: ns.kind,
                    status: PartStatus::Added,
                    old_lines: None,
                    new_lines: Some((ns.start_line, ns.end_line)),
                    calls: ns.calls.clone(),
                },
            ));
        }
    }

    let mut rem_counts: HashMap<(SymbolKind, String), usize> = HashMap::new();
    let base_order = new_syms.len();
    for (i, os) in old_syms.iter().enumerate() {
        let idx = rem_counts.entry((os.kind, os.name.clone())).or_insert(0);
        let key = (os.kind, os.name.clone(), *idx);
        *idx += 1;
        if !matched_old.contains(&key) {
            out.push((
                os.start_line,
                base_order + i,
                DiffSymbol {
                    name: os.name.clone(),
                    kind: os.kind,
                    status: PartStatus::Removed,
                    old_lines: Some((os.start_line, os.end_line)),
                    new_lines: None,
                    calls: os.calls.clone(),
                },
            ));
        }
    }

    out.sort_by_key(|(line, order, _)| (*line, *order));
    out.into_iter().map(|(_, _, d)| d).collect()
}

fn push_unique(out: &mut Vec<String>, seen: &mut HashSet<String>, val: String) {
    let v = val.trim();
    if !v.is_empty() && seen.insert(v.to_string()) {
        out.push(v.to_string());
    }
}

fn extract_cargo_deps(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut in_deps = false;
    for raw_line in src.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            let section = rest.split(']').next().unwrap_or("").trim();
            in_deps = matches!(
                section,
                "dependencies" | "dev-dependencies" | "build-dependencies" | "workspace.dependencies"
            ) || section.ends_with(".dependencies")
                || section.ends_with(".dev-dependencies")
                || section.ends_with(".build-dependencies");
            continue;
        }
        if in_deps {
            if let Some((k, _)) = line.split_once('=') {
                let name = k.trim().trim_matches('"').trim_matches('\'');
                if !name.is_empty() {
                    push_unique(&mut out, &mut seen, name.to_string());
                }
            }
        }
    }
    out
}

fn extract_package_json_deps(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let re_key = Regex::new(r#"^\s*"([^"]+)"\s*:"#).expect("valid json key regex");
    let mut in_deps = false;
    let mut depth: i32 = 0;
    for line in src.lines() {
        let t = line.trim();
        if !in_deps {
            if (t.starts_with("\"dependencies\"")
                || t.starts_with("\"devDependencies\"")
                || t.starts_with("\"peerDependencies\""))
                && t.contains('{')
            {
                in_deps = true;
                depth = 1;
            }
            continue;
        }
        if depth == 1 {
            if let Some(caps) = re_key.captures(line) {
                if let Some(m) = caps.get(1) {
                    push_unique(&mut out, &mut seen, m.as_str().to_string());
                }
            }
        }
        for ch in t.chars() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth <= 0 {
                        in_deps = false;
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// Extracts raw import / dependency targets from a manifest or source file.
pub fn extract_imports(path: &str, lang: &str, src: &str) -> Vec<String> {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    if file_name == "Cargo.toml" {
        return extract_cargo_deps(src);
    }
    if file_name == "package.json" {
        return extract_package_json_deps(src);
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    match lang {
        "rust" => {
            let re_use = Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?use\s+([A-Za-z_][A-Za-z0-9_]*(?:::[A-Za-z_][A-Za-z0-9_]*)*)").unwrap();
            let re_mod = Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;").unwrap();
            for line in src.lines() {
                if let Some(c) = re_use.captures(line) {
                    push_unique(&mut out, &mut seen, c[1].to_string());
                } else if let Some(c) = re_mod.captures(line) {
                    push_unique(&mut out, &mut seen, format!("mod::{}", &c[1]));
                }
            }
        }
        "javascript" | "typescript" | "tsx" => {
            let re_from = Regex::new(r#"(?:from|import)\s+['"]([^'"]+)['"]"#).unwrap();
            let re_req = Regex::new(r#"require\(\s*['"]([^'"]+)['"]\s*\)"#).unwrap();
            for line in src.lines() {
                for c in re_from.captures_iter(line) {
                    push_unique(&mut out, &mut seen, c[1].to_string());
                }
                for c in re_req.captures_iter(line) {
                    push_unique(&mut out, &mut seen, c[1].to_string());
                }
            }
        }
        "python" => {
            let re_from = Regex::new(r"^\s*from\s+(\.*[A-Za-z_][A-Za-z0-9_.]*)\s+import\b").unwrap();
            let re_imp = Regex::new(r"^\s*import\s+([A-Za-z_][A-Za-z0-9_.]*)").unwrap();
            for line in src.lines() {
                if let Some(c) = re_from.captures(line) {
                    push_unique(&mut out, &mut seen, c[1].to_string());
                } else if let Some(c) = re_imp.captures(line) {
                    push_unique(&mut out, &mut seen, c[1].to_string());
                }
            }
        }
        "go" => {
            let re_single = Regex::new(r#"^\s*import\s+(?:[A-Za-z_.]+\s+)?"([^"]+)""#).unwrap();
            let re_block_item = Regex::new(r#"^\s*(?:[A-Za-z_.]+\s+)?"([^"]+)""#).unwrap();
            let mut in_block = false;
            for line in src.lines() {
                let t = line.trim();
                if in_block {
                    if t.starts_with(')') {
                        in_block = false;
                    } else if let Some(c) = re_block_item.captures(line) {
                        push_unique(&mut out, &mut seen, c[1].to_string());
                    }
                } else if t.starts_with("import (") || t == "import(" {
                    in_block = true;
                } else if let Some(c) = re_single.captures(line) {
                    push_unique(&mut out, &mut seen, c[1].to_string());
                }
            }
        }
        "c" | "cpp" => {
            let re_inc = Regex::new(r#"^\s*#\s*include\s+"([^"]+)""#).unwrap();
            for line in src.lines() {
                if let Some(c) = re_inc.captures(line) {
                    push_unique(&mut out, &mut seen, c[1].to_string());
                }
            }
        }
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_diff_symbols_and_calls() {
        let old = "\
pub struct Auth {
    token: String,
}

impl Auth {
    pub fn keep(&self) {
        helper();
    }
    pub fn change(&self) {
        old_call();
    }
    pub fn drop_me(&self) {}
}

fn helper() {}
";
        let new = "\
pub struct Auth {
    token: String,
}

impl Auth {
    pub fn keep(&self) {
        helper();
    }
    pub fn change(&self) {
        new_call();
    }
    pub fn brand_new(&self) {
        helper();
    }
}

fn helper() {}
";
        let diff = diff_symbols("rust", old, new);
        let find = |name: &str| diff.iter().find(|s| s.name == name).unwrap();
        assert_eq!(find("Auth").status, PartStatus::Unchanged);
        assert_eq!(find("Auth::keep").status, PartStatus::Unchanged);
        assert_eq!(find("Auth::change").status, PartStatus::Modified);
        assert_eq!(find("Auth::brand_new").status, PartStatus::Added);
        assert_eq!(find("Auth::drop_me").status, PartStatus::Removed);
        assert_eq!(find("Auth::drop_me").new_lines, None);
        assert!(find("Auth::drop_me").old_lines.is_some());
        assert!(find("Auth::brand_new").calls.contains(&"helper".to_string()));
        assert!(find("Auth::change").calls.contains(&"new_call".to_string()));
    }

    #[test]
    fn python_and_ts_symbols() {
        let py_old = "class Svc:\n    def a(self):\n        return 1\n\ndef gone():\n    pass\n";
        let py_new = "class Svc:\n    def a(self):\n        return 2\n    def b(self):\n        return self.a()\n";
        let d = diff_symbols("python", py_old, py_new);
        assert_eq!(d.iter().find(|s| s.name == "Svc::a").unwrap().status, PartStatus::Modified);
        assert_eq!(d.iter().find(|s| s.name == "Svc::b").unwrap().status, PartStatus::Added);
        assert_eq!(d.iter().find(|s| s.name == "gone").unwrap().status, PartStatus::Removed);

        let ts_src = "export interface User { id: string }\nexport const load = () => fetchUser();\nexport class Repo {\n  get() { return load(); }\n}\n";
        let syms = extract_symbols("typescript", ts_src);
        assert!(syms.iter().any(|s| s.name == "User" && s.kind == SymbolKind::Interface));
        assert!(syms.iter().any(|s| s.name == "load" && s.kind == SymbolKind::Function && s.calls.contains(&"fetchUser".to_string())));
        assert!(syms.iter().any(|s| s.name == "Repo::get" && s.kind == SymbolKind::Function));
    }

    #[test]
    fn extracts_imports_for_multiple_languages() {
        let cargo = "[package]\nname = \"demo\"\n[dependencies]\nperusal-diff = { path = \"../diff\" }\n# ignored = \"1\"\nserde = \"1\"\n[dev-dependencies]\nfake = \"0.1\"\n";
        let deps = extract_imports("crates/app/Cargo.toml", "", cargo);
        assert_eq!(deps, vec!["perusal-diff", "serde", "fake"]);

        let rs = "use crate::auth::Token;\nuse perusal_diff::Status;\nmod util;\n";
        assert_eq!(
            extract_imports("src/main.rs", "rust", rs),
            vec!["crate::auth::Token", "perusal_diff::Status", "mod::util"]
        );

        let ts = "import { a } from './foo';\nconst b = require(\"../bar\");\n";
        assert_eq!(extract_imports("src/index.ts", "typescript", ts), vec!["./foo", "../bar"]);

        let py = "from .helpers import run\nimport os\n";
        assert_eq!(extract_imports("app/main.py", "python", py), vec![".helpers", "os"]);

        let c = "#include \"local.h\"\n#include <stdio.h>\n";
        assert_eq!(extract_imports("src/a.c", "c", c), vec!["local.h"]);
    }
}
