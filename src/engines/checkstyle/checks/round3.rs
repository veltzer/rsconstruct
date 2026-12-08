//! The checks added with rsconstruct 0.9.217: the naming checks
//! (`AbstractNameCheck`'s subclasses and `PackageName`), `SuperClone`,
//! `SuperFinalize`, `AvoidNestedBlocks`, the two other
//! `UnnecessarySemicolon*` checks, `InterfaceIsType`, the three
//! `Nested*Depth` checks and `AvoidDoubleBraceInitialization`.

use regex::Regex;

use super::super::ast::NodeId;
use super::super::config::{Access, CheckKind, NameCheck};
use super::super::tables::{
    ANNOTATION_DEF, CLASS_DEF, COMPACT_CTOR_DEF, CTOR_DEF, ENUM_DEF, FINAL, FOR_EACH_CLAUSE,
    FOR_INIT, IDENT, INSTANCE_INIT, INTERFACE_DEF, LAMBDA, LCURLY, LITERAL_CATCH, LITERAL_ELSE,
    LITERAL_FOR, LITERAL_IF, LITERAL_NATIVE, LITERAL_NEW, LITERAL_PRIVATE, LITERAL_PROTECTED,
    LITERAL_PUBLIC, LITERAL_STATIC, LITERAL_SUPER, LITERAL_TRY, METHOD_DEF, METHOD_REF, MODIFIERS,
    OBJBLOCK, PACKAGE_DEF, PARAMETER_DEF, PARAMETERS, PATTERN_VARIABLE_DEF, RCURLY, RECORD_DEF,
    RESOURCE, RESOURCE_SPECIFICATION, SEMI, SLIST, STATIC_INIT, SWITCH_RULE, TYPE_ARGUMENTS,
    TYPE_PARAMETER, VARIABLE_DEF,
};
use super::{Check, Crash, Ctx, State, has_annotation, is_in_block_of, is_type_declaration};
use crate::engines::checkstyle::message::Arg;

const TYPE_DEFS: [u16; 5] = [
    CLASS_DEF,
    INTERFACE_DEF,
    ENUM_DEF,
    ANNOTATION_DEF,
    RECORD_DEF,
];

/// The token types the round's checks are registered for.
pub const fn tokens(kind: &CheckKind) -> &'static [u16] {
    match kind {
        CheckKind::Name { check, .. } => match check {
            NameCheck::CatchParameter | NameCheck::Parameter { .. } => &[PARAMETER_DEF],
            NameCheck::ClassTypeParameter
            | NameCheck::InterfaceTypeParameter
            | NameCheck::MethodTypeParameter
            | NameCheck::RecordTypeParameter => &[TYPE_PARAMETER],
            NameCheck::Constant(_)
            | NameCheck::LocalVariable { .. }
            | NameCheck::Member(_)
            | NameCheck::StaticVariable(_) => &[VARIABLE_DEF],
            NameCheck::LambdaParameter => &[LAMBDA],
            NameCheck::LocalFinalVariable => &[VARIABLE_DEF, PARAMETER_DEF, RESOURCE],
            NameCheck::Method { .. } => &[METHOD_DEF],
            NameCheck::PatternVariable => &[PATTERN_VARIABLE_DEF],
            NameCheck::Type(_) => &TYPE_DEFS,
        },
        CheckKind::PackageName { .. } => &[PACKAGE_DEF],
        CheckKind::SuperClone | CheckKind::SuperFinalize => &[METHOD_DEF, LITERAL_SUPER],
        CheckKind::AvoidNestedBlocks { .. } => &[SLIST],
        CheckKind::UnnecessarySemicolonInEnumeration => &[ENUM_DEF],
        CheckKind::UnnecessarySemicolonInTryWithResources { .. } => &[RESOURCE_SPECIFICATION],
        CheckKind::UnnecessarySemicolonAfterOuterTypeDeclaration => &TYPE_DEFS,
        CheckKind::InterfaceIsType { .. } => &[INTERFACE_DEF],
        CheckKind::NestedForDepth { .. } => &[LITERAL_FOR],
        CheckKind::NestedIfDepth { .. } => &[LITERAL_IF],
        CheckKind::NestedTryDepth { .. } => &[LITERAL_TRY],
        CheckKind::AvoidDoubleBraceInitialization => &[OBJBLOCK],
        _ => &[],
    }
}

/// The state a check of the round starts a file with, if it keeps any.
pub const fn initial_state(kind: &CheckKind) -> Option<State> {
    match kind {
        CheckKind::SuperClone | CheckKind::SuperFinalize => {
            Some(State::Super { stack: Vec::new() })
        }
        CheckKind::NestedForDepth { .. }
        | CheckKind::NestedIfDepth { .. }
        | CheckKind::NestedTryDepth { .. } => Some(State::Depth { depth: 0 }),
        _ => None,
    }
}

/// `ScopeUtil.isInInterfaceOrAnnotationBlock`.
fn is_in_interface_or_annotation_block(ctx: &Ctx, node: NodeId) -> bool {
    is_in_block_of(ctx, node, INTERFACE_DEF) || is_in_block_of(ctx, node, ANNOTATION_DEF)
}

/// `ScopeUtil.isInCodeBlock`.
fn is_in_code_block(ctx: &Ctx, node: NodeId) -> bool {
    let mut token = ctx.ast.parent(node);
    while let Some(t) = token {
        if matches!(
            ctx.ty(t),
            METHOD_DEF | CTOR_DEF | INSTANCE_INIT | STATIC_INIT | LAMBDA | COMPACT_CTOR_DEF
        ) {
            return true;
        }
        token = ctx.ast.parent(t);
    }
    false
}

/// `ScopeUtil.isOuterMostType`.
fn is_outer_most_type(ctx: &Ctx, node: NodeId) -> bool {
    let mut parent = ctx.ast.parent(node);
    while let Some(p) = parent {
        if is_type_declaration(ctx.ty(p)) {
            return false;
        }
        parent = ctx.ast.parent(p);
    }
    true
}

/// `ScopeUtil.isLocalVariableDef`.
fn is_local_variable_def(ctx: &Ctx, node: NodeId) -> Result<bool, Crash> {
    Ok(match ctx.ty(node) {
        VARIABLE_DEF => matches!(
            ctx.ty(ctx.parent(node)?),
            SLIST | FOR_INIT | FOR_EACH_CLAUSE
        ),
        PARAMETER_DEF => ctx.ty(ctx.parent(node)?) == LITERAL_CATCH,
        RESOURCE => true,
        _ => false,
    })
}

/// `AbstractAccessControlNameCheck.shouldCheckInScope`.
fn should_check_in_scope(
    ctx: &Ctx,
    modifiers: Option<NodeId>,
    access: Access,
) -> Result<bool, Crash> {
    let modifiers = Ctx::some(modifiers)?;
    let is_public = ctx.find(modifiers, LITERAL_PUBLIC).is_some();
    let is_protected = ctx.find(modifiers, LITERAL_PROTECTED).is_some();
    let is_private = ctx.find(modifiers, LITERAL_PRIVATE).is_some();
    let is_package = !(is_public || is_protected || is_private);
    Ok(access.allows(Access::PUBLIC) && is_public
        || access.allows(Access::PROTECTED) && is_protected
        || access.allows(Access::PACKAGE) && is_package
        || access.allows(Access::PRIVATE) && is_private)
}

fn has_modifier(ctx: &Ctx, modifiers: Option<NodeId>, ty: u16) -> Result<bool, Crash> {
    Ok(ctx.find(Ctx::some(modifiers)?, ty).is_some())
}

/// `ParameterNameCheck.getAccessModifier`.
fn parameter_access(ctx: &Ctx, ast: NodeId, allowed: Access) -> Result<bool, Crash> {
    if is_in_interface_or_annotation_block(ctx, ast) {
        return Ok(allowed.allows(Access::PUBLIC));
    }
    let method = ctx.parent(ctx.parent(ast)?)?;
    let Some(modifiers) = ctx.find(method, MODIFIERS) else {
        return Err(
            "java.lang.IllegalArgumentException: expected non-null AST-token with type 'MODIFIERS'"
                .to_string(),
        );
    };
    // `CheckUtil.getAccessModifierFromModifiersToken`: the last one wins.
    let mut access = Access::PACKAGE;
    for token in ctx.ast.children(modifiers) {
        match ctx.ty(token) {
            LITERAL_PUBLIC => access = Access::PUBLIC,
            LITERAL_PROTECTED => access = Access::PROTECTED,
            LITERAL_PRIVATE => access = Access::PRIVATE,
            _ => {}
        }
    }
    Ok(allowed.allows(access))
}

/// `ParameterNameCheck.isOverriddenMethod`: the method's first annotation
/// is `@Override`.
fn is_overridden_method(ctx: &Ctx, ast: NodeId) -> Result<bool, Crash> {
    let parent = ctx.parent(ctx.parent(ast)?)?;
    let first = ctx.first_child(parent)?;
    Ok(ctx
        .ast
        .first_child(first)
        .and_then(|annotation| ctx.find(annotation, IDENT))
        .is_some_and(|ident| ctx.ast.text(ident) == "Override"))
}

/// `mustCheckName` of each naming check.
fn must_check_name(ctx: &Ctx, ast: NodeId, check: &NameCheck) -> Result<bool, Crash> {
    let modifiers = || ctx.find(ast, MODIFIERS);
    Ok(match check {
        NameCheck::CatchParameter => ctx.ty(ctx.parent(ast)?) == LITERAL_CATCH,
        NameCheck::ClassTypeParameter => ctx.ty(ctx.parent(ctx.parent(ast)?)?) == CLASS_DEF,
        NameCheck::InterfaceTypeParameter => ctx.ty(ctx.parent(ctx.parent(ast)?)?) == INTERFACE_DEF,
        NameCheck::MethodTypeParameter => ctx.ty(ctx.parent(ctx.parent(ast)?)?) == METHOD_DEF,
        NameCheck::RecordTypeParameter => ctx.ty(ctx.parent(ctx.parent(ast)?)?) == RECORD_DEF,
        NameCheck::LambdaParameter | NameCheck::PatternVariable => true,
        NameCheck::Constant(access) => {
            let mods = modifiers();
            let is_static = has_modifier(ctx, mods, LITERAL_STATIC)?;
            let is_final = has_modifier(ctx, mods, FINAL)?;
            if is_static && is_final && should_check_in_scope(ctx, mods, *access)?
                || is_in_block_of(ctx, ast, ANNOTATION_DEF)
                || is_in_block_of(ctx, ast, INTERFACE_DEF) && !is_in_code_block(ctx, ast)
            {
                let name = ctx.ast.text(Ctx::some(ctx.find(ast, IDENT))?);
                name != "serialVersionUID" && name != "serialPersistentFields"
            } else {
                false
            }
        }
        NameCheck::LocalFinalVariable => {
            let is_final = ctx.ty(ast) == RESOURCE || has_modifier(ctx, modifiers(), FINAL)?;
            is_final && is_local_variable_def(ctx, ast)?
        }
        NameCheck::LocalVariable {
            allow_one_char_var_in_for_loop,
        } => {
            let for_loop_variable = matches!(ctx.ty(ctx.parent(ast)?), FOR_INIT | FOR_EACH_CLAUSE);
            if *allow_one_char_var_in_for_loop && for_loop_variable {
                let name = ctx.ast.text(Ctx::some(ctx.find(ast, IDENT))?);
                name.encode_utf16().count() != 1
            } else {
                !has_modifier(ctx, modifiers(), FINAL)? && is_local_variable_def(ctx, ast)?
            }
        }
        NameCheck::Member(access) => {
            let mods = modifiers();
            !has_modifier(ctx, mods, LITERAL_STATIC)?
                && !is_in_interface_or_annotation_block(ctx, ast)
                && !is_local_variable_def(ctx, ast)?
                && should_check_in_scope(ctx, mods, *access)?
        }
        NameCheck::Method { access, .. } | NameCheck::Type(access) => {
            should_check_in_scope(ctx, modifiers(), *access)?
        }
        NameCheck::Parameter {
            ignore_overridden,
            access_modifiers,
        } => {
            let skip = *ignore_overridden && is_overridden_method(ctx, ast)?
                || ctx.ty(ctx.parent(ast)?) == LITERAL_CATCH
                || ctx.ty(ctx.parent(ctx.parent(ast)?)?) == LAMBDA
                || ctx.find(ast, IDENT).is_none()
                || !parameter_access(ctx, ast, *access_modifiers)?;
            !skip
        }
        NameCheck::StaticVariable(access) => {
            let mods = modifiers();
            has_modifier(ctx, mods, LITERAL_STATIC)?
                && !has_modifier(ctx, mods, FINAL)?
                && should_check_in_scope(ctx, mods, *access)?
                && !is_in_interface_or_annotation_block(ctx, ast)
        }
    })
}

/// `CheckUtil.isElseIf`.
fn is_else_if(ctx: &Ctx, ast: NodeId) -> Result<bool, Crash> {
    let parent = ctx.parent(ast)?;
    Ok(ctx.ty(parent) == LITERAL_ELSE
        || ctx.ty(parent) == SLIST
            && ctx.ast.child_count(parent) == 2
            && ctx.ty(ctx.parent(parent)?) == LITERAL_ELSE)
}

impl Check<'_> {
    /// `visitToken` of the round's checks.
    pub(super) fn round3_visit(&mut self, ctx: &Ctx, ast: NodeId) -> Result<(), Crash> {
        match &self.module.kind {
            CheckKind::Name {
                check,
                format,
                pattern,
            } => self.name_visit(ctx, ast, check, format, pattern),
            CheckKind::PackageName { format, pattern } => {
                self.package_name(ctx, ast, format, pattern)
            }
            CheckKind::SuperClone => self.super_visit(ctx, ast, "clone"),
            CheckKind::SuperFinalize => self.super_visit(ctx, ast, "finalize"),
            CheckKind::AvoidNestedBlocks {
                allow_in_switch_case,
            } => self.avoid_nested_blocks(ctx, ast, *allow_in_switch_case),
            CheckKind::UnnecessarySemicolonInEnumeration => self.semicolon_in_enumeration(ctx, ast),
            CheckKind::UnnecessarySemicolonInTryWithResources {
                allow_when_no_brace_after_semicolon,
            } => {
                self.semicolon_in_try_with_resources(ctx, ast, *allow_when_no_brace_after_semicolon)
            }
            CheckKind::UnnecessarySemicolonAfterOuterTypeDeclaration => {
                self.semicolon_after_outer_type(ctx, ast)
            }
            CheckKind::InterfaceIsType {
                allow_marker_interfaces,
            } => self.interface_is_type(ctx, ast, *allow_marker_interfaces),
            CheckKind::NestedForDepth { max } => {
                self.nested_depth(ctx, ast, *max, "nested.for.depth", false)
            }
            CheckKind::NestedIfDepth { max } => {
                self.nested_depth(ctx, ast, *max, "nested.if.depth", false)
            }
            CheckKind::NestedTryDepth { max } => {
                self.nested_depth(ctx, ast, *max, "nested.try.depth", false)
            }
            CheckKind::AvoidDoubleBraceInitialization => {
                self.avoid_double_brace_initialization(ctx, ast)
            }
            _ => Ok(()),
        }
    }

    /// `AbstractNameCheck.visitToken` for one node.
    fn name_matches(
        &mut self,
        ctx: &Ctx,
        ast: NodeId,
        check: &NameCheck,
        format: &Regex,
        pattern: &str,
    ) -> Result<(), Crash> {
        if must_check_name(ctx, ast, check)? {
            // A resource that names a field (`try (this.r)`) has no IDENT.
            let name = ctx.find(ast, IDENT).ok_or_else(|| {
                "java.lang.NullPointerException: Cannot invoke \"com.puppycrawl.tools.checkstyle.api.DetailAST.getText()\" because \"nameAST\" is null".to_string()
            })?;
            let text = ctx.ast.text(name).to_string();
            if !format.is_match(&text) {
                self.log(
                    ctx,
                    name,
                    "name.invalidPattern",
                    vec![Arg::Str(text), Arg::Str(pattern.to_string())],
                )?;
            }
        }
        Ok(())
    }

    pub(super) fn name_visit(
        &mut self,
        ctx: &Ctx,
        ast: NodeId,
        check: &NameCheck,
        format: &Regex,
        pattern: &str,
    ) -> Result<(), Crash> {
        match check {
            NameCheck::LambdaParameter => {
                let in_switch_rule = ctx.ty(ctx.parent(ast)?) == SWITCH_RULE;
                if let Some(parameters) = ctx.find(ast, PARAMETERS) {
                    let params: Vec<NodeId> = ctx
                        .ast
                        .children(parameters)
                        .filter(|&c| ctx.ty(c) == PARAMETER_DEF)
                        .collect();
                    for param in params {
                        self.name_matches(ctx, param, check, format, pattern)?;
                    }
                } else if !in_switch_rule {
                    self.name_matches(ctx, ast, check, format, pattern)?;
                }
                Ok(())
            }
            NameCheck::Method {
                allow_class_name, ..
            } => {
                if !has_annotation(ctx, ast, "Override")?
                    && !has_annotation(ctx, ast, "java.lang.Override")?
                {
                    self.name_matches(ctx, ast, check, format, pattern)?;
                }
                if !allow_class_name {
                    let method = Ctx::some(ctx.find(ast, IDENT))?;
                    let class_def_or_new = ctx.parent(ctx.parent(ast)?)?;
                    if let Some(class_ident) = ctx.find(class_def_or_new, IDENT)
                        && ctx.ast.text(method) == ctx.ast.text(class_ident)
                    {
                        let text = ctx.ast.text(method).to_string();
                        self.log(
                            ctx,
                            method,
                            "method.name.equals.class.name",
                            vec![Arg::Str(text)],
                        )?;
                    }
                }
                Ok(())
            }
            _ => self.name_matches(ctx, ast, check, format, pattern),
        }
    }

    pub(super) fn package_name(
        &mut self,
        ctx: &Ctx,
        ast: NodeId,
        format: &Regex,
        pattern: &str,
    ) -> Result<(), Crash> {
        let last = Ctx::some(ctx.ast.last_child(ast))?;
        let name = ctx.ast.previous_sibling(last);
        let (text, detail) = ctx.full_ident(name)?;
        if !format.is_match(&text) {
            self.log(
                ctx,
                Ctx::some(detail)?,
                "name.invalidPattern",
                vec![Arg::Str(text), Arg::Str(pattern.to_string())],
            )?;
        }
        Ok(())
    }

    /// `AbstractSuperCheck.visitToken`.
    pub(super) fn super_visit(
        &mut self,
        ctx: &Ctx,
        ast: NodeId,
        method: &str,
    ) -> Result<(), Crash> {
        if is_overriding_method(ctx, ast, method)? {
            if let State::Super { stack } = &mut self.state {
                stack.push((ast, false));
            }
        } else if is_super_call(ctx, ast, method)?
            && let State::Super { stack } = &mut self.state
        {
            stack
                .last_mut()
                .ok_or_else(|| "java.util.NoSuchElementException".to_string())?
                .1 = true;
        }
        Ok(())
    }

    /// `AbstractSuperCheck.leaveToken`.
    pub(super) fn super_leave(
        &mut self,
        ctx: &Ctx,
        ast: NodeId,
        method: &str,
    ) -> Result<(), Crash> {
        if !is_overriding_method(ctx, ast, method)? {
            return Ok(());
        }
        let State::Super { stack } = &mut self.state else {
            return Ok(());
        };
        let (method_def, calling_super) = stack
            .pop()
            .ok_or_else(|| "java.util.NoSuchElementException".to_string())?;
        if !calling_super {
            let name = Ctx::some(ctx.find(method_def, IDENT))?;
            let text = ctx.ast.text(name).to_string();
            self.log(ctx, name, "missing.super.call", vec![Arg::Str(text)])?;
        }
        Ok(())
    }

    pub(super) fn avoid_nested_blocks(
        &mut self,
        ctx: &Ctx,
        ast: NodeId,
        allow_in_switch_case: bool,
    ) -> Result<(), Crash> {
        let has_siblings =
            ctx.ast.previous_sibling(ast).is_some() || ctx.ast.next_sibling(ast).is_some();
        if ctx.ty(ctx.parent(ast)?) == SLIST && (!allow_in_switch_case || has_siblings) {
            self.log(ctx, ast, "block.nested", vec![])?;
        }
        Ok(())
    }

    pub(super) fn semicolon_in_enumeration(&mut self, ctx: &Ctx, ast: NodeId) -> Result<(), Crash> {
        let block = Ctx::some(ctx.find(ast, OBJBLOCK))?;
        if let Some(semicolon) = ctx.find(block, SEMI)
            && ctx.ty(ctx.next_sibling(semicolon)?) == RCURLY
        {
            self.log(ctx, semicolon, "unnecessary.semicolon", vec![])?;
        }
        Ok(())
    }

    pub(super) fn semicolon_in_try_with_resources(
        &mut self,
        ctx: &Ctx,
        ast: NodeId,
        allow_when_no_brace_after_semicolon: bool,
    ) -> Result<(), Crash> {
        let closing_paren = Ctx::some(ctx.ast.last_child(ast))?;
        let before = ctx.previous_sibling(closing_paren)?;
        if ctx.ty(before) == SEMI
            && (!allow_when_no_brace_after_semicolon
                || ctx.ast.line(closing_paren) == ctx.ast.line(before))
        {
            self.log(ctx, before, "unnecessary.semicolon", vec![])?;
        }
        Ok(())
    }

    pub(super) fn semicolon_after_outer_type(
        &mut self,
        ctx: &Ctx,
        ast: NodeId,
    ) -> Result<(), Crash> {
        if let Some(next) = ctx.ast.next_sibling(ast)
            && is_outer_most_type(ctx, ast)
            && ctx.ty(next) == SEMI
        {
            self.log(ctx, next, "unnecessary.semicolon", vec![])?;
        }
        Ok(())
    }

    pub(super) fn interface_is_type(
        &mut self,
        ctx: &Ctx,
        ast: NodeId,
        allow_marker_interfaces: bool,
    ) -> Result<(), Crash> {
        let block = Ctx::some(ctx.find(ast, OBJBLOCK))?;
        let method_required = !allow_marker_interfaces || ctx.find(block, VARIABLE_DEF).is_some();
        if ctx.find(block, METHOD_DEF).is_none() && method_required {
            self.log(ctx, ast, "interface.type", vec![])?;
        }
        Ok(())
    }

    /// `NestedForDepthCheck`, `NestedIfDepthCheck` and
    /// `NestedTryDepthCheck`: `visitToken` (`leave` false) and `leaveToken`.
    pub(super) fn nested_depth(
        &mut self,
        ctx: &Ctx,
        ast: NodeId,
        max: i32,
        key: &'static str,
        leave: bool,
    ) -> Result<(), Crash> {
        if ctx.ty(ast) == LITERAL_IF && is_else_if(ctx, ast)? {
            return Ok(());
        }
        let State::Depth { depth } = &mut self.state else {
            return Ok(());
        };
        if leave {
            *depth -= 1;
            return Ok(());
        }
        let current = *depth;
        *depth += 1;
        if current > max {
            self.log(ctx, ast, key, vec![Arg::Int(current), Arg::Int(max)])?;
        }
        Ok(())
    }

    pub(super) fn avoid_double_brace_initialization(
        &mut self,
        ctx: &Ctx,
        ast: NodeId,
    ) -> Result<(), Crash> {
        if ctx.ty(ctx.parent(ast)?) == LITERAL_NEW
            && ctx.find(ast, INSTANCE_INIT).is_some()
            && ctx
                .ast
                .children(ast)
                .all(|c| matches!(ctx.ty(c), INSTANCE_INIT | SEMI | LCURLY | RCURLY))
        {
            self.log(ctx, ast, "avoid.double.brace.init", vec![])?;
        }
        Ok(())
    }
}

/// `AbstractSuperCheck.isOverridingMethod`.
fn is_overriding_method(ctx: &Ctx, ast: NodeId, method: &str) -> Result<bool, Crash> {
    if ctx.ty(ast) != METHOD_DEF || is_in_interface_or_annotation_block(ctx, ast) {
        return Ok(false);
    }
    let name = ctx.ast.text(Ctx::some(ctx.find(ast, IDENT))?);
    let modifiers = Ctx::some(ctx.find(ast, MODIFIERS))?;
    if name == method && ctx.find(modifiers, LITERAL_NATIVE).is_none() {
        let params = Ctx::some(ctx.find(ast, PARAMETERS))?;
        return Ok(ctx.ast.first_child(params).is_none());
    }
    Ok(false)
}

/// `AbstractSuperCheck.isSuperCall`.
fn is_super_call(ctx: &Ctx, ast: NodeId, method: &str) -> Result<bool, Crash> {
    if ctx.ty(ast) != LITERAL_SUPER {
        return Ok(false);
    }
    // `isSameNameMethod` (named the other way round).
    let mut sibling = ctx.ast.next_sibling(ast);
    if let Some(s) = sibling
        && ctx.ty(s) == TYPE_ARGUMENTS
    {
        sibling = ctx.ast.next_sibling(s);
    }
    if sibling.is_none_or(|s| ctx.ast.text(s) != method) {
        return Ok(false);
    }
    let parent = ctx.parent(ast)?;
    let has_arguments = || -> Result<bool, Crash> {
        let arguments = ctx.next_sibling(parent)?;
        Ok(ctx.ast.first_child(arguments).is_some())
    };
    if ctx.ty(parent) == METHOD_REF || !has_arguments()? {
        // `isSuperCallInOverridingMethod`.
        let mut dot = parent;
        while !matches!(ctx.ty(dot), CTOR_DEF | INSTANCE_INIT) {
            if ctx.ty(dot) == METHOD_DEF {
                return is_overriding_method(ctx, dot, method);
            }
            dot = ctx.parent(dot)?;
        }
    }
    Ok(false)
}
