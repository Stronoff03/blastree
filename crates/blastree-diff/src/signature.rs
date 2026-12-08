//! Signature compatibility of exported functions and methods (SPEC §6.8).

use blastree_ast::{Hash32, LanguageId, Param, ParamKind, Signature};

/// Descriptions of every incompatible difference; empty when callers of the
/// old signature keep working.
pub(crate) fn breaking_changes(
    old: &Signature,
    new: &Signature,
    language: LanguageId,
) -> Vec<String> {
    let mut out = Vec::new();
    if old.is_async != new.is_async {
        out.push(if new.is_async {
            "became async".to_string()
        } else {
            "is no longer async".to_string()
        });
    }
    if old.is_generator != new.is_generator {
        out.push(if new.is_generator {
            "became a generator".to_string()
        } else {
            "is no longer a generator".to_string()
        });
    }
    match language {
        LanguageId::Python => python(old, new, &mut out),
        // Rust arguments also bind by position only, with nothing optional.
        LanguageId::Go | LanguageId::Rust => go(old, new, &mut out),
        LanguageId::TypeScript | LanguageId::Tsx | LanguageId::JavaScript => {
            ecmascript(old, new, &mut out);
        }
    }
    out
}

fn has(params: &[Param], kind: ParamKind) -> bool {
    params.iter().any(|p| p.kind == kind)
}

fn find<'a>(params: &'a [&'a Param], name: &str) -> Option<usize> {
    params.iter().position(|p| p.name == name)
}

/// Callers whose arguments now bind to different parameters: a name present
/// in both lists at a different position.
fn reordered(old: &[&Param], new: &[&Param]) -> Option<String> {
    old.iter().enumerate().find_map(|(i, p)| {
        let j = find(new, &p.name)?;
        (i != j).then(|| {
            format!(
                "parameter `{}` moved from position {} to {}",
                p.name,
                i + 1,
                j + 1
            )
        })
    })
}

fn ecmascript(old: &Signature, new: &Signature, out: &mut Vec<String>) {
    let old_pos: Vec<&Param> = old
        .params
        .iter()
        .filter(|p| p.kind != ParamKind::Rest)
        .collect();
    let new_pos: Vec<&Param> = new
        .params
        .iter()
        .filter(|p| p.kind != ParamKind::Rest)
        .collect();
    let new_rest = has(&new.params, ParamKind::Rest);

    if let Some(message) = reordered(&old_pos, &new_pos) {
        out.push(message);
    }
    for (i, n) in new_pos.iter().enumerate() {
        match old_pos.get(i) {
            None if !n.optional => out.push(format!("required parameter `{}` added", n.name)),
            None => {}
            Some(o) => {
                if o.optional && !n.optional {
                    out.push(format!("parameter `{}` is no longer optional", n.name));
                }
                if let Some((a, b)) =
                    type_changed((&o.type_text, o.type_hash), (&n.type_text, n.type_hash))
                {
                    out.push(format!(
                        "type of parameter `{}` changed from `{a}` to `{b}` (compatibility not analyzed)",
                        n.name
                    ));
                }
            }
        }
    }
    if !new_rest {
        for o in old_pos.iter().skip(new_pos.len()) {
            out.push(format!("parameter `{}` removed", o.name));
        }
    }
    if has(&old.params, ParamKind::Rest) && !new_rest {
        out.push("rest parameter removed".to_string());
    }
    if let Some((a, b)) = type_changed(
        (&old.return_type, old.return_type_hash),
        (&new.return_type, new.return_type_hash),
    ) {
        out.push(format!("return type changed from `{a}` to `{b}`"));
    }
}

fn python(old: &Signature, new: &Signature, out: &mut Vec<String>) {
    fn positional(s: &Signature) -> Vec<&Param> {
        s.params
            .iter()
            .filter(|p| matches!(p.kind, ParamKind::PositionalOnly | ParamKind::Positional))
            .collect()
    }
    let (old_pos, new_pos) = (positional(old), positional(new));
    let new_all: Vec<&Param> = new.params.iter().collect();
    let new_rest = has(&new.params, ParamKind::Rest);
    let new_kw_rest = has(&new.params, ParamKind::KeywordRest);

    if let Some(message) = reordered(&old_pos, &new_pos) {
        out.push(message);
    }
    for (i, o) in old_pos.iter().enumerate() {
        match new_pos.get(i) {
            Some(n) => {
                // Keyword callers use the name of every parameter that is not
                // positional-only.
                if o.kind == ParamKind::Positional && n.name != o.name {
                    out.push(format!("parameter `{}` renamed to `{}`", o.name, n.name));
                } else if o.kind == ParamKind::Positional && n.kind == ParamKind::PositionalOnly {
                    out.push(format!("parameter `{}` became positional-only", o.name));
                }
                if o.optional && !n.optional {
                    out.push(format!("parameter `{}` is no longer optional", n.name));
                }
            }
            None => {
                let still_keyword = find(&new_all, &o.name)
                    .is_some_and(|j| new_all[j].kind == ParamKind::KeywordOnly);
                if still_keyword {
                    out.push(format!("parameter `{}` became keyword-only", o.name));
                } else {
                    let absorbed = new_rest && (o.kind == ParamKind::PositionalOnly || new_kw_rest);
                    if !absorbed {
                        out.push(format!("parameter `{}` removed", o.name));
                    }
                }
            }
        }
    }
    for n in new_pos.iter().skip(old_pos.len()) {
        if !n.optional {
            out.push(format!("required parameter `{}` added", n.name));
        }
    }

    // Keyword-only parameters are matched by name.
    for o in old
        .params
        .iter()
        .filter(|p| p.kind == ParamKind::KeywordOnly)
    {
        let keyword_callable = new.params.iter().find(|n| {
            n.name == o.name && matches!(n.kind, ParamKind::Positional | ParamKind::KeywordOnly)
        });
        match keyword_callable {
            Some(n) if o.optional && !n.optional => {
                out.push(format!("parameter `{}` is no longer optional", o.name));
            }
            Some(_) => {}
            None if new_kw_rest => {}
            None => out.push(format!("keyword parameter `{}` removed", o.name)),
        }
    }
    for n in new
        .params
        .iter()
        .filter(|p| p.kind == ParamKind::KeywordOnly)
    {
        let existed = old.params.iter().any(|o| o.name == n.name);
        if !existed && !n.optional {
            out.push(format!("required keyword parameter `{}` added", n.name));
        }
    }
    if has(&old.params, ParamKind::Rest) && !new_rest {
        out.push("`*args` removed".to_string());
    }
    if has(&old.params, ParamKind::KeywordRest) && !new_kw_rest {
        out.push("`**kwargs` removed".to_string());
    }
}

/// Go: arguments bind by position only and nothing is optional, so names
/// do not matter; every added, removed or retyped parameter breaks callers.
/// A final `...T` may be added (calls keep compiling) but not removed.
fn go(old: &Signature, new: &Signature, out: &mut Vec<String>) {
    fn label(p: &Param, index: usize) -> String {
        if p.name.is_empty() {
            format!("parameter {}", index + 1)
        } else {
            format!("parameter `{}`", p.name)
        }
    }
    fn split(s: &Signature) -> (Vec<&Param>, Option<&Param>) {
        (
            s.params
                .iter()
                .filter(|p| p.kind != ParamKind::Rest)
                .collect(),
            s.params.iter().find(|p| p.kind == ParamKind::Rest),
        )
    }
    let ((old_fixed, old_rest), (new_fixed, new_rest)) = (split(old), split(new));
    for i in 0..old_fixed.len().max(new_fixed.len()) {
        match (old_fixed.get(i), new_fixed.get(i)) {
            (Some(o), Some(n)) => {
                if let Some((a, b)) =
                    type_changed((&o.type_text, o.type_hash), (&n.type_text, n.type_hash))
                {
                    out.push(format!(
                        "type of {} changed from `{a}` to `{b}`",
                        label(n, i)
                    ));
                }
            }
            (None, Some(n)) => out.push(format!("required {} added", label(n, i))),
            (Some(o), None) => out.push(format!("{} removed", label(o, i))),
            (None, None) => {}
        }
    }
    match (old_rest, new_rest) {
        (Some(_), None) => out.push("variadic parameter removed".to_string()),
        (Some(o), Some(n)) => {
            if let Some((a, b)) =
                type_changed((&o.type_text, o.type_hash), (&n.type_text, n.type_hash))
            {
                out.push(format!(
                    "type of variadic parameter changed from `...{a}` to `...{b}`"
                ));
            }
        }
        _ => {}
    }
    match (&old.return_type, &new.return_type) {
        (Some(a), None) => out.push(format!("result `{a}` removed")),
        _ => {
            if let Some((a, b)) = type_changed(
                (&old.return_type, old.return_type_hash),
                (&new.return_type, new.return_type_hash),
            ) {
                out.push(format!("return type changed from `{a}` to `{b}`"));
            }
        }
    }
}

type TypeRef<'a> = (&'a Option<String>, Option<Hash32>);

/// Both types' texts when both are given and differ. Hashes decide when both
/// sides have one: the texts differ by formatting alone (SPEC §6.8).
fn type_changed<'a>(old: TypeRef<'a>, new: TypeRef<'a>) -> Option<(&'a str, &'a str)> {
    let (Some(a), Some(b)) = (old.0, new.0) else {
        return None;
    };
    let differ = match (old.1, new.1) {
        (Some(x), Some(y)) => x != y,
        _ => a != b,
    };
    differ.then_some((a.as_str(), b.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn param(name: &str, kind: ParamKind, optional: bool, ty: Option<&str>) -> Param {
        Param {
            name: name.into(),
            kind,
            optional,
            type_text: ty.map(Into::into),
            type_hash: None,
        }
    }

    fn sig(params: Vec<Param>) -> Signature {
        Signature {
            params,
            ..Signature::default()
        }
    }

    use ParamKind::*;

    #[test]
    fn ecmascript_rules() {
        let ts = LanguageId::TypeScript;
        let base = sig(vec![param("a", Positional, false, Some("number"))]);
        // Optional parameter at the end: compatible.
        let added_optional = sig(vec![
            param("a", Positional, false, Some("number")),
            param("b", Positional, true, None),
        ]);
        assert!(breaking_changes(&base, &added_optional, ts).is_empty());
        // Required parameter: breaks.
        let added_required = sig(vec![
            param("a", Positional, false, Some("number")),
            param("b", Positional, false, None),
        ]);
        assert_eq!(breaking_changes(&base, &added_required, ts).len(), 1);
        // Renamed parameter: compatible in TS.
        let renamed = sig(vec![param("x", Positional, false, Some("number"))]);
        assert!(breaking_changes(&base, &renamed, ts).is_empty());
        // Type change: breaks.
        let retyped = sig(vec![param("a", Positional, false, Some("string"))]);
        assert_eq!(breaking_changes(&base, &retyped, ts).len(), 1);
        // Required became optional: compatible; removal: breaks unless rest.
        let optional = sig(vec![param("a", Positional, true, Some("number"))]);
        assert!(breaking_changes(&base, &optional, ts).is_empty());
        assert_eq!(
            breaking_changes(&base, &sig(vec![]), ts),
            ["parameter `a` removed"]
        );
        let rest = sig(vec![param("args", Rest, false, None)]);
        assert!(breaking_changes(&base, &rest, ts).is_empty());
        // Async.
        let mut async_sig = base.clone();
        async_sig.is_async = true;
        assert_eq!(breaking_changes(&base, &async_sig, ts), ["became async"]);
    }

    #[test]
    fn python_rules() {
        let py = LanguageId::Python;
        let base = sig(vec![
            param("a", Positional, false, None),
            param("b", Positional, true, None),
        ]);
        let renamed = sig(vec![
            param("x", Positional, false, None),
            param("b", Positional, true, None),
        ]);
        assert_eq!(
            breaking_changes(&base, &renamed, py),
            ["parameter `a` renamed to `x`"]
        );
        // Positional-only names are not part of the API.
        let po = sig(vec![param("a", PositionalOnly, false, None)]);
        let po_renamed = sig(vec![param("x", PositionalOnly, false, None)]);
        assert!(breaking_changes(&po, &po_renamed, py).is_empty());
        // Keyword-only conversion breaks positional callers.
        let kw = sig(vec![
            param("a", Positional, false, None),
            param("b", KeywordOnly, true, None),
        ]);
        assert_eq!(
            breaking_changes(&base, &kw, py),
            ["parameter `b` became keyword-only"]
        );
        // Optional keyword-only addition is compatible, required is not.
        let more = sig(vec![
            param("a", Positional, false, None),
            param("b", Positional, true, None),
            param("c", KeywordOnly, true, None),
        ]);
        assert!(breaking_changes(&base, &more, py).is_empty());
        let required = sig(vec![
            param("a", Positional, false, None),
            param("b", Positional, true, None),
            param("c", KeywordOnly, false, None),
        ]);
        assert_eq!(breaking_changes(&base, &required, py).len(), 1);
        // **kwargs absorbs removed keyword-only parameters.
        let absorbed = sig(vec![
            param("a", Positional, false, None),
            param("b", Positional, true, None),
            param("kw", KeywordRest, false, None),
        ]);
        assert!(breaking_changes(&more, &absorbed, py).is_empty());
    }

    #[test]
    fn go_rules() {
        let go = LanguageId::Go;
        let base = sig(vec![
            param("a", Positional, false, Some("int")),
            param("", Positional, false, Some("string")),
        ]);
        // Names do not matter to Go callers.
        let renamed = sig(vec![
            param("x", Positional, false, Some("int")),
            param("y", Positional, false, Some("string")),
        ]);
        assert!(breaking_changes(&base, &renamed, go).is_empty());
        // Any added, removed or retyped parameter breaks.
        let mut added = renamed.clone();
        added
            .params
            .push(param("z", Positional, false, Some("bool")));
        assert_eq!(
            breaking_changes(&base, &added, go),
            ["required parameter `z` added"]
        );
        assert_eq!(
            breaking_changes(&base, &sig(base.params[..1].to_vec()), go),
            ["parameter 2 removed"]
        );
        let retyped = sig(vec![
            param("a", Positional, false, Some("int64")),
            param("", Positional, false, Some("string")),
        ]);
        assert_eq!(
            breaking_changes(&base, &retyped, go),
            ["type of parameter `a` changed from `int` to `int64`"]
        );
        // A final variadic parameter may be added, not removed.
        let mut variadic = base.clone();
        variadic
            .params
            .push(param("opts", Rest, false, Some("Option")));
        assert!(breaking_changes(&base, &variadic, go).is_empty());
        assert_eq!(
            breaking_changes(&variadic, &base, go),
            ["variadic parameter removed"]
        );
        // Results: adding one keeps calls compiling, removing one does not.
        let mut with_result = base.clone();
        with_result.return_type = Some("error".into());
        assert!(breaking_changes(&base, &with_result, go).is_empty());
        assert_eq!(
            breaking_changes(&with_result, &base, go),
            ["result `error` removed"]
        );
    }
}
