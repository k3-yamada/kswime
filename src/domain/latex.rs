//! LaTeX written out as plain Unicode: `\alpha` as α, `x^2` as x², `\frac{V}{R}`
//! as V/R.  The front-end shows it beside what is being typed and can commit
//! it in place of the source, for the places where LaTeX is not rendered (a
//! chat, a memo, a slide).
//!
//! It is an approximation in one line of text, not typesetting: a fraction is
//! a slash, a script without a Unicode form is written `^(…)` / `_(…)`.  What
//! it does not know (an unknown command, an environment) is left as typed.

/// Commands that stand for one symbol.  Kept sorted by name within each group;
/// a name appears once.
const SYMBOLS: &[(&str, &str)] = &[
    // Greek, lower case
    ("alpha", "α"), ("beta", "β"), ("gamma", "γ"), ("delta", "δ"), ("epsilon", "ϵ"), ("varepsilon", "ε"),
    ("zeta", "ζ"), ("eta", "η"), ("theta", "θ"), ("vartheta", "ϑ"), ("iota", "ι"), ("kappa", "κ"),
    ("lambda", "λ"), ("mu", "μ"), ("nu", "ν"), ("xi", "ξ"), ("pi", "π"), ("varpi", "ϖ"), ("rho", "ρ"),
    ("varrho", "ϱ"), ("sigma", "σ"), ("varsigma", "ς"), ("tau", "τ"), ("upsilon", "υ"), ("phi", "ϕ"),
    ("varphi", "φ"), ("chi", "χ"), ("psi", "ψ"), ("omega", "ω"),
    // Greek, upper case
    ("Gamma", "Γ"), ("Delta", "Δ"), ("Theta", "Θ"), ("Lambda", "Λ"), ("Xi", "Ξ"), ("Pi", "Π"),
    ("Sigma", "Σ"), ("Upsilon", "Υ"), ("Phi", "Φ"), ("Psi", "Ψ"), ("Omega", "Ω"),
    // operators
    ("times", "×"), ("div", "÷"), ("cdot", "·"), ("pm", "±"), ("mp", "∓"), ("ast", "∗"), ("star", "⋆"),
    ("circ", "∘"), ("bullet", "∙"), ("oplus", "⊕"), ("ominus", "⊖"), ("otimes", "⊗"), ("odot", "⊙"),
    ("cap", "∩"), ("cup", "∪"), ("wedge", "∧"), ("land", "∧"), ("vee", "∨"), ("lor", "∨"), ("neg", "¬"),
    ("lnot", "¬"), ("setminus", "∖"), ("dagger", "†"), ("ddagger", "‡"),
    // large operators
    ("sum", "∑"), ("prod", "∏"), ("coprod", "∐"), ("int", "∫"), ("iint", "∬"), ("iiint", "∭"),
    ("oint", "∮"), ("bigcap", "⋂"), ("bigcup", "⋃"), ("bigoplus", "⨁"), ("bigotimes", "⨂"),
    // relations
    ("leq", "≤"), ("le", "≤"), ("geq", "≥"), ("ge", "≥"), ("neq", "≠"), ("ne", "≠"), ("approx", "≈"),
    ("simeq", "≃"), ("sim", "∼"), ("cong", "≅"), ("equiv", "≡"), ("propto", "∝"), ("ll", "≪"),
    ("gg", "≫"), ("prec", "≺"), ("succ", "≻"), ("doteq", "≐"), ("in", "∈"), ("notin", "∉"), ("ni", "∋"),
    ("subset", "⊂"), ("supset", "⊃"), ("subseteq", "⊆"), ("supseteq", "⊇"), ("perp", "⊥"),
    ("parallel", "∥"), ("mid", "∣"), ("models", "⊨"), ("vdash", "⊢"),
    // arrows
    ("to", "→"), ("rightarrow", "→"), ("leftarrow", "←"), ("gets", "←"), ("leftrightarrow", "↔"),
    ("Rightarrow", "⇒"), ("Leftarrow", "⇐"), ("Leftrightarrow", "⇔"), ("iff", "⇔"), ("implies", "⇒"),
    ("mapsto", "↦"), ("uparrow", "↑"), ("downarrow", "↓"), ("updownarrow", "↕"), ("nearrow", "↗"),
    ("searrow", "↘"), ("longrightarrow", "⟶"), ("longleftarrow", "⟵"), ("rightleftharpoons", "⇌"),
    // other symbols
    ("infty", "∞"), ("partial", "∂"), ("nabla", "∇"), ("forall", "∀"), ("exists", "∃"), ("nexists", "∄"),
    ("emptyset", "∅"), ("varnothing", "∅"), ("angle", "∠"), ("triangle", "△"), ("square", "□"),
    ("therefore", "∴"), ("because", "∵"), ("ldots", "…"), ("dots", "…"), ("cdots", "⋯"), ("vdots", "⋮"),
    ("ddots", "⋱"), ("prime", "′"), ("degree", "°"), ("hbar", "ℏ"), ("ell", "ℓ"), ("Re", "ℜ"),
    ("Im", "ℑ"), ("aleph", "ℵ"), ("wp", "℘"), ("top", "⊤"), ("bot", "⊥"), ("surd", "√"),
    ("langle", "⟨"), ("rangle", "⟩"), ("lfloor", "⌊"), ("rfloor", "⌋"), ("lceil", "⌈"), ("rceil", "⌉"),
    ("lbrace", "{"), ("rbrace", "}"), ("vert", "|"), ("Vert", "‖"), ("backslash", "\\"),
    // spacing
    ("quad", " "), ("qquad", "  "),
    // function names are written as they are
    ("sin", "sin"), ("cos", "cos"), ("tan", "tan"), ("cot", "cot"), ("sec", "sec"), ("csc", "csc"),
    ("arcsin", "arcsin"), ("arccos", "arccos"), ("arctan", "arctan"), ("sinh", "sinh"), ("cosh", "cosh"),
    ("tanh", "tanh"), ("log", "log"), ("ln", "ln"), ("exp", "exp"), ("lim", "lim"), ("max", "max"),
    ("min", "min"), ("sup", "sup"), ("inf", "inf"), ("det", "det"), ("dim", "dim"), ("gcd", "gcd"),
    ("arg", "arg"), ("deg", "deg"), ("ker", "ker"), ("mod", "mod"),
];

/// Commands whose one argument is written as it is (a change of font Unicode
/// text cannot show, or the text itself).
const PLAIN_ARG: &[&str] =
    &["text", "textrm", "textbf", "textit", "textsf", "texttt", "mathrm", "mathbf", "mathit", "mathsf", "mathtt", "operatorname", "boldsymbol", "bm", "mbox"];

/// Commands that put a mark on their argument, as a combining character after
/// each of its letters.
const ACCENTS: &[(&str, char)] = &[
    ("hat", '\u{0302}'), ("widehat", '\u{0302}'), ("bar", '\u{0304}'), ("overline", '\u{0305}'),
    ("underline", '\u{0332}'), ("vec", '\u{20D7}'), ("dot", '\u{0307}'), ("ddot", '\u{0308}'),
    ("tilde", '\u{0303}'), ("widetilde", '\u{0303}'), ("check", '\u{030C}'), ("acute", '\u{0301}'),
    ("grave", '\u{0300}'), ("breve", '\u{0306}'),
];

/// Commands that add nothing to one line of text.
const DROPPED: &[&str] = &["left", "right", "big", "Big", "bigg", "Bigg", "bigl", "bigr", "Bigl", "Bigr", "displaystyle", "textstyle", "limits", "nolimits", "mathstrut"];

const SUPERSCRIPTS: &[(char, char)] = &[
    ('0', '⁰'), ('1', '¹'), ('2', '²'), ('3', '³'), ('4', '⁴'), ('5', '⁵'), ('6', '⁶'), ('7', '⁷'), ('8', '⁸'),
    ('9', '⁹'), ('+', '⁺'), ('-', '⁻'), ('−', '⁻'), ('=', '⁼'), ('(', '⁽'), (')', '⁾'), ('a', 'ᵃ'), ('b', 'ᵇ'),
    ('c', 'ᶜ'), ('d', 'ᵈ'), ('e', 'ᵉ'), ('f', 'ᶠ'), ('g', 'ᵍ'), ('h', 'ʰ'), ('i', 'ⁱ'), ('j', 'ʲ'), ('k', 'ᵏ'),
    ('l', 'ˡ'), ('m', 'ᵐ'), ('n', 'ⁿ'), ('o', 'ᵒ'), ('p', 'ᵖ'), ('r', 'ʳ'), ('s', 'ˢ'), ('t', 'ᵗ'), ('u', 'ᵘ'),
    ('v', 'ᵛ'), ('w', 'ʷ'), ('x', 'ˣ'), ('y', 'ʸ'), ('z', 'ᶻ'), ('A', 'ᴬ'), ('B', 'ᴮ'), ('D', 'ᴰ'), ('E', 'ᴱ'),
    ('G', 'ᴳ'), ('H', 'ᴴ'), ('I', 'ᴵ'), ('J', 'ᴶ'), ('K', 'ᴷ'), ('L', 'ᴸ'), ('M', 'ᴹ'), ('N', 'ᴺ'), ('O', 'ᴼ'),
    ('P', 'ᴾ'), ('R', 'ᴿ'), ('T', 'ᵀ'), ('U', 'ᵁ'), ('V', 'ⱽ'), ('W', 'ᵂ'), ('α', 'ᵅ'), ('β', 'ᵝ'), ('γ', 'ᵞ'),
    ('δ', 'ᵟ'), ('θ', 'ᶿ'), ('φ', 'ᵠ'), ('χ', 'ᵡ'), ('′', '′'), ('∘', '°'),
];

const SUBSCRIPTS: &[(char, char)] = &[
    ('0', '₀'), ('1', '₁'), ('2', '₂'), ('3', '₃'), ('4', '₄'), ('5', '₅'), ('6', '₆'), ('7', '₇'), ('8', '₈'),
    ('9', '₉'), ('+', '₊'), ('-', '₋'), ('−', '₋'), ('=', '₌'), ('(', '₍'), (')', '₎'), ('a', 'ₐ'), ('e', 'ₑ'),
    ('h', 'ₕ'), ('i', 'ᵢ'), ('j', 'ⱼ'), ('k', 'ₖ'), ('l', 'ₗ'), ('m', 'ₘ'), ('n', 'ₙ'), ('o', 'ₒ'), ('p', 'ₚ'),
    ('r', 'ᵣ'), ('s', 'ₛ'), ('t', 'ₜ'), ('u', 'ᵤ'), ('v', 'ᵥ'), ('x', 'ₓ'), ('β', 'ᵦ'), ('γ', 'ᵧ'), ('ρ', 'ᵨ'),
    ('φ', 'ᵩ'), ('χ', 'ᵪ'),
];

/// Fractions that have a character of their own.
const VULGAR: &[(&str, &str, &str)] = &[
    ("1", "2", "½"), ("1", "3", "⅓"), ("2", "3", "⅔"), ("1", "4", "¼"), ("3", "4", "¾"), ("1", "5", "⅕"),
    ("2", "5", "⅖"), ("3", "5", "⅗"), ("4", "5", "⅘"), ("1", "6", "⅙"), ("5", "6", "⅚"), ("1", "8", "⅛"),
    ("3", "8", "⅜"), ("5", "8", "⅝"), ("7", "8", "⅞"),
];

const DOUBLE_STRUCK: &[(char, char)] =
    &[('C', 'ℂ'), ('H', 'ℍ'), ('N', 'ℕ'), ('P', 'ℙ'), ('Q', 'ℚ'), ('R', 'ℝ'), ('Z', 'ℤ'), ('E', '𝔼'), ('F', '𝔽'), ('K', '𝕂'), ('1', '𝟙')];

const SCRIPT: &[(char, char)] = &[
    ('B', 'ℬ'), ('E', 'ℰ'), ('F', 'ℱ'), ('H', 'ℋ'), ('I', 'ℐ'), ('L', 'ℒ'), ('M', 'ℳ'), ('R', 'ℛ'), ('A', '𝒜'),
    ('C', '𝒞'), ('D', '𝒟'), ('G', '𝒢'), ('J', '𝒥'), ('K', '𝒦'), ('N', '𝒩'), ('O', '𝒪'), ('P', '𝒫'), ('Q', '𝒬'),
    ('S', '𝒮'), ('T', '𝒯'), ('U', '𝒰'), ('V', '𝒱'), ('W', '𝒲'), ('X', '𝒳'), ('Y', '𝒴'), ('Z', '𝒵'),
];

fn symbol(name: &str) -> Option<&'static str> {
    SYMBOLS.iter().find(|(n, _)| *n == name).map(|(_, s)| *s)
}

fn mapped(table: &[(char, char)], c: char) -> Option<char> {
    table.iter().find(|(from, _)| *from == c).map(|(_, to)| *to)
}

/// `text` with its LaTeX written as Unicode, or `None` when nothing in it is
/// LaTeX this module knows (the text would come out as it went in).
pub fn to_unicode(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    // `$` marks mathematics only in pairs; a lone one is a price
    let paired = dollar_pairs(&chars);
    // with a command or `$…$` in the line, `_` and `^` are scripts wherever
    // they stand; without one, `_` is far more often a name (user_name)
    let math = paired || has_command(&chars);
    let mut p = Parser { chars: &chars, at: 0, paired, math };
    let out = p.until(None);
    (out != text).then_some(out)
}

/// The `$` that mark mathematics: those not written `\$`.
fn dollar_at(chars: &[char], i: usize) -> bool {
    chars[i] == '$' && !(i >= 1 && chars[i - 1] == '\\' && !(i >= 2 && chars[i - 2] == '\\'))
}

fn dollar_pairs(chars: &[char]) -> bool {
    let dollars = (0..chars.len()).filter(|i| dollar_at(chars, *i)).count();
    dollars >= 2 && dollars % 2 == 0
}

/// Whether the line holds a command this module converts (`C:\Users` and
/// `\section` do not make a line mathematics).
fn has_command(chars: &[char]) -> bool {
    (0..chars.len()).filter(|i| chars[*i] == '\\').any(|i| {
        let name: String = chars[i + 1..].iter().take_while(|c| c.is_ascii_alphabetic()).collect();
        known(&name)
    })
}

fn known(name: &str) -> bool {
    symbol(name).is_some()
        || matches!(name, "frac" | "dfrac" | "tfrac" | "sfrac" | "sqrt" | "mathbb" | "mathcal" | "mathscr")
        || PLAIN_ARG.contains(&name)
        || DROPPED.contains(&name)
        || ACCENTS.iter().any(|(a, _)| *a == name)
}

struct Parser<'a> {
    chars: &'a [char],
    at: usize,
    paired: bool,
    math: bool,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    /// Convert up to (and past) the closing character `close`, or to the end.
    fn until(&mut self, close: Option<char>) -> String {
        let mut out = String::new();
        while let Some(c) = self.peek() {
            if Some(c) == close {
                self.at += 1;
                break;
            }
            self.at += 1;
            match c {
                '$' if self.paired => {}
                '\\' => out.push_str(&self.command()),
                '{' if self.math => out.push_str(&self.until(Some('}'))),
                '^' | '_' => out.push_str(&self.script(c)),
                '~' if self.math => out.push(' '),
                _ => out.push(c),
            }
        }
        out
    }

    /// One argument: a braced group, a command, or a single character.
    fn argument(&mut self) -> String {
        match self.peek() {
            Some('{') => {
                self.at += 1;
                self.until(Some('}'))
            }
            Some('\\') => {
                self.at += 1;
                self.command()
            }
            Some(c) => {
                self.at += 1;
                c.to_string()
            }
            None => String::new(),
        }
    }

    fn name(&mut self) -> String {
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            self.at += 1;
        }
        self.chars[start..self.at].iter().collect()
    }

    /// The command after a backslash (the backslash is already read).
    fn command(&mut self) -> String {
        let start = self.at;
        let name = self.name();
        if name.is_empty() {
            // a backslash before a character that is not a letter
            let Some(c) = self.peek() else { return "\\".to_string() };
            self.at += 1;
            return match c {
                ',' | ';' | ':' | ' ' => " ".to_string(),
                '!' => String::new(),
                '{' | '}' | '%' | '$' | '_' | '&' | '#' => c.to_string(),
                '|' => "‖".to_string(),
                // a line break of a table or an equation stays as typed
                _ => format!("\\{c}"),
            };
        }
        // a command name ends at the first character that is not a letter;
        // one space after it only ends the name
        let rest_from = self.at;
        if let Some(s) = symbol(&name) {
            // a space after the name only ends it (`\Delta t`, `A\cap B`);
            // with a space before the command too it was typed to be read
            // (`a \leq b`)
            let spaced = start >= 2 && self.chars[start - 2] == ' ';
            if !spaced && self.peek() == Some(' ') {
                self.at += 1;
            }
            return s.to_string();
        }
        match name.as_str() {
            "frac" | "dfrac" | "tfrac" | "sfrac" => {
                let (a, b) = (self.argument(), self.argument());
                if let Some((_, _, v)) = VULGAR.iter().find(|(x, y, _)| *x == a && *y == b) {
                    return v.to_string();
                }
                format!("{}/{}", grouped(&a), grouped(&b))
            }
            "sqrt" => {
                let root = if self.peek() == Some('[') {
                    self.at += 1;
                    self.until(Some(']'))
                } else {
                    String::new()
                };
                let body = self.argument();
                let sign = match root.as_str() {
                    "" | "2" => "√".to_string(),
                    "3" => "∛".to_string(),
                    "4" => "∜".to_string(),
                    r => format!("{}√", scripted(r, SUPERSCRIPTS).unwrap_or_else(|| format!("({r})"))),
                };
                format!("{sign}{}", grouped(&body))
            }
            "mathbb" => self.argument().chars().map(|c| mapped(DOUBLE_STRUCK, c).unwrap_or(c)).collect(),
            "mathcal" | "mathscr" => self.argument().chars().map(|c| mapped(SCRIPT, c).unwrap_or(c)).collect(),
            n if PLAIN_ARG.contains(&n) => self.argument(),
            n if DROPPED.contains(&n) => {
                // \left. and \right. are the invisible delimiter
                if (n == "left" || n == "right") && self.peek() == Some('.') {
                    self.at += 1;
                }
                String::new()
            }
            n => match ACCENTS.iter().find(|(a, _)| *a == n) {
                Some((_, mark)) => self.argument().chars().flat_map(|c| [c, *mark]).collect(),
                // unknown (\section, \begin, \label): as typed, with its
                // arguments
                None => {
                    self.at = rest_from;
                    while let Some(close) = match self.peek() {
                        Some('{') => Some('}'),
                        Some('[') => Some(']'),
                        _ => None,
                    } {
                        let mut depth = 0;
                        while let Some(c) = self.peek() {
                            self.at += 1;
                            match c {
                                '{' | '[' => depth += 1,
                                c if c == close && depth <= 1 => break,
                                '}' | ']' => depth -= 1,
                                _ => {}
                            }
                        }
                    }
                    self.chars[rest_from - name.len() - 1..self.at].iter().collect()
                }
            },
        }
    }

    /// The script after `^` or `_` (already read).
    fn script(&mut self, mark: char) -> String {
        let table = if mark == '^' { SUPERSCRIPTS } else { SUBSCRIPTS };
        let Some(next) = self.peek() else { return mark.to_string() };
        if !self.math {
            // outside mathematics a script is one letter or digit that ends
            // there, after a symbol of one letter or a chemical element
            // (x_i, mc^2, H_2O), or a braced group; a name is not (file_1,
            // user_name, ^_^)
            let after = self.chars.get(self.at + 1).copied();
            let single = next.is_ascii_alphanumeric()
                && !after.is_some_and(|c| c == '_' || c.is_ascii_lowercase() || (c.is_ascii_digit() && !next.is_ascii_digit()) || (c.is_ascii_uppercase() && !next.is_ascii_digit()));
            let base: Vec<char> = self.chars[..self.at - 1].iter().rev().take_while(|c| c.is_ascii_alphanumeric() || **c == '_').copied().collect();
            let symbol_like = mark == '^' || (!base.contains(&'_') && (base.len() == 1 || (base.len() == 2 && base.iter().all(|c| c.is_ascii_uppercase()))));
            if !(symbol_like && !base.is_empty() && (next == '{' || single)) {
                return mark.to_string();
            }
        }
        let arg = self.argument();
        if arg.is_empty() {
            return mark.to_string();
        }
        scripted(&arg, table).unwrap_or_else(|| if arg.chars().count() == 1 { format!("{mark}{arg}") } else { format!("{mark}({arg})") })
    }
}

/// `s` in superscript or subscript characters, when every character has one.
fn scripted(s: &str, table: &[(char, char)]) -> Option<String> {
    s.chars().map(|c| mapped(table, c)).collect()
}

/// `s` in parentheses unless it is one term (letters and digits only).
fn grouped(s: &str) -> String {
    let simple = !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '.' || ('\u{0300}'..='\u{036F}').contains(&c) || c == '\u{20D7}');
    if simple || (s.starts_with('(') && s.ends_with(')')) {
        s.to_string()
    } else {
        format!("({s})")
    }
}

/// What follows a command, for the judge deciding which parts of a line are
/// LaTeX to keep as typed and which are prose to convert.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Follows {
    /// Nothing: `\alpha`, `\item`.
    Nothing,
    /// An argument that is prose: `\section{…}`, `\textbf{…}`.
    Prose,
    /// Arguments that are not prose: `\frac{a}{b}`, `\label{eq:1}`.
    Verbatim,
}

/// Commands whose argument is prose.
const PROSE_ARG: &[&str] = &[
    "part", "chapter", "section", "subsection", "subsubsection", "paragraph", "subparagraph", "title", "author", "date",
    "caption", "footnote", "emph", "underline", "text", "textrm", "textbf", "textit", "textsf", "textgt", "textmc", "mbox",
    "item",
];

/// Commands of document structure whose arguments are names, not prose.
const NAME_ARG: &[&str] = &[
    "begin", "end", "label", "ref", "eqref", "pageref", "cite", "citep", "citet", "includegraphics", "usepackage",
    "documentclass", "input", "include", "bibliography", "bibliographystyle", "newcommand", "renewcommand", "url", "href",
    "vspace", "hspace", "setlength", "pagestyle", "thispagestyle", "texttt", "verb", "color", "textcolor", "tag",
];

/// Commands of document structure that take nothing.
const NO_ARG: &[&str] = &[
    "maketitle", "tableofcontents", "centering", "hline", "noindent", "newline", "newpage", "clearpage", "par", "LaTeX",
    "TeX", "today", "textwidth", "linewidth", "columnwidth", "bigskip", "medskip", "smallskip", "hfill", "vfill", "appendix",
    "nonumber", "notag", "toprule", "midrule", "bottomrule",
];

fn follows(name: &str) -> Option<Follows> {
    if PROSE_ARG.contains(&name) {
        Some(Follows::Prose)
    } else if NAME_ARG.contains(&name) {
        Some(Follows::Verbatim)
    } else if NO_ARG.contains(&name) || symbol(name).is_some() || DROPPED.contains(&name) {
        Some(Follows::Nothing)
    } else if known(name) {
        Some(Follows::Verbatim)
    } else {
        None
    }
}

/// The command at the head of `letters` (the letters after a backslash): its
/// length and what follows it.  A command typed with no space before the
/// words after it (`\alphawoteigisuru`) is the longest known name the letters
/// begin with; letters that begin with none are one unknown command.
fn command_at(letters: &[char]) -> (usize, Follows) {
    (1..=letters.len())
        .rev()
        .find_map(|n| follows(&letters[..n].iter().collect::<String>()).map(|f| (n, f)))
        .unwrap_or((letters.len(), Follows::Verbatim))
}

/// Past the group opened at `tok[at]` (`{` or `[`), or `at` when none opens.
fn past_group(tok: &[char], at: usize) -> usize {
    let close = match tok.get(at) {
        Some('{') => '}',
        Some('[') => ']',
        _ => return at,
    };
    let mut depth = 0;
    for (k, c) in tok.iter().enumerate().skip(at) {
        if *c == tok[at] {
            depth += 1;
        } else if *c == close {
            depth -= 1;
            if depth == 0 {
                return k + 1;
            }
        }
    }
    tok.len()
}

/// The parts of one token (no spaces in it) that are LaTeX to keep as typed,
/// as `[start, end)` ranges in order; what lies between them is for the
/// ordinary judgment (`kokode` and `woteigisuru` of `kokode\alphawoteigisuru`,
/// `hajimeni` of `\section{hajimeni}`).  `None` when the token holds no
/// command: it is not LaTeX, or nothing this function should decide.
///
/// `romaji_like` says whether a run of lower-case letters reads as romaji.
/// Letters between the parts are left to the judgment only where prose is
/// expected: outside `$…$` in a token that has it, inside the argument of a
/// prose command, or a run of romaji (three letters or more, or a particle
/// right after a command); other letters are mathematics (`ma` of `F=ma`).
pub fn verbatim_spans(tok: &[char], romaji_like: &dyn Fn(&str) -> bool) -> Option<Vec<(usize, usize)>> {
    let n = tok.len();
    // a command, an escaped character (`\$`, `\%`), or a backslash just
    // typed with its command still to come
    let command = (0..n).any(|i| tok[i] == '\\' && tok.get(i + 1).is_none_or(|c| c.is_ascii_alphabetic() || "$%&#{},;!".contains(*c)) && (i + 1 < n || i > 0));
    // a Windows path is not LaTeX
    let path = tok.windows(2).any(|w| w == [':', '\\']) || tok.starts_with(&['\\', '\\']);
    if !command || path {
        return None;
    }
    let paired = dollar_pairs(tok);
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut prose_depth = 0usize;
    let mut i = 0;
    while i < n {
        let c = tok[i];
        let start = i;
        if c == '$' && paired {
            // mathematics, to the closing `$`
            i = (i + 1..n).find(|k| dollar_at(tok, *k)).map_or(n, |k| k + 1);
        } else if c == '\\' {
            let letters = tok[i + 1..].iter().take_while(|c| c.is_ascii_alphabetic()).count();
            if letters == 0 {
                i = (i + 2).min(n);
            } else {
                let (len, what) = command_at(&tok[i + 1..i + 1 + letters]);
                i += 1 + len;
                match what {
                    Follows::Nothing => {}
                    Follows::Verbatim => {
                        while past_group(tok, i) > i {
                            i = past_group(tok, i);
                        }
                    }
                    Follows::Prose => {
                        if tok.get(i) == Some(&'[') {
                            i = past_group(tok, i);
                        }
                        if tok.get(i) == Some(&'{') {
                            i += 1;
                            prose_depth += 1;
                        }
                    }
                }
            }
        } else if c == '^' || c == '_' {
            // a script (the letter it is set on was kept just before)
            i += 1;
            match tok.get(i) {
                Some('{') => i = past_group(tok, i),
                Some('\\') => {
                    let letters = tok[i + 1..].iter().take_while(|c| c.is_ascii_alphabetic()).count();
                    i += 1 + command_at(&tok[i + 1..i + 1 + letters]).0;
                }
                Some(_) => i += 1,
                None => {}
            }
        } else if c.is_ascii_alphabetic() {
            while i < n && tok[i].is_ascii_alphabetic() {
                i += 1;
            }
            // a letter a script is set on belongs to the script
            let end = if matches!(tok.get(i), Some('^' | '_')) && i - start >= 2 { i - 1 } else { i };
            let run: String = tok[start..end].iter().collect();
            let lower = run.chars().all(|c| c.is_ascii_lowercase());
            let after_command = spans.last().is_some_and(|s| s.1 == start);
            let particle = after_command && matches!(run.as_str(), "wo" | "ha" | "ga" | "no" | "ni" | "to" | "de" | "mo" | "ya" | "he");
            let prose = paired || prose_depth > 0 || (lower && (run.len() >= 3 || particle) && romaji_like(&run));
            if prose || end == start {
                i = end.max(start + usize::from(end == start));
                if end > start {
                    continue;
                }
            } else {
                i = end;
            }
            if prose {
                continue;
            }
        } else {
            if c == '{' && prose_depth > 0 {
                prose_depth += 1;
            } else if c == '}' && prose_depth > 0 {
                prose_depth -= 1;
            }
            i += 1;
            continue;
        }
        match spans.last_mut() {
            Some(last) if last.1 == start => last.1 = i,
            _ => spans.push((start, i)),
        }
    }
    Some(spans)
}

#[cfg(test)]
mod tests {
    use super::to_unicode;

    fn u(s: &str) -> String {
        to_unicode(s).unwrap_or_else(|| format!("(unchanged) {s}"))
    }

    #[test]
    fn symbols_and_scripts() {
        assert_eq!(u(r"\alpha"), "α");
        assert_eq!(u(r"\alpha+\beta"), "α+β");
        assert_eq!(u(r"\Omega"), "Ω");
        assert_eq!(u(r"x^2+y^2=z^2"), "x²+y²=z²");
        assert_eq!(u(r"E=mc^2"), "E=mc²");
        assert_eq!(u(r"x_i"), "xᵢ");
        assert_eq!(u(r"x_{i+1}"), "xᵢ₊₁");
        assert_eq!(u(r"e^{-x}"), "e⁻ˣ");
        assert_eq!(u(r"\sum_{i=1}^{n}x_i"), "∑ᵢ₌₁ⁿxᵢ");
        assert_eq!(u(r"\int_0^1f(x)dx"), "∫₀¹f(x)dx");
        assert_eq!(u(r"a \leq b"), "a ≤ b");
        assert_eq!(u(r"A \to B"), "A → B");
        assert_eq!(u(r"\mathbb{R}^n"), "ℝⁿ");
        assert_eq!(u(r"\mathcal{L}"), "ℒ");
    }

    #[test]
    fn fractions_roots_and_marks() {
        assert_eq!(u(r"\frac{V}{R}"), "V/R");
        assert_eq!(u(r"I=\frac{V}{R}"), "I=V/R");
        assert_eq!(u(r"\frac{1}{2}"), "½");
        assert_eq!(u(r"\frac{a+b}{c}"), "(a+b)/c");
        assert_eq!(u(r"\frac{1}{\sqrt{LC}}"), "1/(√LC)");
        assert_eq!(u(r"\sqrt{x}"), "√x");
        assert_eq!(u(r"\sqrt{x+1}"), "√(x+1)");
        assert_eq!(u(r"\sqrt[3]{x}"), "∛x");
        assert_eq!(u(r"\vec{E}"), "E\u{20D7}");
        assert_eq!(u(r"\dot{x}"), "x\u{0307}");
        assert_eq!(u(r"\left(\frac{a}{b}\right)^2"), "(a/b)²");
        assert_eq!(u(r"\text{rms}"), "rms");
        assert_eq!(u(r"V_{\mathrm{rms}}"), "Vᵣₘₛ");
        assert_eq!(u(r"\omega t+\phi"), "ωt+ϕ");
        assert_eq!(u(r"\sin\theta"), "sinθ");
        assert_eq!(u(r"P=VI\cos\theta"), "P=VIcosθ");
    }

    #[test]
    fn mathematics_inside_a_sentence() {
        assert_eq!(u("電流は$I=\\frac{V}{R}$で求める"), "電流はI=V/Rで求める");
        assert_eq!(u("式は$E=mc^2$です"), "式はE=mc²です");
        assert_eq!(u("ここで\\alphaを定義する"), "ここでαを定義する");
    }

    #[test]
    fn what_is_not_latex_is_left_alone() {
        for s in ["こんにちは", "hello world", "user_name", "snake_case_name", "$100", "^_^", "a_b_c", "C:\\Users", "50%", "x = y", "file_1", "my_var_x", "id_x", "{a}", "_x", "v1_2beta"] {
            assert_eq!(to_unicode(s), None, "{s}");
        }
        // an unknown command and an environment stay as typed
        assert_eq!(u(r"\foo{x}+\alpha"), r"\foo{x}+α");
        assert_eq!(to_unicode(r"\begin{equation}"), None);
        assert_eq!(to_unicode(r"\section{はじめに}"), None);
        assert_eq!(to_unicode(r"\label{eq:energy}"), None);
        assert_eq!(to_unicode(r"C:\Users\new_file"), None);
        assert_eq!(u(r"\begin{equation}E=mc^2\end{equation}"), r"\begin{equation}E=mc^2\end{equation}".replace("^2", "²"));
        assert_eq!(u(r"T_{\max}"), "Tₘₐₓ");
        assert_eq!(u("H_2O"), "H₂O");
        assert_eq!(u("CO_2"), "CO₂");
        assert_eq!(u("x_1+x_2"), "x₁+x₂");
        assert_eq!(u(r"A\cap B"), "A∩B");
        assert_eq!(u(r"\Delta t"), "Δt");
    }
    fn parts(s: &str) -> String {
        let tok: Vec<char> = s.chars().collect();
        // stands in for the romaji table: no letter that kana never uses
        let romaji = |r: &str| !r.contains(['l', 'x', 'q', 'c', 'v']);
        match super::verbatim_spans(&tok, &romaji) {
            None => "-".to_string(),
            Some(spans) => spans.iter().map(|(a, b)| tok[*a..*b].iter().collect::<String>()).collect::<Vec<_>>().join(" | "),
        }
    }

    #[test]
    fn latex_kept_as_typed_inside_a_token() {
        assert_eq!(parts(r"kokode\alphawoteigisuru"), r"\alpha");
        assert_eq!(parts(r"\section{hajimeni}"), r"\section{");
        assert_eq!(parts(r"\textbf{juuyou}desu"), r"\textbf{");
        assert_eq!(parts(r"\frac{a}{b}tonaru"), r"\frac{a}{b}");
        assert_eq!(parts(r"\label{eq:energy}"), r"\label{eq:energy}");
        assert_eq!(parts(r"\cite{knuth1984}wosansyou"), r"\cite{knuth1984}");
        assert_eq!(parts(r"\begin{equation}"), r"\begin{equation}");
        assert_eq!(parts(r"denryuuha$I=\frac{V}{R}$demotomeru"), r"$I=\frac{V}{R}$");
        assert_eq!(parts(r"\sum_{i=1}^{n}x_i"), r"\sum_{i=1}^{n}x_i");
        assert_eq!(parts(r"\vec{F}=ma"), r"\vec{F} | ma");
        assert_eq!(parts(r"\alphaha"), r"\alpha");
        assert_eq!(parts(r"P=VI\cos\theta"), r"P | VI\cos\theta");
        assert_eq!(parts(r"\foo{x}"), r"\foo{x}");
        assert_eq!(parts(r"\textwidth"), r"\textwidth");
        assert_eq!(parts(r"denryuuha\$I=\frac{V}{R}$demotomeru"), r"\$I | \frac{V}{R}");
        assert_eq!(parts(r"nedanha\$100desu"), r"\$");
        assert_eq!(parts(r"kokode\"), "\\");
        assert_eq!(parts("\\"), "-");
        assert_eq!(parts(r"x_i"), "-");
        assert_eq!(parts(r"user_name"), "-");
        assert_eq!(parts(r"C:\Users\memo"), "-");
    }
}
