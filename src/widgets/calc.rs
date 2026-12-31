//! The calculator: reads an expression as typed, French or English.

/// Longer ones are refused, which also bounds the depth of the recursion.
pub const MAX: usize = 200;

/// `None` while the expression is not whole, or has no result.
pub fn evaluate(text: &str) -> Option<f64> {
    if text.len() > MAX {
        return None;
    }
    let mut p = Parser {
        left: text.chars().filter(|c| !c.is_whitespace()).collect(),
        at: 0,
    };
    let value = p.sum()?;
    (p.at == p.left.len() && value.is_finite()).then_some(value)
}

struct Parser {
    left: Vec<char>,
    at: usize,
}

impl Parser {
    fn eat(&mut self, any: &str) -> Option<char> {
        let c = *self.left.get(self.at).filter(|c| any.contains(**c))?;
        self.at += 1;
        Some(c)
    }

    fn sum(&mut self) -> Option<f64> {
        let mut value = self.product()?;
        while let Some(sign) = self.eat("+-−") {
            let from = self.at;
            let mut right = self.product()?;
            // 200 + 10% is 220, as on any pocket calculator.
            let term = &self.left[from..self.at];
            if term.last() == Some(&'%') && !term.iter().any(|c| "*/×÷(".contains(*c)) {
                right *= value;
            }
            value += if sign == '+' { right } else { -right };
        }
        Some(value)
    }

    fn product(&mut self) -> Option<f64> {
        let mut value = self.signed()?;
        while let Some(sign) = self.eat("*/×÷") {
            let right = self.signed()?;
            value = if "*×".contains(sign) {
                value * right
            } else {
                value / right
            };
        }
        Some(value)
    }

    fn signed(&mut self) -> Option<f64> {
        match self.eat("+-−") {
            Some('+') => self.signed(),
            Some(_) => Some(-self.signed()?),
            None => self.power(),
        }
    }

    fn power(&mut self) -> Option<f64> {
        let mut value = if self.eat("√").is_some() {
            self.atom()?.sqrt()
        } else {
            self.atom()?
        };
        while self.eat("%").is_some() {
            value /= 100.0;
        }
        if self.eat("^").is_some() {
            value = value.powf(self.signed()?);
        }
        Some(value)
    }

    fn atom(&mut self) -> Option<f64> {
        if self.eat("(").is_some() {
            let value = self.sum()?;
            self.eat(")")?;
            return Some(value);
        }
        if self.eat("π").is_some() {
            return Some(std::f64::consts::PI);
        }
        let mut number = String::new();
        while let Some(c) = self.eat("0123456789.,") {
            number.push(if c == ',' { '.' } else { c });
        }
        number.parse().ok()
    }
}

/// Ten digits, without the noise of binary fractions such as 0.1 + 0.2.
pub fn show(value: f64, fr: bool) -> String {
    let size = value.abs();
    let text = if size != 0.0 && !(1e-6..1e12).contains(&size) {
        format!("{value:.6e}")
    } else {
        let whole = if size < 1.0 {
            1
        } else {
            size.log10() as usize + 1
        };
        format!("{value:.*}", 12usize.saturating_sub(whole).min(10))
    };
    let (mut number, power) = text.split_once('e').unwrap_or((&text, ""));
    if number.contains('.') {
        number = number.trim_end_matches('0').trim_end_matches('.');
    }
    let mut out = if number == "-0" { "0" } else { number }.to_string();
    if !power.is_empty() {
        out += &format!("e{power}");
    }
    if fr { out.replace('.', ",") } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expressions() {
        for (text, value) in [
            ("1+2*3", 7.0),
            (" (1 + 2) × 3 ", 9.0),
            ("10/4", 2.5),
            ("10÷4−1", 1.5),
            ("8-3-2", 3.0),
            ("64/4/2", 8.0),
            ("-2^2", -4.0),
            ("2^3^2", 512.0),
            ("2^-1", 0.5),
            ("--3", 3.0),
            ("2*-3", -6.0),
            ("3,5*2", 7.0),
            (".5", 0.5),
            ("50%", 0.5),
            ("200+10%", 220.0),
            ("200-10%", 180.0),
            ("200*10%", 20.0),
            ("100+50*10%", 105.0),
            ("√(9)+√16", 7.0),
            ("2*π", std::f64::consts::TAU),
        ] {
            let result = evaluate(text).unwrap_or(f64::NAN);
            assert!((result - value).abs() < 1e-9, "{text} = {result}");
        }
    }

    #[test]
    fn what_is_not_an_expression_has_no_result() {
        for text in [
            "", "1+", "*2", "(1", "1)", "1 2 +", "1.2.3", "()", "1/0", "0/0", "√-1", "abc", "1e5",
            "9^9^9", "é", ",", "%", "2(3)",
        ] {
            assert_eq!(evaluate(text), None, "{text}");
        }
        assert_eq!(evaluate(&"(".repeat(100_000)), None);
        assert_eq!(evaluate(&"-".repeat(MAX)), None);
        assert!(evaluate(&format!("{}1{}", "(".repeat(99), ")".repeat(99))).is_some());
    }

    #[test]
    fn results_read_well() {
        for (value, text) in [
            (0.1 + 0.2, "0.3"),
            (1.0 / 3.0, "0.3333333333"),
            (1000.0, "1000"),
            (123456789.123, "123456789.123"),
            (-0.0, "0"),
            (-2.5, "-2.5"),
            (1e15, "1e15"),
            (1.5e-9, "1.5e-9"),
            (999_999_999_999.0, "999999999999"),
        ] {
            assert_eq!(show(value, false), text);
        }
        assert_eq!(show(2.5, true), "2,5");
    }
}
