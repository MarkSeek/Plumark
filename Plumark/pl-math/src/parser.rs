//! Recursive-descent parsing of a TeX subset: commands, groups, scripts, fractions,
//! square roots, and matrices.

use crate::ast::Node;
use crate::lexer::{
    command_symbol, is_big_operator, is_greek_letter, is_math_variable_char, Token,
};

/// Parses tokens into a syntax tree.
pub fn parse(tokens: &[Token]) -> Node {
    let mut parser = Parser { tokens, pos: 0 };
    Node::Group(parser.parse_items(Stop::Eof))
}

enum Stop {
    Eof,
    RBrace,
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
}

impl Parser<'_> {
    fn at_stop(&self, stop: &Stop) -> bool {
        let current = self.tokens.get(self.pos);
        match stop {
            Stop::Eof => current.is_none(),
            Stop::RBrace => matches!(current, Some(Token::RBrace) | None),
        }
    }

    fn parse_items(&mut self, stop: Stop) -> Vec<Node> {
        let mut nodes = Vec::new();
        while !self.at_stop(&stop) {
            match self.parse_term() {
                Some(node) => nodes.push(node),
                None => self.pos += 1,
            }
        }
        if !matches!(stop, Stop::Eof) && self.pos < self.tokens.len() {
            self.pos += 1;
        }
        nodes
    }

    fn parse_arg(&mut self) -> Node {
        if matches!(self.tokens.get(self.pos), Some(Token::LBrace)) {
            self.pos += 1;
            return Node::Group(self.parse_items(Stop::RBrace));
        }
        let Some(token) = self.tokens.get(self.pos).cloned() else {
            return Node::Group(Vec::new());
        };
        self.pos += 1;
        self.parse_base(token).unwrap_or(Node::Group(Vec::new()))
    }

    fn parse_term(&mut self) -> Option<Node> {
        let token = self.tokens.get(self.pos)?.clone();
        self.pos += 1;
        let mut node = self.parse_base(token)?;

        // Both `x_1^2` and `x^2_1` merge into the same Script node.
        loop {
            let is_sup = matches!(self.tokens.get(self.pos), Some(Token::Caret));
            let is_sub = matches!(self.tokens.get(self.pos), Some(Token::Underscore));
            if !is_sup && !is_sub {
                break;
            }
            self.pos += 1;
            let arg = self.parse_arg();
            match &mut node {
                Node::Script { sub, sup, .. } => {
                    if is_sup {
                        *sup = Some(Box::new(arg));
                    } else {
                        *sub = Some(Box::new(arg));
                    }
                }
                _ => {
                    node = if is_sub {
                        Node::Script {
                            base: Box::new(node),
                            sub: Some(Box::new(arg)),
                            sup: None,
                        }
                    } else {
                        Node::Script {
                            base: Box::new(node),
                            sub: None,
                            sup: Some(Box::new(arg)),
                        }
                    };
                }
            }
        }
        Some(node)
    }

    fn parse_base(&mut self, token: Token) -> Option<Node> {
        let node = match token {
            Token::Command(name) => match name.as_str() {
                "frac" | "dfrac" | "tfrac" => {
                    let num = self.parse_arg();
                    let den = self.parse_arg();
                    Node::Frac {
                        num: Box::new(num),
                        den: Box::new(den),
                    }
                }
                "sqrt" => Node::Sqrt(Box::new(self.parse_arg())),
                // Delimiters themselves produce no glyph; inner content is laid out as usual.
                "left" | "right" => {
                    if matches!(self.tokens.get(self.pos), Some(Token::Text(_))) {
                        self.pos += 1;
                    }
                    Node::Group(Vec::new())
                }
                _ => {
                    if let Some(symbol) = command_symbol(&name) {
                        Node::Atom {
                            text: symbol.to_owned(),
                            italic: is_greek_letter(&name),
                            big: is_big_operator(&name),
                        }
                    } else {
                        Node::Atom {
                            text: format!("\\{name}"),
                            italic: false,
                            big: false,
                        }
                    }
                }
            },
            Token::Begin(_) => {
                let mut rows: Vec<Vec<Node>> = vec![Vec::new()];
                while !matches!(self.tokens.get(self.pos), Some(Token::End(_)) | None) {
                    match self.tokens.get(self.pos) {
                        Some(Token::NewLine) => {
                            rows.push(Vec::new());
                            self.pos += 1;
                        }
                        Some(Token::Amp | Token::LBrace | Token::RBrace) => self.pos += 1,
                        _ => {
                            if let Some(node) = self.parse_term() {
                                rows.last_mut().expect("row exists").push(node);
                            }
                        }
                    }
                }
                if matches!(self.tokens.get(self.pos), Some(Token::End(_))) {
                    self.pos += 1;
                }
                Node::Matrix { rows }
            }
            Token::LBrace => Node::Group(self.parse_items(Stop::RBrace)),
            Token::Text(text) => {
                let italic = text.chars().all(is_math_variable_char);
                Node::Atom {
                    text,
                    italic,
                    big: false,
                }
            }
            Token::Caret | Token::Underscore | Token::Amp | Token::NewLine | Token::RBrace => {
                return None
            }
            Token::End(_) => return None,
        };
        Some(node)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::tokenize;

    #[test]
    fn parses_nested_fraction() {
        let ast = parse(&tokenize("\\frac{a+b}{c+d}"));
        let Node::Group(nodes) = &ast else {
            panic!("expected group");
        };
        assert!(matches!(nodes.as_slice(), [Node::Frac { .. }]));
    }

    #[test]
    fn parses_limits_as_scripts() {
        let ast = parse(&tokenize("\\sum_{i=1}^{n} i"));
        let Node::Group(nodes) = &ast else {
            panic!("expected group");
        };
        let Node::Script { base, sub, sup } = &nodes[0] else {
            panic!("expected script");
        };
        assert!(matches!(**base, Node::Atom { big: true, .. }));
        assert!(sub.is_some() && sup.is_some());
        assert!(matches!(nodes[1], Node::Atom { .. }));
    }

    #[test]
    fn greek_variables_are_italic() {
        let ast = parse(&tokenize("\\alpha + \\omega = \\sum"));
        let Node::Group(nodes) = &ast else {
            panic!("expected group");
        };
        let italic: Vec<_> = nodes
            .iter()
            .filter_map(|node| match node {
                Node::Atom { text, italic, .. } => Some((text.as_str(), *italic)),
                _ => None,
            })
            .collect();
        assert_eq!(
            italic,
            vec![
                ("α", true),
                ("+", false),
                ("ω", true),
                ("=", false),
                ("∑", false)
            ]
        );
    }

    #[test]
    fn direct_unicode_greek_is_italic() {
        let ast = parse(&tokenize("λ = μ"));
        let Node::Group(nodes) = &ast else {
            panic!("expected group");
        };
        assert!(matches!(nodes[0], Node::Atom { italic: true, .. }));
        assert!(matches!(nodes[2], Node::Atom { italic: true, .. }));
    }

    #[test]
    fn parses_matrix_rows() {
        let ast = parse(&tokenize("\\begin{bmatrix}1 & 2 \\\\ 3 & 4\\end{bmatrix}"));
        let Node::Group(nodes) = &ast else {
            panic!("expected group");
        };
        let Node::Matrix { rows } = &nodes[0] else {
            panic!("expected matrix");
        };
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].len(), 2);
        assert_eq!(rows[1].len(), 2);
    }
}
