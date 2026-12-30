//! Lines of a note that calculate. Everything else is just text.
//!
//! ```text
//! rent = 500
//! food: 30 * 4            → 120
//! total + 10%             → 682
//! ```

use std::collections::HashMap;

/// Between a line and its result in the file
const ARROW: &str = " → ";
const UNDEFINED: &str = "undefined";
/// Deeper than anybody writes, but not too deep for the stack
const DEPTH: usize = 60;

/// The result to show for each line, if it has one.
pub fn results(text: &str) -> Vec<Option<String>> {
    let mut sheet = Sheet::default();
    text.split('\n').map(|l| sheet.line(l)).collect()
}

/// The text for the file, with the results in it.
pub fn with_results(text: &str) -> String {
    let line = |(line, result): (&str, Option<String>)| match result {
        Some(r) => format!("{line}{ARROW}{r}"),
        None => line.to_owned(),
    };
    text.split('\n').zip(results(text)).map(line).collect::<Vec<_>>().join("\n")
}

/// The text of a file without its results, which are calculated again.
pub fn without_results(text: &str) -> String {
    let mut sheet = Sheet::default();
    let line = |line| {
        if let Some((before, result)) = str::rsplit_once(line, ARROW) {
            if is_result(result) {
                let mut next = sheet.clone();
                // An arrow that somebody wrote stays.
                if next.line(before).is_some() {
                    sheet = next;
                    return before;
                }
            }
        }
        sheet.line(line);
        line
    };
    text.split('\n').map(line).collect::<Vec<_>>().join("\n")
}

fn is_result(text: &str) -> bool {
    text == UNDEFINED || text.parse::<f64>().is_ok() && text.chars().all(|c| c.is_ascii_digit() || "-.e".contains(c))
}

#[derive(Default, Clone)]
struct Sheet {
    names: HashMap<String, f64>,
    last: Option<f64>,
    /// Values since the last empty line, for `total`
    block: Vec<f64>,
}

impl Sheet {
    fn line(&mut self, line: &str) -> Option<String> {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            self.block.clear();
            return None;
        }
        // An item of a list, not a negative number
        let line = ["- ", "* ", "• "].iter().find_map(|b| line.strip_prefix(b)).unwrap_or(line).trim();
        let (line, forced) = match line.strip_suffix('=') {
            Some(rest) => (rest.trim(), true),
            None => (line, false),
        };
        // "Food: 30 * 4"
        let line = match line.split_once(':') {
            Some((label, rest)) if label.chars().any(char::is_alphabetic) => rest.trim(),
            _ => line,
        };
        let (name, sum) = match line.split_once('=') {
            Some((name, sum)) if is_name(name.trim()) => (Some(name.trim()), sum.trim()),
            Some(_) => return None,
            None => (None, line),
        };
        if !forced && is_date(sum) {
            return None;
        }
        let mut p = Parser { rest: sum, sheet: self, depth: 0, calls: 0, plain: true, uses_total: false };
        let value = p.sum()?.0;
        p.space();
        if !p.rest.is_empty() {
            return None;
        }
        let (plain, uses_total) = (p.plain, p.uses_total);
        if let Some(name) = name {
            self.names.insert(name.to_owned(), value);
        }
        self.last = Some(value);
        if !uses_total {
            self.block.push(value);
        }
        // The result of 5 is not news.
        (forced || !plain).then(|| show(value))
    }
}

fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_alphabetic() || c == '_') && chars.all(|c| c.is_alphanumeric() || c == '_')
}

/// 2026-12-30, 30/12/2026 or a phone number: written together with the same sign twice
fn is_date(text: &str) -> bool {
    ['-', '/'].iter().any(|&sign| {
        let parts: Vec<_> = text.split(sign).collect();
        parts.len() > 2 && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    })
}

fn show(v: f64) -> String {
    if !v.is_finite() {
        return UNDEFINED.into();
    }
    let size = v.abs();
    let text = if size != 0.0 && !(1e-6..1e15).contains(&size) {
        let text = format!("{v:.9e}");
        let (digits, power) = text.split_once('e').unwrap_or((&text, "0"));
        return format!("{}e{power}", digits.trim_end_matches('0').trim_end_matches('.'));
    } else {
        // 12 digits hide that 0.1 + 0.2 is not exactly 0.3.
        let before = if size < 1.0 { 0 } else { size.log10() as usize + 1 };
        format!("{v:.*}", 12usize.saturating_sub(before).min(10))
    };
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { &text };
    if text == "-0" { "0".into() } else { text.into() }
}

struct Parser<'a> {
    rest: &'a str,
    sheet: &'a Sheet,
    depth: usize,
    /// Inside of the brackets of a function, where a comma separates values
    calls: usize,
    /// Only a number so far
    plain: bool,
    uses_total: bool,
}

/// A value, and whether it was written as a percentage
type Value = (f64, bool);

impl<'a> Parser<'a> {
    fn space(&mut self) {
        self.rest = self.rest.trim_start_matches([' ', '\t', '\u{a0}']);
    }

    fn take(&mut self, signs: &[&str]) -> bool {
        self.space();
        let rest = signs.iter().find_map(|s| self.rest.strip_prefix(s));
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn peek(&mut self) -> Option<char> {
        self.space();
        self.rest.chars().next()
    }

    fn name(&mut self) -> Option<&'a str> {
        self.peek()?;
        let end = self.rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(self.rest.len());
        let (name, rest) = self.rest.split_at(end);
        is_name(name).then(|| {
            self.rest = rest;
            name
        })
    }

    /// One of these words comes next.
    fn word(&mut self, words: &[&str]) -> bool {
        let before = self.rest;
        let found = self.name().is_some_and(|n| words.iter().any(|w| w.eq_ignore_ascii_case(n)));
        if !found {
            self.rest = before;
        }
        found
    }

    fn sum(&mut self) -> Option<Value> {
        self.depth += 1;
        if self.depth > DEPTH {
            return None;
        }
        let mut left = self.product()?;
        loop {
            let sign = if self.take(&["+"]) {
                1.0
            } else if self.take(&["-", "−", "–"]) {
                -1.0
            } else {
                break;
            };
            self.plain = false;
            let right = self.product()?;
            left = match (left, right) {
                // 200 + 10% is 220.
                ((l, false), (r, true)) => (l * (1.0 + sign * r), false),
                ((l, a), (r, b)) => (l + sign * r, a && b),
            };
        }
        self.depth -= 1;
        Some(left)
    }

    fn product(&mut self) -> Option<Value> {
        let mut left = self.signed()?;
        loop {
            if self.take(&["%"]) {
                self.plain = false;
                let next = self.peek().is_some_and(|c| c.is_alphanumeric() || c == '(' || c == '.');
                let before = self.rest;
                if next && !self.word(&["of", "de", "x"]) {
                    left = (left.0 % self.signed()?.0, false);
                } else {
                    self.rest = before;
                    left = (left.0 / 100.0, true);
                }
            } else if self.take(&["*", "×", "·"]) || self.word(&["of", "de", "x"]) {
                self.plain = false;
                left = (left.0 * self.signed()?.0, false);
            } else if self.take(&["/", "÷"]) {
                self.plain = false;
                left = (left.0 / self.signed()?.0, false);
            } else {
                return Some(left);
            }
        }
    }

    fn signed(&mut self) -> Option<Value> {
        let mut sign = 1.0;
        loop {
            if self.take(&["-", "−", "–"]) {
                sign = -sign;
            } else if !self.take(&["+"]) {
                break;
            }
        }
        let base = self.single()?;
        let value = if self.take(&["^", "**"]) {
            self.plain = false;
            self.depth += 1;
            if self.depth > DEPTH {
                return None;
            }
            let power = self.signed()?.0;
            self.depth -= 1;
            base.powf(power)
        } else {
            base
        };
        Some((sign * value, false))
    }

    fn single(&mut self) -> Option<f64> {
        self.take(&["$", "€", "£"]);
        if self.take(&["("]) {
            self.plain = false;
            let calls = std::mem::take(&mut self.calls);
            let value = self.sum()?.0;
            self.calls = calls;
            return self.take(&[")"]).then_some(value);
        }
        if self.peek()?.is_ascii_digit() || self.rest.starts_with('.') {
            return self.number();
        }
        let name = self.name()?;
        if self.take(&["("]) {
            self.plain = false;
            return self.call(name);
        }
        if let Some(v) = self.sheet.names.get(name) {
            self.plain = false;
            return Some(*v);
        }
        match name.to_lowercase().as_str() {
            "pi" => Some(std::f64::consts::PI),
            "e" => Some(std::f64::consts::E),
            "ans" => {
                self.plain = false;
                self.sheet.last
            }
            "total" | "sum" | "suma" if !self.sheet.block.is_empty() => {
                (self.plain, self.uses_total) = (false, true);
                Some(self.sheet.block.iter().sum())
            }
            "average" | "promedio" if !self.sheet.block.is_empty() => {
                (self.plain, self.uses_total) = (false, true);
                Some(self.sheet.block.iter().sum::<f64>() / self.sheet.block.len() as f64)
            }
            _ => None,
        }
    }

    fn number(&mut self) -> Option<f64> {
        let b = self.rest.as_bytes();
        let digits = |from: usize| b[from.min(b.len())..].iter().take_while(|c| c.is_ascii_digit()).count();
        let mut end = digits(0);
        // 1,250,000
        if self.calls == 0 && (1..=3).contains(&end) {
            while b.get(end) == Some(&b',') && digits(end + 1) == 3 {
                end += 4;
            }
        }
        if b.get(end) == Some(&b'.') && (digits(end + 1) > 0 || end > 0) {
            end += 1 + digits(end + 1);
        }
        if matches!(b.get(end), Some(b'e' | b'E')) {
            let sign = usize::from(matches!(b.get(end + 1), Some(b'-' | b'+')));
            let power = digits(end + 1 + sign);
            if power > 0 {
                end += 1 + sign + power;
            }
        }
        let (number, rest) = self.rest.split_at(end);
        // 3rd, 5kg or 1.2.3 are not numbers.
        if rest.starts_with(|c: char| c.is_alphanumeric() && c != 'x' || c == '.' || c == '_') {
            return None;
        }
        self.rest = rest;
        number.replace(',', "").parse().ok()
    }

    fn call(&mut self, name: &str) -> Option<f64> {
        self.calls += 1;
        let mut v = vec![];
        loop {
            v.push(self.sum()?.0);
            if !self.take(&[",", ";"]) {
                break;
            }
        }
        self.calls -= 1;
        if !self.take(&[")"]) {
            return None;
        }
        let name = name.to_lowercase();
        Some(match (name.as_str(), v.as_slice()) {
            ("sqrt" | "raiz", [x]) => x.sqrt(),
            ("abs", [x]) => x.abs(),
            ("round", [x]) => x.round(),
            ("round", [x, n]) => {
                let k = 10f64.powi(n.clamp(-12.0, 12.0) as i32);
                (x * k).round() / k
            }
            ("floor", [x]) => x.floor(),
            ("ceil", [x]) => x.ceil(),
            // Angles in radians
            ("sin", [x]) => x.sin(),
            ("cos", [x]) => x.cos(),
            ("tan", [x]) => x.tan(),
            ("ln", [x]) => x.ln(),
            ("log", [x]) => x.log10(),
            ("min", all) => all.iter().copied().fold(f64::INFINITY, f64::min),
            ("max", all) => all.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            ("sum" | "suma", all) => all.iter().sum(),
            ("avg" | "average" | "promedio", all) => all.iter().sum::<f64>() / all.len() as f64,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(line: &str) -> Option<String> {
        results(line).pop().unwrap()
    }

    #[test]
    fn calculates() {
        for (line, result) in [
            ("2 + 3 * 4", "14"),
            ("(2 + 3) * 4 =", "20"),
            ("-2^2", "-4"),
            ("2^3^2", "512"),
            ("2 ** 10", "1024"),
            ("0.1 + 0.2", "0.3"),
            ("10 / 4", "2.5"),
            ("1/3", "0.3333333333"),
            ("200 + 10%", "220"),
            ("200 - 10%", "180"),
            ("20% of 50", "10"),
            ("18% de 1,250", "225"),
            ("17 % 5", "2"),
            ("3 x 4", "12"),
            ("$1,250,000 * 2", "2500000"),
            ("sqrt(16) + max(1,200)", "204"),
            ("round(10/3, 2)", "3.33"),
            ("Food: 30 * 4", "120"),
            ("- 3 * 4", "12"),
            ("5 / 0", "undefined"),
            ("2026-12-30 =", "1984"),
            ("5 =", "5"),
            ("2 * 3 # two of them", "6"),
            ("10^20", "1e20"),
        ] {
            assert_eq!(one(line).as_deref(), Some(result), "{line}");
        }
    }

    #[test]
    fn leaves_text_alone() {
        for line in [
            "", "hello", "5", "- 3", "2026-12-30", "30/12/2026", "999-888-777", "buy 3 apples", "a-b", "1. first", "x =",
            "3 * apples", "call at 10:30", "2 + ", "(1 + 2", "version 1.2.3", "┌──┐", "e", "http://a.b/c", "a == b", "5kg * 2",
        ] {
            assert_eq!(one(line), None, "{line}");
        }
        // Not too much for the stack
        assert_eq!(one(&"(".repeat(100_000)), None);
        assert_eq!(one(&format!("2{}", "^2".repeat(100_000))), None);
        assert_eq!(one(&format!("{}2", "-".repeat(100_001))), None);
    }

    #[test]
    fn names_and_totals_go_from_top_to_bottom() {
        let text = "rent = 500\nfood: 30 * 4\ntotal\ntotal + 10%\n\nprecio = rent / 2\nprecio * 2 + ans\ntotal";
        let expected = [None, Some("120"), Some("620"), Some("682"), None, Some("250"), Some("750"), Some("1000")];
        assert_eq!(results(text).iter().map(Option::as_deref).collect::<Vec<_>>(), expected);
        assert_eq!(one("later * 2\nlater = 3"), None);
        assert_eq!(results("later * 2\nlater = 3")[0], None);
    }

    #[test]
    fn the_file_has_the_results_and_the_editor_does_not() {
        let text = "Trip\nhotel = 80 * 3\nhotel / 2 \nA → B\n\n5 / 0";
        let file = with_results(text);
        assert_eq!(file, "Trip\nhotel = 80 * 3 → 240\nhotel / 2  → 120\nA → B\n\n5 / 0 → undefined");
        assert_eq!(without_results(&file), text);
        // Changed with another program: the old result does not matter.
        assert_eq!(with_results(&without_results("n = 2 * 5 → 6\nn * 2 → 12")), "n = 2 * 5 → 10\nn * 2 → 20");
        // Written by hand
        assert_eq!(without_results("room 4 → 5"), "room 4 → 5");
    }
}
