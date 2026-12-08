//! The checks added with rsconstruct 0.9.216: `IllegalCatch`,
//! `DeclarationOrder`, `UnnecessaryParentheses` and
//! `SuppressWarningsHolder` (whose entries `SuppressWarningsFilter` reads
//! at the `Checker`).

use std::collections::HashSet;

use super::super::ast::NodeId;
use super::super::tables::{
    ANNOTATION, ANNOTATION_ARRAY_INIT, ANNOTATION_MEMBER_VALUE_PAIR, ANNOTATIONS, ASSIGN,
    BAND_ASSIGN, BOR, BOR_ASSIGN, BSR_ASSIGN, BXOR_ASSIGN, COMPACT_CTOR_DEF, CTOR_DEF, DIV_ASSIGN,
    DOT, EXPR, FOR_EACH_CLAUSE, FOR_INIT, IDENT, LAMBDA, LITERAL_CATCH, LITERAL_FALSE,
    LITERAL_NULL, LITERAL_RETURN, LITERAL_STATIC, LITERAL_TRUE, LPAREN, METHOD_DEF, MINUS_ASSIGN,
    MOD_ASSIGN, MODIFIERS, NUM_DOUBLE, NUM_FLOAT, NUM_INT, NUM_LONG, OBJBLOCK, PARAMETER_DEF,
    PLUS_ASSIGN, RPAREN, SL_ASSIGN, SLIST, SR_ASSIGN, STAR_ASSIGN, STRING_LITERAL,
    TEXT_BLOCK_LITERAL_BEGIN, TYPE, VARIABLE_DEF,
};
use super::{Check, Crash, Ctx, State};
use crate::engines::checkstyle::message::Arg;

/// `UnnecessaryParenthesesCheck`'s default (and acceptable) tokens.
pub const UNNECESSARY_PARENTHESES_TOKENS: [u16; 24] = [
    EXPR,
    IDENT,
    NUM_DOUBLE,
    NUM_FLOAT,
    NUM_INT,
    NUM_LONG,
    STRING_LITERAL,
    LITERAL_NULL,
    LITERAL_FALSE,
    LITERAL_TRUE,
    ASSIGN,
    BAND_ASSIGN,
    BOR_ASSIGN,
    BSR_ASSIGN,
    BXOR_ASSIGN,
    DIV_ASSIGN,
    MINUS_ASSIGN,
    MOD_ASSIGN,
    PLUS_ASSIGN,
    SL_ASSIGN,
    SR_ASSIGN,
    STAR_ASSIGN,
    LAMBDA,
    TEXT_BLOCK_LITERAL_BEGIN,
];

const LITERALS: [u16; 9] = [
    NUM_DOUBLE,
    NUM_FLOAT,
    NUM_INT,
    NUM_LONG,
    STRING_LITERAL,
    LITERAL_NULL,
    LITERAL_FALSE,
    LITERAL_TRUE,
    TEXT_BLOCK_LITERAL_BEGIN,
];

const ASSIGNMENTS: [u16; 12] = [
    ASSIGN,
    BAND_ASSIGN,
    BOR_ASSIGN,
    BSR_ASSIGN,
    BXOR_ASSIGN,
    DIV_ASSIGN,
    MINUS_ASSIGN,
    MOD_ASSIGN,
    PLUS_ASSIGN,
    SL_ASSIGN,
    SR_ASSIGN,
    STAR_ASSIGN,
];

pub const DECLARATION_ORDER_TOKENS: [u16; 6] = [
    CTOR_DEF,
    METHOD_DEF,
    MODIFIERS,
    OBJBLOCK,
    VARIABLE_DEF,
    COMPACT_CTOR_DEF,
];

const STATE_STATIC_VARIABLE_DEF: i32 = 1;
const STATE_INSTANCE_VARIABLE_DEF: i32 = 2;
const STATE_CTOR_DEF: i32 = 3;
const STATE_METHOD_DEF: i32 = 4;

/// checkstyle's `Scope`, in its declaration order (`compareTo`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scope {
    Public = 1,
    Protected = 2,
    Package = 3,
    Private = 4,
}

/// `DeclarationOrderCheck.ScopeState`.
pub struct ScopeState {
    current_scope_state: i32,
    declaration_access: Scope,
}

/// A `@SuppressWarnings` entry: a check name and the text range of what
/// the annotation annotates (lines 1-based, columns 0-based, as the AST
/// has them).
#[derive(Clone, Debug)]
pub struct SuppressEntry {
    pub check_name: String,
    pub first_line: i32,
    pub first_column: i32,
    pub last_line: i32,
    pub last_column: i32,
}

/// `SuppressWarningsHolder.isSuppressed` for a message of `source` (the
/// check's name without `Check`, as messages are tagged) at `line` and
/// `column` (1-based, tabs expanded, 0 for a line-only message).
pub fn is_suppressed(
    entries: &[SuppressEntry],
    source: &str,
    module_id: Option<&str>,
    line: i32,
    column: i32,
) -> bool {
    let alias = source.to_lowercase();
    entries.iter().any(|entry| {
        let after_start = entry.first_line < line
            || entry.first_line == line && (column == 0 || entry.first_column <= column);
        let before_end =
            entry.last_line > line || entry.last_line == line && entry.last_column >= column;
        let name_matches =
            entry.check_name == "all" || java_equals_ignore_case(&entry.check_name, &alias);
        let id_matches = module_id.is_some_and(|id| id == entry.check_name);
        after_start && before_end && (name_matches || id_matches)
    })
}

/// `Character.toUpperCase` / `toLowerCase`: one char to one char.
fn upper(c: char) -> char {
    let mut it = c.to_uppercase();
    match (it.next(), it.next()) {
        (Some(u), None) => u,
        _ => c,
    }
}

fn lower(c: char) -> char {
    let mut it = c.to_lowercase();
    match (it.next(), it.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

/// `String.equalsIgnoreCase`.
fn java_equals_ignore_case(a: &str, b: &str) -> bool {
    a.encode_utf16().count() == b.encode_utf16().count()
        && a.chars().count() == b.chars().count()
        && a.chars()
            .zip(b.chars())
            .all(|(x, y)| x == y || upper(x) == upper(y) || lower(upper(x)) == lower(upper(y)))
}

/// `DetailAstImpl.toString`, as an exception message shows a node.
fn node_string(ctx: &Ctx, node: NodeId) -> String {
    format!(
        "{}[{}x{}]",
        ctx.ast.text(node),
        ctx.ast.line(node),
        ctx.ast.column(node)
    )
}

/// `ScopeUtil.getScopeFromMods`.
fn scope_from_mods(ctx: &Ctx, mods: NodeId) -> Scope {
    for token in ctx.ast.children(mods) {
        match ctx.ast.text(token) {
            "public" => return Scope::Public,
            "protected" => return Scope::Protected,
            "private" => return Scope::Private,
            _ => {}
        }
    }
    Scope::Package
}

/// `ScopeUtil.isClassFieldDef`.
fn is_class_field_def(ctx: &Ctx, node: NodeId) -> bool {
    ctx.ty(node) == VARIABLE_DEF
        && !ctx
            .ast
            .parent(node)
            .is_some_and(|p| matches!(ctx.ty(p), SLIST | FOR_INIT | FOR_EACH_CLAUSE))
}

/// The text of a Java string, cut to 25 UTF-16 units and closed with
/// `..."` when longer (`UnnecessaryParenthesesCheck.chopString`).
fn chop_string(value: &str) -> String {
    const MAX_QUOTED_LENGTH: usize = 25;
    let units: Vec<u16> = value.encode_utf16().collect();
    if units.len() > MAX_QUOTED_LENGTH {
        format!(
            "{}...\"",
            String::from_utf16_lossy(&units[..MAX_QUOTED_LENGTH])
        )
    } else {
        value.to_string()
    }
}

/// Java's `\R` replaced by the two characters `\n`.
fn replace_line_breaks(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str("\\n");
            }
            '\n' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}' => out.push_str("\\n"),
            _ => out.push(c),
        }
    }
    out
}

impl Check<'_> {
    pub(super) fn illegal_catch(
        &mut self,
        ctx: &Ctx,
        ast: NodeId,
        illegal_class_names: &HashSet<String>,
    ) -> Result<(), Crash> {
        let parameter_def = Ctx::some(ctx.find(ast, PARAMETER_DEF))?;
        let exc_type_parent = Ctx::some(ctx.find(parameter_def, TYPE))?;
        let mut types = Vec::new();
        exception_types(ctx, exc_type_parent, &mut types)?;
        for exc_type in types {
            let name = ctx.full_ident(exc_type)?.0;
            if illegal_class_names.contains(&name) {
                self.log(ctx, ast, "illegal.catch", vec![Arg::Str(name)])?;
            }
        }
        Ok(())
    }

    pub(super) fn declaration_order_visit(
        &mut self,
        ctx: &Ctx,
        ast: NodeId,
        ignore_constructors: bool,
        ignore_modifiers: bool,
    ) -> Result<(), Crash> {
        let parent = ctx.parent(ast)?;
        let parent_type = ctx.ty(parent);
        match ctx.ty(ast) {
            OBJBLOCK => {
                if let State::DeclarationOrder { scope_states, .. } = &mut self.state {
                    scope_states.push(ScopeState {
                        current_scope_state: STATE_STATIC_VARIABLE_DEF,
                        declaration_access: Scope::Public,
                    });
                }
            }
            MODIFIERS => {
                if parent_type == VARIABLE_DEF && ctx.ty(ctx.parent(parent)?) == OBJBLOCK {
                    self.declaration_order_modifiers(ctx, ast, ignore_modifiers)?;
                }
            }
            CTOR_DEF | COMPACT_CTOR_DEF => {
                if parent_type == OBJBLOCK {
                    let State::DeclarationOrder { scope_states, .. } = &mut self.state else {
                        return Ok(());
                    };
                    let state = scope_states
                        .last_mut()
                        .ok_or_else(|| super::NPE.to_string())?;
                    if state.current_scope_state > STATE_CTOR_DEF {
                        if !ignore_constructors {
                            self.log(ctx, ast, "declaration.order.constructor", vec![])?;
                        }
                    } else {
                        state.current_scope_state = STATE_CTOR_DEF;
                    }
                }
            }
            METHOD_DEF => {
                if parent_type == OBJBLOCK
                    && let State::DeclarationOrder { scope_states, .. } = &mut self.state
                {
                    let state = scope_states
                        .last_mut()
                        .ok_or_else(|| super::NPE.to_string())?;
                    state.current_scope_state = STATE_METHOD_DEF;
                }
            }
            VARIABLE_DEF => {
                if is_class_field_def(ctx, ast)
                    && let State::DeclarationOrder {
                        class_field_names, ..
                    } = &mut self.state
                {
                    let ident = Ctx::some(ctx.find(ast, IDENT))?;
                    class_field_names.insert(ctx.ast.text(ident).to_string());
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn declaration_order_modifiers(
        &mut self,
        ctx: &Ctx,
        ast: NodeId,
        ignore_modifiers: bool,
    ) -> Result<(), Crash> {
        // processModifiersState
        let is_static = ctx.find(ast, LITERAL_STATIC).is_some();
        let (current, access) = match &self.state {
            State::DeclarationOrder { scope_states, .. } => {
                let s = scope_states.last().ok_or_else(|| super::NPE.to_string())?;
                (s.current_scope_state, s.declaration_access)
            }
            _ => return Ok(()),
        };
        let mut is_state_valid = true;
        let mut new_state = None;
        let mut new_access = None;
        if is_static {
            if current > STATE_STATIC_VARIABLE_DEF {
                if !ignore_modifiers || current > STATE_INSTANCE_VARIABLE_DEF {
                    is_state_valid = false;
                    self.log(ctx, ast, "declaration.order.static", vec![])?;
                }
            } else {
                new_state = Some(STATE_STATIC_VARIABLE_DEF);
            }
        } else if current > STATE_INSTANCE_VARIABLE_DEF {
            is_state_valid = false;
            self.log(ctx, ast, "declaration.order.instance", vec![])?;
        } else if current == STATE_STATIC_VARIABLE_DEF {
            new_access = Some(Scope::Public);
            new_state = Some(STATE_INSTANCE_VARIABLE_DEF);
        }
        let mut declaration_access = new_access.unwrap_or(access);
        // processModifiersSubState
        let mods_access = scope_from_mods(ctx, ast);
        let mut log_access = false;
        if declaration_access > mods_access {
            if is_state_valid
                && !ignore_modifiers
                && !self.is_forward_reference(ctx, ctx.parent(ast)?)?
            {
                log_access = true;
            }
        } else {
            declaration_access = mods_access;
        }
        if let State::DeclarationOrder { scope_states, .. } = &mut self.state
            && let Some(s) = scope_states.last_mut()
        {
            if let Some(state) = new_state {
                s.current_scope_state = state;
            }
            s.declaration_access = declaration_access;
        }
        if log_access {
            self.log(ctx, ast, "declaration.order.access", vec![])?;
        }
        Ok(())
    }

    /// `isForwardReference`: an identifier after the field's name names a
    /// field seen so far.
    fn is_forward_reference(&self, ctx: &Ctx, field_def: NodeId) -> Result<bool, Crash> {
        let State::DeclarationOrder {
            class_field_names, ..
        } = &self.state
        else {
            return Ok(false);
        };
        let start = Ctx::some(ctx.find(field_def, IDENT))?;
        // The subtree of every node from `start` on along its siblings,
        // `start` itself left out.
        let mut stack = vec![start];
        while let Some(node) = stack.pop() {
            if node != start
                && ctx.ty(node) == IDENT
                && class_field_names.contains(ctx.ast.text(node))
            {
                return Ok(true);
            }
            if let Some(next) = ctx.ast.next_sibling(node) {
                stack.push(next);
            }
            if let Some(child) = ctx.ast.first_child(node) {
                stack.push(child);
            }
        }
        Ok(false)
    }

    pub(super) fn declaration_order_leave(&mut self, ctx: &Ctx, ast: NodeId) {
        if ctx.ty(ast) == OBJBLOCK
            && let State::DeclarationOrder { scope_states, .. } = &mut self.state
        {
            scope_states.pop();
        }
    }

    pub(super) fn unnecessary_parentheses_visit(
        &mut self,
        ctx: &Ctx,
        ast: NodeId,
    ) -> Result<(), Crash> {
        let ty = ctx.ty(ast);
        let parent = ctx.ast.parent(ast);
        if ty == LAMBDA && is_lambda_single_parameter_surrounded(ctx, ast)? {
            let text = ctx.ast.text(ast).to_string();
            return self.log(ctx, ast, "unnecessary.paren.lambda", vec![Arg::Str(text)]);
        }
        if ty == ASSIGN && ctx.ty(Ctx::some(parent)?) == ANNOTATION_MEMBER_VALUE_PAIR {
            return Ok(());
        }
        let surrounded = ctx
            .ast
            .previous_sibling(ast)
            .is_some_and(|p| ctx.ty(p) == LPAREN);
        if surrounded && ty == IDENT {
            self.set_parent_to_skip(parent);
            let text = ctx.ast.text(ast).to_string();
            self.log(ctx, ast, "unnecessary.paren.ident", vec![Arg::Str(text)])?;
        } else if surrounded && LITERALS.contains(&ty) {
            self.set_parent_to_skip(parent);
            if ty == STRING_LITERAL {
                let text = chop_string(ctx.ast.text(ast));
                self.log(ctx, ast, "unnecessary.paren.string", vec![Arg::Str(text)])?;
            } else if ty == TEXT_BLOCK_LITERAL_BEGIN {
                let content = ctx.ast.text(ctx.first_child(ast)?);
                let text = chop_string(&format!("\"{}\"", replace_line_breaks(content)));
                self.log(ctx, ast, "unnecessary.paren.string", vec![Arg::Str(text)])?;
            } else {
                let text = ctx.ast.text(ast).to_string();
                self.log(ctx, ast, "unnecessary.paren.literal", vec![Arg::Str(text)])?;
            }
        } else if ASSIGNMENTS.contains(&ty) {
            if let State::UnnecessaryParentheses { assign_depth, .. } = &mut self.state {
                *assign_depth += 1;
            }
            let last = Ctx::some(ctx.ast.last_child(ast))?;
            if ctx.ty(last) == RPAREN {
                self.log(ctx, ast, "unnecessary.paren.assign", vec![])?;
            }
        }
        Ok(())
    }

    const fn set_parent_to_skip(&mut self, parent: Option<NodeId>) {
        if let State::UnnecessaryParentheses { parent_to_skip, .. } = &mut self.state {
            *parent_to_skip = parent;
        }
    }

    pub(super) fn unnecessary_parentheses_leave(
        &mut self,
        ctx: &Ctx,
        ast: NodeId,
    ) -> Result<(), Crash> {
        let ty = ctx.ty(ast);
        if ty == ASSIGN && ctx.ty(ctx.parent(ast)?) == ANNOTATION_MEMBER_VALUE_PAIR {
            return Ok(());
        }
        let State::UnnecessaryParentheses {
            parent_to_skip,
            assign_depth,
        } = &mut self.state
        else {
            return Ok(());
        };
        if ty == EXPR {
            let skip = *parent_to_skip == Some(ast);
            *parent_to_skip = None;
            let depth = *assign_depth;
            if !skip && ctx.ty(ctx.first_child(ast)?) == LPAREN {
                let key = if depth >= 1 {
                    "unnecessary.paren.assign"
                } else if ctx.ty(ctx.parent(ast)?) == LITERAL_RETURN {
                    "unnecessary.paren.return"
                } else {
                    "unnecessary.paren.expr"
                };
                self.log(ctx, ast, key, vec![])?;
            }
        } else if ASSIGNMENTS.contains(&ty) {
            *assign_depth -= 1;
        }
        Ok(())
    }

    pub(super) fn suppress_warnings_holder(&mut self, ctx: &Ctx, ast: NodeId) -> Result<(), Crash> {
        // AT ( IDENT | DOT ) LPAREN <values> RPAREN
        let name_node = ctx
            .ast
            .first_child(ast)
            .and_then(|at| ctx.ast.next_sibling(at));
        let mut identifier = annotation_identifier(ctx, name_node)?;
        if let Some(rest) = identifier.strip_prefix("java.lang.") {
            identifier = rest.to_string();
        }
        if identifier != "SuppressWarnings" {
            return Ok(());
        }
        let Some(values) = annotation_values(ctx, ast)? else {
            return Ok(());
        };
        let parent = ctx.parent(ast)?;
        let target = match ctx.ty(parent) {
            MODIFIERS | ANNOTATIONS | ANNOTATION | ANNOTATION_MEMBER_VALUE_PAIR => {
                ctx.parent(parent)?
            }
            _ => {
                return Err(format!(
                    "java.lang.IllegalArgumentException: Unexpected container AST: {}",
                    node_string(ctx, parent)
                ));
            }
        };
        let first_line = ctx.ast.line(target);
        let first_column = ctx.ast.column(target);
        let (last_line, last_column) = ctx
            .ast
            .next_sibling(target)
            .map_or((i32::MAX, i32::MAX), |next| {
                (ctx.ast.line(next), ctx.ast.column(next) - 1)
            });
        if let State::SuppressWarningsHolder { entries } = &mut self.state {
            for value in values {
                let check_name = value
                    .strip_prefix("checkstyle:")
                    .map_or_else(|| value.clone(), ToString::to_string);
                entries.push(SuppressEntry {
                    check_name,
                    first_line,
                    first_column,
                    last_line,
                    last_column,
                });
            }
        }
        Ok(())
    }
}

/// `IllegalCatchCheck.getAllExceptionTypes`. After the outermost `BOR`
/// of a multi-catch comes no sibling: checkstyle adds that `null` too,
/// and its `FullIdent` is empty.
fn exception_types(ctx: &Ctx, parent: NodeId, out: &mut Vec<Option<NodeId>>) -> Result<(), Crash> {
    let current = ctx.first_child(parent)?;
    if ctx.ty(current) == BOR {
        exception_types(ctx, current, out)?;
        out.push(ctx.ast.next_sibling(current));
    } else {
        let mut node = Some(current);
        while let Some(n) = node {
            out.push(Some(n));
            node = ctx.ast.next_sibling(n);
        }
    }
    Ok(())
}

fn is_lambda_single_parameter_surrounded(ctx: &Ctx, ast: NodeId) -> Result<bool, Crash> {
    let Some(first) = ctx.ast.first_child(ast) else {
        return Ok(false);
    };
    if ctx.ty(first) != LPAREN {
        return Ok(false);
    }
    let parameters = ctx.next_sibling(first)?;
    let count = ctx
        .ast
        .children(parameters)
        .filter(|&c| ctx.ty(c) == PARAMETER_DEF)
        .count();
    if count != 1 {
        return Ok(false);
    }
    let param = ctx.first_child(parameters)?;
    let ty = Ctx::some(ctx.find(param, TYPE))?;
    Ok(ctx.ast.first_child(ty).is_none())
}

/// `SuppressWarningsHolder.getIdentifier`.
fn annotation_identifier(ctx: &Ctx, node: Option<NodeId>) -> Result<String, Crash> {
    let Some(node) = node else {
        return Err(
            "java.lang.IllegalArgumentException: Identifier AST expected, but get null."
                .to_string(),
        );
    };
    if ctx.ty(node) == IDENT {
        Ok(ctx.ast.text(node).to_string())
    } else {
        Ok(format!(
            "{}.{}",
            annotation_identifier(ctx, ctx.ast.first_child(node))?,
            annotation_identifier(ctx, ctx.ast.last_child(node))?
        ))
    }
}

/// `SuppressWarningsHolder.getAllAnnotationValues`: `None` when the
/// annotation has no value.
fn annotation_values(ctx: &Ctx, ast: NodeId) -> Result<Option<Vec<String>>, Crash> {
    let Some(lparen) = ctx.find(ast, LPAREN) else {
        return Ok(None);
    };
    let next = ctx.next_sibling(lparen)?;
    match ctx.ty(next) {
        EXPR | ANNOTATION_ARRAY_INIT => values_of(ctx, next).map(Some),
        ANNOTATION_MEMBER_VALUE_PAIR => {
            let value = ctx
                .ast
                .first_child(next)
                .and_then(|c| ctx.ast.next_sibling(c))
                .and_then(|c| ctx.ast.next_sibling(c));
            values_of(ctx, Ctx::some(value)?).map(Some)
        }
        RPAREN => Ok(None),
        _ => Err(format!(
            "java.lang.IllegalArgumentException: Unexpected AST: {}",
            node_string(ctx, next)
        )),
    }
}

/// `SuppressWarningsHolder.getAnnotationValues`.
fn values_of(ctx: &Ctx, ast: NodeId) -> Result<Vec<String>, Crash> {
    match ctx.ty(ast) {
        EXPR => Ok(vec![string_expr(ctx, ast)?]),
        ANNOTATION_ARRAY_INIT => ctx
            .ast
            .children(ast)
            .filter(|&c| ctx.ty(c) == EXPR)
            .map(|c| string_expr(ctx, c))
            .collect(),
        _ => Err(format!(
            "java.lang.IllegalArgumentException: Expression or annotation array initializer AST expected: {}",
            node_string(ctx, ast)
        )),
    }
}

/// `SuppressWarningsHolder.getStringExpr`.
fn string_expr(ctx: &Ctx, ast: NodeId) -> Result<String, Crash> {
    let first = ctx.first_child(ast)?;
    Ok(match ctx.ty(first) {
        STRING_LITERAL => {
            let quoted: Vec<u16> = ctx.ast.text(first).encode_utf16().collect();
            String::from_utf16_lossy(&quoted[1..quoted.len().saturating_sub(1).max(1)])
        }
        IDENT => ctx.ast.text(first).to_string(),
        DOT => ctx
            .ast
            .text(Ctx::some(ctx.ast.last_child(first))?)
            .to_string(),
        TEXT_BLOCK_LITERAL_BEGIN => ctx
            .ast
            .text(ctx.first_child(first)?)
            .chars()
            // `\s`: space, \t, \n, \x0B, \f, \r.
            .filter(|c| !matches!(c, ' ' | '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r'))
            .collect(),
        _ => String::new(),
    })
}

/// `LITERAL_CATCH` is what `IllegalCatch` registers for.
pub const ILLEGAL_CATCH_TOKENS: [u16; 1] = [LITERAL_CATCH];
