//! What an expression may not do, found by walking it once (D-080).

use cel::common::ast::{
    operators, CallExpr, EntryExpr, Expr, IdedEntryExpr, IdedExpr, LiteralValue,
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

struct Walk<'a> {
    env: &'a Env,
    loop_variables: Vec<&'a str>,
    patterns: Vec<String>,
}

impl<'a> Walk<'a> {
    fn expr(&mut self, expr: &'a IdedExpr) -> Result<(), String> {
        if let Expr::Call(call) = &expr.expr {
            self.call(call)?;
        }
        if let Expr::Comprehension(c) = &expr.expr {
            self.range(&c.iter_range)?;
            let outer = self.loop_variables.len();
            self.loop_variables.extend([&*c.iter_var, &*c.accu_var]);
            self.loop_variables.extend(c.iter_var2.as_deref());
            for part in [&c.accu_init, &c.loop_cond, &c.loop_step, &c.result] {
                self.expr(part)?;
            }
            self.loop_variables.truncate(outer);
            return self.expr(&c.iter_range);
        }
        children(expr).into_iter().try_for_each(|e| self.expr(e))
    }

    fn call(&mut self, call: &CallExpr) -> Result<(), String> {
        let name = call.func_name.as_str();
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

    /// Keeps every value an expression can build within its own length times
    /// the size of its variables: a loop variable is then part of a variable,
    /// or of something built from variables outside every loop.
    fn range(&self, range: &IdedExpr) -> Result<(), String> {
        if is_path(range) || !self.computes_in_a_loop(range) {
            return Ok(());
        }
        Err(
            "a loop cannot run over a value computed by or in another loop; \
             loop over the variable itself and combine the conditions, as in \
             'xs.exists(x, a && b)' for 'xs.filter(x, a).exists(x, b)'"
                .into(),
        )
    }

    fn computes_in_a_loop(&self, expr: &IdedExpr) -> bool {
        match &expr.expr {
            Expr::Comprehension(_) => true,
            Expr::Ident(name) => self.loop_variables.contains(&name.as_str()),
            _ => children(expr)
                .into_iter()
                .any(|e| self.computes_in_a_loop(e)),
        }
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
