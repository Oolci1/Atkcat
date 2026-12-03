//! ECMAScript-subset runtime and DOM/Web API bridge for Atkcat.

use std::collections::{HashMap, VecDeque};

use atkcat_dom::{Document, NodeId};

#[derive(Debug, Clone, PartialEq)]
pub enum JsValue {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    ElementRef(NodeId),
}

impl JsValue {
    pub fn to_js_string(&self) -> String {
        match self {
            JsValue::Undefined => "undefined".to_string(),
            JsValue::Null => "null".to_string(),
            JsValue::Bool(b) => b.to_string(),
            JsValue::Number(n) => {
                if n.fract() == 0.0 {
                    format!("{}", *n as i64)
                } else {
                    n.to_string()
                }
            }
            JsValue::String(s) => s.clone(),
            JsValue::ElementRef(id) => format!("[Element #{id}]"),
        }
    }

    pub fn is_truthy(&self) -> bool {
        match self {
            JsValue::Undefined | JsValue::Null => false,
            JsValue::Bool(b) => *b,
            JsValue::Number(n) => *n != 0.0 && !n.is_nan(),
            JsValue::String(s) => !s.is_empty(),
            JsValue::ElementRef(_) => true,
        }
    }
}

pub struct JsRuntime {
    pub globals: HashMap<String, JsValue>,
    pub console_logs: Vec<String>,
    pub microtasks: VecDeque<String>,
}

impl Default for JsRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl JsRuntime {
    pub fn new() -> Self {
        Self {
            globals: HashMap::new(),
            console_logs: Vec::new(),
            microtasks: VecDeque::new(),
        }
    }

    pub fn eval(&mut self, source: &str, doc: &mut Document) -> Result<JsValue, String> {
        let tokens = tokenize(source);
        let mut parser = Parser { tokens, pos: 0 };
        let stmts = parser.parse_program()?;
        let mut last = JsValue::Undefined;
        for stmt in stmts {
            match self.exec_stmt(&stmt, doc)? {
                ExecSignal::Normal(v) => last = v,
                ExecSignal::Return(v) => {
                    last = v;
                    break;
                }
            }
        }
        while let Some(task_src) = self.microtasks.pop_front() {
            let _ = self.eval(&task_src, doc);
        }
        Ok(last)
    }

    fn exec_stmt(&mut self, stmt: &Stmt, doc: &mut Document) -> Result<ExecSignal, String> {
        match stmt {
            Stmt::VarDecl { name, init } => {
                let val = match init {
                    Some(expr) => self.eval_expr(expr, doc)?,
                    None => JsValue::Undefined,
                };
                self.globals.insert(name.clone(), val);
                Ok(ExecSignal::Normal(JsValue::Undefined))
            }
            Stmt::Expr(expr) => {
                let v = self.eval_expr(expr, doc)?;
                Ok(ExecSignal::Normal(v))
            }
            Stmt::Block(stmts) => {
                let mut last = JsValue::Undefined;
                for s in stmts {
                    match self.exec_stmt(s, doc)? {
                        ExecSignal::Normal(v) => last = v,
                        ExecSignal::Return(v) => return Ok(ExecSignal::Return(v)),
                    }
                }
                Ok(ExecSignal::Normal(last))
            }
            Stmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                if self.eval_expr(cond, doc)?.is_truthy() {
                    self.exec_stmt(then_branch, doc)
                } else if let Some(eb) = else_branch {
                    self.exec_stmt(eb, doc)
                } else {
                    Ok(ExecSignal::Normal(JsValue::Undefined))
                }
            }
            Stmt::While { cond, body } => {
                let mut guard = 0usize;
                while self.eval_expr(cond, doc)?.is_truthy() {
                    guard += 1;
                    if guard > 100_000 {
                        return Err("execution limit exceeded in while loop".to_string());
                    }
                    if let ExecSignal::Return(v) = self.exec_stmt(body, doc)? {
                        return Ok(ExecSignal::Return(v));
                    }
                }
                Ok(ExecSignal::Normal(JsValue::Undefined))
            }
            Stmt::Return(expr) => {
                let v = match expr {
                    Some(e) => self.eval_expr(e, doc)?,
                    None => JsValue::Undefined,
                };
                Ok(ExecSignal::Return(v))
            }
        }
    }

    fn eval_expr(&mut self, expr: &Expr, doc: &mut Document) -> Result<JsValue, String> {
        match expr {
            Expr::Literal(v) => Ok(v.clone()),
            Expr::Ident(name) => Ok(self
                .globals
                .get(name)
                .cloned()
                .unwrap_or(JsValue::Undefined)),
            Expr::Assign { target, value } => {
                let val = self.eval_expr(value, doc)?;
                match target.as_ref() {
                    Expr::Ident(name) => {
                        self.globals.insert(name.clone(), val.clone());
                        Ok(val)
                    }
                    Expr::Member { object, property } => {
                        let obj = self.eval_expr(object, doc)?;
                        if let JsValue::ElementRef(nid) = obj {
                            match property.as_str() {
                                "textContent" | "innerText" => {
                                    doc.set_text_content(nid, &val.to_js_string());
                                }
                                "id" => {
                                    doc.set_attribute(nid, "id", &val.to_js_string());
                                }
                                "className" => {
                                    doc.set_attribute(nid, "class", &val.to_js_string());
                                }
                                _ => {}
                            }
                        }
                        Ok(val)
                    }
                    _ => Err("invalid assignment target".to_string()),
                }
            }
            Expr::Binary { op, left, right } => {
                let l = self.eval_expr(left, doc)?;
                let r = self.eval_expr(right, doc)?;
                eval_binary(op, l, r)
            }
            Expr::Member { object, property } => {
                let obj = self.eval_expr(object, doc)?;
                if let JsValue::ElementRef(nid) = obj {
                    return Ok(match property.as_str() {
                        "textContent" | "innerText" => JsValue::String(doc.text_content(nid)),
                        _ => JsValue::Undefined,
                    });
                }
                Ok(JsValue::Undefined)
            }
            Expr::Call { callee, args } => {
                let mut eval_args = Vec::with_capacity(args.len());
                for a in args {
                    eval_args.push(self.eval_expr(a, doc)?);
                }
                if let Expr::Member { object, property } = callee.as_ref() {
                    if let Expr::Ident(root_name) = object.as_ref() {
                        match (root_name.as_str(), property.as_str()) {
                            ("console", "log" | "warn" | "error") => {
                                let msg = eval_args
                                    .iter()
                                    .map(|v| v.to_js_string())
                                    .collect::<Vec<_>>()
                                    .join(" ");
                                self.console_logs.push(msg);
                                return Ok(JsValue::Undefined);
                            }
                            ("document", "getElementById") => {
                                let id = eval_args.first().map(|v| v.to_js_string()).unwrap_or_default();
                                return Ok(doc
                                    .get_element_by_id(&id)
                                    .map(JsValue::ElementRef)
                                    .unwrap_or(JsValue::Null));
                            }
                            ("document", "querySelector") => {
                                let sel = eval_args.first().map(|v| v.to_js_string()).unwrap_or_default();
                                return Ok(doc
                                    .query_selector(&sel)
                                    .map(JsValue::ElementRef)
                                    .unwrap_or(JsValue::Null));
                            }
                            ("document", "createElement") => {
                                let tag = eval_args
                                    .first()
                                    .map(|v| v.to_js_string())
                                    .unwrap_or_else(|| "div".to_string());
                                let nid = doc.create_element(&tag, HashMap::new());
                                return Ok(JsValue::ElementRef(nid));
                            }
                            _ => {}
                        }
                    }
                    let obj = self.eval_expr(object, doc)?;
                    if let JsValue::ElementRef(nid) = obj {
                        match property.as_str() {
                            "setAttribute" => {
                                if eval_args.len() >= 2 {
                                    doc.set_attribute(
                                        nid,
                                        &eval_args[0].to_js_string(),
                                        &eval_args[1].to_js_string(),
                                    );
                                }
                                return Ok(JsValue::Undefined);
                            }
                            "appendChild" => {
                                if let Some(JsValue::ElementRef(child_id)) = eval_args.first() {
                                    doc.append_child(nid, *child_id);
                                    return Ok(JsValue::ElementRef(*child_id));
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Ok(JsValue::Undefined)
            }
        }
    }
}

enum ExecSignal {
    Normal(JsValue),
    Return(JsValue),
}

fn eval_binary(op: &str, l: JsValue, r: JsValue) -> Result<JsValue, String> {
    match op {
        "+" => match (&l, &r) {
            (JsValue::Number(a), JsValue::Number(b)) => Ok(JsValue::Number(a + b)),
            _ => Ok(JsValue::String(format!(
                "{}{}",
                l.to_js_string(),
                r.to_js_string()
            ))),
        },
        "-" => Ok(JsValue::Number(as_num(&l) - as_num(&r))),
        "*" => Ok(JsValue::Number(as_num(&l) * as_num(&r))),
        "/" => Ok(JsValue::Number(as_num(&l) / as_num(&r))),
        "==" | "===" => Ok(JsValue::Bool(l == r)),
        "!=" | "!==" => Ok(JsValue::Bool(l != r)),
        "<" => Ok(JsValue::Bool(as_num(&l) < as_num(&r))),
        ">" => Ok(JsValue::Bool(as_num(&l) > as_num(&r))),
        "<=" => Ok(JsValue::Bool(as_num(&l) <= as_num(&r))),
        ">=" => Ok(JsValue::Bool(as_num(&l) >= as_num(&r))),
        _ => Err(format!("unsupported binary operator: {op}")),
    }
}

fn as_num(v: &JsValue) -> f64 {
    match v {
        JsValue::Number(n) => *n,
        JsValue::Bool(true) => 1.0,
        JsValue::Bool(false) => 0.0,
        JsValue::String(s) => s.trim().parse::<f64>().unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Ident(String),
    Number(f64),
    Str(String),
    Punct(String),
    Eof,
}

fn tokenize(src: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let bytes = src.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if src[i..].starts_with("//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if src[i..].starts_with("/*") {
            if let Some(end) = src[i + 2..].find("*/") {
                i += 2 + end + 2;
                continue;
            }
            break;
        }
        if ch == '"' || ch == '\'' {
            let quote = bytes[i];
            i += 1;
            let start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            out.push(Token::Str(src[start..i].to_string()));
            if i < bytes.len() {
                i += 1;
            }
            continue;
        }
        if ch.is_ascii_digit() {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            let num = src[start..i].parse::<f64>().unwrap_or(0.0);
            out.push(Token::Number(num));
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '_' || ch == '$' {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'$')
            {
                i += 1;
            }
            out.push(Token::Ident(src[start..i].to_string()));
            continue;
        }

        // Multi-char operators
        let two = if i + 3 <= bytes.len() {
            &src[i..i + 3]
        } else {
            ""
        };
        if two == "===" || two == "!==" {
            out.push(Token::Punct(two.to_string()));
            i += 3;
            continue;
        }
        let pair = if i + 2 <= bytes.len() {
            &src[i..i + 2]
        } else {
            ""
        };
        if matches!(pair, "==" | "!=" | "<=" | ">=") {
            out.push(Token::Punct(pair.to_string()));
            i += 2;
            continue;
        }

        out.push(Token::Punct(ch.to_string()));
        i += 1;
    }
    out.push(Token::Eof);
    out
}

#[derive(Debug, Clone)]
enum Stmt {
    VarDecl { name: String, init: Option<Expr> },
    Expr(Expr),
    Block(Vec<Stmt>),
    If { cond: Expr, then_branch: Box<Stmt>, else_branch: Option<Box<Stmt>> },
    While { cond: Expr, body: Box<Stmt> },
    Return(Option<Expr>),
}

#[derive(Debug, Clone)]
enum Expr {
    Literal(JsValue),
    Ident(String),
    Assign { target: Box<Expr>, value: Box<Expr> },
    Binary { op: String, left: Box<Expr>, right: Box<Expr> },
    Member { object: Box<Expr>, property: String },
    Call { callee: Box<Expr>, args: Vec<Expr> },
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> &Token {
        self.tokens.get(self.pos).unwrap_or(&Token::Eof)
    }

    fn next(&mut self) -> Token {
        let tok = self.peek().clone();
        if self.pos < self.tokens.len() - 1 {
            self.pos += 1;
        }
        tok
    }

    fn eat_punct(&mut self, p: &str) -> bool {
        if matches!(self.peek(), Token::Punct(s) if s == p) {
            self.next();
            true
        } else {
            false
        }
    }

    fn parse_program(&mut self) -> Result<Vec<Stmt>, String> {
        let mut stmts = Vec::new();
        while !matches!(self.peek(), Token::Eof) {
            stmts.push(self.parse_stmt()?);
        }
        Ok(stmts)
    }

    fn parse_stmt(&mut self) -> Result<Stmt, String> {
        match self.peek().clone() {
            Token::Ident(k) if matches!(k.as_str(), "let" | "const" | "var") => {
                self.next();
                let Token::Ident(name) = self.next() else {
                    return Err("expected identifier after variable declaration".to_string());
                };
                let init = if self.eat_punct("=") {
                    Some(self.parse_expr()?)
                } else {
                    None
                };
                self.eat_punct(";");
                Ok(Stmt::VarDecl { name, init })
            }
            Token::Ident(k) if k == "if" => {
                self.next();
                self.eat_punct("(");
                let cond = self.parse_expr()?;
                self.eat_punct(")");
                let then_branch = Box::new(self.parse_stmt()?);
                let else_branch = if matches!(self.peek(), Token::Ident(e) if e == "else") {
                    self.next();
                    Some(Box::new(self.parse_stmt()?))
                } else {
                    None
                };
                Ok(Stmt::If {
                    cond,
                    then_branch,
                    else_branch,
                })
            }
            Token::Ident(k) if k == "while" => {
                self.next();
                self.eat_punct("(");
                let cond = self.parse_expr()?;
                self.eat_punct(")");
                let body = Box::new(self.parse_stmt()?);
                Ok(Stmt::While { cond, body })
            }
            Token::Ident(k) if k == "return" => {
                self.next();
                let expr = if self.eat_punct(";") {
                    None
                } else {
                    let e = self.parse_expr()?;
                    self.eat_punct(";");
                    Some(e)
                };
                Ok(Stmt::Return(expr))
            }
            Token::Punct(p) if p == "{" => {
                self.next();
                let mut body = Vec::new();
                while !matches!(self.peek(), Token::Eof) && !self.eat_punct("}") {
                    body.push(self.parse_stmt()?);
                }
                Ok(Stmt::Block(body))
            }
            _ => {
                let expr = self.parse_expr()?;
                self.eat_punct(";");
                Ok(Stmt::Expr(expr))
            }
        }
    }

    fn parse_expr(&mut self) -> Result<Expr, String> {
        self.parse_assign()
    }

    fn parse_assign(&mut self) -> Result<Expr, String> {
        let left = self.parse_equality()?;
        if self.eat_punct("=") {
            let value = self.parse_assign()?;
            return Ok(Expr::Assign {
                target: Box::new(left),
                value: Box::new(value),
            });
        }
        Ok(left)
    }

    fn parse_equality(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_additive()?;
        while let Token::Punct(op) = self.peek().clone() {
            if matches!(op.as_str(), "==" | "===" | "!=" | "!==" | "<" | ">" | "<=" | ">=") {
                self.next();
                let right = self.parse_additive()?;
                expr = Expr::Binary {
                    op,
                    left: Box::new(expr),
                    right: Box::new(right),
                };
            } else {
                break;
            }
        }
        Ok(expr)
    }

    fn parse_additive(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_multiplicative()?;
        while let Token::Punct(op) = self.peek().clone() {
            if op == "+" || op == "-" {
                self.next();
                let right = self.parse_multiplicative()?;
                expr = Expr::Binary {
                    op,
                    left: Box::new(expr),
                    right: Box::new(right),
                };
            } else {
                break;
            }
        }
        Ok(expr)
    }

    fn parse_multiplicative(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_postfix()?;
        while let Token::Punct(op) = self.peek().clone() {
            if op == "*" || op == "/" {
                self.next();
                let right = self.parse_postfix()?;
                expr = Expr::Binary {
                    op,
                    left: Box::new(expr),
                    right: Box::new(right),
                };
            } else {
                break;
            }
        }
        Ok(expr)
    }

    fn parse_postfix(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_primary()?;
        loop {
            if self.eat_punct(".") {
                let Token::Ident(prop) = self.next() else {
                    return Err("expected property name after '.'".to_string());
                };
                expr = Expr::Member {
                    object: Box::new(expr),
                    property: prop,
                };
            } else if self.eat_punct("(") {
                let mut args = Vec::new();
                if !self.eat_punct(")") {
                    loop {
                        args.push(self.parse_expr()?);
                        if self.eat_punct(")") {
                            break;
                        }
                        if !self.eat_punct(",") {
                            return Err("expected ',' or ')' in call arguments".to_string());
                        }
                    }
                }
                expr = Expr::Call {
                    callee: Box::new(expr),
                    args,
                };
            } else {
                break;
            }
        }
        Ok(expr)
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        match self.next() {
            Token::Number(n) => Ok(Expr::Literal(JsValue::Number(n))),
            Token::Str(s) => Ok(Expr::Literal(JsValue::String(s))),
            Token::Ident(id) => match id.as_str() {
                "true" => Ok(Expr::Literal(JsValue::Bool(true))),
                "false" => Ok(Expr::Literal(JsValue::Bool(false))),
                "null" => Ok(Expr::Literal(JsValue::Null)),
                "undefined" => Ok(Expr::Literal(JsValue::Undefined)),
                _ => Ok(Expr::Ident(id)),
            },
            Token::Punct(p) if p == "(" => {
                let e = self.parse_expr()?;
                self.eat_punct(")");
                Ok(e)
            }
            other => Err(format!("unexpected token in expression: {other:?}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atkcat_dom::parse_html;

    #[test]
    fn executes_script_and_mutates_dom() {
        let mut doc = parse_html(r#"<html><body><h1 id="title">Old</h1></body></html>"#);
        let mut js = JsRuntime::new();
        js.eval(
            r#"
            const el = document.getElementById("title");
            el.textContent = "Atkcat Ready";
            console.log("updated:", el.textContent);
            "#,
            &mut doc,
        )
        .unwrap();

        let title = doc.get_element_by_id("title").unwrap();
        assert_eq!(doc.text_content(title), "Atkcat Ready");
        assert_eq!(js.console_logs, vec!["updated: Atkcat Ready"]);
    }
}
