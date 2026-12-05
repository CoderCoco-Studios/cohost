//! Whether a pattern compiles as the JavaScript regular expression `new RegExp(pattern, "i")`: the check of a reflex's `match`
//! (CFG-SCH-004), which salience compiles exactly that way, within two limits that each have a problem of their own
//! (CFG-SCH-118, CFG-SCH-119).
//!
//! The compiler is the `regress` crate, an ECMAScript engine, given the pattern as UTF-16 code units, as JavaScript reads a
//! pattern compiled without the `u` flag. Two readings of that mode are applied here before it, because `regress` reads them
//! as the `u` flag would: `\u{` is the letter `u` followed by a brace, and a quantifier cannot follow `\b` or `\B`.

/// The longest pattern compiled, in UTF-16 code units; a longer one is refused. The compiler recurses once per nested group
/// and per alternative, so its stack must grow with the pattern, and this bounds that stack.
pub const MAX_PATTERN_UNITS: usize = 4096;
/// The deepest nesting of groups compiled, which is the compiler's own limit; a deeper one is refused.
pub const MAX_GROUP_DEPTH: usize = 255;
/// The compiler's stack: a base, and an allowance per code unit of the pattern.
const STACK_BASE: usize = 1 << 20;
const STACK_PER_UNIT: usize = 8 << 10;

/// The problem of a pattern that is not compiled, as the operator reads it.
pub const TOO_LONG: &str = "must be at most 4096 UTF-16 code units long";
pub const TOO_DEEP: &str = "must not nest groups more than 255 deep";
pub const NOT_A_PATTERN: &str = "not a valid regular expression";

fn is_quantifier(rest: &[char]) -> bool {
    match rest.first() {
        Some('*' | '+' | '?') => true,
        Some('{') => {
            let digits = |s: &[char]| s.iter().take_while(|c| c.is_ascii_digit()).count();
            let n = digits(&rest[1..]);
            if n == 0 {
                return false;
            }
            let mut i = 1 + n;
            if rest.get(i) == Some(&',') {
                i += 1 + digits(&rest[i + 1..]);
            }
            rest.get(i) == Some(&'}')
        }
        _ => false,
    }
}

/// What the scan before the compiler finds in a pattern.
enum Scanned {
    /// The pattern as the compiler must read it.
    Prepared(String),
    /// Groups are open more than `MAX_GROUP_DEPTH` deep at some point of the pattern.
    TooDeep,
    /// JavaScript refuses the pattern for a reason the compiler does not see.
    Refused,
}

fn scan(pattern: &str) -> Scanned {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len());
    let (mut i, mut in_class) = (0, false);
    let (mut depth, mut refused) = (0usize, false);
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            let e = chars[i + 1];
            if e == 'u' && chars.get(i + 2) == Some(&'{') {
                out.push('u');
            } else {
                if !in_class && (e == 'b' || e == 'B') && is_quantifier(&chars[i + 2..]) {
                    refused = true;
                }
                out.push(c);
                out.push(e);
            }
            i += 2;
            continue;
        }
        match c {
            '[' if !in_class => in_class = true,
            ']' if in_class => in_class = false,
            '(' if !in_class => {
                depth += 1;
                if depth > MAX_GROUP_DEPTH {
                    return Scanned::TooDeep;
                }
            }
            ')' if !in_class => depth = depth.saturating_sub(1),
            _ => {}
        }
        out.push(c);
        i += 1;
    }
    if refused {
        Scanned::Refused
    } else {
        Scanned::Prepared(out)
    }
}

/// The problem of `pattern` as a reflex's `match`, or `None` when `new RegExp(pattern, "i")` would compile it and it is
/// within the two limits. The length is judged first, then the depth of its groups, then whether it compiles.
// @spec CFG-SCH-004, CFG-SCH-118, CFG-SCH-119
pub fn js_regexp_problem(pattern: &str) -> Option<&'static str> {
    if pattern.encode_utf16().count() > MAX_PATTERN_UNITS {
        return Some(TOO_LONG);
    }
    let prepared = match scan(pattern) {
        Scanned::Prepared(prepared) => prepared,
        Scanned::TooDeep => return Some(TOO_DEEP),
        Scanned::Refused => return Some(NOT_A_PATTERN),
    };
    let units: Vec<u32> = prepared.encode_utf16().map(u32::from).collect();
    let stack = STACK_BASE + STACK_PER_UNIT * units.len();
    let compile = move || regress::Regex::from_unicode(units.into_iter(), "i").is_ok();
    // The compile runs on a thread of its own, whose stack is sized for this pattern whatever thread the caller is on.
    let compiles = std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(stack)
            .spawn_scoped(scope, compile)
            .is_ok_and(|handle| handle.join().unwrap_or(false))
    });
    (!compiles).then_some(NOT_A_PATTERN)
}
