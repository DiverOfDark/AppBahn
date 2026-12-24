//! What each function and macro an expression may call does, in a line, for
//! the person writing one.

/// Each function, method and macro by name, with what it does.
const HELP: &[(&str, &str)] = &[
    ("all", "Whether the condition holds for every item."),
    ("asApproximateFloat", "The quantity as a number, rounded."),
    (
        "asInteger",
        "The quantity as a whole number; fails when it is not one.",
    ),
    ("bool", "The text true or false as a bool."),
    ("bytes", "The text as UTF-8 bytes."),
    (
        "cel.bind",
        "Names a value to use it several times: cel.bind(x, value, expression).",
    ),
    ("charAt", "The character at a position, from 0."),
    ("cidr", "The text as an address range, such as 10.0.0.0/8."),
    (
        "compareTo",
        "-1, 0 or 1: whether it is less than, equal to or greater than the other.",
    ),
    ("contains", "Whether the text contains another."),
    ("containsCIDR", "Whether the range contains another range."),
    ("containsIP", "Whether the range contains an address."),
    ("double", "The value as a number with a fraction."),
    ("duration", "The text as a length of time, such as 1h30m."),
    ("dyn", "The value, with its type checked only when it runs."),
    ("endsWith", "Whether the text ends with another."),
    ("exists", "Whether the condition holds for some item."),
    (
        "existsOne",
        "Whether the condition holds for exactly one item.",
    ),
    (
        "exists_one",
        "Whether the condition holds for exactly one item.",
    ),
    ("family", "The address's family: 4 or 6."),
    ("filter", "The items the condition holds for."),
    (
        "find",
        "The first match of a regular expression, or empty text.",
    ),
    ("findAll", "Every match of a regular expression."),
    (
        "format",
        "The text with each %s, %d or %.2f replaced by the next value of a list.",
    ),
    (
        "format.named",
        "A named format of Kubernetes, such as dns1123Label, if there is one.",
    ),
    ("getDate", "The day of the month, from 1."),
    ("getDayOfMonth", "The day of the month, from 0."),
    ("getDayOfWeek", "The day of the week, from 0 for Sunday."),
    ("getDayOfYear", "The day of the year, from 0."),
    ("getEscapedPath", "The URL's path, escaped, such as /shop."),
    ("getFullYear", "The year."),
    ("getHost", "The URL's host with its port, such as db:5432."),
    ("getHostname", "The URL's host without its port."),
    ("getHours", "The hours."),
    ("getMilliseconds", "The milliseconds."),
    ("getMinutes", "The minutes."),
    ("getMonth", "The month, from 0."),
    ("getPort", "The URL's port, or empty text."),
    (
        "getQuery",
        "The URL's query, as a map from each name to its values.",
    ),
    ("getScheme", "The URL's scheme, such as https."),
    ("getSeconds", "The seconds."),
    ("has", "Whether a field is set."),
    ("hasValue", "Whether the optional holds a value."),
    ("indexOf", "The position of the first match, from 0, or -1."),
    ("int", "The text or number as a whole number."),
    (
        "ip",
        "The text as an IP address, or the address of a range.",
    ),
    (
        "ip.isCanonical",
        "Whether the text is an IP address in its canonical form.",
    ),
    ("isCIDR", "Whether the text is an address range."),
    (
        "isGlobalUnicast",
        "Whether the address is a global unicast one.",
    ),
    ("isGreaterThan", "Whether it is greater than the other."),
    ("isIP", "Whether the text is an IP address."),
    ("isInteger", "Whether the quantity is a whole number."),
    ("isLessThan", "Whether it is less than the other."),
    (
        "isLinkLocalMulticast",
        "Whether the address is a link-local multicast one.",
    ),
    (
        "isLinkLocalUnicast",
        "Whether the address is a link-local unicast one.",
    ),
    ("isLoopback", "Whether the address is a loopback one."),
    (
        "isQuantity",
        "Whether the text is a quantity, such as 10Gi.",
    ),
    ("isSemver", "Whether the text is a semantic version."),
    ("isSorted", "Whether the list is in order."),
    ("isURL", "Whether the text is a URL."),
    (
        "isUnspecified",
        "Whether the address is the unspecified one, such as 0.0.0.0.",
    ),
    (
        "join",
        "The texts of the list as one, with a separator between them.",
    ),
    (
        "lastIndexOf",
        "The position of the last match, from 0, or -1.",
    ),
    ("lowerAscii", "The text in lowercase."),
    ("major", "The version's first number."),
    ("map", "A list with the expression's value for each item."),
    (
        "masked",
        "The range with the bits after its prefix cleared.",
    ),
    ("matches", "Whether the text matches a regular expression."),
    ("max", "The greatest item of the list."),
    ("min", "The least item of the list."),
    ("minor", "The version's second number."),
    ("optional.none", "An optional with no value."),
    ("optional.of", "An optional that holds the value."),
    (
        "optional.ofNonZeroValue",
        "An optional that holds the value unless it is empty or zero.",
    ),
    ("or", "The optional, or another when it holds no value."),
    (
        "orValue",
        "The optional's value, or this one when it holds none.",
    ),
    ("patch", "The version's third number."),
    ("prefixLength", "The length of the range's prefix, in bits."),
    (
        "quantity",
        "The text as a Kubernetes quantity, such as 10Gi.",
    ),
    (
        "replace",
        "The text with each match replaced, or only the first few.",
    ),
    ("reverse", "The text backwards."),
    ("semver", "The text as a semantic version."),
    (
        "sets.contains",
        "Whether the first list has every item of the second.",
    ),
    (
        "sets.equivalent",
        "Whether two lists have the same items, in any order.",
    ),
    (
        "sets.intersects",
        "Whether two lists have an item in common.",
    ),
    (
        "sign",
        "-1, 0 or 1: whether the quantity is negative, zero or positive.",
    ),
    ("size", "The length of the text, or the number of items."),
    (
        "split",
        "The parts of the text between separators, as a list.",
    ),
    ("startsWith", "Whether the text starts with another."),
    ("string", "The value as text."),
    (
        "strings.quote",
        "The text in double quotes, with special characters escaped.",
    ),
    ("sub", "The quantity less another."),
    ("add", "The quantity plus another."),
    (
        "substring",
        "The text from a position, or between two, from 0.",
    ),
    ("sum", "The items of the list added up."),
    (
        "timestamp",
        "The text as a point in time, such as 2026-01-01T00:00:00Z.",
    ),
    ("trim", "The text without the white space around it."),
    ("type", "The value's type."),
    ("uint", "The value as a whole number of 0 or more."),
    ("upperAscii", "The text in uppercase."),
    ("url", "The text as a URL, whose parts its functions give."),
    (
        "validate",
        "What is wrong with a text in this format, if anything.",
    ),
    ("value", "The optional's value; fails when it holds none."),
];

/// What the function, method or macro `name` does.
pub(crate) fn help(name: &str) -> Option<&'static str> {
    HELP.iter()
        .find(|(n, _)| *n == name)
        .map(|(_, help)| *help)
        .or_else(|| {
            name.starts_with("format.")
                .then_some("A format of Kubernetes, which its validate() checks a text against.")
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expansion::ENV;

    #[test]
    fn every_function_an_expression_may_call_says_what_it_does() {
        let env = ENV.as_ref().expect("the environment");
        let missing: Vec<_> = env
            .callables()
            .into_iter()
            .filter(|name| help(name).is_none())
            .collect();
        assert!(missing.is_empty(), "no help for {missing:?}");
    }
}
