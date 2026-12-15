//! Parse the CST `WhereClause` subtree into dimension predicates.

use crate::common::types::{DimExpr, DimOp};
use crate::hir::where_clause::{WhereCompareOp, WherePredicate};
use crate::syntax::SyntaxKind;
use crate::syntax::red::SyntaxNode;

/// Parse all dimension predicates from a `where` clause node. Trait-bound predicates
/// (`T: Trait`) are left to the trait checker and skipped here.
pub(super) fn parse_where_clause_node(node: &SyntaxNode) -> Result<Vec<WherePredicate>, String> {
    let tokens: Vec<(SyntaxKind, String)> = node
        .descendant_tokens()
        .into_iter()
        .filter(|token| !token.kind().is_trivia())
        .map(|token| (token.kind(), token.text().to_string()))
        .collect();
    let start = usize::from(tokens.first().is_some_and(|(_, text)| text == "where"));
    let slices = split_predicates(&tokens[start..])?;
    let mut predicates = Vec::new();
    for slice in slices {
        if slice.is_empty() {
            continue;
        }
        if has_top_level(slice, SyntaxKind::Colon) {
            // `where T: Bound` — existing trait bound syntax, not a dimension guard.
            continue;
        }
        predicates.push(parse_predicate(slice)?);
    }
    Ok(predicates)
}

fn split_predicates(
    tokens: &[(SyntaxKind, String)],
) -> Result<Vec<&[(SyntaxKind, String)]>, String> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut depth = 0i32;
    for (index, (kind, _)) in tokens.iter().enumerate() {
        match kind {
            SyntaxKind::LParen | SyntaxKind::LBracket => depth += 1,
            SyntaxKind::RParen | SyntaxKind::RBracket => depth -= 1,
            SyntaxKind::Comma if depth == 0 => {
                out.push(&tokens[start..index]);
                start = index + 1;
            }
            _ => {}
        }
        if depth < 0 {
            return Err("unbalanced parentheses in where clause".to_string());
        }
    }
    if depth != 0 {
        return Err("unbalanced parentheses in where clause".to_string());
    }
    out.push(&tokens[start..]);
    Ok(out)
}

fn has_top_level(tokens: &[(SyntaxKind, String)], wanted: SyntaxKind) -> bool {
    let mut depth = 0i32;
    for (kind, _) in tokens {
        match kind {
            SyntaxKind::LParen | SyntaxKind::LBracket => depth += 1,
            SyntaxKind::RParen | SyntaxKind::RBracket => depth -= 1,
            _ if depth == 0 && *kind == wanted => return true,
            _ => {}
        }
    }
    false
}

fn top_level_operator(tokens: &[(SyntaxKind, String)]) -> Option<(usize, SyntaxKind)> {
    let mut depth = 0i32;
    for (index, (kind, _)) in tokens.iter().enumerate() {
        match kind {
            SyntaxKind::LParen | SyntaxKind::LBracket => depth += 1,
            SyntaxKind::RParen | SyntaxKind::RBracket => depth -= 1,
            SyntaxKind::Percent
            | SyntaxKind::EqEq
            | SyntaxKind::NotEq
            | SyntaxKind::Less
            | SyntaxKind::LessEq
            | SyntaxKind::Greater
            | SyntaxKind::GreaterEq
                if depth == 0 =>
            {
                return Some((index, *kind));
            }
            _ => {}
        }
    }
    None
}

fn parse_predicate(tokens: &[(SyntaxKind, String)]) -> Result<WherePredicate, String> {
    let Some((op_index, op_kind)) = top_level_operator(tokens) else {
        return Err("expected a dimension comparison in where clause".to_string());
    };
    if op_kind == SyntaxKind::Percent {
        let left = parse_dim_slice(&tokens[..op_index])?;
        let rest = &tokens[op_index + 1..];
        let Some((eq_index, eq_kind)) = top_level_operator(rest) else {
            return Err("expected '==' after '%' in where clause".to_string());
        };
        if eq_kind != SyntaxKind::EqEq {
            return Err("expected '==' after '%' in where clause".to_string());
        }
        let divisor = parse_dim_slice(&rest[..eq_index])?;
        let rhs = rest[eq_index + 1..]
            .iter()
            .map(|(_, t)| t.as_str())
            .collect::<Vec<_>>();
        if rhs != ["0"] {
            return Err("dimension divisibility guard must compare with 0".to_string());
        }
        return Ok(WherePredicate::Divides {
            dividend: left,
            divisor,
        });
    }
    let left = parse_dim_slice(&tokens[..op_index])?;
    let right = parse_dim_slice(&tokens[op_index + 1..])?;
    let op = match op_kind {
        SyntaxKind::EqEq => WhereCompareOp::Eq,
        SyntaxKind::NotEq => WhereCompareOp::Ne,
        SyntaxKind::Less => WhereCompareOp::Lt,
        SyntaxKind::LessEq => WhereCompareOp::Le,
        SyntaxKind::Greater => WhereCompareOp::Gt,
        SyntaxKind::GreaterEq => WhereCompareOp::Ge,
        _ => return Err("unsupported operator in where clause".to_string()),
    };
    Ok(WherePredicate::Compare { left, op, right })
}

fn parse_dim_slice(tokens: &[(SyntaxKind, String)]) -> Result<DimExpr, String> {
    if tokens.is_empty() {
        return Err("missing dimension expression in where clause".to_string());
    }
    let mut parser = DimParser { tokens, pos: 0 };
    let dim = parser.expr()?;
    if parser.pos != tokens.len() {
        return Err("unexpected trailing tokens in dimension expression".to_string());
    }
    Ok(dim.simplify())
}

struct DimParser<'a> {
    tokens: &'a [(SyntaxKind, String)],
    pos: usize,
}

impl DimParser<'_> {
    fn peek(&self) -> Option<SyntaxKind> {
        self.tokens.get(self.pos).map(|(kind, _)| *kind)
    }

    fn bump(&mut self) {
        self.pos += 1;
    }

    fn expr(&mut self) -> Result<DimExpr, String> {
        let mut lhs = self.term()?;
        loop {
            let op = match self.peek() {
                Some(SyntaxKind::Plus) => DimOp::Add,
                Some(SyntaxKind::Minus) => DimOp::Sub,
                _ => break,
            };
            self.bump();
            let rhs = self.term()?;
            lhs = DimExpr::BinOp(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn term(&mut self) -> Result<DimExpr, String> {
        let mut lhs = self.atom()?;
        loop {
            let op = match self.peek() {
                Some(SyntaxKind::Star) => DimOp::Mul,
                Some(SyntaxKind::Slash) => DimOp::Div,
                _ => break,
            };
            self.bump();
            let rhs = self.atom()?;
            lhs = DimExpr::BinOp(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn atom(&mut self) -> Result<DimExpr, String> {
        match (
            self.peek(),
            self.tokens.get(self.pos).map(|(_, t)| t.as_str()),
        ) {
            (Some(SyntaxKind::LParen), _) => {
                self.bump();
                let inner = self.expr()?;
                if self.peek() != Some(SyntaxKind::RParen) {
                    return Err("expected ')' in dimension expression".to_string());
                }
                self.bump();
                Ok(inner)
            }
            (Some(SyntaxKind::IntLit | SyntaxKind::TypedIntLit), Some(text)) => {
                self.bump();
                let value = text
                    .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '_')
                    .parse::<usize>()
                    .map_err(|_| format!("invalid dimension literal '{text}'"))?;
                Ok(DimExpr::Known(value))
            }
            (Some(SyntaxKind::Ident), Some(text)) => {
                self.bump();
                Ok(DimExpr::Symbolic(text.to_string()))
            }
            _ => Err("expected a dimension atom in where clause".to_string()),
        }
    }
}
