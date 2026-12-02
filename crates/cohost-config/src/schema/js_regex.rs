//! Whether a pattern compiles as the JavaScript regular expression `new RegExp(pattern, "i")`: the check of a reflex's `match`
//! (CFG-SCH-004), which salience compiles exactly that way.
//!
//! The compiler is the `regress` crate, an ECMAScript engine, given the pattern as UTF-16 code units, as JavaScript reads a
//! pattern compiled without the `u` flag. Two readings of that mode are applied here before it, because `regress` reads them
//! as the `u` flag would: `\u{` is the letter `u` followed by a brace, and a quantifier cannot follow `\b` or `\B`.

/// The longest pattern compiled, in UTF-16 code units; a longer one is refused. The compiler recurses once per nested group
/// and per alternative, so its stack must grow with the pattern, and this bounds that stack.
pub const MAX_PATTERN_UNITS: usize = 4096;
/// The compiler's stack: a base, and an allowance per code unit of the pattern.
const STACK_BASE: usize = 1 << 20;
const STACK_PER_UNIT: usize = 8 << 10;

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

/// The pattern as the compiler must read it, or `None` when JavaScript refuses it for a reason the compiler does not see.
fn prepared(pattern: &str) -> Option<String> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len());
    let (mut i, mut in_class) = (0, false);
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            let e = chars[i + 1];
            if e == 'u' && chars.get(i + 2) == Some(&'{') {
                out.push('u');
            } else {
                if !in_class && (e == 'b' || e == 'B') && is_quantifier(&chars[i + 2..]) {
                    return None;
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
            _ => {}
        }
        out.push(c);
        i += 1;
    }
    Some(out)
}

/// Whether `new RegExp(pattern, "i")` would compile `pattern`.
// @spec CFG-SCH-004
pub fn compiles_as_js_regexp(pattern: &str) -> bool {
    let Some(prepared) = prepared(pattern) else {
        return false;
    };
    let units: Vec<u32> = prepared.encode_utf16().map(u32::from).collect();
    if units.len() > MAX_PATTERN_UNITS {
        return false;
    }
    let stack = STACK_BASE + STACK_PER_UNIT * units.len();
    let compile = move || regress::Regex::from_unicode(units.into_iter(), "i").is_ok();
    // The compile runs on a thread of its own, whose stack is sized for this pattern whatever thread the caller is on.
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(stack)
            .spawn_scoped(scope, compile)
            .is_ok_and(|handle| handle.join().unwrap_or(false))
    })
}
