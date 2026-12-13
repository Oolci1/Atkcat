//! ECMAScript runtime and DOM/Web API bridge for Atkcat.
//!
//! Supports variables (`let`/`const`/`var`), user-defined `function`s, `if`/`else`,
//! `while`, `for`, `try`/`catch`, logical/comparison/arithmetic operators, `console.*`,
//! `document` (`getElementById`, `querySelector`, `querySelectorAll`, `createElement`),
//! `element` (`textContent`, `innerText`, `innerHTML`, `id`, `className`, `style.*`,
//! `setAttribute`, `getAttribute`, `appendChild`), and `queueMicrotask`.

use std::collections::{HashMap, VecDeque};

use atkcat_dom::{Document, NodeData, NodeId};

#[derive(Debug, Clone, PartialEq)]
pub enum JsValue {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    ElementRef(NodeId),
    StyleRef(NodeId),
    ClassListRef(NodeId),
    Array(Vec<JsValue>),
    Object(HashMap<String, JsValue>),
    Function {
        params: Vec<String>,
        body: Box<Stmt>,
    },
}

impl JsValue {
    pub fn to_js_string(&self) -> String {
        match self {
            JsValue::Undefined => "undefined".to_string(),
            JsValue::Null => "null".to_string(),
            JsValue::Bool(b) => b.to_string(),
            JsValue::Number(n) => {
                if n.is_nan() {
                    "NaN".to_string()
                } else if n.fract() == 0.0 && n.abs() < 1e15 {
                    format!("{}", *n as i64)
                } else {
                    n.to_string()
                }
            }
            JsValue::String(s) => s.clone(),
            JsValue::ElementRef(id) => format!("[Element #{id}]"),
            JsValue::StyleRef(id) => format!("[CSSStyleDeclaration #{id}]"),
            JsValue::ClassListRef(id) => format!("[DOMTokenList #{id}]"),
            JsValue::Array(items) => items
                .iter()
                .map(|v| v.to_js_string())
                .collect::<Vec<_>>()
                .join(","),
            JsValue::Object(_) => "[object Object]".to_string(),
            JsValue::Function { .. } => "[Function]".to_string(),
        }
    }

    pub fn is_truthy(&self) -> bool {
        match self {
            JsValue::Undefined | JsValue::Null => false,
            JsValue::Bool(b) => *b,
            JsValue::Number(n) => *n != 0.0 && !n.is_nan(),
            JsValue::String(s) => !s.is_empty(),
            JsValue::ElementRef(_)
            | JsValue::StyleRef(_)
            | JsValue::ClassListRef(_)
            | JsValue::Function { .. }
            | JsValue::Object(_) => true,
            JsValue::Array(_) => true,
        }
    }
}

pub struct JsRuntime {
    pub globals: HashMap<String, JsValue>,
    pub console_logs: Vec<String>,
    pub microtasks: VecDeque<String>,
    pub local_storage: HashMap<String, String>,
    pub listeners: HashMap<(Option<NodeId>, String), Vec<JsValue>>,
    pub timers: Vec<(u64, JsValue, bool)>,
    pub raf_callbacks: Vec<JsValue>,
    pub next_timer_id: u64,
    pub viewport: (f32, f32),
    pub current_url: String,
    pub fetch_handler: Option<Box<dyn FnMut(&str) -> Result<String, String>>>,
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
            local_storage: HashMap::new(),
            listeners: HashMap::new(),
            timers: Vec::new(),
            raf_callbacks: Vec::new(),
            next_timer_id: 1,
            viewport: (1280.0, 720.0),
            current_url: "about:blank".to_string(),
            fetch_handler: None,
        }
    }

    pub fn invoke_fn(
        &mut self,
        func: &JsValue,
        args: Vec<JsValue>,
        doc: &mut Document,
    ) -> Result<JsValue, String> {
        match func {
            JsValue::Function { params, body } => {
                let saved = self.globals.clone();
                for (idx, p) in params.iter().enumerate() {
                    let val = args.get(idx).cloned().unwrap_or(JsValue::Undefined);
                    self.globals.insert(p.clone(), val);
                }
                let res = match self.exec_stmt(body, doc)? {
                    ExecSignal::Normal(v) | ExecSignal::Return(v) => v,
                };
                self.globals = saved;
                Ok(res)
            }
            JsValue::String(code) => self.eval(code, doc),
            _ => Ok(JsValue::Undefined),
        }
    }

    pub fn dispatch_event(&mut self, node_id: Option<NodeId>, event_type: &str, doc: &mut Document) {
        let key = (node_id, event_type.to_ascii_lowercase());
        let Some(cbs) = self.listeners.get(&key).cloned() else {
            return;
        };
        let mut evt = HashMap::new();
        evt.insert("type".to_string(), JsValue::String(event_type.to_string()));
        if let Some(nid) = node_id {
            evt.insert("target".to_string(), JsValue::ElementRef(nid));
        }
        let evt_val = JsValue::Object(evt);
        for cb in cbs {
            let _ = self.invoke_fn(&cb, vec![evt_val.clone()], doc);
        }
    }

    pub fn tick_frames(&mut self, doc: &mut Document) {
        let rafs = std::mem::take(&mut self.raf_callbacks);
        for cb in rafs {
            let _ = self.invoke_fn(&cb, vec![JsValue::Number(16.6)], doc);
        }
        let timers = std::mem::take(&mut self.timers);
        let mut keep = Vec::new();
        for (id, cb, repeat) in timers {
            let _ = self.invoke_fn(&cb, Vec::new(), doc);
            if repeat {
                keep.push((id, cb, true));
            }
        }
        self.timers = keep;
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
            Stmt::FuncDecl { name, params, body } => {
                self.globals.insert(
                    name.clone(),
                    JsValue::Function {
                        params: params.clone(),
                        body: body.clone(),
                    },
                );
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
            Stmt::For {
                init,
                cond,
                step,
                body,
            } => {
                if let Some(init_stmt) = init {
                    self.exec_stmt(init_stmt, doc)?;
                }
                let mut guard = 0usize;
                loop {
                    if let Some(c) = cond {
                        if !self.eval_expr(c, doc)?.is_truthy() {
                            break;
                        }
                    }
                    guard += 1;
                    if guard > 100_000 {
                        return Err("execution limit exceeded in for loop".to_string());
                    }
                    if let ExecSignal::Return(v) = self.exec_stmt(body, doc)? {
                        return Ok(ExecSignal::Return(v));
                    }
                    if let Some(s) = step {
                        self.eval_expr(s, doc)?;
                    }
                }
                Ok(ExecSignal::Normal(JsValue::Undefined))
            }
            Stmt::TryCatch {
                try_block,
                err_name,
                catch_block,
            } => {
                match self.exec_stmt(try_block, doc) {
                    Ok(sig) => Ok(sig),
                    Err(err_msg) => {
                        if let Some(cb) = catch_block {
                            if let Some(name) = err_name {
                                self.globals.insert(name.clone(), JsValue::String(err_msg));
                            }
                            self.exec_stmt(cb, doc)
                        } else {
                            Ok(ExecSignal::Normal(JsValue::Undefined))
                        }
                    }
                }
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
            Expr::Unary { op, expr } => {
                let v = self.eval_expr(expr, doc)?;
                match op.as_str() {
                    "!" => Ok(JsValue::Bool(!v.is_truthy())),
                    "-" => Ok(JsValue::Number(-as_num(&v))),
                    "+" => Ok(JsValue::Number(as_num(&v))),
                    "typeof" => Ok(JsValue::String(match v {
                        JsValue::Undefined => "undefined",
                        JsValue::Null
                        | JsValue::ElementRef(_)
                        | JsValue::StyleRef(_)
                        | JsValue::ClassListRef(_)
                        | JsValue::Array(_)
                        | JsValue::Object(_) => "object",
                        JsValue::Bool(_) => "boolean",
                        JsValue::Number(_) => "number",
                        JsValue::String(_) => "string",
                        JsValue::Function { .. } => "function",
                    }.to_string())),
                    _ => Ok(JsValue::Undefined),
                }
            }
            Expr::Assign { target, value } => {
                let val = self.eval_expr(value, doc)?;
                match target.as_ref() {
                    Expr::Ident(name) => {
                        self.globals.insert(name.clone(), val.clone());
                        Ok(val)
                    }
                    Expr::Member { object, property } => {
                        let obj = self.eval_expr(object, doc)?;
                        match obj {
                            JsValue::ElementRef(nid) => match property.as_str() {
                                "textContent" | "innerText" => {
                                    doc.set_text_content(nid, &val.to_js_string());
                                }
                                "innerHTML" => {
                                    doc.set_inner_html(nid, &val.to_js_string());
                                }
                                "id" => doc.set_attribute(nid, "id", &val.to_js_string()),
                                "className" => doc.set_attribute(nid, "class", &val.to_js_string()),
                                "value" => doc.set_attribute(nid, "value", &val.to_js_string()),
                                _ => {}
                            },
                            JsValue::StyleRef(nid) => {
                                set_inline_style(doc, nid, property, &val.to_js_string());
                            }
                            _ => {}
                        }
                        Ok(val)
                    }
                    _ => Err("invalid assignment target".to_string()),
                }
            }
            Expr::Binary { op, left, right } => {
                if op == "&&" {
                    let l = self.eval_expr(left, doc)?;
                    return if l.is_truthy() {
                        self.eval_expr(right, doc)
                    } else {
                        Ok(l)
                    };
                }
                if op == "||" {
                    let l = self.eval_expr(left, doc)?;
                    return if l.is_truthy() {
                        Ok(l)
                    } else {
                        self.eval_expr(right, doc)
                    };
                }
                let l = self.eval_expr(left, doc)?;
                let r = self.eval_expr(right, doc)?;
                eval_binary(op, l, r)
            }
            Expr::Member { object, property } => {
                if let Expr::Ident(root) = object.as_ref() {
                    if root == "window" {
                        return Ok(match property.as_str() {
                            "innerWidth" => JsValue::Number(self.viewport.0 as f64),
                            "innerHeight" => JsValue::Number(self.viewport.1 as f64),
                            "location" => JsValue::String(self.current_url.clone()),
                            _ => JsValue::Undefined,
                        });
                    }
                    if root == "localStorage" {
                        return Ok(match property.as_str() {
                            "length" => JsValue::Number(self.local_storage.len() as f64),
                            _ => JsValue::Undefined,
                        });
                    }
                    if root == "document" && property == "body" {
                        return Ok(doc.body().map(JsValue::ElementRef).unwrap_or(JsValue::Null));
                    }
                }
                let obj = self.eval_expr(object, doc)?;
                match obj {
                    JsValue::ElementRef(nid) => Ok(match property.as_str() {
                        "textContent" | "innerText" => JsValue::String(doc.text_content(nid)),
                        "innerHTML" => JsValue::String(doc.inner_html(nid)),
                        "style" => JsValue::StyleRef(nid),
                        "classList" => JsValue::ClassListRef(nid),
                        "id" => JsValue::String(
                            element_attr(doc, nid, "id").unwrap_or_default(),
                        ),
                        "className" => JsValue::String(
                            element_attr(doc, nid, "class").unwrap_or_default(),
                        ),
                        "value" => JsValue::String(
                            element_attr(doc, nid, "value").unwrap_or_default(),
                        ),
                        _ => JsValue::Undefined,
                    }),
                    JsValue::Object(map) => Ok(map.get(property).cloned().unwrap_or(JsValue::Undefined)),
                    JsValue::Array(items) => Ok(match property.as_str() {
                        "length" => JsValue::Number(items.len() as f64),
                        _ => JsValue::Undefined,
                    }),
                    JsValue::String(s) => Ok(match property.as_str() {
                        "length" => JsValue::Number(s.chars().count() as f64),
                        _ => JsValue::Undefined,
                    }),
                    _ => Ok(JsValue::Undefined),
                }
            }
            Expr::Call { callee, args } => {
                let mut eval_args = Vec::with_capacity(args.len());
                for a in args {
                    eval_args.push(self.eval_expr(a, doc)?);
                }

                if let Expr::Ident(fn_name) = callee.as_ref() {
                    match fn_name.as_str() {
                        "queueMicrotask" => {
                            if let Some(JsValue::String(code)) = eval_args.first() {
                                self.microtasks.push_back(code.clone());
                            }
                            return Ok(JsValue::Undefined);
                        }
                        "setTimeout" | "setInterval" => {
                            if let Some(cb) = eval_args.first().cloned() {
                                let tid = self.next_timer_id;
                                self.next_timer_id += 1;
                                let repeat = fn_name == "setInterval";
                                self.timers.push((tid, cb, repeat));
                                return Ok(JsValue::Number(tid as f64));
                            }
                            return Ok(JsValue::Number(0.0));
                        }
                        "clearTimeout" | "clearInterval" => {
                            if let Some(JsValue::Number(id)) = eval_args.first() {
                                let target = *id as u64;
                                self.timers.retain(|(tid, _, _)| *tid != target);
                            }
                            return Ok(JsValue::Undefined);
                        }
                        "requestAnimationFrame" => {
                            if let Some(cb) = eval_args.first().cloned() {
                                self.raf_callbacks.push(cb);
                            }
                            return Ok(JsValue::Number(1.0));
                        }
                        "fetch" => {
                            let url = eval_args.first().map(|v| v.to_js_string()).unwrap_or_default();
                            let mut resp = HashMap::new();
                            if let Some(handler) = &mut self.fetch_handler {
                                match handler(&url) {
                                    Ok(body) => {
                                        resp.insert("ok".to_string(), JsValue::Bool(true));
                                        resp.insert("status".to_string(), JsValue::Number(200.0));
                                        resp.insert("body".to_string(), JsValue::String(body));
                                    }
                                    Err(err) => {
                                        resp.insert("ok".to_string(), JsValue::Bool(false));
                                        resp.insert("status".to_string(), JsValue::Number(0.0));
                                        resp.insert("error".to_string(), JsValue::String(err));
                                    }
                                }
                            } else {
                                resp.insert("ok".to_string(), JsValue::Bool(false));
                                resp.insert("status".to_string(), JsValue::Number(0.0));
                            }
                            return Ok(JsValue::Object(resp));
                        }
                        _ => {}
                    }
                    if let Some(func) = self.globals.get(fn_name).cloned() {
                        return self.invoke_fn(&func, eval_args, doc);
                    }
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
                            ("localStorage", "setItem") => {
                                if eval_args.len() >= 2 {
                                    self.local_storage.insert(
                                        eval_args[0].to_js_string(),
                                        eval_args[1].to_js_string(),
                                    );
                                }
                                return Ok(JsValue::Undefined);
                            }
                            ("localStorage", "getItem") => {
                                let key = eval_args.first().map(|v| v.to_js_string()).unwrap_or_default();
                                return Ok(self
                                    .local_storage
                                    .get(&key)
                                    .cloned()
                                    .map(JsValue::String)
                                    .unwrap_or(JsValue::Null));
                            }
                            ("localStorage", "removeItem") => {
                                let key = eval_args.first().map(|v| v.to_js_string()).unwrap_or_default();
                                self.local_storage.remove(&key);
                                return Ok(JsValue::Undefined);
                            }
                            ("localStorage", "clear") => {
                                self.local_storage.clear();
                                return Ok(JsValue::Undefined);
                            }
                            ("window", "addEventListener") => {
                                if eval_args.len() >= 2 {
                                    let ev = eval_args[0].to_js_string().to_ascii_lowercase();
                                    self.listeners
                                        .entry((None, ev))
                                        .or_default()
                                        .push(eval_args[1].clone());
                                }
                                return Ok(JsValue::Undefined);
                            }
                            ("window", "requestAnimationFrame") => {
                                if let Some(cb) = eval_args.first().cloned() {
                                    self.raf_callbacks.push(cb);
                                }
                                return Ok(JsValue::Number(1.0));
                            }
                            ("Math", "floor") => {
                                return Ok(JsValue::Number(as_num(eval_args.first().unwrap_or(&JsValue::Number(0.0))).floor()));
                            }
                            ("Math", "ceil") => {
                                return Ok(JsValue::Number(as_num(eval_args.first().unwrap_or(&JsValue::Number(0.0))).ceil()));
                            }
                            ("Math", "round") => {
                                return Ok(JsValue::Number(as_num(eval_args.first().unwrap_or(&JsValue::Number(0.0))).round()));
                            }
                            ("Math", "abs") => {
                                return Ok(JsValue::Number(as_num(eval_args.first().unwrap_or(&JsValue::Number(0.0))).abs()));
                            }
                            ("Math", "max") => {
                                let m = eval_args.iter().map(as_num).fold(f64::NEG_INFINITY, f64::max);
                                return Ok(JsValue::Number(m));
                            }
                            ("Math", "min") => {
                                let m = eval_args.iter().map(as_num).fold(f64::INFINITY, f64::min);
                                return Ok(JsValue::Number(m));
                            }
                            ("document", "getElementById") => {
                                let id = eval_args
                                    .first()
                                    .map(|v| v.to_js_string())
                                    .unwrap_or_default();
                                return Ok(doc
                                    .get_element_by_id(&id)
                                    .map(JsValue::ElementRef)
                                    .unwrap_or(JsValue::Null));
                            }
                            ("document", "querySelector") => {
                                let sel = eval_args
                                    .first()
                                    .map(|v| v.to_js_string())
                                    .unwrap_or_default();
                                return Ok(doc
                                    .query_selector(&sel)
                                    .map(JsValue::ElementRef)
                                    .unwrap_or(JsValue::Null));
                            }
                            ("document", "querySelectorAll") => {
                                let sel = eval_args
                                    .first()
                                    .map(|v| v.to_js_string())
                                    .unwrap_or_default();
                                let nodes = doc
                                    .query_selector_all(&sel)
                                    .into_iter()
                                    .map(JsValue::ElementRef)
                                    .collect();
                                return Ok(JsValue::Array(nodes));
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
                    match obj {
                        JsValue::ElementRef(nid) => match property.as_str() {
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
                            "removeAttribute" => {
                                if let Some(name) = eval_args.first() {
                                    doc.remove_attribute(nid, &name.to_js_string());
                                }
                                return Ok(JsValue::Undefined);
                            }
                            "getAttribute" => {
                                let name = eval_args
                                    .first()
                                    .map(|v| v.to_js_string())
                                    .unwrap_or_default();
                                return Ok(element_attr(doc, nid, &name)
                                    .map(JsValue::String)
                                    .unwrap_or(JsValue::Null));
                            }
                            "appendChild" => {
                                if let Some(JsValue::ElementRef(child_id)) = eval_args.first() {
                                    doc.append_child(nid, *child_id);
                                    return Ok(JsValue::ElementRef(*child_id));
                                }
                            }
                            "removeChild" => {
                                if let Some(JsValue::ElementRef(child_id)) = eval_args.first() {
                                    doc.remove_child(nid, *child_id);
                                    return Ok(JsValue::ElementRef(*child_id));
                                }
                            }
                            "insertBefore" => {
                                if let Some(JsValue::ElementRef(new_id)) = eval_args.first() {
                                    let ref_id = match eval_args.get(1) {
                                        Some(JsValue::ElementRef(r)) => Some(*r),
                                        _ => None,
                                    };
                                    doc.insert_before(nid, *new_id, ref_id);
                                    return Ok(JsValue::ElementRef(*new_id));
                                }
                            }
                            "addEventListener" => {
                                if eval_args.len() >= 2 {
                                    let ev = eval_args[0].to_js_string().to_ascii_lowercase();
                                    self.listeners
                                        .entry((Some(nid), ev))
                                        .or_default()
                                        .push(eval_args[1].clone());
                                }
                                return Ok(JsValue::Undefined);
                            }
                            _ => {}
                        },
                        JsValue::ClassListRef(nid) => {
                            if let NodeData::Element(el) = &mut doc.node_mut(nid).data {
                                match property.as_str() {
                                    "add" => {
                                        for a in &eval_args {
                                            el.add_class(&a.to_js_string());
                                        }
                                    }
                                    "remove" => {
                                        for a in &eval_args {
                                            el.remove_class(&a.to_js_string());
                                        }
                                    }
                                    "toggle" => {
                                        if let Some(a) = eval_args.first() {
                                            return Ok(JsValue::Bool(el.toggle_class(&a.to_js_string())));
                                        }
                                    }
                                    "contains" => {
                                        if let Some(a) = eval_args.first() {
                                            return Ok(JsValue::Bool(el.has_class(&a.to_js_string())));
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            return Ok(JsValue::Undefined);
                        }
                        _ => {}
                    }
                }
                Ok(JsValue::Undefined)
            }
        }
    }
}

fn element_attr(doc: &Document, nid: NodeId, name: &str) -> Option<String> {
    match &doc.node(nid).data {
        NodeData::Element(el) => el.attr(name).map(|s| s.to_string()),
        _ => None,
    }
}

fn set_inline_style(doc: &mut Document, nid: NodeId, camel_prop: &str, val: &str) {
    let css_prop = camel_to_kebab(camel_prop);
    let existing = element_attr(doc, nid, "style").unwrap_or_default();
    let mut updated = existing
        .split(';')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && !s.starts_with(&format!("{css_prop}:")))
        .map(|s| s.to_string())
        .collect::<Vec<_>>();
    updated.push(format!("{css_prop}: {val}"));
    doc.set_attribute(nid, "style", &updated.join("; "));
}

fn camel_to_kebab(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if ch.is_ascii_uppercase() {
            out.push('-');
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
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
        "%" => Ok(JsValue::Number(as_num(&l) % as_num(&r))),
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
        if ch == '"' || ch == '\'' || ch == '`' {
            let quote = bytes[i];
            i += 1;
            let mut s = String::new();
            while i < bytes.len() && bytes[i] != quote {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 1;
                    let esc = match bytes[i] {
                        b'n' => '\n',
                        b't' => '\t',
                        b'r' => '\r',
                        other => other as char,
                    };
                    s.push(esc);
                } else {
                    s.push(bytes[i] as char);
                }
                i += 1;
            }
            out.push(Token::Str(s));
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

        let three = bytes.get(i..i + 3).unwrap_or(&[]);
        if three == b"===" || three == b"!==" {
            out.push(Token::Punct(String::from_utf8_lossy(three).into_owned()));
            i += 3;
            continue;
        }
        let two = bytes.get(i..i + 2).unwrap_or(&[]);
        if matches!(
            two,
            b"==" | b"!=" | b"<=" | b">=" | b"&&" | b"||" | b"+=" | b"-=" | b"++" | b"--"
        ) {
            out.push(Token::Punct(String::from_utf8_lossy(two).into_owned()));
            i += 2;
            continue;
        }

        let step = src[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        out.push(Token::Punct(src[i..i + step].to_string()));
        i += step;
    }
    out.push(Token::Eof);
    out
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    VarDecl {
        name: String,
        init: Option<Expr>,
    },
    FuncDecl {
        name: String,
        params: Vec<String>,
        body: Box<Stmt>,
    },
    Expr(Expr),
    Block(Vec<Stmt>),
    If {
        cond: Expr,
        then_branch: Box<Stmt>,
        else_branch: Option<Box<Stmt>>,
    },
    While {
        cond: Expr,
        body: Box<Stmt>,
    },
    For {
        init: Option<Box<Stmt>>,
        cond: Option<Expr>,
        step: Option<Expr>,
        body: Box<Stmt>,
    },
    TryCatch {
        try_block: Box<Stmt>,
        err_name: Option<String>,
        catch_block: Option<Box<Stmt>>,
    },
    Return(Option<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Literal(JsValue),
    Ident(String),
    Unary { op: String, expr: Box<Expr> },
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
            if self.eat_punct(";") {
                continue;
            }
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
            Token::Ident(k) if k == "function" => {
                self.next();
                let Token::Ident(name) = self.next() else {
                    return Err("expected function name".to_string());
                };
                self.eat_punct("(");
                let mut params = Vec::new();
                while !matches!(self.peek(), Token::Eof) && !self.eat_punct(")") {
                    if let Token::Ident(p) = self.next() {
                        params.push(p);
                    }
                    self.eat_punct(",");
                }
                let body = Box::new(self.parse_stmt()?);
                Ok(Stmt::FuncDecl { name, params, body })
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
            Token::Ident(k) if k == "for" => {
                self.next();
                self.eat_punct("(");
                let init = if self.eat_punct(";") {
                    None
                } else {
                    Some(Box::new(self.parse_stmt()?))
                };
                let cond = if self.eat_punct(";") {
                    None
                } else {
                    let c = self.parse_expr()?;
                    self.eat_punct(";");
                    Some(c)
                };
                let step = if self.eat_punct(")") {
                    None
                } else {
                    let s = self.parse_expr()?;
                    self.eat_punct(")");
                    Some(s)
                };
                let body = Box::new(self.parse_stmt()?);
                Ok(Stmt::For {
                    init,
                    cond,
                    step,
                    body,
                })
            }
            Token::Ident(k) if k == "try" => {
                self.next();
                let try_block = Box::new(self.parse_stmt()?);
                let mut err_name = None;
                let mut catch_block = None;
                if matches!(self.peek(), Token::Ident(c) if c == "catch") {
                    self.next();
                    if self.eat_punct("(") {
                        if let Token::Ident(ename) = self.next() {
                            err_name = Some(ename);
                        }
                        self.eat_punct(")");
                    }
                    catch_block = Some(Box::new(self.parse_stmt()?));
                }
                if matches!(self.peek(), Token::Ident(f) if f == "finally") {
                    self.next();
                    let _ = self.parse_stmt()?;
                }
                Ok(Stmt::TryCatch {
                    try_block,
                    err_name,
                    catch_block,
                })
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
                    if self.eat_punct(";") {
                        continue;
                    }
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
        let left = self.parse_logical()?;
        if self.eat_punct("=") {
            let value = self.parse_assign()?;
            return Ok(Expr::Assign {
                target: Box::new(left),
                value: Box::new(value),
            });
        }
        if self.eat_punct("+=") {
            let rhs = self.parse_assign()?;
            return Ok(Expr::Assign {
                target: Box::new(left.clone()),
                value: Box::new(Expr::Binary {
                    op: "+".to_string(),
                    left: Box::new(left),
                    right: Box::new(rhs),
                }),
            });
        }
        if self.eat_punct("-=") {
            let rhs = self.parse_assign()?;
            return Ok(Expr::Assign {
                target: Box::new(left.clone()),
                value: Box::new(Expr::Binary {
                    op: "-".to_string(),
                    left: Box::new(left),
                    right: Box::new(rhs),
                }),
            });
        }
        Ok(left)
    }

    fn parse_logical(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_equality()?;
        while let Token::Punct(op) = self.peek().clone() {
            if op == "&&" || op == "||" {
                self.next();
                let right = self.parse_equality()?;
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

    fn parse_equality(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_additive()?;
        while let Token::Punct(op) = self.peek().clone() {
            if matches!(
                op.as_str(),
                "==" | "===" | "!=" | "!==" | "<" | ">" | "<=" | ">="
            ) {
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
        let mut expr = self.parse_unary()?;
        while let Token::Punct(op) = self.peek().clone() {
            if op == "*" || op == "/" || op == "%" {
                self.next();
                let right = self.parse_unary()?;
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

    fn parse_unary(&mut self) -> Result<Expr, String> {
        match self.peek().clone() {
            Token::Punct(op) if matches!(op.as_str(), "!" | "-" | "+") => {
                self.next();
                let inner = self.parse_unary()?;
                Ok(Expr::Unary {
                    op,
                    expr: Box::new(inner),
                })
            }
            Token::Ident(kw) if kw == "typeof" => {
                self.next();
                let inner = self.parse_unary()?;
                Ok(Expr::Unary {
                    op: kw,
                    expr: Box::new(inner),
                })
            }
            _ => self.parse_postfix(),
        }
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
            } else if self.eat_punct("++") {
                expr = Expr::Assign {
                    target: Box::new(expr.clone()),
                    value: Box::new(Expr::Binary {
                        op: "+".to_string(),
                        left: Box::new(expr),
                        right: Box::new(Expr::Literal(JsValue::Number(1.0))),
                    }),
                };
            } else if self.eat_punct("--") {
                expr = Expr::Assign {
                    target: Box::new(expr.clone()),
                    value: Box::new(Expr::Binary {
                        op: "-".to_string(),
                        left: Box::new(expr),
                        right: Box::new(Expr::Literal(JsValue::Number(1.0))),
                    }),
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
                "function" => {
                    if matches!(self.peek(), Token::Ident(_)) {
                        self.next();
                    }
                    self.eat_punct("(");
                    let mut params = Vec::new();
                    while !matches!(self.peek(), Token::Eof) && !self.eat_punct(")") {
                        if let Token::Ident(p) = self.next() {
                            params.push(p);
                        }
                        self.eat_punct(",");
                    }
                    let body = Box::new(self.parse_stmt()?);
                    Ok(Expr::Literal(JsValue::Function { params, body }))
                }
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
            r##"
            function greet(name) {
                return "Atkcat " + name;
            }
            const el = document.getElementById("title");
            el.textContent = greet("Ready");
            el.style.color = "#2563eb";
            console.log("updated:", el.textContent);
            "##,
            &mut doc,
        )
        .unwrap();

        let title = doc.get_element_by_id("title").unwrap();
        assert_eq!(doc.text_content(title), "Atkcat Ready");
        assert_eq!(js.console_logs, vec!["updated: Atkcat Ready"]);
    }

    #[test]
    fn supports_inner_html_classlist_events_storage_and_timers() {
        let mut doc = parse_html(r#"<html><body><div id="app"></div></body></html>"#);
        let mut js = JsRuntime::new();
        js.eval(
            r##"
            localStorage.setItem("theme", "dark");
            const app = document.getElementById("app");
            app.innerHTML = "<button id='btn'>Click</button>";
            const btn = document.querySelector("#btn");
            btn.classList.add("primary");
            function onClick(e) {
                btn.textContent = "Clicked:" + localStorage.getItem("theme");
            }
            btn.addEventListener("click", onClick);
            requestAnimationFrame(function(ts) {
                console.log("frame");
            });
            "##,
            &mut doc,
        )
        .unwrap();

        let btn = doc.get_element_by_id("btn").unwrap();
        js.dispatch_event(Some(btn), "click", &mut doc);
        assert_eq!(doc.text_content(btn), "Clicked:dark");
        js.tick_frames(&mut doc);
        assert_eq!(js.console_logs, vec!["frame"]);
    }
}
