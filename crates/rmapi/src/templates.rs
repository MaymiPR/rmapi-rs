//! Page templates (lines, planners, music paper ...) drawn from the reMarkable's own `.template` files.
//!
//! The tablet does not sync its templates; a page only names the one it uses ("P Lines medium"). On software 3.x every
//! template is a `.template` file, JSON describing paths and text, in `/usr/share/remarkable/templates` on the tablet.
//! The owner copies those files into a folder of their own and passes it as [`Templates::from_dir`]; pages are drawn
//! over them. Nothing of reMarkable's is part of this project. Hexagon templates are drawn by the tablet itself, without a file; their measures are built in.
//!
//! Format reference: RemarkableCustomTemplates, docs/template-format.md
//! (<https://github.com/cuttlefisch/RemarkableCustomTemplates>). This follows the same reading as rmObsidian's
//! `rm_templates.py`, which was checked against pages of a Paper Pro Move with software 3.29.

use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// What drawing a template gives when it fails: why.
type R<T> = std::result::Result<T, String>;

/// One piece of a path, in page units (y down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    /// Move to `(x, y)`.
    M(f64, f64),
    /// A line to `(x, y)`.
    L(f64, f64),
    /// A cubic curve: two control points, then the end point.
    C(f64, f64, f64, f64, f64, f64),
    /// Close the path.
    Z,
}

/// A colour: red, green and blue from 0 to 1.
pub type Rgb = (f64, f64, f64);

/// A path, stroked, filled or both.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    /// The pieces of the path.
    pub segs: Vec<Seg>,
    /// The colour of its outline, if it has one.
    pub stroke: Option<Rgb>,
    /// The colour inside it, if it is filled.
    pub fill: Option<Rgb>,
    /// The width of its outline, in page units.
    pub width: f64,
}

/// A line of text of a template; `y` is its baseline.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    /// Where the text starts.
    pub x: f64,
    /// Its baseline.
    pub y: f64,
    /// The font size, in page units.
    pub size: f64,
    /// The text.
    pub text: String,
}

/// What a template draws on a page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawn {
    /// Its paths.
    pub shapes: Vec<Shape>,
    /// Its lines of text.
    pub labels: Vec<Label>,
}

// ---------------------------------------------------------------- where the files are

/// Parsed template files by name, with the time each file was changed.
type Cache = HashMap<String, (Option<SystemTime>, Arc<Value>)>;

/// Where the `.template` files come from: a folder the owner fills, or none. Files are read when a page needs them,
/// and read again when they change.
#[derive(Default)]
pub struct Templates {
    dir: Option<PathBuf>,
    cache: Mutex<Cache>,
}

impl std::fmt::Debug for Templates {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Templates").field("dir", &self.dir).finish()
    }
}

impl Templates {
    /// No template files: only the templates the tablet draws without a file (the hexagons), and the ruling the
    /// export falls back to for lines, grids and dots.
    pub fn none() -> Templates {
        Templates::default()
    }

    /// The `.template` files in `dir`.
    pub fn from_dir(dir: impl Into<PathBuf>) -> Templates {
        Templates { dir: Some(dir.into()), ..Default::default() }
    }

    /// The folder, if there is one.
    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// The names of the templates in the folder, sorted, with the size of each file.
    pub fn list(&self) -> Vec<(String, u64)> {
        let Some(dir) = &self.dir else { return Vec::new() };
        let mut out: Vec<(String, u64)> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().strip_suffix(".template")?.to_string();
                Some((name, e.metadata().ok()?.len()))
            })
            .collect();
        out.sort();
        out
    }

    /// The parsed template file `name`, read again when it changed.
    fn load(&self, name: &str) -> Option<Arc<Value>> {
        if !valid_name(name) {
            return None;
        }
        let path = self.dir.as_ref()?.join(format!("{name}.template"));
        let modified = std::fs::metadata(&path).ok()?.modified().ok();
        if let Some((m, v)) = self.cache.lock().ok()?.get(name)
            && *m == modified
        {
            return Some(v.clone());
        }
        let v: Value = match std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|d| serde_json::from_slice(&d).map_err(|e| e.to_string()))
        {
            Ok(v) => v,
            Err(e) => {
                log::warn!("page template {name:?} could not be read: {e}");
                return None;
            }
        };
        let v = Arc::new(v);
        self.cache.lock().ok()?.insert(name.to_string(), (modified, v.clone()));
        Some(v)
    }

    /// Whether `name` can be drawn: a template file is there, or it is one the tablet draws itself.
    pub fn known(&self, name: &str) -> bool {
        hexagon(name).is_some() || self.load(name).is_some()
    }

    /// Draws the template `name` for a screen of `width` x `screen_h`, covering the page down to `height` (a page
    /// can be longer than the screen). A landscape page passes its turned view, wider than high. None: no such
    /// template here.
    pub fn render(&self, name: &str, width: f64, screen_h: f64, height: f64) -> Option<Drawn> {
        let view = View(0.0, width, 0.0, height.max(screen_h));
        if let Some((side, x, y)) = hexagon(name) {
            return Some(hexagons(side, width / 2.0 + x, y, view));
        }
        let t = self.load(name)?;
        let names = names_of(&t, width, screen_h);
        let mut cx = Ctx { view, out: Drawn::default(), budget: BUDGET };
        let items = t.get("items").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
        match draw_items(items, &names, 0.0, 0.0, &mut cx) {
            Ok(()) => Some(cx.out),
            Err(e) => {
                log::warn!("page template {name:?} could not be drawn: {e}");
                None
            }
        }
    }
}

/// A template's name as a file name: the name a page gives, which must not reach outside the folder.
pub fn valid_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= 200
        && !name.contains(['/', '\\', '\0'])
        && !name.starts_with('.')
        && !name.chars().any(char::is_control)
}

/// Checks a template file's text: JSON with a list of items that draws on a portrait page within the budget.
pub fn validate(data: &[u8]) -> crate::error::Result<()> {
    let bad = |e: String| crate::error::Error::Invalid(format!("not a template: {e}"));
    let v: Value = serde_json::from_slice(data).map_err(|e| bad(e.to_string()))?;
    let Some(items) = v.get("items").and_then(Value::as_array) else {
        return Err(bad("it has no \"items\"".into()));
    };
    let (w, h) = (1404.0, 1872.0);
    let mut cx = Ctx { view: View(0.0, w, 0.0, h), out: Drawn::default(), budget: BUDGET };
    draw_items(items, &names_of(&v, w, h), 0.0, 0.0, &mut cx).map_err(bad)
}

/// How much one drawing of a template may hold: a unit for every group tile, shape, path segment and label.
const BUDGET: usize = 1_000_000;

// ---------------------------------------------------------------- expressions

/// Constants and sizes an expression can name: numbers, or colours ("#rrggbb").
#[derive(Clone, Default)]
struct Names(HashMap<String, Val>);

#[derive(Clone, Debug)]
enum Val {
    Num(f64),
    Text(String),
}

impl Names {
    fn set(&mut self, k: &str, v: f64) {
        self.0.insert(k.to_string(), Val::Num(v));
    }
    fn num(&self, k: &str) -> Option<f64> {
        match self.0.get(k) {
            Some(Val::Num(v)) => Some(*v),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Id(String),
    Op(&'static str),
}

/// The most tokens an expression may have, and how deep its parentheses and signs may nest.
const MAX_TOKENS: usize = 1024;
const MAX_DEPTH: usize = 64;

fn tokens(text: &str) -> R<Vec<Tok>> {
    const OPS: [&str; 18] =
        ["&&", "||", "==", "!=", ">=", "<=", "-", "+", "*", "/", "(", ")", "?", ":", "<", ">", "!", ","];
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if out.len() >= MAX_TOKENS {
            return Err("an expression is too long".to_string());
        }
        let c = b[i] as char;
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || (c == '.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            let s = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            out.push(Tok::Num(text[s..i].parse().map_err(|_| format!("bad number in {text:?}"))?));
        } else if c.is_ascii_alphabetic() || c == '_' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push(Tok::Id(text[s..i].to_string()));
        } else if let Some(op) = OPS.iter().find(|op| text[i..].starts_with(**op)) {
            out.push(Tok::Op(op));
            i += op.len();
        } else {
            return Err(format!("bad expression {text:?}"));
        }
    }
    Ok(out)
}

/// A small, safe evaluator: + - * / ( ), comparisons, && || ! and ?: over numbers.
struct Expr<'a> {
    toks: Vec<Tok>,
    i: usize,
    names: &'a Names,
    /// how deep the evaluation is nested now
    depth: usize,
}

const LEVELS: [&[&str]; 6] = [&["||"], &["&&"], &["==", "!="], &["<", ">", "<=", ">="], &["+", "-"], &["*", "/"]];

impl Expr<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.i)
    }
    fn is_op(&self, op: &str) -> bool {
        matches!(self.peek(), Some(Tok::Op(o)) if *o == op)
    }
    fn take(&mut self, op: &str) -> R<()> {
        if !self.is_op(op) {
            return Err(format!("expected {op}"));
        }
        self.i += 1;
        Ok(())
    }
    /// Runs `f` one level deeper, failing past [`MAX_DEPTH`].
    fn nested(&mut self, f: impl FnOnce(&mut Self) -> R<f64>) -> R<f64> {
        if self.depth >= MAX_DEPTH {
            return Err("an expression is nested too deep".to_string());
        }
        self.depth += 1;
        let v = f(self);
        self.depth -= 1;
        v
    }
    fn ternary(&mut self) -> R<f64> {
        self.nested(Self::ternary_here)
    }
    fn ternary_here(&mut self) -> R<f64> {
        let cond = self.binary(0)?;
        if self.is_op("?") {
            self.i += 1;
            let a = self.ternary()?;
            self.take(":")?;
            let b = self.ternary()?;
            return Ok(if cond != 0.0 { a } else { b });
        }
        Ok(cond)
    }
    fn binary(&mut self, level: usize) -> R<f64> {
        if level == LEVELS.len() {
            return self.unary();
        }
        let mut left = self.binary(level + 1)?;
        while let Some(Tok::Op(op)) = self.peek().cloned() {
            if !LEVELS[level].contains(&op) {
                break;
            }
            self.i += 1;
            let right = self.binary(level + 1)?;
            let b = |v: bool| if v { 1.0 } else { 0.0 };
            left = match op {
                "||" => b(left != 0.0 || right != 0.0),
                "&&" => b(left != 0.0 && right != 0.0),
                "==" => b(left == right),
                "!=" => b(left != right),
                "<" => b(left < right),
                ">" => b(left > right),
                "<=" => b(left <= right),
                ">=" => b(left >= right),
                "+" => left + right,
                "-" => left - right,
                "*" => left * right,
                _ => {
                    if right != 0.0 {
                        left / right
                    } else {
                        0.0
                    }
                }
            };
        }
        Ok(left)
    }
    fn unary(&mut self) -> R<f64> {
        self.nested(Self::unary_here)
    }
    fn unary_here(&mut self) -> R<f64> {
        match self.peek().cloned() {
            Some(Tok::Op("-")) => {
                self.i += 1;
                Ok(-self.unary()?)
            }
            Some(Tok::Op("+")) => {
                self.i += 1;
                self.unary()
            }
            Some(Tok::Op("!")) => {
                self.i += 1;
                Ok(if self.unary()? == 0.0 { 1.0 } else { 0.0 })
            }
            Some(Tok::Op("(")) => {
                self.i += 1;
                let v = self.ternary()?;
                self.take(")")?;
                Ok(v)
            }
            Some(Tok::Num(n)) => {
                self.i += 1;
                Ok(n)
            }
            Some(Tok::Id(id)) => {
                self.i += 1;
                self.names.num(&id).ok_or_else(|| format!("unknown name {id}"))
            }
            _ => Err("unexpected end".to_string()),
        }
    }
}

fn eval_str(text: &str, names: &Names) -> R<f64> {
    let mut e = Expr { toks: tokens(text)?, i: 0, names, depth: 0 };
    let v = e.ternary()?;
    if e.i != e.toks.len() {
        return Err(format!("unexpected token in {text:?}"));
    }
    Ok(v)
}

fn ev(v: &Value, names: &Names) -> R<f64> {
    match v {
        Value::Number(n) => Ok(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => eval_str(s, names),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        _ => Err(format!("not a number: {v}")),
    }
}

fn ev_or(v: Option<&Value>, names: &Names, default: f64) -> R<f64> {
    v.map(|v| ev(v, names)).unwrap_or(Ok(default))
}

fn hex(s: &str) -> Option<Rgb> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 && h.len() != 8 {
        return None;
    }
    let c = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok().map(|v| v as f64 / 255.0);
    Some((c(0)?, c(2)?, c(4)?))
}

/// A colour: "#rrggbb", the name of a colour constant, or none ("none", "transparent", missing).
fn colour(v: Option<&Value>, names: &Names, default: Option<Rgb>) -> Option<Rgb> {
    match v {
        None => default,
        Some(Value::String(s)) if s.starts_with('#') => hex(s).or(default),
        Some(Value::String(s)) => match names.0.get(s) {
            Some(Val::Text(t)) => hex(t).or(default),
            _ if s == "none" || s == "transparent" => None,
            _ => default,
        },
        _ => default,
    }
}

// ---------------------------------------------------------------- drawing

/// The area that must be covered, in template units: (x from, x to, y from, y to).
#[derive(Clone, Copy)]
struct View(f64, f64, f64, f64);

/// Tile indices covering `lo..hi` along one axis, for a repeat mode.
fn tiles(start: f64, size: f64, lo: f64, hi: f64, mode: &Repeat) -> std::ops::Range<i64> {
    const MAX: i64 = 2000;
    if size <= 0.0 {
        return 0..1;
    }
    match mode {
        Repeat::Once => 0..1,
        Repeat::Count(n) => 0..(*n as i64).clamp(1, MAX),
        Repeat::Forward => 0..(((hi - start) / size).ceil() as i64).clamp(1, MAX),
        Repeat::Back => (((lo - start) / size).floor() as i64).clamp(-MAX, 0)..1,
        Repeat::Both => {
            let first = (((lo - start) / size).floor() as i64).clamp(-MAX, MAX);
            let last = (((hi - start) / size).ceil() as i64).clamp(first + 1, first + MAX);
            first..last
        }
    }
}

enum Repeat {
    Once,
    Count(f64),
    Forward,
    Back,
    Both,
}

fn repeat(v: Option<&Value>, names: &Names) -> R<Repeat> {
    Ok(match v {
        None | Some(Value::Null) => Repeat::Once,
        Some(Value::String(s)) if s == "down" || s == "right" => Repeat::Forward,
        Some(Value::String(s)) if s == "up" => Repeat::Back,
        Some(Value::String(s)) if s == "infinite" => Repeat::Both,
        Some(v) => match ev(v, names)? {
            n if n <= 0.0 => Repeat::Once,
            n => Repeat::Count(n),
        },
    })
}

struct Ctx {
    view: View,
    out: Drawn,
    /// stops a template that would draw without end
    budget: usize,
}

impl Ctx {
    /// Takes `n` units of the budget, failing when it is spent.
    fn spend(&mut self, n: usize) -> R<()> {
        self.budget = self.budget.checked_sub(n).ok_or_else(|| "too many shapes".to_string())?;
        Ok(())
    }
}

fn path(data: &[Value], names: &Names, ox: f64, oy: f64) -> R<Vec<Seg>> {
    let mut segs = Vec::new();
    let mut i = 0;
    let num = |i: &mut usize| -> R<f64> {
        let v = data.get(*i).ok_or_else(|| "path ends early".to_string())?;
        *i += 1;
        ev(v, names)
    };
    while i < data.len() {
        let cmd = data[i].as_str().unwrap_or("");
        i += 1;
        match cmd {
            "M" => segs.push(Seg::M(ox + num(&mut i)?, oy + num(&mut i)?)),
            "L" => segs.push(Seg::L(ox + num(&mut i)?, oy + num(&mut i)?)),
            "C" => {
                let p = [num(&mut i)?, num(&mut i)?, num(&mut i)?, num(&mut i)?, num(&mut i)?, num(&mut i)?];
                segs.push(Seg::C(ox + p[0], oy + p[1], ox + p[2], oy + p[3], ox + p[4], oy + p[5]));
            }
            "Z" => segs.push(Seg::Z),
            other => return Err(format!("path command {other:?} is not known")),
        }
    }
    Ok(segs)
}

fn draw_items(items: &[Value], names: &Names, ox: f64, oy: f64, cx: &mut Ctx) -> R<()> {
    for item in items {
        cx.spend(1)?;
        match item.get("type").and_then(Value::as_str) {
            Some("group") => {
                let bb = item.get("boundingBox");
                let field = |k: &str| bb.and_then(|b| b.get(k));
                let (x, y) = (ev_or(field("x"), names, 0.0)?, ev_or(field("y"), names, 0.0)?);
                let (w, h) = (ev_or(field("width"), names, 0.0)?, ev_or(field("height"), names, 0.0)?);
                let rep = item.get("repeat");
                let rows = repeat(rep.and_then(|r| r.get("rows")), names)?;
                let cols = repeat(rep.and_then(|r| r.get("columns")), names)?;
                let mut child = names.clone();
                child.set("parentWidth", w);
                child.set("parentHeight", h);
                let View(lo_x, hi_x, lo_y, hi_y) = cx.view;
                let children = item.get("children").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
                for r in tiles(oy + y, h, lo_y, hi_y, &rows) {
                    for c in tiles(ox + x, w, lo_x, hi_x, &cols) {
                        cx.spend(1)?;
                        draw_items(children, &child, ox + x + c as f64 * w, oy + y + r as f64 * h, cx)?;
                    }
                }
            }
            Some("path") => {
                let data =
                    item.get("data").and_then(Value::as_array).ok_or_else(|| "a path without data".to_string())?;
                let stroke = colour(item.get("strokeColor"), names, Some((0.0, 0.0, 0.0)));
                let fill = colour(item.get("fillColor"), names, None);
                let width = ev_or(item.get("strokeWidth"), names, 1.0)?;
                if stroke.is_some() || fill.is_some() {
                    cx.spend(data.len() + 1)?;
                    cx.out.shapes.push(Shape { segs: path(data, names, ox, oy)?, stroke, fill, width });
                }
            }
            Some("text") => {
                let text = item.get("text").and_then(Value::as_str).unwrap_or("").to_string();
                let size = ev_or(item.get("fontSize"), names, 24.0)?;
                let mut n = names.clone();
                n.set("textWidth", 0.6 * size * text.chars().count() as f64);
                let pos = item.get("position");
                let x = ev_or(pos.and_then(|p| p.get("x")), &n, 0.0)?;
                let y = ev_or(pos.and_then(|p| p.get("y")), &n, 0.0)?;
                if !text.trim().is_empty() {
                    cx.spend(1 + text.len() / 64)?;
                    cx.out.labels.push(Label { x: ox + x, y: oy + y + size, size, text });
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// The names every template starts with, then its constants in order.
fn names_of(t: &Value, w: f64, h: f64) -> Names {
    let mut names = Names::default();
    names.set("templateWidth", w);
    names.set("templateHeight", h);
    names.set("paperOriginX", w / 2.0 - h / 2.0);
    names.set("paperOriginY", 0.0);
    names.set("parentWidth", w);
    names.set("parentHeight", h);
    for entry in t.get("constants").and_then(Value::as_array).into_iter().flatten() {
        for (k, v) in entry.as_object().into_iter().flatten() {
            match v {
                Value::String(s) if s.starts_with('#') => {
                    names.0.insert(k.clone(), Val::Text(s.clone()));
                }
                other => match ev(other, &names) {
                    Ok(n) => names.set(k, n),
                    Err(_) => {
                        if let Value::String(s) = other {
                            names.0.insert(k.clone(), Val::Text(s.clone()));
                        }
                    }
                },
            }
        }
    }
    names.0.entry("foreground".into()).or_insert_with(|| Val::Text("#000000".into()));
    names.0.entry("background".into()).or_insert_with(|| Val::Text("#ffffff".into()));
    names
}

/// Pointy-top hexagons with sides of `side`, one centred at (cx, cy), covering the view.
fn hexagons(side: f64, cx: f64, cy: f64, view: View) -> Drawn {
    let col = 3f64.sqrt() * side;
    let row = 1.5 * side;
    let View(x0, x1, y0, y1) = view;
    let mut out = Drawn::default();
    let (r0, r1) = (((y0 - cy) / row).floor() as i64 - 1, ((y1 - cy) / row).ceil() as i64 + 1);
    for r in r0..=r1 {
        let y = cy + r as f64 * row;
        let shift = if r.rem_euclid(2) == 1 { col / 2.0 } else { 0.0 };
        let (c0, c1) = (((x0 - cx - shift) / col).floor() as i64 - 1, ((x1 - cx - shift) / col).ceil() as i64 + 1);
        for c in c0..=c1 {
            let x = cx + shift + c as f64 * col;
            let mut segs: Vec<Seg> = (0..6)
                .map(|k| {
                    let a = (60.0 * k as f64 - 30.0).to_radians();
                    let (px, py) = (x + side * a.cos(), y + side * a.sin());
                    if k == 0 { Seg::M(px, py) } else { Seg::L(px, py) }
                })
                .collect();
            segs.push(Seg::Z);
            out.shapes.push(Shape { segs, stroke: Some((0.0, 0.0, 0.0)), fill: None, width: 1.0 });
        }
    }
    out
}

/// The hexagon templates, which the tablet draws without a file: side, and the centre of one hexagon from the
/// middle of the page and its top. Measured on a Paper Pro Move (rmObsidian).
fn hexagon(name: &str) -> Option<(f64, f64, f64)> {
    match name {
        "P Hexagon small" => Some((25.8, -189.65, 387.8)),
        "P Hexagon medium" => Some((51.6, -100.3, 594.6)),
        "P Hexagon large" => Some((65.0, 9.3, 598.0)),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn names() -> Names {
        let mut n = Names::default();
        n.set("templateWidth", 1404.0);
        n.set("a", 2.0);
        n
    }

    #[test]
    fn expressions() {
        let n = names();
        assert_eq!(eval_str("1 + 2 * 3", &n).unwrap(), 7.0);
        assert_eq!(eval_str("(1 + 2) * 3", &n).unwrap(), 9.0);
        assert_eq!(eval_str("templateWidth / 2 - a", &n).unwrap(), 700.0);
        assert_eq!(eval_str("a > 1 ? 10 : 20", &n).unwrap(), 10.0);
        assert_eq!(eval_str("a == 3 || !0", &n).unwrap(), 1.0);
        assert_eq!(eval_str("-a + .5", &n).unwrap(), -1.5);
        assert_eq!(eval_str("4 / 0", &n).unwrap(), 0.0);
        assert!(eval_str("nope + 1", &n).is_err());
        assert!(eval_str("1 +", &n).is_err());
        assert!(eval_str("1 ; 2", &n).is_err());
    }

    #[test]
    fn expressions_have_a_depth_and_a_length_limit() {
        let n = names();
        let nest = |k: usize| format!("{}1{}", "(".repeat(k), ")".repeat(k));
        assert_eq!(eval_str(&nest(MAX_DEPTH / 2 - 1), &n).unwrap(), 1.0);
        assert!(eval_str(&nest(100_000), &n).is_err());
        assert!(eval_str(&format!("{}1", "-".repeat(100_000)), &n).is_err());
        assert!(eval_str(&"1+".repeat(MAX_TOKENS), &n).is_err());
    }

    #[test]
    fn nested_repeats_spend_the_budget() {
        let empty = serde_json::json!({"type": "group", "boundingBox": {"x": 0, "y": 0, "width": 1, "height": 1},
            "repeat": {"rows": 2000, "columns": 2000}, "children": []});
        let t = serde_json::json!({"items": [{"type": "group", "boundingBox": {"x": 0, "y": 0, "width": 1, "height": 1},
            "repeat": {"rows": 2000, "columns": 2000}, "children": [empty]}]});
        let mut cx = Ctx { view: View(0.0, 1404.0, 0.0, 1872.0), out: Drawn::default(), budget: BUDGET };
        assert!(draw_items(t["items"].as_array().unwrap(), &names_of(&t, 1404.0, 1872.0), 0.0, 0.0, &mut cx).is_err());
        assert!(validate(t.to_string().as_bytes()).is_err());
    }

    #[test]
    fn a_template_is_valid_when_it_draws() {
        assert!(validate(lines_template().to_string().as_bytes()).is_ok());
        assert!(validate(br#"{"items": [{"type": "path", "data": ["M", "nope", 0]}]}"#).is_err());
        assert!(validate(br#"{"name": "no items"}"#).is_err());
    }

    #[test]
    fn names_stay_in_the_folder() {
        assert!(valid_name("P Lines medium"));
        assert!(valid_name("LS Dots S"));
        for bad in ["../x", "a/b", "a\\b", ".hidden", "", "  ", "a\0b"] {
            assert!(!valid_name(bad), "{bad:?}");
        }
    }

    pub fn lines_template() -> Value {
        serde_json::json!({
            "name": "Lines", "orientation": "portrait",
            "constants": [{"pitch": 70}, {"top": "pitch * 2"}, {"ink": "#808080"}],
            "items": [{
                "type": "group",
                "boundingBox": {"x": 0, "y": "top", "width": "templateWidth", "height": "pitch"},
                "repeat": {"rows": "down"},
                "children": [{"type": "path", "strokeColor": "ink", "strokeWidth": 2, "data": ["M", 0, 0, "L", "parentWidth", 0]}]
            }, {
                "type": "text", "text": "Notes", "fontSize": 30, "position": {"x": "templateWidth - textWidth - 20", "y": 10}
            }]
        })
    }

    #[test]
    fn a_repeated_group_covers_the_page() {
        let t = lines_template();
        let names = names_of(&t, 1404.0, 1872.0);
        let mut cx = Ctx { view: View(0.0, 1404.0, 0.0, 1872.0), out: Drawn::default(), budget: 1000 };
        draw_items(t["items"].as_array().unwrap(), &names, 0.0, 0.0, &mut cx).unwrap();
        // lines every 70 from 140 down to the bottom of the page
        let ys: Vec<f64> = cx
            .out
            .shapes
            .iter()
            .map(|s| match s.segs[0] {
                Seg::M(_, y) => y,
                _ => -1.0,
            })
            .collect();
        assert_eq!(ys.first(), Some(&140.0));
        assert!(*ys.last().unwrap() >= 1872.0 - 70.0 && *ys.last().unwrap() < 1872.0 + 70.0);
        assert_eq!(cx.out.shapes[0].segs[1], Seg::L(1404.0, 140.0));
        assert_eq!(cx.out.shapes[0].stroke, Some((128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0)));
        assert_eq!(cx.out.shapes[0].width, 2.0);
        let label = &cx.out.labels[0];
        assert_eq!((label.text.as_str(), label.y), ("Notes", 40.0));
        assert_eq!(label.x, 1404.0 - 0.6 * 30.0 * 5.0 - 20.0);
        // a longer page gets more lines
        let mut long = Ctx { view: View(0.0, 1404.0, 0.0, 3744.0), out: Drawn::default(), budget: 1000 };
        draw_items(t["items"].as_array().unwrap(), &names, 0.0, 0.0, &mut long).unwrap();
        assert!(long.out.shapes.len() > cx.out.shapes.len() * 2 - 4);
    }

    #[test]
    fn a_template_that_never_ends_is_stopped() {
        let t = serde_json::json!({"items": [{"type": "group", "boundingBox": {"x": 0, "y": 0, "width": 1, "height": 1},
            "repeat": {"rows": "infinite", "columns": "infinite"},
            "children": [{"type": "path", "data": ["M", 0, 0, "L", 1, 1]}]}]});
        let mut cx = Ctx { view: View(0.0, 1404.0, 0.0, 1872.0), out: Drawn::default(), budget: 5000 };
        assert!(draw_items(t["items"].as_array().unwrap(), &names_of(&t, 1404.0, 1872.0), 0.0, 0.0, &mut cx).is_err());
    }

    #[test]
    fn templates_come_from_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Test lines.template"), serde_json::to_vec(&lines_template()).unwrap()).unwrap();
        let t = Templates::from_dir(dir.path());
        assert!(t.known("Test lines"));
        assert!(!t.known("Not there"));
        assert!(!t.known("../Test lines"));
        assert!(t.render("Test lines", 1404.0, 1872.0, 1872.0).is_some_and(|d| d.shapes.len() > 20));
        assert!(t.list().iter().any(|(n, _)| n == "Test lines"));
        // a landscape template is drawn across its turned view, wider than high
        let mut wide = lines_template();
        wide["orientation"] = "landscape".into();
        std::fs::write(dir.path().join("LS Test lines.template"), serde_json::to_vec(&wide).unwrap()).unwrap();
        let d = t.render("LS Test lines", 1872.0, 1404.0, 1404.0).unwrap();
        let rows: Vec<(f64, f64)> = d
            .shapes
            .iter()
            .filter_map(|s| match s.segs.as_slice() {
                [Seg::M(_, y), Seg::L(x, _), ..] => Some((*x, *y)),
                _ => None,
            })
            .collect();
        assert!(rows.len() > 10 && rows.iter().all(|(x, y)| *x == 1872.0 && *y <= 1404.0 + 70.0), "{rows:?}");
        assert!(Templates::none().known("P Hexagon medium"));
        assert!(!Templates::none().known("Test lines"));
        let hex = Templates::none().render("P Hexagon medium", 1404.0, 1872.0, 1872.0).unwrap();
        assert!(hex.shapes.len() > 100 && hex.shapes.iter().all(|s| s.segs.len() == 7));
        assert!(validate(br#"{"items": []}"#).is_ok());
        assert!(validate(br#"{"name": "x"}"#).is_err());
        assert!(validate(b"not json").is_err());
    }
}
