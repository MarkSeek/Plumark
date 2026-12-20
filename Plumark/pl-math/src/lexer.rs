//! Lexical analysis of a TeX subset: splits a formula source string into commands,
//! grouping symbols, and text fragments.

/// A lexical token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    Command(String),
    Begin(String),
    End(String),
    LBrace,
    RBrace,
    Caret,
    Underscore,
    Amp,
    NewLine,
    Text(String),
}

/// The Unicode glyph corresponding to a backslash command. Commands not listed here
/// are displayed verbatim by name.
pub fn command_symbol(name: &str) -> Option<&'static str> {
    match name {
        "alpha" => Some("α"),
        "beta" => Some("β"),
        "gamma" => Some("γ"),
        "delta" => Some("δ"),
        "epsilon" => Some("ε"),
        "theta" => Some("θ"),
        "lambda" => Some("λ"),
        "mu" => Some("μ"),
        "pi" => Some("π"),
        "sigma" => Some("σ"),
        "phi" => Some("φ"),
        "omega" => Some("ω"),
        "infty" => Some("∞"),
        "sum" => Some("∑"),
        "prod" => Some("∏"),
        "int" => Some("∫"),
        "iint" => Some("∬"),
        "oint" => Some("∮"),
        "pm" => Some("±"),
        "mp" => Some("∓"),
        "times" => Some("×"),
        "div" => Some("÷"),
        "cdot" => Some("·"),
        "ast" => Some("∗"),
        "leq" | "le" => Some("≤"),
        "geq" | "ge" => Some("≥"),
        "neq" | "ne" => Some("≠"),
        "approx" => Some("≈"),
        "equiv" => Some("≡"),
        "to" | "rightarrow" => Some("→"),
        "leftarrow" => Some("←"),
        "Rightarrow" => Some("⇒"),
        "partial" => Some("∂"),
        "nabla" => Some("∇"),
        "forall" => Some("∀"),
        "exists" => Some("∃"),
        "in" => Some("∈"),
        "notin" => Some("∉"),
        "subset" => Some("⊂"),
        "cup" => Some("∪"),
        "cap" => Some("∩"),
        "emptyset" => Some("∅"),
        "angle" => Some("∠"),
        "perp" => Some("⊥"),
        "parallel" => Some("∥"),
        "ldots" => Some("…"),
        "dots" => Some("…"),
        "quad" => Some(" "),
        _ => None,
    }
}

/// Whether the command is a large operator whose limits are placed above/below the
/// symbol in display math.
pub fn is_big_operator(name: &str) -> bool {
    matches!(name, "sum" | "prod" | "int" | "iint" | "oint")
}

/// Greek letter commands: in math mode these use italics like Latin variables, while
/// operators and relations stay upright.
pub fn is_greek_letter(name: &str) -> bool {
    matches!(
        name,
        "alpha"
            | "beta"
            | "gamma"
            | "delta"
            | "epsilon"
            | "theta"
            | "lambda"
            | "mu"
            | "pi"
            | "sigma"
            | "phi"
            | "omega"
    )
}

/// Whether a directly typed character is a math variable: Latin/Greek letters are italic,
/// digits and symbols are upright.
pub fn is_math_variable_char(character: char) -> bool {
    character.is_ascii_alphabetic()
        || matches!(character, '\u{0370}'..='\u{03FF}' | '\u{1F00}'..='\u{1FFF}')
}

/// Splits a formula source string into tokens. Whitespace is ignored (as in TeX math mode).
pub fn tokenize(input: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '{' => tokens.push(Token::LBrace),
            '}' => tokens.push(Token::RBrace),
            '^' => tokens.push(Token::Caret),
            '_' => tokens.push(Token::Underscore),
            '&' => tokens.push(Token::Amp),
            '\\' => {
                if chars.peek() == Some(&'\\') {
                    chars.next();
                    tokens.push(Token::NewLine);
                    continue;
                }
                let mut name = String::new();
                while let Some(next) = chars.peek() {
                    if next.is_ascii_alphabetic() {
                        name.push(*next);
                        chars.next();
                    } else {
                        break;
                    }
                }
                if name.is_empty() {
                    if let Some(next) = chars.next() {
                        tokens.push(Token::Text(next.to_string()));
                    }
                    continue;
                }
                if name == "begin" || name == "end" {
                    while chars.peek() == Some(&' ') {
                        chars.next();
                    }
                    if chars.peek() == Some(&'{') {
                        chars.next();
                        let mut env = String::new();
                        while let Some(next) = chars.next() {
                            if next == '}' {
                                break;
                            }
                            env.push(next);
                        }
                        if name == "begin" {
                            tokens.push(Token::Begin(env));
                        } else {
                            tokens.push(Token::End(env));
                        }
                        continue;
                    }
                }
                tokens.push(Token::Command(name));
            }
            c if c.is_whitespace() => {}
            c => tokens.push(Token::Text(c.to_string())),
        }
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizes_scripts_and_groups() {
        assert_eq!(
            tokenize("x^2_{i+1}"),
            vec![
                Token::Text("x".into()),
                Token::Caret,
                Token::Text("2".into()),
                Token::Underscore,
                Token::LBrace,
                Token::Text("i".into()),
                Token::Text("+".into()),
                Token::Text("1".into()),
                Token::RBrace,
            ]
        );
    }

    #[test]
    fn greek_commands_are_italic_but_operators_are_not() {
        assert!(is_greek_letter("alpha"));
        assert!(is_greek_letter("omega"));
        assert!(!is_greek_letter("sum"));
        assert!(!is_greek_letter("infty"));
    }

    #[test]
    fn direct_greek_chars_are_math_variables() {
        assert!(is_math_variable_char('α'));
        assert!(is_math_variable_char('Ω'));
        assert!(is_math_variable_char('E'));
        assert!(!is_math_variable_char('2'));
        assert!(!is_math_variable_char('='));
    }

    #[test]
    fn tokenizes_matrix_and_newline() {
        assert_eq!(
            tokenize("\\begin{bmatrix} 1 & 2 \\\\ 3 & 4 \\end{bmatrix}"),
            vec![
                Token::Begin("bmatrix".into()),
                Token::Text("1".into()),
                Token::Amp,
                Token::Text("2".into()),
                Token::NewLine,
                Token::Text("3".into()),
                Token::Amp,
                Token::Text("4".into()),
                Token::End("bmatrix".into()),
            ]
        );
    }
}
