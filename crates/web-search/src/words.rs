//! The words of a query: which ones carry the question, and in which language it is.

/// Lower case, without the accents people leave out when they type.
pub fn fold(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'ă' | 'â' | 'á' | 'à' | 'ä' | 'ã' => 'a',
            'î' | 'í' => 'i',
            'ș' | 'ş' => 's',
            'ț' | 'ţ' => 't',
            'é' | 'è' => 'e',
            'ó' | 'ö' | 'õ' => 'o',
            'ú' | 'ü' => 'u',
            c => c,
        })
        .collect()
}

/// Words that are in any page, so that sharing them says nothing. Written without accents.
const COMMON: &[&str] = &[
    // English
    "a", "about", "an", "and", "any", "are", "as", "at", "be", "been", "by", "can", "could", "did", "do", "does", "for", "from", "get", "had",
    "has", "have", "how", "i", "in", "into", "is", "it", "its", "just", "me", "much", "my", "now", "of", "on", "or", "please", "should", "some",
    "that", "the", "their", "them", "there", "these", "they", "this", "to", "was", "we", "were", "what", "whats", "when", "where", "which", "who",
    "why", "will", "with", "would", "you", "your",
    // Romanian
    "acest", "aceasta", "acum", "ai", "al", "ale", "am", "are", "as", "au", "ca", "care", "cat", "cata", "cate", "cati", "ce", "cel", "cea", "cand",
    "cine", "cu", "cum", "da", "de", "despre", "din", "este", "eu", "fi", "in", "intr", "la", "mai", "ma", "mi", "nu", "o", "pe", "pentru", "prin",
    "sa", "sau", "se", "si", "sunt", "un", "una", "unde", "unei", "unui", "va", "vor",
];

/// The words of a text, without accents and marks.
pub fn plain_words(text: &str) -> Vec<String> {
    fold(text).split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

pub fn is_common(word: &str) -> bool {
    COMMON.contains(&word)
}

/// The query without its common words and question mark, for engines that want every word in the
/// page. As typed when nothing else would be left.
pub fn telling(query: &str) -> String {
    let kept: Vec<&str> = query
        .split_whitespace()
        .map(|w| w.trim_matches(|c| matches!(c, '?' | '!' | ',' | ';')))
        .filter(|w| !w.is_empty() && !is_common(&fold(w)))
        .collect();
    if kept.is_empty() { query.trim().to_string() } else { kept.join(" ") }
}

/// Romanian when the query shows it, else English.
pub fn language(query: &str) -> &'static str {
    const ROMANIAN: &[&str] = &[
        "acum", "cand", "castigat", "cat", "cine", "cum", "despre", "din", "este", "maine", "pentru", "prognoza", "reteta", "sunt", "temperatura",
        "unde", "vremea",
    ];
    let romanian = query.to_lowercase().contains(['ă', 'ș', 'ț', 'ş', 'ţ', 'â', 'î']) || plain_words(query).iter().any(|w| ROMANIAN.contains(&w.as_str()));
    if romanian { "ro" } else { "en" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_words_are_left_out() {
        assert_eq!(telling("ce temperatura este in londra acum?"), "temperatura londra");
        assert_eq!(telling("Who won the 2026 World Cup?"), "won 2026 World Cup");
        assert_eq!(telling("C++ std::move"), "C++ std::move");
        assert_eq!(telling("the who"), "the who");
        assert_eq!((language("ce temperatura este in londra acum?"), language("rețetă"), language("health care")), ("ro", "ro", "en"));
    }
}
