use regex::RegexBuilder;

/// Longest search string accepted from a client. A cap keeps a pathological
/// pattern from consuming unbounded CPU and memory while compiling; a real
/// log search is far shorter.
const MAX_SEARCH_BYTES: usize = 1024;

/// Upper bound, in bytes, on a compiled regular expression's internal state.
const REGEX_SIZE_LIMIT: usize = 1 << 20;

/// A compiled search over log message text.
///
/// A plain substring search is the common case; its case-insensitive form
/// lowercases each message it tests, which costs one allocation per line. A
/// regular expression is compiled once and reused for every line.
#[derive(Debug, Clone)]
pub struct LogFilter {
    matcher: Option<Matcher>,
}

#[derive(Debug, Clone)]
enum Matcher {
    Substring {
        needle: String,
        case_sensitive: bool,
    },
    Regex(regex::Regex),
}

impl LogFilter {
    /// Build a filter from user input. An empty or absent search matches
    /// everything. An invalid regular expression is reported so the client can
    /// surface it. The search text is matched exactly as typed: trimming it
    /// would change a query that depends on leading or trailing whitespace.
    pub fn parse(
        search: Option<&str>,
        regex: bool,
        case_sensitive: bool,
    ) -> Result<Self, FilterError> {
        let Some(text) = search.filter(|text| !text.is_empty()) else {
            return Ok(Self { matcher: None });
        };
        if text.len() > MAX_SEARCH_BYTES {
            return Err(FilterError(format!(
                "search is longer than {MAX_SEARCH_BYTES} bytes"
            )));
        }

        if regex {
            let compiled = RegexBuilder::new(text)
                .case_insensitive(!case_sensitive)
                .size_limit(REGEX_SIZE_LIMIT)
                .build()
                .map_err(|error| FilterError(single_line(&error.to_string())))?;
            Ok(Self {
                matcher: Some(Matcher::Regex(compiled)),
            })
        } else {
            Ok(Self {
                matcher: Some(Matcher::Substring {
                    needle: if case_sensitive {
                        text.to_string()
                    } else {
                        text.to_lowercase()
                    },
                    case_sensitive,
                }),
            })
        }
    }

    /// Whether a log message passes the filter.
    pub fn matches(&self, message: &str) -> bool {
        match &self.matcher {
            None => true,
            Some(Matcher::Regex(regex)) => regex.is_match(message),
            Some(Matcher::Substring {
                needle,
                case_sensitive,
            }) => {
                if *case_sensitive {
                    message.contains(needle.as_str())
                } else {
                    message.to_lowercase().contains(needle.as_str())
                }
            }
        }
    }
}

/// Returned when a search string cannot be compiled.
#[derive(Debug, Clone, thiserror::Error)]
#[error("invalid search: {0}")]
pub struct FilterError(pub String);

/// Keep the actionable reason from an engine error and drop the source excerpt
/// and caret lines, so the message fits a single line in the interface.
fn single_line(message: &str) -> String {
    let reason = message
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or(message);
    reason.strip_prefix("error: ").unwrap_or(reason).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_absent_search_matches_everything() {
        let filter = LogFilter::parse(None, false, false).expect("filter");
        assert!(filter.matches("anything"));
        assert!(filter.matches(""));
    }

    #[test]
    fn an_empty_search_matches_everything() {
        let filter = LogFilter::parse(Some(""), false, false).expect("filter");
        assert!(filter.matches("anything"));
        assert!(filter.matches(""));
    }

    #[test]
    fn a_whitespace_search_matches_whitespace() {
        let filter = LogFilter::parse(Some(" "), false, false).expect("filter");
        assert!(filter.matches("a b"));
        assert!(!filter.matches("ab"));
    }

    #[test]
    fn a_substring_match_is_case_insensitive_by_default() {
        let filter = LogFilter::parse(Some("Error"), false, false).expect("filter");
        assert!(filter.matches("an ERROR occurred"));
        assert!(filter.matches("Error at line 4"));
        assert!(!filter.matches("nothing to see"));
    }

    #[test]
    fn a_substring_match_respects_case_when_asked() {
        let filter = LogFilter::parse(Some("Error"), false, true).expect("filter");
        assert!(filter.matches("an Error occurred"));
        assert!(!filter.matches("an error occurred"));
        assert!(!filter.matches("an ERROR occurred"));
    }

    #[test]
    fn the_search_text_is_matched_exactly_as_typed() {
        let filter = LogFilter::parse(Some("Error  "), false, false).expect("filter");
        assert!(filter.matches("an Error  occurred"));
        assert!(!filter.matches("an Error occurred"));
    }

    #[test]
    fn a_substring_longer_than_the_message_does_not_match() {
        let filter = LogFilter::parse(Some("needle"), false, false).expect("filter");
        assert!(!filter.matches(""));
        assert!(!filter.matches("needl"));
        assert!(filter.matches("needle"));
        assert!(filter.matches("a needle in a haystack"));
    }

    #[test]
    fn a_regex_matches_lines() {
        let filter = LogFilter::parse(Some(r"user=\d+"), true, true).expect("filter");
        assert!(filter.matches("login user=42 ok"));
        assert!(!filter.matches("login user=abc"));
    }

    #[test]
    fn a_regex_is_case_insensitive_by_default() {
        let filter = LogFilter::parse(Some("ERROR"), true, false).expect("filter");
        assert!(filter.matches("an error occurred"));
    }

    #[test]
    fn a_regex_respects_case_when_asked() {
        let filter = LogFilter::parse(Some("ERROR"), true, true).expect("filter");
        assert!(filter.matches("an ERROR occurred"));
        assert!(!filter.matches("an error occurred"));
    }

    #[test]
    fn an_invalid_regex_returns_a_filter_error_with_a_message() {
        let error = LogFilter::parse(Some("("), true, false).expect_err("invalid regex");
        assert!(error.to_string().starts_with("invalid search: "));
        assert!(!error.0.is_empty());
    }

    #[test]
    fn a_regex_error_is_reduced_to_a_single_actionable_line() {
        let error = LogFilter::parse(Some("(?<=a)b"), true, false).expect_err("lookbehind");
        assert!(!error.0.contains('\n'), "{}", error.0);
        assert!(error.0.contains("look-around"), "{}", error.0);
    }

    #[test]
    fn a_search_longer_than_the_limit_is_rejected() {
        let long = "a".repeat(MAX_SEARCH_BYTES + 1);
        let error = LogFilter::parse(Some(&long), false, false).expect_err("long search");
        assert!(error.to_string().contains("longer than"));
        let at_limit = "a".repeat(MAX_SEARCH_BYTES);
        assert!(LogFilter::parse(Some(&at_limit), false, false).is_ok());
    }
}
