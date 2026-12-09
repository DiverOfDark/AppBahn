//! Kubernetes' quantity library: `quantity(string)`, `isQuantity(string)` and
//! the methods on the quantity type, following apimachinery's
//! `resource.Quantity`.
//!
//! The value is kept in the same two representations Kubernetes uses: a small
//! `int64 * 10^scale` amount, or an arbitrary precision decimal. The choice is
//! observable: `isInteger()` and `asInteger()` are false for a quantity held as
//! a decimal even when its value is whole (`quantity("1.5Gi")`, `quantity("1Ei")`),
//! and for an integer amount with a negative scale (`quantity("1000m")`).
//!
//! Equality: Kubernetes' `==` on two quantities calls `Quantity.Equal`, which
//! compares values only (`quantity("1Gi") == quantity("1073741824")` is true and
//! the format does not matter). `PartialEq`, `Eq` and `Ord` here do the same.
//!
//! One limit Kubernetes does not have: a value that needs a power of ten above
//! `10^MAX_RESCALE` to be written out, such as `12345678901234567890e2000000000`,
//! or a sum of two quantities whose exponents are that far apart, is an error
//! ([`ERR_RANGE`]) instead of a computation that runs out of memory. Quantities
//! that large have no meaning as resources; comparing them still works.

use std::cmp::Ordering;
use std::fmt;

use num_bigint::BigInt;
use num_traits::{One, Signed, ToPrimitive, Zero};

/// The regular expression Kubernetes quotes in its format error.
const SPLIT_RE: &str = "^([+-]?[0-9.]+)([eEinumkKMGTP]*[-+]?[0-9]*)$";
/// The error for numeric parts Kubernetes cannot parse.
pub const ERR_NUMERIC: &str = "unable to parse numeric part of quantity";
/// The error for unknown suffixes.
pub const ERR_SUFFIX: &str = "unable to parse quantity's suffix";
/// The error `asInteger()` returns when the quantity is not an `int64`.
pub const ERR_NOT_INTEGER: &str = "cannot convert value to integer";
/// The error for a quantity, or a sum, beyond the range this library computes.
pub const ERR_RANGE: &str = "quantity out of range";

/// The largest power of ten a quantity's arithmetic writes out.
const MAX_RESCALE: u64 = 400;

/// The error for strings that do not have the shape of a quantity.
pub fn err_format_wrong() -> String {
    format!("quantities must match the regular expression '{SPLIT_RE}'")
}

const NANO: i32 = -9;
const MAX_INT64_FACTORS: i32 = 18;

/// How a quantity prints: `12e6`, `12Mi` or `12M`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    /// Powers of ten written as `e<n>`, for example `12e6`.
    DecimalExponent,
    /// Powers of two with the suffixes `Ki`, `Mi`, `Gi`, `Ti`, `Pi`, `Ei`.
    BinarySI,
    /// Powers of ten with the suffixes `n`, `u`, `m`, `k`, `M`, `G`, `T`, `P`, `E`.
    DecimalSI,
}

/// An arbitrary precision decimal: `unscaled * 10^-scale`.
#[derive(Clone, Debug)]
struct Dec {
    unscaled: BigInt,
    scale: i32,
}

#[derive(Clone, Debug)]
enum Amount {
    /// `value * 10^scale`.
    Int {
        value: i64,
        scale: i32,
    },
    Dec(Dec),
}

/// A Kubernetes resource quantity such as `500m`, `1Gi` or `1e3`.
#[derive(Clone, Debug)]
pub struct Quantity {
    amount: Amount,
    format: Format,
    /// The string `String()` returns, when Kubernetes keeps the parsed input.
    cached: Option<String>,
}

/// Whether `s` parses as a quantity (`isQuantity`).
pub fn is_quantity(s: &str) -> bool {
    Quantity::parse(s).is_ok()
}

impl Quantity {
    /// Parses a quantity like `resource.ParseQuantity` (`quantity(string)`).
    pub fn parse(s: &str) -> Result<Quantity, String> {
        parse_quantity(s)
    }

    /// A quantity holding the integer `value`, like `resource.NewQuantity`.
    pub fn from_i64(value: i64, format: Format) -> Quantity {
        Quantity {
            amount: Amount::Int { value, scale: 0 },
            format,
            cached: None,
        }
    }

    /// The format the quantity prints in.
    #[cfg(test)]
    pub fn format(&self) -> Format {
        self.format
    }

    /// `add(quantity)`: the sum, in the format of `self` unless `self` is zero.
    pub fn add(&self, other: &Quantity) -> Result<Quantity, String> {
        let mut q = self.clone();
        q.add_assign(other)?;
        Ok(q)
    }

    /// `add(int)`: the integer is a quantity in the `DecimalExponent` format.
    pub fn add_int(&self, other: i64) -> Result<Quantity, String> {
        self.add(&Quantity::from_i64(other, Format::DecimalExponent))
    }

    /// `sub(quantity)`.
    pub fn sub(&self, other: &Quantity) -> Result<Quantity, String> {
        let mut q = self.clone();
        q.sub_assign(other)?;
        Ok(q)
    }

    /// `sub(int)`: the integer is a quantity in the `DecimalExponent` format.
    pub fn sub_int(&self, other: i64) -> Result<Quantity, String> {
        self.sub(&Quantity::from_i64(other, Format::DecimalExponent))
    }

    /// `asInteger()`: the value as an `int64`, or Kubernetes' error when the
    /// quantity is held as a decimal, has a fraction or overflows.
    pub fn as_integer(&self) -> Result<i64, String> {
        self.as_i64().ok_or_else(|| ERR_NOT_INTEGER.to_owned())
    }

    /// `isInteger()`: whether `asInteger()` succeeds.
    pub fn is_integer(&self) -> bool {
        self.as_i64().is_some()
    }

    /// `asApproximateFloat()`, computed like `Quantity.AsApproximateFloat64`.
    pub fn as_approximate_float(&self) -> f64 {
        let (base, exponent) = match &self.amount {
            Amount::Dec(d) => (big_to_f64(&d.unscaled), -i64::from(d.scale)),
            Amount::Int { value, scale } => (*value as f64, i64::from(*scale)),
        };
        if exponent == 0 {
            return base;
        }
        base * go_pow10(exponent)
    }

    /// `sign()`: `-1`, `0` or `1`.
    pub fn sign(&self) -> i64 {
        match &self.amount {
            Amount::Dec(d) => sign_of(&d.unscaled),
            Amount::Int { value, .. } => value.signum(),
        }
    }

    /// The string Kubernetes prints for the quantity (`Quantity.String()`).
    /// A parsed quantity whose input was already canonical prints that input
    /// unchanged, sign and leading zeros included (`+1`, `01`, `1.500`).
    pub fn canonical_string(&self) -> String {
        if let Some(s) = &self.cached {
            return s.clone();
        }
        if self.is_zero() {
            return "0".to_owned();
        }
        let mut format = self.format;
        let mut rounded = None;
        if format == Format::BinarySI {
            if self.cmp_i64(-1024) == Ordering::Greater && self.cmp_i64(1024) == Ordering::Less {
                format = Format::DecimalSI;
            } else {
                match self.amount.as_scale(0) {
                    Some((r, true)) => rounded = Some(r),
                    _ => format = Format::DecimalSI,
                }
            }
        }
        match (format, rounded) {
            (Format::BinarySI, Some(r)) => {
                let (number, exponent) = r.canonical_base1024();
                let suffix = binary_suffix(exponent.wrapping_mul(10));
                number + suffix
            }
            _ => {
                let (number, exponent) = self.amount.canonical_base10();
                number + &decimal_suffix(exponent, format)
            }
        }
    }

    fn is_zero(&self) -> bool {
        match &self.amount {
            Amount::Dec(d) => d.unscaled.is_zero(),
            Amount::Int { value, .. } => *value == 0,
        }
    }

    fn as_i64(&self) -> Option<i64> {
        match self.amount {
            Amount::Dec(_) => None,
            Amount::Int { value, scale } => match scale.cmp(&0) {
                Ordering::Equal => Some(value),
                Ordering::Less => None,
                Ordering::Greater => positive_scale_i64(value, scale),
            },
        }
    }

    fn cmp_i64(&self, y: i64) -> Ordering {
        let (m, e) = self.amount.mantissa_exp();
        cmp_scaled(&m, e, &BigInt::from(y), 0)
    }

    fn add_assign(&mut self, y: &Quantity) -> Result<(), String> {
        self.cached = None;
        if let (
            Amount::Int { value, scale },
            Amount::Int {
                value: yv,
                scale: ys,
            },
        ) = (&mut self.amount, &y.amount)
        {
            if *value == 0 {
                self.format = y.format;
            }
            if int_add(value, scale, *yv, *ys) {
                return Ok(());
            }
        } else if self.is_zero() {
            self.format = y.format;
        }
        let sum = self.amount.to_dec().add(&y.amount.to_dec());
        self.amount = Amount::Dec(sum.ok_or(ERR_RANGE)?);
        Ok(())
    }

    fn sub_assign(&mut self, y: &Quantity) -> Result<(), String> {
        self.cached = None;
        if self.is_zero() {
            self.format = y.format;
        }
        if let (
            Amount::Int { value, scale },
            Amount::Int {
                value: yv,
                scale: ys,
            },
        ) = (&mut self.amount, &y.amount)
            && int_add(value, scale, yv.wrapping_neg(), *ys)
        {
            return Ok(());
        }
        let neg = y.amount.to_dec().neg();
        let diff = self.amount.to_dec().add(&neg);
        self.amount = Amount::Dec(diff.ok_or(ERR_RANGE)?);
        Ok(())
    }
}

impl PartialEq for Quantity {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Quantity {}

impl PartialOrd for Quantity {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Quantity {
    fn cmp(&self, other: &Self) -> Ordering {
        let (m1, e1) = self.amount.mantissa_exp();
        let (m2, e2) = other.amount.mantissa_exp();
        cmp_scaled(&m1, e1, &m2, e2)
    }
}

impl fmt::Display for Quantity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.canonical_string())
    }
}

impl Amount {
    /// The value as `mantissa * 10^exp`.
    fn mantissa_exp(&self) -> (BigInt, i64) {
        match self {
            Amount::Int { value, scale } => (BigInt::from(*value), i64::from(*scale)),
            Amount::Dec(d) => (d.unscaled.clone(), -i64::from(d.scale)),
        }
    }

    fn to_dec(&self) -> Dec {
        match self {
            Amount::Int { value, scale } => Dec {
                unscaled: BigInt::from(*value),
                scale: scale.wrapping_neg(),
            },
            Amount::Dec(d) => d.clone(),
        }
    }

    /// `AsScale`: the amount rounded up (away from zero) to `10^scale`, and
    /// whether that was exact; `None` beyond `MAX_RESCALE`.
    fn as_scale(&self, scale: i32) -> Option<(Amount, bool)> {
        match self {
            Amount::Int { value, scale: s } => {
                if *s >= scale {
                    return Some((self.clone(), true));
                }
                let (result, exact) = negative_scale_i64(*value, i64::from(scale) - i64::from(*s));
                Some((
                    Amount::Int {
                        value: result,
                        scale,
                    },
                    exact,
                ))
            }
            Amount::Dec(d) => {
                let r = d.round_up(scale.wrapping_neg())?;
                let exact = d.cmp(&r) == Ordering::Equal;
                Some((Amount::Dec(r), exact))
            }
        }
    }

    /// `AsCanonicalBytes`: digits and a power of ten that is a multiple of 3.
    fn canonical_base10(&self) -> (String, i32) {
        match self {
            Amount::Int { value, scale } => {
                let (mut amount, times) = remove_i64_factors(*value, 10);
                let mut exponent = scale.wrapping_add(times);
                match exponent % 3 {
                    1 | -2 => match i64::checked_mul(amount, 10) {
                        Some(a) => {
                            amount = a;
                            exponent -= 1;
                        }
                        None => return self.to_dec().canonical_base10(),
                    },
                    2 | -1 => match i64::checked_mul(amount, 100) {
                        Some(a) => {
                            amount = a;
                            exponent -= 2;
                        }
                        None => return self.to_dec().canonical_base10(),
                    },
                    _ => {}
                }
                (amount.to_string(), exponent)
            }
            Amount::Dec(d) => d.canonical_base10(),
        }
    }

    /// `AsCanonicalBase1024Bytes`: digits and a power of 1024.
    fn canonical_base1024(&self) -> (String, i32) {
        match self {
            Amount::Int { value, scale } => {
                let v = if *scale < 0 {
                    Some(negative_scale_i64(*value, -i64::from(*scale)).0)
                } else {
                    positive_scale_i64(*value, *scale)
                };
                match v {
                    Some(v) => {
                        let (amount, exponent) = remove_i64_factors(v, 1024);
                        (amount.to_string(), exponent)
                    }
                    None => self.to_dec().canonical_base1024(),
                }
            }
            Amount::Dec(d) => d.canonical_base1024(),
        }
    }
}

impl Dec {
    fn from_i64(value: i64, scale: i32) -> Dec {
        Dec {
            unscaled: BigInt::from(value),
            scale,
        }
    }

    fn neg(&self) -> Dec {
        Dec {
            unscaled: -&self.unscaled,
            scale: self.scale,
        }
    }

    /// `inf.Dec.Add`: the result has the larger of the two scales; `None`
    /// when the scales are more than `MAX_RESCALE` apart.
    fn add(&self, other: &Dec) -> Option<Dec> {
        Some(match self.scale.cmp(&other.scale) {
            Ordering::Equal => Dec {
                unscaled: &self.unscaled + &other.unscaled,
                scale: self.scale,
            },
            Ordering::Less => {
                let diff = (i64::from(other.scale) - i64::from(self.scale)) as u64;
                Dec {
                    unscaled: &self.unscaled * pow10(diff)? + &other.unscaled,
                    scale: other.scale,
                }
            }
            Ordering::Greater => {
                let diff = (i64::from(self.scale) - i64::from(other.scale)) as u64;
                Dec {
                    unscaled: &self.unscaled + &other.unscaled * pow10(diff)?,
                    scale: self.scale,
                }
            }
        })
    }

    fn cmp(&self, other: &Dec) -> Ordering {
        cmp_scaled(
            &self.unscaled,
            -i64::from(self.scale),
            &other.unscaled,
            -i64::from(other.scale),
        )
    }

    /// `inf.Dec.Round(x, s, inf.RoundUp)`: the value at scale `s`, rounded
    /// away from zero; `None` when that needs more than `MAX_RESCALE` digits.
    fn round_up(&self, s: i32) -> Option<Dec> {
        let ten = BigInt::from(10);
        if self.scale <= s {
            let diff = (i64::from(s) - i64::from(self.scale)) as u64;
            if self.unscaled.is_zero() {
                return Some(Dec {
                    unscaled: BigInt::zero(),
                    scale: s,
                });
            }
            return Some(Dec {
                unscaled: &self.unscaled * pow10(diff)?,
                scale: s,
            });
        }
        let diff = (i64::from(self.scale) - i64::from(s)) as u64;
        if self.unscaled.is_zero() {
            return Some(Dec {
                unscaled: BigInt::zero(),
                scale: s,
            });
        }
        let digits = self.unscaled.abs().to_str_radix(10).len() as u64;
        if diff > digits {
            return Some(Dec {
                unscaled: BigInt::from(sign_of(&self.unscaled)),
                scale: s,
            });
        }
        let divisor = pow_big(&ten, diff);
        let mut q = &self.unscaled / &divisor;
        let r = &self.unscaled % &divisor;
        if !r.is_zero() {
            q += BigInt::from(sign_of(&self.unscaled));
        }
        Some(Dec {
            unscaled: q,
            scale: s,
        })
    }

    fn canonical_base10(&self) -> (String, i32) {
        let ten = BigInt::from(10);
        let (mut amount, times) = remove_big_factors(self.unscaled.clone(), &ten);
        let mut exponent = self.scale.wrapping_neg().wrapping_add(times);
        while exponent % 3 != 0 {
            amount *= &ten;
            exponent -= 1;
        }
        (amount.to_string(), exponent)
    }

    /// Called only on an amount `as_scale(0)` rounded exactly, so the
    /// rounding here changes nothing.
    fn canonical_base1024(&self) -> (String, i32) {
        let rounded = self.round_up(0).unwrap_or_else(|| self.clone());
        let (amount, exponent) = remove_big_factors(rounded.unscaled, &BigInt::from(1024));
        (amount.to_string(), exponent)
    }
}

/// Compares `m1 * 10^e1` with `m2 * 10^e2` without building huge powers of ten
/// when the magnitudes differ.
fn cmp_scaled(m1: &BigInt, e1: i64, m2: &BigInt, e2: i64) -> Ordering {
    let s1 = sign_of(m1);
    let s2 = sign_of(m2);
    if s1 != s2 {
        return s1.cmp(&s2);
    }
    if s1 == 0 {
        return Ordering::Equal;
    }
    let d1 = m1.abs().to_str_radix(10).len() as i64 + e1;
    let d2 = m2.abs().to_str_radix(10).len() as i64 + e2;
    let magnitude = if d1 != d2 {
        d1.cmp(&d2)
    } else {
        let ten = BigInt::from(10);
        let (a, b) = if e1 >= e2 {
            (m1.abs() * pow_big(&ten, (e1 - e2) as u64), m2.abs())
        } else {
            (m1.abs(), m2.abs() * pow_big(&ten, (e2 - e1) as u64))
        };
        a.cmp(&b)
    };
    if s1 < 0 {
        magnitude.reverse()
    } else {
        magnitude
    }
}

fn sign_of(v: &BigInt) -> i64 {
    if v.is_positive() {
        1
    } else if v.is_negative() {
        -1
    } else {
        0
    }
}

/// `10^exp`, or `None` above `10^MAX_RESCALE`.
fn pow10(exp: u64) -> Option<BigInt> {
    (exp <= MAX_RESCALE).then(|| pow_big(&BigInt::from(10), exp))
}

/// `base^exp`; every exponent here counts digits of a quantity, so fits
/// in a `u32`.
fn pow_big(base: &BigInt, exp: u64) -> BigInt {
    base.pow(u32::try_from(exp).unwrap_or(u32::MAX))
}

/// `big.Float.SetInt(x).Float64()`: the nearest `f64`, ties to even.
fn big_to_f64(v: &BigInt) -> f64 {
    v.to_f64().unwrap_or(if v.is_negative() {
        f64::NEG_INFINITY
    } else {
        f64::INFINITY
    })
}

const POW10_TAB: [f64; 32] = [
    1e00, 1e01, 1e02, 1e03, 1e04, 1e05, 1e06, 1e07, 1e08, 1e09, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15,
    1e16, 1e17, 1e18, 1e19, 1e20, 1e21, 1e22, 1e23, 1e24, 1e25, 1e26, 1e27, 1e28, 1e29, 1e30, 1e31,
];
const POW10_POS_TAB32: [f64; 10] = [
    1e00, 1e32, 1e64, 1e96, 1e128, 1e160, 1e192, 1e224, 1e256, 1e288,
];
const POW10_NEG_TAB32: [f64; 11] = [
    1e-00, 1e-32, 1e-64, 1e-96, 1e-128, 1e-160, 1e-192, 1e-224, 1e-256, 1e-288, 1e-320,
];

/// Go's `math.Pow10`, whose table lookups round differently from `powi`.
fn go_pow10(n: i64) -> f64 {
    if (0..=308).contains(&n) {
        let n = n as usize;
        return POW10_POS_TAB32[n / 32] * POW10_TAB[n % 32];
    }
    if (-323..0).contains(&n) {
        let n = (-n) as usize;
        return POW10_NEG_TAB32[n / 32] / POW10_TAB[n % 32];
    }
    if n > 0 { f64::INFINITY } else { 0.0 }
}

/// `positiveScaleInt64`: `base * 10^scale`, or `None` on overflow.
fn positive_scale_i64(base: i64, scale: i32) -> Option<i64> {
    match scale {
        0 => Some(base),
        1 => i64::checked_mul(base, 10),
        2 => i64::checked_mul(base, 100),
        3 => i64::checked_mul(base, 1000),
        6 => i64::checked_mul(base, 1_000_000),
        9 => i64::checked_mul(base, 1_000_000_000),
        _ => {
            if base == 0 {
                return Some(0);
            }
            let mut value = base;
            for _ in 0..scale {
                value = i64::checked_mul(value, 10)?;
            }
            Some(value)
        }
    }
}

/// `negativeScaleInt64`: `base / 10^scale` rounded away from zero, and
/// whether that was exact.
fn negative_scale_i64(base: i64, scale: i64) -> (i64, bool) {
    if scale == 0 {
        return (base, true);
    }
    let mut value = base;
    let mut fraction = false;
    for _ in 0..scale {
        if !fraction && value % 10 != 0 {
            fraction = true;
        }
        value /= 10;
        if value == 0 {
            if fraction {
                return (if base > 0 { 1 } else { -1 }, false);
            }
            return (0, true);
        }
    }
    if fraction {
        if base > 0 {
            value += 1;
        } else {
            value -= 1;
        }
    }
    (value, !fraction)
}

fn remove_i64_factors(value: i64, base: i64) -> (i64, i32) {
    let mut times = 0;
    let negative = value < 0;
    let mut result = if negative {
        value.wrapping_neg()
    } else {
        value
    };
    while result >= base && result % base == 0 {
        times += 1;
        result /= base;
    }
    if negative {
        result = result.wrapping_neg();
    }
    (result, times)
}

fn remove_big_factors(mut d: BigInt, factor: &BigInt) -> (BigInt, i32) {
    let mut times = 0;
    while !d.is_zero() && (&d % factor).is_zero() {
        d /= factor;
        times += 1;
    }
    (d, times)
}

/// `int64Amount.Add`: adds in place, or returns false (leaving `a` unchanged)
/// when the sum does not fit.
fn int_add(value: &mut i64, scale: &mut i32, bv: i64, bs: i32) -> bool {
    if bv == 0 {
        return true;
    }
    if *value == 0 {
        *value = bv;
        *scale = bs;
        return true;
    }
    match (*scale).cmp(&bs) {
        Ordering::Equal => match i64::checked_add(*value, bv) {
            Some(c) => {
                *value = c;
                true
            }
            None => false,
        },
        Ordering::Greater => {
            let Some(c) = positive_scale_i64(*value, scale.wrapping_sub(bs)) else {
                return false;
            };
            let Some(c) = i64::checked_add(c, bv) else {
                return false;
            };
            *scale = bs;
            *value = c;
            true
        }
        Ordering::Less => {
            let Some(c) = positive_scale_i64(bv, bs.wrapping_sub(*scale)) else {
                return false;
            };
            let Some(c) = i64::checked_add(*value, c) else {
                return false;
            };
            *value = c;
            true
        }
    }
}

fn decimal_suffix(exponent: i32, format: Format) -> String {
    match format {
        Format::DecimalExponent => {
            if exponent == 0 {
                String::new()
            } else {
                format!("e{exponent}")
            }
        }
        _ => match exponent {
            -9 => "n",
            -6 => "u",
            -3 => "m",
            3 => "k",
            6 => "M",
            9 => "G",
            12 => "T",
            15 => "P",
            18 => "E",
            _ => "",
        }
        .to_owned(),
    }
}

fn binary_suffix(exponent: i32) -> &'static str {
    match exponent {
        10 => "Ki",
        20 => "Mi",
        30 => "Gi",
        40 => "Ti",
        50 => "Pi",
        60 => "Ei",
        _ => "",
    }
}

/// The suffix's base, power and format, as Kubernetes' suffixer reads it.
fn interpret_suffix(s: &str) -> Option<(i32, i32, Format)> {
    let dec = |e| Some((10, e, Format::DecimalSI));
    let bin = |e| Some((2, e, Format::BinarySI));
    match s {
        "" => dec(0),
        "n" => dec(-9),
        "u" => dec(-6),
        "m" => dec(-3),
        "k" => dec(3),
        "M" => dec(6),
        "G" => dec(9),
        "T" => dec(12),
        "P" => dec(15),
        "E" => dec(18),
        "Ki" => bin(10),
        "Mi" => bin(20),
        "Gi" => bin(30),
        "Ti" => bin(40),
        "Pi" => bin(50),
        "Ei" => bin(60),
        _ => {
            let b = s.as_bytes();
            if b.len() > 1 && (b[0] == b'e' || b[0] == b'E') {
                let parsed: i64 = s[1..].parse().ok()?;
                Some((10, parsed as i32, Format::DecimalExponent))
            } else {
                None
            }
        }
    }
}

struct Parts<'a> {
    positive: bool,
    value: &'a str,
    num: &'a str,
    denom: &'a str,
    suffix: &'a str,
}

/// `parseQuantityString`: splits a quantity into sign, number and suffix.
fn split_quantity(s: &str) -> Result<Parts<'_>, String> {
    let b = s.as_bytes();
    let end = b.len();
    let mut p = Parts {
        positive: true,
        value: "",
        num: "",
        denom: "",
        suffix: "",
    };
    let mut pos = 0;
    if pos < end {
        match b[0] {
            b'-' => {
                p.positive = false;
                pos += 1;
            }
            b'+' => pos += 1,
            _ => {}
        }
    }
    loop {
        if pos >= end {
            p.num = "0";
            p.value = "0";
            return Ok(p);
        }
        if b[pos] == b'0' {
            pos += 1;
        } else {
            break;
        }
    }
    let mut i = pos;
    loop {
        if i >= end {
            p.num = &s[pos..end];
            p.value = s;
            return Ok(p);
        }
        if !b[i].is_ascii_digit() {
            p.num = &s[pos..i];
            pos = i;
            break;
        }
        i += 1;
    }
    if p.num.is_empty() {
        p.num = "0";
    }
    if pos < end && b[pos] == b'.' {
        pos += 1;
        let mut i = pos;
        loop {
            if i >= end {
                p.denom = &s[pos..end];
                p.value = s;
                return Ok(p);
            }
            if !b[i].is_ascii_digit() {
                p.denom = &s[pos..i];
                pos = i;
                break;
            }
            i += 1;
        }
    }
    p.value = &s[..pos];
    let suffix_start = pos;
    let mut i = pos;
    loop {
        if i >= end {
            p.suffix = &s[suffix_start..end];
            return Ok(p);
        }
        if !b"eEinumkKMGTP".contains(&b[i]) {
            pos = i;
            break;
        }
        i += 1;
    }
    if pos < end && (b[pos] == b'-' || b[pos] == b'+') {
        pos += 1;
    }
    let mut i = pos;
    loop {
        if i >= end {
            p.suffix = &s[suffix_start..end];
            return Ok(p);
        }
        if !b[i].is_ascii_digit() {
            break;
        }
        i += 1;
    }
    Err(err_format_wrong())
}

/// `inf.Dec.SetString` for the number part of a quantity: an optional sign,
/// digits and at most one decimal point.
fn parse_dec(value: &str) -> Option<Dec> {
    let mut digits = String::new();
    let mut point: Option<usize> = None;
    let mut seen_digit = false;
    let mut first = true;
    for c in value.chars() {
        match c {
            '+' | '-' if first => digits.push(c),
            '.' if point.is_none() => {
                point = Some(digits.len());
                first = false;
                continue;
            }
            '0'..='9' => {
                seen_digit = true;
                digits.push(c);
            }
            _ => return None,
        }
        first = false;
    }
    if !seen_digit {
        return None;
    }
    let scale = point.map_or(0, |p| (digits.len() - p) as i32);
    let unscaled = digits.parse::<BigInt>().ok()?;
    Some(Dec { unscaled, scale })
}

fn parse_quantity(s: &str) -> Result<Quantity, String> {
    if s.is_empty() {
        return Err(err_format_wrong());
    }
    if s == "0" {
        return Ok(Quantity {
            amount: Amount::Int { value: 0, scale: 0 },
            format: Format::DecimalSI,
            cached: Some(s.to_owned()),
        });
    }
    let parts = split_quantity(s)?;
    let (base, exponent, mut format) =
        interpret_suffix(parts.suffix).ok_or_else(|| ERR_SUFFIX.to_owned())?;

    let num_len = parts.num.len() as i32;
    let denom_len = parts.denom.len() as i32;
    let mut scale: i32 = 0;
    let mut mantissa: i64 = 1;
    let precision = match format {
        Format::DecimalExponent | Format::DecimalSI => {
            scale = exponent;
            MAX_INT64_FACTORS - (num_len + denom_len)
        }
        Format::BinarySI => {
            if exponent >= 0 && parts.denom.is_empty() {
                mantissa = 1i64 << exponent;
                15 - num_len - (exponent as f32 * 3.0 / 10.0) as i32 - 1
            } else {
                -1
            }
        }
    };

    if precision >= 0 {
        scale = scale.wrapping_sub(denom_len);
        if scale >= NANO {
            let shifted = format!("{}{}", parts.num, parts.denom);
            let value: i64 = shifted.parse().map_err(|_| ERR_NUMERIC.to_owned())?;
            if let Some(mut result) = value.checked_mul(mantissa) {
                if !parts.positive {
                    result = result.wrapping_neg();
                }
                let keep = match format {
                    Format::BinarySI => exponent % 10 == 0 && (value & 0x07) != 0,
                    _ => scale % 3 == 0 && !shifted.ends_with("000") && !shifted.starts_with('0'),
                };
                return Ok(Quantity {
                    amount: Amount::Int {
                        value: result,
                        scale,
                    },
                    format,
                    cached: keep.then(|| s.to_owned()),
                });
            }
        }
    }

    let mut amount = parse_dec(parts.value).ok_or_else(|| ERR_NUMERIC.to_owned())?;
    if base == 10 {
        amount.scale = amount.scale.wrapping_sub(exponent);
    } else if base == 2 {
        amount.unscaled *= BigInt::one() << exponent as usize;
    }
    let negative = amount.unscaled.is_negative();
    if negative {
        amount = amount.neg();
    }
    if !amount.unscaled.is_zero() {
        amount = amount.round_up(-NANO).ok_or_else(|| ERR_RANGE.to_owned())?;
    }
    if format == Format::BinarySI {
        let max = Dec::from_i64(i64::MAX, 0);
        if amount.cmp(&max) == Ordering::Greater {
            amount = max;
        }
        if amount.cmp(&Dec::from_i64(1, 0)) == Ordering::Less
            && amount.cmp(&Dec::from_i64(0, 0)) == Ordering::Greater
        {
            format = Format::DecimalSI;
        }
    }
    if negative {
        amount = amount.neg();
    }
    Ok(Quantity {
        amount: Amount::Dec(amount),
        format,
        cached: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(s: &str) -> Quantity {
        Quantity::parse(s).unwrap()
    }

    #[test]
    fn binary_and_decimal_values_compare_equal() {
        assert_eq!(q("1Gi"), q("1073741824"));
        assert_eq!(q("1Gi").cmp(&q("1073741824")), Ordering::Equal);
        assert_eq!(q("1Gi").as_integer(), Ok(1_073_741_824));
        assert_eq!(q("1Gi").canonical_string(), "1Gi");
        assert_eq!(q("1073741824").canonical_string(), "1073741824");
        assert!(q("1k") < q("1Ki"));
        assert!(q("1Mi") > q("1M"));
        assert_eq!(q("100m"), q("0.1"));
    }

    #[test]
    fn fractions_and_decimal_representations_are_not_integers() {
        assert!(!q("500m").is_integer());
        assert_eq!(q("500m").as_integer(), Err(ERR_NOT_INTEGER.to_owned()));
        assert_eq!(q("500m").as_approximate_float(), 0.5);
        // Whole values Kubernetes holds as a decimal or with a negative scale.
        assert!(!q("1000m").is_integer());
        assert!(!q("1.5Gi").is_integer());
        assert!(!q("1Ei").is_integer());
        assert!(!q("1Pi").is_integer());
        assert!(q("1Ti").is_integer());
        assert_eq!(q("1.5Gi").canonical_string(), "1536Mi");
        assert_eq!(q("1Ei").as_approximate_float(), 1.152921504606847e18);
    }

    #[test]
    fn exponents() {
        assert_eq!(q("1e3").as_integer(), Ok(1000));
        assert_eq!(q("1e3").canonical_string(), "1e3");
        assert_eq!(q("1E3").canonical_string(), "1E3");
        assert_eq!(q("1e3").format(), Format::DecimalExponent);
        assert_eq!(q("10e-1").canonical_string(), "1");
        assert_eq!(q("1e-1").canonical_string(), "100e-3");
        assert_eq!(q("1E").canonical_string(), "1E");
        assert_eq!(q("1e+3").as_integer(), Ok(1000));
    }

    #[test]
    fn canonical_strings_keep_kubernetes_quirks() {
        assert_eq!(q("+1").canonical_string(), "+1");
        assert_eq!(q("01").canonical_string(), "01");
        assert_eq!(q("1.").canonical_string(), "1.");
        assert_eq!(q("1.500").canonical_string(), "1.500");
        assert_eq!(q("1.5").canonical_string(), "1500m");
        assert_eq!(q("1000m").canonical_string(), "1");
        // No SI suffix exists for 10^21, so Kubernetes prints only the digits.
        assert_eq!(q("1000E").canonical_string(), "1");
        assert_eq!(q("-").canonical_string(), "0");
        assert_eq!(q(".").canonical_string(), "0");
        assert_eq!(q("0.1n").canonical_string(), "1n");
        assert_eq!(q("-0.1n").canonical_string(), "-1n");
        assert_eq!(q("1024Ki").canonical_string(), "1Mi");
        assert_eq!(q("512Ki").canonical_string(), "512Ki");
        assert_eq!(q("0.5Ki").canonical_string(), "512");
    }

    #[test]
    fn parse_errors() {
        assert_eq!(Quantity::parse("").unwrap_err(), err_format_wrong());
        assert_eq!(Quantity::parse("1.2.3").unwrap_err(), err_format_wrong());
        assert_eq!(Quantity::parse("1K").unwrap_err(), ERR_SUFFIX);
        assert_eq!(Quantity::parse("1e").unwrap_err(), ERR_SUFFIX);
        assert_eq!(Quantity::parse("abc").unwrap_err(), err_format_wrong());
        assert_eq!(Quantity::parse(".e-10").unwrap_err(), ERR_NUMERIC);
        assert!(!is_quantity("1 Gi"));
        assert!(is_quantity("-1.5Mi"));
    }

    #[test]
    fn arithmetic() {
        let s = |r: Result<Quantity, String>| r.unwrap().canonical_string();
        assert_eq!(s(q("1Gi").add(&q("1Gi"))), "2Gi");
        assert_eq!(s(q("0").add(&q("1Ki"))), "1Ki");
        assert_eq!(s(q("1Ki").add_int(1)), "1025");
        assert_eq!(s(q("0").add_int(5)), "5");
        assert_eq!(s(q("500m").sub(&q("1"))), "-500m");
        assert_eq!(q("1").sub_int(2).unwrap().sign(), -1);
        let big = q("9223372036854775807").add_int(1).unwrap();
        assert!(!big.is_integer());
        assert_eq!(big.canonical_string(), "9223372036854775808");
        // Parsing clamps binary quantities to the largest int64.
        assert_eq!(s(q("8Ei").add(&q("8Ei"))), "18446744073709551614");
        assert_eq!(
            q("1.5").add(&q("1.5")).unwrap().as_integer(),
            Err(ERR_NOT_INTEGER.to_owned())
        );
    }

    #[test]
    fn huge_exponents_compare_without_expanding() {
        assert!(q("1e2000000000") > q("1E"));
        assert!(q("1e-2000000000") > q("0"));
        // Parsing rounds up to the next nano unit.
        assert_eq!(q("1e-2000000000"), q("1n"));
        assert_eq!(q("1e-2000000000").canonical_string(), "1e-9");
        assert_eq!(q("1e2147483647").canonical_string(), "10e2147483646");
    }

    #[test]
    fn arithmetic_beyond_the_range_fails_instead_of_running_out_of_memory() {
        assert_eq!(q("1e2000000000").add_int(1).unwrap_err(), ERR_RANGE);
        assert_eq!(
            q("1e-2000000000").sub(&q("1e2000000000")).unwrap_err(),
            ERR_RANGE
        );
        assert_eq!(
            Quantity::parse("12345678901234567890e2000000000").unwrap_err(),
            ERR_RANGE
        );
        assert!(!is_quantity("12345678901234567890e2000000000"));
        assert_eq!(
            q("1e300").add(&q("1")).unwrap().canonical_string(),
            format!("1{}1", "0".repeat(299))
        );
    }
}
