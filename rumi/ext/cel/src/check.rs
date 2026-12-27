//! What an expression may not do, found by walking it once (D-080).

use cel::common::ast::{
    operators, CallExpr, ComprehensionExpr, EntryExpr, Expr, IdedEntryExpr, IdedExpr, LiteralValue,
};
use cel::Env;

/// The regex patterns the expression names.
///
/// # Errors
///
/// What was refused, and what to write instead.
pub(crate) fn check(expr: &IdedExpr, env: &Env) -> Result<Vec<String>, String> {
    let mut walk = Walk {
        env,
        loop_variables: Vec::new(),
        patterns: Vec::new(),
    };
    walk.expr(expr)?;
    Ok(walk.patterns)
}

const BUILDS: &str = "a loop cannot build a value: inside one, use no 'map', no '+', and no \
     list or map holding anything but literals; for 'xs.map(x, x.a)' write \
     'xs.exists(x, x.a == ...)', and for 'x in [a, 'b']' write 'x == a || x == 'b''";

struct Walk<'a> {
    env: &'a Env,
    loop_variables: Vec<&'a str>,
    patterns: Vec<String>,
}

impl<'a> Walk<'a> {
    fn expr(&mut self, expr: &'a IdedExpr) -> Result<(), String> {
        match &expr.expr {
            Expr::Comprehension(c) => return self.comprehension(c),
            Expr::Call(call) => self.call(call)?,
            Expr::List(_) | Expr::Map(_) | Expr::Struct(_)
                if self.in_loop() && !is_constant(expr) =>
            {
                return Err(BUILDS.into())
            }
            _ => {}
        }
        children(expr).into_iter().try_for_each(|e| self.expr(e))
    }

    fn in_loop(&self) -> bool {
        !self.loop_variables.is_empty()
    }

    /// A loop variable is always a part of one variable, or a literal, because
    /// of what a range may be. With nothing built inside a loop, no value then
    /// outgrows the expression's length times the variables' size.
    fn comprehension(&mut self, c: &'a ComprehensionExpr) -> Result<(), String> {
        self.range(&c.iter_range)?;
        self.expr(&c.iter_range)?;
        self.expr(&c.accu_init)?;
        let outer = self.loop_variables.len();
        self.loop_variables.push(&c.iter_var);
        self.expr(&c.loop_cond)?;
        // The step of `filter` is `keep ? result + [x] : result`, and that of
        // `exists_one` is `found ? result + 1 : result`.
        match &c.loop_step.expr {
            Expr::Call(step)
                if step.func_name == operators::CONDITIONAL
                    && keeps_or_counts(&step.args[1], c) =>
            {
                self.expr(&step.args[0])?;
            }
            _ => self.expr(&c.loop_step)?,
        }
        self.expr(&c.result)?;
        self.loop_variables.truncate(outer);
        Ok(())
    }

    fn call(&mut self, call: &CallExpr) -> Result<(), String> {
        let name = call.func_name.as_str();
        if name == operators::ADD && self.in_loop() {
            return Err(BUILDS.into());
        }
        // What `optMap` and `optFlatMap` expand to. They stay defined with
        // optional syntax off, and could then never give an answer.
        if name == "hasValue" {
            return Err("optional values are not supported; use 'has()'".into());
        }
        if name == "matches" {
            // `text.matches(pattern)`, or `matches(text, pattern)`.
            let pattern = call.args.last().map(|arg| &arg.expr);
            let Some(Expr::Literal(LiteralValue::String(pattern))) = pattern else {
                return Err("the pattern of 'matches' must be a string literal".into());
            };
            self.patterns.push(pattern.inner().to_owned());
        } else if name.starts_with(char::is_alphabetic) && self.env.function(name).is_none() {
            return Err(format!("there is no function '{name}'"));
        }
        Ok(())
    }

    fn range(&self, range: &IdedExpr) -> Result<(), String> {
        let items = match &range.expr {
            Expr::List(list) if !self.in_loop() => list.elements.iter().collect(),
            _ if is_constant(range) => vec![],
            _ => vec![range],
        };
        if items.into_iter().all(|e| is_path(e) || is_constant(e)) {
            return Ok(());
        }
        Err(
            "a loop runs over a variable or a part of one, such as 'payload.xs', or outside \
             any other loop over a list of those; for 'xs.filter(x, a).exists(x, b)' write \
             'xs.exists(x, a && b)'"
                .into(),
        )
    }
}

/// `result + [x]` or `result + 1`, as `filter` and `exists_one` expand.
fn keeps_or_counts(expr: &IdedExpr, c: &ComprehensionExpr) -> bool {
    let is = |e: &IdedExpr, name: &str| matches!(&e.expr, Expr::Ident(n) if n == name);
    let Expr::Call(call) = &expr.expr else {
        return false;
    };
    call.func_name == operators::ADD
        && is(&call.args[0], &c.accu_var)
        && match &call.args[1].expr {
            Expr::List(list) => list.elements.iter().all(|e| is(e, &c.iter_var)),
            Expr::Literal(_) => true,
            _ => false,
        }
}

fn is_constant(expr: &IdedExpr) -> bool {
    match &expr.expr {
        Expr::Literal(_) => true,
        Expr::List(_) | Expr::Map(_) => children(expr).into_iter().all(is_constant),
        _ => false,
    }
}

/// A variable, or a part of one: `x`, `x.y`, `x[0]`.
fn is_path(expr: &IdedExpr) -> bool {
    match &expr.expr {
        Expr::Ident(_) => true,
        Expr::Select(select) => is_path(&select.operand),
        Expr::Call(call) => call.func_name == operators::INDEX && is_path(&call.args[0]),
        _ => false,
    }
}

/// The expressions directly inside this one, a comprehension's excepted.
fn children(expr: &IdedExpr) -> Vec<&IdedExpr> {
    match &expr.expr {
        Expr::Call(call) => call
            .target
            .as_deref()
            .into_iter()
            .chain(&call.args)
            .collect(),
        Expr::List(list) => list.elements.iter().collect(),
        Expr::Select(select) => vec![&select.operand],
        Expr::Map(map) => map.entries.iter().flat_map(entry).collect(),
        Expr::Struct(s) => s.entries.iter().flat_map(entry).collect(),
        Expr::Comprehension(_) | Expr::Ident(_) | Expr::Literal(_) | Expr::Unspecified => vec![],
    }
}

fn entry(entry: &IdedEntryExpr) -> Vec<&IdedExpr> {
    match &entry.expr {
        EntryExpr::StructField(field) => vec![&field.value],
        EntryExpr::MapEntry(entry) => vec![&entry.key, &entry.value],
    }
}
