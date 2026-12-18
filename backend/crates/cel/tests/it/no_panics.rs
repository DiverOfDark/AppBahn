//! No input makes the engine panic: adversarial strings through every
//! library function that parses text, and adversarial expressions through
//! the parser, the checker and the evaluator. Each either works or fails
//! with an error. The inputs come from a fixed seed, so a failure repeats.

use appbahn_cel::{Bindings, Env, Type, Value};

/// A small deterministic generator (xorshift64*), so the test needs no
/// random crate and every run sees the same inputs.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    /// A string of up to `max` pieces from `alphabet`.
    fn text(&mut self, alphabet: &[&str], max: usize) -> String {
        let len = self.below(max + 1);
        (0..len)
            .map(|_| alphabet[self.below(alphabet.len())])
            .collect()
    }

    /// One of `seeds` with up to three pieces of `alphabet` inserted,
    /// replacing up to as many characters: mostly near-valid input, which
    /// reaches deeper into a parser than noise does.
    fn mutate(&mut self, seeds: &[&str], alphabet: &[&str]) -> String {
        let mut s: Vec<char> = seeds[self.below(seeds.len())].chars().collect();
        for _ in 0..self.below(4) {
            let at = self.below(s.len() + 1);
            let cut = self.below(3).min(s.len() - at);
            let piece = alphabet[self.below(alphabet.len())];
            s.splice(at..at + cut, piece.chars());
        }
        s.into_iter().collect()
    }
}

/// Valid inputs of each library, for `Rng::mutate`.
const SEEDS: &[&str] = &[
    "1.5Gi",
    "500m",
    "1e3",
    "-0.001Ki",
    "12E",
    "https://u:p@a.b:8080/p%20q?x=1&y#f",
    "/rel?q",
    "http://[::1]:80/",
    "10.0.0.1",
    "::ffff:10.0.0.1",
    "fe80::1",
    "10.0.0.0/8",
    "2001:db8::/32",
    "1.2.3",
    "v1.2.3-rc.1+build.5",
    "01.02.03",
    "my-name",
    "a.b-c.d",
    "example.com/name",
    "550e8400-e29b-41d4-a716-446655440000",
    "2026-12-03",
    "2026-12-03T10:00:00.5+02:00",
    "1h30m",
    "-1.5s",
    "aGVsbG8=",
    "[a-z]+(x|y)*",
];

/// Pieces of quantities, URLs, addresses, versions and names.
const TEXT: &[&str] = &[
    "0",
    "1",
    "9",
    "00",
    "255",
    "256",
    "65535",
    "99999999999999999999",
    ".",
    "..",
    ":",
    "::",
    "/",
    "//",
    "%",
    "%2",
    "%zz",
    "[",
    "]",
    "-",
    "+",
    "e",
    "E",
    "e-",
    "e9",
    "i",
    "Ki",
    "Mi",
    "Gi",
    "Ei",
    "k",
    "M",
    "G",
    "T",
    "P",
    "m",
    "u",
    "n",
    "a",
    "z",
    "A",
    "x",
    "_",
    "@",
    "?",
    "#",
    "&",
    "=",
    " ",
    "\t",
    "\n",
    "é",
    "µ",
    "\u{0}",
    "\u{200b}",
    "http",
    "https://",
    "::ffff:",
    "1.2.3.4",
    "fe80::",
    "v",
    "-rc.1",
    "+build",
    "*",
    "\\",
    "'",
    "\"",
];

/// Every library function that reads a string `s`, in expressions that
/// also use what the parse returns.
const READERS: &[&str] = &[
    "isQuantity(s) ? [quantity(s).add(quantity(s)).sub(1).asApproximateFloat(), \
     quantity(s).isInteger(), quantity(s).sign(), quantity(s).compareTo(quantity('1Ki')), \
     quantity(s).isGreaterThan(quantity('-1e-3'))] : []",
    "isQuantity(s) && quantity(s).isInteger() ? quantity(s).asInteger() : 0",
    "quantity(s)",
    "isURL(s) ? [url(s).getScheme(), url(s).getHost(), url(s).getHostname(), url(s).getPort(), \
     url(s).getEscapedPath()] : []",
    "isURL(s) ? url(s).getQuery() : {}",
    "url(s)",
    "isIP(s) ? [string(ip(s)), ip.isCanonical(s)] : []",
    "isIP(s) ? [ip(s).isLoopback(), ip(s).isUnspecified(), ip(s).isGlobalUnicast(), \
     ip(s).isLinkLocalMulticast(), ip(s).isLinkLocalUnicast()] : []",
    "isIP(s) ? ip(s).family() : 0",
    "ip(s)",
    "isCIDR(s) ? [string(cidr(s)), string(cidr(s).ip()), string(cidr(s).masked())] : []",
    "isCIDR(s) ? [cidr(s).containsIP('10.0.0.1'), cidr(s).containsCIDR('::/0')] : []",
    "isCIDR(s) ? cidr(s).prefixLength() : 0",
    "cidr('10.0.0.0/8').containsIP(s)",
    "cidr('::/0').containsCIDR(s)",
    "isSemver(s, true) ? [semver(s, true).major(), semver(s, true).compareTo(semver('1.0.0'))] : []",
    "isSemver(s) ? semver(s).isLessThan(semver('1.2.3-rc.1+b')) : false",
    "semver(s)",
    "['dns1123Label', 'dns1123Subdomain', 'dns1035Label', 'qualifiedName', \
     'dns1123LabelPrefix', 'dns1123SubdomainPrefix', 'dns1035LabelPrefix', 'labelValue', \
     'uri', 'uuid', 'byte', 'date', 'datetime'].map(n, format.named(n).value().validate(s))",
    "format.named(s)",
    "'a1b22c333'.find(s)",
    "'a1b22c333'.findAll(s)",
    "s.findAll('[0-9]+', 2)",
    "s.matches('^[a-z]+$') || s.contains('.')",
    "[s.indexOf('.'), s.lastIndexOf('.'), s.size()]",
    "s.size() > 2 ? [s.charAt(2), s.substring(1, 2)] : []",
    "[s.split('.'), s.split(':', 2)]",
    "[s.lowerAscii(), s.upperAscii(), s.trim(), s.replace('.', '..'), s.reverse()]",
    "strings.quote(s)",
    "timestamp(s)",
    "duration(s)",
    "[int(s), uint(s), double(s), bytes(s)]",
];

#[test]
fn library_functions_fail_with_errors_not_panics() {
    let env = Env::new([("s", Type::String)]).expect("the environment builds");
    let programs: Vec<_> = READERS
        .iter()
        .map(|e| {
            env.compile(e)
                .unwrap_or_else(|err| panic!("{e} compiles: {err}"))
        })
        .collect();
    let mut rng = Rng(0x05EE_DCE1);
    let mut worked = vec![0; programs.len()];
    for turn in 0..4_000 {
        let s = if turn % 2 == 0 {
            rng.text(TEXT, 8)
        } else {
            rng.mutate(SEEDS, TEXT)
        };
        let bindings = Bindings::new().with("s", Value::String(s));
        for (program, n) in programs.iter().zip(&mut worked) {
            *n += usize::from(program.eval(&bindings).is_ok());
        }
    }
    // Each function also parsed some input: the inputs reach past the errors.
    let never: Vec<_> = READERS
        .iter()
        .zip(&worked)
        .filter(|(_, n)| **n == 0)
        .map(|(e, _)| *e)
        .collect();
    assert!(never.is_empty(), "never evaluated: {never:#?}");
}

/// Tokens of expressions, valid and not.
const TOKENS: &[&str] = &[
    "x",
    "y",
    "s",
    "l",
    "m",
    "1",
    "0",
    "-1",
    "1u",
    "1.5",
    "1e308",
    "9223372036854775807",
    "-9223372036854775808",
    "18446744073709551615u",
    "'a'",
    "\"\"",
    "b'\\xff'",
    "r'\\d'",
    "'''a'''",
    "true",
    "null",
    "+",
    "-",
    "*",
    "/",
    "%",
    "==",
    "!=",
    "<",
    "<=",
    ">",
    ">=",
    "&&",
    "||",
    "!",
    "?",
    ":",
    "?.",
    ".",
    ",",
    "(",
    ")",
    "[",
    "]",
    "{",
    "}",
    "in",
    "has(",
    "size(",
    "int(",
    "string(",
    "type(",
    "dyn(",
    ".all(",
    ".exists(",
    ".exists_one(",
    ".map(",
    ".filter(",
    "cel.bind(",
    "optional.of(",
    "optional.none()",
    ".orValue(",
    ".?",
    "[?",
    "quantity(",
    "duration(",
    "timestamp(",
    " ",
    "\n",
    "//c\n",
    "'",
    "\\",
    "é",
];

#[test]
fn the_parser_checker_and_evaluator_fail_with_errors_not_panics() {
    let env = Env::new([
        ("x", Type::Int),
        ("y", Type::Double),
        ("s", Type::String),
        ("l", Type::List(Box::new(Type::Int))),
        ("m", Type::Map(Box::new(Type::String), Box::new(Type::Dyn))),
    ])
    .expect("the environment builds");
    let bindings = Bindings::new()
        .with("x", Value::Int(i64::MAX))
        .with("y", Value::Double(-0.0))
        .with("s", Value::String("a.b".into()))
        .with("l", Value::List(vec![Value::Int(1), Value::Int(i64::MIN)]))
        .with("m", Value::Map(Default::default()));
    let mut rng = Rng(0x00C0_FFEE);
    let (mut compiled, mut evaluated) = (0, 0);
    for _ in 0..20_000 {
        let expr = rng.text(TOKENS, 16);
        for program in [env.compile(&expr), env.compile_unchecked(&expr)]
            .into_iter()
            .flatten()
        {
            compiled += 1;
            evaluated += usize::from(program.eval(&bindings).is_ok());
        }
    }
    assert!(
        compiled > 500 && evaluated > 200,
        "{compiled} programs compiled and {evaluated} evaluated"
    );
}
